use exif::{In, Tag, Value};
use little_exif::exif_tag::ExifTag;
use little_exif::rational::uR64;
use std::time::SystemTime;

use crate::{db::MediaRecord, places};


/// EXIF capture times are local wall-clock time with no zone; read them in the Mac's zone,
/// the same zone the timeline and date editor display in.
pub fn local_timestamp(naive: chrono::NaiveDateTime) -> Option<i64> {
    use chrono::TimeZone;
    // A spring-forward gap time does not exist; read it as the hour after, as clocks do.
    let at = |t| chrono::Local.from_local_datetime(&t).earliest();
    at(naive).or_else(|| at(naive + chrono::Duration::hours(1))).map(|d| d.timestamp())
}

/// False for what videos and Google's files hold when nobody knew the date: zero, which is 1970 or, in
/// QuickTime, 1904, or a day still to come. (EXIF is not checked: people also set those dates by hand.)
pub fn clock_was_set(taken: i64) -> bool {
    const DAY: i64 = 86_400;
    const QUICKTIME_ZERO: i64 = -2_082_844_800;
    taken.abs() > DAY && (taken - QUICKTIME_ZERO).abs() > DAY && taken < chrono::Utc::now().timestamp() + 2 * DAY
}

const PHOTO_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "heic", "heif", "hif", "heics", "avif", "apng", "raw", "tiff",
    "tif", "bmp", "gif", "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "raf", "orf", "rw2",
    "pef", "srw", "jxl",
];
const VIDEO_EXTS: &[&str] = &["mp4", "mov", "avi", "mkv", "webm", "m4v", "3gp", "ts"];
const THUMB_SIZE: u32 = 512;
/// Versioned independently of face inputs because preview decoding may change.
/// Also listed in the asset protocol scope in tauri.conf.json.
pub const THUMB_DIR: &str = "thumbs-v5";
const THUMB_QUALITY: f32 = 78.0;
pub const THUMB_VERSION: &str = "thumb-webp512-v4";

pub fn is_supported(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| {
            let ext = s.to_lowercase();
            PHOTO_EXTS.contains(&ext.as_str()) || VIDEO_EXTS.contains(&ext.as_str())
        })
        .unwrap_or(false)
}

pub struct Thumbnail {
    pub path: String,
    /// Available for a cold render; cache hits can already have a catalog hash.
    pub thumbhash: Option<String>,
}

pub fn thumbnail(path: &std::path::Path, dir: &std::path::Path) -> Option<Thumbnail> {
    std::fs::create_dir_all(dir).ok()?;
    let cached = thumbnail_cache_path(path, dir)?;
    if cached.is_file() {
        return Some(Thumbnail {
            path: cached.to_string_lossy().into_owned(),
            thumbhash: None,
        });
    }
    let ext = path.extension()?.to_str()?.to_lowercase();
    let kind = crate::media::decode::sniff(path);
    if !matches!(
        kind,
        crate::media::decode::Kind::Video | crate::media::decode::Kind::Unknown
    ) || (kind == crate::media::decode::Kind::Unknown && PHOTO_EXTS.contains(&ext.as_str()))
    {
        generate_photo_thumb(path, dir)
    } else if VIDEO_EXTS.contains(&ext.as_str()) {
        generate_video_thumb(path, dir)
    } else {
        None
    }
}

/// Cache identity changes with the original's stat and crop coordinates.
pub fn face_cache_path(
    path: &std::path::Path,
    bbox: &str,
    cache: &std::path::Path,
) -> std::path::PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hash = xxhash_rust::xxh3::Xxh3::new();
    path.hash(&mut hash);
    bbox.hash(&mut hash);
    if matches!(
        crate::media::decode::sniff(path),
        crate::media::decode::Kind::Heif
            | crate::media::decode::Kind::Avif
            | crate::media::decode::Kind::Raw
            | crate::media::decode::Kind::Jxl
    ) {
        "oriented-v2"
    } else {
        "oriented-v1"
    }
    .hash(&mut hash);
    if let Ok(meta) = std::fs::metadata(path) {
        meta.len().hash(&mut hash);
        meta.modified().ok().hash(&mut hash);
    }
    cache.join(format!("{:x}.jpg", hash.finish()))
}

/// Generate a thumbnail for a photo and save it to the cache dir.
/// Returns the thumb path on success.
fn generate_photo_thumb(path: &std::path::Path, thumb_dir: &std::path::Path) -> Option<Thumbnail> {
    let thumb_path = thumbnail_cache_path(path, thumb_dir)?;
    let img = crate::media::decode::open_oriented(path, Some(THUMB_SIZE)).ok()?;
    let hash = thumbhash(&img);
    let temporary = crate::media::cache::temporary(&thumb_path);
    write_webp(&img, &temporary)?;
    std::fs::rename(&temporary, &thumb_path).ok()?;
    Some(Thumbnail {
        path: thumb_path.to_string_lossy().into_owned(),
        thumbhash: Some(hash),
    })
}

/// Grid thumbnails are lossy WebP; `image` only encodes lossless WebP, which is larger than JPEG.
fn write_webp(img: &image::DynamicImage, output: &std::path::Path) -> Option<()> {
    let rgba = image::DynamicImage::ImageRgba8(img.thumbnail(THUMB_SIZE, THUMB_SIZE).to_rgba8());
    let encoded = webp::Encoder::from_image(&rgba).ok()?.encode(THUMB_QUALITY);
    std::fs::write(output, &*encoded).ok()
}

/// Hash pixels before encoding: no second WebP decode on a cold thumbnail.
pub fn thumbhash(image: &image::DynamicImage) -> String {
    use base64::Engine;
    let small = image.thumbnail(100, 100).to_rgba8();
    let hash = thumbhash::rgba_to_thumb_hash(
        small.width() as usize,
        small.height() as usize,
        small.as_raw(),
    );
    base64::engine::general_purpose::STANDARD.encode(hash)
}

/// A PNG's EXIF DateTimeOriginal. Still writes a PNG's EXIF as a zTXt "Raw profile type exif"
/// chunk (little_exif), which kamadak-exif does not read; on macOS ImageIO reads it instead.
/// Without this, a date edited on Windows or Linux would not survive the next scan.
#[cfg(not(target_os = "macos"))]
fn png_exif_datetime(path: &std::path::Path) -> Option<String> {
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("png") {
        return None;
    }
    let metadata = little_exif::metadata::Metadata::new_from_path(path).ok()?;
    let date = metadata.get_tag_by_hex(0x9003, None).find_map(|tag| match tag {
        ExifTag::DateTimeOriginal(value) => Some(value.clone()),
        _ => None,
    });
    date
}

/// Generate a video thumbnail: AVFoundation on macOS, ffmpeg (when installed) elsewhere.
/// None when no frame could be read.
fn generate_video_thumb(path: &std::path::Path, thumb_dir: &std::path::Path) -> Option<Thumbnail> {
    let thumb_path = thumbnail_cache_path(path, thumb_dir)?;
    let temporary = crate::media::cache::temporary(&thumb_path);
    #[cfg(target_os = "macos")]
    {
        crate::media::decode::native_file(path, &temporary, THUMB_SIZE, Some(0)).ok()?;
        return finish_video_thumb(&temporary, &thumb_path);
    }
    #[cfg(not(target_os = "macos"))]
    {
        // One second in skips black lead-in frames; very short clips fall back to the first frame.
        let frame = |ms| crate::media::video::ffmpeg_frame(path, &temporary, ms, THUMB_SIZE);
        frame(1000).or_else(|_| frame(0)).ok()?;
        finish_video_thumb(&temporary, &thumb_path)
    }
}

fn finish_video_thumb(frame: &std::path::Path, thumb_path: &std::path::Path) -> Option<Thumbnail> {
    let decoded = image::open(frame).ok();
    let _ = std::fs::remove_file(frame);
    let decoded = decoded?;
    let hash = thumbhash(&decoded);
    write_webp(&decoded, frame)?;
    std::fs::rename(frame, thumb_path).ok()?;
    Some(Thumbnail {
        path: thumb_path.to_string_lossy().into_owned(),
        thumbhash: Some(hash),
    })
}

fn convert_to_dms(mut decimal: f64) -> Vec<uR64> {
    decimal = decimal.abs();
    let degrees = decimal.floor();
    let minutes = ((decimal - degrees) * 60.0).floor();
    let seconds = (decimal - degrees - minutes / 60.0) * 3600.0;
    vec![
        uR64::from(degrees),
        uR64::from(minutes),
        uR64::from(seconds),
    ]
}

pub fn update_metadata(
    path: &str,
    new_date: Option<String>,
    new_lat: Option<f64>,
    new_lng: Option<f64>,
    new_description: Option<String>,
) -> Result<(), String> {
    crate::media::guard::file(|| write_metadata(path, new_date, new_lat, new_lng, new_description))?
}

fn write_metadata(
    path: &str,
    new_date: Option<String>,
    new_lat: Option<f64>,
    new_lng: Option<f64>,
    new_description: Option<String>,
) -> Result<(), String> {
    let p = std::path::Path::new(path);
    let mut bytes = std::fs::read(p).map_err(|e| e.to_string())?;
    let (mut metadata, kind) = crate::edit::writable_metadata(p, &bytes)?;
    // little_exif rewrites a PNG's XMP chunk and breaks it (badly on a second pass); the original goes back below.
    let xmp = png_xmp(&bytes).map(|r| bytes[r].to_vec());
    let mut modified = false;

    if let Some(mut date_str) = new_date {
        date_str = date_str.replace("-", ":").replace("T", " ");
        if date_str.len() == 16 {
            date_str.push_str(":00");
        }
        let naive = chrono::NaiveDateTime::parse_from_str(&date_str, "%Y:%m:%d %H:%M:%S").map_err(|e| e.to_string())?;
        let at = local_timestamp(naive).ok_or("Date does not exist in this time zone")?;
        // The Mac's offset for that date, so the file reads back as the instant the index stores.
        let offset = chrono::FixedOffset::east_opt((naive.and_utc().timestamp() - at) as i32).ok_or("Invalid time zone offset")?;
        metadata.set_tag(ExifTag::DateTimeOriginal(date_str));
        metadata.set_tag(ExifTag::OffsetTimeOriginal(offset.to_string()));
        modified = true;
    }

    if let (Some(lat), Some(lng)) = (new_lat, new_lng) {
        let lat_ref = if lat >= 0.0 {
            "N".to_string()
        } else {
            "S".to_string()
        };
        let lng_ref = if lng >= 0.0 {
            "E".to_string()
        } else {
            "W".to_string()
        };
        metadata.set_tag(ExifTag::GPSLatitudeRef(lat_ref));
        metadata.set_tag(ExifTag::GPSLongitudeRef(lng_ref));
        metadata.set_tag(ExifTag::GPSLatitude(convert_to_dms(lat)));
        metadata.set_tag(ExifTag::GPSLongitude(convert_to_dms(lng)));
        modified = true;
    }

    // Read back by ImageIO as the TIFF ImageDescription (media/native.m → details "description").
    if let Some(description) = new_description {
        metadata.set_tag(ExifTag::ImageDescription(description.trim().to_string()));
        modified = true;
    }

    if modified {
        metadata.write_to_vec(&mut bytes, kind).map_err(|e| e.to_string())?;
        if let (Some(old), Some(new)) = (xmp, png_xmp(&bytes)) {
            bytes.splice(new, old);
        }
        // mtime moves by 1 ms only: files dated by mtime keep their place, caches still see the change.
        crate::edit::replace_atomically(p, &bytes, Some(p))?;
    }

    Ok(())
}

/// Byte range of a PNG's XMP text chunk: length, type, data and CRC.
fn png_xmp(bytes: &[u8]) -> Option<std::ops::Range<usize>> {
    if !bytes.starts_with(b"\x89PNG") {
        return None;
    }
    let at = bytes.windows(26).position(|w| &w[8..] == b"XML:com.adobe.xmp\0")?;
    let len = u32::from_be_bytes(bytes[at..at + 4].try_into().ok()?) as usize;
    Some(at..at + 12 + len).filter(|r| r.end <= bytes.len())
}

/// `None` for anything that is not a readable photo or video, including one that breaks a parser.
pub fn parse_single_file(
    path: &std::path::Path,
    kind: crate::media::decode::Kind,
) -> Option<(MediaRecord, crate::media::metadata::Metadata)> {
    crate::media::guard::file(|| read_single_file(path, kind)).ok().flatten()
}

fn read_single_file(
    path: &std::path::Path,
    kind: crate::media::decode::Kind,
) -> Option<(MediaRecord, crate::media::metadata::Metadata)> {
    let ext = path.extension()?.to_str()?.to_lowercase();

    let is_photo = !matches!(
        kind,
        crate::media::decode::Kind::Video | crate::media::decode::Kind::Unknown
    ) || (kind == crate::media::decode::Kind::Unknown
        && PHOTO_EXTS.contains(&ext.as_str()));
    let is_video = kind == crate::media::decode::Kind::Video
        || (!is_photo && VIDEO_EXTS.contains(&ext.as_str()));

    if !is_photo && !is_video {
        return None;
    }

    let fs_meta = std::fs::metadata(path).ok()?;
    let size = fs_meta.len() as i64;
    let mtime = fs_meta
        .modified()
        .unwrap_or(SystemTime::now())
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let rich = crate::media::metadata::probe(path, is_video);
    #[cfg(not(target_os = "macos"))]
    let mut orientation = 1;
    let mut record = if is_photo {
        let mut taken_at = None;
        let mut saved_at = None;
        let mut city = None;
        let mut country = None;
        let mut lat = None;
        let mut lng = None;
        let mut width = None;
        let mut height = None;

        if let Ok(file) = std::fs::File::open(path) {
            let mut bufreader = std::io::BufReader::new(file);
            if let Some(exif) = crate::media::metadata::read_exif(&mut bufreader) {
                #[cfg(not(target_os = "macos"))]
                if let Some(value) = exif.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)) {
                    orientation = value;
                }
                if let Some(w) = exif.get_field(Tag::PixelXDimension, In::PRIMARY) {
                    width = w.value.get_uint(0);
                } else if let Some(w) = exif.get_field(Tag::ImageWidth, In::PRIMARY) {
                    width = w.value.get_uint(0);
                }
                if let Some(h) = exif.get_field(Tag::PixelYDimension, In::PRIMARY) {
                    height = h.value.get_uint(0);
                } else if let Some(h) = exif.get_field(Tag::ImageLength, In::PRIMARY) {
                    height = h.value.get_uint(0);
                }

                // "2024-06-15 14:30:00" is how kamadak-exif displays a date; the raw EXIF form is "2024:06:15 14:30:00".
                let date = |tag: Tag, offsets: [Tag; 2]| {
                    let text = |tag| exif.get_field(tag, In::PRIMARY).map(|f| f.value.display_as(f.tag).to_string().replace('"', ""));
                    let s = text(tag)?;
                    let parsed = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M:%S")
                        .or_else(|_| chrono::NaiveDateTime::parse_from_str(&s, "%Y:%m:%d %H:%M:%S"))
                        .ok()?;
                    // An EXIF offset makes the wall-clock time an exact instant; without one, read it in the Mac's zone.
                    match offsets.into_iter().find_map(text).and_then(|o| o.parse::<chrono::FixedOffset>().ok()) {
                        Some(offset) => parsed.and_local_timezone(offset).single().map(|d| d.timestamp()),
                        None => local_timestamp(parsed),
                    }
                };
                taken_at = date(Tag::DateTimeOriginal, [Tag::OffsetTimeOriginal, Tag::OffsetTime]);
                saved_at = date(Tag::DateTime, [Tag::OffsetTime, Tag::OffsetTimeOriginal]);

                if let (Some(lat_f), Some(lng_f)) = (
                    exif.get_field(Tag::GPSLatitude, In::PRIMARY),
                    exif.get_field(Tag::GPSLongitude, In::PRIMARY),
                ) {
                    let lat_ref_str = exif
                        .get_field(Tag::GPSLatitudeRef, In::PRIMARY)
                        .map(|r| r.value.display_as(r.tag).to_string())
                        .unwrap_or_default();
                    let lng_ref_str = exif
                        .get_field(Tag::GPSLongitudeRef, In::PRIMARY)
                        .map(|r| r.value.display_as(r.tag).to_string())
                        .unwrap_or_default();

                    if let (Some(l), Some(g)) = (
                        convert_gps(&lat_f.value, &lat_ref_str),
                        convert_gps(&lng_f.value, &lng_ref_str),
                    ) {
                        lat = Some(l);
                        lng = Some(g);
                        let place = places::nearest(l, g);
                        city = Some(place.0.to_string());
                        country = Some(place.1.to_string());
                    }
                }
            }
        }

        if taken_at.is_none() {
            #[cfg(target_os = "macos")]
            let exif_datetime = rich.exif_datetime.clone();
            #[cfg(not(target_os = "macos"))]
            let exif_datetime = rich.exif_datetime.clone().or_else(|| png_exif_datetime(path));
            if let Some(Ok(parsed)) = exif_datetime.as_deref().map(|s| {
                chrono::NaiveDateTime::parse_from_str(s.trim().trim_end_matches('\0'), "%Y:%m:%d %H:%M:%S")
            }) {
                taken_at = local_timestamp(parsed);
            }
        }

        MediaRecord {
            path: path.to_string_lossy().to_string(),
            size,
            mtime,
            taken_at,
            saved_at,
            city,
            country,
            lat,
            lng,
            width,
            height,
            media_type: "photo".to_string(),
            duration: None,
        }
    } else {
        // Video
        let duration = rich.anim_duration_ms.map(|ms| ms / 1000);

        MediaRecord {
            path: path.to_string_lossy().to_string(),
            size,
            mtime,
            taken_at: rich.taken_at.filter(|t| clock_was_set(*t)),
            saved_at: None,
            city: None,
            country: None,
            lat: None,
            lng: None,
            width: None,
            height: None,
            media_type: "video".to_string(),
            duration,
        }
    };
    #[cfg(not(target_os = "macos"))]
    if is_photo {
        // The size of the picture itself, as shown. EXIF only repeats it, if at all, and before rotation.
        // (RAW files look like a TIFF of their small preview, and the other three need a system codec.)
        use crate::media::decode::Kind;
        if !matches!(kind, Kind::Raw | Kind::Heif | Kind::Avif | Kind::Jxl) {
            let reader = image::ImageReader::open(path).and_then(|r| r.with_guessed_format());
            if let Some((w, h)) = reader.ok().and_then(|r| r.into_dimensions().ok()) {
                (record.width, record.height) = (Some(w), Some(h));
            }
        }
        if orientation >= 5 {
            std::mem::swap(&mut record.width, &mut record.height);
        }
    }
    record.width = rich.width.or(record.width);
    record.height = rich.height.or(record.height);
    if let (Some(lat), Some(lng)) = (rich.lat, rich.lng) {
        record.lat = Some(lat);
        record.lng = Some(lng);
        let place = places::nearest(lat, lng);
        record.city = Some(place.0.to_string());
        record.country = Some(place.1.to_string());
    }
    Some((record, rich))
}

fn convert_gps(val: &Value, ref_str: &str) -> Option<f64> {
    let (d, m, s) = match val {
        Value::Rational(ref arr) if arr.len() >= 3 => {
            (arr[0].to_f64(), arr[1].to_f64(), arr[2].to_f64())
        }
        Value::SRational(ref arr) if arr.len() >= 3 => {
            (arr[0].to_f64(), arr[1].to_f64(), arr[2].to_f64())
        }
        _ => return None,
    };
    let mut decimal = d + (m / 60.0) + (s / 3600.0);
    let upper = ref_str.to_uppercase();
    if upper.contains('S') || upper.contains('W') {
        decimal = -decimal;
    }
    Some(decimal)
}

/// Locate cached previews without decoding an image or taking the generation lock.
pub fn thumbnail_cache_path(
    path: &std::path::Path,
    thumb_dir: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let stem = path.file_stem()?.to_string_lossy();
    let hash = {
        use std::hash::{Hash, Hasher};
        let mut h = xxhash_rust::xxh3::Xxh3::new();
        path.to_string_lossy().hash(&mut h);
        THUMB_VERSION.hash(&mut h);
        let meta = std::fs::metadata(path).ok()?;
        meta.len().hash(&mut h);
        meta.modified().ok()?.hash(&mut h);
        h.finish()
    };
    let suffix = if VIDEO_EXTS.contains(&path.extension()?.to_str()?.to_lowercase().as_str()) {
        "_vid"
    } else {
        ""
    };
    let thumb_name = format!("{stem}_{hash}{suffix}.webp");
    Some(thumb_dir.join(&thumb_name))
}

/// Invalidate only disposable catalog preview metadata when its decode policy changes.
/// Folder records and face input revisions are deliberately untouched.
pub fn prepare_thumbnail_cache(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    use rusqlite::OptionalExtension;
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS preview_cache_version(singleton INTEGER PRIMARY KEY CHECK(singleton=1),version TEXT NOT NULL)")?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT version FROM preview_cache_version WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if previous.as_deref() != Some(THUMB_VERSION) {
        tx.execute("UPDATE photos SET thumbhash=NULL WHERE thumbhash IS NOT NULL", [])?;
        tx.execute("INSERT INTO preview_cache_version VALUES(1,?1) ON CONFLICT(singleton) DO UPDATE SET version=excluded.version", [THUMB_VERSION])?;
    }
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// EXIF as the Python library piexif writes it (and so many scripts and apps): the EXIF and GPS
    /// blocks lack the closing "no next block" field, which a strict reader rejects as a whole.
    #[test]
    fn slightly_malformed_exif_still_gives_the_date_and_place() {
        let tiff: &[u8] = b"\x4d\x4d\x00\x2a\x00\x00\x00\x08\x00\x03\x01\x0f\x00\x02\x00\x00\x00\x07\x00\x00\x00\x32\x87\x69\
            \x00\x04\x00\x00\x00\x01\x00\x00\x00\x39\x88\x25\x00\x04\x00\x00\x00\x01\x00\x00\x00\x6e\x00\x00\
            \x00\x00\x47\x6f\x6f\x67\x6c\x65\x00\x00\x02\x90\x03\x00\x02\x00\x00\x00\x14\x00\x00\x00\x53\x90\
            \x11\x00\x02\x00\x00\x00\x07\x00\x00\x00\x67\x32\x30\x32\x35\x3a\x30\x38\x3a\x30\x32\x20\x30\x38\
            \x3a\x30\x30\x3a\x30\x30\x00\x2b\x30\x35\x3a\x33\x30\x00\x00\x04\x00\x01\x00\x02\x00\x00\x00\x02\
            \x4e\x00\x00\x00\x00\x02\x00\x05\x00\x00\x00\x03\x00\x00\x00\xa0\x00\x03\x00\x02\x00\x00\x00\x02\
            \x45\x00\x00\x00\x00\x04\x00\x05\x00\x00\x00\x03\x00\x00\x00\xb8\x00\x00\x00\x0f\x00\x00\x00\x01\
            \x00\x00\x00\x1d\x00\x00\x00\x01\x00\x00\x00\x18\x00\x00\x00\x01\x00\x00\x00\x49\x00\x00\x00\x01\
            \x00\x00\x00\x31\x00\x00\x00\x01\x00\x00\x00\x0c\x00\x00\x00\x01";
        let mut jpg = Vec::new();
        image::DynamicImage::new_rgb8(8, 8).write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
        let mut app1 = vec![0xff, 0xe1];
        app1.extend(((tiff.len() + 8) as u16).to_be_bytes());
        app1.extend(b"Exif\0\0");
        app1.extend(tiff);
        jpg.splice(2..2, app1);
        let path = std::env::temp_dir().join(format!("still-piexif-{}.jpg", std::process::id()));
        std::fs::write(&path, jpg).unwrap();
        let (record, _) = parse_single_file(&path, crate::media::decode::sniff(&path)).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(record.taken_at, Some(1_754_101_800)); // 2025-08-02 08:00 +05:30
        if !cfg!(target_os = "macos") {
            assert_eq!((record.width, record.height), (Some(8), Some(8)));
        }
        assert!((record.lat.unwrap() - 15.49).abs() < 0.001 && (record.lng.unwrap() - 73.82).abs() < 0.001);
    }

    #[test]
    fn editing_a_damaged_jpeg_fails_and_leaves_it_as_it_was() {
        let path = std::env::temp_dir().join(format!("still-damaged-{}.jpg", std::process::id()));
        // An APP0 segment that says it is 0 bytes long, which panics inside little_exif.
        let bytes = b"\xff\xd8\xff\xe0\0\0JFIF\0\xff\xd9";
        std::fs::write(&path, bytes).unwrap();
        let result = update_metadata(path.to_str().unwrap(), None, None, None, Some("x".into()));
        let after = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(result.is_err());
        assert_eq!(after, bytes);
    }

    #[test]
    fn date_edit_writes_offset_and_keeps_png_xmp() {
        let dir = std::env::temp_dir().join(format!("still-scanner-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wall = chrono::NaiveDate::from_ymd_opt(2024, 6, 15).unwrap().and_hms_opt(22, 0, 0).unwrap();
        let taken_at = |p: &std::path::Path| parse_single_file(p, crate::media::decode::sniff(p)).unwrap().0.taken_at;

        // Written with the Mac's offset, it reads back as the same instant the index stores.
        let jpg = dir.join("a.jpg");
        image::RgbImage::new(8, 8).save(&jpg).unwrap();
        update_metadata(jpg.to_str().unwrap(), Some("2024-06-15T22:00".into()), None, None, None).unwrap();
        assert_eq!(taken_at(&jpg), local_timestamp(wall));
        // A camera's own offset wins over the Mac's zone.
        let mut bytes = std::fs::read(&jpg).unwrap();
        let mut m = little_exif::metadata::Metadata::new_from_vec(&bytes, little_exif::filetype::FileExtension::JPEG).unwrap();
        m.set_tag(ExifTag::OffsetTimeOriginal("+09:00".into()));
        m.write_to_vec(&mut bytes, little_exif::filetype::FileExtension::JPEG).unwrap();
        std::fs::write(&jpg, &bytes).unwrap();
        assert_eq!(taken_at(&jpg), Some(wall.and_utc().timestamp() - 9 * 3600));

        // PNG XMP survives repeated edits byte for byte.
        let png = dir.join("b.png");
        image::RgbImage::new(8, 8).save(&png).unwrap();
        let mut bytes = std::fs::read(&png).unwrap();
        let crc = |d: &[u8]| !d.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ b as u32, |c, _| if c & 1 == 1 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 }));
        let body = [b"iTXtXML:com.adobe.xmp\0\0\0\0\0".as_slice(), br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:exif="http://ns.adobe.com/exif/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/"><exif:ISOSpeedRatings><rdf:Seq><rdf:li>500</rdf:li></rdf:Seq></exif:ISOSpeedRatings><dc:format>kept</dc:format></rdf:Description></rdf:RDF></x:xmpmeta>"#].concat();
        let chunk = [&(body.len() as u32 - 4).to_be_bytes()[..], &body, &crc(&body).to_be_bytes()].concat();
        let end = bytes.len() - 12; // before IEND
        bytes.splice(end..end, chunk.clone());
        std::fs::write(&png, &bytes).unwrap();
        for _ in 0..2 {
            update_metadata(png.to_str().unwrap(), Some("2024-06-15T22:00".into()), None, None, None).unwrap();
            let after = std::fs::read(&png).unwrap();
            assert_eq!(&after[png_xmp(&after).unwrap()], chunk.as_slice());
        }
        assert_eq!(taken_at(&png), local_timestamp(wall));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
