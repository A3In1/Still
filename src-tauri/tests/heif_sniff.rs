//! STILL-13: HEIC and iPhone portrait photos were not shown on Linux (some even played as video),
//! because `sniff` only read the first 64 bytes and missed HEIF brands such as `heif`.

use still_lib::media::decode::{sniff, Kind};
use std::path::PathBuf;

/// An ISO-BMFF `ftyp` box with the given brands, followed by `trailer` (the next boxes).
fn ftyp(major: &[u8; 4], compatible: &[&[u8; 4]], trailer: &[u8]) -> Vec<u8> {
    let size = 16 + 4 * compatible.len();
    let mut bytes = (size as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(b"ftyp");
    bytes.extend_from_slice(major);
    bytes.extend_from_slice(&[0; 4]);
    for brand in compatible {
        bytes.extend_from_slice(*brand);
    }
    bytes.extend_from_slice(trailer);
    bytes.extend_from_slice(&[0; 64]);
    bytes
}

fn write(name: &str, bytes: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("still-t13-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path
}

fn sniff_bytes(name: &str, bytes: &[u8]) -> Kind {
    let path = write(name, bytes);
    let kind = sniff(&path);
    let _ = std::fs::remove_file(&path);
    kind
}

#[test]
fn portrait_heic_with_heif_major_brand_is_a_photo_not_a_video() {
    assert_eq!(sniff_bytes("portrait.heic", &ftyp(b"heif", &[b"miaf"], &[])), Kind::Heif);
}

#[test]
fn heic_sequence_brands_are_photos() {
    assert_eq!(sniff_bytes("burst.heic", &ftyp(b"hevm", &[b"hevs"], &[])), Kind::Heif);
    assert_eq!(sniff_bytes("seq.heic", &ftyp(b"heis", &[b"heim"], &[])), Kind::Heif);
}

#[test]
fn heic_brand_beyond_the_first_64_bytes_is_a_photo() {
    // 15 compatible brands push `heic` to byte 72.
    let mut brands: Vec<&[u8; 4]> = vec![b"MiHB"; 14];
    brands.push(b"heic");
    assert_eq!(sniff_bytes("long.heic", &ftyp(b"MiHB", &brands, &[])), Kind::Heif);
}

#[test]
fn image_brand_names_after_the_ftyp_box_do_not_turn_a_video_into_a_photo() {
    // `avif`/`heic` bytes in the following box are not brands; the file stays a video.
    let trailer = b"\0\0\0\x10freeavifheic";
    assert_eq!(sniff_bytes("clip.mp4", &ftyp(b"isom", &[b"mp42"], trailer)), Kind::Video);
    assert_eq!(sniff_bytes("clip.mov", &ftyp(b"qt  ", &[b"qt  "], trailer)), Kind::Video);
}

#[test]
fn ordinary_iphone_heic_avif_and_cr3_keep_their_kind() {
    assert_eq!(sniff_bytes("iphone.heic", &ftyp(b"heic", &[b"mif1", b"heic"], &[])), Kind::Heif);
    assert_eq!(sniff_bytes("a.avif", &ftyp(b"avif", &[b"mif1", b"miaf"], &[])), Kind::Avif);
    assert_eq!(sniff_bytes("a.cr3", &ftyp(b"crx ", &[b"crx "], &[])), Kind::Raw);
}

#[cfg(target_os = "linux")]
#[test]
fn undecodable_heic_on_linux_reports_the_libheif_error_not_unsupported_format() {
    let path = write("broken.heic", &ftyp(b"heic", &[b"mif1", b"heic"], &[]));
    let result = still_lib::media::decode::open_oriented(&path, Some(256));
    let _ = std::fs::remove_file(&path);
    let error = result.unwrap_err().to_string();
    assert!(error.contains("libheif"), "{error}");
}
