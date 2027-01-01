use rusqlite::{Connection, OptionalExtension};
use std::sync::Mutex;
use tauri::{Emitter, Manager, State};

pub mod db;
pub mod face_worker;
pub mod bulk;
pub mod duplicates;
pub mod stacks;
pub mod takeout;
pub mod edit;
pub mod indexing;
pub mod media;
pub mod ml;
pub mod paths;
pub mod people;
pub mod places;
pub mod quality;
pub mod scanner;
pub mod updates;
pub mod window;

// Commands that read the catalog are `#[tauri::command(async)]`: a plain one runs on the main thread,
// where waiting for the catalog while a scan writes to it freezes the window.
pub struct AppState {
    pub db_conn: Mutex<Option<Connection>>,
    pub indexer: indexing::Indexer,
    pub face_service: face_worker::Service,
    pub watchers: Mutex<std::collections::HashMap<String, IndexWatcher>>,
    pub thumbnail_gate: std::sync::Arc<media::cache::Pool>,
}

pub struct IndexWatcher {
    _watcher: Option<notify::RecommendedWatcher>,
    stop: Arc<AtomicBool>,
}
impl Drop for IndexWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(serde::Serialize)]
pub struct PhotoRecord {
    pub id: i32,
    pub path: String,
    pub mtime: i64,
    pub city: Option<String>,
    pub country: Option<String>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub size: Option<i64>,
    pub media_type: String,
    pub duration: Option<i64>,
    pub source_revision: String,
    pub media_subtype: String,
    pub pair_role: Option<String>,
    pub paired_id: Option<i64>,
    pub content_id: Option<String>,
    pub still_time_ms: Option<i64>,
    pub motion_offset: Option<i64>,
    pub motion_length: Option<i64>,
    pub frame_count: Option<i64>,
    pub anim_duration_ms: Option<i64>,
    pub live_effect: String,
    pub key_time_ms: Option<i64>,
    pub color_profile: Option<String>,
    pub hdr: i64,
    pub thumbhash: Option<String>,
    pub projection: Option<String>,
    pub favorite: i64,
    pub archived: i64,
    pub trashed_at: Option<i64>,
    pub stack_id: Option<String>,
    pub stack_role: Option<String>,
    /// On covers: frames in the stack (a RAW+JPEG pair counts once) and whether it holds a RAW.
    pub stack_count: Option<i64>,
    pub stack_raw: bool,
    /// Where the date comes from: 'photo' (inside the file), 'google' (its Google Photos export file)
    /// or 'file' (only the file's own date, so uncertain). None until the photo is read again.
    pub date_source: Option<String>,
}

use notify::{RecursiveMode, Watcher};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[tauri::command(async)]
fn get_indexed_folders(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state.indexer.roots()
}

#[tauri::command(async)]
fn get_photo_count(state: State<'_, AppState>) -> Result<i64, String> {
    let guard = state.db_conn.lock().unwrap();
    guard
        .as_ref()
        .ok_or("Database unavailable")?
        .query_row(
            &format!("SELECT COUNT(*) FROM photos WHERE {VISIBLE}"),
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
}

pub(crate) fn reconcile(app: &tauri::AppHandle, path: &std::path::Path) -> indexing::ScanReport {
    let state = app.state::<AppState>();
    let mut projected = 0;
    let report = state.indexer.scan(path, &state.db_conn, |r| {
        if r.folders_refreshed > projected {
            projected = r.folders_refreshed;
            let _ = app.emit("index_updated", r);
            media::warm::schedule(app);
        }
        let _ = app.emit(
            "scan_progress",
            serde_json::json!({"done":r.checked,"total":0}),
        );
    });
    let _ = app.emit(
        "index_status",
        serde_json::json!({"path":path.to_string_lossy(),"errors":report.errors}),
    );
    // Errors reach the UI through index_status; they need no timeline reload.
    if report.folders_refreshed > 0 || report.missing > 0 {
        let _ = app.emit("index_updated", &report);
    }
    face_worker::schedule(app);
    media::warm::schedule(app);
    ml::pass::schedule(app);
    report
}

#[tauri::command]
async fn start_scan(path: String, app: tauri::AppHandle) -> Result<indexing::ScanReport, String> {
    let root = app.state::<AppState>().indexer.register(&path)?;
    start_watcher(paths::text(&root)?, app.clone())?;
    tauri::async_runtime::spawn_blocking(move || reconcile(&app, &root))
        .await
        .map_err(|e| e.to_string())
}

fn start_watcher(path: String, app: tauri::AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let root = match state.indexer.register(&path) {
        Ok(root) => root,
        Err(_e) if state.indexer.roots()?.contains(&path) => std::path::PathBuf::from(&path),
        Err(e) => return Err(e),
    };
    app.asset_protocol_scope()
        .allow_directory(&root, true)
        .map_err(|e| e.to_string())?;
    let key = paths::lossy(&root);
    let mut watchers = state.watchers.lock().unwrap();
    if watchers.contains_key(&key) {
        return Ok(());
    }
    let dirty = Arc::new(AtomicBool::new(false));
    let flag = dirty.clone();
    let watcher_result =
        notify::recommended_watcher(move |event: notify::Result<notify::Event>| match event {
            Ok(e)
                if !e.kind.is_access()
                    && e.paths
                        .iter()
                        .any(|p| !p.components().any(|c| c.as_os_str() == ".data")
                            // Dot files (Finder's .DS_Store, editor temp files) are never photos.
                            && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))) =>
            {
                flag.store(true, Ordering::Release);
            }
            Err(_) => {
                flag.store(true, Ordering::Release);
            }
            _ => {}
        })
        .and_then(|mut watcher| {
            watcher.watch(&root, RecursiveMode::Recursive)?;
            Ok(watcher)
        });
    let watcher = match watcher_result {
        Ok(watcher) => Some(watcher),
        Err(e) => {
            let _=app.emit("index_updated",serde_json::json!({"errors":[format!("{}: live watching unavailable ({e}); checking every minute",root.display())]}));
            None
        }
    };
    let poll_ticks = if watcher.is_some() { 900 } else { 30 };
    let stop = Arc::new(AtomicBool::new(false));
    watchers.insert(
        key,
        IndexWatcher {
            _watcher: watcher,
            stop: stop.clone(),
        },
    );
    // Coalesce arbitrary event bursts into bounded state; never queue one task per file event.
    let handle = app.clone();
    std::thread::spawn(move || {
        let mut ticks = 0;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if stop.load(Ordering::Acquire) {
                break;
            }
            ticks += 1;
            // FSEvents reports changes; the timed full pass is a fallback for when it could not start
            // (every minute) and a safety net for missed events (every 30 minutes).
            if dirty.swap(false, Ordering::AcqRel) || ticks >= poll_ticks {
                ticks = 0;
                reconcile(&handle, &root);
            }
        }
    });
    Ok(())
}

#[tauri::command]
async fn initialize_indexing(
    legacy_path: Option<String>,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let mut paths = app.state::<AppState>().indexer.roots()?;
    if paths.is_empty() {
        if let Some(p) = legacy_path {
            paths.push(p);
        }
    }
    // Watch before reconciling, so writes during startup are not missed.
    for path in paths {
        if let Err(e) = start_watcher(path.clone(), app.clone()) {
            let _ = app.emit(
                "index_updated",
                serde_json::json!({"errors":[format!("{}: {}",path,e)]}),
            );
        }
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            reconcile(&handle, std::path::Path::new(&path));
            bulk::purge_expired(&handle);
        });
    }
    Ok(())
}

fn haversine(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0;
    let d_lat = (lat2 - lat1).to_radians();
    let d_lon = (lon2 - lon1).to_radians();
    let a = (d_lat / 2.0).sin().powi(2)
        + lat1.to_radians().cos() * lat2.to_radians().cos() * (d_lon / 2.0).sin().powi(2);
    let c = 2.0 * a.sqrt().asin();
    r * c
}

/// The `+` keeps SQLite off the photos_timeline index in the two stack lookups. With it, every photo
/// shown read the whole library, so one page of a large library took seconds.
const PHOTO_COLUMNS: &str = "id, path, COALESCE(taken_at, mtime), city, country, lat, lng, width, height, size+COALESCE((SELECT partner.size FROM photos partner WHERE partner.id=photos.paired_id AND photos.pair_role='still'),0), COALESCE(media_type,'photo'), duration, COALESCE(fs_mtime_ns,'')||COALESCE((SELECT ':'||partner.fs_mtime_ns FROM photos partner WHERE partner.id=photos.paired_id AND photos.pair_role='still'),''),media_subtype,pair_role,paired_id,content_id,still_time_ms,motion_offset,motion_length,frame_count,anim_duration_ms,live_effect,key_time_ms,color_profile,hdr,thumbhash,projection,favorite,archived,trashed_at,stack_id,stack_role,
    CASE WHEN stack_role='cover' THEN (SELECT COUNT(*) FROM photos s WHERE s.stack_id=photos.stack_id AND s.folder_path=photos.folder_path AND s.stack_role<>'raw' AND +s.available=1 AND +s.excluded=0) END,
    stack_role='cover' AND EXISTS(SELECT 1 FROM photos s WHERE s.stack_id=photos.stack_id AND s.folder_path=photos.folder_path AND s.stack_role='raw' AND +s.available=1 AND +s.excluded=0), date_source";
/// Everything in the library (People, search); the Timeline additionally hides archived items.
/// Trashed items have excluded=2, so both exclude them.
/// Hidden stack members (burst frames, RAW halves) are reached through their cover.
pub(crate) const LIBRARY: &str = "available=1 AND excluded=0 AND COALESCE(pair_role,'')<>'motion' AND COALESCE(stack_role,'cover')='cover'";
const VISIBLE: &str = "available=1 AND excluded=0 AND archived=0 AND COALESCE(pair_role,'')<>'motion' AND COALESCE(stack_role,'cover')='cover'";
const TIMELINE: &str = "ORDER BY COALESCE(taken_at, mtime) DESC, id DESC";

fn photo_row(row: &rusqlite::Row) -> rusqlite::Result<PhotoRecord> {
    Ok(PhotoRecord {
        id: row.get(0)?,
        path: row.get(1)?,
        mtime: row.get(2)?,
        city: row.get(3)?,
        country: row.get(4)?,
        lat: row.get(5)?,
        lng: row.get(6)?,
        width: row.get(7)?,
        height: row.get(8)?,
        size: row.get(9)?,
        media_type: row.get(10)?,
        duration: row.get(11)?,
        source_revision: row.get(12)?,
        media_subtype: row.get(13)?,
        pair_role: row.get(14)?,
        paired_id: row.get(15)?,
        content_id: row.get(16)?,
        still_time_ms: row.get(17)?,
        motion_offset: row.get(18)?,
        motion_length: row.get(19)?,
        frame_count: row.get(20)?,
        anim_duration_ms: row.get(21)?,
        live_effect: row.get(22)?,
        key_time_ms: row.get(23)?,
        color_profile: row.get(24)?,
        hdr: row.get(25)?,
        thumbhash: row.get(26)?,
        projection: row.get(27)?,
        favorite: row.get(28)?,
        archived: row.get(29)?,
        trashed_at: row.get(30)?,
        stack_id: row.get(31)?,
        stack_role: row.get(32)?,
        stack_count: row.get(33)?,
        stack_raw: row.get::<_, Option<bool>>(34)?.unwrap_or(false),
        date_source: row.get(35)?,
    })
}

fn photos_where(
    conn: &Connection,
    filter: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<PhotoRecord>, String> {
    conn.prepare(&format!("SELECT {PHOTO_COLUMNS} FROM photos WHERE {filter}"))
        .map_err(|e| e.to_string())?
        .query_map(params, photo_row)
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<_>>()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod page_tests {
    #[test]
    fn a_page_of_photos_does_not_read_the_whole_library_for_each() {
        let path = std::env::temp_dir().join(format!("still-plan-{}.db", std::process::id()));
        let conn = super::db::init_db(path.to_str().unwrap()).unwrap();
        let sql = format!("EXPLAIN QUERY PLAN SELECT {} FROM photos WHERE {} {}", super::PHOTO_COLUMNS, super::VISIBLE, super::TIMELINE);
        let plan: Vec<String> = conn.prepare(&sql).unwrap().query_map([], |r| r.get(3)).unwrap().map(Result::unwrap).collect();
        drop(conn);
        let _ = std::fs::remove_file(&path);
        let stacks: Vec<_> = plan.iter().filter(|step| step.contains(" s ")).collect();
        assert_eq!(stacks.len(), 2, "{plan:#?}");
        assert!(stacks.iter().all(|step| step.contains("photos_stack")), "{plan:#?}");
    }
}

/// Lowercased word tokens, split like FTS5's unicode61 tokenizer.
fn search_tokens(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Every token must prefix-match some word (AND); tokens are alphanumeric, so quoting is safe.
fn fts_match(tokens: &[String], column: Option<&str>) -> String {
    let terms = tokens
        .iter()
        .map(|t| format!("\"{t}\"*"))
        .collect::<Vec<_>>()
        .join(" ");
    match column {
        Some(c) => format!("{c} : ({terms})"),
        None => terms,
    }
}

#[tauri::command(async)]
fn get_photos(
    offset: usize,
    limit: usize,
    query: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<PhotoRecord>, String> {
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    let query_str = query.unwrap_or_default().trim().to_lowercase();
    let tokens = search_tokens(&query_str);
    if query_str.is_empty() {
        return photos_where(
            conn,
            &format!("{VISIBLE} {TIMELINE} LIMIT ?1 OFFSET ?2"),
            rusqlite::params![limit as i64, offset as i64],
        );
    }
    // A punctuation-only query has no words to match.
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    let fts = fts_match(&tokens, None);
    // A query naming a city also matches photos within 50 km of it.
    let center: Option<(f64, f64)> = if query_str.chars().count() > 2 {
        conn.query_row(
            "SELECT lat, lng FROM photos WHERE id IN (SELECT rowid FROM photo_search WHERE photo_search MATCH ?1)
            AND LOWER(city)=?2 AND lat IS NOT NULL AND lng IS NOT NULL LIMIT 1",
            rusqlite::params![format!("city : \"{}\"", tokens.join(" ")), query_str],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
    } else {
        None
    };
    let text = "id IN (SELECT rowid FROM photo_search WHERE photo_search MATCH ?1)";
    let Some((lat, lng)) = center else {
        return photos_where(
            conn,
            &format!("{LIBRARY} AND {text} {TIMELINE} LIMIT ?2 OFFSET ?3"),
            rusqlite::params![fts, limit as i64, offset as i64],
        );
    };
    // Bounding-box prefilter in SQL; the exact radius check runs only on those candidates.
    let dlat = 50.0 / 110.574 + 0.01;
    let cos = lat.to_radians().cos();
    let dlng = if cos > 0.01 { 50.0 / (111.320 * cos) + 0.01 } else { 360.0 };
    let (west, east) = if lng - dlng < -180.0 || lng + dlng > 180.0 {
        (-180.0, 180.0)
    } else {
        (lng - dlng, lng + dlng)
    };
    // A new search (offset 0) computes the full id list once; later pages slice it from memory.
    static GEO: Mutex<Option<(String, Vec<i64>)>> = Mutex::new(None);
    let mut geo = GEO.lock().unwrap();
    if offset == 0 || geo.as_ref().map(|g| &g.0) != Some(&query_str) {
        let mut stmt = conn
            .prepare(&format!("SELECT id, lat, lng, {text} FROM photos WHERE {LIBRARY}
                AND ({text} OR (lat BETWEEN ?2 AND ?3 AND lng BETWEEN ?4 AND ?5)) {TIMELINE}"))
            .map_err(|e| e.to_string())?;
        let all = stmt
            .query_map(
                rusqlite::params![fts, lat - dlat, lat + dlat, west, east],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<f64>>(1)?,
                        r.get::<_, Option<f64>>(2)?,
                        r.get::<_, bool>(3)?,
                    ))
                },
            )
            .map_err(|e| e.to_string())?
            .filter_map(|r| match r {
                Ok((id, Some(a), Some(b), text)) if text || haversine(lat, lng, a, b) < 50.0 => {
                    Some(Ok(id))
                }
                Ok((id, _, _, true)) => Some(Ok(id)),
                Ok(_) => None,
                Err(e) => Some(Err(e.to_string())),
            })
            .collect::<Result<Vec<i64>, String>>()?;
        *geo = Some((query_str.clone(), all));
    }
    let ids: Vec<i64> = geo.as_ref().map_or(&[][..], |g| &g.1[..]).iter().skip(offset).take(limit).copied().collect();
    drop(geo);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    photos_where(conn, &format!("id IN ({list}) {TIMELINE}"), [])
}

#[derive(serde::Deserialize)]
pub struct TimelineCursor {
    pub ts: i64,
    pub id: i64,
}

/// Keyset page in timeline order; `cursor` is the last photo of the previous page.
#[tauri::command(async)]
fn get_photos_after(
    cursor: Option<TimelineCursor>,
    limit: usize,
    state: State<'_, AppState>,
) -> Result<Vec<PhotoRecord>, String> {
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    match cursor {
        // Written so the photos_timeline index seeks to the cursor instead of scanning to it.
        Some(c) => photos_where(
            conn,
            &format!("{VISIBLE} AND COALESCE(taken_at, mtime)<=?1 AND (COALESCE(taken_at, mtime)<?1 OR id<?2) {TIMELINE} LIMIT ?3"),
            rusqlite::params![c.ts, c.id, limit as i64],
        ),
        None => photos_where(
            conn,
            &format!("{VISIBLE} {TIMELINE} LIMIT ?1"),
            [limit as i64],
        ),
    }
}

#[derive(serde::Serialize)]
pub struct TimelineDay {
    pub date_key: String,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub count: i64,
    pub place: Option<String>,
    pub first_ts: i64,
}

#[tauri::command(async)]
fn get_timeline_summary(state: State<'_, AppState>) -> Result<Vec<TimelineDay>, String> {
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    let mut stmt = conn
        .prepare(&format!(
            "WITH v AS (SELECT date(COALESCE(taken_at,mtime),'unixepoch','localtime') k, COALESCE(taken_at,mtime) ts,
                CASE WHEN COALESCE(city,'')<>'' THEN city||COALESCE(', '||NULLIF(country,''),'') END place FROM photos WHERE {VISIBLE}),
            days AS (SELECT k, COUNT(*) n, MAX(ts) first_ts FROM v GROUP BY k),
            places AS (SELECT k, place, ROW_NUMBER() OVER (PARTITION BY k ORDER BY COUNT(*) DESC, place) r
                FROM v WHERE place IS NOT NULL GROUP BY k, place)
            SELECT days.k, days.n, days.first_ts, places.place FROM days LEFT JOIN places ON places.k=days.k AND places.r=1
            WHERE days.k IS NOT NULL ORDER BY days.k DESC"
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut days = Vec::new();
    for row in rows {
        let (key, count, first_ts, place) = row.map_err(|e| e.to_string())?;
        let mut parts = key.split('-').map(|p| p.parse::<u32>().unwrap_or(0));
        let (year, month, day) = (
            parts.next().unwrap_or(0) as i32,
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        );
        days.push(TimelineDay {
            date_key: key,
            year,
            month,
            day,
            count,
            place,
            first_ts,
        });
    }
    Ok(days)
}

#[derive(serde::Serialize)]
pub struct LibraryStats {
    pub photos: i64,
    pub videos: i64,
    pub library_bytes: i64,
    /// On-disk size of the registered folders, excluding their `.data` index directories.
    pub folder_bytes: u64,
    pub cache_bytes: u64,
    pub disk_free_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
}

fn directory_bytes(root: &std::path::Path, skip_index: bool) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() => {
                    if !(skip_index && entry.file_name() == ".data") {
                        stack.push(entry.path())
                    }
                }
                Ok(t) if t.is_file() => {
                    total += entry.metadata().map(|m| m.len()).unwrap_or(0)
                }
                _ => {}
            }
        }
    }
    total
}

#[tauri::command]
async fn get_library_stats(app: tauri::AppHandle) -> Result<LibraryStats, String> {
    // The cache walk touches every thumbnail; reuse a recent total.
    static CACHE_BYTES: Mutex<Option<(std::time::Instant, u64)>> = Mutex::new(None);
    static FOLDER_BYTES: Mutex<Option<(std::time::Instant, Vec<String>, u64)>> = Mutex::new(None);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (photos, videos, library_bytes): (i64, i64, i64) = {
            let guard = state.db_conn.lock().unwrap();
            let conn = guard.as_ref().ok_or("Database not initialized")?;
            conn.query_row(
                &format!("SELECT COUNT(*) FILTER (WHERE {VISIBLE} AND COALESCE(media_type,'photo')<>'video'),
                    COUNT(*) FILTER (WHERE {VISIBLE} AND media_type='video'),
                    COALESCE(SUM(size) FILTER (WHERE available=1 AND excluded=0),0) FROM photos"),
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| e.to_string())?
        };
        let cached = *CACHE_BYTES.lock().unwrap();
        let cache_bytes = match cached {
            Some((at, bytes)) if at.elapsed() < std::time::Duration::from_secs(60) => bytes,
            _ => {
                let bytes = directory_bytes(&state.indexer.cache_dir, false);
                *CACHE_BYTES.lock().unwrap() = Some((std::time::Instant::now(), bytes));
                bytes
            }
        };
        let roots = state.indexer.roots().unwrap_or_default();
        let cached = FOLDER_BYTES.lock().unwrap().clone();
        let folder_bytes = match cached {
            Some((at, r, bytes)) if r == roots && at.elapsed() < std::time::Duration::from_secs(60) => bytes,
            _ => {
                let bytes = roots
                    .iter()
                    .map(|r| directory_bytes(std::path::Path::new(r), true))
                    .sum();
                *FOLDER_BYTES.lock().unwrap() = Some((std::time::Instant::now(), roots, bytes));
                bytes
            }
        };
        let volume = state
            .indexer
            .roots()
            .ok()
            .and_then(|r| r.into_iter().next())
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| state.indexer.cache_dir.clone());
        let disk = media::metadata::volume(&volume);
        Ok(LibraryStats {
            photos,
            videos,
            library_bytes,
            folder_bytes,
            cache_bytes,
            disk_free_bytes: disk.map(|d| d.0),
            disk_total_bytes: disk.map(|d| d.1),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
pub struct PersonSuggestion {
    pub id: i64,
    pub name: String,
    pub photo_count: i64,
}
#[derive(serde::Serialize)]
pub struct PlaceSuggestion {
    pub name: String,
    pub count: i64,
}
#[derive(serde::Serialize)]
pub struct DateSuggestion {
    pub label: String,
    pub year: i32,
    pub month: Option<u32>,
    pub count: i64,
}
#[derive(serde::Serialize)]
pub struct FolderSuggestion {
    pub path: String,
    pub name: String,
    pub count: i64,
}
#[derive(serde::Serialize, Default)]
pub struct SearchSuggestions {
    pub people: Vec<PersonSuggestion>,
    pub places: Vec<PlaceSuggestion>,
    pub dates: Vec<DateSuggestion>,
    pub folders: Vec<FolderSuggestion>,
}

#[tauri::command(async)]
fn search_suggest(query: String, state: State<'_, AppState>) -> Result<SearchSuggestions, String> {
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    let tokens = search_tokens(&query);
    let mut out = SearchSuggestions::default();
    if tokens.is_empty() {
        return Ok(out);
    }
    let e = |e: rusqlite::Error| e.to_string();
    let words = tokens.join(" ");
    let like = words.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    out.people = conn
        .prepare("SELECT p.id, p.name, COUNT(DISTINCT f.photo_id) n FROM people p
            JOIN faces f ON f.person_id=p.id AND f.retired=0
            JOIN photos ph ON ph.id=f.photo_id AND ph.available=1 AND ph.excluded=0
            WHERE p.user_named=1 AND (p.name LIKE ?1 ESCAPE '\\' OR p.name LIKE ?2 ESCAPE '\\')
            GROUP BY p.id ORDER BY n DESC, p.name LIMIT 5")
        .map_err(e)?
        .query_map(rusqlite::params![format!("{like}%"), format!("% {like}%")], |r| {
            Ok(PersonSuggestion { id: r.get(0)?, name: r.get(1)?, photo_count: r.get(2)? })
        })
        .map_err(e)?
        .collect::<rusqlite::Result<_>>()
        .map_err(e)?;
    let candidates_for = |tokens: &[String], column: &str| {
        format!("{LIBRARY} AND id IN (SELECT rowid FROM photo_search WHERE photo_search MATCH '{}')", fts_match(tokens, Some(column)))
    };
    let candidates = |column: &str| candidates_for(&tokens, column);
    out.places = conn
        .prepare(&format!("SELECT city, COUNT(*) n FROM photos WHERE {} AND COALESCE(city,'')<>''
            GROUP BY city ORDER BY n DESC, city LIMIT 5", candidates("city")))
        .map_err(e)?
        .query_map([], |r| Ok(PlaceSuggestion { name: r.get(0)?, count: r.get(1)? }))
        .map_err(e)?
        .collect::<rusqlite::Result<_>>()
        .map_err(e)?;
    out.folders = conn
        .prepare(&format!("SELECT folder_path, COUNT(*) n FROM photos WHERE {} AND folder_path IS NOT NULL
            GROUP BY folder_path ORDER BY n DESC, folder_path LIMIT 5", candidates("folder")))
        .map_err(e)?
        .query_map([], |r| {
            let path: String = r.get(0)?;
            let name = std::path::Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            Ok(FolderSuggestion { path, name, count: r.get(1)? })
        })
        .map_err(e)?
        .collect::<rusqlite::Result<_>>()
        .map_err(e)?;
    // Dates: a month-name prefix (3+ letters) and/or a year (prefix of up to 4 digits).
    let month = tokens.iter().find_map(|t| {
        (t.len() >= 3)
            .then(|| indexing::MONTHS.iter().position(|m| m.starts_with(t.as_str())))
            .flatten()
            .map(|i| i as u32 + 1)
    });
    let year = tokens
        .iter()
        .find(|t| t.len() <= 4 && t.chars().all(|c| c.is_ascii_digit()))
        .cloned();
    if month.is_some() || year.is_some() {
        let ts = "COALESCE(taken_at,mtime),'unixepoch','localtime'";
        // date_words holds "march mar 2024"; it narrows the rows before strftime runs.
        let terms: Vec<String> = month
            .map(|m| indexing::MONTHS[m as usize - 1].to_string())
            .into_iter()
            .chain(year.clone())
            .collect();
        let mut stmt = conn
            .prepare(&format!("SELECT CAST(y AS INTEGER), CAST(m AS INTEGER), COUNT(*) n FROM
                (SELECT strftime('%Y',{ts}) y, {} m FROM photos WHERE {})
                WHERE y LIKE ?1 AND (?2 IS NULL OR CAST(m AS INTEGER)=?2)
                GROUP BY y, m ORDER BY y DESC, m DESC LIMIT 5",
                if month.is_some() { format!("strftime('%m',{ts})") } else { "NULL".into() },
                candidates_for(&terms, "date_words")))
            .map_err(e)?;
        out.dates = stmt
            .query_map(
                rusqlite::params![format!("{}%", year.as_deref().unwrap_or("")), month],
                |r| {
                    let year: i32 = r.get(0)?;
                    let month: Option<u32> = r.get(1)?;
                    let label = match month {
                        Some(m) => {
                            let name = indexing::MONTHS[(m.clamp(1, 12) - 1) as usize];
                            format!("{}{} {year}", name[..1].to_uppercase(), &name[1..])
                        }
                        None => year.to_string(),
                    };
                    Ok(DateSuggestion { label, year, month, count: r.get(2)? })
                },
            )
            .map_err(e)?
            .collect::<rusqlite::Result<_>>()
            .map_err(e)?;
    }
    Ok(out)
}

/// Cache hits bypass both the catalog and the expensive image-generation queue.
#[tauri::command]
async fn get_thumbnail(path: String, handle: tauri::AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let gate = state.thumbnail_gate.clone();
    let cache_dir = state.indexer.cache_dir.join(scanner::THUMB_DIR);
    let source_path = path.clone();
    let (thumbnail, revision) = tauri::async_runtime::spawn_blocking(move || {
        let _span = media::perf::Span::new("thumb");
        let source = std::path::Path::new(&path);
        let cached = scanner::thumbnail_cache_path(source, &cache_dir)
            .ok_or("Preview source unavailable")?;
        if cached.is_file() {
            return Ok::<_, String>((
                scanner::Thumbnail {
                    path: cached.to_string_lossy().into_owned(),
                    thumbhash: None,
                },
                None,
            ));
        }
        media::commands::library_photo(&handle.state::<AppState>(), source)?;
        let _permit = gate.acquire();
        let before = indexing::stat(source)?;
        let thumbnail = scanner::thumbnail(source, &cache_dir)
            .ok_or("Preview unavailable for this file format")?;
        if indexing::stat(source)? != before {
            return Err("Preview source changed while decoding".into());
        }
        Ok((thumbnail, Some(before)))
    })
    .await
    .map_err(|e| e.to_string())??;
    // Reuse the hash computed before encoding. Cache hits retain their lock-free path.
    if let (Some(hash), Some((mtime, size, _))) = (&thumbnail.thumbhash, revision) {
        if let Some(conn) = state.db_conn.lock().unwrap().as_ref() {
            conn.execute(
                "UPDATE photos SET thumbhash=?1 WHERE path=?2 AND fs_mtime_ns=?3 AND size=?4",
                rusqlite::params![hash, source_path, mtime, size],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(thumbnail.path)
}

#[tauri::command]
async fn get_face_thumbnail(
    path: String,
    bbox: String,
    frame_ms: Option<i64>,
    frame_source: Option<String>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let cache = state.indexer.cache_dir.join("face-crops");
    let gate = state.thumbnail_gate.clone();
    tauri::async_runtime::spawn_blocking(move || {
        media::commands::library_photo(&app.state::<AppState>(), std::path::Path::new(&path))?;
        std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let path = if let Some(ms) = frame_ms {
            media::video::source_frame(
                &app.state::<AppState>(),
                std::path::Path::new(&path),
                ms,
                frame_source.as_deref().unwrap_or("animated"),
            )?
            .to_string_lossy()
            .into_owned()
        } else {
            path
        };
        let cached = scanner::face_cache_path(std::path::Path::new(&path), &bbox, &cache);
        if !cached.is_file() {
            let _permit = gate.acquire();
            if !cached.is_file() {
                let mut coords: Vec<f32> =
                    serde_json::from_str(&bbox).map_err(|e| e.to_string())?;
                if coords.len() != 4 || coords.iter().any(|c| !c.is_finite()) {
                    return Err("Invalid face bounds".into());
                }
                let source = std::path::Path::new(&path);
                let heif = matches!(
                    media::decode::sniff(source),
                    media::decode::Kind::Heif
                        | media::decode::Kind::Avif
                        | media::decode::Kind::Raw
                        | media::decode::Kind::Jxl
                );
                let img =
                    media::decode::open_oriented(source, if heif { Some(4096) } else { None })
                        .map_err(|e| e.to_string())?;
                if heif {
                    let metadata = media::metadata::probe(source, false);
                    if let (Some(w), Some(h)) = (metadata.width, metadata.height) {
                        if w > 0 && h > 0 {
                            coords[0] *= img.width() as f32 / w as f32;
                            coords[2] *= img.width() as f32 / w as f32;
                            coords[1] *= img.height() as f32 / h as f32;
                            coords[3] *= img.height() as f32 / h as f32;
                        }
                    }
                }
                let x = coords[0].max(0.0).min(img.width() as f32) as u32;
                let y = coords[1].max(0.0).min(img.height() as f32) as u32;
                let right = coords[2].max(0.0).min(img.width() as f32) as u32;
                let bottom = coords[3].max(0.0).min(img.height() as f32) as u32;
                if right <= x || bottom <= y {
                    return Err("Face bounds outside image".into());
                }
                let cropped = img
                    .crop_imm(x, y, right - x, bottom - y)
                    .thumbnail(150, 150);
                let temporary = media::cache::temporary(&cached);
                cropped
                    .save_with_format(&temporary, image::ImageFormat::Jpeg)
                    .map_err(|e| e.to_string())?;
                std::fs::rename(temporary, &cached).map_err(|e| e.to_string())?;
            }
        }
        Ok(cached.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Rejects paths outside every library root, so the webview cannot rewrite or rename arbitrary files.
fn in_library(state: &AppState, path: &str) -> Result<(), String> {
    let p = paths::canonicalize(path).map_err(|e| e.to_string())?;
    if state.indexer.roots()?.iter().any(|root| p.starts_with(root)) {
        Ok(())
    } else {
        Err("This file is not in the library".into())
    }
}

#[tauri::command]
async fn update_image_metadata(
    path: String,
    new_date: Option<String>,
    new_lat: Option<f64>,
    new_lng: Option<f64>,
    new_description: Option<String>,
    app: tauri::AppHandle,
) -> Result<Option<(String, String)>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _guard = state.indexer.gate.lock().unwrap();
        in_library(&state, &path)?;
        // Validate everything before the file is written, so a bad date cannot leave it changed but unindexed.
        let taken_at = match &new_date {
            Some(date) => {
                let date = if date.len() == 16 { format!("{date}:00") } else { date.clone() };
                let dt = chrono::NaiveDateTime::parse_from_str(&date.replace('T', " "), "%Y-%m-%d %H:%M:%S")
                    .map_err(|e| e.to_string())?;
                Some(scanner::local_timestamp(dt).ok_or("Date does not exist in this time zone")?)
            }
            None => None,
        };
        let p = std::path::Path::new(&path);
        let dir = p.parent().ok_or("Invalid photo path")?;
        let local = indexing::open_folder(dir)?;
        let filename = p
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid filename")?;
        scanner::update_metadata(&path, new_date, new_lat, new_lng, new_description)?;
        let mut resolved_location = None;
        if let Some(taken_at) = taken_at {
            local
                .execute(
                    "UPDATE photos SET taken_at=?1,date_source='photo' WHERE path=?2",
                    rusqlite::params![taken_at, filename],
                )
                .map_err(|e| e.to_string())?;
        }
        if let (Some(lat), Some(lng)) = (new_lat, new_lng) {
            let (city, country) = places::nearest(lat, lng);
            local
                .execute(
                    "UPDATE photos SET lat=?1,lng=?2,city=?3,country=?4 WHERE path=?5",
                    rusqlite::params![lat, lng, city, country, filename],
                )
                .map_err(|e| e.to_string())?;
            resolved_location = Some((city.to_string(), country.to_string()));
        }
        // Preserve the actual filesystem timestamp; changing capture date must never set file mtime.
        // The next reconciliation refreshes the stat/parser state after the metadata writer finishes.
        if let Some(c) = state.db_conn.lock().unwrap().as_mut() {
            state.indexer.project(c, dir)?;
        }
        Ok(resolved_location)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn rename_image(
    old_path: String,
    new_name: String,
    app: tauri::AppHandle,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let _guard = state.indexer.gate.lock().unwrap();
        in_library(&state, &old_path)?;
        let p = std::path::Path::new(&old_path);
        let dir = p.parent().ok_or("Invalid path")?;
        let candidate = std::path::Path::new(&new_name);
        if new_name.trim().is_empty()
            || candidate.components().count() != 1
            || !matches!(
                candidate.components().next(),
                Some(std::path::Component::Normal(_))
            )
        {
            return Err("Enter a filename without directory components".into());
        }
        let mut name = new_name;
        // "Dad v1.5" has a dot but no photo extension; without one the file would leave the library.
        if !scanner::is_supported(std::path::Path::new(&name)) {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                name = format!("{name}.{ext}");
            }
        }
        let new_path = dir.join(&name);
        if new_path.exists() {
            return Err("A file with that name already exists".into());
        }
        let local = indexing::open_folder(dir)?;
        let partner: Option<String> = local.query_row("SELECT q.path FROM photos p LEFT JOIN photos q ON q.id=p.paired_id WHERE p.path=?1", [p.file_name().unwrap().to_string_lossy()], |r|r.get(0)).unwrap_or(None);
        let partner_move = partner.map(|old| -> Result<_, String> {
            let old=paths::inside(dir, &old)?;
            let new=dir.join(format!("{}.{}", new_path.file_stem().unwrap().to_string_lossy(),old.extension().unwrap_or_default().to_string_lossy()));
            Ok((old,new))
        }).transpose()?;
        if partner_move.as_ref().map(|(_,new)|new.exists() || new==&new_path).unwrap_or(false) {return Err("The paired video destination already exists".into());}
        let tx=local.unchecked_transaction().map_err(|e|e.to_string())?;
        std::fs::rename(p, &new_path).map_err(|e| e.to_string())?;
        if let Some((old,new))=&partner_move {
            if let Err(e)=std::fs::rename(old,new) {
                std::fs::rename(&new_path,p).map_err(|rollback|format!("Rename failed: {e}; rollback failed: {rollback}"))?;
                return Err(e.to_string());
            }
        }
        let result=(|| -> Result<(),String> {
            tx.execute("UPDATE photos SET path=?1 WHERE path=?2",rusqlite::params![name,p.file_name().unwrap().to_string_lossy()]).map_err(|e|e.to_string())?;
            if let Some((old,new))=&partner_move {tx.execute("UPDATE photos SET path=?1 WHERE path=?2",rusqlite::params![new.file_name().unwrap().to_string_lossy(),old.file_name().unwrap().to_string_lossy()]).map_err(|e|e.to_string())?;}
            tx.commit().map_err(|e|e.to_string())
        })();
        if let Err(e)=result {
            let first=std::fs::rename(&new_path,p);
            let second=partner_move.as_ref().map(|(old,new)|std::fs::rename(new,old));
            return Err(format!("{e}; rename rollback: {first:?}, {second:?}"));
        }
        if let Some(c) = state.db_conn.lock().unwrap().as_mut() {
            state.indexer.project(c, dir)?;
        }
        paths::text(&new_path)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Removes a photo and its paired partner from the folder index (and disk); the caller wraps it in a transaction.
/// `name` is relative to `dir`.
pub(crate) fn remove_photo(local: &Connection, dir: &std::path::Path, name: &str, delete_from_disk: bool) -> Result<(), String> {
    // Only a partner in the same state goes along: deleting from the Trash never reaches a file outside it.
    let partner:Option<String>=local.query_row("SELECT q.path FROM photos p LEFT JOIN photos q ON q.id=p.paired_id AND q.excluded=p.excluded WHERE p.path=?1",[name],|r|r.get(0)).unwrap_or(None);
    let mut files=vec![name.to_string()];if let Some(partner)=partner{files.push(partner);}
    if delete_from_disk {
        // Stage both files first so a permission error on the second leaves the pair intact.
        let mut staged=Vec::new();
        // Checked before anything moves: the names come from the folder's index, which may not be the user's own.
        let on_disk=files.iter().map(|f|paths::inside(dir,f)).collect::<Result<Vec<_>,_>>()?;
        for file in on_disk.into_iter().filter(|f|f.exists()) {
            let temp=media::cache::temporary(&file);
            if let Err(e)=std::fs::rename(&file,&temp) {
                for (original,temp) in staged.iter().rev(){std::fs::rename(temp,original).map_err(|r|format!("Delete failed: {e}; rollback failed: {r}"))?;}
                return Err(e.to_string());
            }
            staged.push((file,temp));
        }
        for (_,temp) in &staged { std::fs::remove_file(temp).map_err(|e|format!("Could not remove staged file {}: {e}",temp.display()))?; }
    }
    for file in &files {local.execute("UPDATE photos SET available=0,excluded=1 WHERE path=?1",[file]).map_err(|e|e.to_string())?;}
    Ok(())
}

/// Whether `url` is one of Still's own pages: `tauri://localhost`, `http://tauri.localhost` on
/// Windows, or the dev server in development builds.
fn own_page(url: &tauri::Url) -> bool {
    match (url.scheme(), url.host_str()) {
        ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost")) => true,
        ("http", Some("localhost")) => cfg!(debug_assertions) && url.port() == Some(1420),
        _ => url.as_str() == "about:blank",
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    media::guard::install();
    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("gmedia", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(media::protocol::motion(&app, request))
            });
        })
        .plugin(tauri_plugin_opener::init())
        .plugin(
            // The window only ever shows Still itself. A link to a website (or a file dropped on the
            // window) must not replace it with a page that could then talk to the app.
            tauri::plugin::Builder::<_, ()>::new("stay-in-app")
                .on_navigation(|_, url| own_page(url))
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .menu(updates::menu)
        .on_menu_event(|app, event| {
            if event.id() == updates::MENU_ID {
                updates::on_click(app);
            }
        })
        .setup(|app| {
            media::perf::initialize(app.path().app_log_dir()?);
            if let Some(window) = app.get_webview_window("main") {
                window::remember_size(&window);
            }
            let data_dir = app.path().app_data_dir()?;
            let cache_dir = app.path().app_cache_dir()?;
            let indexer = indexing::Indexer::new(data_dir, cache_dir.clone())
                .map_err(std::io::Error::other)?;
            let conn = db::init_db(
                cache_dir
                    .join("catalog.db")
                    .to_str()
                    .ok_or("Invalid cache path")?,
            )?;
            // The asset protocol serves the app cache (tauri.conf.json) plus the library roots.
            for root in indexer.roots().map_err(std::io::Error::other)? {
                app.asset_protocol_scope().allow_directory(root, true)?;
            }
            scanner::prepare_thumbnail_cache(&conn)?;
            indexing::prepare_search(&conn).map_err(std::io::Error::other)?;
            app.manage(AppState {
                db_conn: Mutex::new(Some(conn)),
                indexer,
                face_service: face_worker::Service::default(),
                watchers: Mutex::new(std::collections::HashMap::new()),
                thumbnail_gate: Arc::new(media::cache::Pool::default()),
            });
            let handle = app.handle().clone();
            std::thread::spawn(move || for minute in 0u64.. {
                std::thread::sleep(std::time::Duration::from_secs(60));
                let state = handle.state::<AppState>();
                if minute % (24 * 60) == 0 {
                    media::cache::expire(
                        &state.indexer.cache_dir,
                        &[scanner::THUMB_DIR, "face-crops"],
                        std::time::Duration::from_secs(90 * 24 * 3600),
                    );
                }
                let gb = std::fs::read(state.indexer.data_dir.join("media-settings.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                    .and_then(|v| v["cacheGb"].as_u64())
                    .unwrap_or(2)
                    .clamp(1, 10);
                let _ = media::cache::sweep(&state.indexer.cache_dir, gb * 1024 * 1024 * 1024);
            });
            #[cfg(not(debug_assertions))]
            updates::check(app.handle().clone(), false);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start_scan,
            initialize_indexing,
            get_indexed_folders,
            get_photo_count,
            get_photos,
            get_photos_after,
            get_timeline_summary,
            get_library_stats,
            search_suggest,
            media::perf::perf_log,
            get_thumbnail,
            media::commands::get_display_image,
            media::commands::get_media_details,
            media::commands::get_motion_src,
            media::commands::set_live_effect,
            media::commands::set_key_frame,
            media::commands::get_frame_strip,
            media::commands::get_media_settings,
            media::commands::set_media_settings,
            media::video::render_live_effect,
            media::video::get_anim_preview,
            media::video::export_live,
            get_face_thumbnail,
            update_image_metadata,
            rename_image,
            bulk::get_collection,
            stacks::get_stack,
            stacks::set_stack_cover,
            stacks::unstack,
            duplicates::get_duplicates,
            duplicates::dismiss_duplicates,
            bulk::set_photo_flag,
            bulk::trash_photos,
            bulk::restore_photos,
            bulk::delete_permanently,
            bulk::empty_trash,
            edit::export_photos,
            edit::cancel_export,
            edit::edit_photos,
            people::get_faces_by_person,
            people::get_photo_people,
            people::rename_person,
            people::get_people_cards,
            people::get_review_faces,
            people::batch_review_faces,
            people::merge_people,
            people::set_person_hidden,
            bulk::get_folders,
            people::split_person,
            people::suggest_split,
            quality::get_bursts,
            quality::dismiss_quality,
            people::get_merge_suggestions,
            face_worker::start_face_scan,
            face_worker::cancel_face_scan,
            face_worker::get_face_scan_status
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_stays_on_stills_own_pages() {
        let own = |url: &str| super::own_page(&url.parse().unwrap());
        for url in ["tauri://localhost/", "http://tauri.localhost/index.html", "about:blank"] {
            assert!(own(url), "{url}");
        }
        for url in ["https://leafletjs.com/", "https://www.openstreetmap.org/", "file:///home/me/a.html", "http://localhost/", "http://asset.localhost/a.html", "data:text/html,x"] {
            assert!(!own(url), "{url}");
        }
    }

    #[test]
    fn the_asset_scope_covers_the_preview_folders_only() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let scope = conf["app"]["security"]["assetProtocol"]["scope"].as_array().unwrap();
        for dir in [crate::scanner::THUMB_DIR, "display", "motion", "anim", "face-crops"] {
            assert!(scope.contains(&format!("$APPCACHE/{dir}/**").into()), "{dir}");
        }
        // catalog.db sits next to them.
        assert_eq!(scope.len(), 5);
    }
}
