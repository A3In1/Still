//! Duplicate groups across every folder, from catalog data only.
//! Exact: same size and xxh3 of the file bytes (hashed on demand, only for sizes that collide).
//! Near: 64-bit dHash of the grid thumbnail (filled in by the background preview pass, warm.rs)
//! within `NEAR_BITS`, or DINOv2 look-alike vectors (ml/embed.rs, filled by ml/pass.rs) at least
//! `NEAR_COS` alike, which also catch crops, filters and re-exports. Only visible tiles take part, so Live halves, hidden RAW halves and burst
//! members never match their own stack. Dismissed pairs are kept by portable_id.
use crate::{AppState, PhotoRecord};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use tauri::{AppHandle, Manager};

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Max differing dHash bits for a near duplicate. 6/64 catches re-encodes, resizes and light
/// edits; tighten it if similar-but-different shots (same scene seconds apart) get grouped.
const NEAR_BITS: u32 = 6;
/// 8 bands of 8 bits: two hashes within 7 bits must agree on at least one band (pigeonhole),
/// so only same-band candidates are compared instead of every pair.
const BANDS: u32 = 8;
/// Min DINOv2 cosine for a near duplicate. On the user's library (2026-12-09, 500 thumbnails)
/// 0.92 linked 33 of 124,750 pairs, about as many as dHash; an 80% crop of a test photo scored 0.89,
/// a brightness/contrast edit 0.97, an unrelated photo 0.32.
pub const NEAR_COS: f32 = 0.92;
/// A dHash match is dropped when both look-alike vectors disagree this much: on the same library
/// dHash paired near-blank/dark frames whose vectors scored 0.00–0.65.
const DHASH_VETO: f32 = 0.8;

/// Difference hash: 9×8 grayscale, one bit per horizontal neighbour comparison.
pub fn dhash(image: &image::DynamicImage) -> u64 {
    let small = image
        .resize_exact(9, 8, image::imageops::FilterType::Triangle)
        .to_luma8();
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            hash = hash << 1 | (small.get_pixel(x, y)[0] < small.get_pixel(x + 1, y)[0]) as u64;
        }
    }
    hash
}

pub struct Item {
    pub dhash: Option<u64>,
    /// DINOv2 look-alike vector (empty when the photo could not be read).
    pub vec: Option<Vec<u8>>,
    /// (size, content hash)
    pub exact: Option<(i64, String)>,
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Connected groups (≥2 items) of exact or near matches, skipping dismissed pairs.
pub fn groups(items: &[Item], dismissed: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..items.len()).collect();
    let join = |parent: &mut Vec<usize>, a: usize, b: usize| {
        if !dismissed(a, b) {
            let (ra, rb) = (find(parent, a), find(parent, b));
            parent[ra] = rb;
        }
    };
    let mut exact: HashMap<&(i64, String), Vec<usize>> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        if let Some(key) = &item.exact {
            exact.entry(key).or_default().push(i);
        }
    }
    for bucket in exact.values() {
        for (n, &a) in bucket.iter().enumerate() {
            for &b in &bucket[..n] {
                join(&mut parent, a, b);
            }
        }
    }
    for band in 0..BANDS {
        let mut buckets: HashMap<u8, Vec<usize>> = HashMap::new();
        for (i, item) in items.iter().enumerate() {
            if let Some(h) = item.dhash {
                buckets.entry((h >> (band * 8)) as u8).or_default().push(i);
            }
        }
        for bucket in buckets.values() {
            for (n, &a) in bucket.iter().enumerate() {
                for &b in &bucket[..n] {
                    let (ha, hb) = (items[a].dhash.unwrap(), items[b].dhash.unwrap());
                    let alike = match (items[a].vec.as_deref(), items[b].vec.as_deref()) {
                        (Some(va), Some(vb)) if !va.is_empty() && !vb.is_empty() => crate::ml::embed::similarity(va, vb) >= DHASH_VETO,
                        _ => true,
                    };
                    if (ha ^ hb).count_ones() <= NEAR_BITS && alike && find(&mut parent, a) != find(&mut parent, b) {
                        join(&mut parent, a, b);
                    }
                }
            }
        }
    }
    // shortcut: every pair of vectors is compared (fine to ~30k photos, a few seconds in parallel);
    // bucket by a coarse vector hash first if libraries grow past that.
    let with_vec: Vec<usize> = (0..items.len()).filter(|&i| items[i].vec.as_ref().is_some_and(|v| !v.is_empty())).collect();
    let pairs: Vec<(usize, usize)> = {
        use rayon::prelude::*;
        with_vec
            .par_iter()
            .enumerate()
            .flat_map_iter(|(n, &a)| {
                let va = items[a].vec.as_ref().unwrap();
                with_vec[..n].iter().filter(move |&&b| crate::ml::embed::similarity(va, items[b].vec.as_ref().unwrap()) >= NEAR_COS).map(move |&b| (a, b))
            })
            .collect()
    };
    for (a, b) in pairs {
        join(&mut parent, a, b);
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..items.len() {
        let root = find(&mut parent, i);
        by_root.entry(root).or_default().push(i);
    }
    by_root.into_values().filter(|g| g.len() > 1).collect()
}

fn prepare(conn: &Connection) -> Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS duplicate_dismissals(a TEXT NOT NULL, b TEXT NOT NULL, PRIMARY KEY(a,b))")
        .map_err(err)
}

fn file_hash(path: &str) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            return Some(format!("{:016x}", hasher.digest()));
        }
        hasher.update(&buf[..n]);
    }
}

/// Groups of duplicates, best copy first (most pixels, then larger file, then oldest).
#[tauri::command]
pub async fn get_duplicates(app: AppHandle) -> Result<Vec<Vec<PhotoRecord>>> {
    tauri::async_runtime::spawn_blocking(move || {
        use rayon::prelude::*;
        let state = app.state::<AppState>();
        let library = crate::LIBRARY;
        // Only files sharing a byte size can be identical, so most files are never read.
        let pending: Vec<(i64, String, Option<String>)> = {
            let guard = state.db_conn.lock().unwrap();
            let conn = guard.as_ref().ok_or("Database not initialized")?;
            prepare(conn)?;
            let pending = conn.prepare(&format!("SELECT id,path,fs_mtime_ns FROM photos WHERE {library} AND content_hash IS NULL
                AND size IN (SELECT size FROM photos WHERE {library} GROUP BY size HAVING COUNT(*)>1)"))
                .map_err(err)?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(err)?;
            pending
        };
        let hashed: Vec<_> = pending
            .par_iter()
            .filter_map(|(id, path, rev)| Some((*id, rev.clone(), file_hash(path)?)))
            .collect();
        let guard = state.db_conn.lock().unwrap();
        let conn = guard.as_ref().ok_or("Database not initialized")?;
        {
            let tx = conn.unchecked_transaction().map_err(err)?;
            for (id, rev, hash) in hashed {
                // The revision guard drops hashes of files that changed while being read.
                tx.execute(
                    "UPDATE photos SET content_hash=?1 WHERE id=?2 AND fs_mtime_ns IS ?3",
                    params![hash, id, rev],
                )
                .map_err(err)?;
            }
            tx.commit().map_err(err)?;
        }
        type Row = (i64, String, Option<i64>, Option<String>, Option<i64>, Option<Vec<u8>>);
        let rows: Vec<Row> = conn
            .prepare(&format!("SELECT id,portable_id,size,content_hash,CASE WHEN media_type='photo' THEN dhash END,CASE WHEN media_type='photo' THEN dupvec END FROM photos
                WHERE {library} AND (dhash IS NOT NULL OR content_hash IS NOT NULL OR dupvec IS NOT NULL)"))
            .map_err(err)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
            .map_err(err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(err)?;
        let dismissed: HashSet<(String, String)> = conn
            .prepare("SELECT a,b FROM duplicate_dismissals")
            .map_err(err)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(err)?;
        // Grouping compares many pairs; release the catalog meanwhile so the UI stays responsive.
        drop(guard);
        let items: Vec<Item> = rows
            .iter()
            .map(|r| Item {
                dhash: r.4.map(|h| h as u64),
                vec: r.5.clone(),
                exact: r.2.zip(r.3.clone()),
            })
            .collect();
        let found = groups(&items, |a, b| dismissed.contains(&pair(&rows[a].1, &rows[b].1)));
        let ids: Vec<String> = found.iter().flatten().map(|&i| rows[i].0.to_string()).collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let guard = state.db_conn.lock().unwrap();
        let conn = guard.as_ref().ok_or("Database not initialized")?;
        let mut records: HashMap<i32, PhotoRecord> =
            crate::photos_where(conn, &format!("id IN ({})", ids.join(",")), [])?
                .into_iter()
                .map(|p| (p.id, p))
                .collect();
        let pixels = |p: &PhotoRecord| p.width.unwrap_or(0) as u64 * p.height.unwrap_or(0) as u64;
        let mut out: Vec<Vec<PhotoRecord>> = found
            .into_iter()
            .map(|g| {
                let mut group: Vec<PhotoRecord> =
                    g.iter().filter_map(|&i| records.remove(&(rows[i].0 as i32))).collect();
                group.sort_by(|a, b| {
                    (pixels(b), b.size.unwrap_or(0), a.mtime).cmp(&(pixels(a), a.size.unwrap_or(0), b.mtime))
                });
                group
            })
            .filter(|g| g.len() > 1)
            .collect();
        drop(guard);
        crate::quality::rank_duplicates(&app, &mut out)?;
        out.sort_by(|a, b| b[0].mtime.cmp(&a[0].mtime));
        Ok(out)
    })
    .await
    .map_err(err)?
}

fn pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.into(), b.into())
    } else {
        (b.into(), a.into())
    }
}

/// "Not duplicates": no two of these photos are grouped again.
#[tauri::command(async)]
pub fn dismiss_duplicates(ids: Vec<i64>, state: tauri::State<'_, AppState>) -> Result<()> {
    let guard = state.db_conn.lock().unwrap();
    let conn = guard.as_ref().ok_or("Database not initialized")?;
    prepare(conn)?;
    let mut portable = Vec::new();
    for id in ids {
        portable.push(
            conn.query_row("SELECT portable_id FROM photos WHERE id=?1", [id], |r| r.get::<_, String>(0))
                .map_err(err)?,
        );
    }
    let tx = conn.unchecked_transaction().map_err(err)?;
    for (n, a) in portable.iter().enumerate() {
        for b in &portable[..n] {
            let (a, b) = pair(a, b);
            tx.execute("INSERT OR IGNORE INTO duplicate_dismissals VALUES(?1,?2)", params![a, b])
                .map_err(err)?;
        }
    }
    tx.commit().map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(h: u64) -> Item {
        Item { dhash: Some(h), vec: None, exact: None }
    }

    #[test]
    fn hamming_groups_and_dismissals() {
        let base = 0xF0F0_1234_ABCD_0F0Fu64;
        let items = vec![
            near(base),
            near(base ^ 0b11_1111),         // 6 bits off: near duplicate
            near(base ^ 0x0101_0101_0101_0101), // 8 bits off, one per band: not near
            near(!base),                    // unrelated
            Item { dhash: None, vec: None, exact: Some((10, "aa".into())) },
            Item { dhash: Some(0), vec: None, exact: Some((10, "aa".into())) }, // exact match wins without dHash
            Item { dhash: None, vec: None, exact: Some((11, "aa".into())) },    // same hash, other size
        ];
        let mut g = groups(&items, |_, _| false);
        g.iter_mut().for_each(|g| g.sort());
        g.sort();
        assert_eq!(g, vec![vec![0, 1], vec![4, 5]]);
        assert!(groups(&items, |a, b| (a.min(b), a.max(b)) == (0, 1)).iter().all(|g| !g.contains(&0)));
    }

    #[test]
    fn look_alike_vectors_group_without_a_matching_dhash() {
        let v = |x: i8, y: i8| Item { dhash: None, vec: Some(vec![x as u8, y as u8, 100]), exact: None };
        // cosines vs item 0: ~0.999, ~0.70; empty vectors never match.
        let items = vec![v(100, 0), v(98, 5), v(0, 100), Item { dhash: None, vec: Some(Vec::new()), exact: None }];
        let g = groups(&items, |_, _| false);
        assert_eq!(g.len(), 1);
        let mut g0 = g[0].clone();
        g0.sort();
        assert_eq!(g0, vec![0, 1]);
        // Same dHash but vectors that disagree: not duplicates.
        let w = |x: i8, y: i8| Item { dhash: Some(7), vec: Some(vec![x as u8, y as u8, 0]), exact: None };
        assert!(groups(&[w(100, 0), w(0, 100)], |_, _| false).is_empty());
    }

    #[test]
    fn dhash_survives_resize_and_differs_for_flipped_images() {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(120, 80, |x, y| {
            image::Rgb([(x * 2) as u8, (y * 3) as u8, ((x * y) % 255) as u8])
        }));
        let small = img.resize_exact(60, 40, image::imageops::FilterType::Triangle);
        assert!((dhash(&img) ^ dhash(&small)).count_ones() <= NEAR_BITS);
        assert!((dhash(&img) ^ dhash(&img.fliph())).count_ones() > NEAR_BITS);
    }
}
