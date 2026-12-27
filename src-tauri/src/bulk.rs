//! Bulk per-photo actions: Favorite, Archive and Still's own 30-day Trash.
//! Flags are written to each folder's `.data/library.db` and reach the catalog through projection.
//! A trashed file moves to `<folder>/.data/trash/`; its row keeps living with `excluded=2`, `path`
//! pointing at the trash copy and `original_path` at where it came from. The scanner never enters
//! `.data` and only marks `excluded=0` rows missing, so trashed rows are left alone.
use crate::{
    indexing,
    paths::{inside, TRASH_DIR},
    AppState, PhotoRecord,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{collections::BTreeMap, path::Path};
use tauri::{AppHandle, Emitter, Manager};

const TRASH_DAYS: i64 = 30;

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
/// Items trashed before this are purged.
fn purge_cutoff(now: i64) -> i64 {
    now - TRASH_DAYS * 86_400
}

#[derive(serde::Serialize)]
pub struct FolderCard {
    pub path: String,
    pub name: String,
    /// Photos here and in every subfolder.
    pub count: i64,
    pub latest: i64,
    /// Newest photo here or below, for the card's picture.
    pub cover: Option<PhotoRecord>,
}

/// The folders directly inside `parent` (or the library folders themselves when `parent` is None),
/// newest first, each counting everything below it.
#[tauri::command(async)]
pub fn get_folders(parent: Option<String>, state: tauri::State<'_, AppState>) -> Result<Vec<FolderCard>> {
    let roots = state.indexer.roots()?;
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    // Per folder on disk: count, newest date and that newest photo's id.
    let rows: Vec<(String, i64, i64, i64)> = conn
        .prepare(&format!(
            "SELECT folder_path,COUNT(*),MAX(d),(SELECT id FROM photos p2 WHERE p2.folder_path=x.folder_path AND {lib} ORDER BY COALESCE(taken_at,mtime) DESC LIMIT 1)
             FROM (SELECT folder_path,COALESCE(taken_at,mtime) d FROM photos WHERE {lib} AND folder_path IS NOT NULL) x GROUP BY folder_path",
            lib = crate::LIBRARY
        ))
        .map_err(err)?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err)?;
    let child_of = |folder: &str| -> Option<String> {
        match &parent {
            None => roots.iter().find(|r| folder == r.as_str() || folder.starts_with(&format!("{r}/"))).cloned(),
            Some(p) => {
                let rest = folder.strip_prefix(&format!("{p}/"))?;
                Some(format!("{p}/{}", rest.split('/').next()?))
            }
        }
    };
    let mut cards: BTreeMap<String, (i64, i64, i64)> = BTreeMap::new();
    for (folder, count, latest, cover) in rows {
        let Some(child) = child_of(&folder) else { continue };
        let e = cards.entry(child).or_insert((0, i64::MIN, cover));
        e.0 += count;
        if latest > e.1 {
            e.1 = latest;
            e.2 = cover;
        }
    }
    let ids = cards.values().map(|c| c.2.to_string()).collect::<Vec<_>>().join(",");
    let mut covers: std::collections::HashMap<i64, PhotoRecord> = if ids.is_empty() {
        Default::default()
    } else {
        crate::photos_where(conn, &format!("id IN ({ids})"), [])?.into_iter().map(|p| (p.id as i64, p)).collect()
    };
    let mut out: Vec<FolderCard> = cards
        .into_iter()
        .map(|(path, (count, latest, cover))| FolderCard {
            name: path.rsplit('/').next().unwrap_or(&path).to_string(),
            path,
            count,
            latest,
            cover: covers.remove(&cover),
        })
        .collect();
    out.sort_by(|a, b| b.latest.cmp(&a.latest));
    Ok(out)
}

#[tauri::command(async)]
pub fn get_collection(
    view: String,
    offset: usize,
    limit: usize,
    person_id: Option<i64>,
    folder: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<PhotoRecord>> {
    let filter = match view.as_str() {
        // A folder and everything below it.
        "folder" => format!(
            "{} AND (folder_path=?3 OR substr(folder_path,1,length(?3)+1)=?3||'/') {}",
            crate::LIBRARY,
            crate::TIMELINE
        ),
        // Archived photos stay in People, like search.
        "person" => format!(
            "{} AND id IN (SELECT photo_id FROM faces WHERE person_id=?3 AND retired=0) {}",
            crate::LIBRARY,
            crate::TIMELINE
        ),
        "favorites" => format!("{} AND favorite=1 {}", crate::LIBRARY, crate::TIMELINE),
        "archive" => format!("{} AND archived=1 {}", crate::LIBRARY, crate::TIMELINE),
        "blurry" => {
            let guard = state.db_conn.lock().unwrap();
            crate::quality::prepare(guard.as_ref().ok_or("Database not initialized")?)?;
            format!("{} AND {} {}", crate::LIBRARY, crate::quality::flagged_sql(), crate::TIMELINE)
        }
        "trash" => format!("available=1 AND excluded=2 AND COALESCE(pair_role,'')<>'motion' {}", crate::TIMELINE),
        _ => return Err(format!("Unknown view {view}")),
    };
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    let filter = format!("{filter} LIMIT ?1 OFFSET ?2");
    match (view.as_str(), person_id, folder) {
        ("person", Some(person), _) => crate::photos_where(conn, &filter, params![limit as i64, offset as i64, person]),
        ("folder", _, Some(folder)) => crate::photos_where(conn, &filter, params![limit as i64, offset as i64, folder]),
        ("person", ..) => Err("Missing person".into()),
        ("folder", ..) => Err("Missing folder".into()),
        _ => crate::photos_where(conn, &filter, params![limit as i64, offset as i64]),
    }
}

/// Runs `op` once per folder (it gets names relative to the folder and opens its own
/// transaction), projects that folder, and returns the catalog ids of the names `op` returns.
fn each_folder(
    app: &AppHandle,
    ids: &[i64],
    op: impl Fn(&Connection, &Path, &[String]) -> Result<Vec<String>>,
) -> Result<Vec<i64>> {
    let state = app.state::<AppState>();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    {
        let guard = state.db_conn.lock().unwrap();
        let c = guard.as_ref().ok_or("Database not initialized")?;
        let mut stmt = c
            .prepare("SELECT folder_path,substr(path,length(rtrim(folder_path,'/'))+2) FROM photos WHERE id=?1 AND folder_path IS NOT NULL")
            .map_err(err)?;
        for id in ids {
            if let Some((folder, name)) = stmt
                .query_row([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .optional()
                .map_err(err)?
            {
                groups.entry(folder).or_default().push(name);
            }
        }
    }
    let _gate = state.indexer.gate.lock().unwrap();
    let mut out = Vec::new();
    let mut first_error = None;
    for (folder, names) in groups {
        let dir = Path::new(&folder);
        let result = (|| -> Result<()> {
            let local = indexing::open_folder(dir)?;
            let names = crate::stacks::with_members(&local, &names)?;
            // Projected below even after an error, as `delete` keeps what it finished.
            let touched = op(&local, dir, &names);
            // Trash/restore change which rows may stack; user stack choices take effect here too.
            crate::stacks::regroup(&local, dir)?;
            drop(local);
            let mut guard = state.db_conn.lock().unwrap();
            let c = guard.as_mut().ok_or("Database not initialized")?;
            state.indexer.project(c, dir)?;
            for name in touched? {
                let id: Option<i64> = c
                    .query_row(
                        "SELECT id FROM photos WHERE path=rtrim(?1,'/')||'/'||?2 AND available=1",
                        params![folder, name],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(err)?;
                out.extend(id);
            }
            Ok(())
        })();
        if let Err(e) = result {
            first_error.get_or_insert(format!("{folder}: {e}"));
        }
    }
    let _ = app.emit("index_updated", serde_json::json!({}));
    first_error.map_or(Ok(out), Err)
}

pub(crate) async fn run(
    app: AppHandle,
    ids: Vec<i64>,
    op: impl Fn(&Connection, &Path, &[String]) -> Result<Vec<String>> + Send + 'static,
) -> Result<Vec<i64>> {
    tauri::async_runtime::spawn_blocking(move || each_folder(&app, &ids, op))
        .await
        .map_err(err)?
}

/// Sets `flag` ("favorite" or "archived") on the photos and their Live Photo partners.
#[tauri::command]
pub async fn set_photo_flag(
    ids: Vec<i64>,
    flag: String,
    value: bool,
    app: AppHandle,
) -> Result<Vec<i64>> {
    let column = match flag.as_str() {
        "favorite" => "favorite",
        "archived" => "archived",
        _ => return Err(format!("Unknown flag {flag}")),
    };
    run(app, ids, move |local, _, names| {
        let tx = local.unchecked_transaction().map_err(err)?;
        for name in names {
            tx.execute(
                &format!("UPDATE photos SET {column}=?1 WHERE {column}<>?1 AND (path=?2 OR id=(SELECT paired_id FROM photos WHERE path=?2))"),
                params![value, name],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(names.to_vec())
    })
    .await
}

/// Moves photos (and partners) into the folder's trash. Returns their new catalog ids, for Undo.
#[tauri::command]
pub async fn trash_photos(ids: Vec<i64>, app: AppHandle) -> Result<Vec<i64>> {
    run(app, ids, |local, dir, names| trash(local, dir, names, now())).await
}

#[tauri::command]
pub async fn restore_photos(ids: Vec<i64>, app: AppHandle) -> Result<Vec<i64>> {
    run(app, ids, restore).await
}

/// Really deletes trashed photos from disk. Only rows already in the Trash are touched.
#[tauri::command]
pub async fn delete_permanently(ids: Vec<i64>, app: AppHandle) -> Result<Vec<i64>> {
    run(app, ids, delete).await
}

#[tauri::command]
pub async fn empty_trash(app: AppHandle) -> Result<Vec<i64>> {
    let ids = trashed_ids(&app, None)?;
    run(app, ids, delete).await
}

/// Startup purge of items trashed more than 30 days ago.
pub fn purge_expired(app: &AppHandle) {
    match trashed_ids(app, Some(purge_cutoff(now()))) {
        Ok(ids) if !ids.is_empty() => {
            let _ = each_folder(app, &ids, delete);
        }
        _ => {}
    }
}

fn trashed_ids(app: &AppHandle, before: Option<i64>) -> Result<Vec<i64>> {
    let state = app.state::<AppState>();
    let guard = state.db_conn.lock().unwrap();
    let c = guard.as_ref().ok_or("Database not initialized")?;
    let ids = c
        .prepare("SELECT id FROM photos WHERE available=1 AND excluded=2 AND (?1 IS NULL OR trashed_at<?1)")
        .map_err(err)?
        .query_map([before], |r| r.get(0))
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err);
    ids
}

/// Undoes completed renames when a later step fails, so files and rows never disagree.
fn with_rollback(
    local: &Connection,
    body: impl FnOnce(&Connection, &mut Vec<(std::path::PathBuf, std::path::PathBuf)>) -> Result<Vec<String>>,
) -> Result<Vec<String>> {
    let mut moved = Vec::new();
    let tx = local.unchecked_transaction().map_err(err)?;
    let result = body(&tx, &mut moved).and_then(|names| tx.commit().map(|_| names).map_err(err));
    if result.is_err() {
        for (from, to) in moved.iter().rev() {
            let _ = std::fs::rename(to, from);
        }
    }
    result
}

/// A file someone deleted outside Still is skipped, so it never holds up the rest of the selection.
/// The next scan drops its row. An error only if that was all there was to move.
fn moved_or_gone(out: Vec<String>, gone: Option<String>) -> Result<Vec<String>> {
    match gone {
        Some(file) if out.is_empty() => Err(format!("{file} is no longer there")),
        _ => Ok(out),
    }
}

fn trash(local: &Connection, dir: &Path, names: &[String], at: i64) -> Result<Vec<String>> {
    std::fs::create_dir_all(dir.join(TRASH_DIR)).map_err(err)?;
    with_rollback(local, |tx, moved| {
        let mut out = Vec::new();
        let mut gone = None;
        for name in names {
            let Some((id, partner)) = tx
                .query_row(
                    "SELECT p.id,q.path FROM photos p LEFT JOIN photos q ON q.id=p.paired_id AND q.excluded=0 WHERE p.path=?1 AND p.excluded=0",
                    [name],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
                )
                .optional()
                .map_err(err)?
            else {
                continue;
            };
            // Row ids are never reused, so "<id>-<name>" cannot clash; both halves share the prefix.
            for file in std::iter::once(name.clone()).chain(partner) {
                let dest = format!("{TRASH_DIR}/{id}-{file}");
                let (from, to) = (inside(dir, &file)?, inside(dir, &dest)?);
                if !from.exists() {
                    gone.get_or_insert(file);
                    continue;
                }
                if to.exists() {
                    return Err(format!("{} is already in the Trash", to.display()));
                }
                std::fs::rename(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
                moved.push((from, to));
                tx.execute(
                    "UPDATE photos SET path=?1,original_path=?2,trashed_at=?3,excluded=2 WHERE path=?2",
                    params![dest, file, at],
                )
                .map_err(err)?;
                if file == *name {
                    out.push(dest);
                }
            }
        }
        moved_or_gone(out, gone)
    })
}

/// "IMG.HEIC" → "IMG (2).HEIC" for n=2; n=0 keeps the name.
pub(crate) fn numbered_name(name: &str, n: usize) -> String {
    if n == 0 {
        return name.to_string();
    }
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    match p.extension() {
        Some(ext) => format!("{stem} ({n}).{}", ext.to_string_lossy()),
        None => format!("{stem} ({n})"),
    }
}

fn restore(local: &Connection, dir: &Path, names: &[String]) -> Result<Vec<String>> {
    with_rollback(local, |tx, moved| {
        let mut out = Vec::new();
        let mut gone = None;
        for name in names {
            let Some((original, partner, partner_original)) = tx
                .query_row(
                    "SELECT p.original_path,q.path,q.original_path FROM photos p LEFT JOIN photos q ON q.id=p.paired_id AND q.excluded=2
                    WHERE p.path=?1 AND p.excluded=2 AND p.original_path IS NOT NULL",
                    [name],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
                )
                .optional()
                .map_err(err)?
            else {
                continue;
            };
            let mut files = vec![(name.clone(), original)];
            if let (Some(p), Some(o)) = (partner, partner_original) {
                files.push((p, o));
            }
            // Both Live Photo halves get the same suffix so they keep a shared stem.
            let free = |target: &str| {
                !dir.join(target).exists()
                    && !tx
                        .query_row("SELECT EXISTS(SELECT 1 FROM photos WHERE path=?1)", [target], |r| r.get::<_, bool>(0))
                        .unwrap_or(true)
            };
            let n = (0..10_000)
                .find(|n| files.iter().all(|(_, o)| free(&numbered_name(o, *n))))
                .ok_or("No free name to restore to")?;
            for (i, (current, original)) in files.iter().enumerate() {
                let target = numbered_name(original, n);
                let (from, to) = (inside(dir, current)?, inside(dir, &target)?);
                if !from.exists() {
                    gone.get_or_insert(original.clone());
                    continue;
                }
                std::fs::rename(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
                moved.push((from, to));
                tx.execute(
                    "UPDATE photos SET path=?1,original_path=NULL,trashed_at=NULL,excluded=0 WHERE path=?2",
                    params![target, current],
                )
                .map_err(err)?;
                if i == 0 {
                    out.push(target);
                }
            }
        }
        moved_or_gone(out, gone)
    })
}

fn delete(local: &Connection, dir: &Path, names: &[String]) -> Result<Vec<String>> {
    let mut first_error = None;
    for name in names {
        // One transaction each: a file can't come back, so its row must go with it whatever happens next.
        let result = (|| -> Result<()> {
            let tx = local.unchecked_transaction().map_err(err)?;
            let trashed: bool = tx
                .query_row("SELECT EXISTS(SELECT 1 FROM photos WHERE path=?1 AND excluded=2)", [name], |r| r.get(0))
                .map_err(err)?;
            if trashed {
                crate::remove_photo(&tx, dir, name, true)?;
            }
            tx.commit().map_err(err)
        })();
        if let Err(e) = result {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(Vec::new()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_names_and_cutoff() {
        assert_eq!(numbered_name("IMG_1.HEIC", 0), "IMG_1.HEIC");
        assert_eq!(numbered_name("IMG_1.HEIC", 2), "IMG_1 (2).HEIC");
        assert_eq!(numbered_name("notes", 1), "notes (1)");
        assert_eq!(purge_cutoff(31 * 86_400), 86_400);
    }

    /// Trash a Live Photo pair, occupy its old name, restore: both halves come back as "(1)".
    #[test]
    fn trash_and_restore_pair() {
        let dir = std::env::temp_dir().join(format!("still-trash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let local = indexing::open_folder(&dir).unwrap();
        for f in ["IMG.HEIC", "IMG.MOV"] {
            std::fs::write(dir.join(f), f).unwrap();
            local
                .execute("INSERT INTO photos(path,portable_id) VALUES(?1,lower(hex(randomblob(16))))", [f])
                .unwrap();
        }
        local
            .execute_batch("UPDATE photos SET paired_id=(SELECT id FROM photos WHERE path='IMG.MOV') WHERE path='IMG.HEIC';
                UPDATE photos SET paired_id=(SELECT id FROM photos WHERE path='IMG.HEIC') WHERE path='IMG.MOV';")
            .unwrap();
        let moved = trash(&local, &dir, &["IMG.HEIC".into()], 1).unwrap();
        assert_eq!(moved.len(), 1);
        assert!(!dir.join("IMG.HEIC").exists() && !dir.join("IMG.MOV").exists());
        let trashed: i64 = local
            .query_row("SELECT COUNT(*) FROM photos WHERE excluded=2 AND trashed_at=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(trashed, 2);
        std::fs::write(dir.join("IMG.HEIC"), "new").unwrap();
        let restored = restore(&local, &dir, &moved).unwrap();
        assert_eq!(restored, vec!["IMG (1).HEIC".to_string()]);
        assert!(dir.join("IMG (1).HEIC").exists() && dir.join("IMG (1).MOV").exists());
        assert_eq!(std::fs::read_to_string(dir.join("IMG.HEIC")).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A photo deleted outside Still must not keep the rest of the selection from moving.
    #[test]
    fn a_missing_file_does_not_hold_up_the_others() {
        let dir = std::env::temp_dir().join(format!("still-missing-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let local = indexing::open_folder(&dir).unwrap();
        for f in ["gone.jpg", "a.jpg", "b.jpg"] {
            std::fs::write(dir.join(f), f).unwrap();
            local
                .execute("INSERT INTO photos(path,portable_id) VALUES(?1,lower(hex(randomblob(16))))", [f])
                .unwrap();
        }
        std::fs::remove_file(dir.join("gone.jpg")).unwrap();
        let names = ["gone.jpg".to_string(), "a.jpg".into(), "b.jpg".into()];
        let moved = trash(&local, &dir, &names, 1).unwrap();
        assert_eq!(moved.len(), 2);
        assert!(!dir.join("a.jpg").exists() && !dir.join("b.jpg").exists());
        assert!(trash(&local, &dir, &names[..1], 1).unwrap_err().contains("gone.jpg"));
        std::fs::remove_file(dir.join(&moved[0])).unwrap();
        assert_eq!(restore(&local, &dir, &moved).unwrap(), ["b.jpg"]);
        assert!(dir.join("b.jpg").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder's `.data/library.db` can come from anyone (a USB stick, a zip, a shared drive). Rows
    /// in it that point outside the folder must never reach a file operation.
    #[test]
    fn index_rows_cannot_reach_files_outside_the_folder() {
        let base = std::env::temp_dir().join(format!("still-escape-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("photos");
        std::fs::create_dir_all(&dir).unwrap();
        let secret = base.join("secret.txt");
        std::fs::write(&secret, "keep me").unwrap();
        let absolute = crate::paths::text(&secret).unwrap();
        let local = indexing::open_folder(&dir).unwrap();
        for path in ["../secret.txt", ".data/trash/../../../secret.txt", absolute.as_str()] {
            local.execute("DELETE FROM photos", []).unwrap();
            local
                .execute("INSERT INTO photos(path,portable_id,excluded,trashed_at,original_path) VALUES(?1,'x',2,1,'back.jpg')", [path])
                .unwrap();
            assert!(delete(&local, &dir, &[path.into()]).is_err(), "delete {path}");
            assert!(restore(&local, &dir, &[path.into()]).is_err(), "restore from {path}");
            local.execute("UPDATE photos SET excluded=0", []).unwrap();
            assert!(trash(&local, &dir, &[path.into()], 1).is_err(), "trash {path}");
            assert_eq!(std::fs::read_to_string(&secret).unwrap(), "keep me", "{path}");
        }
        // Restoring to a place outside the folder is refused too, and the trashed file stays put.
        std::fs::create_dir_all(dir.join(TRASH_DIR)).unwrap();
        std::fs::write(dir.join(TRASH_DIR).join("1-a.jpg"), "photo").unwrap();
        local.execute("DELETE FROM photos", []).unwrap();
        local
            .execute("INSERT INTO photos(path,portable_id,excluded,trashed_at,original_path) VALUES('.data/trash/1-a.jpg','x',2,1,'../planted.jpg')", [])
            .unwrap();
        assert!(restore(&local, &dir, &[".data/trash/1-a.jpg".into()]).is_err());
        assert!(!base.join("planted.jpg").exists() && dir.join(TRASH_DIR).join("1-a.jpg").exists());
        // A row naming an outside file as its Live Photo partner takes nothing with it.
        local.execute("DELETE FROM photos", []).unwrap();
        local
            .execute_batch("INSERT INTO photos(id,path,portable_id,excluded,trashed_at,paired_id) VALUES(101,'.data/trash/1-a.jpg','x',2,1,102),(102,'../secret.txt','y',2,1,101)")
            .unwrap();
        assert!(delete(&local, &dir, &[".data/trash/1-a.jpg".into()]).is_err());
        assert!(secret.exists());
        // Nor does deleting a trashed photo take a partner that is still in the library.
        std::fs::write(dir.join("clip.mov"), "video").unwrap();
        local.execute("UPDATE photos SET path='clip.mov',excluded=0 WHERE id=102", []).unwrap();
        delete(&local, &dir, &[".data/trash/1-a.jpg".into()]).unwrap();
        assert!(!dir.join(TRASH_DIR).join("1-a.jpg").exists() && dir.join("clip.mov").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
