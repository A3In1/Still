//! Stacks collapse a RAW+JPEG pair, or a burst, into one timeline tile.
//! Grouping is a metadata-only pass over a folder's rows after every scan (and bulk action), so
//! existing libraries get stacks without re-decoding anything. `stack_id` is the cover's portable_id;
//! `stack_role` is 'cover', 'member' (hidden frame) or 'raw' (hidden RAW half of a RAW+JPEG pair).
//! User choices live in `stack_cover` (picked cover) and `stack_off` (1: no burst, 2: no RAW pairing
//! either), which scans never reset.
use crate::{AppState, PhotoRecord};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use tauri::{AppHandle, State};

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Rows that may be stacked. Live Photo halves keep their own pairing and are never stacked.
const ELIGIBLE: &str = "available=1 AND excluded=0 AND media_type='photo' AND pair_role IS NULL";
/// Consecutive burst frames may be at most this far apart. Capture times are whole seconds here.
const BURST_GAP_S: i64 = 1;

#[derive(Default, Clone)]
pub struct Row {
    pub portable_id: String,
    pub path: String,
    pub raw: bool,
    /// JPEG or HEIC: the half of a RAW+JPEG pair that becomes the cover.
    pub jpeg: bool,
    pub time: i64,
    pub camera: Option<String>,
    pub cover: bool,
    pub off: i64,
    /// Dated by the file only. Files copied or unzipped together share a second without being a burst.
    pub undated: bool,
}

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

/// (stack_id, role) per row, aligned with `rows`; None for rows outside any stack.
pub fn group(rows: &[Row]) -> Vec<Option<(String, &'static str)>> {
    let mut out = vec![None; rows.len()];
    let mut stems: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        if r.off < 2 {
            stems.entry(stem(&r.path)).or_default().push(i);
        }
    }
    let mut raw_of = vec![None; rows.len()];
    let mut half = vec![false; rows.len()];
    for v in stems.values() {
        let raws: Vec<usize> = v.iter().copied().filter(|&i| rows[i].raw).collect();
        let jpegs: Vec<usize> = v.iter().copied().filter(|&i| rows[i].jpeg).collect();
        if raws.len() == 1 && jpegs.len() == 1 {
            raw_of[jpegs[0]] = Some(raws[0]);
            half[raws[0]] = true;
        }
    }
    // A RAW+JPEG pair is one frame, represented by its JPEG.
    let mut frames: Vec<usize> = (0..rows.len()).filter(|&i| !half[i]).collect();
    frames.sort_by(|&a, &b| {
        (&rows[a].camera, rows[a].time, &rows[a].path).cmp(&(&rows[b].camera, rows[b].time, &rows[b].path))
    });
    let burstable = |f: usize| {
        rows[f].camera.as_deref().is_some_and(|c| !c.is_empty())
            && rows[f].off == 0
            && !rows[f].undated
            && raw_of[f].is_none_or(|r: usize| rows[r].off == 0)
    };
    let mut stacks: Vec<Vec<usize>> = Vec::new();
    let mut run: Vec<usize> = Vec::new();
    for &f in &frames {
        let ok = burstable(f);
        let joins = ok
            && run
                .last()
                .is_some_and(|&p| rows[p].camera == rows[f].camera && rows[f].time - rows[p].time <= BURST_GAP_S);
        if !joins && !run.is_empty() {
            stacks.push(std::mem::take(&mut run));
        }
        if ok {
            run.push(f);
        } else {
            stacks.push(vec![f]);
        }
    }
    if !run.is_empty() {
        stacks.push(run);
    }
    for frames in stacks {
        let members: Vec<usize> = frames
            .iter()
            .flat_map(|&f| std::iter::once(f).chain(raw_of[f]))
            .collect();
        if members.len() < 2 {
            continue;
        }
        let cover = frames
            .iter()
            .copied()
            .find(|&f| rows[f].cover)
            .unwrap_or(frames[0]);
        for m in members {
            let role = if m == cover {
                "cover"
            } else if half[m] {
                "raw"
            } else {
                "member"
            };
            out[m] = Some((rows[cover].portable_id.clone(), role));
        }
    }
    out
}

/// Recomputes this folder's stacks; only rows whose stack changed are written, so an unchanged
/// folder does not invalidate its projection.
pub fn regroup(conn: &Connection, dir: &Path) -> Result<()> {
    let _span = crate::media::perf::Span::new("stacks");
    type Stored = (i64, Option<String>, Option<String>);
    let mut rows: Vec<(Row, Stored)> = conn
        .prepare(&format!("SELECT id,portable_id,path,COALESCE(media_format,''),COALESCE(taken_at,mtime),camera,stack_cover,stack_off,stack_id,stack_role,COALESCE(date_source='file',0)
            FROM photos WHERE {ELIGIBLE} AND portable_id IS NOT NULL"))
        .map_err(err)?
        .query_map([], |r| {
            let format: String = r.get(3)?;
            Ok((
                Row {
                    portable_id: r.get(1)?,
                    path: r.get(2)?,
                    raw: format == "Raw",
                    jpeg: format == "Jpeg" || format == "Heif",
                    time: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    camera: r.get(5)?,
                    cover: r.get(6)?,
                    off: r.get(7)?,
                    undated: r.get(10)?,
                },
                (r.get(0)?, r.get(8)?, r.get(9)?),
            ))
        })
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err)?;
    // The camera model is only read (from the file's EXIF) for photos taken within a second of
    // another stem, so a library without bursts costs no file reads; '' records "no model".
    let mut times: Vec<(i64, String)> = rows.iter().filter(|(r, _)| !r.undated).map(|(r, _)| (r.time, stem(&r.path))).collect();
    times.sort();
    times.dedup_by(|a, b| a.1 == b.1);
    let mut near = HashSet::new();
    for w in times.windows(2) {
        if w[1].0 - w[0].0 <= BURST_GAP_S && w[0].1 != w[1].1 {
            near.insert(w[0].1.clone());
            near.insert(w[1].1.clone());
        }
    }
    let mut cameras = Vec::new();
    for (row, stored) in rows.iter_mut() {
        if row.camera.is_none() && near.contains(&stem(&row.path)) {
            let details = crate::paths::inside(dir, &row.path).map(|p| crate::media::metadata::details(&p, false)).unwrap_or_default();
            let model = details["model"].as_str().unwrap_or("").trim().to_string();
            cameras.push((stored.0, model.clone()));
            row.camera = Some(model);
        }
    }
    let plain: Vec<Row> = rows.iter().map(|(r, _)| r.clone()).collect();
    let groups = group(&plain);
    let tx = conn.unchecked_transaction().map_err(err)?;
    tx.execute(
        &format!("UPDATE photos SET stack_id=NULL,stack_role=NULL WHERE stack_id IS NOT NULL AND NOT ({ELIGIBLE})"),
        [],
    )
    .map_err(err)?;
    for (id, model) in cameras {
        tx.execute("UPDATE photos SET camera=?1 WHERE id=?2", params![model, id])
            .map_err(err)?;
    }
    for ((_, (id, old_id, old_role)), new) in rows.iter().zip(groups) {
        let (new_id, new_role) = match new {
            Some((s, r)) => (Some(s), Some(r.to_string())),
            None => (None, None),
        };
        if (&new_id, &new_role) != (old_id, old_role) {
            tx.execute(
                "UPDATE photos SET stack_id=?1,stack_role=?2 WHERE id=?3",
                params![new_id, new_role, id],
            )
            .map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}

/// A stack cover stands for its whole stack in bulk actions: its hidden members follow it.
pub fn with_members(conn: &Connection, names: &[String]) -> Result<Vec<String>> {
    let mut seen: HashSet<String> = names.iter().cloned().collect();
    let mut out = names.to_vec();
    let mut stmt = conn
        .prepare("SELECT m.path FROM photos c JOIN photos m ON m.stack_id=c.stack_id AND m.id<>c.id
            WHERE c.path=?1 AND c.stack_role='cover' AND m.excluded=c.excluded")
        .map_err(err)?;
    for name in names {
        for path in stmt.query_map([name], |r| r.get::<_, String>(0)).map_err(err)? {
            let path = path.map_err(err)?;
            if seen.insert(path.clone()) {
                out.push(path);
            }
        }
    }
    Ok(out)
}

/// Every member of the stack `id` belongs to, oldest first, for the viewer's stack strip.
#[tauri::command(async)]
pub fn get_stack(id: i64, state: State<'_, AppState>) -> Result<Vec<PhotoRecord>> {
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    let key: Option<(String, String)> = conn
        .query_row(
            "SELECT folder_path,stack_id FROM photos WHERE id=?1 AND stack_id IS NOT NULL",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(err)?;
    let Some((folder, stack)) = key else {
        return Ok(Vec::new());
    };
    crate::photos_where(
        conn,
        "folder_path=?1 AND stack_id=?2 AND available=1 AND excluded=0 ORDER BY COALESCE(taken_at,mtime),path",
        params![folder, stack],
    )
}

/// Makes `id` its stack's cover; the choice survives rescans.
#[tauri::command]
pub async fn set_stack_cover(id: i64, app: AppHandle) -> Result<()> {
    crate::bulk::run(app, vec![id], |local, _, names| {
        local
            .execute(
                "UPDATE photos SET stack_cover=(path=?1) WHERE stack_id=(SELECT stack_id FROM photos WHERE path=?1)",
                [&names[0]],
            )
            .map_err(err)?;
        Ok(Vec::new())
    })
    .await
    .map(|_| ())
}

/// Splits the stack `id` belongs to. A burst splits into frames (RAW+JPEG pairs stay paired);
/// a lone RAW+JPEG pair splits into its two files.
#[tauri::command]
pub async fn unstack(id: i64, app: AppHandle) -> Result<()> {
    crate::bulk::run(app, vec![id], |local, _, names| {
        local
            .execute(
                "WITH s AS (SELECT stack_id FROM photos WHERE path=?1)
                UPDATE photos SET stack_off=CASE WHEN (SELECT COUNT(*) FROM photos q WHERE q.stack_id=(SELECT stack_id FROM s) AND q.stack_role<>'raw')>1 THEN 1 ELSE 2 END
                WHERE stack_id=(SELECT stack_id FROM s)",
                [&names[0]],
            )
            .map_err(err)?;
        Ok(Vec::new())
    })
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str, format: &str, time: i64, camera: &str) -> Row {
        Row {
            portable_id: path.into(),
            path: path.into(),
            raw: format == "Raw",
            jpeg: format == "Jpeg" || format == "Heif",
            time,
            camera: Some(camera.into()),
            ..Default::default()
        }
    }
    fn roles(rows: &[Row]) -> Vec<Option<(String, &'static str)>> {
        group(rows)
    }
    fn of(stack: &str, role: &'static str) -> Option<(String, &'static str)> {
        Some((stack.into(), role))
    }

    #[test]
    fn raw_jpeg_pairs_by_stem() {
        let rows = [
            row("IMG_1.JPG", "Jpeg", 10, ""),
            row("img_1.cr2", "Raw", 10, ""),
            row("IMG_2.HEIC", "Heif", 50, ""),
            // Two JPEG-ish files share a stem with one RAW: ambiguous, not paired.
            row("IMG_3.JPG", "Jpeg", 90, ""),
            row("IMG_3.HEIC", "Heif", 90, ""),
            row("IMG_3.NEF", "Raw", 90, ""),
        ];
        assert_eq!(
            roles(&rows),
            vec![of("IMG_1.JPG", "cover"), of("IMG_1.JPG", "raw"), None, None, None, None]
        );
        // Unstacked with stack_off=2: no pairing at all.
        let mut off = rows.clone();
        off[0].off = 2;
        off[1].off = 2;
        assert_eq!(roles(&off[..2]), vec![None, None]);
    }

    #[test]
    fn bursts_by_time_and_camera() {
        let rows = [
            row("A1.JPG", "Jpeg", 100, "X100"),
            row("A2.JPG", "Jpeg", 101, "X100"),
            row("A3.JPG", "Jpeg", 102, "X100"), // chain: each gap ≤ 1 s
            row("A4.JPG", "Jpeg", 104, "X100"), // 2 s gap: separate, single
            row("B1.JPG", "Jpeg", 101, "Pixel"), // other camera, alone
            row("C1.JPG", "Jpeg", 200, ""),      // no camera: never a burst
            row("C2.JPG", "Jpeg", 200, ""),
        ];
        let g = roles(&rows);
        assert_eq!(g[0], of("A1.JPG", "cover"));
        assert_eq!(g[1], of("A1.JPG", "member"));
        assert_eq!(g[2], of("A1.JPG", "member"));
        assert_eq!(&g[3..], &[None, None, None, None]);
        // A user-picked cover wins; Unstack (stack_off=1) removes frames from bursts.
        let mut picked = rows.clone();
        picked[1].cover = true;
        assert_eq!(roles(&picked)[0], of("A2.JPG", "member"));
        assert_eq!(roles(&picked)[1], of("A2.JPG", "cover"));
        let mut off = rows.clone();
        for r in &mut off[..3] {
            r.off = 1;
        }
        assert!(roles(&off).iter().all(Option::is_none));
        // Files unzipped in the same second are no burst.
        let mut undated = rows.clone();
        for r in &mut undated {
            r.undated = true;
        }
        assert!(roles(&undated).iter().all(Option::is_none));
    }

    #[test]
    fn burst_of_raw_pairs_counts_each_pair_once() {
        let rows = [
            row("D1.JPG", "Jpeg", 300, "R5"),
            row("D1.CR3", "Raw", 300, "R5"),
            row("D2.JPG", "Jpeg", 301, "R5"),
            row("D2.CR3", "Raw", 301, "R5"),
            row("D3.CR3", "Raw", 302, "R5"), // lone RAW is its own frame
        ];
        assert_eq!(
            roles(&rows),
            vec![
                of("D1.JPG", "cover"),
                of("D1.JPG", "raw"),
                of("D1.JPG", "member"),
                of("D1.JPG", "raw"),
                of("D1.JPG", "member"),
            ]
        );
        // stack_off=1 on the frames keeps the RAW+JPEG pairs but drops the burst.
        let mut off = rows.clone();
        for r in &mut off {
            r.off = 1;
        }
        let g = roles(&off);
        assert_eq!(g[0], of("D1.JPG", "cover"));
        assert_eq!(g[1], of("D1.JPG", "raw"));
        assert_eq!(g[2], of("D2.JPG", "cover"));
        assert_eq!(g[4], None);
    }
}
