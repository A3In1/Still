//! Background pass filling catalog-only `photos.ocr_text` (searchable words) and `photos.dupvec`
//! (look-alike vector for Clean up). One low-priority thread, newest photos first.
//! '' / an empty blob mark photos that were tried but could not be decoded, so they are not retried
//! until the file changes (indexing.rs resets both columns then).
use super::{embed::Embedder, err, model_dir, ocr::Ocr, Result};
use crate::{indexing, AppState};
use rusqlite::params;
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use tauri::Manager;

/// Edge photos are decoded at: small print stays legible, decoding stays cheap.
const EDGE: u32 = 1600;
static RUNNING: AtomicBool = AtomicBool::new(false);
static REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn schedule(app: &tauri::AppHandle) {
    REQUESTED.store(true, Ordering::Release);
    if RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        crate::media::cache::low_priority_thread();
        while REQUESTED.swap(false, Ordering::AcqRel) {
            if let Err(e) = run(&app) {
                eprintln!("Text and look-alike pass stopped: {e}");
                break;
            }
        }
        RUNNING.store(false, Ordering::Release);
        if REQUESTED.load(Ordering::Acquire) {
            schedule(&app);
        }
    });
}

type Row = (i64, String, Option<String>, bool, bool, i64);

fn run(app: &tauri::AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    let dir = model_dir(app)?;
    let (mut ocr, mut embedder): (Option<Ocr>, Option<Embedder>) = (None, None);
    // Keyset cursor (time, id) of the last row seen, so photos that were skipped are not read again
    // and again. `schedule` starts a new walk when the library changes.
    let mut cursor = (i64::MAX, i64::MAX);
    loop {
        let rows: Vec<Row> = {
            let guard = state.db_conn.lock().unwrap();
            let Some(conn) = guard.as_ref() else { return Ok(()) };
            let rows = conn
                .prepare(&format!("SELECT id,path,fs_mtime_ns,ocr_text IS NULL,dupvec IS NULL,COALESCE(taken_at,mtime) FROM photos
                    WHERE (ocr_text IS NULL OR dupvec IS NULL) AND media_type='photo' AND {}
                    AND COALESCE(taken_at,mtime)<=?1 AND (COALESCE(taken_at,mtime)<?1 OR id<?2)
                    ORDER BY COALESCE(taken_at,mtime) DESC,id DESC LIMIT 16", crate::LIBRARY))
                .map_err(err)?
                .query_map(params![cursor.0, cursor.1], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
                .map_err(err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(err);
            rows?
        };
        let Some(last) = rows.last() else {
            return Ok(());
        };
        cursor = (last.5, last.0);
        for (id, path, rev, need_text, need_vec, _) in rows {
            let decoded = crate::media::decode::open_oriented(Path::new(&path), Some(EDGE));
            let (text, vec) = match decoded {
                Ok(img) => {
                    let text = if need_text {
                        let ocr = match &mut ocr {
                            Some(o) => o,
                            None => ocr.insert(Ocr::load(&dir)?),
                        };
                        Some(ocr.read(&img.to_rgb8()).unwrap_or_default())
                    } else {
                        None
                    };
                    let vec = if need_vec {
                        let e = match &mut embedder {
                            Some(e) => e,
                            None => embedder.insert(Embedder::load(&dir)?),
                        };
                        Some(e.vector(&img).unwrap_or_default())
                    } else {
                        None
                    };
                    (text, vec)
                }
                // The drive was unplugged: marking the photo as tried would hide its text for good.
                Err(_) if !Path::new(&path).exists() => continue,
                Err(_) => (need_text.then(String::new), need_vec.then(Vec::new)),
            };
            let guard = state.db_conn.lock().unwrap();
            let Some(conn) = guard.as_ref() else { return Ok(()) };
            // The revision guard drops results for a file that changed while it was read.
            let changed = conn
                .execute(
                    "UPDATE photos SET ocr_text=COALESCE(?1,ocr_text),dupvec=COALESCE(?2,dupvec) WHERE id=?3 AND fs_mtime_ns IS ?4",
                    params![text, vec, id, rev],
                )
                .map_err(err)?;
            if changed > 0 && text.as_deref().is_some_and(|t| !t.is_empty()) {
                indexing::reindex_search(conn, "id=?1", &[&id])?;
            }
        }
    }
}
