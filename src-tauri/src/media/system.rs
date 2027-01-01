//! The operating system's own still-image codecs, for the formats the `image` crate cannot read
//! (HEIC/HEIF, AVIF, camera RAW and JPEG XL). macOS uses ImageIO through `native.m` instead.
//!
//! - Windows: Windows Imaging Component, which reads whatever codecs the PC has installed
//!   (HEIF and AV1 Video Extensions, Raw Image Extension and the JPEG XL extension).
//! - Linux: libheif (HEIC, AVIF) and LibRaw (RAW), loaded at run time so Still starts and
//!   indexes everything else when either library is missing.
//!
//! Every path returns upright pixels, already rotated by the file's orientation.
#![cfg(not(target_os = "macos"))]

use super::decode::Kind;
use image::DynamicImage;
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

/// Decodes `path` with the system codecs, scaled to fit `edge` when given.
pub fn decode(path: &Path, kind: Kind, edge: Option<u32>) -> Result<DynamicImage> {
    let image = decode_full(path, kind, edge)?;
    Ok(match edge {
        Some(edge) if image.width().max(image.height()) > edge => image.thumbnail(edge, edge),
        _ => image,
    })
}

#[cfg(windows)]
fn decode_full(path: &Path, _kind: Kind, edge: Option<u32>) -> Result<DynamicImage> {
    wic::decode(path, edge)
}

#[cfg(target_os = "linux")]
fn decode_full(path: &Path, kind: Kind, edge: Option<u32>) -> Result<DynamicImage> {
    match kind {
        Kind::Heif => heif::decode(path, true),
        Kind::Avif => heif::decode(path, false),
        Kind::Raw => raw::decode(path, edge),
        _ => Err("No system codec for this format".into()),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn decode_full(_path: &Path, _kind: Kind, _edge: Option<u32>) -> Result<DynamicImage> {
    Err("No system codec on this platform".into())
}

/// EXIF orientation of `path` as recorded in its main image, when kamadak-exif can read it.
#[cfg(target_os = "linux")]
fn exif_orientation(path: &Path) -> Option<image::metadata::Orientation> {
    use exif::{In, Tag};
    let mut file = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let exif = super::metadata::read_exif(&mut file)?;
    let value = exif.get_field(Tag::Orientation, In::PRIMARY)?.value.get_uint(0)?;
    image::metadata::Orientation::from_exif(u8::try_from(value).ok()?)
}

#[cfg(windows)]
mod wic {
    use super::Result;
    use image::{DynamicImage, RgbImage};
    use std::{os::windows::ffi::OsStrExt, path::Path};
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{
            Foundation::GENERIC_READ,
            Graphics::Imaging::*,
            System::{
                Com::{
                    CoCreateInstance, CoInitializeEx, CoUninitialize,
                    StructuredStorage::{PropVariantClear, PROPVARIANT},
                    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
                },
                Variant::VT_UI2,
            },
        },
    };

    /// Balances a successful `CoInitializeEx` on this thread. Declared before any COM object so
    /// it is dropped after all of them.
    struct Com(bool);
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn fail(error: windows::core::Error) -> String {
        format!("Windows could not decode this image ({error})")
    }

    pub fn decode(path: &Path, edge: Option<u32>) -> Result<DynamicImage> {
        // S_OK and S_FALSE both need a matching CoUninitialize; RPC_E_CHANGED_MODE means the
        // thread already has COM in another mode, which WIC works with as well.
        let _com = Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
            let decoder = factory
                .CreateDecoderFromFilename(
                    PCWSTR(wide.as_ptr()),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )
                .map_err(fail)?;
            let frame = decoder.GetFrame(0).map_err(fail)?;
            let orientation = frame
                .GetMetadataQueryReader()
                .ok()
                .and_then(|reader| orientation(&reader))
                .and_then(image::metadata::Orientation::from_exif);
            let (mut width, mut height) = (0u32, 0u32);
            frame.GetSize(&mut width, &mut height).map_err(fail)?;
            if width == 0 || height == 0 {
                return Err("Windows decoded an empty image".into());
            }
            let mut source: IWICBitmapSource = frame.cast().map_err(fail)?;
            if let Some(edge) = edge.filter(|edge| width.max(height) > *edge) {
                let scale = edge as f64 / width.max(height) as f64;
                let (w, h) = (
                    ((width as f64 * scale).round() as u32).max(1),
                    ((height as f64 * scale).round() as u32).max(1),
                );
                let scaler = factory.CreateBitmapScaler().map_err(fail)?;
                scaler
                    .Initialize(&source, w, h, WICBitmapInterpolationModeFant)
                    .map_err(fail)?;
                source = scaler.cast().map_err(fail)?;
                (width, height) = (w, h);
            }
            let converter = factory.CreateFormatConverter().map_err(fail)?;
            converter
                .Initialize(
                    &source,
                    &GUID_WICPixelFormat24bppRGB,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .map_err(fail)?;
            let size = u64::from(width) * 3 * u64::from(height);
            if size > crate::media::decode::MAX_DECODED_BYTES {
                return Err("This photo is too large to open".into());
            }
            let stride = width * 3;
            let mut pixels = vec![0u8; size as usize];
            converter
                .CopyPixels(std::ptr::null(), stride, &mut pixels)
                .map_err(fail)?;
            let rgb = RgbImage::from_raw(width, height, pixels)
                .ok_or("Windows returned a short image buffer")?;
            let mut image = DynamicImage::ImageRgb8(rgb);
            // WIC hands back stored pixels; the orientation tag says how to show them.
            if let Some(orientation) = orientation {
                image.apply_orientation(orientation);
            }
            Ok(image)
        }
    }

    /// `System.Photo.Orientation`, which WIC maps to EXIF orientation for every container.
    unsafe fn orientation(reader: &IWICMetadataQueryReader) -> Option<u8> {
        let name: Vec<u16> = "System.Photo.Orientation\0".encode_utf16().collect();
        let mut value = PROPVARIANT::default();
        unsafe {
            reader.GetMetadataByName(PCWSTR(name.as_ptr()), &mut value).ok()?;
            let inner = &value.Anonymous.Anonymous;
            let result = (inner.vt == VT_UI2).then(|| inner.Anonymous.uiVal);
            let _ = PropVariantClear(&mut value);
            u8::try_from(result?).ok()
        }
    }
}

#[cfg(target_os = "linux")]
mod heif {
    use super::Result;
    use image::{DynamicImage, RgbImage};
    use std::{
        ffi::{c_char, c_int, c_void, CString},
        path::Path,
        sync::OnceLock,
    };

    #[repr(C)]
    struct Error {
        code: c_int,
        subcode: c_int,
        message: *const c_char,
    }
    const COLORSPACE_RGB: c_int = 1;
    const CHROMA_INTERLEAVED_RGB: c_int = 10;
    const CHANNEL_INTERLEAVED: c_int = 10;
    const COMPRESSION_HEVC: c_int = 1;

    struct Api {
        context_alloc: unsafe extern "C" fn() -> *mut c_void,
        context_free: unsafe extern "C" fn(*mut c_void),
        read_from_file: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_void) -> Error,
        primary_handle: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> Error,
        handle_release: unsafe extern "C" fn(*mut c_void),
        decode_image:
            unsafe extern "C" fn(*mut c_void, *mut *mut c_void, c_int, c_int, *const c_void) -> Error,
        image_release: unsafe extern "C" fn(*mut c_void),
        plane: unsafe extern "C" fn(*const c_void, c_int, *mut c_int) -> *const u8,
        width: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
        height: unsafe extern "C" fn(*const c_void, c_int) -> c_int,
        /// `heif_have_decoder_for_format`, when this libheif has it.
        have_decoder: Option<unsafe extern "C" fn(c_int) -> c_int>,
    }

    fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let lib = ["libheif.so.1", "libheif.so"]
                .iter()
                .find_map(|name| libloading::Library::new(name).ok())?;
            // Kept for the life of the process, so the function pointers below stay valid.
            let lib: &'static libloading::Library = Box::leak(Box::new(lib));
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get(concat!($name, "\0").as_bytes()).ok()?
                };
            }
            // libheif 1.14+ keeps its HEVC decoder (libde265) in a plugin that heif_init loads;
            // without it iPhone HEICs can fail with "No decoding plugin". Older libheif has no
            // heif_init and the decoder built in.
            type Init = unsafe extern "C" fn(*const c_void) -> Error;
            if let Ok(init) = lib.get::<Init>(b"heif_init\0") {
                let _ = init(std::ptr::null());
            }
            Some(Api {
                context_alloc: sym!("heif_context_alloc"),
                context_free: sym!("heif_context_free"),
                read_from_file: sym!("heif_context_read_from_file"),
                primary_handle: sym!("heif_context_get_primary_image_handle"),
                handle_release: sym!("heif_image_handle_release"),
                decode_image: sym!("heif_decode_image"),
                image_release: sym!("heif_image_release"),
                plane: sym!("heif_image_get_plane_readonly"),
                width: sym!("heif_image_get_width"),
                height: sym!("heif_image_get_height"),
                have_decoder: lib
                    .get::<unsafe extern "C" fn(c_int) -> c_int>(b"heif_have_decoder_for_format\0")
                    .ok()
                    .map(|f| *f),
            })
        })
        .as_ref()
    }

    fn check(error: Error) -> Result<()> {
        check_decode(error, false)
    }

    /// Like `check`, for errors from decoding pixels. `no_hevc_decoder` names the plugin package
    /// even when libheif hides the missing decoder behind a vague error.
    fn check_decode(error: Error, no_hevc_decoder: bool) -> Result<()> {
        if error.code == 0 {
            return Ok(());
        }
        let message = if error.message.is_null() {
            String::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(error.message) }.to_string_lossy().into_owned()
        };
        Err(describe(error.code, error.subcode, &message, no_hevc_decoder))
    }

    /// The message shown for a libheif error with this code, subcode and libheif message.
    /// `no_hevc_decoder` is true when libheif says it has no HEVC decoder for a HEIC file.
    fn describe(code: c_int, subcode: c_int, message: &str, no_hevc_decoder: bool) -> String {
        // libheif reports a missing decoder as heif_error_Unsupported_feature /
        // heif_suberror_Unsupported_codec (4/3000) or, from 1.14 with plugins, as
        // heif_error_Plugin_loading_error / heif_suberror_No_matching_decoder_installed (11/6003).
        let missing_decoder = (code == 4 && subcode == 3000) || (code == 11 && subcode == 6003);
        if missing_decoder || no_hevc_decoder {
            return format!(
                "libheif has no HEIC decoder; install its libde265 plugin \
                 (libheif-plugin-libde265 on Debian and Ubuntu, libheif-freeworld from \
                 RPM Fusion on Fedora) ({message})"
            );
        }
        format!("libheif could not decode this image ({message})")
    }

    #[cfg(test)]
    mod tests {
        use super::describe;

        const INSTALL_HINT: &str = "libheif-plugin-libde265";

        #[test]
        fn missing_plugin_error_from_libheif_1_14_and_later_names_the_plugin_package() {
            // heif_error_Plugin_loading_error / heif_suberror_No_matching_decoder_installed, as
            // libheif 1.17 (Ubuntu 24.04) reports it when libheif-plugin-libde265 is missing.
            let message = describe(
                11,
                6003,
                "Error while loading plugin: No decoding plugin installed for this compression format",
                false,
            );
            assert!(message.contains(INSTALL_HINT), "{message}");
        }

        #[test]
        fn unsupported_codec_error_names_the_plugin_package() {
            // heif_error_Unsupported_feature / heif_suberror_Unsupported_codec.
            let message = describe(4, 3000, "Unsupported feature: Unsupported codec", false);
            assert!(message.contains(INSTALL_HINT), "{message}");
        }

        #[test]
        fn unsupported_image_type_is_not_reported_as_a_missing_plugin() {
            // heif_suberror_Unsupported_image_type: the decoder is there, the image is not readable.
            let message = describe(4, 3001, "Unsupported feature: Unsupported image type", false);
            assert_eq!(
                message,
                "libheif could not decode this image (Unsupported feature: Unsupported image type)"
            );
        }

        #[test]
        fn other_libheif_errors_show_libheif_message() {
            let message = describe(2, 100, "Invalid input: No 'ftyp' box", false);
            assert_eq!(message, "libheif could not decode this image (Invalid input: No 'ftyp' box)");
        }

        #[test]
        fn vague_decoder_error_without_a_hevc_decoder_names_the_plugin_package() {
            // libheif 1.20 hid the missing-plugin error behind this one for tiled iPhone HEICs
            // (strukturag/libheif#1876).
            let message =
                describe(7, 0, "Decoder plugin generated an error: Unspecified", true);
            assert!(message.contains(INSTALL_HINT), "{message}");
        }

        #[test]
        fn vague_decoder_error_with_a_hevc_decoder_shows_libheif_message() {
            let message =
                describe(7, 0, "Decoder plugin generated an error: Unspecified", false);
            assert_eq!(
                message,
                "libheif could not decode this image (Decoder plugin generated an error: Unspecified)"
            );
        }
    }

    /// Owns libheif objects so every early return still frees them.
    struct Owned(*mut c_void, unsafe extern "C" fn(*mut c_void));
    impl Drop for Owned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { (self.1)(self.0) };
            }
        }
    }

    /// libheif applies the file's rotation and mirroring (`irot`/`imir`) itself, so the pixels
    /// come back upright and EXIF orientation must not be applied again.
    pub fn decode(path: &Path, heic: bool) -> Result<DynamicImage> {
        let api = api().ok_or("HEIC photos need libheif, which is not installed")?;
        let name = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        unsafe {
            let context = Owned((api.context_alloc)(), api.context_free);
            if context.0.is_null() {
                return Err("libheif could not start".into());
            }
            check((api.read_from_file)(context.0, name.as_ptr(), std::ptr::null()))?;
            let mut handle = std::ptr::null_mut();
            check((api.primary_handle)(context.0, &mut handle))?;
            let handle = Owned(handle, api.handle_release);
            let mut image = std::ptr::null_mut();
            let decoded = (api.decode_image)(
                handle.0,
                &mut image,
                COLORSPACE_RGB,
                CHROMA_INTERLEAVED_RGB,
                std::ptr::null(),
            );
            let no_hevc_decoder = heic
                && decoded.code != 0
                && api.have_decoder.is_some_and(|have| have(COMPRESSION_HEVC) == 0);
            check_decode(decoded, no_hevc_decoder)?;
            let image = Owned(image, api.image_release);
            let width = (api.width)(image.0, CHANNEL_INTERLEAVED);
            let height = (api.height)(image.0, CHANNEL_INTERLEAVED);
            let mut stride: c_int = 0;
            let data = (api.plane)(image.0, CHANNEL_INTERLEAVED, &mut stride);
            if data.is_null() || width <= 0 || height <= 0 || i64::from(stride) < i64::from(width) * 3 {
                return Err("libheif returned no pixels".into());
            }
            let (width, height, stride) = (width as usize, height as usize, stride as usize);
            if width as u64 * 3 * height as u64 > crate::media::decode::MAX_DECODED_BYTES {
                return Err("This photo is too large to open".into());
            }
            let mut pixels = Vec::with_capacity(width * height * 3);
            for row in 0..height {
                let line = std::slice::from_raw_parts(data.add(row * stride), width * 3);
                pixels.extend_from_slice(line);
            }
            let rgb = RgbImage::from_raw(width as u32, height as u32, pixels)
                .ok_or("libheif returned a short image buffer")?;
            Ok(DynamicImage::ImageRgb8(rgb))
        }
    }
}

#[cfg(target_os = "linux")]
mod raw {
    use super::Result;
    use image::{DynamicImage, GrayImage, RgbImage};
    use std::{
        ffi::{c_char, c_int, c_uint, c_ushort, c_void, CString},
        path::Path,
        sync::OnceLock,
    };

    /// `libraw_processed_image_t`.
    #[repr(C)]
    struct Processed {
        kind: c_int,
        height: c_ushort,
        width: c_ushort,
        colors: c_ushort,
        bits: c_ushort,
        data_size: c_uint,
        data: [u8; 1],
    }
    const IMAGE_JPEG: c_int = 1;
    const IMAGE_BITMAP: c_int = 2;

    struct Api {
        init: unsafe extern "C" fn(c_uint) -> *mut c_void,
        open_file: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int,
        unpack: unsafe extern "C" fn(*mut c_void) -> c_int,
        process: unsafe extern "C" fn(*mut c_void) -> c_int,
        make_image: unsafe extern "C" fn(*mut c_void, *mut c_int) -> *mut Processed,
        unpack_thumb: unsafe extern "C" fn(*mut c_void) -> c_int,
        make_thumb: unsafe extern "C" fn(*mut c_void, *mut c_int) -> *mut Processed,
        clear: unsafe extern "C" fn(*mut Processed),
        close: unsafe extern "C" fn(*mut c_void),
    }

    fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            // The thread-safe build first; sonames 23 (LibRaw 0.21), 20 and 19 cover current distros.
            let lib = [
                "libraw_r.so.23",
                "libraw_r.so.20",
                "libraw_r.so.19",
                "libraw.so.23",
                "libraw.so.20",
                "libraw.so.19",
                "libraw_r.so",
                "libraw.so",
            ]
            .iter()
            .find_map(|name| libloading::Library::new(name).ok())?;
            // Kept for the life of the process, so the function pointers below stay valid.
            let lib: &'static libloading::Library = Box::leak(Box::new(lib));
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get(concat!($name, "\0").as_bytes()).ok()?
                };
            }
            Some(Api {
                init: sym!("libraw_init"),
                open_file: sym!("libraw_open_file"),
                unpack: sym!("libraw_unpack"),
                process: sym!("libraw_dcraw_process"),
                make_image: sym!("libraw_dcraw_make_mem_image"),
                unpack_thumb: sym!("libraw_unpack_thumb"),
                make_thumb: sym!("libraw_dcraw_make_mem_thumb"),
                clear: sym!("libraw_dcraw_clear_mem"),
                close: sym!("libraw_close"),
            })
        })
        .as_ref()
    }

    struct Handle(&'static Api, *mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { (self.0.close)(self.1) };
        }
    }

    fn ok(code: c_int, step: &str) -> Result<()> {
        if code == 0 {
            Ok(())
        } else {
            Err(format!("LibRaw could not {step} this file (error {code})"))
        }
    }

    /// Small views use the camera's embedded preview when the RAW's own orientation tag can be
    /// read (it is not applied to the preview); everything else is developed in full, which
    /// LibRaw rotates itself.
    pub fn decode(path: &Path, edge: Option<u32>) -> Result<DynamicImage> {
        let api = api().ok_or("RAW photos need LibRaw, which is not installed")?;
        let name = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        if let Some(edge) = edge.filter(|edge| *edge <= 1024) {
            if let Some(orientation) = super::exif_orientation(path) {
                if let Ok(mut preview) = thumbnail(api, &name) {
                    if preview.width().max(preview.height()) >= edge {
                        preview.apply_orientation(orientation);
                        return Ok(preview);
                    }
                }
            }
        }
        unsafe {
            let raw = (api.init)(0);
            if raw.is_null() {
                return Err("LibRaw could not start".into());
            }
            let raw = Handle(api, raw);
            ok((api.open_file)(raw.1, name.as_ptr()), "open")?;
            ok((api.unpack)(raw.1), "read")?;
            ok((api.process)(raw.1), "develop")?;
            let mut code = 0;
            let image = (api.make_image)(raw.1, &mut code);
            if image.is_null() {
                return Err(format!("LibRaw could not develop this file (error {code})"));
            }
            let result = to_image(image);
            (api.clear)(image);
            result
        }
    }

    fn thumbnail(api: &'static Api, name: &CString) -> Result<DynamicImage> {
        unsafe {
            let raw = (api.init)(0);
            if raw.is_null() {
                return Err("LibRaw could not start".into());
            }
            let raw = Handle(api, raw);
            ok((api.open_file)(raw.1, name.as_ptr()), "open")?;
            ok((api.unpack_thumb)(raw.1), "read the preview of")?;
            let mut code = 0;
            let thumb = (api.make_thumb)(raw.1, &mut code);
            if thumb.is_null() {
                return Err(format!("LibRaw has no preview for this file (error {code})"));
            }
            let result = to_image(thumb);
            (api.clear)(thumb);
            result
        }
    }

    unsafe fn to_image(processed: *mut Processed) -> Result<DynamicImage> {
        unsafe {
            let p = &*processed;
            let data = std::slice::from_raw_parts(
                std::ptr::addr_of!(p.data) as *const u8,
                p.data_size as usize,
            );
            let (width, height) = (p.width as u32, p.height as u32);
            match (p.kind, p.colors, p.bits) {
                (IMAGE_JPEG, _, _) => image::load_from_memory(data).map_err(|e| e.to_string()),
                (IMAGE_BITMAP, 3, 8) => RgbImage::from_raw(width, height, data.to_vec())
                    .map(DynamicImage::ImageRgb8)
                    .ok_or_else(|| "LibRaw returned a short image buffer".into()),
                (IMAGE_BITMAP, 1, 8) => GrayImage::from_raw(width, height, data.to_vec())
                    .map(DynamicImage::ImageLuma8)
                    .ok_or_else(|| "LibRaw returned a short image buffer".into()),
                (kind, colors, bits) => Err(format!(
                    "LibRaw returned an unsupported image (type {kind}, {colors} colours, {bits} bits)"
                )),
            }
        }
    }
}
