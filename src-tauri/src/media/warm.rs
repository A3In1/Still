//! Background pass that pre-generates grid thumbnails and their ThumbHash placeholders.
use crate::{scanner, AppState};
use rayon::prelude::*;
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use tauri::{Emitter, Manager};

const BATCH: usize = 64;

/// Background previews get two low-priority threads instead of every core, so indexing a
/// large library does not pin the CPU. Previews requested by scrolling are not limited by this.
static POOL: std::sync::LazyLock<rayon::ThreadPool> = std::sync::LazyLock::new(|| {
    rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .thread_name(|i| format!("preview-warm-{i}"))
        .start_handler(|_| super::cache::low_priority_thread())
        .build()
        .expect("preview thread pool")
});
static RUNNING: AtomicBool = AtomicBool::new(false);
static REQUESTED: AtomicBool = AtomicBool::new(false);
/// Files that could not be decoded, keyed by (id, fs_mtime_ns): retried only once the file changes.
static FAILED: Mutex<BTreeSet<(i64, Option<String>)>> = Mutex::new(BTreeSet::new());

pub fn schedule(app: &tauri::AppHandle) {
    REQUESTED.store(true, Ordering::Release);
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut worked = false;
        while REQUESTED.swap(false, Ordering::AcqRel) {
            worked |= run(&app).unwrap_or(false);
        }
        RUNNING.store(false, Ordering::Release);
        // Projections can request more work as the previous run is exiting.
        // Hand off that request rather than waiting for the entire scan to end.
        if REQUESTED.load(Ordering::Acquire) {
            schedule(&app);
        }
        // One refresh at the end; the frontend only reloads photos, so this cannot re-trigger the pass.
        if worked {
            let _ = app.emit("index_updated", serde_json::json!({}));
        }
    });
}

type Row = (i64, String, Option<String>, i64);

fn run(app: &tauri::AppHandle) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let dir = state.indexer.cache_dir.join(scanner::THUMB_DIR);
    let mut worked = false;
    // Keyset cursor (time, id) of the last row seen, so skipped failures are not walked again.
    let mut cursor = (i64::MAX, i64::MAX);
    loop {
        let rows: Vec<Row> = {
            let guard = state.db_conn.lock().unwrap();
            let Some(conn) = guard.as_ref() else {
                return Ok(worked);
            };
            // Rows using display derivatives (key frame / long exposure) keep their NULL hash.
            // dhash rides on the same thumbnail, so libraries indexed before duplicates get it here too.
            let mut stmt = conn.prepare("SELECT id,path,fs_mtime_ns,COALESCE(taken_at,mtime) FROM photos WHERE (thumbhash IS NULL OR dhash IS NULL OR sharpness IS NULL) AND available=1 AND excluded=0
                AND COALESCE(pair_role,'')<>'motion' AND COALESCE(stack_role,'cover')='cover' AND media_type IN ('photo','video') AND key_time_ms IS NULL AND live_effect<>'long_exposure'
                AND COALESCE(taken_at,mtime)<=?1 AND (COALESCE(taken_at,mtime)<?1 OR id<?2)
                ORDER BY COALESCE(taken_at,mtime) DESC,id DESC LIMIT ?3").map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(rusqlite::params![cursor.0, cursor.1, BATCH as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|e| e.to_string())?;
            rows
        };
        let Some(last) = rows.last() else {
            return Ok(worked);
        };
        cursor = (last.3, last.0);
        let rows: Vec<Row> = {
            let failed = FAILED.lock().unwrap();
            rows.into_iter().filter(|r| !failed.contains(&(r.0, r.2.clone()))).collect()
        };
        type Measured = (String, Option<(i64, f64, f64)>);
        let hashes: Vec<(&Row, Option<Measured>)> = POOL.install(|| {
            rows.par_iter()
                .map(|row| {
                    let _permit = state.thumbnail_gate.acquire();
                    let hash = scanner::thumbnail(Path::new(&row.1), &dir).and_then(|thumb| {
                        let image = image::open(&thumb.path).ok();
                        let thumbhash = thumb.thumbhash.or_else(|| image.as_ref().map(scanner::thumbhash))?;
                        let derived = image.map(|i| {
                            let (sharpness, brightness) = crate::quality::measure(&i);
                            (crate::duplicates::dhash(&i) as i64, sharpness, brightness)
                        });
                        Some((thumbhash, derived))
                    });
                    (row, hash)
                })
                .collect()
        });
        let guard = state.db_conn.lock().unwrap();
        let Some(conn) = guard.as_ref() else {
            return Ok(worked);
        };
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let mut failed = FAILED.lock().unwrap();
        for (row, hash) in hashes {
            match hash {
                // The revision guard drops hashes computed for a file that changed meanwhile.
                Some((hash, derived)) => {
                    if derived.is_none() {
                        failed.insert((row.0, row.2.clone()));
                    }
                    let (dhash, sharpness, brightness) = match derived {
                        Some((d, s, b)) => (Some(d), Some(s), Some(b)),
                        None => (None, None, None),
                    };
                    tx.execute(
                        "UPDATE photos SET thumbhash=?1,dhash=?4,sharpness=?5,brightness=?6 WHERE id=?2 AND fs_mtime_ns IS ?3",
                        rusqlite::params![hash, row.0, row.2, dhash, sharpness, brightness],
                    )
                    .map_err(|e| e.to_string())?;
                    worked = true;
                }
                None => {
                    failed.insert((row.0, row.2.clone()));
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
}
