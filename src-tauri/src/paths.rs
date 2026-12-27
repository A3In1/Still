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

/// The catalog string `path` has, or would have once it exists: links in its folder are followed,
/// so a path typed or picked another way still matches the catalog.
pub fn resolved(path: &Path) -> Result<String, String> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err("Invalid path".into());
    };
    text(&canonicalize(dir).map_err(|e| e.to_string())?.join(name))
}

/// `text`, keeping unreadable characters as U+FFFD (for messages and cache paths).
pub fn lossy(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) { slashes(&s) } else { s.into_owned() }
}

fn slashes(s: &str) -> String {
    s.replace('\\', "/")
}

/// Where Still keeps trashed files, inside each folder.
pub const TRASH_DIR: &str = ".data/trash";

/// The file an index row names: `dir/IMG.jpg`, or `dir/.data/trash/7-IMG.jpg` for a trashed one.
///
/// A folder's index travels with the folder (USB stick, zip, shared drive), so its rows are
/// untrusted. A row like `../../.ssh/id_rsa`, an absolute path, or a trash folder that is a link to
/// somewhere else would otherwise let it move or delete files outside the folder. Use this, never
/// `dir.join(name)`, for a name that comes from a folder index.
pub fn inside(dir: &Path, name: &str) -> Result<PathBuf, String> {
    use std::path::Component;
    let refuse = || format!("The index of {} names a file outside it: {name}", dir.display());
    let (parent, file) = match name.strip_prefix(TRASH_DIR).and_then(|rest| rest.strip_prefix('/')) {
        Some(file) => {
            // Also true for Windows junctions.
            if dir.join(".data").is_symlink() || dir.join(TRASH_DIR).is_symlink() {
                return Err(format!("The Trash of {} is a link to another place", dir.display()));
            }
            (dir.join(TRASH_DIR), file)
        }
        None => (dir.to_path_buf(), name),
    };
    let mut parts = Path::new(file).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(only)), None) if only.to_str() == Some(file) => Ok(parent.join(only)),
        _ => Err(refuse()),
    }
}

/// Whether `path`, built by joining an index name to `dir`, is a file `inside` allows.
pub fn in_folder(dir: &Path, path: &Path) -> bool {
    path.strip_prefix(dir).ok().and_then(Path::to_str).is_some_and(|name| inside(dir, name).is_ok())
}

/// `inside` as an SQL condition on `column`, for reading a folder index into the catalog.
pub fn inside_sql(column: &str) -> String {
    let plain = |c: &str| {
        let windows = if cfg!(windows) { format!(" AND instr({c},'\\')=0 AND instr({c},':')=0") } else { String::new() };
        format!("({c} NOT IN ('','.','..') AND instr({c},'/')=0{windows})")
    };
    let prefix = format!("{TRASH_DIR}/");
    let n = prefix.len();
    format!("({} OR (substr({column},1,{n})='{prefix}' AND {}))", plain(column), plain(&format!("substr({column},{})", n + 1)))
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

    /// The Rust check and the SQL one must agree, or a row could be shown but not handled safely.
    #[test]
    fn index_names_stay_inside_their_folder() {
        let dir = std::env::temp_dir().join(format!("still-inside-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(TRASH_DIR)).unwrap();
        let sql = rusqlite::Connection::open_in_memory().unwrap();
        let in_sql = |name: &str| -> bool { sql.query_row(&format!("SELECT {}", inside_sql("?1")), [name], |r| r.get(0)).unwrap() };
        for name in ["IMG_1.jpg", "..odd name.jpg", ".data/trash/7-IMG_1.jpg", "é (1).HEIC"] {
            assert_eq!(inside(&dir, name).unwrap(), dir.join(name));
            assert!(in_sql(name), "{name}");
        }
        for name in ["", ".", "..", "../a.jpg", "sub/a.jpg", "/etc/passwd", "a.jpg/", "./a.jpg", ".data/library.db",
            ".data/trash/", ".data/trash/..", ".data/trash/../library.db", ".data/trash//etc/passwd"] {
            assert!(inside(&dir, name).is_err(), "{name}");
            assert!(!in_sql(name), "{name}");
        }
        #[cfg(windows)]
        for name in ["..\\a.jpg", "C:\\a.jpg", "C:a.jpg", "sub\\a.jpg"] {
            assert!(inside(&dir, name).is_err(), "{name}");
            assert!(!in_sql(name), "{name}");
        }
        #[cfg(unix)]
        {
            std::fs::remove_dir(dir.join(TRASH_DIR)).unwrap();
            std::os::unix::fs::symlink(std::env::temp_dir(), dir.join(TRASH_DIR)).unwrap();
            assert!(inside(&dir, ".data/trash/7-IMG_1.jpg").is_err(), "a linked trash folder");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picked_path_resolves_to_its_catalog_string() {
        let dir = std::env::temp_dir().join(format!("still-resolved-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("real/sub")).unwrap();
        let expected = text(&canonicalize(dir.join("real")).unwrap()).unwrap() + "/new.jpg";
        assert_eq!(resolved(&dir.join("real").join("sub").join("..").join("new.jpg")).unwrap(), expected);
        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink(dir.join("real"), dir.join("link"));
            assert_eq!(resolved(&dir.join("link/new.jpg")).unwrap(), expected);
        }
        assert!(resolved(&dir.join("gone/new.jpg")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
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
