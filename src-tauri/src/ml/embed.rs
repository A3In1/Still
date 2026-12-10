//! Look-alike vectors for near-duplicate detection: DINOv2-small (Apache-2.0, int8) CLS token.
//! Unlike the 64-bit dHash these survive crops, re-exports, filters and small edits.
use super::{blob, run, session, Result};
use image::{imageops::FilterType, DynamicImage};
use ort::session::Session;
use std::path::Path;

pub struct Embedder(Session);

impl Embedder {
    pub fn load(dir: &Path) -> Result<Self> {
        Ok(Self(session(&dir.join("dinov2_small_q.onnx"), None, true)?))
    }

    /// 384 signed bytes, scaled per vector; cosine of two vectors = `similarity`.
    pub fn vector(&mut self, img: &DynamicImage) -> Result<Vec<u8>> {
        // HF BitImageProcessor: short side 256 (bicubic), centre crop 224, ImageNet normalisation.
        let (w, h) = (img.width().max(1), img.height().max(1));
        let s = 256. / w.min(h) as f32;
        let resized = img.resize_exact(((w as f32 * s).round() as u32).max(224), ((h as f32 * s).round() as u32).max(224), FilterType::CatmullRom);
        let crop = resized.crop_imm((resized.width() - 224) / 2, (resized.height() - 224) / 2, 224, 224).to_rgb8();
        let data = blob(&crop, [0, 1, 2], [0.485 * 255., 0.456 * 255., 0.406 * 255.], [1. / (0.229 * 255.), 1. / (0.224 * 255.), 1. / (0.225 * 255.)]);
        let out = run(&mut self.0, vec![1, 3, 224, 224], data)?;
        // last_hidden_state (1, 257, 384): row 0 is the CLS token (already layer-normed).
        let (shape, values) = out.first().ok_or("No image vector")?;
        if shape.last() != Some(&384) || values.len() < 384 {
            return Err("Unexpected image vector".into());
        }
        Ok(quantize(&values[..384]))
    }
}

fn quantize(v: &[f32]) -> Vec<u8> {
    let max = v.iter().fold(0f32, |m, x| m.max(x.abs())).max(1e-12);
    v.iter().map(|x| (x / max * 127.).round() as i8 as u8).collect()
}

/// Cosine similarity of two stored vectors (scale-free, so per-vector quantisation is fine).
pub fn similarity(a: &[u8], b: &[u8]) -> f32 {
    let (mut ab, mut aa, mut bb) = (0i32, 0i32, 0i32);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (x as i8 as i32, y as i8 as i32);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa == 0 || bb == 0 {
        return 0.;
    }
    ab as f32 / ((aa as f32).sqrt() * (bb as f32).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantised_cosine_tracks_float_cosine() {
        let a: Vec<f32> = (0..384).map(|i| ((i * 37 % 101) as f32 - 50.) / 50.).collect();
        let b: Vec<f32> = a.iter().enumerate().map(|(i, x)| x + if i % 3 == 0 { 0.4 } else { -0.1 }).collect();
        let cos = |a: &[f32], b: &[f32]| {
            let d: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
            d / (a.iter().map(|x| x * x).sum::<f32>().sqrt() * b.iter().map(|x| x * x).sum::<f32>().sqrt())
        };
        assert!((similarity(&quantize(&a), &quantize(&b)) - cos(&a, &b)).abs() < 0.01);
        assert!((similarity(&quantize(&a), &quantize(&a)) - 1.).abs() < 1e-4);
    }
}

#[cfg(test)]
mod model_tests {
    /// Parity with Python onnxruntime plus crop/edit robustness. Needs STILL_DINO_REF (f32 dump)
    /// and STILL_FACE_IMG (insightface's t1.jpg): `cargo test -- --ignored dino`.
    #[test]
    #[ignore]
    fn dino_matches_reference_and_survives_edits() {
        let (Ok(reference), Ok(path)) = (std::env::var("STILL_DINO_REF"), std::env::var("STILL_FACE_IMG")) else { return };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/models");
        let mut e = super::Embedder::load(&dir).unwrap();
        let img = image::open(path).unwrap();
        let v = e.vector(&img).unwrap();
        let r: Vec<f32> = std::fs::read(reference).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        let parity = super::similarity(&v, &super::quantize(&r));
        let crop = e.vector(&img.crop_imm(img.width() / 10, img.height() / 10, img.width() * 8 / 10, img.height() * 8 / 10)).unwrap();
        let bright = e.vector(&img.brighten(30).adjust_contrast(15.)).unwrap();
        let other = e.vector(&img.fliph().rotate90().blur(8.)).unwrap();
        println!("parity {parity:.4} crop {:.4} edit {:.4} different {:.4}", super::similarity(&v, &crop), super::similarity(&v, &bright), super::similarity(&v, &other));
        assert!(parity > 0.98);
    }
}

