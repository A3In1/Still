use std::{io::Read, path::Path};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Jpeg,
    Png,
    Webp,
    Gif,
    Heif,
    Avif,
    Tiff,
    Bmp,
    Raw,
    Jxl,
    Video,
    Unknown,
}
/// Camera RAW containers; ImageIO decodes them on macOS, WIC on Windows and LibRaw on Linux.
pub const RAW_EXTS: &[&str] = &[
    "raw", "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "raf", "orf", "rw2", "pef", "srw",
];
fn raw_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| RAW_EXTS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}
pub fn sniff(path: &Path) -> Kind {
    let mut bytes = [0u8; 512];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut bytes))
        .unwrap_or(0);
    let b = &bytes[..n];
    if b.starts_with(b"\xff\xd8\xff") {
        Kind::Jpeg
    } else if b.starts_with(b"\x89PNG") {
        Kind::Png
    } else if b.starts_with(b"GIF8") {
        Kind::Gif
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Kind::Webp
    } else if b.starts_with(b"\xff\x0a") || b.get(4..8) == Some(b"JXL ") {
        Kind::Jxl
    } else if b.starts_with(b"FUJIFILMCCD-RAW")
        || [b"IIRO".as_slice(), b"IIRS", b"MMOR", b"IIU\0"].iter().any(|m| b.starts_with(m))
    {
        Kind::Raw
    } else if b.get(4..8) == Some(b"ftyp") {
        // Brands: the major brand at 8..12, then the compatible brands from 16 to the box end.
        let size = b.get(0..4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize);
        let end = size.filter(|size| *size >= 16).map_or(b.len(), |size| size.min(b.len()));
        let brands: Vec<&[u8]> = std::iter::once(&b[8..end.min(12)])
            .chain(b.get(16..end).unwrap_or(&[]).chunks_exact(4))
            .collect();
        let has = |wanted: &[&[u8]]| brands.iter().any(|brand| wanted.contains(brand));
        if brands[0] == b"crx " {
            Kind::Raw
        } else if has(&[b"avif", b"avis"]) {
            Kind::Avif
        } else if has(&[
            b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs", b"heif", b"mif1",
            b"msf1",
        ]) {
            Kind::Heif
        } else {
            Kind::Video
        }
    } else if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
        // DNG/CR2/NEF/ARW/PEF/SRW are TIFF containers; the image crate cannot develop them.
        if raw_extension(path) {
            Kind::Raw
        } else {
            Kind::Tiff
        }
    } else if b.starts_with(b"BM") {
        Kind::Bmp
    } else {
        Kind::Unknown
    }
}
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn gphotos_decode(
        path: *const std::ffi::c_char,
        output: *const std::ffi::c_char,
        edge: u32,
    ) -> i32;
    fn gphotos_frame(
        path: *const std::ffi::c_char,
        output: *const std::ffi::c_char,
        ms: i64,
        edge: u32,
    ) -> i32;
}
#[cfg(target_os = "macos")]
pub fn native_file(path: &Path, output: &Path, edge: u32, ms: Option<i64>) -> Result<(), String> {
    use std::ffi::CString;
    let path = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
    let output = CString::new(output.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
    let ok = unsafe {
        match ms {
            Some(t) => gphotos_frame(path.as_ptr(), output.as_ptr(), t, edge),
            None => gphotos_decode(path.as_ptr(), output.as_ptr(), edge),
        }
    };
    if ok == 0 {
        Err("The system codec could not decode this media".into())
    } else {
        Ok(())
    }
}
/// Largest decoded image Still opens: 1 GiB, about 350 megapixels of 8-bit RGB.
pub(super) const MAX_DECODED_BYTES: u64 = 1 << 30;
pub fn open_oriented(
    path: &Path,
    edge: Option<u32>,
) -> Result<image::DynamicImage, image::ImageError> {
    super::guard::file(|| decode_oriented(path, edge))
        .unwrap_or_else(|e| Err(image::ImageError::IoError(std::io::Error::other(e))))
}
fn decode_oriented(
    path: &Path,
    edge: Option<u32>,
) -> Result<image::DynamicImage, image::ImageError> {
    let _span = super::perf::Span::new("decode");
    // Reduced-size previews use ImageIO for every still format. Keep the full-size
    // JPEG face/crop path unchanged so stored oriented coordinates retain their contract.
    #[cfg(target_os = "macos")]
    if edge.is_some() || matches!(sniff(path), Kind::Heif | Kind::Avif | Kind::Raw | Kind::Jxl) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let extension = if edge.map(|edge| edge <= 512).unwrap_or(false) {
            "png"
        } else {
            "jpg"
        };
        let temp = std::env::temp_dir().join(format!(
            "gphotos-decode-{}-{}.{extension}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let result = native_file(path, &temp, edge.unwrap_or(0), None)
            .map_err(std::io::Error::other)
            .map_err(image::ImageError::IoError)
            .and_then(|_| image::open(&temp));
        let _ = std::fs::remove_file(temp);
        if result.is_ok() {
            return result;
        }
        // Unsupported native codecs can still use the existing image-crate decoder.
        // Never apply EXIF a second time to successful ImageIO output.
    }
    // HEIC, AVIF, RAW and JPEG XL go to the system codecs (WIC on Windows, libheif and LibRaw
    // on Linux). When those cannot read the file, the embedded preview and image crate below
    // still get their turn.
    #[cfg(not(target_os = "macos"))]
    let mut system_error = None;
    #[cfg(not(target_os = "macos"))]
    {
        let kind = sniff(path);
        if matches!(kind, Kind::Heif | Kind::Avif | Kind::Raw | Kind::Jxl) {
            match super::system::decode(path, kind, edge) {
                Ok(image) => return Ok(image),
                Err(reason) => system_error = Some(reason),
            }
        }
    }
    let fallback = open_with_image_crate(path, edge);
    // The image crate cannot read these formats, so its "unsupported format" error hides the
    // real cause (libheif missing, no HEVC codec, a damaged file). Report the system codec's.
    #[cfg(not(target_os = "macos"))]
    if let (Err(_), Some(reason)) = (&fallback, system_error) {
        return Err(image::ImageError::IoError(std::io::Error::other(reason)));
    }
    fallback
}

fn open_with_image_crate(
    path: &Path,
    edge: Option<u32>,
) -> Result<image::DynamicImage, image::ImageError> {
    use image::ImageDecoder;
    if let Some(edge) = edge.filter(|edge| *edge <= 512) {
        if let Some(image) = embedded_thumbnail(path, edge) {
            return Ok(image);
        }
    }
    let mut decoder = image::ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    // `from_decoder` allocates whatever size the header claims, and a failed allocation ends the
    // app: a damaged 1 KB BMP can ask for 300 GB.
    let mut limits = image::Limits::no_limits();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    limits.reserve(decoder.total_bytes())?;
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(if let Some(edge) = edge {
        image.thumbnail(edge, edge)
    } else {
        image
    })
}

/// Best-effort fallback for JPEG/TIFF EXIF thumbnails. Offsets refer to the TIFF
/// buffer returned by kamadak-exif, never to unchecked positions in the original.
fn embedded_thumbnail(path: &Path, edge: u32) -> Option<image::DynamicImage> {
    use exif::{In, Tag};
    let mut file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let exif = super::metadata::read_exif(&mut file)?;
    let start = exif
        .get_field(Tag::JPEGInterchangeFormat, In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;
    let length = exif
        .get_field(Tag::JPEGInterchangeFormatLength, In::THUMBNAIL)?
        .value
        .get_uint(0)? as usize;
    let bytes = exif.buf().get(start..start.checked_add(length)?)?;
    let mut image = image::load_from_memory(bytes).ok()?;
    if image.width().max(image.height()) < 256 {
        return None;
    }
    let orientation = exif
        .get_field(Tag::Orientation, In::THUMBNAIL)
        .or_else(|| exif.get_field(Tag::Orientation, In::PRIMARY))
        .and_then(|f| f.value.get_uint(0))
        .and_then(|v| u8::try_from(v).ok())
        .and_then(image::metadata::Orientation::from_exif);
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Some(image.thumbnail(edge, edge))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let size = 16 + 4 * compatible.len();
        let mut bytes = (size as u32).to_be_bytes().to_vec();
        bytes.extend_from_slice(b"ftyp");
        bytes.extend_from_slice(major);
        bytes.extend_from_slice(&[0; 4]);
        for brand in compatible {
            bytes.extend_from_slice(*brand);
        }
        bytes.extend_from_slice(&[0; 64]);
        bytes
    }

    fn sniff_bytes(name: &str, bytes: &[u8]) -> Kind {
        let path = std::env::temp_dir().join(format!("still-sniff-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let kind = sniff(&path);
        let _ = std::fs::remove_file(&path);
        kind
    }

    #[test]
    fn iphone_heic_is_heif() {
        assert_eq!(sniff_bytes("iphone.heic", &ftyp(b"heic", &[b"mif1", b"heic"])), Kind::Heif);
    }

    #[test]
    fn heif_major_brand_is_heif_not_video() {
        assert_eq!(sniff_bytes("heif-major.heic", &ftyp(b"heif", &[b"miaf"])), Kind::Heif);
    }

    #[test]
    fn heic_listed_past_the_first_64_bytes_is_heif() {
        let mut brands: Vec<&[u8; 4]> = vec![b"MiHB"; 14];
        brands.push(b"heic");
        assert_eq!(sniff_bytes("long-ftyp.heic", &ftyp(b"MiHB", &brands)), Kind::Heif);
    }

    #[test]
    fn avif_and_quicktime_stay_what_they_were() {
        assert_eq!(sniff_bytes("a.avif", &ftyp(b"avif", &[b"mif1", b"miaf"])), Kind::Avif);
        assert_eq!(sniff_bytes("a.mov", &ftyp(b"qt  ", &[b"qt  "])), Kind::Video);
        assert_eq!(sniff_bytes("a.mp4", &ftyp(b"isom", &[b"isom", b"mp42"])), Kind::Video);
        assert_eq!(sniff_bytes("a.cr3", &ftyp(b"crx ", &[b"crx "])), Kind::Raw);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn undecodable_heic_reports_the_system_codec_error() {
        // A HEIC header with no image data: libheif is missing or rejects it, and the user
        // must hear that, not the image crate's "format not supported".
        let path = std::env::temp_dir().join(format!("still-broken-{}.heic", std::process::id()));
        std::fs::write(&path, ftyp(b"heic", &[b"mif1", b"heic"])).unwrap();
        let error = open_oriented(&path, Some(256)).unwrap_err().to_string();
        let _ = std::fs::remove_file(&path);
        assert!(error.contains("libheif"), "{error}");
    }

    #[test]
    fn a_header_that_claims_a_giant_image_is_refused() {
        let mut bmp = b"BM\0\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0".to_vec();
        bmp.extend(60_000i32.to_le_bytes()); // width
        bmp.extend(60_000i32.to_le_bytes()); // height
        bmp.extend([1, 0, 24, 0]);
        bmp.resize(54, 0);
        let path = std::env::temp_dir().join(format!("still-giant-{}.bmp", std::process::id()));
        std::fs::write(&path, bmp).unwrap();
        let result = super::open_oriented(&path, Some(360));
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(result, Err(image::ImageError::Limits(_))), "{result:?}");
    }
}
