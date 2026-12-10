//! Text in photos with PP-OCRv5 mobile (PaddleOCR, Apache-2.0): DB text detection, then CTC
//! recognition per line. Used only to make photos searchable by the words in them.
use super::{blob, resize, run, session, Result};
use image::RgbImage;
use ort::session::Session;
use std::path::Path;

/// Long side the detector sees (PaddleOCR's `resize_long`).
const DET_LONG: u32 = 960;
const BIN_THRESH: f32 = 0.3;
const BOX_THRESH: f32 = 0.6;
const UNCLIP: f32 = 1.5;
/// Lines read below this mean confidence are dropped (PaddleOCR's `drop_score`).
const MIN_CONFIDENCE: f32 = 0.5;
const MAX_LINES: usize = 60;

pub struct Ocr {
    det: Session,
    rec: Session,
    /// CTC classes: 0 = blank, then the dictionary, then a space.
    chars: Vec<String>,
}

impl Ocr {
    pub fn load(dir: &Path) -> Result<Self> {
        let dict = std::fs::read_to_string(dir.join("ocr_dict.txt")).map_err(|e| format!("OCR dictionary: {e}"))?;
        let mut chars = vec![String::new()];
        chars.extend(dict.lines().map(str::to_owned));
        chars.push(" ".into());
        Ok(Self { det: session(&dir.join("ocr_det.onnx"), None, false)?, rec: session(&dir.join("ocr_rec.onnx"), None, false)?, chars })
    }

    /// Lines of text, top to bottom, joined by spaces ("" when the photo has none).
    pub fn read(&mut self, img: &RgbImage) -> Result<String> {
        let mut lines = Vec::new();
        for b in self.boxes(img)? {
            let crop = image::imageops::crop_imm(img, b[0], b[1], b[2] - b[0], b[3] - b[1]).to_image();
            // Vertical text is read rotated, like PaddleOCR does for tall crops.
            let crop = if crop.height() as f32 >= crop.width() as f32 * 1.5 { image::imageops::rotate270(&crop) } else { crop };
            if let Some(text) = self.recognise(&crop)? {
                lines.push(text);
            }
        }
        Ok(lines.join(" "))
    }

    /// Axis-aligned text boxes in image pixels, reading order.
    /// shortcut: boxes are axis-aligned (no min-area rotated rects), so steeply slanted text reads
    /// worse; add rotated crops if search misses tilted signs.
    fn boxes(&mut self, img: &RgbImage) -> Result<Vec<[u32; 4]>> {
        let (w, h) = img.dimensions();
        let s = DET_LONG as f32 / w.max(h) as f32;
        let round32 = |v: f32| ((v / 32.).round() as u32).max(1) * 32;
        let (dw, dh) = (round32(w as f32 * s), round32(h as f32 * s));
        // Paddle normalises the BGR image with ImageNet's RGB-ordered constants.
        let data = blob(&resize(img, dw, dh), [2, 1, 0], [0.485 * 255., 0.456 * 255., 0.406 * 255.], [1. / (0.229 * 255.), 1. / (0.224 * 255.), 1. / (0.225 * 255.)]);
        let out = run(&mut self.det, vec![1, 3, dh as i64, dw as i64], data)?;
        let prob = &out.first().ok_or("No OCR detection")?.1;
        let (dw, dh) = (dw as usize, dh as usize);
        if prob.len() != dw * dh {
            return Err("Unexpected OCR detection output".into());
        }
        let (fx, fy) = (w as f32 / dw as f32, h as f32 / dh as f32);
        let mut seen = vec![false; dw * dh];
        let mut found = Vec::new();
        for start in 0..dw * dh {
            if seen[start] || prob[start] <= BIN_THRESH {
                continue;
            }
            // Flood-fill one 8-connected text region.
            let (mut x0, mut y0, mut x1, mut y1) = (dw, dh, 0, 0);
            let mut stack = vec![start];
            seen[start] = true;
            while let Some(i) = stack.pop() {
                let (x, y) = (i % dw, i / dw);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                for (ox, oy) in [(-1i64, -1i64), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (nx, ny) = (x as i64 + ox, y as i64 + oy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < dw && (ny as usize) < dh {
                        let j = ny as usize * dw + nx as usize;
                        if !seen[j] && prob[j] > BIN_THRESH {
                            seen[j] = true;
                            stack.push(j);
                        }
                    }
                }
            }
            let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
            if bw.min(bh) < 3. {
                continue;
            }
            let mut score = 0.;
            for y in y0..=y1 {
                score += prob[y * dw + x0..=y * dw + x1].iter().sum::<f32>();
            }
            if score / (bw * bh) < BOX_THRESH {
                continue;
            }
            // DB shrinks text regions during training; grow them back by area·ratio/perimeter.
            let d = bw * bh * UNCLIP / (2. * (bw + bh));
            let b = [
                ((x0 as f32 - d) * fx).max(0.) as u32,
                ((y0 as f32 - d) * fy).max(0.) as u32,
                (((x1 + 1) as f32 + d) * fx).min(w as f32) as u32,
                (((y1 + 1) as f32 + d) * fy).min(h as f32) as u32,
            ];
            if b[2] > b[0] + 4 && b[3] > b[1] + 4 {
                found.push(b);
            }
        }
        found.sort_by_key(|b| (b[1] / 10, b[0]));
        found.truncate(MAX_LINES);
        Ok(found)
    }

    fn recognise(&mut self, crop: &RgbImage) -> Result<Option<String>> {
        let (w, h) = crop.dimensions();
        let width = ((48. * w as f32 / h as f32).ceil() as u32).clamp(8, 3200);
        let padded_w = width.max(320);
        let mut data = vec![0f32; 3 * 48 * padded_w as usize];
        let line = blob(&resize(crop, width, 48), [2, 1, 0], [127.5; 3], [1. / 127.5; 3]);
        // Right-pad with zeros (mid grey after normalisation), as PaddleOCR does.
        for c in 0..3 {
            for y in 0..48 {
                let src = (c * 48 + y) * width as usize;
                let dst = (c * 48 + y) * padded_w as usize;
                data[dst..dst + width as usize].copy_from_slice(&line[src..src + width as usize]);
            }
        }
        let out = run(&mut self.rec, vec![1, 3, 48, padded_w as i64], data)?;
        let (shape, probs) = out.first().ok_or("No OCR recognition")?;
        let classes = *shape.last().ok_or("Bad OCR output")? as usize;
        if classes != self.chars.len() {
            return Err(format!("OCR dictionary has {} classes, model {classes}", self.chars.len()));
        }
        Ok(decode(probs, classes, &self.chars))
    }
}

/// Greedy CTC: best class per step, repeats merged, blanks dropped.
fn decode(probs: &[f32], classes: usize, chars: &[String]) -> Option<String> {
    let (mut text, mut conf, mut n, mut last) = (String::new(), 0., 0, 0);
    for step in probs.chunks_exact(classes) {
        let (best, p) = step.iter().enumerate().fold((0, f32::MIN), |a, (i, &p)| if p > a.1 { (i, p) } else { a });
        if best != 0 && best != last {
            text.push_str(&chars[best]);
            conf += p;
            n += 1;
        }
        last = best;
    }
    let text = text.trim().to_owned();
    (n > 0 && conf / n as f32 >= MIN_CONFIDENCE && !text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctc_merges_repeats_and_drops_blanks() {
        let chars: Vec<String> = ["", "a", "b", " "].iter().map(|s| s.to_string()).collect();
        let step = |i: usize| (0..4).map(|c| if c == i { 0.9 } else { 0.03 }).collect::<Vec<f32>>();
        let probs: Vec<f32> = [1, 1, 0, 1, 2, 3, 2].iter().flat_map(|&i| step(i)).collect();
        assert_eq!(decode(&probs, 4, &chars).as_deref(), Some("aab b"));
        let unsure: Vec<f32> = (0..4).map(|c| if c == 1 { 0.3 } else { 0.2 }).collect();
        assert_eq!(decode(&unsure, 4, &chars), None);
    }

    /// Reads rendered text with the bundled models. Run with `cargo test -- --ignored ocr_reads`.
    #[test]
    #[ignore]
    fn ocr_reads_a_sample() {
        let Ok(path) = std::env::var("STILL_OCR_IMG") else { return };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/models");
        let mut ocr = Ocr::load(&dir).unwrap();
        let text = ocr.read(&image::open(path).unwrap().to_rgb8()).unwrap();
        println!("OCR: {text}");
        let want = std::env::var("STILL_OCR_WANT").unwrap_or_default().to_lowercase();
        assert!(text.to_lowercase().contains(&want), "{text}");
    }
}
