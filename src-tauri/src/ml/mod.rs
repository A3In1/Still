//! On-device models, run in-process through ONNX Runtime (`ort`) on macOS, Windows and Linux.
//! Faces (buffalo_l), eyes (2d106 landmarks), text (PP-OCRv5 mobile) and look-alike photos
//! (DINOv2-small). Models ship in `resources/models`; nothing is downloaded at run time.
pub mod embed;
pub mod face;
pub mod ocr;
pub mod pass;

use image::RgbImage;
use ort::session::Session;
use std::path::{Path, PathBuf};
use tauri::Manager;

pub type Result<T> = std::result::Result<T, String>;
pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Folder holding the .onnx files: the bundle, or the source tree when running unbundled (build.rs
/// keeps the models from being copied into target/). Debug builds always use the source tree.
pub fn model_dir(app: &tauri::AppHandle) -> Result<PathBuf> {
    let bundled = app.path().resource_dir().map_err(err)?.join("models");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/models");
    let unbundled = cfg!(debug_assertions) || !bundled.join("manifest.json").exists();
    Ok(if unbundled && source.join("manifest.json").exists() { source } else { bundled })
}

/// One ONNX Runtime environment per process, with ORT's usage telemetry off (Still is private).
fn env() -> Result<&'static ort::environment::Environment> {
    static ENV: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();
    if let Some(e) = ENV.get() {
        return Ok(e);
    }
    let e = ort::init().with_name("still").with_telemetry(false).build().map_err(err)?;
    Ok(ENV.get_or_init(|| e))
}

/// Two threads per model keeps background work from pinning the CPU (like the old worker).
/// `coreml` (macOS only; elsewhere it is an error) names the compiled-model cache; ORT silently falls back to CPU, so a failure to
/// register CoreML is an error rather than vectors labelled as hardware ones. `optimize: false`
/// skips ORT's graph rewrites, which break the PaddleOCR exports on ORT 1.31 (recognition then
/// returns only blanks; checked 2026-12-09).
pub fn session(path: &Path, coreml: Option<&Path>, optimize: bool) -> Result<Session> {
    if !path.is_file() {
        return Err(format!("Model missing: {}", path.display()));
    }
    let mut builder = Session::builder(env()?).map_err(err)?.with_intra_threads(2).map_err(err)?;
    if !optimize {
        builder = builder.with_optimization_level(ort::session::builder::GraphOptimizationLevel::Disable).map_err(err)?;
    }
    if let Some(cache) = coreml {
        #[cfg(target_os = "macos")]
        {
            let ep = ort::ep::CoreML::default()
                .with_model_cache_dir(cache.display())
                .build()
                .error_on_failure();
            builder = builder.with_execution_providers([ep]).map_err(|_| "CoreML unavailable".to_string())?;
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = cache;
            return Err("CoreML unavailable".into());
        }
    }
    builder.commit_from_file(path).map_err(err)
}

/// Runs a single-input model and returns every output as (shape, values).
pub fn run(session: &mut Session, shape: Vec<i64>, data: Vec<f32>) -> Result<Vec<(Vec<i64>, Vec<f32>)>> {
    let input = ort::value::Tensor::from_array((shape, data)).map_err(err)?;
    let outputs = session.run(ort::inputs![input]).map_err(err)?;
    let mut all = Vec::with_capacity(outputs.len());
    for i in 0..outputs.len() {
        let (shape, values) = outputs[i].try_extract_tensor::<f32>().map_err(err)?;
        all.push((shape.to_vec(), values.to_vec()));
    }
    Ok(all)
}

/// Bilinear sample with OpenCV's pixel-centre convention; outside the image reads as 0.
#[inline]
pub fn sample(img: &RgbImage, x: f32, y: f32, c: usize) -> f32 {
    let (w, h) = (img.width() as i64, img.height() as i64);
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |xx: i64, yy: i64| {
        if xx < 0 || yy < 0 || xx >= w || yy >= h {
            0.0
        } else {
            img.get_pixel(xx as u32, yy as u32)[c] as f32
        }
    };
    let top = px(x0, y0) * (1. - fx) + px(x0 + 1, y0) * fx;
    let bottom = px(x0, y0 + 1) * (1. - fx) + px(x0 + 1, y0 + 1) * fx;
    top * (1. - fy) + bottom * fy
}

/// cv2.resize(INTER_LINEAR): no antialiasing, edges replicated.
pub fn resize(img: &RgbImage, w: u32, h: u32) -> RgbImage {
    let (sx, sy) = (img.width() as f32 / w as f32, img.height() as f32 / h as f32);
    let (mx, my) = ((img.width() - 1) as f32, (img.height() - 1) as f32);
    RgbImage::from_fn(w, h, |x, y| {
        let fx = ((x as f32 + 0.5) * sx - 0.5).clamp(0., mx);
        let fy = ((y as f32 + 0.5) * sy - 0.5).clamp(0., my);
        image::Rgb([0, 1, 2].map(|c| sample(img, fx, fy, c).round() as u8))
    })
}

/// cv2.warpAffine with a forward 2×3 matrix `m` (source → output), zero border.
pub fn warp(img: &RgbImage, m: [f32; 6], w: u32, h: u32) -> RgbImage {
    let det = m[0] * m[4] - m[1] * m[3];
    let inv = [m[4] / det, -m[1] / det, -m[3] / det, m[0] / det];
    RgbImage::from_fn(w, h, |x, y| {
        let (dx, dy) = (x as f32 - m[2], y as f32 - m[5]);
        let (sx, sy) = (inv[0] * dx + inv[1] * dy, inv[2] * dx + inv[3] * dy);
        image::Rgb([0, 1, 2].map(|c| sample(img, sx, sy, c).round() as u8))
    })
}

/// CHW float tensor data; `order` picks source channels (RGB = [0,1,2], BGR = [2,1,0]).
pub fn blob(img: &RgbImage, order: [usize; 3], mean: [f32; 3], scale: [f32; 3]) -> Vec<f32> {
    let n = (img.width() * img.height()) as usize;
    let mut out = vec![0f32; 3 * n];
    for (i, p) in img.pixels().enumerate() {
        for c in 0..3 {
            out[c * n + i] = (p[order[c]] as f32 - mean[c]) * scale[c];
        }
    }
    out
}
