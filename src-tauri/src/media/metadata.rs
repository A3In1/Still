use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Metadata {
    pub media_subtype: String,
    pub content_id: Option<String>,
    pub frame_count: Option<i64>,
    pub anim_duration_ms: Option<i64>,
    pub motion_offset: Option<i64>,
    pub motion_length: Option<i64>,
    pub still_time_ms: Option<i64>,
    pub color_profile: Option<String>,
    pub hdr: Option<bool>,
    /// XMP GPano:ProjectionType, e.g. "equirectangular" for 360° photo spheres.
    pub projection: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub taken_at: Option<i64>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    /// ImageIO's EXIF DateTimeOriginal; covers RAW containers kamadak-exif cannot read.
    pub exif_datetime: Option<String>,
}
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn gphotos_metadata(path: *const std::ffi::c_char, video: i32) -> *mut std::ffi::c_char;
    fn gphotos_free(value: *mut std::ffi::c_char);
    fn gphotos_volume(path: *const std::ffi::c_char, available: *mut i64, total: *mut i64) -> i32;
    fn gphotos_details(path: *const std::ffi::c_char, video: i32) -> *mut std::ffi::c_char;
}
/// Camera, lens, exposure and codec details for the info panel; absent keys are unknown.
/// A file's EXIF, keeping every field that can be read. Many editors and some cameras write EXIF
/// that breaks a rule somewhere; that must not cost the photo its date and place.
pub fn read_exif(source: &mut (impl std::io::BufRead + std::io::Seek)) -> Option<exif::Exif> {
    exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(source)
        .or_else(|e| e.distill_partial_result(|_| {}))
        .ok()
}

pub fn details(path: &Path, video: bool) -> serde_json::Value {
    #[cfg(target_os = "macos")]
    if let Ok(path) = std::ffi::CString::new(path.to_string_lossy().as_bytes()) {
        unsafe {
            let ptr = gphotos_details(path.as_ptr(), video as i32);
            if !ptr.is_null() {
                let value = serde_json::from_slice(std::ffi::CStr::from_ptr(ptr).to_bytes())
                    .unwrap_or_default();
                gphotos_free(ptr);
                return value;
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    if !video {
        return exif_details(path);
    }
    let _ = (path, video);
    serde_json::json!({})
}

/// The photo half of `details` off macOS, read with kamadak-exif under the same keys ImageIO
/// fills on the Mac. Video details stay empty there for now.
#[cfg(not(target_os = "macos"))]
fn exif_details(path: &Path) -> serde_json::Value {
    use exif::{In, Tag, Value};
    let mut out = serde_json::Map::new();
    let Some(exif) = std::fs::File::open(path).ok().and_then(|file| {
        read_exif(&mut std::io::BufReader::new(file))
    }) else {
        return serde_json::Value::Object(out);
    };
    let field = |tag: Tag| exif.get_field(tag, In::PRIMARY).map(|f| &f.value);
    let text = |tag: Tag| match field(tag)? {
        Value::Ascii(parts) => {
            let joined = parts
                .iter()
                .map(|part| String::from_utf8_lossy(part).into_owned())
                .collect::<Vec<_>>()
                .join(" ");
            let trimmed = joined.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_owned();
            (!trimmed.is_empty()).then_some(trimmed)
        }
        _ => None,
    };
    let number = |tag: Tag| -> Option<f64> {
        let value = match field(tag)? {
            Value::Rational(v) => v.first().map(|r| r.to_f64()),
            Value::SRational(v) => v.first().map(|r| r.to_f64()),
            Value::Short(v) => v.first().map(|n| *n as f64),
            Value::Long(v) => v.first().map(|n| *n as f64),
            Value::Byte(v) => v.first().map(|n| *n as f64),
            Value::SShort(v) => v.first().map(|n| *n as f64),
            Value::SLong(v) => v.first().map(|n| *n as f64),
            Value::Float(v) => v.first().map(|n| *n as f64),
            Value::Double(v) => v.first().copied(),
            _ => None,
        }?;
        value.is_finite().then_some(value)
    };
    for (key, tag) in [
        ("make", Tag::Make),
        ("model", Tag::Model),
        ("software", Tag::Software),
        ("artist", Tag::Artist),
        ("copyright", Tag::Copyright),
        ("description", Tag::ImageDescription),
        ("lens_make", Tag::LensMake),
        ("lens_model", Tag::LensModel),
        ("serial", Tag::BodySerialNumber),
    ] {
        if let Some(value) = text(tag) {
            out.insert(key.into(), value.into());
        }
    }
    if let Some(value) = text(Tag::OffsetTimeOriginal).or_else(|| text(Tag::OffsetTime)) {
        out.insert("offset_time".into(), value.into());
    }
    for (key, tag) in [
        ("f_number", Tag::FNumber),
        ("exposure_time", Tag::ExposureTime),
        ("iso", Tag::PhotographicSensitivity),
        ("focal_length", Tag::FocalLength),
        ("focal_length_35mm", Tag::FocalLengthIn35mmFilm),
        ("exposure_bias", Tag::ExposureBiasValue),
        ("flash", Tag::Flash),
        ("white_balance", Tag::WhiteBalance),
        ("metering_mode", Tag::MeteringMode),
        ("exposure_program", Tag::ExposureProgram),
        ("scene_type", Tag::SceneCaptureType),
        ("digital_zoom", Tag::DigitalZoomRatio),
        ("subject_distance", Tag::SubjectDistance),
        ("direction", Tag::GPSImgDirection),
    ] {
        if let Some(value) = number(tag) {
            out.insert(key.into(), value.into());
        }
    }
    if let Some(mut altitude) = number(Tag::GPSAltitude) {
        if number(Tag::GPSAltitudeRef) == Some(1.0) {
            altitude = -altitude;
        }
        out.insert("altitude".into(), altitude.into());
    }
    serde_json::Value::Object(out)
}
/// (available, total) bytes of the volume holding `path`.
pub fn volume(path: &Path) -> Option<(u64, u64)> {
    #[cfg(target_os = "macos")]
    {
        let path = std::ffi::CString::new(path.to_string_lossy().as_bytes()).ok()?;
        let (mut available, mut total) = (0i64, 0i64);
        if unsafe { gphotos_volume(path.as_ptr(), &mut available, &mut total) } == 1 {
            return Some((available.max(0) as u64, total.max(0) as u64));
        }
        None
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let (mut available, mut total) = (0u64, 0u64);
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, &mut total, std::ptr::null_mut())
        };
        (ok != 0).then_some((available, total))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
            return None;
        }
        let block = stats.f_frsize as u64;
        Some((stats.f_bavail as u64 * block, stats.f_blocks as u64 * block))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        None
    }
}
pub fn probe(path: &Path, video: bool) -> Metadata {
    let mut meta = Metadata::default();
    #[cfg(target_os = "macos")]
    if let Ok(path) = std::ffi::CString::new(path.to_string_lossy().as_bytes()) {
        unsafe {
            let ptr = gphotos_metadata(path.as_ptr(), video as i32);
            if !ptr.is_null() {
                meta = serde_json::from_slice(std::ffi::CStr::from_ptr(ptr).to_bytes())
                    .unwrap_or_default();
                gphotos_free(ptr);
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    if video {
        meta = super::video::ffprobe(path).unwrap_or_default();
    }
    meta.media_subtype = if video {
        "video"
    } else if meta.frame_count.unwrap_or(1) > 1 {
        "animated"
    } else {
        "still"
    }
    .into();
    if !video {
        // XMP is bounded; never load the appended video into memory to index a photo.
        if let Ok(mut f) = std::fs::File::open(path) {
            let size = f.metadata().map(|m| m.len()).unwrap_or(0);
            let mut header = vec![0; size.min(1024 * 1024) as usize];
            if let Some((offset, length)) = samsung_range(&mut f, size) {
                meta.motion_offset = Some(offset as i64);
                meta.motion_length = Some(length as i64);
                meta.media_subtype = "motion_embedded".into();
            }
            let _ = f.seek(SeekFrom::Start(0));
            if f.read_exact(&mut header).is_ok() {
                let text = String::from_utf8_lossy(&header);
                // shortcut: only XMP within the first 1 MB is seen; fine for JPEG APP1, may miss XMP stored late in HEIC.
                meta.projection = projection(&text);
                let length = attribute(&text, "MicroVideoOffset").or_else(|| {
                    let pos = text
                        .find("Semantic=\"MotionPhoto\"")
                        .or_else(|| text.find("Semantic='MotionPhoto'"))?;
                    let start = text[..pos].rfind('<')?;
                    let end = pos + text[pos..].find('>')?;
                    attribute(&text[start..end], "Length")
                });
                if let Some(length) = length.filter(|n| *n > 12 && (*n as u64) < size) {
                    let offset = size - length as u64;
                    let mut magic = [0u8; 12];
                    if f.seek(SeekFrom::Start(offset)).is_ok()
                        && f.read_exact(&mut magic).is_ok()
                        && &magic[4..8] == b"ftyp"
                    {
                        meta.motion_offset = Some(offset as i64);
                        meta.motion_length = Some(length);
                        meta.media_subtype = "motion_embedded".into();
                        meta.still_time_ms = attribute(&text, "MotionPhotoPresentationTimestampUs")
                            .filter(|t| *t >= 0)
                            .map(|t| t / 1000);
                    }
                }
            }
        }
    }
    meta
}
/// Reads GPano:ProjectionType in either XMP form: attribute (`GPano:ProjectionType="x"`) or element (`<GPano:ProjectionType>x<`).
fn projection(text: &str) -> Option<String> {
    let after = &text[text.find("GPano:ProjectionType")? + "GPano:ProjectionType".len()..];
    let value = match after.chars().next()? {
        '=' => {
            let quote = after[1..].chars().next().filter(|q| *q == '"' || *q == '\'')?;
            after[2..].split(quote).next()?
        }
        '>' => after[1..].split('<').next()?,
        _ => return None,
    };
    Some(value.trim().to_ascii_lowercase()).filter(|v| v == "equirectangular")
}
fn attribute(text: &str, key: &str) -> Option<i64> {
    let after = &text[text.find(&format!("{key}="))? + key.len() + 1..];
    let quote = after.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    after[1..].split(quote).next()?.parse().ok()
}

pub fn pair(conn: &rusqlite::Connection) -> Result<(), String> {
    let _span = super::perf::Span::new("pair");
    use rusqlite::params;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    // Only mutate changed pairs; unchanged reconciles must not invalidate the projection.
    tx.execute_batch("UPDATE photos SET paired_id=NULL,pair_role=NULL,media_subtype=CASE WHEN media_type='video' THEN 'video' WHEN motion_offset IS NOT NULL THEN 'motion_embedded' WHEN frame_count>1 THEN 'animated' ELSE 'still' END
        WHERE paired_id IS NOT NULL AND (available=0 OR excluded=1 OR NOT EXISTS(SELECT 1 FROM photos q WHERE q.id=photos.paired_id AND q.available=1 AND q.excluded=photos.excluded AND q.paired_id=photos.id AND (photos.content_id IS NULL OR q.content_id IS NULL OR photos.content_id=q.content_id)));").map_err(|e|e.to_string())?;
    let rows:Vec<(i64,String,String,Option<String>,i64,Option<i64>)> = tx.prepare("SELECT id,path,media_type,content_id,COALESCE(taken_at,mtime),anim_duration_ms FROM photos WHERE available=1 AND excluded=0 AND paired_id IS NULL AND media_subtype IN ('still','video') ORDER BY id").map_err(|e|e.to_string())?.query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?))).map_err(|e|e.to_string())?.collect::<rusqlite::Result<_>>().map_err(|e|e.to_string())?;
    type Row = (i64, String, String, Option<String>, i64, Option<i64>);
    let stem = |p: &str| Path::new(p).file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    // Index candidates once; matching every still against every video was O(stills × videos).
    let mut movs_by_content: HashMap<&str, Vec<&Row>> = HashMap::new();
    let mut movs_by_stem: HashMap<String, Vec<&Row>> = HashMap::new();
    let mut photos_by_content: HashMap<&str, usize> = HashMap::new();
    let mut photos_by_stem: HashMap<String, Vec<&Row>> = HashMap::new();
    for r in &rows {
        if r.2 == "photo" {
            if let Some(c) = &r.3 {
                *photos_by_content.entry(c).or_default() += 1;
            }
            photos_by_stem.entry(stem(&r.1)).or_default().push(r);
        } else if r.2 == "video" && Path::new(&r.1).extension().is_some_and(|e| e.eq_ignore_ascii_case("mov")) {
            if let Some(c) = &r.3 {
                movs_by_content.entry(c).or_default().push(r);
            }
            movs_by_stem.entry(stem(&r.1)).or_default().push(r);
        }
    }
    let mut used = std::collections::HashSet::new();
    for strong in [true, false] {
        for still in rows.iter().filter(|r| r.2 == "photo") {
            if used.contains(&still.0) {
                continue;
            }
            let candidates = if strong {
                match still.3.as_deref().filter(|c| !c.is_empty()) {
                    Some(c) => movs_by_content.get(c),
                    None => continue,
                }
            } else {
                movs_by_stem.get(&stem(&still.1))
            };
            let matches: Vec<&Row> = candidates
                .into_iter()
                .flatten()
                .copied()
                .filter(|m| {
                    !used.contains(&m.0)
                        && (strong
                            // Same id: only copies of whole pairs (as many stills as movies), never an ambiguous id.
                            || ((still.3.is_none() || m.3.is_none() || (still.3 == m.3 && photos_by_content.get(still.3.as_deref().unwrap_or_default()).copied() == movs_by_content.get(still.3.as_deref().unwrap_or_default()).map(Vec::len)))
                                && m.5.is_some_and(|d| d > 0 && d <= 4000)
                                && (still.4 - m.4).abs() <= 3))
                })
                .collect();
            if matches.len() != 1 {
                continue;
            }
            let motion = matches[0];
            if !strong
                && photos_by_stem
                    .get(&stem(&motion.1))
                    .map_or(0, |v| v.iter().filter(|r| (r.4 - motion.4).abs() <= 3).count())
                    != 1
            {
                continue;
            }
            // Ambiguous content IDs are never paired by enumeration order.
            if strong && photos_by_content.get(still.3.as_deref().unwrap_or_default()).copied() != Some(1) {
                continue;
            }
            tx.execute("UPDATE photos SET paired_id=?1,pair_role='still',media_subtype='live',anim_duration_ms=?2 WHERE id=?3",params![motion.0,motion.5,still.0]).map_err(|e|e.to_string())?;
            tx.execute(
                "UPDATE photos SET paired_id=?1,pair_role='motion' WHERE id=?2",
                params![still.0, motion.0],
            )
            .map_err(|e| e.to_string())?;
            used.insert(still.0);
            used.insert(motion.0);
        }
    }
    tx.commit().map_err(|e| e.to_string())
}

// SEF footer/directory layout: AndroidX Media3 SefReader. MotionPhoto payload/mpv2
// layout: ExifTool's Samsung.pm. All offsets are validated against the file size.
fn samsung_range(file: &mut std::fs::File, size: u64) -> Option<(u64, u64)> {
    let mut footer = [0u8; 8];
    file.seek(SeekFrom::Start(size.checked_sub(8)?)).ok()?;
    file.read_exact(&mut footer).ok()?;
    if &footer[4..] != b"SEFT" {
        return None;
    }
    let length = u32::from_le_bytes(footer[..4].try_into().ok()?) as u64 + 8;
    if !(20..=65536).contains(&length) {
        return None;
    }
    let base = size.checked_sub(length)?;
    file.seek(SeekFrom::Start(base)).ok()?;
    let mut directory = vec![0u8; length as usize];
    file.read_exact(&mut directory).ok()?;
    if &directory[..4] != b"SEFH" {
        return None;
    }
    for entry in directory[12..directory.len() - 8].chunks_exact(12) {
        let back = u32::from_le_bytes(entry[4..8].try_into().ok()?) as u64;
        let bytes = u32::from_le_bytes(entry[8..12].try_into().ok()?) as u64;
        let Some(start) = base.checked_sub(back) else {
            continue;
        };
        if bytes < 12 || start.checked_add(bytes)? > base {
            continue;
        }
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut header = [0u8; 8];
        file.read_exact(&mut header).ok()?;
        let name_len = u32::from_le_bytes(header[4..8].try_into().ok()?) as u64;
        if name_len != 16 || bytes < 8 + name_len + 12 {
            continue;
        }
        let mut name = [0u8; 16];
        file.read_exact(&mut name).ok()?;
        if &name != b"MotionPhoto_Data" {
            continue;
        }
        let mut payload = [0u8; 12];
        file.read_exact(&mut payload).ok()?;
        let (offset, len) = if &payload[..4] == b"mpv2" {
            (
                u32::from_be_bytes(payload[4..8].try_into().ok()?) as u64,
                u32::from_be_bytes(payload[8..12].try_into().ok()?) as u64,
            )
        } else {
            (start + 8 + name_len, bytes - 8 - name_len)
        };
        if len < 12 || offset.checked_add(len)? > size {
            continue;
        }
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.read_exact(&mut payload).ok()?;
        if &payload[4..8] == b"ftyp" {
            return Some((offset, len));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn projection_reads_gpano_equirectangular() {
        let attr = r#"<rdf:Description xmlns:GPano="http://ns.google.com/photos/1.0/panorama/" GPano:ProjectionType="equirectangular" GPano:UsePanoramaViewer="True"/>"#;
        let elem = "<GPano:ProjectionType>equirectangular</GPano:ProjectionType>";
        assert_eq!(super::projection(attr).as_deref(), Some("equirectangular"));
        assert_eq!(super::projection(elem).as_deref(), Some("equirectangular"));
        assert_eq!(super::projection(r#"GPano:ProjectionType="cylindrical""#), None);
        assert_eq!(super::projection("JFIF Exif <x:xmpmeta><rdf:Description tiff:Make=\"Canon\"/></x:xmpmeta>"), None);
    }

    #[test]
    fn pair_matches_by_content_id_then_by_stem() {
        let c = crate::db::init_db(":memory:").unwrap();
        let add = |path: &str, kind: &str, content: Option<&str>, t: i64, dur: Option<i64>| {
            c.execute("INSERT INTO photos(path,media_type,content_id,taken_at,anim_duration_ms,media_subtype) VALUES(?1,?2,?3,?4,?5,CASE WHEN ?2='video' THEN 'video' ELSE 'still' END)",
                rusqlite::params![path, kind, content, t, dur]).unwrap();
        };
        add("IMG_1.HEIC", "photo", Some("A"), 100, None);
        add("clip_a.MOV", "video", Some("A"), 500, Some(3000));
        add("IMG_2.jpg", "photo", None, 200, None);
        add("img_2.mov", "video", None, 202, Some(2500));
        add("IMG_3.jpg", "photo", Some("B"), 300, None);
        add("IMG_3b.jpg", "photo", Some("B"), 300, None);
        add("IMG_3.mov", "video", Some("B"), 300, Some(2000));
        add("IMG_4.jpg", "photo", None, 400, None);
        add("IMG_4.mov", "video", None, 400, Some(60_000));
        for stem in ["IMG_5", "IMG_5 copy"] {
            add(&format!("{stem}.HEIC"), "photo", Some("C"), 500, None);
            add(&format!("{stem}.MOV"), "video", Some("C"), 500, Some(3000));
        }
        super::pair(&c).unwrap();
        let partner = |path: &str| -> Option<String> {
            c.query_row("SELECT q.path FROM photos p LEFT JOIN photos q ON q.id=p.paired_id WHERE p.path=?1", [path], |r| r.get(0)).unwrap()
        };
        assert_eq!(partner("IMG_1.HEIC").as_deref(), Some("clip_a.MOV"), "same content id");
        assert_eq!(partner("IMG_2.jpg").as_deref(), Some("img_2.mov"), "same stem, close time");
        assert_eq!(partner("IMG_3.jpg"), None, "ambiguous content id");
        assert_eq!(partner("IMG_4.jpg"), None, "too long for a Live Photo");
        assert_eq!(partner("IMG_5 copy.HEIC").as_deref(), Some("IMG_5 copy.MOV"), "copied Live Photo, shared content id");
    }
}
