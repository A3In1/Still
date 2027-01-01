//! Export and edits (rotate, flip, straighten, crop, light/colour).
//! Rotate is lossless (EXIF Orientation only) for JPEG and plain TIFF. Other edits decode through
//! `open_oriented` and re-encode: JPEG and PNG can be rewritten in place, every other format gets a
//! `<name>-edited.jpg` copy. Every output carries the original's EXIF (Orientation reset to 1) and is
//! written to a temp file, fsynced and renamed, so an original is never left half-written.
use crate::{bulk::numbered_name, media::decode, AppState};
use exif::{In, Tag};
use image::{DynamicImage, GenericImageView};
use little_exif::{filetype::FileExtension, ifd::ExifTagGroup, metadata::Metadata};
use std::{
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Emitter, Manager};

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// EXIF orientations by (horizontal flip, then quarter turns clockwise): index = flip * 4 + turns.
const ORIENTATIONS: [u32; 8] = [1, 6, 3, 8, 2, 7, 4, 5];

/// The orientation that shows the image `turns` quarter turns further clockwise.
pub fn rotate_orientation(orientation: u32, turns: i32) -> u32 {
    let i = ORIENTATIONS.iter().position(|o| *o == orientation).unwrap_or(0);
    ORIENTATIONS[(i / 4) * 4 + (i as i32 % 4 + turns).rem_euclid(4) as usize]
}

/// Scale that keeps a W×H frame fully covered after rotating the image by `angle` radians.
pub fn straighten_zoom(w: f64, h: f64, angle: f64) -> f64 {
    let (s, c) = (angle.sin().abs(), angle.cos().abs());
    ((w * c + h * s) / w).max((w * s + h * c) / h)
}

/// Normalized [x, y, w, h] → pixel rect inside a w×h frame, at least 1×1.
pub fn crop_pixels(rect: [f64; 4], w: u32, h: u32) -> (u32, u32, u32, u32) {
    let clamp = |v: f64, max: u32| (v.clamp(0.0, 1.0) * max as f64).round() as u32;
    let (x, y) = (clamp(rect[0], w).min(w - 1), clamp(rect[1], h).min(h - 1));
    let cw = clamp(rect[2], w).clamp(1, w - x);
    let ch = clamp(rect[3], h).clamp(1, h - y);
    (x, y, cw, ch)
}

#[derive(serde::Deserialize, Clone, Copy, Default)]
pub struct Edit {
    /// Quarter turns clockwise.
    #[serde(default)]
    pub turns: i32,
    /// Straighten, in degrees clockwise (±45).
    #[serde(default)]
    pub angle: f64,
    /// Normalized [x, y, w, h] in the rotated, straightened frame.
    pub crop: Option<[f64; 4]>,
    /// Mirror left↔right, after the quarter turns (so it is horizontal as the user sees it).
    #[serde(default)]
    pub flip: bool,
    /// Light/colour adjustments as a 3×4 row-major sRGB matrix (offsets in 0..1), built by the
    /// editor so its live preview (SVG feColorMatrix) and this render are the same maths.
    pub color: Option<[f32; 12]>,
}

/// Rotates by quarter turns, flips, straightens (zooming to hide the corners), crops, then
/// applies the colour matrix.
pub fn render(img: DynamicImage, edit: &Edit) -> DynamicImage {
    let img = geometry(img, edit);
    match &edit.color {
        Some(m) => color(img, m),
        None => img,
    }
}

fn color(img: DynamicImage, m: &[f32; 12]) -> DynamicImage {
    let mut px = img.to_rgba8();
    for p in px.pixels_mut() {
        let [r, g, b, _] = p.0.map(|v| v as f32);
        for (k, row) in m.chunks(4).enumerate() {
            p.0[k] = (row[0] * r + row[1] * g + row[2] * b + row[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    DynamicImage::ImageRgba8(px)
}

fn geometry(img: DynamicImage, edit: &Edit) -> DynamicImage {
    let img = match edit.turns.rem_euclid(4) {
        1 => img.rotate90(),
        2 => img.rotate180(),
        3 => img.rotate270(),
        _ => img,
    };
    let img = if edit.flip { img.fliph() } else { img };
    let (w, h) = img.dimensions();
    let (x0, y0, cw, ch) = crop_pixels(edit.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]), w, h);
    let angle = edit.angle.clamp(-45.0, 45.0).to_radians();
    if angle.abs() < 1e-4 {
        return img.crop_imm(x0, y0, cw, ch);
    }
    let z = straighten_zoom(w as f64, h as f64, angle);
    let (sin, cos) = angle.sin_cos();
    let src = img.to_rgba8();
    let (cx, cy) = (w as f64 / 2.0, h as f64 / 2.0);
    let out = image::RgbaImage::from_fn(cw, ch, |i, j| {
        // Inverse map: frame pixel → unrotated, unzoomed source point.
        let (dx, dy) = (x0 as f64 + i as f64 + 0.5 - cx, y0 as f64 + j as f64 + 0.5 - cy);
        let sx = (cos * dx + sin * dy) / z + cx - 0.5;
        let sy = (-sin * dx + cos * dy) / z + cy - 0.5;
        bilinear(&src, sx, sy)
    });
    DynamicImage::ImageRgba8(out)
}

fn bilinear(img: &image::RgbaImage, x: f64, y: f64) -> image::Rgba<u8> {
    let (w, h) = (img.width() as i64, img.height() as i64);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let px = |dx: i64, dy: i64| img.get_pixel((x0 as i64 + dx).clamp(0, w - 1) as u32, (y0 as i64 + dy).clamp(0, h - 1) as u32).0;
    let (a, b, c, d) = (px(0, 0), px(1, 0), px(0, 1), px(1, 1));
    image::Rgba(std::array::from_fn(|k| {
        let top = a[k] as f64 * (1.0 - fx) + b[k] as f64 * fx;
        let bottom = c[k] as f64 * (1.0 - fx) + d[k] as f64 * fx;
        (top * (1.0 - fy) + bottom * fy).round() as u8
    }))
}

// ---- Metadata --------------------------------------------------------------------------------

fn file_type(bytes: &[u8]) -> Option<FileExtension> {
    FileExtension::auto_detect(&mut Cursor::new(bytes))
}

fn exif_of(bytes: &[u8]) -> Option<exif::Exif> {
    crate::media::metadata::read_exif(&mut Cursor::new(bytes))
}

/// The file's EXIF, to rewrite and write back. Refuses formats little_exif 0.6.23 damages: it cuts
/// 8 bytes off the chunk before a WebP's EXIF, and does not move RAW sub-IFDs or maker notes. Fails
/// rather than starting empty when the existing EXIF can't be decoded, as writing would erase it.
pub(crate) fn writable_metadata(path: &Path, bytes: &[u8]) -> Result<(Metadata, FileExtension)> {
    let kind = file_type(bytes)
        .filter(|k| *k != FileExtension::WEBP && decode::sniff(path) != decode::Kind::Raw)
        .ok_or("Metadata can't be edited in this format")?;
    let m = match Metadata::new_from_vec(&bytes.to_vec(), kind) {
        Ok(m) => m,
        Err(e) => match exif::Reader::new().read_from_container(&mut Cursor::new(bytes)) {
            Err(exif::Error::NotFound(_)) => Metadata::new(),
            _ => return Err(format!("Cannot read existing metadata: {e}")),
        },
    };
    Ok((m, kind))
}

fn remove_gps(m: &mut Metadata) {
    let tags: Vec<u16> = m
        .get_ifd(ExifTagGroup::GPS, 0)
        .map(|ifd| ifd.get_tags().iter().map(|t| t.as_u16()).collect())
        .unwrap_or_default();
    for tag in tags {
        m.remove_tag_by_hex_group(tag, ExifTagGroup::GPS);
    }
}

/// Fails unless `bytes` has no GPS position, in EXIF or in XMP.
fn check_no_gps(bytes: &[u8]) -> Result<()> {
    let exif_gps = exif_of(bytes).is_some_and(|e| e.get_field(Tag::GPSLatitude, In::PRIMARY).is_some());
    if exif_gps || bytes.windows(11).any(|w| w == b"GPSLatitude") {
        return Err("Could not remove the location from this file".into());
    }
    Ok(())
}

/// The original's EXIF for a re-encoded output: upright, no stale thumbnail, new size,
/// optionally without GPS. Files without readable EXIF still get their timeline date, if given.
fn carried_metadata(original: &[u8], taken_at: Option<i64>, size: (u32, u32), strip_gps: bool) -> Metadata {
    use little_exif::exif_tag::ExifTag;
    let mut m = file_type(original)
        .and_then(|t| Metadata::new_from_vec(&original.to_vec(), t).ok())
        .unwrap_or_else(Metadata::new);
    let has_date = exif_of(original).is_some_and(|e| e.get_field(Tag::DateTimeOriginal, In::PRIMARY).is_some());
    if !has_date {
        if let Some(date) = taken_at.and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.with_timezone(&chrono::Local)) {
            m.set_tag(ExifTag::DateTimeOriginal(date.format("%Y:%m:%d %H:%M:%S").to_string()));
            m.set_tag(ExifTag::OffsetTimeOriginal(date.format("%:z").to_string()));
        }
    }
    // Orientation, thumbnail offset/length; pixels are now upright and the old thumbnail is stale.
    for tag in [0x0112, 0x0201, 0x0202] {
        m.remove_tag_by_hex_group(tag, ExifTagGroup::GENERIC);
    }
    m.set_tag(ExifTag::Orientation(vec![1]));
    m.set_tag(ExifTag::ExifImageWidth(vec![size.0]));
    m.set_tag(ExifTag::ExifImageHeight(vec![size.1]));
    if strip_gps {
        remove_gps(&mut m);
    }
    m
}

#[derive(Clone, Copy)]
enum Encode {
    Jpeg(u8),
    Png,
}

/// The original's ICC profile (empty if none), for outputs decoded by the image crate.
/// `open_oriented` hands back ImageIO's sRGB pixels when resizing or for these formats, so those
/// keep no profile. shortcut: XMP and HDR gain maps are not carried over; add them if edits must keep HDR.
fn icc_of(path: &Path, edge: Option<u32>) -> Vec<u8> {
    use image::ImageDecoder;
    if edge.is_some() || matches!(decode::sniff(path), decode::Kind::Heif | decode::Kind::Avif | decode::Kind::Raw | decode::Kind::Jxl) {
        return Vec::new();
    }
    (|| image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?.icc_profile().ok()?)().unwrap_or_default()
}

/// Fails rather than silently dropping the original's metadata.
fn encode(img: &DynamicImage, how: Encode, meta: Metadata, icc: Vec<u8>) -> Result<Vec<u8>> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let kind = match how {
        Encode::Jpeg(q) => {
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
            encoder.set_icc_profile(icc).map_err(err)?;
            encoder.encode_image(&img.to_rgb8()).map_err(err)?;
            FileExtension::JPEG
        }
        Encode::Png => {
            let mut encoder = image::codecs::png::PngEncoder::new(&mut out);
            encoder.set_icc_profile(icc).map_err(err)?;
            img.write_with_encoder(encoder).map_err(err)?;
            FileExtension::PNG { as_zTXt_chunk: true }
        }
    };
    meta.write_to_vec(&mut out, kind).map_err(|e| format!("Could not keep the photo's metadata: {e}"))?;
    Ok(out)
}

// ---- Files -----------------------------------------------------------------------------------

/// Writes `bytes` next to `target` under a name the scanner ignores, fsyncs, then renames over it.
/// shortcut: mtime is the original's plus 1 ms, so photos dated by mtime keep their place while the
/// changed stat still invalidates caches and triggers re-indexing; revisit if edits get a history.
pub(crate) fn replace_atomically(target: &Path, bytes: &[u8], mtime_from: Option<&Path>) -> Result<()> {
    let name = target.file_name().ok_or("Invalid path")?.to_string_lossy();
    let temp = target.with_file_name(format!(".{name}.still-part"));
    // The copy below would inherit the lock (UF_IMMUTABLE/SF_IMMUTABLE) and could not be written or removed.
    #[cfg(target_os = "macos")]
    if std::fs::metadata(target).is_ok_and(|m| std::os::macos::fs::MetadataExt::st_flags(&m) & 0x2_0002 != 0) {
        return Err("File is locked in Finder".into());
    }
    // A read-only file's copy would be read-only too, and Windows refuses to replace it.
    #[cfg(windows)]
    if std::fs::metadata(target).is_ok_and(|m| m.permissions().readonly()) {
        return Err("File is read-only".into());
    }
    // Left by a crash, or a link planted in a shared folder that the copy would write through.
    let _ = std::fs::remove_file(&temp);
    let result = (|| -> Result<()> {
        // Start from a copy (APFS clone or fcopyfile) so the original's permissions and extended
        // attributes (Finder tags, comments, com.apple.*) survive; truncating keeps both.
        if let Err(e) = std::fs::copy(target, &temp) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(err(e));
            }
        }
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&temp).map_err(err)?;
        file.write_all(bytes).map_err(err)?;
        if let Some(modified) = mtime_from.and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok()) {
            file.set_modified(modified + std::time::Duration::from_millis(1)).map_err(err)?;
        }
        file.sync_all().map_err(err)?;
        std::fs::rename(&temp, target).map_err(err)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// First "name", "name (1)", … that is free in `dir` for every one of `names` (pairs share the number).
fn free_names(dir: &Path, names: &[String]) -> Result<Vec<String>> {
    (0..10_000)
        .map(|n| names.iter().map(|name| numbered_name(name, n)).collect::<Vec<_>>())
        .find(|c| c.iter().all(|name| !dir.join(name).exists()))
        .ok_or_else(|| "No free file name".into())
}

struct Item {
    path: PathBuf,
    taken_at: i64,
    /// `taken_at` is only the file's own date.
    undated: bool,
    partner: Option<PathBuf>,
    video: bool,
    /// Live/Motion Photos and animations: edits would split them from their motion.
    has_motion: bool,
}

fn items(app: &AppHandle, ids: &[i64]) -> Result<Vec<Item>> {
    let state = app.state::<AppState>();
    let guard = state.db_conn.lock().unwrap();
    let c = guard.as_ref().ok_or("Database not initialized")?;
    let mut stmt = c
        .prepare("SELECT p.path,COALESCE(p.taken_at,p.mtime),q.path,p.media_type='video',COALESCE(p.media_subtype,'') IN ('live','motion_embedded','animated'),COALESCE(p.date_source='file',0)
            FROM photos p LEFT JOIN photos q ON q.id=p.paired_id AND q.available=1 WHERE p.id=?1 AND p.available=1")
        .map_err(err)?;
    let mut out = Vec::new();
    for id in ids {
        if let Ok(item) = stmt.query_row([id], |r| {
            Ok(Item {
                path: PathBuf::from(r.get::<_, String>(0)?),
                taken_at: r.get(1)?,
                partner: r.get::<_, Option<String>>(2)?.map(PathBuf::from),
                video: r.get(3)?,
                has_motion: r.get(4)?,
                undated: r.get(5)?,
            })
        }) {
            out.push(item);
        }
    }
    Ok(out)
}

// ---- Export ----------------------------------------------------------------------------------

static EXPORT_CANCEL: AtomicBool = AtomicBool::new(false);

#[derive(serde::Deserialize)]
pub struct ExportOptions {
    /// "original" or "jpeg".
    pub format: String,
    /// Long edge for JPEG; None keeps full size.
    pub edge: Option<u32>,
    pub strip_location: bool,
}

#[derive(serde::Serialize)]
pub struct Report {
    pub paths: Vec<String>,
    pub errors: Vec<String>,
}

fn export_one(item: &Item, dest: &Path, o: &ExportOptions) -> Result<Vec<String>> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("Invalid path");
    if o.format == "jpeg" && !item.video {
        let bytes = std::fs::read(&item.path).map_err(err)?;
        let img = decode::open_oriented(&item.path, o.edge).map_err(err)?;
        let meta = carried_metadata(&bytes, Some(item.taken_at), img.dimensions(), o.strip_location);
        let out = encode(&img, Encode::Jpeg(90), meta, icc_of(&item.path, o.edge))?;
        if o.strip_location {
            check_no_gps(&out)?;
        }
        let stem = item.path.file_stem().unwrap_or_default().to_string_lossy();
        let target = free_names(dest, &[format!("{stem}.jpg")])?.remove(0);
        replace_atomically(&dest.join(&target), &out, None)?;
        return Ok(vec![target]);
    }
    // Originals, byte for byte (videos too in JPEG mode); a Live Photo brings its video.
    let files: Vec<&Path> = std::iter::once(item.path.as_path()).chain(item.partner.as_deref()).collect();
    if o.strip_location && files.len() > 1 {
        return Err("Location can't be removed from a Live Photo's video".into());
    }
    let names = files.iter().map(|f| name(f)).collect::<std::result::Result<Vec<_>, _>>()?;
    let targets = free_names(dest, &names)?;
    for (file, target) in files.iter().zip(&targets) {
        let mut bytes = std::fs::read(file).map_err(err)?;
        if o.strip_location {
            if item.video {
                return Err("Location can't be removed from this format".into());
            }
            let (mut m, kind) = writable_metadata(file, &bytes)?;
            remove_gps(&mut m);
            m.write_to_vec(&mut bytes, kind).map_err(err)?;
            check_no_gps(&bytes)?;
        }
        replace_atomically(&dest.join(target), &bytes, None)?;
    }
    Ok(targets)
}

#[tauri::command]
pub async fn export_photos(ids: Vec<i64>, destination: String, options: ExportOptions, app: AppHandle) -> Result<Report> {
    EXPORT_CANCEL.store(false, Ordering::Release);
    tauri::async_runtime::spawn_blocking(move || {
        let dest = PathBuf::from(&destination);
        if !dest.is_dir() {
            return Err("Choose an existing folder".into());
        }
        let list = items(&app, &ids)?;
        let mut report = Report { paths: Vec::new(), errors: Vec::new() };
        for (done, item) in list.iter().enumerate() {
            if EXPORT_CANCEL.load(Ordering::Acquire) {
                break;
            }
            let _ = app.emit("export_progress", serde_json::json!({"done":done,"total":list.len()}));
            match crate::media::guard::file(|| export_one(item, &dest, &options)).and_then(|r| r) {
                Ok(names) => report.paths.extend(names.iter().map(|n| dest.join(n).to_string_lossy().into_owned())),
                Err(e) => report.errors.push(format!("{}: {e}", item.path.display())),
            }
        }
        Ok(report)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn cancel_export() {
    EXPORT_CANCEL.store(true, Ordering::Release);
}

// ---- Rotate / crop ---------------------------------------------------------------------------

/// Applies `edit` to one photo. Returns the written path and whether it is a copy.
fn edit_one(item: &Item, edit: &Edit, copy: bool) -> Result<(PathBuf, bool)> {
    if item.video || item.has_motion {
        return Err("Videos, Live Photos and animations can't be edited".into());
    }
    let bytes = std::fs::read(&item.path).map_err(err)?;
    let kind = decode::sniff(&item.path);
    let rotate_only = edit.crop.is_none() && edit.angle.abs() < 1e-4 && !edit.flip && edit.color.is_none();
    if !copy && rotate_only && matches!(kind, decode::Kind::Jpeg | decode::Kind::Tiff) {
        let current = exif_of(&bytes)
            .and_then(|e| e.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)))
            .unwrap_or(1);
        let next = rotate_orientation(current, edit.turns);
        let (mut m, ft) = writable_metadata(&item.path, &bytes)?;
        m.remove_tag_by_hex_group(0x0112, ExifTagGroup::GENERIC);
        m.set_tag(little_exif::exif_tag::ExifTag::Orientation(vec![next as u16]));
        let mut out = bytes.clone();
        m.write_to_vec(&mut out, ft).map_err(err)?;
        let written = exif_of(&out).and_then(|e| e.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)));
        if written != Some(next) {
            return Err("Could not write the new orientation".into());
        }
        replace_atomically(&item.path, &out, Some(&item.path))?;
        return Ok((item.path.clone(), false));
    }
    let img = render(decode::open_oriented(&item.path, None).map_err(err)?, edit);
    let in_place = match kind {
        decode::Kind::Jpeg if !copy => Some(Encode::Jpeg(95)),
        decode::Kind::Png if !copy => Some(Encode::Png),
        _ => None,
    };
    // A guess written into the file would pass for the real date from then on. Without it, the edit keeps
    // the original's file date, and so its place.
    let meta = carried_metadata(&bytes, (!item.undated).then_some(item.taken_at), img.dimensions(), false);
    let out = encode(&img, in_place.unwrap_or(Encode::Jpeg(92)), meta, icc_of(&item.path, None))?;
    let target = if in_place.is_some() {
        item.path.clone()
    } else {
        let dir = item.path.parent().ok_or("Invalid path")?;
        let stem = item.path.file_stem().unwrap_or_default().to_string_lossy();
        dir.join(free_names(dir, &[format!("{stem}-edited.jpg")])?.remove(0))
    };
    replace_atomically(&target, &out, Some(&item.path))?;
    Ok((target, in_place.is_none()))
}

#[derive(serde::Serialize)]
pub struct EditReport {
    pub paths: Vec<String>,
    /// How many outputs are copies, including originals that could not be rewritten in place.
    pub copies: usize,
    pub errors: Vec<String>,
}

/// Rotates/crops photos, in place or as copies, then re-indexes their folders.
#[tauri::command]
pub async fn edit_photos(ids: Vec<i64>, edit: Edit, copy: bool, app: AppHandle) -> Result<EditReport> {
    tauri::async_runtime::spawn_blocking(move || {
        let list = items(&app, &ids)?;
        let state = app.state::<AppState>();
        let mut report = EditReport { paths: Vec::new(), copies: 0, errors: Vec::new() };
        let mut dirs = std::collections::BTreeSet::new();
        for item in &list {
            // Held per photo so the scanner never reads a file mid-replace.
            let gate = state.indexer.gate.lock().unwrap();
            let result = crate::media::guard::file(|| edit_one(item, &edit, copy)).and_then(|r| r);
            drop(gate);
            match result {
                Ok((path, is_copy)) => {
                    report.copies += is_copy as usize;
                    dirs.extend(path.parent().map(Path::to_path_buf));
                    report.paths.push(path.to_string_lossy().into_owned());
                }
                Err(e) => report.errors.push(format!("{}: {e}", item.path.display())),
            }
        }
        for dir in dirs {
            crate::reconcile(&app, &dir);
        }
        Ok(report)
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_link_planted_at_the_temporary_name_is_not_written_through() {
        let dir = std::env::temp_dir().join(format!("still-planted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jpg"), b"old").unwrap();
        std::fs::write(dir.join("victim"), b"keep").unwrap();
        std::os::unix::fs::symlink(dir.join("victim"), dir.join(".a.jpg.still-part")).unwrap();
        replace_atomically(&dir.join("a.jpg"), b"new", None).unwrap();
        assert_eq!(std::fs::read(dir.join("a.jpg")).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("victim")).unwrap(), b"keep");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn orientation_math() {
        assert_eq!(rotate_orientation(1, 1), 6);
        assert_eq!(rotate_orientation(6, 1), 3);
        assert_eq!(rotate_orientation(8, 1), 1);
        assert_eq!(rotate_orientation(1, -1), 8);
        assert_eq!(rotate_orientation(3, 2), 1);
        // Mirrored: transpose (5) turned clockwise is a plain horizontal mirror (2).
        assert_eq!(rotate_orientation(5, 1), 2);
        assert_eq!(rotate_orientation(2, 1), 7);
        assert_eq!(rotate_orientation(0, 1), 6); // invalid tag treated as upright
        for o in 1..=8 {
            assert_eq!(rotate_orientation(rotate_orientation(o, 1), -1), o);
            assert_eq!(rotate_orientation(o, 4), o);
        }
    }

    #[test]
    fn crop_geometry() {
        assert_eq!(straighten_zoom(400.0, 300.0, 0.0), 1.0);
        assert!((straighten_zoom(100.0, 100.0, std::f64::consts::FRAC_PI_2) - 1.0).abs() < 1e-9);
        let z = straighten_zoom(400.0, 300.0, 10f64.to_radians());
        // Every frame corner maps back inside the source.
        let (s, c) = 10f64.to_radians().sin_cos();
        for (dx, dy) in [(-200.0, -150.0), (200.0, -150.0), (-200.0, 150.0), (200.0, 150.0)] {
            let (sx, sy) = ((c * dx + s * dy) / z, (-s * dx + c * dy) / z);
            assert!(sx.abs() <= 200.0 + 1e-9 && sy.abs() <= 150.0 + 1e-9);
        }
        assert_eq!(crop_pixels([0.0, 0.0, 1.0, 1.0], 400, 300), (0, 0, 400, 300));
        assert_eq!(crop_pixels([0.25, 0.5, 0.5, 0.5], 400, 300), (100, 150, 200, 150));
        assert_eq!(crop_pixels([0.9, 0.9, 0.5, 0.0], 10, 10), (9, 9, 1, 1));

        let img = DynamicImage::new_rgb8(40, 30);
        let edited = render(img.clone(), &Edit { turns: 1, crop: Some([0.0, 0.0, 0.5, 1.0]), ..Default::default() });
        assert_eq!(edited.dimensions(), (15, 40));
        assert_eq!(render(img, &Edit { turns: -1, angle: 5.0, ..Default::default() }).dimensions(), (30, 40));
    }

    #[test]
    fn flip_and_color() {
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(2, 1, |x, _| image::Rgb([x as u8 * 200, 50, 100])));
        let flipped = render(img.clone(), &Edit { flip: true, ..Default::default() }).to_rgb8();
        assert_eq!(flipped.get_pixel(0, 0).0, [200, 50, 100]);
        let identity = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.];
        assert_eq!(render(img.clone(), &Edit { color: Some(identity), ..Default::default() }).to_rgb8(), img.to_rgb8());
        // Brightness offset of +0.1 adds ~26 and clamps at 255.
        let mut bright = identity;
        bright[3] = 0.1;
        bright[7] = 0.1;
        bright[11] = 0.1;
        assert_eq!(render(img, &Edit { color: Some(bright), ..Default::default() }).to_rgb8().get_pixel(1, 0).0, [226, 76, 126]);
    }

    #[test]
    fn rotate_and_copy_jpeg() {
        let dir = std::env::temp_dir().join(format!("still-edit-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jpg");
        let img = DynamicImage::new_rgb8(40, 30);
        let icc = b"stand-in ICC profile".to_vec();
        std::fs::write(&path, encode(&img, Encode::Jpeg(90), carried_metadata(&[], Some(1_700_000_000), (40, 30), false), icc.clone()).unwrap()).unwrap();
        let item = Item { path: path.clone(), taken_at: 0, undated: false, partner: None, video: false, has_motion: false };
        let rotate = Edit { turns: 1, ..Default::default() };
        assert_eq!(edit_one(&item, &rotate, false).unwrap(), (path.clone(), false));
        let e = exif_of(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(e.get_field(Tag::Orientation, In::PRIMARY).unwrap().value.get_uint(0), Some(6));
        assert!(e.get_field(Tag::DateTimeOriginal, In::PRIMARY).is_some());
        assert_eq!(decode::open_oriented(&path, None).unwrap().dimensions(), (30, 40));
        // Copies never overwrite: the second one is numbered.
        let (first, _) = edit_one(&item, &rotate, true).unwrap();
        let (second, _) = edit_one(&item, &rotate, true).unwrap();
        assert_eq!(first, dir.join("a-edited.jpg"));
        assert_eq!(second, dir.join("a-edited (1).jpg"));
        assert_eq!(image::open(&first).unwrap().dimensions(), (40, 30));
        assert_eq!(icc_of(&first, None), icc, "re-encoded copy keeps the colour profile");
        // An edit gives a photo without a date of its own the one Still knows, but never a guess.
        let plain = dir.join("plain.jpg");
        std::fs::write(&plain, encode(&img, Encode::Jpeg(90), carried_metadata(&[], None, (40, 30), false), Vec::new()).unwrap()).unwrap();
        for undated in [false, true] {
            let item = Item { path: plain.clone(), taken_at: 1_408_104_000, undated, partner: None, video: false, has_motion: false };
            let (copy, _) = edit_one(&item, &rotate, true).unwrap();
            let e = exif_of(&std::fs::read(&copy).unwrap()).unwrap();
            assert_eq!(e.get_field(Tag::DateTimeOriginal, In::PRIMARY).is_none(), undated);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Finder tags, comments and the Finder lock are macOS features (`xattr`, `chflags`).
    #[cfg(target_os = "macos")]
    #[test]
    fn replace_keeps_mode_and_xattrs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("still-replace-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jpg");
        std::fs::write(&path, b"old bytes").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let xattr = |args: &[&str]| std::process::Command::new("/usr/bin/xattr").args(args).arg(&path).output().unwrap();
        assert!(xattr(&["-w", "com.apple.metadata:kMDItemFinderComment", "kept"]).status.success());
        replace_atomically(&path, b"new", Some(&path)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(xattr(&["-p", "com.apple.metadata:kMDItemFinderComment"]).stdout, b"kept\n");
        // A Finder-locked original is refused before any temp file exists.
        let chflags = |flag: &str| assert!(std::process::Command::new("/usr/bin/chflags").arg(flag).arg(&path).status().unwrap().success());
        chflags("uchg");
        assert_eq!(replace_atomically(&path, b"x", None), Err("File is locked in Finder".into()));
        chflags("nouchg");
        assert!(!dir.join(".a.jpg.still-part").exists());
        // A target that does not exist yet (exports) is simply created.
        replace_atomically(&dir.join("b.jpg"), b"b", None).unwrap();
        assert_eq!(std::fs::read(dir.join("b.jpg")).unwrap(), b"b");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What holds on every OS: the bytes are replaced, the mtime is just after the source's, no
    /// temp file is left and a new target is created. Unix keeps the mode; Windows refuses a
    /// read-only original instead of failing halfway.
    #[test]
    fn replace_atomically_on_every_os() {
        let dir = std::env::temp_dir().join(format!("still-replace-any-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jpg");
        std::fs::write(&path, b"old bytes").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        }
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        replace_atomically(&path, b"new", Some(&path)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let after = std::fs::metadata(&path).unwrap();
        assert!(after.modified().unwrap() > before, "the edit is newer than the original");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(after.permissions().mode() & 0o777, 0o640);
        }
        #[cfg(windows)]
        {
            let mut readonly = after.permissions();
            readonly.set_readonly(true);
            std::fs::set_permissions(&path, readonly.clone()).unwrap();
            assert_eq!(replace_atomically(&path, b"x", None), Err("File is read-only".into()));
            assert_eq!(std::fs::read(&path).unwrap(), b"new", "a refused edit leaves the original alone");
            readonly.set_readonly(false);
            std::fs::set_permissions(&path, readonly).unwrap();
        }
        assert!(!dir.join(".a.jpg.still-part").exists());
        replace_atomically(&dir.join("b.jpg"), b"b", None).unwrap();
        assert_eq!(std::fs::read(dir.join("b.jpg")).unwrap(), b"b");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
