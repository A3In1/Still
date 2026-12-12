use std::{
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
};
pub struct Pool {
    active: Mutex<usize>,
    ready: Condvar,
    limit: usize,
}
pub struct Permit<'a>(&'a Pool);

/// Lowers the calling thread's priority so long background passes (faces, OCR, previews) yield
/// to anything the user is doing and stay cool. macOS: the "utility" QoS class, which prefers
/// efficiency cores. Windows: background mode, which also lowers disk and memory priority.
/// Linux: a nice value of 10 for this thread only.
pub fn low_priority_thread() {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
        }
        const QOS_CLASS_UTILITY: u32 = 0x11;
        pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN as i32);
    }
    #[cfg(target_os = "linux")]
    unsafe {
        // On Linux, PRIO_PROCESS with a thread id sets that thread's nice value.
        libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, 10);
    }
}
impl Default for Pool {
    fn default() -> Self {
        Self {
            active: Mutex::new(0),
            ready: Condvar::new(),
            limit: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .saturating_sub(1)
                .max(1),
        }
    }
}
impl Pool {
    pub fn acquire(&self) -> Permit<'_> {
        let mut n = self.active.lock().unwrap();
        while *n >= self.limit {
            n = self.ready.wait(n).unwrap();
        }
        *n += 1;
        Permit(self)
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.active.lock().unwrap() -= 1;
        self.0.ready.notify_one();
    }
}
pub fn key(path: &Path, variant: &str, dir: &Path) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    path.hash(&mut h);
    variant.hash(&mut h);
    let m = std::fs::metadata(path).map_err(|e| e.to_string())?;
    m.len().hash(&mut h);
    m.modified().ok().hash(&mut h);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    Ok(dir.join(format!("{:x}.jpg", h.finish())))
}
pub fn temporary(path: &Path) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    path.with_extension(format!(
        "{}.{}.pending.jpg",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}

pub fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::open(path) {
        let _ =
            file.set_times(std::fs::FileTimes::new().set_accessed(std::time::SystemTime::now()));
    }
}
pub fn sweep(root: &Path, quota: u64) -> Result<(), String> {
    let mut files = Vec::new();
    let mut total = 0u64;
    for name in ["motion", "anim", "display"] {
        let Ok(entries) = std::fs::read_dir(root.join(name)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() || path.to_string_lossy().contains(".pending.") {
                continue;
            }
            let used = meta
                .accessed()
                .or_else(|_| meta.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            total = total.saturating_add(meta.len());
            files.push((used, path, meta.len()));
        }
    }
    files.sort_by_key(|f| f.0);
    for (used, path, size) in files {
        if total <= quota {
            break;
        }
        // A grace period keeps a just-returned URL and an active short clip alive.
        if used.elapsed().unwrap_or_default().as_secs() < 600 {
            continue;
        }
        if std::fs::remove_file(path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
    Ok(())
}

/// Thumbnails and face crops are regenerated on demand, so anything unused for `max_age`
/// (orphans of edited, moved or deleted photos included) is deleted. Separate from the
/// size quota, so a large library never evicts thumbnails it is still showing.
pub fn expire(root: &Path, dirs: &[&str], max_age: std::time::Duration) {
    for name in dirs {
        let Ok(entries) = std::fs::read_dir(root.join(name)) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let used = [meta.accessed(), meta.modified()]
                .into_iter()
                .flatten()
                .max()
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            if meta.is_file() && used.elapsed().is_ok_and(|age| age > max_age) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}
