"""Fine-tunes the face detector (SCRFD det_10g, which also gives the 5 alignment points) for Still.
Launched by finetune_detector.ipynb:

    torchrun --nproc_per_node=2 train_det.py --config det_config.json

This avoids SCRFD's official mmdet 2.x code, which needs an old PyTorch/CUDA that Kaggle no longer
has: the app's ONNX model is converted to PyTorch and trained with SCRFD's own recipe re-written
here: ATSS anchor assignment, quality focal loss on scores, DIoU on boxes, smooth L1 on the
5 points. The export keeps det_10g's 9 outputs, so the app's decoder (ml/face.rs) is unchanged.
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
from train_rec import log, lr_at, rank, world  # noqa: E402

STRIDES = (8, 16, 32)
ANCHOR_SIZES = ((16, 32), (64, 128), (256, 512))  # SCRFD-10G: base 16/64/256, scales 1 and 2
SIZE = sf.DET_SIZE
DEFAULTS = {
    "images": None,          # WIDER_train/images
    "labels": None,          # RetinaFace's train/label.txt (boxes + 5 points)
    "base_onnx": None,       # the app's det_10g.onnx
    "out": "/kaggle/working/det_run",
    "epochs": 20,
    "batch": 8,              # per GPU, at 640×640
    "lr": 0.002,
    "weight_decay": 5e-4,
    "warmup_steps": 300,
    "workers": 2,
    "aug": {"crop_scales": [0.3, 0.45, 0.6, 0.8, 1.0], "flip": 0.5, "color": 0.5, "blur": 0.2, "dark": 0.2, "rotate": 0.0, "max_degrees": 15},
    "loss_weights": {"score": 1.0, "box": 2.0, "kps": 0.1},
    "min_box": 2,            # ignore faces smaller than this after resizing (px)
    "ckpt_minutes": 30,
    "hf_repo": None,
    "max_steps": None,
    "seed": 0,
}


def anchors():
    """(N,2) centres, (N,4) anchor boxes, (N,) stride and level, in det_10g's output order."""
    centers, boxes, strides, levels = [], [], [], []
    for lvl, (s, sizes) in enumerate(zip(STRIDES, ANCHOR_SIZES)):
        c = sf.anchor_centers(SIZE, (s,))[0]
        half = np.tile(np.array(sizes, np.float32) / 2, len(c) // 2)
        centers.append(c)
        boxes.append(np.stack([c[:, 0] - half, c[:, 1] - half, c[:, 0] + half, c[:, 1] + half], 1))
        strides.append(np.full(len(c), s, np.float32))
        levels.append(np.full(len(c), lvl))
    return [torch.from_numpy(np.concatenate(x)) for x in (centers, boxes, strides, levels)]


def split_outputs(outs, batch):
    """det_10g run on a batch lays outputs out as (H, W, B, anchors, C); returns per-image
    scores (B,N), boxes (B,N,4) and points (B,N,10), concatenated over the 3 strides."""
    res = []
    for kind in range(3):
        parts = []
        for lvl, s in enumerate(STRIDES):
            t = outs[kind * 3 + lvl]
            h = SIZE // s
            c = t.shape[-1]
            parts.append(t.reshape(h, h, batch, 2, c).permute(2, 0, 1, 3, 4).reshape(batch, h * h * 2, c))
        res.append(torch.cat(parts, 1))
    return res[0].squeeze(-1), res[1], res[2]


def box_iou(a, b):
    lt = torch.max(a[:, None, :2], b[None, :, :2])
    rb = torch.min(a[:, None, 2:], b[None, :, 2:])
    inter = (rb - lt).clamp(min=0).prod(-1)
    area = lambda r: (r[:, 2] - r[:, 0]).clamp(min=0) * (r[:, 3] - r[:, 1]).clamp(min=0)  # noqa: E731
    return inter / (area(a)[:, None] + area(b)[None, :] - inter).clamp(min=1e-6)


def atss(abox, centers, levels, gt, topk=9):
    """ATSS: per face, the 9 nearest anchors on each level are candidates; those above the mean+std
    of their IoUs with the face, and centred inside it, are positives. Returns face index per
    anchor (-1 = background)."""
    n = len(abox)
    assigned = torch.full((n,), -1, dtype=torch.long)
    if len(gt) == 0:
        return assigned
    iou = box_iou(abox, gt)  # N×G
    gc = (gt[:, :2] + gt[:, 2:]) / 2
    dist_ = torch.cdist(centers, gc)  # N×G
    cand = []
    for lvl in range(len(STRIDES)):
        idx = (levels == lvl).nonzero().flatten()
        k = min(topk, len(idx))
        cand.append(idx[dist_[idx].topk(k, dim=0, largest=False).indices])  # k×G
    cand = torch.cat(cand)  # (3k)×G
    g = torch.arange(len(gt))
    ciou = iou[cand, g[None, :].expand_as(cand)]
    thr = ciou.mean(0) + ciou.std(0)
    inside = (centers[cand][..., 0] > gt[None, :, 0]) & (centers[cand][..., 0] < gt[None, :, 2]) & \
             (centers[cand][..., 1] > gt[None, :, 1]) & (centers[cand][..., 1] < gt[None, :, 3])
    pos = (ciou >= thr[None, :]) & inside
    best = torch.full((n,), -1.0)
    for j in range(len(gt)):
        a = cand[pos[:, j], j]
        better = iou[a, j] > best[a]
        assigned[a[better]] = j
        best[a[better]] = iou[a[better], j]
    return assigned


class Wider(torch.utils.data.Dataset):
    """WIDER FACE train with RetinaFace's 5-point labels, cropped and augmented SCRFD's way."""

    def __init__(self, images, labels, aug, min_box):
        self.images, self.aug, self.min_box = images, aug, min_box
        self.items = [(k, v) for k, v in sf.parse_retinaface_labels(labels).items() if len(v[0])]

    def __len__(self):
        return len(self.items)

    def __getitem__(self, i):
        name, (boxes, kps) = self.items[i]
        img = cv2.cvtColor(cv2.imread(os.path.join(self.images, name)), cv2.COLOR_BGR2RGB)
        boxes, kps = boxes.copy(), kps.copy()
        valid = (kps >= 0).all(axis=(1, 2))
        a, rng = self.aug, np.random
        h, w = img.shape[:2]
        # random square crop of a fraction of the short side (larger than the image is padded)
        side = int(min(h, w) * rng.choice(a["crop_scales"]))
        x0, y0 = rng.randint(0, max(w - side, 0) + 1), rng.randint(0, max(h - side, 0) + 1)
        crop = np.zeros((side, side, 3), np.uint8)
        piece = img[y0 : y0 + side, x0 : x0 + side]
        crop[: piece.shape[0], : piece.shape[1]] = piece
        boxes -= [x0, y0, x0, y0]
        kps -= [x0, y0]
        c = (boxes[:, :2] + boxes[:, 2:]) / 2
        keep = (c >= 0).all(1) & (c < side).all(1)
        boxes, kps, valid = boxes[keep], kps[keep], valid[keep]
        scale = SIZE / side
        img = cv2.resize(crop, (SIZE, SIZE), interpolation=cv2.INTER_LINEAR)
        boxes = np.clip(boxes * scale, 0, SIZE - 1)
        kps = kps * scale
        if a.get("rotate") and rng.rand() < a["rotate"]:
            deg = rng.uniform(-a["max_degrees"], a["max_degrees"])
            m = cv2.getRotationMatrix2D((SIZE / 2, SIZE / 2), deg, 1.0)
            img = cv2.warpAffine(img, m, (SIZE, SIZE), borderValue=0)
            corners = np.stack([boxes[:, [0, 1]], boxes[:, [2, 1]], boxes[:, [0, 3]], boxes[:, [2, 3]]], 1)
            corners = corners @ m[:, :2].T + m[:, 2]
            # the box of the rotated box is loose: shrink it halfway back towards the original size
            lo, hi = corners.min(1), corners.max(1)
            ctr, half = (lo + hi) / 2, (boxes[:, 2:] - boxes[:, :2] + (hi - lo)) / 4
            boxes = np.clip(np.concatenate([ctr - half, ctr + half], 1), 0, SIZE - 1)
            kps = kps @ m[:, :2].T + m[:, 2]
        if a.get("flip") and rng.rand() < a["flip"]:
            img = img[:, ::-1].copy()
            boxes = np.stack([SIZE - 1 - boxes[:, 2], boxes[:, 1], SIZE - 1 - boxes[:, 0], boxes[:, 3]], 1)
            kps = kps[:, [1, 0, 2, 4, 3]]  # eyes and mouth corners swap sides
            kps[..., 0] = SIZE - 1 - kps[..., 0]
        big = ((boxes[:, 2:] - boxes[:, :2]) >= self.min_box).all(1)
        boxes, kps, valid = boxes[big], kps[big], valid[big]
        img = img.astype(np.float32)
        if a.get("color") and rng.rand() < a["color"]:
            img = img * rng.uniform(0.6, 1.4) + rng.uniform(-25, 25)
            grey = img.mean(2, keepdims=True)
            img = grey + (img - grey) * rng.uniform(0.6, 1.4)
        if a.get("dark") and rng.rand() < a["dark"]:  # low light: darker, noisier
            img = 255 * (np.clip(img, 0, 255) / 255) ** rng.uniform(1.5, 3.0) + rng.normal(0, 4, img.shape)
        if a.get("blur") and rng.rand() < a["blur"]:
            img = cv2.GaussianBlur(img, (0, 0), rng.uniform(0.5, 2.0))
        img = np.clip(img, 0, 255).astype(np.uint8)
        return torch.from_numpy(img.transpose(2, 0, 1).copy()), torch.from_numpy(boxes.astype(np.float32)), \
            torch.from_numpy(kps.astype(np.float32)), torch.from_numpy(valid)


def collate(batch):
    return torch.stack([b[0] for b in batch]), [b[1] for b in batch], [b[2] for b in batch], [b[3] for b in batch]


def diou_loss(p, t):
    iou = torch.diag(box_iou(p, t)) if len(p) else p.new_zeros(0)
    pc, tc = (p[:, :2] + p[:, 2:]) / 2, (t[:, :2] + t[:, 2:]) / 2
    enc = torch.max(p[:, 2:], t[:, 2:]) - torch.min(p[:, :2], t[:, :2])
    return 1 - iou + ((pc - tc) ** 2).sum(1) / ((enc ** 2).sum(1) + 1e-6)


def losses(outs, boxes, kps, valid, anc, w):
    centers, abox, strides, levels = anc
    b = len(boxes)
    scores, dists, kpd = split_outputs(outs, b)
    scores = scores.float().clamp(1e-6, 1 - 1e-6)
    dists, kpd = dists.float(), kpd.float()
    dev = scores.device
    target = torch.zeros_like(scores)
    box_l, kps_l, npos = [], [], 0
    for i in range(b):
        gt = boxes[i].to(dev)
        assigned = atss(abox, centers, levels, boxes[i]).to(dev)
        pos = (assigned >= 0).nonzero().flatten()
        npos += len(pos)
        if not len(pos):
            continue
        c, s = centers.to(dev)[pos], strides.to(dev)[pos, None]
        d = dists[i, pos] * s
        pred = torch.cat([c - d[:, :2], c + d[:, 2:]], 1)
        g = gt[assigned[pos]]
        with torch.no_grad():
            target[i, pos] = torch.diag(box_iou(pred.detach(), g)).clamp(0, 1)
        box_l.append((diou_loss(pred, g) * target[i, pos]).sum())
        ok = valid[i].to(dev)[assigned[pos]]
        if ok.any():
            kt = (kps[i].to(dev)[assigned[pos][ok]] - c[ok, None, :]) / s[ok, None]
            kps_l.append(F.smooth_l1_loss(kpd[i, pos[ok]].view(-1, 5, 2), kt, reduction="sum", beta=1 / 9) / 10)
    npos_t = torch.tensor(float(max(npos, 1)), device=dev)
    if dist.is_initialized():
        dist.all_reduce(npos_t)
        npos_t /= world()
    qfl = F.binary_cross_entropy(scores, target, reduction="none") * (scores - target).abs().pow(2)
    norm_box = target.sum().clamp(min=1)
    total = w["score"] * qfl.sum() / npos_t
    if box_l:
        total = total + w["box"] * torch.stack(box_l).sum() / norm_box
    if kps_l:
        total = total + w["kps"] * torch.stack(kps_l).sum() / npos_t
    return total, npos


def export(model, path, dev):
    """Same contract as det_10g: input.1 1×3×H×W (640 in the app) -> 9 outputs in the same order."""
    model.eval()
    x = torch.zeros(1, 3, SIZE, SIZE, device=dev)
    names = [f"{k}_{s}" for k in ("score", "bbox", "kps") for s in STRIDES]
    torch.onnx.export(model, x, path, opset_version=17, input_names=["input.1"], output_names=names, dynamo=False)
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

    from onnx2torch import convert

    model = convert(cfg["base_onnx"]).to(dev)
    data = Wider(cfg["images"], cfg["labels"], cfg["aug"], cfg["min_box"])
    sampler = torch.utils.data.DistributedSampler(data, shuffle=True, seed=cfg["seed"]) if dist.is_initialized() else None
    loader = torch.utils.data.DataLoader(data, batch_size=cfg["batch"], sampler=sampler, shuffle=sampler is None, collate_fn=collate,
                                         num_workers=cfg["workers"], pin_memory=dev.type == "cuda", drop_last=True,
                                         persistent_workers=cfg["workers"] > 0)
    log(f"{len(data)} training photos, {world()} process(es) on {dev}")
    anc = anchors()
    last = os.path.join(cfg["out"], "last.pt")
    if not os.path.exists(last) and cfg["hf_repo"] and rank() == 0:
        pulled = sf.hf_pull(cfg["hf_repo"], "det_last.pt")
        if pulled:
            shutil.copy(pulled, last)
    if dist.is_initialized():
        dist.barrier()
    state = torch.load(last, map_location=dev, weights_only=False) if os.path.exists(last) else None
    if state:
        model.load_state_dict(state["model"])
    net = nn.parallel.DistributedDataParallel(model, device_ids=[local] if dev.type == "cuda" else None) if dist.is_initialized() else model
    opt = torch.optim.SGD(model.parameters(), lr=cfg["lr"], momentum=0.9, weight_decay=cfg["weight_decay"])
    scaler = torch.amp.GradScaler(enabled=dev.type == "cuda")
    step = 0
    if state:
        opt.load_state_dict(state["opt"])
        scaler.load_state_dict(state["scaler"])
        step = state["step"]
        log(f"resumed at step {step}")
    steps_per_epoch = len(loader)
    total = cfg["max_steps"] or cfg["epochs"] * steps_per_epoch

    def save(tag):
        if rank() != 0:
            return
        torch.save({"model": model.state_dict(), "opt": opt.state_dict(), "scaler": scaler.state_dict(), "step": step, "cfg": cfg}, last + ".tmp")
        os.replace(last + ".tmp", last)
        if cfg["hf_repo"]:
            try:
                sf.hf_push(last, cfg["hf_repo"], "det_last.pt", private=True, message=f"{tag} step {step}")
            except Exception as e:
                log("checkpoint upload failed:", e)
        log(f"saved {tag} at step {step}")

    saved_at = time.time()
    net.train()
    while step < total:
        epoch = step // steps_per_epoch
        if sampler is not None:
            sampler.set_epoch(epoch)
        for i, (x, boxes, kps, valid) in enumerate(loader):
            if epoch * steps_per_epoch + i < step:
                continue
            x = (x.to(dev, non_blocking=True).float() - 127.5) / 128.0
            for g in opt.param_groups:
                g["lr"] = lr_at(step, total, cfg["warmup_steps"], cfg["lr"])
            with torch.autocast(device_type=dev.type, enabled=dev.type == "cuda", dtype=torch.float16):
                outs = net(x)
            loss, npos = losses(outs, boxes, kps, valid, anc, cfg["loss_weights"])
            opt.zero_grad(set_to_none=True)
            scaler.scale(loss).backward()
            scaler.unscale_(opt)
            nn.utils.clip_grad_norm_(model.parameters(), 10.0)
            scaler.step(opt)
            scaler.update()
            step += 1
            if step % 50 == 0 or step == total:
                log(f"step {step}/{total} loss {loss.item():.3f} positives {npos} lr {opt.param_groups[0]['lr']:.5f}")
            if time.time() - saved_at > cfg["ckpt_minutes"] * 60:
                save("timed")
                saved_at = time.time()
            if step >= total:
                break
        save(f"epoch {epoch + 1}")
        if dist.is_initialized():
            dist.barrier()
    if rank() == 0:
        path = export(model, os.path.join(cfg["out"], "detector.onnx"), dev)
        log("exported", path, sf.sha256(path))
    if dist.is_initialized():
        dist.destroy_process_group()


if __name__ == "__main__":
    main()
