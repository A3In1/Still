# Third-Party Notices

Still's own source code is not yet under an open-source license (all rights reserved). The components below keep their own licenses.

## Fonts

Both fonts are bundled, so neither the app nor the website fetches fonts from another server.

| Font | Where | Version | License | Link |
|---|---|---|---|---|
| Inter (variable, via `@fontsource-variable/inter`) | the app, the fallback face on Windows and Linux | 5.3.2 | SIL Open Font License 1.1 | https://github.com/rsms/inter/blob/master/LICENSE.txt |
| Nunito (variable, Latin and Latin Extended subsets, via `@fontsource-variable/nunito`) | the website (`site/fonts/`, license in `site/fonts/OFL-Nunito.txt`) | 5.3.1 | SIL Open Font License 1.1 | https://github.com/googlefonts/nunito/blob/main/OFL.txt |

## On-device model runtime

Models run inside the app through ONNX Runtime (no Python, no subprocess).

| Component | Version | License | Link |
|---|---|---|---|
| ONNX Runtime (prebuilt, linked by `ort`) | 1.31 | MIT | https://github.com/microsoft/onnxruntime/blob/main/LICENSE |
| ort (Rust bindings) | 2.0.0-rc.15 | MIT OR Apache-2.0 | https://github.com/pykeio/ort |
| hdbscan-rs | 0.6.1 | MIT OR Apache-2.0 | https://github.com/JasonLovesDoggo/hdbscan-rs |
| Face pre/post-processing ported from insightface (code) | 0.7 | MIT | https://github.com/deepinsight/insightface |

## Place names

| Component | Version | License | Link |
|---|---|---|---|
| GeoNames city list, packed into `src-tauri/src/places.bin` (from the reverse_geocoder 4.1.1 crate) | 144,561 places | CC BY 4.0 | https://www.geonames.org |

## Vendored libraries

| Component | Where | Version | License | Link |
|---|---|---|---|---|
| osakit (source unchanged, shorter feature list) | `src-tauri/vendor/osakit` | 0.3.1 | MIT OR Apache-2.0 | https://github.com/mdevils/rust-osakit |

## Text and look-alike models

| Model | File | License | Link |
|---|---|---|---|
| PP-OCRv5 mobile detection + recognition (PaddleOCR) | `ocr_det.onnx`, `ocr_rec.onnx`, `ocr_dict.txt` | Apache-2.0 | https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx |
| DINOv2-small, int8 ONNX export (Meta; Xenova) | `dinov2_small_q.onnx` | Apache-2.0 | https://huggingface.co/Xenova/dinov2-small |

## InsightFace pretrained models (buffalo_l) — NOT MIT

The bundled models `det_10g.onnx`, `w600k_r50.onnx` and `2d106det.onnx` come from the InsightFace
`buffalo_l` model pack and are **not** covered by Still's MIT license or by the
InsightFace code's MIT license. Per the
[InsightFace README](https://github.com/deepinsight/insightface#license) (checked 2026-10-27):

> The training data containing the annotation (and the models trained with these data) are
> available for non-commercial research purposes only.

> Both manual-downloading models from our github repo and auto-downloading models with our
> python-library follow the above license policy(which is for non-commercial research purposes only).

> For open-sourced face recognition models (e.g., buffalo_l package), please contact
> recognition-oss-pack@insightface.ai for licensing.

Commercial use of these models requires a separate license from InsightFace.
