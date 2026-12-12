//! Face model files. The installer bundles them today and they are used from there, unchanged.
//! A manifest with a `url` may leave the detector or recogniser out of the bundle: those are
//! downloaded once into the app's own data folder (per model version), checked against the
//! manifest's sha256 while streaming, and used only after the check passes. Nothing is
//! downloaded when the bundle already has every file.
use super::manifest::Manifest;
use super::{err, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tauri::Manager;

pub const DET: &str = "det_10g.onnx";
pub const REC: &str = "w600k_r50.onnx";
pub const LMK: &str = "2d106det.onnx";
pub const OFFLINE: &str = "Face recognition will start when you're online";
const NOT_READY: &str = "Face recognition is waiting for its model download";

/// Where each face model is on disk. The landmark model always ships in the bundle.
#[derive(Clone, Debug)]
pub struct FaceFiles {
    pub det: PathBuf,
    pub rec: PathBuf,
    pub lmk: PathBuf,
}

impl FaceFiles {
    pub fn in_dir(dir: &Path) -> Self {
        Self { det: dir.join(DET), rec: dir.join(REC), lmk: dir.join(LMK) }
    }
}

fn downloads(app: &tauri::AppHandle, m: &Manifest) -> Result<PathBuf> {
    let safe: String = m.version.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    Ok(app.path().app_local_data_dir().map_err(err)?.join("models").join(safe))
}

fn marker(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".verified");
    file.with_file_name(name)
}

/// The bundled file when the installer has it, else the downloaded one once its check passed.
fn locate_one(bundle: &Path, downloads: &Path, name: &str, m: &Manifest) -> Option<PathBuf> {
    let bundled = bundle.join(name);
    if bundled.is_file() {
        return Some(bundled);
    }
    let file = downloads.join(name);
    let want = m.sha256.get(name)?;
    let ok = file.is_file() && std::fs::read_to_string(marker(&file)).ok()?.trim().eq_ignore_ascii_case(want);
    ok.then_some(file)
}

/// The files to use now, without downloading (for features that skip faces when models are missing).
pub fn locate(app: &tauri::AppHandle, bundle: &Path, m: &Manifest) -> Result<FaceFiles> {
    let dl = downloads(app, m)?;
    Ok(FaceFiles {
        det: locate_one(bundle, &dl, DET, m).ok_or(NOT_READY)?,
        rec: locate_one(bundle, &dl, REC, m).ok_or(NOT_READY)?,
        lmk: bundle.join(LMK),
    })
}

/// The files to use, downloading any the bundle lacks. `progress` gets a status line.
pub fn ensure(app: &tauri::AppHandle, bundle: &Path, m: &Manifest, progress: &dyn Fn(String)) -> Result<FaceFiles> {
    let dl = downloads(app, m)?;
    for name in [DET, REC] {
        if locate_one(bundle, &dl, name, m).is_some() {
            continue;
        }
        let url = m.url.as_deref().ok_or_else(|| format!("Face model missing: {name}"))?;
        let sha = m.sha256.get(name).ok_or_else(|| format!("Face model manifest has no checksum for {name}"))?;
        std::fs::create_dir_all(&dl).map_err(err)?;
        let expected = m.size.get(name).copied();
        progress("Downloading face recognition…".into());
        download(&url.replace("{file}", name), &dl.join(name), sha, expected, &|done, total| {
            if let Some(total) = total.filter(|t| *t > 0) {
                progress(format!("Downloading face recognition… {}%", (done * 100 / total).min(100)));
            }
        })?;
    }
    locate(app, bundle, m)
}

fn download(url: &str, dest: &Path, sha: &str, expected: Option<u64>, progress: &dyn Fn(u64, Option<u64>)) -> Result<()> {
    // native-tls: the TLS stack ONNX Runtime's build download already uses (no second one).
    // The OS trust store, so a download works behind a company proxy too.
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::new_with_config(ureq::Agent::config_builder().tls_config(tls).build());
    let response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => format!("Face model download failed (HTTP {code})"),
        _ => OFFLINE.to_string(),
    })?;
    save(&mut response.into_body().into_reader(), dest, sha, expected, progress)
}

/// Streams into `<dest>.part` while hashing; moves into place only when the sha256 matches, then
/// writes the marker that `locate` trusts. A failed or partial download leaves nothing usable.
pub(crate) fn save(reader: &mut dyn Read, dest: &Path, sha: &str, expected: Option<u64>, progress: &dyn Fn(u64, Option<u64>)) -> Result<()> {
    let mut part = dest.as_os_str().to_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    let fail = |e: String| {
        let _ = std::fs::remove_file(&part);
        e
    };
    let mut file = std::fs::File::create(&part).map_err(err)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let (mut done, mut reported) = (0u64, 0u64);
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(fail(OFFLINE.into())),
        };
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| fail(e.to_string()))?;
        done += n as u64;
        if expected.is_some_and(|t| done > t) {
            return Err(fail("Face model download is larger than expected".into()));
        }
        if done - reported >= 4 << 20 {
            progress(done, expected);
            reported = done;
        }
    }
    file.sync_all().map_err(|e| fail(e.to_string()))?;
    drop(file);
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !got.eq_ignore_ascii_case(sha) {
        return Err(fail(format!("Downloaded {} failed its checksum", dest.file_name().unwrap_or_default().to_string_lossy())));
    }
    std::fs::rename(&part, dest).map_err(|e| fail(e.to_string()))?;
    std::fs::write(marker(dest), sha).map_err(err)?;
    progress(done, expected);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(sha: &str) -> Manifest {
        Manifest::parse(format!(r#"{{"version":"v/2","sha256":{{"{REC}":"{sha}"}},"url":"https://example.invalid/{{file}}"}}"#).as_bytes()).unwrap()
    }

    #[test]
    fn saves_only_a_file_that_matches_its_checksum() {
        let dir = std::env::temp_dir().join(format!("still-fetch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let body = b"not really a model".to_vec();
        let good = "a5f7a1ad9a2d5a3c2c0ad56bb6b1c1cfa9ec7b0d9c4e98b9d7f4cd1f6c1b13a5";
        let real: String = Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect();
        let dest = dir.join(REC);

        assert!(save(&mut body.as_slice(), &dest, good, None, &|_, _| {}).is_err());
        assert!(!dest.exists() && !marker(&dest).exists());
        assert!(save(&mut body.as_slice(), &dest, &real, Some(4), &|_, _| {}).is_err(), "longer than its size");
        assert!(!dest.exists());

        save(&mut body.as_slice(), &dest, &real, Some(body.len() as u64), &|_, _| {}).unwrap();
        let empty = dir.join("bundle");
        assert_eq!(locate_one(&empty, &dir, REC, &manifest(&real)), Some(dest.clone()));
        // A manifest naming another checksum doesn't trust the old download.
        assert_eq!(locate_one(&empty, &dir, REC, &manifest(good)), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bundled_files_win() {
        let dir = std::env::temp_dir().join(format!("still-bundle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(REC), b"x").unwrap();
        let m = manifest(&"0".repeat(64));
        assert_eq!(locate_one(&dir, Path::new("/nonexistent"), REC, &m), Some(dir.join(REC)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
