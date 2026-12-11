//! How the catalog spells folders and files, the same on macOS, Linux and Windows.
//!
//! SQL builds a photo's path as `folder || '/' || name` and the UI splits paths on `/`, so every
//! path the catalog stores or looks up goes through [`key`]. Windows accepts `/` as a separator,
//! so a key still opens the file there.
use std::path::{Path, PathBuf};

/// `std::fs::canonicalize`, without the `\\?\` prefix Windows adds (`C:\x`, not `\\?\C:\x`).
/// Webviews, the asset protocol and people cannot use verbatim paths.
pub fn canonical(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// The catalog key for a folder or file: UTF-8 with `/` as the only separator.
pub fn key(path: &Path) -> Option<String> {
    Some(to_key(path.to_str()?, cfg!(windows)))
}

/// `\` is a separator only on Windows; elsewhere it is a legal filename character and stays.
fn to_key(path: &str, windows: bool) -> String {
    if windows {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_separators_become_slashes() {
        assert_eq!(to_key(r"C:\Users\me\Pictures\2024", true), "C:/Users/me/Pictures/2024");
        assert_eq!(to_key(r"\\nas\photos\a.jpg", true), "//nas/photos/a.jpg");
        assert_eq!(to_key("C:/already/fine", true), "C:/already/fine");
    }

    #[test]
    fn unix_backslashes_are_part_of_the_name() {
        assert_eq!(to_key(r"/home/me/odd\name.jpg", false), r"/home/me/odd\name.jpg");
    }

    /// The invariant SQL relies on: key(dir/name) == key(dir) + "/" + name, on every OS.
    #[test]
    fn joined_key_matches_sql_concatenation() {
        let dir = canonical(std::env::temp_dir()).unwrap();
        let folder = key(&dir).unwrap();
        assert_eq!(key(&dir.join("a.jpg")).unwrap(), format!("{}/a.jpg", folder.trim_end_matches('/')));
        assert!(!folder.contains(r"\\?\") && !folder.starts_with("//?/"), "no verbatim prefix: {folder}");
        if cfg!(windows) {
            assert!(!folder.contains('\\'), "{folder}");
        }
    }

    #[test]
    fn keys_still_open_the_file() {
        let dir = canonical(std::env::temp_dir()).unwrap().join(format!("still-paths-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();
        let k = key(&file).unwrap();
        assert_eq!(std::fs::read(Path::new(&k)).unwrap(), b"x");
        assert!(Path::new(&k).starts_with(&dir), "keys compare as paths with OS paths");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
