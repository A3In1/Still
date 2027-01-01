use rusqlite::{Connection, Result};

pub fn init_db(db_path: &str) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // A folder's index can come from someone else: triggers and views stored in it may not call
    // functions with side effects, and nothing may rewrite the schema directly.
    conn.pragma_update(None, "trusted_schema", "OFF")?;
    conn.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    // WAL mode for performance
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // WAL keeps transactions atomic; NORMAL avoids syncing each metadata batch.
    conn.pragma_update(None, "synchronous", "NORMAL")?;

    // Create photos table with media_type and thumb_path columns
    conn.execute(
        "CREATE TABLE IF NOT EXISTS photos (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT UNIQUE NOT NULL,
            size INTEGER,
            mtime INTEGER,
            taken_at INTEGER,
            thumbhash TEXT,
            city TEXT,
            country TEXT,
            lat REAL,
            lng REAL,
            width INTEGER,
            height INTEGER,
            media_type TEXT DEFAULT 'photo',
            thumb_path TEXT,
            duration INTEGER
        )",
        [],
    )?;

    // Create people table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS people (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            cluster_label INTEGER
        )",
        [],
    )?;

    // Create faces table
    conn.execute(
        "CREATE TABLE IF NOT EXISTS faces (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            photo_id INTEGER NOT NULL,
            person_id INTEGER,
            bbox TEXT,
            confidence REAL,
            thumbnail TEXT,
            FOREIGN KEY(photo_id) REFERENCES photos(id),
            FOREIGN KEY(person_id) REFERENCES people(id)
        )",
        [],
    )?;

    // Catalog projections retain portable IDs; integer IDs remain the UI's local handles.
    let columns = [
        ("photos", "media_type", "TEXT DEFAULT 'photo'"),
        ("photos", "thumb_path", "TEXT"),
        ("photos", "duration", "INTEGER"),
        ("photos", "thumbhash", "TEXT"),
        ("photos", "media_format", "TEXT"),
        ("photos", "media_subtype", "TEXT NOT NULL DEFAULT 'still'"),
        ("photos", "pair_role", "TEXT"),
        ("photos", "paired_id", "INTEGER"),
        ("photos", "content_id", "TEXT"),
        ("photos", "still_time_ms", "INTEGER"),
        ("photos", "motion_offset", "INTEGER"),
        ("photos", "motion_length", "INTEGER"),
        ("photos", "frame_count", "INTEGER"),
        ("photos", "anim_duration_ms", "INTEGER"),
        ("photos", "live_effect", "TEXT NOT NULL DEFAULT 'live'"),
        ("photos", "key_time_ms", "INTEGER"),
        ("photos", "color_profile", "TEXT"),
        ("photos", "hdr", "INTEGER NOT NULL DEFAULT 0"),
        ("photos", "projection", "TEXT"),
        ("faces", "frame_ms", "INTEGER"),
        ("faces", "frame_source", "TEXT"),
        ("photos", "portable_id", "TEXT"),
        ("photos", "folder_path", "TEXT"),
        ("photos", "available", "INTEGER NOT NULL DEFAULT 1"),
        ("photos", "excluded", "INTEGER NOT NULL DEFAULT 0"),
        ("photos", "fs_mtime_ns", "TEXT"),
        ("photos", "favorite", "INTEGER NOT NULL DEFAULT 0"),
        ("photos", "archived", "INTEGER NOT NULL DEFAULT 0"),
        // Trash: excluded=2, path points into .data/trash, original_path is where it came from.
        ("photos", "trashed_at", "INTEGER"),
        ("photos", "original_path", "TEXT"),
        // Stacks (stacks.rs): stack_id is the cover's portable_id; stack_role 'cover' | 'member' | 'raw'.
        // stack_cover/stack_off are user choices (cover pick, Unstack) and survive rescans.
        ("photos", "stack_id", "TEXT"),
        ("photos", "stack_role", "TEXT"),
        ("photos", "stack_cover", "INTEGER NOT NULL DEFAULT 0"),
        ("photos", "stack_off", "INTEGER NOT NULL DEFAULT 0"),
        ("photos", "camera", "TEXT"),
        // Where taken_at comes from: 'photo', 'google' (takeout.rs) or 'file' (a guess: the file's own date).
        ("photos", "date_source", "TEXT"),
        // Catalog-only, derived like thumbhash (duplicates.rs): dHash of the grid thumbnail, xxh3 of the file.
        ("photos", "dhash", "INTEGER"),
        ("photos", "content_hash", "TEXT"),
        // Catalog-only (quality.rs): Laplacian-variance sharpness and mean brightness of the thumbnail.
        ("photos", "sharpness", "REAL"),
        ("photos", "brightness", "REAL"),
        // Catalog-only (ml/pass.rs): words read in the photo, DINOv2 look-alike vector (i8 × 384),
        // and per-face eye openness JSON for burst ranking (quality.rs).
        ("photos", "ocr_text", "TEXT"),
        ("photos", "dupvec", "BLOB"),
        ("photos", "eyes", "TEXT"),
        ("people", "portable_id", "TEXT"),
        ("people", "user_named", "INTEGER NOT NULL DEFAULT 0"),
        ("faces", "retired", "INTEGER NOT NULL DEFAULT 0"),
        ("faces", "detection_score", "REAL"),
        ("faces", "portable_id", "TEXT"),
        ("faces", "source_key", "TEXT"),
        ("faces", "quality", "REAL"),
        ("faces", "blur", "REAL"),
        ("faces", "face_px", "REAL"),
        (
            "faces",
            "assignment_source",
            "TEXT NOT NULL DEFAULT 'legacy'",
        ),
    ];
    // user_version marks a DB already migrated; an added column bumps it, other changes below bump the +1.
    let schema = columns.len() as i64 + 2;
    if conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == schema {
        return Ok(conn);
    }
    for (table, column, definition) in columns {
        let exists: bool = conn
            .prepare(&format!("PRAGMA table_info({table})"))?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<Result<Vec<_>>>()?
            .iter()
            .any(|c| c == column);
        if !exists {
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                [],
            )?;
        }
    }
    conn.execute_batch("UPDATE photos SET portable_id=lower(hex(randomblob(16))) WHERE portable_id IS NULL;
        UPDATE people SET portable_id=lower(hex(randomblob(16))) WHERE portable_id IS NULL;
        UPDATE faces SET portable_id=lower(hex(randomblob(16))) WHERE portable_id IS NULL;
        CREATE UNIQUE INDEX IF NOT EXISTS people_portable ON people(portable_id);
        CREATE UNIQUE INDEX IF NOT EXISTS face_source ON faces(source_key);
        CREATE INDEX IF NOT EXISTS photos_folder ON photos(folder_path);
        CREATE INDEX IF NOT EXISTS photos_portable ON photos(portable_id);
        CREATE INDEX IF NOT EXISTS photos_stack ON photos(stack_id);
        CREATE INDEX IF NOT EXISTS photos_timeline ON photos(available, excluded, COALESCE(taken_at,mtime) DESC, id DESC);
        CREATE INDEX IF NOT EXISTS faces_photo ON faces(photo_id);
        CREATE INDEX IF NOT EXISTS faces_person ON faces(person_id);
        UPDATE faces SET assignment_source='unassigned' WHERE assignment_source='needs_review';")?;
    conn.pragma_update(None, "user_version", schema)?;
    Ok(conn)
}

pub struct MediaRecord {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
    /// The capture date inside the file, if it has one.
    pub taken_at: Option<i64>,
    /// EXIF DateTime: when the file was last saved by a camera or an editor. Only a stand-in.
    pub saved_at: Option<i64>,
    pub city: Option<String>,
    pub country: Option<String>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub media_type: String,
    pub duration: Option<i64>,
}
