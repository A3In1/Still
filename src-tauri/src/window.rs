//! Remembers the window's size between launches. Its position is left to the system, which knows
//! which screens are connected now.
use std::path::{Path, PathBuf};
use tauri::{LogicalSize, Manager, WebviewWindow, WindowEvent};

#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq, Clone, Copy)]
struct Saved {
    width: f64,
    height: f64,
    maximized: bool,
}

fn file(window: &WebviewWindow) -> Option<PathBuf> {
    Some(window.app_handle().path().app_data_dir().ok()?.join("window.json"))
}

/// The saved size, unless it is missing, damaged or absurd.
fn load(file: &Path) -> Option<Saved> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let sane = |v: f64| (400.0..=10_000.0).contains(&v);
    (sane(saved.width) && sane(saved.height)).then_some(saved)
}

pub fn remember_size(window: &WebviewWindow) {
    let Some(file) = file(window) else { return };
    let last = load(&file);
    if let Some(saved) = last {
        let _ = window.set_size(LogicalSize::new(saved.width, saved.height));
        if saved.maximized {
            let _ = window.maximize();
        }
    }
    let handle = window.clone();
    window.on_window_event(move |event| {
        if !matches!(event, WindowEvent::CloseRequested { .. }) || handle.is_fullscreen().unwrap_or(true) {
            return;
        }
        let maximized = handle.is_maximized().unwrap_or(false);
        let size = handle.inner_size().ok().zip(handle.scale_factor().ok());
        let now = match (maximized, last, size) {
            // Keep the size the window goes back to when it is no longer maximized.
            (true, Some(saved), _) => Saved { maximized, ..saved },
            (_, _, Some((size, scale))) => {
                let size = size.to_logical::<f64>(scale);
                Saved { width: size.width, height: size.height, maximized }
            }
            _ => return,
        };
        let _ = serde_json::to_vec(&now).map(|json| std::fs::write(&file, json));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_damaged_or_absurd_size_is_ignored() {
        let file = std::env::temp_dir().join(format!("still-window-{}.json", std::process::id()));
        let load = |json: &str| {
            std::fs::write(&file, json).unwrap();
            super::load(&file)
        };
        assert_eq!(load(r#"{"width":1000,"height":700,"maximized":false}"#).unwrap().width, 1000.0);
        assert!(load(r#"{"width":3,"height":700,"maximized":false}"#).is_none());
        assert!(load("{").is_none());
        std::fs::remove_file(&file).unwrap();
    }
}
