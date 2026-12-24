# Face model training

Code and Kaggle notebooks for improving how Still groups people. The aim is fewer **splits** (one
person shown as several People) without more **merges** (two people in one group), on the photos
people actually have: small faces, blur, profiles, old JPEGs, children growing up.

Nothing here runs inside the app. The app keeps using the files listed in
`src-tauri/resources/models/manifest.json`; a new model reaches users only when a new manifest is
shipped (see "Shipping a model").

## Files

| File | What it is |
|---|---|
| `stillface.py` | Shared library. Runs the detector and recogniser exactly as `src-tauri/src/ml/face.rs` does (640-px letterbox, SCRFD decoding, ArcFace alignment, 112-px crops), mirrors the People grouping in `src-tauri/src/face_worker.rs` (stages A–C, the fit check, one face per photo, MIN_GROUP), and has the test-set readers, metrics, RecordIO reader and manifest writer. |
| `train_rec.py` | Fine-tunes the recogniser (`w600k_r50`): converted from the app's ONNX with onnx2torch, AdaFace or ArcFace head started from class means, hard-case augmentations on the GPU, DDP on 2 GPUs, timed checkpoints, ONNX export with the same input and output. |
| `train_det.py` | Fine-tunes the detector (`det_10g`) without mmdet: ATSS assignment, quality focal loss, DIoU box loss, 5-point loss, SCRFD-style crops. Exports the same 9 outputs. |
| `eval_faces.ipynb` | Test suite. Run it first, for the baseline and the held-out people. |
| `finetune_recognizer.ipynb` | Phase B. |
| `finetune_detector.ipynb` | Phase C, only if the test suite shows a detector or landmark problem. |
| `test_stillface.py` | `python3 -I training/test_stillface.py`: checks the grouping mirror, metrics, RecordIO and manifest code. |

If `face_worker.rs` changes its grouping, change `group_faces` in `stillface.py` to match, or the
threshold search will tune a different algorithm from the one users run.

## Order

1. **`eval_faces.ipynb` on today's models.** This alone may be enough: it searches the grouping
   thresholds (join, merge, leftover) for the lowest split rate that keeps the merge rate at or
   under 2%. If better thresholds fix most splits, ship them in the manifest with today's models,
   which needs no training and no re-scan.
2. **`finetune_recognizer.ipynb`**, then add its `recognizer.onnx` as a candidate in
   `eval_faces.ipynb`. Keep it only if grouping improves on held-out people and LFW-style accuracy
   doesn't fall.
3. **`finetune_detector.ipynb`** only if step 1 showed weak landmarks on profile or occluded faces.
   Still ignores faces under 48 px, so better tiny-face recall rarely changes People.

## Data and licences

Every public face set below is for **non-commercial research only**, and so is the starting model
(InsightFace buffalo_l). Read each licence before downloading, and keep fine-tuned weights in a
private Hugging Face repo unless the licences allow more.

| Set | Used for | Note |
|---|---|---|
| MS1MV3 / MS1M-RetinaFace (`train.rec`) | recogniser training, held-out grouping people | Built from MS-Celeb-1M, which Microsoft withdrew in 2019. Check you're comfortable using it. |
| Glint360K, WebFace4M | alternative training sets | WebFace needs an application; Glint360K is large (360k people). |
| LFW, CFP-FP, AgeDB-30, CALFW, CPLFW (`.bin`) | verification | The insightface packed versions. |
| TinyFace | real low-resolution faces | Optional. |
| WIDER FACE + RetinaFace labels | detector training and AP | WIDER val has no landmark labels. |
| WFLW test | 5-point landmark error | Subsets: pose, occlusion, blur and more. |
| IJB-B / IJB-C | not used | Need a NIST licence. |

## Compute

Kaggle's free GPUs are 2 × T4 with 4 CPU cores and 12-hour sessions. The CPU, not the GPU, limits
training speed, which is why `train_rec.py` does all but JPEG recompression on the GPU. The
recogniser notebook runs a 200-step speed test and prints hours per epoch before the real run; a
full MS1MV3 epoch (5.2M faces) takes far longer than the plan's 2–4 h estimate, so the default is a
subset of 20,000 people. Runs resume from `last.pt` (local, or the private HF repo when an
`HF_TOKEN` secret is set), so a session that ends can be continued in the next one.

Export stays fp32: fp16 ONNX models are often slower on ONNX Runtime's CPU provider, which is what
most users run.

## Shipping a model

`stillface.make_manifest` writes the app's `models/manifest.json`:

```json
{
  "version": "still-face-r1-<short hash>",
  "sha256": {"det_10g.onnx": "…", "w600k_r50.onnx": "…"},
  "url": "https://huggingface.co/<user>/<repo>/resolve/<commit>/{file}",
  "size": {"det_10g.onnx": 16923827, "w600k_r50.onnx": 174383860},
  "thresholds": {"join": 0.58, "merge": 0.6, "leftover": 0.48}
}
```

- **version** names the embedding space. A new recogniser needs a new version, and the app then
  re-scans every photo, so ship one only when a model is clearly better.
- **thresholds** is optional; any value left out keeps the app's built-in default. The names are
  those in `stillface.TUNING`; unknown names are rejected.
- **url** is optional. Without it the app uses the files bundled in the installer (today's
  behaviour). With it, the app downloads files that aren't bundled into its data folder, checks
  each against `sha256`, and only then uses them. Pin a commit in the URL, never `main`, so a
  later upload can't change what users get. A gated or private repo can't be downloaded by the
  app; the files must be public for that, which the licences above may not allow.
- File names stay `det_10g.onnx` and `w600k_r50.onnx` so the rest of the app is unchanged.
