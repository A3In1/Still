use super::{cache, commands};
use rusqlite::OptionalExtension;
use std::path::Path;
use tauri::Manager;
type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn gphotos_render(
        path: *const std::ffi::c_char,
        output: *const std::ffi::c_char,
        bounce: i32,
        edge: u32,
        animated: i32,
    ) -> i32;
}
pub fn frame(path: &Path, output: &Path, ms: i64, edge: u32) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        super::decode::native_file(path, output, edge, Some(ms))
    }
    #[cfg(not(target_os = "macos"))]
    {
        ffmpeg_frame(path, output, ms, edge)
    }
}

/// An `ffmpeg` or `ffprobe` command for a file from the library, which may be damaged or hostile.
/// It may only open local files in the containers Still indexes: a playlist renamed to `.mp4` would
/// otherwise make ffmpeg open whatever other files it lists.
#[cfg(not(target_os = "macos"))]
fn tool(name: &str) -> std::process::Command {
    let mut command = std::process::Command::new(name);
    command
        .args(["-v", "error", "-protocol_whitelist", "file", "-format_whitelist", "mov,matroska,avi,mpegts,mpeg,mpegvideo,h264,hevc,flv,asf,ogg"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

/// Longest one video may keep ffmpeg busy. Without a limit, one bad file stops the whole scan.
#[cfg(not(target_os = "macos"))]
const TOOL_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Runs `command` for at most `limit`. `Ok(None)` when it failed or was stopped, else its output.
#[cfg(not(target_os = "macos"))]
fn run_tool(command: &mut std::process::Command, limit: std::time::Duration) -> std::io::Result<Option<Vec<u8>>> {
    let mut child = command.spawn()?;
    // Read on another thread, so a full pipe never blocks the tool.
    let reader = child.stdout.take().map(|mut out| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = std::io::Read::read_to_end(&mut out, &mut bytes);
            bytes
        })
    });
    let end = std::time::Instant::now() + limit;
    let status = loop {
        match child.try_wait()? {
            Some(status) => break Some(status),
            None if std::time::Instant::now() >= end => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    };
    let bytes = reader.and_then(|r| r.join().ok()).unwrap_or_default();
    Ok(status.filter(|s| s.success()).map(|_| bytes))
}

/// Duration, size, capture time, place and Live Photo id of a video, read with `ffprobe` (it ships
/// with ffmpeg). Fills what AVFoundation gives on macOS; `None` when ffprobe is missing or fails.
#[cfg(not(target_os = "macos"))]
pub fn ffprobe(path: &Path) -> Option<super::metadata::Metadata> {
    let mut command = tool("ffprobe");
    command
        .args(["-print_format", "json", "-show_format", "-show_streams", "-select_streams", "v:0"])
        .arg(path)
        .stdout(std::process::Stdio::piped());
    let output = run_tool(&mut command, TOOL_LIMIT).ok()??;
    let json: serde_json::Value = serde_json::from_slice(&output).ok()?;
    Some(parse_ffprobe(&json))
}

#[cfg(not(target_os = "macos"))]
fn parse_ffprobe(json: &serde_json::Value) -> super::metadata::Metadata {
    let mut meta = super::metadata::Metadata::default();
    let format = &json["format"];
    let tags = &format["tags"];
    let tag = |key: &str| tags[key].as_str().map(str::trim).filter(|v| !v.is_empty());
    meta.anim_duration_ms = format["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| (d * 1000.0) as i64);
    if let Some(stream) = json["streams"].as_array().and_then(|s| s.first()) {
        let (width, height) = (stream["width"].as_u64(), stream["height"].as_u64());
        let rotation = stream["side_data_list"]
            .as_array()
            .and_then(|list| list.iter().find_map(|d| d["rotation"].as_f64()))
            .or_else(|| stream["tags"]["rotate"].as_str().and_then(|r| r.parse().ok()))
            .unwrap_or(0.0);
        let quarter = (rotation.round() as i64).rem_euclid(180) == 90;
        let (width, height) = if quarter { (height, width) } else { (width, height) };
        meta.width = width.and_then(|w| u32::try_from(w).ok());
        meta.height = height.and_then(|h| u32::try_from(h).ok());
    }
    // Apple's creation date keeps the local offset; plain creation_time is UTC.
    meta.taken_at = tag("com.apple.quicktime.creationdate")
        .and_then(|d| chrono::DateTime::parse_from_str(d, "%Y-%m-%dT%H:%M:%S%z").ok())
        .map(|d| d.timestamp())
        .or_else(|| {
            tag("creation_time")
                .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                .map(|d| d.timestamp())
        });
    meta.content_id = tag("com.apple.quicktime.content.identifier").map(str::to_owned);
    if let Some((lat, lng)) = tag("com.apple.quicktime.location.ISO6709")
        .or_else(|| tag("location"))
        .and_then(iso6709)
    {
        meta.lat = Some(lat);
        meta.lng = Some(lng);
    }
    meta
}

/// "+37.7749-122.4194+010.000/" → (37.7749, -122.4194).
#[cfg(not(target_os = "macos"))]
fn iso6709(value: &str) -> Option<(f64, f64)> {
    let value = value.trim_end_matches('/');
    let starts: Vec<usize> = value
        .char_indices()
        .filter(|(_, c)| *c == '+' || *c == '-')
        .map(|(i, _)| i)
        .collect();
    let lat = value.get(*starts.first()?..*starts.get(1)?)?.parse::<f64>().ok()?;
    let end = starts.get(2).copied().unwrap_or(value.len());
    let lng = value.get(starts[1]..end)?.parse::<f64>().ok()?;
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lng)).then_some((lat, lng))
}

/// The frame at `ms`, scaled to fit `edge` (0 keeps the full size), through an `ffmpeg` found
/// on PATH: Windows and Linux have no built-in decoder here yet. No console window on Windows.
#[cfg(not(target_os = "macos"))]
pub fn ffmpeg_frame(path: &Path, output: &Path, ms: i64, edge: u32) -> Result<()> {
    let mut command = tool("ffmpeg");
    command
        .args(["-ss", &format!("{:.3}", ms.max(0) as f64 / 1000.0), "-i"])
        .arg(path)
        .args(["-frames:v", "1"]);
    if edge > 0 {
        command.args(["-vf", &format!("scale={edge}:{edge}:force_original_aspect_ratio=decrease")]);
    }
    // The temporary name ends in .pending.jpg; ffmpeg picks the image encoder from it.
    command.args(["-q:v", "3", "-y"]).arg(output);
    match run_tool(&mut command, TOOL_LIMIT) {
        Ok(Some(_)) if output.is_file() => Ok(()),
        Ok(_) => Err("Could not read a frame from this video".into()),
        Err(_) => Err("Video frames need ffmpeg, which is not installed".into()),
    }
}
fn render(path: &Path, output: &Path, effect: &str, edge: u32, animated: bool) -> Result<()> {
    let _span = super::perf::Span::new("render");
    #[cfg(target_os = "macos")]
    {
        let path = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(err)?;
        let output = std::ffi::CString::new(output.to_string_lossy().as_bytes()).map_err(err)?;
        if unsafe {
            gphotos_render(
                path.as_ptr(),
                output.as_ptr(),
                if animated {
                    2
                } else if effect == "bounce" {
                    1
                } else {
                    0
                },
                edge,
                animated as i32,
            )
        } == 0
        {
            Err("Could not render media".into())
        } else {
            Ok(())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, output, effect, edge, animated);
        Err("Video renderer is unavailable on this platform".into())
    }
}
pub fn long_exposure(path: &Path, output: &Path, edge: u32) -> Result<()> {
    let _span = super::perf::Span::new("render");
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn gphotos_exposure(
                path: *const std::ffi::c_char,
                output: *const std::ffi::c_char,
                edge: u32,
            ) -> i32;
        }
        let path = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(err)?;
        let output = std::ffi::CString::new(output.to_string_lossy().as_bytes()).map_err(err)?;
        if unsafe { gphotos_exposure(path.as_ptr(), output.as_ptr(), edge) } == 0 {
            Err("Could not render Long Exposure".into())
        } else {
            Ok(())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, output, edge);
        Err("Long Exposure renderer is unavailable on this platform".into())
    }
}

fn derivative(
    state: &crate::AppState,
    path: &Path,
    effect: &str,
    animated: bool,
) -> Result<String> {
    let source = if animated {
        path.to_path_buf()
    } else {
        commands::motion_path(state, path)?
    };
    let output = cache::key(
        &source,
        &format!("{effect}-v2"),
        &state
            .indexer
            .cache_dir
            .join(if animated { "anim" } else { "motion" }),
    )?
    .with_extension("mp4");
    if !output.is_file() {
        let _permit = state.thumbnail_gate.acquire();
        if !output.is_file() {
            let temp = cache::temporary(&output).with_extension("mp4");
            let result = render(
                &source,
                &temp,
                effect,
                if animated { 512 } else { 1440 },
                animated,
            );
            if result.is_err() {
                let _ = std::fs::remove_file(&temp);
            }
            result?;
            std::fs::rename(temp, &output).map_err(err)?;
        }
    }
    cache::touch(&output);
    Ok(output.to_string_lossy().into_owned())
}
#[tauri::command]
pub async fn get_anim_preview(path: String, app: tauri::AppHandle) -> Result<String> {
    tauri::async_runtime::spawn_blocking(move || {
        derivative(
            &app.state::<crate::AppState>(),
            Path::new(&path),
            "anim",
            true,
        )
    })
    .await
    .map_err(err)?
}
#[tauri::command]
pub async fn render_live_effect(
    path: String,
    effect: String,
    app: tauri::AppHandle,
) -> Result<String> {
    if !["loop", "bounce", "long_exposure"].contains(&effect.as_str()) {
        return Err("Unknown render effect".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<crate::AppState>();
        if effect == "long_exposure" {
            return exposure_file(&state, Path::new(&path), 2048)
                .map(|p| p.to_string_lossy().into_owned());
        }
        derivative(&state, Path::new(&path), &effect, false)
    })
    .await
    .map_err(err)?
}
#[tauri::command]
pub async fn export_live(
    path: String,
    destination: String,
    kind: String,
    app: tauri::AppHandle,
) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<crate::AppState>();
        let path = Path::new(&path);
        let (_, _, effect) = commands::library_photo(&state, path)?;
        let motion = || match effect.as_str() {
            "loop" | "bounce" => derivative(&state, path, &effect, false).map(std::path::PathBuf::from),
            _ => commands::motion_path(&state, path),
        };
        let source = match kind.as_str() {
            "still" => commands::still_file(&state, path, 8192)?,
            "video" => motion()?,
            "gif" => {
                let motion = motion()?;
                let duration = super::metadata::probe(&motion, true)
                    .anim_duration_ms
                    .ok_or("Duration unavailable")?
                    .min(10000);
                let output = cache::key(
                    &motion,
                    "export-gif-v1",
                    &state.indexer.cache_dir.join("motion"),
                )?
                .with_extension("gif");
                let temp = cache::temporary(&output);
                let framefile = cache::temporary(&temp);
                let result = (|| {
                    let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(
                        std::fs::File::create(&temp).map_err(err)?,
                        10,
                    );
                    encoder
                        .set_repeat(image::codecs::gif::Repeat::Infinite)
                        .map_err(err)?;
                    for ms in (0..duration).step_by(100) {
                        frame(&motion, &framefile, ms, 480)?;
                        let image = image::open(&framefile).map_err(err)?.to_rgba8();
                        encoder
                            .encode_frame(image::Frame::from_parts(
                                image,
                                0,
                                0,
                                image::Delay::from_numer_denom_ms(100, 1),
                            ))
                            .map_err(err)?;
                    }
                    drop(encoder);
                    std::fs::rename(&temp, &output).map_err(err)
                })();
                let _ = std::fs::remove_file(framefile);
                let _ = std::fs::remove_file(temp);
                result?;
                output
            }
            _ => return Err("Unknown export format".into()),
        };
        // The save dialog already confirmed replacing other files; library files are never overwritten.
        // NOCASE: macOS volumes are usually case-insensitive, so "img_1.heic" would replace IMG_1.HEIC.
        let resolved = crate::paths::resolved(Path::new(&destination))?;
        let in_library = {
            let guard = state.db_conn.lock().unwrap();
            let c = guard.as_ref().ok_or("Database not initialized")?;
            c.query_row("SELECT 1 FROM photos WHERE path=?1 COLLATE NOCASE", [&resolved], |_| Ok(()))
                .optional()
                .map_err(err)?
                .is_some()
        };
        if in_library {
            return Err("Choose a location outside the library".into());
        }
        // Whole file in memory: exports are a short motion clip, a ≤10 s 480px GIF or one still.
        crate::edit::replace_atomically(Path::new(&destination), &std::fs::read(source).map_err(err)?, None)
    })
    .await
    .map_err(err)?
}

pub fn source_frame(
    state: &crate::AppState,
    path: &Path,
    ms: i64,
    source: &str,
) -> Result<std::path::PathBuf> {
    let input = if source == "motion" {
        commands::motion_path(state, path)?
    } else {
        path.to_path_buf()
    };
    let output = cache::key(
        &input,
        &format!("face-frame-v1-{source}-{ms}"),
        &state.indexer.cache_dir.join("display"),
    )?;
    if !output.is_file() {
        let temp = cache::temporary(&output);
        let result = if source == "motion" {
            frame(&input, &temp, ms, 0)
        } else {
            #[cfg(target_os = "macos")]
            {
                unsafe extern "C" {
                    fn gphotos_animation_frame(
                        path: *const std::ffi::c_char,
                        output: *const std::ffi::c_char,
                        ms: i64,
                        edge: u32,
                    ) -> i32;
                }
                let input =
                    std::ffi::CString::new(input.to_string_lossy().as_bytes()).map_err(err)?;
                let out = std::ffi::CString::new(temp.to_string_lossy().as_bytes()).map_err(err)?;
                if unsafe { gphotos_animation_frame(input.as_ptr(), out.as_ptr(), ms, 0) } == 0 {
                    Err("Could not decode animation frame".into())
                } else {
                    Ok(())
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                // Only the first frame is looked at here (see `animation_samples`).
                super::decode::open_oriented(&input, None)
                    .map_err(err)?
                    .to_rgb8()
                    .save_with_format(&temp, image::ImageFormat::Jpeg)
                    .map_err(err)
            }
        };
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result?;
        std::fs::rename(temp, &output).map_err(err)?;
    }
    Ok(output)
}

pub fn exposure_file(
    state: &crate::AppState,
    path: &Path,
    edge: u32,
) -> Result<std::path::PathBuf> {
    let source = commands::motion_path(state, path)?;
    let output = cache::key(
        &source,
        &format!("exposure-v2-{}", edge.min(2048)),
        &state.indexer.cache_dir.join("motion"),
    )?;
    if !output.is_file() {
        let _permit = state.thumbnail_gate.acquire();
        if !output.is_file() {
            let temp = cache::temporary(&output);
            let result = long_exposure(&source, &temp, edge);
            if result.is_err() {
                let _ = std::fs::remove_file(&temp);
            }
            result?;
            std::fs::rename(temp, &output).map_err(err)?;
        }
    }
    cache::touch(&output);
    Ok(output)
}

pub fn animation_samples(path: &Path, duration: i64) -> Vec<i64> {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn gphotos_animation_samples(path: *const std::ffi::c_char) -> *mut std::ffi::c_char;
            fn gphotos_free(ptr: *mut std::ffi::c_char);
        }
        if let Ok(path) = std::ffi::CString::new(path.to_string_lossy().as_bytes()) {
            unsafe {
                let ptr = gphotos_animation_samples(path.as_ptr());
                if !ptr.is_null() {
                    let result = serde_json::from_slice::<Vec<i64>>(
                        std::ffi::CStr::from_ptr(ptr).to_bytes(),
                    )
                    .ok();
                    gphotos_free(ptr);
                    if let Some(result) = result.filter(|v| !v.is_empty() && v.len() <= 8) {
                        return result;
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    return { let _ = (path, duration); vec![0] };
    #[cfg(target_os = "macos")]
    (0..8).map(|i| (duration.max(1) - 1) * i / 7).collect()
}

#[cfg(all(test, not(target_os = "macos")))]
mod ffprobe_tests {
    /// Skipped where ffmpeg is not installed (Still runs without it too).
    #[test]
    fn a_playlist_named_mp4_opens_nothing_else() {
        let dir = std::env::temp_dir().join(format!("still-ffmpeg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=64x48:rate=10:duration=1", "-pix_fmt", "yuv420p"])
            .arg(&real)
            .status();
        if made.is_ok_and(|s| s.success()) {
            std::fs::write(dir.join("list.mp4"), "ffconcat version 1.0\nfile real.mp4\n").unwrap();
            super::ffmpeg_frame(&real, &dir.join("a.jpg"), 0, 32).unwrap();
            assert!(super::ffprobe(&real).is_some_and(|m| m.anim_duration_ms == Some(1000)));
            assert!(super::ffmpeg_frame(&dir.join("list.mp4"), &dir.join("b.jpg"), 0, 32).is_err());
            assert!(super::ffprobe(&dir.join("list.mp4")).is_none());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_stuck_tool_is_stopped() {
        let start = std::time::Instant::now();
        let mut stuck = std::process::Command::new("sleep");
        stuck.arg("30").stdout(std::process::Stdio::piped());
        assert_eq!(super::run_tool(&mut stuck, std::time::Duration::from_millis(100)).unwrap(), None);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn reads_live_photo_video_fields() {
        let json = serde_json::json!({
            "streams": [{"width": 1920, "height": 1080, "side_data_list": [{"rotation": -90}]}],
            "format": {"duration": "2.850000", "tags": {
                "com.apple.quicktime.creationdate": "2024-06-15T22:00:01+0530",
                "creation_time": "2024-06-15T16:30:01.000000Z",
                "com.apple.quicktime.content.identifier": "ABC-123",
                "com.apple.quicktime.location.ISO6709": "+12.9716+077.5946+920.000/"
            }}
        });
        let meta = super::parse_ffprobe(&json);
        assert_eq!(meta.anim_duration_ms, Some(2850));
        assert_eq!((meta.width, meta.height), (Some(1080), Some(1920)));
        assert_eq!(meta.taken_at, Some(1718469001));
        assert_eq!(meta.content_id.as_deref(), Some("ABC-123"));
        assert_eq!((meta.lat, meta.lng), (Some(12.9716), Some(77.5946)));
        assert_eq!(super::iso6709("-33.8688+151.2093/"), Some((-33.8688, 151.2093)));
    }
}
