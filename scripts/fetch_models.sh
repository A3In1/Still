#!/usr/bin/env bash
# Puts the on-device models in src-tauri/resources/models (needed for `tauri dev`, tests and builds).
# Reuses ~/.insightface/models/buffalo_l when present; otherwise downloads buffalo_l.zip (~280 MB)
# once. OCR (~21 MB) and DINOv2 (~24 MB) come from Hugging Face. Every file is checked by SHA-256.
# Runs on macOS, Linux and Windows (Git Bash).
set -euo pipefail
cd "$(dirname "$0")/../src-tauri/resources/models"

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
want() {
  case "$1" in
    det_10g.onnx) echo 5838f7fe053675b1c7a08b633df49e7af5495cee0493c7dcf6697200b85b5b91 ;;
    w600k_r50.onnx) echo 4c06341c33c2ca1f86781dab0e829f88ad5b64be9fba56e56bc9ebdefc619e43 ;;
    2d106det.onnx) echo f001b856447c413801ef5c42091ed0cd516fcd21f2d6b79635b1e733a7109dbf ;;
    ocr_det.onnx) echo a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d ;;
    ocr_rec.onnx) echo da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092 ;;
    dinov2_small_q.onnx) echo 3afdc8bc63b50558d6e5770f5b799bb82455c2311183a2de43803f343a29d917 ;;
  esac
}
ok() { [ -f "$1" ] && [ "$(sha "$1")" = "$(want "$1")" ]; }

face=(det_10g.onnx w600k_r50.onnx 2d106det.onnx)
local_models="$HOME/.insightface/models/buffalo_l"
missing=()
for f in "${face[@]}"; do
  ok "$f" && continue
  if [ -f "$local_models/$f" ]; then cp "$local_models/$f" "$f"; fi
  ok "$f" || missing+=("$f")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "Downloading buffalo_l face models (~280 MB, first setup only)…"
  zip="$(mktemp -d)/buffalo_l.zip"
  curl -fL --retry 3 -o "$zip" https://github.com/deepinsight/insightface/releases/download/v0.7/buffalo_l.zip
  if command -v unzip >/dev/null; then
    unzip -o -j "$zip" "${missing[@]/#/*}" -d . >/dev/null
  else
    # Git Bash on Windows may lack unzip; Python's zipfile does the same job (flattened paths).
    py=$(command -v python3 || command -v python) || { echo "Need unzip or Python to unpack $zip" >&2; exit 1; }
    "$py" - "$zip" "${missing[@]}" <<'PY'
import os, sys, zipfile
archive, wanted = sys.argv[1], set(sys.argv[2:])
with zipfile.ZipFile(archive) as z:
    for name in z.namelist():
        base = os.path.basename(name)
        if base in wanted:
            with z.open(name) as src, open(base, "wb") as dst:
                dst.write(src.read())
PY
  fi
  rm -rf "$(dirname "$zip")"
fi

hf=https://huggingface.co
fetch() { ok "$1" || curl -fL --retry 3 -o "$1" "$2"; }
fetch ocr_det.onnx "$hf/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/main/inference.onnx"
fetch ocr_rec.onnx "$hf/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/main/inference.onnx"
fetch dinov2_small_q.onnx "$hf/Xenova/dinov2-small/resolve/main/onnx/model_quantized.onnx"

for f in "${face[@]}" ocr_det.onnx ocr_rec.onnx dinov2_small_q.onnx; do
  ok "$f" || { echo "Checksum mismatch: $f" >&2; exit 1; }
done
echo "Models ready in $(pwd)"
