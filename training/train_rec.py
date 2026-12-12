"""Fine-tunes the face recogniser (w600k_r50) for Still. Launched by finetune_recognizer.ipynb:

    torchrun --nproc_per_node=2 train_rec.py --config rec_config.json

One GPU or CPU also works (`python train_rec.py ...`), which is how the smoke test runs.
Steps: (1) start from the app's ONNX model converted to PyTorch, (2) start every identity's class
weight at the current model's average embedding of its photos, so the head begins where the
model already is, (3) train with hard-case augmentations, (4) checkpoint every `ckpt_minutes`
locally and, when `hf_repo` is set, to a private Hugging Face repo, (5) export ONNX.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import shutil
import sys
import time

import cv2
import numpy as np
import torch
import torch.distributed as dist
import torch.nn as nn
import torch.nn.functional as F

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import stillface as sf  # noqa: E402

DEFAULTS = {
    "rec": None,                 # train.rec (insightface RecordIO); train.idx next to it
    "subset": None,              # .npz from the notebook: recs, labels, idents
    "base_onnx": None,           # the app's w600k_r50.onnx (sha256 checked by the notebook)
    "out": "/kaggle/working/rec_run",
    "loss": "adaface",           # or "arcface"
    "epochs": 2,
    "batch": 128,                # per GPU
    "lr_backbone": 0.005,
    "lr_head": 0.05,
    "weight_decay": 5e-4,
    "warmup_steps": 500,
    "freeze_bn": True,           # keep BatchNorm statistics of the converged model
    "workers": 2,                # Kaggle has 4 vCPUs shared by both GPU processes
    "aug": {"jpeg": 0.3, "down": 0.3, "down_px": [16, 48], "blur": 0.2, "motion": 0.1, "color": 0.5, "erase": 0.2, "flip": 0.5},
    "init_means": True,
    "ckpt_minutes": 30,
    "hf_repo": None,             # e.g. "<user>/still-face-checkpoints" (private)
    "bins": [],                  # verification .bin files checked after each epoch
    "max_steps": None,           # for smoke tests
    "seed": 0,
}


def log(*a):
    if rank() == 0:
        print(time.strftime("%H:%M:%S"), *a, flush=True)


def rank():
    return dist.get_rank() if dist.is_initialized() else 0


def world():
    return dist.get_world_size() if dist.is_initialized() else 1


class Faces(torch.utils.data.Dataset):
    """Aligned 112×112 faces from RecordIO; JPEG re-compression happens here, on the CPU."""

    def __init__(self, rec, recs, labels, jpeg=0.0):
        self.reader = sf.RecReader(rec)
        self.recs, self.labels, self.jpeg = recs, labels, jpeg

    def __len__(self):
        return len(self.recs)

    def __getitem__(self, k):
        _, data = self.reader.read(int(self.recs[k]))
        img = cv2.imdecode(np.frombuffer(data, np.uint8), cv2.IMREAD_COLOR)
        if img.shape[:2] != (112, 112):
            img = cv2.resize(img, (112, 112))
        if self.jpeg and np.random.rand() < self.jpeg:
            q = int(np.random.randint(30, 91))
            img = cv2.imdecode(cv2.imencode(".jpg", img, [cv2.IMWRITE_JPEG_QUALITY, q])[1], cv2.IMREAD_COLOR)
        img = cv2.cvtColor(img, cv2.COLOR_BGR2RGB)
        return torch.from_numpy(np.ascontiguousarray(img.transpose(2, 0, 1))), int(self.labels[k])


def gpu_augment(x: torch.Tensor, a: dict) -> torch.Tensor:
    """Hard cases of personal photos, on the GPU: x is uint8 B×3×112×112 -> float in [0, 255]."""
    x = x.float()
    b = x.shape[0]
    dev = x.device

    def pick(p):
        return (torch.rand(b, device=dev) < p).nonzero().flatten()

    if a.get("flip"):
        i = pick(a["flip"])
        x[i] = x[i].flip(-1)
    if a.get("down"):  # low resolution: down to 16-48 px and back up
        for i in pick(a["down"]).tolist():
            px = int(np.random.randint(a["down_px"][0], a["down_px"][1] + 1))
            small = F.interpolate(x[i : i + 1], size=(px, px), mode="area")
            x[i : i + 1] = F.interpolate(small, size=(112, 112), mode="bilinear", align_corners=False)
    if a.get("blur"):  # gaussian blur, sigma 0.5-2
        for i in pick(a["blur"]).tolist():
            s = float(np.random.uniform(0.5, 2.0))
            r = int(math.ceil(3 * s))
            g = torch.exp(-(torch.arange(-r, r + 1, device=dev).float() ** 2) / (2 * s * s))
            g = (g / g.sum()).view(1, 1, 1, -1).repeat(3, 1, 1, 1)
            y = F.conv2d(F.pad(x[i : i + 1], (r, r, 0, 0), mode="reflect"), g, groups=3)
            x[i : i + 1] = F.conv2d(F.pad(y, (0, 0, r, r), mode="reflect"), g.transpose(-1, -2), groups=3)
    if a.get("motion"):  # straight-line motion blur, 5-13 px at a random angle
        for i in pick(a["motion"]).tolist():
            k = int(np.random.choice([5, 7, 9, 11, 13]))
            kern = np.zeros((k, k), np.float32)
            kern[k // 2] = 1
            rot = cv2.getRotationMatrix2D((k / 2 - 0.5, k / 2 - 0.5), float(np.random.uniform(0, 180)), 1.0)
            kern = cv2.warpAffine(kern, rot, (k, k))
            kern /= max(kern.sum(), 1e-6)
            w = torch.from_numpy(kern).to(dev).view(1, 1, k, k).repeat(3, 1, 1, 1)
            x[i : i + 1] = F.conv2d(F.pad(x[i : i + 1], (k // 2,) * 4, mode="reflect"), w, groups=3)
    if a.get("color"):  # exposure, contrast and saturation
        i = pick(a["color"])
        if len(i):
            n = len(i)
            bright = torch.empty(n, 1, 1, 1, device=dev).uniform_(0.6, 1.4)
            contrast = torch.empty(n, 1, 1, 1, device=dev).uniform_(0.7, 1.3)
            sat = torch.empty(n, 1, 1, 1, device=dev).uniform_(0.6, 1.4)
            y = x[i] * bright
            mean = y.mean(dim=(1, 2, 3), keepdim=True)
            y = (y - mean) * contrast + mean
            grey = (0.299 * y[:, 0:1] + 0.587 * y[:, 1:2] + 0.114 * y[:, 2:3])
            x[i] = (grey + (y - grey) * sat).clamp(0, 255)
    if a.get("erase"):  # occlusion: sunglasses, masks, hands
        for i in pick(a["erase"]).tolist():
            area = float(np.random.uniform(0.08, 0.3)) * 112 * 112
            ratio = float(np.exp(np.random.uniform(np.log(0.3), np.log(3.3))))
            h = int(min(111, round(math.sqrt(area * ratio))))
            w = int(min(111, round(math.sqrt(area / ratio))))
            y0, x0 = np.random.randint(0, 112 - h), np.random.randint(0, 112 - w)
            x[i, :, y0 : y0 + h, x0 : x0 + w] = torch.rand(3, 1, 1, device=dev) * 255
    return x


class AdaFace(nn.Module):
    """AdaFace margin (Kim et al. 2022): the margin adapts to image quality, via the feature norm."""

    def __init__(self, dim, classes, m=0.4, h=0.333, s=64.0, t_alpha=0.01):
        super().__init__()
        self.weight = nn.Parameter(torch.randn(classes, dim) * 0.01)
        self.m, self.h, self.s, self.t_alpha = m, h, s, t_alpha
        self.register_buffer("batch_mean", torch.ones(1) * 20)
        self.register_buffer("batch_std", torch.ones(1) * 100)

    def forward(self, emb, label):
        norms = emb.norm(dim=1, keepdim=True).clamp(0.001, 100)
        cos = (F.normalize(emb) @ F.normalize(self.weight).t()).clamp(-1 + 1e-3, 1 - 1e-3)
        safe = norms.detach()
        with torch.no_grad():
            self.batch_mean.mul_(1 - self.t_alpha).add_(safe.mean() * self.t_alpha)
            self.batch_std.mul_(1 - self.t_alpha).add_(safe.std() * self.t_alpha)
        scaler = ((safe - self.batch_mean) / (self.batch_std + 1e-3) * self.h).clamp(-1, 1)
        onehot = torch.zeros_like(cos).scatter_(1, label.view(-1, 1), 1.0)
        theta = cos.acos()
        theta = (theta + onehot * (-self.m * scaler)).clamp(1e-3, math.pi - 1e-3)
        cos = theta.cos() - onehot * (self.m + self.m * scaler)
        return cos * self.s


class ArcFace(nn.Module):
    def __init__(self, dim, classes, m=0.5, s=64.0):
        super().__init__()
        self.weight = nn.Parameter(torch.randn(classes, dim) * 0.01)
        self.m, self.s = m, s

    def forward(self, emb, label):
        cos = (F.normalize(emb) @ F.normalize(self.weight).t()).clamp(-1 + 1e-7, 1 - 1e-7)
        onehot = torch.zeros_like(cos).scatter_(1, label.view(-1, 1), 1.0)
        theta = cos.acos()
        target = torch.where(theta + self.m < math.pi, (theta + self.m).cos(), cos - self.m * math.sin(self.m))
        return torch.where(onehot.bool(), target, cos) * self.s


class Net(nn.Module):
    def __init__(self, backbone, head, freeze_bn):
        super().__init__()
        self.backbone, self.head, self.freeze_bn = backbone, head, freeze_bn

    def train(self, mode=True):
        super().train(mode)
        if mode and self.freeze_bn:
            for m in self.backbone.modules():
                if isinstance(m, nn.modules.batchnorm._BatchNorm):
                    m.eval()
        return self

    def forward(self, x, label):
        with torch.autocast(device_type=x.device.type, enabled=x.device.type == "cuda", dtype=torch.float16):
            emb = self.backbone((x - 127.5) / 127.5)
        return self.head(emb.float(), label)


def load_backbone(path):
    from onnx2torch import convert

    return convert(path)


@torch.no_grad()
def class_means(backbone, loader, classes, dev):
    """Average unit embedding per identity, summed over all processes."""
    backbone.eval()
    sums = torch.zeros(classes, 512, device=dev)
    for x, y in loader:
        x, y = x.to(dev, non_blocking=True), y.to(dev)
        with torch.autocast(device_type=dev.type, enabled=dev.type == "cuda", dtype=torch.float16):
            e = backbone((x.float() - 127.5) / 127.5)
        sums.index_add_(0, y, F.normalize(e.float()))
    if dist.is_initialized():
        dist.all_reduce(sums)
    return F.normalize(sums)


@torch.no_grad()
def embed_bin(backbone, imgs, dev, flip=False):
    backbone.eval()
    out = []
    for i in range(0, len(imgs), 256):
        x = torch.from_numpy(np.ascontiguousarray(imgs[i : i + 256].transpose(0, 3, 1, 2))).to(dev).float()
        x = (x - 127.5) / 127.5
        e = backbone(x).float()
        if flip:
            e = e + backbone(x.flip(-1)).float()
        out.append(F.normalize(e).cpu().numpy())
    return np.concatenate(out)


def evaluate(backbone, bins, dev):
    res = {}
    for path in bins:
        imgs, issame = sf.load_bin(path)
        acc, _, _ = sf.verify(embed_bin(backbone, imgs, dev), issame)
        res[os.path.basename(path)[:-4]] = round(acc, 4)
    return res


def lr_at(step, total, warmup, base):
    if step < warmup:
        return base * (step + 1) / warmup
    return base * 0.5 * (1 + math.cos(math.pi * (step - warmup) / max(total - warmup, 1)))


def export(backbone, path, dev):
    """ONNX with the same contract as w600k_r50: 1×3×112×112 (dynamic batch) -> 512, opset 17."""
    backbone.eval()
    x = torch.zeros(1, 3, 112, 112, device=dev)
    torch.onnx.export(backbone, x, path, opset_version=17, input_names=["input.1"], output_names=["embedding"],
                      dynamic_axes={"input.1": {0: "batch"}, "embedding": {0: "batch"}}, dynamo=False)
    return path


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--config", required=True)
    cfg = {**DEFAULTS, **json.load(open(ap.parse_args().config))}
    if "WORLD_SIZE" in os.environ and int(os.environ["WORLD_SIZE"]) > 1:
        dist.init_process_group("nccl" if torch.cuda.is_available() else "gloo")
    local = int(os.environ.get("LOCAL_RANK", 0))
    dev = torch.device(f"cuda:{local}" if torch.cuda.is_available() else "cpu")
    if dev.type == "cuda":
        torch.cuda.set_device(dev)
    torch.manual_seed(cfg["seed"] + rank())
    np.random.seed(cfg["seed"] + rank())
    os.makedirs(cfg["out"], exist_ok=True)

    sub = np.load(cfg["subset"])
    recs, labels = sub["recs"], sub["labels"]
    classes = int(labels.max()) + 1
    log(f"{len(recs)} faces of {classes} people, {world()} process(es) on {dev}")

    data = Faces(cfg["rec"], recs, labels, cfg["aug"].get("jpeg", 0))
    sampler = torch.utils.data.DistributedSampler(data, shuffle=True, seed=cfg["seed"]) if dist.is_initialized() else None
    loader = torch.utils.data.DataLoader(data, batch_size=cfg["batch"], sampler=sampler, shuffle=sampler is None,
                                         num_workers=cfg["workers"], pin_memory=dev.type == "cuda", drop_last=True,
                                         persistent_workers=cfg["workers"] > 0)
    backbone = load_backbone(cfg["base_onnx"]).to(dev)
    head = (AdaFace if cfg["loss"] == "adaface" else ArcFace)(512, classes).to(dev)
    net = Net(backbone, head, cfg["freeze_bn"])

    last = os.path.join(cfg["out"], "last.pt")
    if not os.path.exists(last) and cfg["hf_repo"] and rank() == 0:
        pulled = sf.hf_pull(cfg["hf_repo"], "last.pt")
        if pulled:
            shutil.copy(pulled, last)
    if dist.is_initialized():
        dist.barrier()
    state = torch.load(last, map_location=dev, weights_only=False) if os.path.exists(last) else None
    if state:
        net.load_state_dict(state["net"])
        log(f"resumed at step {state['step']}")
    elif cfg["init_means"]:
        means_path = os.path.join(cfg["out"], "means.pt")
        if os.path.exists(means_path):
            means = torch.load(means_path, map_location=dev)
        else:
            plain = Faces(cfg["rec"], recs, labels, 0)
            ms = torch.utils.data.DistributedSampler(plain, shuffle=False) if dist.is_initialized() else None
            ml = torch.utils.data.DataLoader(plain, batch_size=256, sampler=ms, num_workers=cfg["workers"])
            log("averaging each person's embeddings for the head's starting point")
            means = class_means(backbone, ml, classes, dev)
            if rank() == 0:
                torch.save(means.cpu(), means_path)
        head.weight.data.copy_(means.to(dev))
    if dist.is_initialized():
        net = nn.parallel.DistributedDataParallel(net, device_ids=[local] if dev.type == "cuda" else None)
    core = net.module if dist.is_initialized() else net

    opt = torch.optim.SGD([
        {"params": core.backbone.parameters(), "lr": cfg["lr_backbone"], "base": cfg["lr_backbone"]},
        {"params": core.head.parameters(), "lr": cfg["lr_head"], "base": cfg["lr_head"]},
    ], momentum=0.9, weight_decay=cfg["weight_decay"])
    scaler = torch.amp.GradScaler(enabled=dev.type == "cuda")
    steps_per_epoch = len(loader)
    total = cfg["max_steps"] or cfg["epochs"] * steps_per_epoch
    step = 0
    if state:
        opt.load_state_dict(state["opt"])
        scaler.load_state_dict(state["scaler"])
        step = state["step"]

    def save(tag):
        if rank() != 0:
            return
        tmp = last + ".tmp"
        torch.save({"net": core.state_dict(), "opt": opt.state_dict(), "scaler": scaler.state_dict(), "step": step, "cfg": cfg}, tmp)
        os.replace(tmp, last)
        if cfg["hf_repo"]:
            try:
                sf.hf_push(last, cfg["hf_repo"], "last.pt", private=True, message=f"{tag} step {step}")
            except Exception as e:  # a failed upload must never stop training
                log("checkpoint upload failed:", e)
        log(f"saved {tag} at step {step}")

    saved_at = time.time()
    net.train()
    while step < total:
        epoch = step // steps_per_epoch
        if sampler is not None:
            sampler.set_epoch(epoch)
        for i, (x, y) in enumerate(loader):
            if epoch * steps_per_epoch + i < step:  # resuming mid-epoch
                continue
            x, y = x.to(dev, non_blocking=True), y.to(dev, non_blocking=True)
            x = gpu_augment(x, cfg["aug"])
            for g in opt.param_groups:
                g["lr"] = lr_at(step, total, cfg["warmup_steps"], g["base"])
            loss = F.cross_entropy(net(x, y), y)
            opt.zero_grad(set_to_none=True)
            scaler.scale(loss).backward()
            scaler.unscale_(opt)
            nn.utils.clip_grad_norm_(core.backbone.parameters(), 5.0)
            scaler.step(opt)
            scaler.update()
            step += 1
            if step % 100 == 0 or step == total:
                log(f"step {step}/{total} loss {loss.item():.3f} lr {opt.param_groups[0]['lr']:.5f}")
            if time.time() - saved_at > cfg["ckpt_minutes"] * 60:
                save("timed")
                saved_at = time.time()
            if step >= total:
                break
        save(f"epoch {epoch + 1}")
        if rank() == 0 and cfg["bins"]:
            log("verification:", evaluate(core.backbone, cfg["bins"], dev))
            net.train()
        if dist.is_initialized():
            dist.barrier()
    if rank() == 0:
        path = export(core.backbone, os.path.join(cfg["out"], "recognizer.onnx"), dev)
        log("exported", path, sf.sha256(path))
    if dist.is_initialized():
        dist.destroy_process_group()


if __name__ == "__main__":
    main()
