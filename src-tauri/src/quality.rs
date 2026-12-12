//! Photo quality for Clean up: sharpness and brightness, measured on the grid thumbnail (like
//! dHash, catalog-only and filled in by the background preview pass, warm.rs).
//! Sharpness is the variance of the Laplacian on a fixed-size grey copy, so scores compare across
//! photos; it ranks frames of one burst well, but is only a hint across different scenes.
use crate::{scanner, AppState, PhotoRecord};
use image::DynamicImage;
use rayon::prelude::*;
use rusqlite::params;
use std::path::Path;
use tauri::{AppHandle, Manager};

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Edge measured on: big enough to see focus, small enough to be cheap and comparable.
const EDGE: u32 = 320;
/// Below this a photo counts as blurry. On the user's library (2026-12-02, 1,151 photos) the median
/// was 456 and 1% scored under 42; 60 flags 18 photos (1.6%). Smooth, low-detail scenes also score
/// low, so the list is a suggestion the user reviews, never an automatic delete.
pub const BLURRY: f64 = 60.0;
/// Mean brightness (0–255) below / above which a photo counts as too dark / blown out.
pub const DARK: f64 = 22.0;
pub const BRIGHT: f64 = 240.0;

/// (sharpness, brightness) of an image.
pub fn measure(img: &DynamicImage) -> (f64, f64) {
    let g = img.resize(EDGE, EDGE, image::imageops::FilterType::Triangle).to_luma8();
    let (w, h) = g.dimensions();
    let px = |x: u32, y: u32| g.get_pixel(x, y)[0] as f64;
    let brightness = g.pixels().map(|p| p[0] as f64).sum::<f64>() / (w * h).max(1) as f64;
    if w < 3 || h < 3 {
        return (0.0, brightness);
    }
    let (mut sum, mut sq, mut n) = (0.0, 0.0, 0.0);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let l = 4.0 * px(x, y) - px(x - 1, y) - px(x + 1, y) - px(x, y - 1) - px(x, y + 1);
            sum += l;
            sq += l * l;
            n += 1.0;
        }
    }
    let mean = sum / n;
    (sq / n - mean * mean, brightness)
}

/// Fills in missing scores for these photos (burst frames are not in the background pass).
fn ensure(app: &AppHandle, ids: &[i64]) -> Result<()> {
    let state = app.state::<AppState>();
    let dir = state.indexer.cache_dir.join(scanner::THUMB_DIR);
    let missing: Vec<(i64, String, Option<String>)> = {
        let guard = state.db_conn.lock().unwrap();
        let conn = guard.as_ref().ok_or("Database not initialized")?;
        let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let rows = conn
            .prepare(&format!("SELECT id,path,fs_mtime_ns FROM photos WHERE id IN ({list}) AND sharpness IS NULL"))
            .map_err(err)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(err)?;
        rows
    };
    let scored: Vec<_> = missing
        .par_iter()
        .filter_map(|(id, path, rev)| {
            let thumb = scanner::thumbnail(Path::new(path), &dir)?;
            let (s, b) = measure(&image::open(&thumb.path).ok()?);
            Some((*id, rev.clone(), s, b))
        })
        .collect();
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    for (id, rev, s, b) in scored {
        conn.execute("UPDATE photos SET sharpness=?1,brightness=?2 WHERE id=?3 AND fs_mtime_ns IS ?4", params![s, b, id, rev])
            .map_err(err)?;
    }
    Ok(())
}

/// Eye openness per face (ml::face::eyes, as JSON) for burst frames that lack it. Frames are
/// decoded at this edge; faces in bursts are usually large.
const EYES_EDGE: u32 = 1600;
fn ensure_eyes(app: &AppHandle, ids: &[i64]) -> Result<()> {
    let state = app.state::<AppState>();
    let missing: Vec<(i64, String, Option<String>)> = {
        let guard = state.db_conn.lock().unwrap();
        let conn = guard.as_ref().ok_or("Database not initialized")?;
        let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let rows = conn
            .prepare(&format!("SELECT id,path,fs_mtime_ns FROM photos WHERE id IN ({list}) AND eyes IS NULL AND media_type='photo'"))
            .map_err(err)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(err)?;
        rows
    };
    if missing.is_empty() {
        return Ok(());
    }
    // Without the face models, ranking falls back to exposure and sharpness.
    let models = crate::ml::model_dir(app).and_then(|d| {
        let files = crate::ml::fetch::locate(app, &d, &crate::ml::manifest::Manifest::read(&d)?)?;
        crate::ml::face::Models::open(files, None)
    });
    let Ok(mut models) = models else {
        return Ok(());
    };
    for (id, path, rev) in missing {
        let eyes = crate::media::decode::open_oriented(Path::new(&path), Some(EYES_EDGE))
            .map_err(err)
            .and_then(|img| crate::ml::face::eyes(&mut models, &img.to_rgb8()))
            .unwrap_or_default();
        let json = serde_json::to_string(&eyes).map_err(err)?;
        let guard = state.db_conn.lock().unwrap();
        let conn = guard.as_ref().ok_or("Database not initialized")?;
        conn.execute("UPDATE photos SET eyes=?1 WHERE id=?2 AND fs_mtime_ns IS ?3", params![json, id, rev]).map_err(err)?;
    }
    Ok(())
}

/// Best first: a frame far too dark or bright loses to any normal one; with `eyes`, fewer people
/// blinking wins next; then the sharpest.
fn rank(conn: &rusqlite::Connection, group: &mut [PhotoRecord], eyes: bool) -> Result<()> {
    let mut rows = Vec::with_capacity(group.len());
    for p in group.iter() {
        let (s, b, e): (Option<f64>, Option<f64>, Option<String>) = conn
            .query_row("SELECT sharpness,brightness,eyes FROM photos WHERE id=?1", [p.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(err)?;
        let faces: Vec<[f32; 4]> = e.filter(|_| eyes).and_then(|e| serde_json::from_str(&e).ok()).unwrap_or_default();
        rows.push((p.id, b.map(|b| (DARK..=BRIGHT).contains(&b)).unwrap_or(true), s.unwrap_or(0.0), faces));
    }
    let blinks = crate::ml::face::blinks(&rows.iter().map(|r| r.3.clone()).collect::<Vec<_>>());
    let score: std::collections::HashMap<i32, (bool, usize, f64)> =
        rows.iter().zip(blinks).map(|(r, n)| (r.0, (r.1, n, r.2))).collect();
    group.sort_by(|a, b| {
        let (ea, na, sa) = score[&a.id];
        let (eb, nb, sb) = score[&b.id];
        eb.cmp(&ea).then(na.cmp(&nb)).then(sb.total_cmp(&sa))
    });
    Ok(())
}

/// Every burst, best frame first (well exposed, nobody blinking, sharpest). Bursts holding RAW halves are left out, so trashing frames
/// can never orphan a RAW file.
#[tauri::command]
pub async fn get_bursts(app: AppHandle) -> Result<Vec<Vec<PhotoRecord>>> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let keys: Vec<(String, String)> = {
            let guard = state.db_conn.lock().unwrap();
            let conn = guard.as_ref().ok_or("Database not initialized")?;
            let rows = conn
                .prepare("SELECT folder_path,stack_id FROM photos WHERE stack_id IS NOT NULL AND available=1 AND excluded=0
                    GROUP BY folder_path,stack_id HAVING SUM(stack_role='member')>0 AND SUM(stack_role='raw')=0
                    ORDER BY MAX(COALESCE(taken_at,mtime)) DESC")
                .map_err(err)?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(err)?;
            rows
        };
        let frames = |conn: &rusqlite::Connection, folder: &str, stack: &str| {
            crate::photos_where(conn, "folder_path=?1 AND stack_id=?2 AND available=1 AND excluded=0", params![folder, stack])
        };
        // Measure every frame of every burst first, in one go.
        let ids: Vec<i64> = {
            let guard = state.db_conn.lock().unwrap();
            let conn = guard.as_ref().ok_or("Database not initialized")?;
            let mut ids = Vec::new();
            for (folder, stack) in &keys {
                ids.extend(frames(conn, folder, stack)?.iter().map(|p| p.id as i64));
            }
            ids
        };
        if !ids.is_empty() {
            ensure(&app, &ids)?;
            ensure_eyes(&app, &ids)?;
        }
        let guard = state.db_conn.lock().unwrap();
        let conn = guard.as_ref().ok_or("Database not initialized")?;
        let mut groups = Vec::new();
        for (folder, stack) in keys {
            let mut group = frames(conn, &folder, &stack)?;
            if group.len() > 1 {
                rank(conn, &mut group, true)?;
                groups.push(group);
            }
        }
        Ok(groups)
    })
    .await
    .map_err(err)?
}

/// Re-orders duplicate groups so that, among copies of the same size, the sharpest comes first.
pub fn rank_duplicates(app: &AppHandle, groups: &mut [Vec<PhotoRecord>]) -> Result<()> {
    let ids: Vec<i64> = groups.iter().flatten().map(|p| p.id as i64).collect();
    if ids.is_empty() {
        return Ok(());
    }
    ensure(app, &ids)?;
    let state = app.state::<AppState>();
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    let pixels = |p: &PhotoRecord| p.width.unwrap_or(0) as u64 * p.height.unwrap_or(0) as u64;
    for g in groups.iter_mut() {
        // Bigger copies stay first (a resized copy is never "best"); sharpness breaks ties.
        rank(conn, g, false)?;
        g.sort_by(|a, b| pixels(b).cmp(&pixels(a)));
    }
    Ok(())
}

/// "Looks fine": these photos leave the Blurry & dark list for good.
#[tauri::command]
pub fn dismiss_quality(ids: Vec<i64>, state: tauri::State<'_, AppState>) -> Result<()> {
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    prepare(conn)?;
    let tx = conn.unchecked_transaction().map_err(err)?;
    for id in ids {
        tx.execute("INSERT OR IGNORE INTO quality_dismissals SELECT portable_id FROM photos WHERE id=?1", [id]).map_err(err)?;
    }
    tx.commit().map_err(err)
}

pub fn prepare(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS quality_dismissals(portable_id TEXT PRIMARY KEY)").map_err(err)
}

/// SQL filter for the Blurry & dark list (needs `prepare` first).
pub fn flagged_sql() -> String {
    format!(
        "media_type='photo' AND sharpness IS NOT NULL AND (sharpness<{BLURRY} OR brightness<{DARK} OR brightness>{BRIGHT})
         AND portable_id NOT IN (SELECT portable_id FROM quality_dismissals)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_lowers_sharpness_and_brightness_is_the_mean() {
        let sharp = DynamicImage::ImageLuma8(image::GrayImage::from_fn(320, 240, |x, y| image::Luma([if (x / 4 + y / 4) % 2 == 0 { 30 } else { 220 }])));
        let blurred = sharp.blur(4.0);
        let (s1, b1) = measure(&sharp);
        let (s2, _) = measure(&blurred);
        assert!(s1 > s2 * 10.0, "sharp {s1} vs blurred {s2}");
        assert!((b1 - 125.0).abs() < 3.0, "brightness {b1}");
        let black = DynamicImage::ImageLuma8(image::GrayImage::new(100, 100));
        assert_eq!(measure(&black), (0.0, 0.0));
    }
}
