"""Shared code for Still's face notebooks: the app's face pipeline in Python, the public test
suite, and a mirror of the app's People grouping.

Everything here mirrors the Rust code so numbers measured in a notebook hold in the app:
- detection, alignment and embedding: src-tauri/src/ml/face.rs and ml/mod.rs
- grouping stages A-C and the fit check: src-tauri/src/face_worker.rs (cluster_pending)
- thresholds: `TUNING` below; the app reads the same keys from the model manifest.

Only numpy and OpenCV are needed for most of it; onnxruntime, scikit-learn (HDBSCAN), scipy
(WIDER FACE ground truth) and huggingface_hub are imported where used.
"""
from __future__ import annotations

import hashlib
import io
import json
import math
import os
import pickle
import struct
from dataclasses import dataclass, field

import numpy as np

# ---------------------------------------------------------------------------------------------
# Thresholds. Keys and defaults match `Tuning` in src-tauri/src/ml/manifest.rs; a model manifest may override
# any of them under "thresholds". Similarities are cosines between unit vectors.
# ---------------------------------------------------------------------------------------------
TUNING = {
    "det_thresh": 0.65,       # detections kept at all
    "min_det": 0.7,           # weaker detections never seed groups
    "join": 0.6,              # stage A: a face joins an existing group
    "join_margin": 0.05,
    "merge": 0.6,             # stage B: two group averages are one person
    "leftover": 0.5,          # stage C: a left-over face joins the closest group
    "leftover_margin": 0.08,
    "min_fit": 0.35,          # fit check: a face this unlike the rest of its group leaves it
    "classify": 0.65,         # a face is recognised as a named person
    "classify_margin": 0.08,
    "rematch": 0.85,          # a re-scanned face keeps its identity
    "track": 0.70,            # the same face across frames of a Live Photo
    "track_overlap": 0.55,    # ... when the boxes also overlap
    "suggest": 0.5,           # People offers to merge two people this alike (not mirrored here)
}
MIN_FACE_PX = 48.0  # not model dependent: the app's quality gate
MIN_BLUR = 40.0
MIN_GROUP = 3
MAX_CLUSTER = 2048
DET_SIZE = 640
NMS = 0.4
MAX_FACES = 128
ARCFACE = np.array(
    [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]],
    dtype=np.float32,
)


def tuning(manifest: dict | None = None) -> dict:
    """TUNING with a manifest's "thresholds" applied (unknown keys are ignored, like the app)."""
    t = dict(TUNING)
    for k, v in ((manifest or {}).get("thresholds") or {}).items():
        if k in t and isinstance(v, (int, float)) and math.isfinite(v):
            t[k] = float(v)
    return t


def sha256(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def find_file(name: str, roots=("/kaggle/input", "/content", ".")) -> str | None:
    """First file called `name` under the given folders (Kaggle datasets have unpredictable paths)."""
    for root in roots:
        if not os.path.isdir(root):
            continue
        for dirpath, _, files in os.walk(root):
            if name in files:
                return os.path.join(dirpath, name)
    return None


def find_dir(name: str, roots=("/kaggle/input", "/content", ".")) -> str | None:
    """First folder called `name` under the given folders."""
    for root in roots:
        if not os.path.isdir(root):
            continue
        for dirpath, dirs, _ in os.walk(root):
            if name in dirs:
                return os.path.join(dirpath, name)
    return None


def resolve(path: str | None, kind: str = "file") -> str | None:
    """An absolute path as given, else the first file/folder with that name in the inputs."""
    if not path or os.path.isabs(path) and os.path.exists(path):
        return path
    return (find_file if kind == "file" else find_dir)(os.path.basename(path.rstrip("/")))


# The app's models today (src-tauri/resources/models/manifest.json).
BUFFALO_L = {
    "version": "buffalo-l-35270d6cd67b6898-oriented-rgb-max2048-v1",
    "url": "https://github.com/deepinsight/insightface/releases/download/v0.7/buffalo_l.zip",
    "sha256": {
        "det_10g.onnx": "5838f7fe053675b1c7a08b633df49e7af5495cee0493c7dcf6697200b85b5b91",
        "w600k_r50.onnx": "4c06341c33c2ca1f86781dab0e829f88ad5b64be9fba56e56bc9ebdefc619e43",
    },
}


def ensure_buffalo(dest: str = "/kaggle/working/buffalo_l") -> dict:
    """The app's current detector and recogniser, downloaded once and checked against its manifest."""
    import urllib.request
    import zipfile

    os.makedirs(dest, exist_ok=True)
    paths = {n: os.path.join(dest, n) for n in BUFFALO_L["sha256"]}
    if not all(os.path.exists(p) and sha256(p) == BUFFALO_L["sha256"][n] for n, p in paths.items()):
        zpath = os.path.join(dest, "buffalo_l.zip")
        urllib.request.urlretrieve(BUFFALO_L["url"], zpath)
        with zipfile.ZipFile(zpath) as z:
            for n in paths:
                member = next(m for m in z.namelist() if m.endswith(n))
                with z.open(member) as src, open(paths[n], "wb") as dst:
                    dst.write(src.read())
        os.remove(zpath)
    for n, p in paths.items():
        if sha256(p) != BUFFALO_L["sha256"][n]:
            raise RuntimeError(f"{n} does not match the app's checksum")
    return {"det": paths["det_10g.onnx"], "rec": paths["w600k_r50.onnx"]}


def run_logged(cmd: list, log_path: str | None = None) -> int:
    """Runs a command, printing its output as it comes (for torchrun inside a notebook)."""
    import subprocess

    log = open(log_path, "a") if log_path else None
    env = {**os.environ, "PYTHONUNBUFFERED": "1"}  # otherwise nothing shows until the run ends
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1, env=env)
    for line in proc.stdout:
        if "Warning" in line or "warn(" in line:
            continue
        print(line, end="", flush=True)
        if log:
            log.write(line)
            log.flush()
    if log:
        log.close()
    return proc.wait()


# ---------------------------------------------------------------------------------------------
# The app's pipeline (ml/face.rs)
# ---------------------------------------------------------------------------------------------
def _cv2():
    import cv2

    return cv2


def letterbox(img: np.ndarray, size: int = DET_SIZE):
    """Top-left letterbox into size×size, like face.rs detect(); returns (canvas, scale)."""
    cv2 = _cv2()
    h, w = img.shape[:2]
    ratio = h / w
    if ratio > 1:
        nw, nh = int(size / ratio), size
    else:
        nw, nh = size, int(size * ratio)
    nw, nh = max(nw, 1), max(nh, 1)
    canvas = np.zeros((size, size, 3), np.uint8)
    canvas[:nh, :nw] = cv2.resize(img, (nw, nh), interpolation=cv2.INTER_LINEAR)
    return canvas, nh / h


def anchor_centers(size: int = DET_SIZE, strides=(8, 16, 32), anchors: int = 2):
    """Per stride: (N*anchors, 2) anchor centres in the order SCRFD emits scores."""
    out = []
    for s in strides:
        cols = size // s
        ys, xs = np.mgrid[:cols, :cols]
        c = np.stack([xs.ravel() * s, ys.ravel() * s], 1).astype(np.float32)
        out.append(np.repeat(c, anchors, axis=0))
    return out


def iou_plus1(a: np.ndarray, b: np.ndarray) -> np.ndarray:
    """insightface's overlap with "+1" pixel areas, a: (4,), b: (N,4)."""
    area = lambda r: (r[..., 2] - r[..., 0] + 1) * (r[..., 3] - r[..., 1] + 1)
    w = np.maximum(np.minimum(a[2], b[:, 2]) - np.maximum(a[0], b[:, 0]) + 1, 0)
    h = np.maximum(np.minimum(a[3], b[:, 3]) - np.maximum(a[1], b[:, 1]) + 1, 0)
    inter = w * h
    return inter / (area(a) + area(b) - inter)


def decode_scrfd(outs, scale: float, thresh: float, size: int = DET_SIZE):
    """SCRFD's 9 outputs (3 scores, 3 boxes, 3 keypoint sets) -> (boxes N×4, scores N, kps N×5×2)."""
    boxes, scores, kpss = [], [], []
    for i, (stride, centers) in enumerate(zip((8, 16, 32), anchor_centers(size))):
        sc = np.asarray(outs[i]).reshape(-1)
        bb = np.asarray(outs[i + 3]).reshape(-1, 4) * stride
        kp = np.asarray(outs[i + 6]).reshape(-1, 10) * stride
        keep = sc >= thresh
        c = centers[keep]
        b = bb[keep]
        boxes.append(np.stack([c[:, 0] - b[:, 0], c[:, 1] - b[:, 1], c[:, 0] + b[:, 2], c[:, 1] + b[:, 3]], 1))
        k = kp[keep].reshape(-1, 5, 2) + c[:, None, :]
        kpss.append(k)
        scores.append(sc[keep])
    boxes = np.concatenate(boxes) / scale
    kpss = np.concatenate(kpss) / scale
    scores = np.concatenate(scores)
    order = np.argsort(-scores, kind="stable")
    kept = []
    for i in order:
        if all(iou_plus1(boxes[k], boxes[i : i + 1])[0] <= NMS for k in kept):
            kept.append(i)
        if len(kept) == MAX_FACES:
            break
    kept = np.array(kept, dtype=np.int64)
    return boxes[kept].reshape(-1, 4), scores[kept], kpss[kept].reshape(-1, 5, 2)


def _session(path: str, providers=None):
    import onnxruntime as ort

    opts = ort.SessionOptions()
    opts.log_severity_level = 3  # buffalo_l declares batch 1 but takes any batch; hide that warning
    if providers is None:
        avail = ort.get_available_providers()
        providers = [p for p in ("CUDAExecutionProvider", "CPUExecutionProvider") if p in avail]
    return ort.InferenceSession(path, sess_options=opts, providers=providers)


class Detector:
    """SCRFD det_10g (or a fine-tuned export with the same outputs), as the app runs it."""

    def __init__(self, path: str, thresh: float = TUNING["det_thresh"], providers=None):
        self.sess = _session(path, providers)
        self.input = self.sess.get_inputs()[0].name
        self.thresh = thresh

    def detect(self, rgb: np.ndarray, thresh: float | None = None):
        canvas, scale = letterbox(rgb)
        blob = ((canvas.astype(np.float32) - 127.5) / 128.0).transpose(2, 0, 1)[None]
        outs = self.sess.run(None, {self.input: blob})
        if len(outs) != 9:
            raise ValueError("Unexpected face detector outputs")
        return decode_scrfd(outs, scale, self.thresh if thresh is None else thresh)


def similarity(src: np.ndarray, dst: np.ndarray) -> np.ndarray:
    """Least-squares similarity (Umeyama, no reflection) as a forward 2×3 matrix (face.rs)."""
    src = np.asarray(src, np.float64)
    dst = np.asarray(dst, np.float64)
    ms, md = src.mean(0), dst.mean(0)
    s, d = src - ms, dst - md
    norm = (s ** 2).sum()
    a = (s[:, 0] * d[:, 0] + s[:, 1] * d[:, 1]).sum() / norm
    b = (s[:, 0] * d[:, 1] - s[:, 1] * d[:, 0]).sum() / norm
    return np.array(
        [[a, -b, md[0] - (a * ms[0] - b * ms[1])], [b, a, md[1] - (b * ms[0] + a * ms[1])]], np.float32
    )


def align(rgb: np.ndarray, kps: np.ndarray) -> np.ndarray:
    """112×112 crop aligned to the ArcFace template, zero border (cv2.warpAffine, as the app)."""
    cv2 = _cv2()
    return cv2.warpAffine(rgb, similarity(kps, ARCFACE), (112, 112), flags=cv2.INTER_LINEAR, borderValue=0)


def normalize(v: np.ndarray) -> np.ndarray:
    v = np.asarray(v, np.float32)
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-8)


class Recognizer:
    """w600k_r50 (or a fine-tuned export): 112×112 RGB -> unit 512-d vectors."""

    def __init__(self, path: str, providers=None):
        self.sess = _session(path, providers)
        self.input = self.sess.get_inputs()[0].name
        fixed = self.sess.get_inputs()[0].shape[0]
        self.batch = fixed if isinstance(fixed, int) and fixed > 0 else 256

    def raw(self, faces: np.ndarray) -> np.ndarray:
        out = []
        for i in range(0, len(faces), self.batch):
            x = ((faces[i : i + self.batch].astype(np.float32) - 127.5) / 127.5).transpose(0, 3, 1, 2)
            if self.batch != 256 and len(x) < self.batch:  # fixed-batch exports: pad
                pad = np.zeros((self.batch - len(x),) + x.shape[1:], np.float32)
                out.append(self.sess.run(None, {self.input: np.concatenate([x, pad])})[0][: len(x)])
            else:
                out.append(self.sess.run(None, {self.input: x})[0])
        return np.concatenate(out) if out else np.zeros((0, 512), np.float32)

    def embed(self, faces: np.ndarray, flip: bool = False) -> np.ndarray:
        """Unit vectors; `flip` averages each face with its mirror image (flip test)."""
        v = self.raw(faces)
        if flip:
            v = v + self.raw(faces[:, :, ::-1])
        return normalize(v)


def frontal(kps: np.ndarray) -> float:
    """face.rs: 1 / (1 + nose offset from the eye midpoint / eye gap)."""
    eye_mid = (kps[0] + kps[1]) / 2
    gap = max(float(np.linalg.norm(kps[0] - kps[1])), 1.0)
    return 1.0 / (1.0 + abs(kps[2, 0] - eye_mid[0]) / gap)


def sharpness(rgb: np.ndarray, box) -> float | None:
    """Variance of the Laplacian on the grey face crop at a 160-px short side (face.rs)."""
    cv2 = _cv2()
    h, w = rgb.shape[:2]
    x1, y1 = int(max(box[0], 0)), int(max(box[1], 0))
    x2, y2 = min(int(round(max(box[2], 0))), w), min(int(round(max(box[3], 0))), h)
    if x2 < x1 + 4 or y2 < y1 + 4:
        return None
    grey = cv2.cvtColor(rgb[y1:y2, x1:x2], cv2.COLOR_RGB2GRAY)
    side = min(grey.shape)
    if side > 160:
        f = 160 / side
        # The app shrinks with a triangle filter; INTER_AREA is OpenCV's closest antialiased match.
        grey = cv2.resize(grey, (round(grey.shape[1] * f), round(grey.shape[0] * f)), interpolation=cv2.INTER_AREA)
    return float(cv2.Laplacian(grey, cv2.CV_64F, ksize=1).var())


def faces_in_photo(det: Detector, rec: Recognizer, rgb: np.ndarray, t: dict = TUNING):
    """One photo through the app's pipeline: list of dicts with box, score, vector and gate flag."""
    boxes, scores, kpss = det.detect(rgb, t["det_thresh"])
    if len(boxes) == 0:
        return []
    vecs = rec.embed(np.stack([align(rgb, k) for k in kpss]))
    out = []
    for b, s, k, v in zip(boxes, scores, kpss, vecs):
        px = float(max(min(b[2] - b[0], b[3] - b[1]), 0))
        blur = sharpness(rgb, b)
        good = px >= MIN_FACE_PX and (blur is None or blur >= MIN_BLUR) and s >= t["min_det"]
        out.append({"box": b, "score": float(s), "kps": k, "vector": v, "face_px": px, "blur": blur, "good": good})
    return out


# ---------------------------------------------------------------------------------------------
# Recogniser test sets
# ---------------------------------------------------------------------------------------------
def load_bin(path: str):
    """insightface verification .bin (lfw, cfp_fp, agedb_30, calfw, cplfw): (N×112×112×3 RGB, issame)."""
    cv2 = _cv2()
    with open(path, "rb") as f:
        bins, issame = pickle.load(f, encoding="bytes")
    imgs = np.stack([cv2.cvtColor(cv2.imdecode(np.frombuffer(b, np.uint8), cv2.IMREAD_COLOR), cv2.COLOR_BGR2RGB) for b in bins])
    if imgs.shape[1:3] != (112, 112):
        imgs = np.stack([cv2.resize(i, (112, 112)) for i in imgs])
    return imgs, np.asarray(issame, bool)


def degrade(faces: np.ndarray, px: int) -> np.ndarray:
    """Down to px×px and back up: the low-resolution variant of a test set."""
    cv2 = _cv2()
    return np.stack(
        [cv2.resize(cv2.resize(f, (px, px), interpolation=cv2.INTER_AREA), (112, 112), interpolation=cv2.INTER_LINEAR) for f in faces]
    )


def verify(emb: np.ndarray, issame: np.ndarray, folds: int = 10):
    """Standard 10-fold verification accuracy on pairs (2i, 2i+1); returns (mean, std, mean threshold)."""
    sims = (emb[0::2] * emb[1::2]).sum(1)
    n = len(sims)
    idx = np.arange(n)
    thresholds = np.arange(-1, 1, 0.0025)
    accs, ths = [], []
    for k in range(folds):
        test = idx[k * n // folds : (k + 1) * n // folds]
        train = np.setdiff1d(idx, test)
        acc_train = [((sims[train] >= th) == issame[train]).mean() for th in thresholds]
        th = thresholds[int(np.argmax(acc_train))]
        accs.append(((sims[test] >= th) == issame[test]).mean())
        ths.append(th)
    return float(np.mean(accs)), float(np.std(accs)), float(np.mean(ths))


def tar_at_far(emb: np.ndarray, issame: np.ndarray, far: float = 1e-3) -> float:
    """True-accept rate at a false-accept rate, from the same pairs (rough on small sets)."""
    sims = (emb[0::2] * emb[1::2]).sum(1)
    neg = np.sort(sims[~issame])[::-1]
    k = max(int(far * len(neg)) - 1, 0)
    return float((sims[issame] > neg[k]).mean()) if len(neg) else float("nan")


def rank1(probe: np.ndarray, probe_ids, gallery: np.ndarray, gallery_ids) -> float:
    """Closed-set identification (TinyFace protocol: gallery may include distractors with id -1)."""
    gallery_ids = np.asarray(gallery_ids)
    hits = 0
    for i in range(0, len(probe), 1024):
        best = np.argmax(probe[i : i + 1024] @ gallery.T, axis=1)
        hits += int((gallery_ids[best] == np.asarray(probe_ids)[i : i + 1024]).sum())
    return hits / max(len(probe), 1)


# ---------------------------------------------------------------------------------------------
# Detector test sets
# ---------------------------------------------------------------------------------------------
def _overlaps(boxes: np.ndarray, gt: np.ndarray) -> np.ndarray:
    """IoU matrix with "+1" areas (the WIDER FACE toolbox's bbox_overlaps)."""
    ba = (boxes[:, 2] - boxes[:, 0] + 1) * (boxes[:, 3] - boxes[:, 1] + 1)
    ga = (gt[:, 2] - gt[:, 0] + 1) * (gt[:, 3] - gt[:, 1] + 1)
    iw = np.maximum(np.minimum(boxes[:, None, 2], gt[None, :, 2]) - np.maximum(boxes[:, None, 0], gt[None, :, 0]) + 1, 0)
    ih = np.maximum(np.minimum(boxes[:, None, 3], gt[None, :, 3]) - np.maximum(boxes[:, None, 1], gt[None, :, 1]) + 1, 0)
    inter = iw * ih
    return inter / (ba[:, None] + ga[None, :] - inter)


def _image_eval(pred, gt, ignore, iou):
    p = pred[:, :4].copy()
    g = gt.copy()
    p[:, 2:] += p[:, :2]
    g[:, 2:] += g[:, :2]
    ov = _overlaps(p, g)
    recall = np.zeros(len(gt))
    proposal = np.ones(len(pred))
    pred_recall = np.zeros(len(pred))
    for h in range(len(pred)):
        j = int(ov[h].argmax())
        if ov[h, j] >= iou:
            if ignore[j] == 0:
                recall[j] = -1
                proposal[h] = -1
            elif recall[j] == 0:
                recall[j] = 1
        pred_recall[h] = (recall == 1).sum()
    return pred_recall, proposal


def _img_pr(n, pred, proposal, pred_recall):
    pr = np.zeros((n, 2))
    for t in range(n):
        th = 1 - (t + 1) / n
        r = np.where(pred[:, 4] >= th)[0]
        if len(r):
            r = r[-1]
            pr[t, 0] = (proposal[: r + 1] == 1).sum()
            pr[t, 1] = pred_recall[r]
    return pr


def _voc_ap(rec, prec):
    mrec = np.concatenate(([0.0], rec, [1.0]))
    mpre = np.concatenate(([0.0], prec, [0.0]))
    for i in range(mpre.size - 1, 0, -1):
        mpre[i - 1] = max(mpre[i - 1], mpre[i])
    i = np.where(mrec[1:] != mrec[:-1])[0]
    return float(((mrec[i + 1] - mrec[i]) * mpre[i + 1]).sum())


def wider_ap(preds: dict, gt_dir: str, iou: float = 0.5, thresh_num: int = 1000) -> dict:
    """WIDER FACE val AP (Easy/Medium/Hard), a port of the official toolbox.

    preds: {"<event>/<image name without .jpg>": array N×5 of x, y, w, h, score}.
    gt_dir: folder with wider_face_val.mat and wider_{easy,medium,hard}_val.mat (eval_tools/ground_truth).
    Scores are min-max normalised across all images, as the toolbox does.
    """
    from scipy.io import loadmat

    gt = loadmat(os.path.join(gt_dir, "wider_face_val.mat"))
    events, files, boxes = gt["event_list"], gt["file_list"], gt["face_bbx_list"]
    allscores = np.concatenate([p[:, 4] for p in preds.values() if len(p)] or [np.zeros(1)])
    lo, hi = float(allscores.min()), float(allscores.max())
    norm = {k: np.c_[p[:, :4], (p[:, 4] - lo) / max(hi - lo, 1e-12)] if len(p) else p for k, p in preds.items()}
    out = {}
    for setting in ("easy", "medium", "hard"):
        keep = loadmat(os.path.join(gt_dir, f"wider_{setting}_val.mat"))["gt_list"]
        count = 0
        pr = np.zeros((thresh_num, 2))
        for e in range(len(events)):
            event = str(events[e][0][0])
            for j in range(len(files[e][0])):
                name = str(files[e][0][j][0][0])
                g = boxes[e][0][j][0].astype(np.float64)
                k = keep[e][0][j][0]
                p = norm.get(f"{event}/{name}", np.zeros((0, 5)))
                count += len(k)
                if len(g) == 0 or len(p) == 0:
                    continue
                p = p[np.argsort(-p[:, 4], kind="stable")]
                ignore = np.zeros(len(g))
                if len(k):
                    ignore[k.ravel().astype(np.int64) - 1] = 1
                pred_recall, proposal = _image_eval(p, g, ignore, iou)
                pr += _img_pr(thresh_num, p, proposal, pred_recall)
        prec = pr[:, 1] / np.maximum(pr[:, 0], 1e-12)
        rec = pr[:, 1] / max(count, 1)
        out[setting] = _voc_ap(rec, prec)
    return out


def parse_wflw(path: str):
    """WFLW list_98pt_rect_attr_*.txt -> list of (image, 98×2 points, box x1y1x2y2, attrs dict)."""
    names = ("pose", "expression", "illumination", "makeup", "occlusion", "blur")
    rows = []
    with open(path) as f:
        for line in f:
            v = line.split()
            if len(v) < 207:
                continue
            pts = np.array(v[:196], np.float32).reshape(98, 2)
            box = np.array(v[196:200], np.float32)
            attrs = dict(zip(names, map(int, v[200:206])))
            rows.append((v[206], pts, box, attrs))
    return rows


def wflw_five(pts98: np.ndarray) -> np.ndarray:
    """The detector's 5 points from WFLW's 98: pupils (96, 97), nose tip (54), mouth corners (76, 82)."""
    return pts98[[96, 97, 54, 76, 82]]


def nme_five(pred: np.ndarray, pts98: np.ndarray) -> float:
    """Mean 5-point error normalised by the outer eye corners (60, 72), WFLW's inter-ocular distance."""
    d = float(np.linalg.norm(pts98[60] - pts98[72]))
    return float(np.linalg.norm(pred - wflw_five(pts98), axis=1).mean() / max(d, 1e-6))


def parse_retinaface_labels(path: str):
    """RetinaFace's WIDER FACE label.txt -> {image: (boxes N×4 x1y1x2y2, kps N×5×2 or -1)}."""
    out, cur = {}, None
    with open(path) as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            if line.startswith("#"):
                cur = line[1:].strip()
                out[cur] = ([], [])
                continue
            v = [float(x) for x in line.split()]
            x, y, w, h = v[:4]
            out[cur][0].append([x, y, x + w, y + h])
            if len(v) >= 19:
                k = np.array(v[4:19], np.float32).reshape(5, 3)[:, :2]
            else:
                k = -np.ones((5, 2), np.float32)
            out[cur][1].append(k)
    return {k: (np.array(b, np.float32).reshape(-1, 4), np.array(p, np.float32).reshape(-1, 5, 2)) for k, (b, p) in out.items()}


# ---------------------------------------------------------------------------------------------
# insightface training data (MS1MV3, Glint360K, ...) in MXNet RecordIO, read without MXNet
# ---------------------------------------------------------------------------------------------
_MAGIC = 0xCED7230A


class RecReader:
    """train.rec + train.idx. Record 0's label [a, b] marks the image records 1..a-1."""

    def __init__(self, rec: str, idx: str | None = None):
        self.path = rec
        self.offsets = {}
        with open(idx or rec[:-4] + ".idx") as f:
            for line in f:
                k, v = line.split()
                self.offsets[int(k)] = int(v)
        self._f = None

    def _file(self):
        if self._f is None:  # opened lazily so each DataLoader worker gets its own handle
            self._f = open(self.path, "rb")
        return self._f

    def read(self, i: int):
        f = self._file()
        f.seek(self.offsets[i])
        data = b""
        while True:
            magic, lrec = struct.unpack("<II", f.read(8))
            if magic != _MAGIC:
                raise ValueError("Bad RecordIO magic")
            cflag, length = lrec >> 29, lrec & ((1 << 29) - 1)
            data += f.read(length)
            f.read((4 - length % 4) % 4)
            if cflag in (0, 3):
                break
        flag, label, _, _ = struct.unpack("<IfQQ", data[:24])
        body = data[24:]
        if flag > 0:
            labels = np.frombuffer(body[: 4 * flag], np.float32)
            body = body[4 * flag :]
            return labels, body
        return np.array([label], np.float32), body

    def image_indices(self):
        head, _ = self.read(0)
        if len(head) >= 1 and head[0] > 1:
            return list(range(1, int(head[0])))
        return sorted(k for k in self.offsets if k != 0)

    def label(self, i: int) -> int:
        return int(self.read(i)[0][0])

    def identities(self):
        """{identity: list of record indices}, from the identity records when the file has them
        (insightface layout: record 0's label [a, b]; records a..b-1 hold [first, end) image
        ranges), else by reading every image's label."""
        head, _ = self.read(0)
        out = {}
        if len(head) >= 2 and head[1] > head[0] > 1:
            a, b = int(head[0]), int(head[1])
            for ident, i in enumerate(range(a, b)):
                lab, _ = self.read(i)
                out[ident] = list(range(int(lab[0]), int(lab[1])))
            return out
        for i in self.image_indices():
            out.setdefault(self.label(i), []).append(i)
        return out


def build_subset(ids: dict, n_ids: int | None = None, min_imgs: int = 10, max_imgs: int | None = 80, exclude=(), seed: int = 0):
    """Picks training identities: those with at least `min_imgs` images, none in `exclude` (the
    eval notebook's held-out people), at most `n_ids` of them, at most `max_imgs` images each.
    Returns (record indices, contiguous labels, original identity per label)."""
    rng = np.random.default_rng(seed)
    exclude = set(int(x) for x in exclude)
    pool = sorted(i for i, recs in ids.items() if len(recs) >= min_imgs and i not in exclude)
    if n_ids and n_ids < len(pool):
        pool = sorted(rng.choice(pool, n_ids, replace=False).tolist())
    recs, labels = [], []
    for new, ident in enumerate(pool):
        r = list(ids[ident])
        if max_imgs and len(r) > max_imgs:
            r = sorted(rng.choice(r, max_imgs, replace=False).tolist())
        recs += r
        labels += [new] * len(r)
    return np.array(recs, np.int64), np.array(labels, np.int64), np.array(pool, np.int64)


def write_rec(path: str, items):
    """Writes (label, jpeg bytes) items as RecordIO with an insightface header (for tests and subsets)."""
    def record(f, flag, label, payload, extra=b""):
        data = struct.pack("<IfQQ", flag, label, 0, 0) + extra + payload
        pos = f.tell()
        f.write(struct.pack("<II", _MAGIC, len(data)))
        f.write(data)
        f.write(b"\0" * ((4 - len(data) % 4) % 4))
        return pos

    items = list(items)
    with open(path, "wb") as f, open(path[:-4] + ".idx", "w") as idx:
        head = np.array([len(items) + 1, len(items) + 1], np.float32).tobytes()
        idx.write(f"0\t{record(f, 2, 0.0, b'', head)}\n")
        for i, (label, payload) in enumerate(items, 1):
            idx.write(f"{i}\t{record(f, 0, float(label), payload)}\n")


# ---------------------------------------------------------------------------------------------
# The app's grouping (face_worker.rs cluster_pending), for a library with no saved groups yet
# ---------------------------------------------------------------------------------------------
@dataclass
class _Group:
    sum: np.ndarray
    mean: np.ndarray | None = None
    photos: set = field(default_factory=set)
    members: list = field(default_factory=list)  # (face index, good)

    def add(self, v, photo):
        self.photos.add(photo)
        self.sum = self.sum + v
        n = np.linalg.norm(self.sum)
        if n >= 0.01:
            self.mean = self.sum / n

    def join(self, i, v, photo, good, shape):
        self.photos.add(photo)
        self.members.append((i, good))
        if shape:
            self.add(v, photo)


def _hdbscan(x: np.ndarray) -> np.ndarray:
    if len(x) < 2:
        return -np.ones(len(x), np.int64)
    from sklearn.cluster import HDBSCAN

    return HDBSCAN(min_cluster_size=2, min_samples=2, metric="euclidean").fit_predict(x.astype(np.float64))


def _best_group(v, photo, groups, minimum, margin):
    best, best_s, second = None, -1.0, -1.0
    for gi, g in enumerate(groups):
        if g.mean is None or photo in g.photos:
            continue
        s = float(v @ g.mean)
        if best is None or s > best_s:
            second = best_s if best is not None else -1.0
            best, best_s = gi, s
        else:
            second = max(second, s)
    if best is not None and best_s >= minimum and best_s - second >= margin:
        return best
    return None


def _one_per_photo(members, vecs, photos):
    mean = normalize(vecs[members].sum(0))
    best = {}
    for i in members:
        s = float(vecs[i] @ mean)
        if photos[i] not in best or s > best[photos[i]][1]:
            best[photos[i]] = (i, s)
    return sorted(i for i, _ in best.values())


def _merge(groups, t):
    root = list(range(len(groups)))

    def find(i):
        while root[i] != i:
            i = root[i]
        return i

    pairs = []
    for i in range(len(groups)):
        for j in range(i + 1, len(groups)):
            if groups[i].mean is None or groups[j].mean is None:
                continue
            s = float(groups[i].mean @ groups[j].mean)
            if s >= t["merge"]:
                pairs.append((s, i, j))
    pairs.sort(key=lambda p: -p[0])
    for _, i, j in pairs:
        a, b = find(i), find(j)
        if a == b or groups[a].mean is None or groups[b].mean is None:
            continue
        if float(groups[a].mean @ groups[b].mean) < t["merge"] or groups[a].photos & groups[b].photos:
            continue
        a, b = min(a, b), max(a, b)
        moved = groups[b]
        groups[a].photos |= moved.photos
        groups[a].members += moved.members
        groups[a].sum = groups[a].sum + moved.sum
        groups[a].mean = normalize(groups[a].sum)
        groups[b] = _Group(sum=np.zeros_like(moved.sum))
        root[b] = a
    return [find(i) for i in range(len(groups))]


def _misfits(members, vecs, min_fit):
    any_good = any(g for _, g in members)
    counted = [g or not any_good for _, g in members]
    total = sum((vecs[i] for (i, _), c in zip(members, counted) if c), np.zeros(vecs.shape[1], np.float32))
    out = []
    for k, ((i, _), c) in enumerate(zip(members, counted)):
        rest = total - vecs[i] if c else total
        n = np.linalg.norm(rest)
        if n >= 0.01 and float(rest @ vecs[i]) / n < min_fit:
            out.append(k)
    return out


def group_faces(vecs: np.ndarray, photos=None, good=None, t: dict = TUNING, max_cluster: int = MAX_CLUSTER, progress=None) -> np.ndarray:
    """Group labels (-1 = no group) the app would give these faces in a fresh library.

    vecs: unit vectors in the order the app sees them (it takes newest faces first).
    photos: photo id per face (faces of one photo never share a group); default one photo each.
    good: passes the quality gate (only good faces seed groups or shape averages); default all.
    """
    vecs = normalize(vecs)
    n = len(vecs)
    photos = np.arange(n) if photos is None else np.asarray(photos)
    good = np.ones(n, bool) if good is None else np.asarray(good, bool)
    chosen = [None] * n
    groups: list[_Group] = []
    waiting = [i for i in range(n) if good[i]]
    while waiting:
        rest = []
        for i in waiting:  # stage A: join a group made earlier in this run
            g = _best_group(vecs[i], photos[i], groups, t["join"], t["join_margin"])
            if g is None:
                rest.append(i)
            else:
                groups[g].join(i, vecs[i], photos[i], True, True)
                chosen[i] = g
        if len(rest) < 2:
            break
        chunk, waiting = rest[:max_cluster], rest[max_cluster:]
        labels = _hdbscan(vecs[chunk])
        by_label = {}
        for i, lab in zip(chunk, labels):
            if lab >= 0:
                by_label.setdefault(int(lab), []).append(i)
        for lab in sorted(by_label):
            faces = _one_per_photo(by_label[lab], vecs, photos)
            if len(faces) < MIN_GROUP:
                continue
            g = _Group(sum=np.zeros(vecs.shape[1], np.float32))
            for i in faces:
                g.join(i, vecs[i], photos[i], True, True)
                chosen[i] = len(groups)
            if g.mean is not None:
                groups.append(g)
            else:
                for i in faces:
                    chosen[i] = None
        if progress:
            progress(n - len(waiting), n)
    roots = _merge(groups, t)  # stage B
    alive = [i for i in range(len(groups)) if roots[i] == i and groups[i].mean is not None]
    remap = {old: new for new, old in enumerate(alive)}
    live = [groups[i] for i in alive]
    chosen = [None if c is None else remap.get(roots[c]) for c in chosen]
    for i in range(n):  # stage C: every face still without a group tries once, without shaping
        if chosen[i] is None:
            g = _best_group(vecs[i], photos[i], live, t["leftover"], t["leftover_margin"])
            if g is not None:
                live[g].join(i, vecs[i], photos[i], bool(good[i]), False)
                chosen[i] = g
    for gi, g in enumerate(live):  # fit check; every group here is new, so a small one dissolves
        out = set(_misfits(g.members, vecs, t["min_fit"]))
        dissolve = len(g.members) - len(out) < MIN_GROUP
        for k, (i, _) in enumerate(g.members):
            if k in out or dissolve:
                chosen[i] = None
    labels = np.array([-1 if c is None else c for c in chosen], np.int64)
    # Groups that end below MIN_GROUP faces are not shown as people.
    ids, counts = np.unique(labels[labels >= 0], return_counts=True)
    for gid, c in zip(ids, counts):
        if c < MIN_GROUP:
            labels[labels == gid] = -1
    return labels


def grouping_metrics(labels: np.ndarray, ids: np.ndarray) -> dict:
    """How well groups match people. The user's complaint is `split_rate`.

    split_rate: share of people (with any grouped face) who lead more than one group.
    groups_per_person: groups each such person leads, on average (1.0 is perfect).
    merge_rate: share of groups holding faces of more than one person.
    impurity: share of grouped faces sitting in a group led by someone else.
    coverage: share of faces in any group. bcubed_*: per-face precision/recall over all faces,
    with ungrouped faces counted as groups of one.
    """
    labels, ids = np.asarray(labels), np.asarray(ids)
    grouped = labels >= 0
    leaders, impure, wrong = {}, 0, 0
    groups = np.unique(labels[grouped])
    for g in groups:
        members = ids[labels == g]
        vals, counts = np.unique(members, return_counts=True)
        lead = vals[np.argmax(counts)]
        leaders.setdefault(lead, []).append(g)
        impure += len(vals) > 1
        wrong += len(members) - counts.max()
    people = np.unique(ids[grouped])
    led = [len(leaders.get(p, [])) for p in people]
    # BCubed over every face; an ungrouped face is its own cluster
    cl = np.where(grouped, labels, -(np.arange(len(labels)) + 2))
    prec = rec = 0.0
    for i in range(len(labels)):
        same_c = cl == cl[i]
        same_p = ids == ids[i]
        both = (same_c & same_p).sum()
        prec += both / same_c.sum()
        rec += both / same_p.sum()
    prec /= max(len(labels), 1)
    rec /= max(len(labels), 1)
    return {
        "faces": int(len(labels)),
        "people": int(len(np.unique(ids))),
        "groups": int(len(groups)),
        "coverage": float(grouped.mean()) if len(labels) else 0.0,
        "split_rate": float(np.mean([c > 1 for c in led])) if led else 0.0,
        "groups_per_person": float(np.mean([c for c in led if c])) if any(led) else 0.0,
        "merge_rate": float(impure / max(len(groups), 1)),
        "impurity": float(wrong / max(grouped.sum(), 1)),
        "bcubed_precision": float(prec),
        "bcubed_recall": float(rec),
        "bcubed_f": float(2 * prec * rec / max(prec + rec, 1e-12)),
    }


def sweep(vecs, ids, photos=None, good=None, grid=None, base: dict = TUNING, max_merge_rate: float = 0.02):
    """Tries threshold sets and returns (rows, best): best has the lowest split rate among sets whose
    merge rate stays at or under `max_merge_rate` (merging two people is worse than a split)."""
    grid = grid or [
        {"join": j, "merge": m, "leftover": l}
        for j in (0.5, 0.55, 0.6, 0.65)
        for m in (0.5, 0.55, 0.6, 0.65)
        for l in (0.4, 0.45, 0.5, 0.55)
        if l <= j
    ]
    rows = []
    for g in grid:
        t = {**base, **g}
        m = grouping_metrics(group_faces(vecs, photos, good, t), ids)
        rows.append({**g, **m})
    ok = [r for r in rows if r["merge_rate"] <= max_merge_rate] or rows
    # Ties go to the set closest to the thresholds in use, so nothing changes without a reason.
    best = min(ok, key=lambda r: (r["split_rate"], -r["bcubed_f"], sum(abs(r[k] - base[k]) for k in ("join", "merge", "leftover"))))
    return rows, best


# ---------------------------------------------------------------------------------------------
# Hugging Face and the model manifest
# ---------------------------------------------------------------------------------------------
def hf_token():
    """HF token from Kaggle or Colab secrets, else HF_TOKEN; None when not set (pushing is skipped)."""
    try:
        from kaggle_secrets import UserSecretsClient  # type: ignore

        return UserSecretsClient().get_secret("HF_TOKEN")
    except Exception:
        pass
    try:
        from google.colab import userdata  # type: ignore

        return userdata.get("HF_TOKEN")
    except Exception:
        pass
    return os.environ.get("HF_TOKEN")


def hf_push(local: str, repo_id: str, path_in_repo: str | None = None, private: bool = True, token=None, message: str = "checkpoint"):
    """Uploads a file to a (by default private) Hugging Face model repo, creating it if needed."""
    from huggingface_hub import HfApi

    api = HfApi(token=token or hf_token())
    api.create_repo(repo_id, private=private, exist_ok=True)
    return api.upload_file(path_or_fileobj=local, path_in_repo=path_in_repo or os.path.basename(local), repo_id=repo_id, commit_message=message)


def hf_pull(repo_id: str, filename: str, token=None):
    """A file from a Hugging Face repo, or None when the repo or file isn't there yet."""
    from huggingface_hub import hf_hub_download

    try:
        return hf_hub_download(repo_id, filename, token=token or hf_token())
    except Exception:
        return None


def make_manifest(version: str, files: dict, thresholds: dict | None = None, url: str | None = None, sizes: dict | None = None) -> dict:
    """The app's models/manifest.json. `files` maps file name -> local path (hashed here).

    version: the embedding-space id; changing it makes the app re-scan every photo.
    url: where the app downloads the files, with "{file}" standing for the name, e.g.
    https://huggingface.co/<user>/<repo>/resolve/<commit>/{file} (pin a commit, not "main").
    """
    m = {"version": version, "sha256": {name: sha256(p) for name, p in files.items()}}
    if url:
        if "{file}" not in url:
            raise ValueError('url must contain "{file}"')
        m["url"] = url
        m["size"] = sizes or {name: os.path.getsize(p) for name, p in files.items()}
    if thresholds:
        unknown = set(thresholds) - set(TUNING)
        if unknown:
            raise ValueError(f"unknown thresholds: {sorted(unknown)}")
        m["thresholds"] = {k: round(float(v), 4) for k, v in thresholds.items()}
    return m


def save_json(obj, path: str):
    with open(path, "w") as f:
        json.dump(obj, f, indent=2)
    return path
