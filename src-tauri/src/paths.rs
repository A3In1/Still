//! Path strings as the catalog stores them, the same shape on every OS.
//!
//! The catalog and the UI join and split paths on `/` (`rtrim(folder,'/')||'/'||name` in SQL,
//! `path.split('/')` in the UI). On Windows, `std::fs::canonicalize` returns `\\?\C:\Photos`, and
//! `read_dir` joins with `\`. So every path that becomes a catalog string goes through `text`,
//! which on Windows drops the `\\?\` prefix and turns `\` into `/` (`C:/Photos/2024`). Windows
//! accepts `/` everywhere a path is opened, and `Path::starts_with` treats both as separators.
//! On macOS and Linux both functions return the path unchanged.
use std::path::{Path, PathBuf};

/// `std::fs::canonicalize`, in the catalog's form.
pub fn canonicalize(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let p = dunce::canonicalize(path)?;
    Ok(if cfg!(windows) { PathBuf::from(slashes(&p.to_string_lossy())) } else { p })
}

/// The catalog string for `path`, or an error for a name that is not valid UTF-8.
pub fn text(path: &Path) -> Result<String, String> {
    let s = path.to_str().ok_or_else(|| format!("Non-UTF8 path: {}", path.display()))?;
    Ok(if cfg!(windows) { slashes(dunce::simplified(Path::new(s)).to_str().unwrap_or(s)) } else { s.to_owned() })
}

/// `text`, keeping unreadable characters as U+FFFD (for messages and cache paths).
pub fn lossy(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) { slashes(&s) } else { s.into_owned() }
}

fn slashes(s: &str) -> String {
    s.replace('\\', "/")
}

/// Hides `dir` in Explorer (dot folders are already hidden on macOS and Linux).
pub fn hide(dir: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, INVALID_FILE_ATTRIBUTES};
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            let attributes = GetFileAttributesW(wide.as_ptr());
            if attributes != INVALID_FILE_ATTRIBUTES && attributes & FILE_ATTRIBUTE_HIDDEN == 0 {
                SetFileAttributesW(wide.as_ptr(), attributes | FILE_ATTRIBUTE_HIDDEN);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = dir;
}

/// Entries the folder walk never indexes: dot files and folders (macOS's `._IMG.JPG` helper files
/// on exFAT/FAT/SMB drives, `.Trashes`, `.Spotlight-V100`, Linux's `.Trash-1000`, Still's own
/// `.data` and `.name.still-part` temp files) and Windows' recycle bin and system folder at a
/// drive's root. The file watcher already ignores dot files.
pub fn skipped(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.') || name.eq_ignore_ascii_case("$RECYCLE.BIN") || name.eq_ignore_ascii_case("System Volume Information")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn skips_helper_files_and_system_folders() {
        for name in ["._IMG_1234.JPG", ".Trashes", ".data", ".IMG.jpg.still-part", "$RECYCLE.BIN", "System Volume Information"] {
            assert!(skipped(OsStr::new(name)), "{name}");
        }
        for name in ["IMG_1234.JPG", "2024", "My.Holiday.jpg"] {
            assert!(!skipped(OsStr::new(name)), "{name}");
        }
    }

    #[test]
    fn text_is_unchanged_off_windows() {
        if !cfg!(windows) {
            assert_eq!(text(Path::new("/Users/me/Photos/a b.jpg")).unwrap(), "/Users/me/Photos/a b.jpg");
        }
    }

    #[cfg(windows)]
    #[test]
    fn text_uses_forward_slashes_on_windows() {
        assert_eq!(text(Path::new(r"\\?\C:\Photos\2024")).unwrap(), "C:/Photos/2024");
        assert_eq!(text(Path::new(r"C:/Photos\2024\IMG.jpg")).unwrap(), "C:/Photos/2024/IMG.jpg");
        assert!(Path::new("C:/Photos/2024/IMG.jpg").starts_with(r"C:\Photos"));
    }
}
