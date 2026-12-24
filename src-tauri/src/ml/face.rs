//! InsightFace buffalo_l in Rust: SCRFD detection (det_10g), ArcFace embedding (w600k_r50) and
//! 106-point landmarks (2d106det). Pre/post-processing mirrors insightface 0.7 so embeddings stay
//! in the same vector space as those the old Python worker stored (no re-index needed).
use super::fetch::FaceFiles;
use super::manifest::tuning;
use super::{blob, err, resize, run, session, warp, Result};
use image::RgbImage;
use ort::session::Session;
use std::path::{Path, PathBuf};

const DET_SIZE: u32 = 640;
const NMS: f32 = 0.4;
const MAX_FACES: usize = 128;
/// ArcFace 112×112 alignment template (insightface `arcface_dst`).
const ARCFACE: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];

/// The detector loads up front; the recogniser and landmark models on first use.
pub struct Models {
    det: Session,
    rec: Option<Session>,
    lmk: Option<Session>,
    files: FaceFiles,
    coreml: Option<PathBuf>,
}
impl Models {
    /// All three models from one folder (the bundle, or a test folder).
    pub fn load(dir: &Path, coreml: Option<&Path>) -> Result<Self> {
        Self::open(FaceFiles::in_dir(dir), coreml)
    }
    /// Models wherever they are (the detector and recogniser may be downloaded ones).
    pub fn open(files: FaceFiles, coreml: Option<&Path>) -> Result<Self> {
        Ok(Self {
            det: session(&files.det, coreml, true)?,
            rec: None,
            lmk: None,
            files,
            coreml: coreml.map(Into::into),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Face {
    pub bbox: [f32; 4],
    pub score: f32,
    pub kps: [[f32; 2]; 5],
}

/// SCRFD: letterboxed 640×640, 3 strides × 2 anchors, distance-encoded boxes and keypoints.
pub fn detect(m: &mut Models, img: &RgbImage) -> Result<Vec<Face>> {
    let (w, h) = img.dimensions();
    let ratio = h as f32 / w as f32;
    let (nw, nh) = if ratio > 1. {
        ((DET_SIZE as f32 / ratio) as u32, DET_SIZE)
    } else {
        (DET_SIZE, (DET_SIZE as f32 * ratio) as u32)
    };
    let scale = nh.max(1) as f32 / h as f32;
    let mut canvas = RgbImage::new(DET_SIZE, DET_SIZE);
    image::imageops::replace(&mut canvas, &resize(img, nw.max(1), nh.max(1)), 0, 0);
    let s = DET_SIZE as i64;
    let out = run(&mut m.det, vec![1, 3, s, s], blob(&canvas, [0, 1, 2], [127.5; 3], [1. / 128.; 3]))?;
    if out.len() != 9 {
        return Err("Unexpected face detector outputs".into());
    }
    let det_thresh = tuning().det_thresh;
    let mut faces = Vec::new();
    for (i, stride) in [8usize, 16, 32].into_iter().enumerate() {
        let (scores, boxes, kps) = (&out[i].1, &out[i + 3].1, &out[i + 6].1);
        let cols = DET_SIZE as usize / stride;
        let st = stride as f32;
        for (idx, &score) in scores.iter().enumerate() {
            if score < det_thresh {
                continue;
            }
            let cell = idx / 2;
            let (cx, cy) = (((cell % cols) * stride) as f32, ((cell / cols) * stride) as f32);
            let b = &boxes[idx * 4..idx * 4 + 4];
            let k = &kps[idx * 10..idx * 10 + 10];
            faces.push(Face {
                bbox: [cx - b[0] * st, cy - b[1] * st, cx + b[2] * st, cy + b[3] * st].map(|v| v / scale),
                score,
                kps: std::array::from_fn(|p| [(cx + k[2 * p] * st) / scale, (cy + k[2 * p + 1] * st) / scale]),
            });
        }
    }
    faces.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Face> = Vec::new();
    for f in faces {
        if kept.iter().all(|k| iou_plus1(&k.bbox, &f.bbox) <= NMS) {
            kept.push(f);
        }
    }
    kept.truncate(MAX_FACES);
    Ok(kept)
}

/// insightface's NMS overlap (pixel-inclusive "+1" areas).
fn iou_plus1(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let area = |r: &[f32; 4]| (r[2] - r[0] + 1.) * (r[3] - r[1] + 1.);
    let w = (a[2].min(b[2]) - a[0].max(b[0]) + 1.).max(0.);
    let h = (a[3].min(b[3]) - a[1].max(b[1]) + 1.).max(0.);
    let inter = w * h;
    inter / (area(a) + area(b) - inter)
}

/// Least-squares similarity (scale, rotation, shift) mapping `src` onto `dst` (= Umeyama without
/// reflection, what skimage's SimilarityTransform estimates), as a forward 2×3 matrix.
pub fn similarity(src: &[[f32; 2]], dst: &[[f32; 2]]) -> [f32; 6] {
    let n = src.len() as f32;
    let mean = |p: &[[f32; 2]]| [p.iter().map(|v| v[0]).sum::<f32>() / n, p.iter().map(|v| v[1]).sum::<f32>() / n];
    let (ms, md) = (mean(src), mean(dst));
    let (mut a, mut b, mut norm) = (0., 0., 0.);
    for (s, d) in src.iter().zip(dst) {
        let (sx, sy, dx, dy) = (s[0] - ms[0], s[1] - ms[1], d[0] - md[0], d[1] - md[1]);
        a += sx * dx + sy * dy;
        b += sx * dy - sy * dx;
        norm += sx * sx + sy * sy;
    }
    let (a, b) = (a / norm, b / norm);
    [a, -b, md[0] - (a * ms[0] - b * ms[1]), b, a, md[1] - (b * ms[0] + a * ms[1])]
}

/// Unit-length 512-d ArcFace vector of the face aligned to the 112×112 template.
pub fn embed(m: &mut Models, img: &RgbImage, kps: &[[f32; 2]; 5]) -> Result<Vec<f32>> {
    let aligned = warp(img, similarity(kps, &ARCFACE), 112, 112);
    if m.rec.is_none() {
        m.rec = Some(session(&m.files.rec, m.coreml.as_deref(), true)?);
    }
    let out = run(m.rec.as_mut().unwrap(), vec![1, 3, 112, 112], blob(&aligned, [0, 1, 2], [127.5; 3], [1. / 127.5; 3]))?;
    let v = &out.first().ok_or("No embedding")?.1;
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if v.len() != 512 || !n.is_finite() || n < 1e-8 {
        return Err("Invalid face embedding".into());
    }
    Ok(v.iter().map(|x| x / n).collect())
}

/// 106 landmarks (insightface Landmark): 192×192 crop at 1.5× the box, outputs in [-1, 1].
pub fn landmarks(m: &mut Models, img: &RgbImage, bbox: &[f32; 4]) -> Result<Vec<[f32; 2]>> {
    if m.lmk.is_none() {
        m.lmk = Some(session(&m.files.lmk, None, true)?);
    }
    let (cx, cy) = ((bbox[0] + bbox[2]) / 2., (bbox[1] + bbox[3]) / 2.);
    let s = 192. / ((bbox[2] - bbox[0]).max(bbox[3] - bbox[1]) * 1.5);
    let crop = warp(img, [s, 0., 96. - cx * s, 0., s, 96. - cy * s], 192, 192);
    let out = run(m.lmk.as_mut().unwrap(), vec![1, 3, 192, 192], blob(&crop, [0, 1, 2], [0.; 3], [1.; 3]))?;
    let v = &out.first().ok_or("No landmarks")?.1;
    if v.len() < 212 {
        return Err("Unexpected landmark output".into());
    }
    Ok((0..106).map(|i| [(v[2 * i] + 1.) * 96. / s + cx - 96. / s, (v[2 * i + 1] + 1.) * 96. / s + cy - 96. / s]).collect())
}

/// Eye opening of the more closed eye: lid spread across the eye axis / eye width. Points 33–42
/// and 87–96 outline the two eyes (checked on insightface's sample photo).
pub fn eye_openness(lmk: &[[f32; 2]]) -> f32 {
    let open = |pts: &[[f32; 2]]| {
        let (mut a, mut b, mut d) = (pts[0], pts[0], 0.);
        for p in pts {
            for q in pts {
                let dd = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt();
                if dd > d {
                    (a, b, d) = (*p, *q, dd);
                }
            }
        }
        if d < 1e-3 {
            return 0.;
        }
        let (ux, uy) = ((b[0] - a[0]) / d, (b[1] - a[1]) / d);
        let perp: Vec<f32> = pts.iter().map(|p| (p[0] - a[0]) * -uy + (p[1] - a[1]) * ux).collect();
        (perp.iter().cloned().fold(f32::MIN, f32::max) - perp.iter().cloned().fold(f32::MAX, f32::min)) / d
    };
    open(&lmk[33..43]).min(open(&lmk[87..97]))
}

/// Variance of the Laplacian on the grey face crop at a 160-px short side (the old worker's
/// cv2 measure: BT.601 grey, 3×3 kernel, mirrored border); None when the crop is empty.
pub fn sharpness(img: &RgbImage, b: &[f32; 4]) -> Option<f32> {
    let (w, h) = img.dimensions();
    let (x1, y1) = ((b[0].max(0.)) as u32, (b[1].max(0.)) as u32);
    let (x2, y2) = ((b[2].round().max(0.) as u32).min(w), (b[3].round().max(0.) as u32).min(h));
    if x2 < x1 + 4 || y2 < y1 + 4 {
        return None;
    }
    let mut grey = image::GrayImage::from_fn(x2 - x1, y2 - y1, |x, y| {
        let p = img.get_pixel(x1 + x, y1 + y);
        image::Luma([(0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32).round() as u8])
    });
    let side = grey.width().min(grey.height());
    if side > 160 {
        let f = 160. / side as f32;
        grey = image::imageops::resize(&grey, (grey.width() as f32 * f).round() as u32, (grey.height() as f32 * f).round() as u32, image::imageops::FilterType::Triangle);
    }
    let (gw, gh) = (grey.width() as i64, grey.height() as i64);
    let reflect = |v: i64, n: i64| if v < 0 { -v } else if v >= n { 2 * n - 2 - v } else { v };
    let px = |x: i64, y: i64| grey.get_pixel(reflect(x, gw) as u32, reflect(y, gh) as u32)[0] as f64;
    let (mut sum, mut sq) = (0., 0.);
    for y in 0..gh {
        for x in 0..gw {
            let l = px(x - 1, y) + px(x + 1, y) + px(x, y - 1) + px(x, y + 1) - 4. * px(x, y);
            sum += l;
            sq += l * l;
        }
    }
    let n = (gw * gh) as f64;
    let v = sq / n - (sum / n).powi(2);
    v.is_finite().then_some(v as f32)
}

/// One decoded frame of a photo: pixels at ≤2048 px plus the size its boxes are reported in.
pub struct Frame {
    pub image: RgbImage,
    pub coord: (f32, f32),
    pub frame_ms: Option<i64>,
    pub source: String,
}

pub struct Found {
    pub bbox: [f32; 4],
    pub score: f32,
    pub embedding: Vec<f32>,
    pub frame_ms: Option<i64>,
    pub frame_source: String,
    pub quality: Option<f32>,
    pub blur: Option<f32>,
    pub face_px: f32,
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Faces across a photo's frames; the same person seen in several frames becomes one track whose
/// vector averages its three best samples (port of the old worker's tracking).
pub fn find(m: &mut Models, frames: &[Frame]) -> Result<Vec<Found>> {
    struct Track {
        face: Found,
        quality: f32,
        vector: Vec<f32>,
        samples: Vec<(f32, Vec<f32>)>,
    }
    let tune = tuning();
    let mut tracks: Vec<Track> = Vec::new();
    for frame in frames {
        let img = &frame.image;
        let (sx, sy) = (frame.coord.0 / img.width() as f32, frame.coord.1 / img.height() as f32);
        let mut used = std::collections::HashSet::new();
        for face in detect(m, img)? {
            let vector = match embed(m, img, &face.kps) {
                Ok(v) => v,
                Err(e) if e.starts_with("Invalid") => continue,
                Err(e) => return Err(e),
            };
            let b = face.bbox;
            let bbox = [b[0] * sx, b[1] * sy, b[2] * sx, b[3] * sy];
            let area = (bbox[2] - bbox[0]).max(0.) * (bbox[3] - bbox[1]).max(0.);
            let k = &face.kps;
            let eye_mid = [(k[0][0] + k[1][0]) / 2., (k[0][1] + k[1][1]) / 2.];
            let eye_gap = ((k[0][0] - k[1][0]).powi(2) + (k[0][1] - k[1][1]).powi(2)).sqrt();
            let frontal = 1. / (1. + (k[2][0] - eye_mid[0]).abs() / eye_gap.max(1.));
            let quality = face.score * area * frontal;
            let record = Found {
                bbox,
                score: face.score,
                embedding: vector.clone(),
                frame_ms: frame.frame_ms,
                frame_source: frame.source.clone(),
                quality: quality.is_finite().then_some(quality),
                blur: sharpness(img, &face.bbox),
                face_px: (bbox[2] - bbox[0]).min(bbox[3] - bbox[1]).max(0.),
            };
            let mut best: Option<(f32, usize)> = None;
            for (i, t) in tracks.iter().enumerate() {
                if used.contains(&i) {
                    continue;
                }
                let cosine = dot(&vector, &t.vector);
                let a = t.face.bbox;
                let inter = (a[2].min(bbox[2]) - a[0].max(bbox[0])).max(0.) * (a[3].min(bbox[3]) - a[1].max(bbox[1])).max(0.);
                let overlap = inter / ((a[2] - a[0]) * (a[3] - a[1]) + area - inter).max(1.);
                if (cosine >= tune.track || cosine >= tune.track_overlap && overlap >= 0.3) && best.is_none_or(|(c, _)| cosine > c) {
                    best = Some((cosine, i));
                }
            }
            if let Some((_, i)) = best {
                let t = &mut tracks[i];
                used.insert(i);
                t.samples.push((quality, vector));
                t.samples.sort_by(|a, b| b.0.total_cmp(&a.0));
                t.samples.truncate(3);
                let mut mean = vec![0f32; 512];
                for (_, v) in &t.samples {
                    mean.iter_mut().zip(v).for_each(|(m, x)| *m += x / t.samples.len() as f32);
                }
                let n = dot(&mean, &mean).sqrt().max(1e-8);
                t.vector = mean.iter().map(|x| x / n).collect();
                // The still's face keeps its crop when motion frames match it.
                if quality > t.quality && t.face.frame_source != "still" {
                    t.face = record;
                    t.quality = quality;
                }
            } else if tracks.len() < MAX_FACES {
                used.insert(tracks.len());
                tracks.push(Track { face: record, quality, vector: vector.clone(), samples: vec![(quality, vector)] });
            }
        }
    }
    Ok(tracks
        .into_iter()
        .map(|t| Found { embedding: t.vector, ..t.face })
        .collect())
}

/// Per face of a burst frame: [centre x, centre y, width] as fractions of the image width, and
/// eye openness; for best-shot ranking.
pub fn eyes(m: &mut Models, img: &RgbImage) -> Result<Vec<[f32; 4]>> {
    let mut out = Vec::new();
    let w = img.width() as f32;
    for f in detect(m, img)? {
        let b = f.bbox;
        // Tiny or background faces are too noisy to judge a blink on.
        if b[2] - b[0] < 40. {
            continue;
        }
        let lmk = landmarks(m, img, &b)?;
        out.push([(b[0] + b[2]) / 2. / w, (b[1] + b[3]) / 2. / w, (b[2] - b[0]) / w, eye_openness(&lmk)]);
    }
    Ok(out)
}

/// A face counts as blinking when its eyes are this much less open than the same person's best
/// frame in the burst (relative, because resting eye shape differs a lot between people: open
/// eyes measured 0.10–0.46 on insightface's sample group photo).
const BLINK_RATIO: f32 = 0.6;
/// People whose eyes are never clearly open in the burst (sunglasses, profile) are not judged.
const MIN_OPEN: f32 = 0.12;

/// Number of blinking faces per frame. Faces are matched across frames by position, since burst
/// frames are taken a fraction of a second apart.
pub fn blinks(frames: &[Vec<[f32; 4]>]) -> Vec<usize> {
    let same = |a: &[f32; 4], b: &[f32; 4]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() < 0.5 * a[2].max(b[2]);
    frames
        .iter()
        .map(|faces| {
            faces
                .iter()
                .filter(|f| {
                    let best = frames.iter().flatten().filter(|o| same(f, o)).map(|o| o[3]).fold(0., f32::max);
                    best >= MIN_OPEN && f[3] < BLINK_RATIO * best
                })
                .count()
        })
        .collect()
}

pub fn load_err(e: impl std::fmt::Display) -> String {
    err(format!("Could not load face models: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blinks_are_judged_per_person_across_frames() {
        // Person A (left) blinks in frame 1; person B (right) has narrow eyes throughout.
        let a = |open| [0.3, 0.4, 0.1, open];
        let b = |open| [0.7, 0.4, 0.1, open];
        let frames = vec![vec![a(0.30), b(0.13)], vec![a(0.08), b(0.12)], vec![a(0.28)], vec![]];
        assert_eq!(blinks(&frames), vec![0, 1, 0, 0]);
    }

    #[test]
    fn similarity_recovers_a_known_transform() {
        let m = [1.5f32 * 0.8, -1.5 * 0.6, 10., 1.5 * 0.6, 1.5 * 0.8, -4.];
        let dst: Vec<[f32; 2]> = ARCFACE.iter().map(|p| [m[0] * p[0] + m[1] * p[1] + m[2], m[3] * p[0] + m[4] * p[1] + m[5]]).collect();
        let got = similarity(&ARCFACE, &dst);
        for (a, b) in got.iter().zip(m) {
            assert!((a - b).abs() < 1e-3, "{got:?} vs {m:?}");
        }
    }

    /// Parity with the Python worker on insightface's sample photo. Needs the bundled models and
    /// a reference dump from insightface: STILL_FACE_REF=<ref.json> STILL_FACE_IMG=<t1.jpg>.
    #[test]
    #[ignore]
    fn matches_insightface_reference() {
        let (Ok(reference), Ok(image)) = (std::env::var("STILL_FACE_REF"), std::env::var("STILL_FACE_IMG")) else {
            return;
        };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/models");
        let mut m = Models::load(&dir, None).unwrap();
        let img = image::open(image).unwrap().to_rgb8();
        let reference: serde_json::Value = serde_json::from_slice(&std::fs::read(reference).unwrap()).unwrap();
        let reference = reference["t1.jpg"].as_array().unwrap();
        let faces = detect(&mut m, &img).unwrap();
        assert_eq!(faces.len(), reference.len());
        for r in reference {
            let rb: Vec<f32> = r["bbox"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
            let f = faces.iter().min_by(|a, b| (a.bbox[0] - rb[0]).abs().total_cmp(&(b.bbox[0] - rb[0]).abs())).unwrap();
            let shift = (0..4).map(|i| (f.bbox[i] - rb[i]).abs()).fold(0., f32::max);
            let v = embed(&mut m, &img, &f.kps).unwrap();
            let re: Vec<f32> = r["emb"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
            let lmk = landmarks(&mut m, &img, &f.bbox).unwrap();
            let rl = &r["lmk"][40];
            let lshift = (lmk[40][0] - rl[0].as_f64().unwrap() as f32).abs().max((lmk[40][1] - rl[1].as_f64().unwrap() as f32).abs());
            println!("box shift {shift:.2}px cosine {:.4} landmark shift {lshift:.2}px open {:.3}", dot(&v, &re), eye_openness(&lmk));
            assert!(shift < 3., "box shift {shift}");
            assert!(dot(&v, &re) > 0.98, "cosine {}", dot(&v, &re));
            assert!(lshift < 3., "landmark shift {lshift}");
        }
    }
}
