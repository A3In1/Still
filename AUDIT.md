# Still: code audit

Date: 2026-12-04 · Commit: `ed5f7d5` (main, up to date with origin)

## Status (applied 2026-12-04)

All 15 findings were addressed in the commit that adds this file. Corrections found while fixing:

- **#1 was worse than described.** kamadak-exif prints dates as `2024-06-15 22:00:00`, but the scanner only parsed `2024:06:15 22:00:00`. So for every JPEG/HEIC with EXIF, the parse failed and the photo was dated by its **file modified time**. Both formats are parsed now, as local time. `PARSER_VERSION` is 5, so every photo is re-read once and many photos will move to their real capture date. The date editor also used today's UTC offset instead of the photo's (wrong across DST); that is fixed too.
- **#2 was overstated.** `parse_single_file` almost never fails, because any file with a supported extension parses. The fix (a parse failure no longer blocks cleanup, and errors no longer trigger a timeline reload) is still in, but it rarely mattered.
- **#7 was overstated.** The map only loads when you click to edit a location, so it already was opt-in. The marker icons are now bundled (no cdnjs), and the README lists the network use, including Google Fonts in `src/app.html`.
- **#6:** thumbnails and face crops are expired after 90 days unused (checked once a day) instead of joining the size quota. Putting them in the quota would make large libraries evict thumbnails they are showing. Cache keys now use xxh3; thumbnails move to `thumbs-v5` and regenerate on demand.
- **#8:** the CSP is applied to release builds only (`devCsp: null`). It has not been tried in a running app yet.
- **#12:** `CollectionView` pages by offset, so its duplicate filter stays. Only the timeline's keyset paging dropped it.

---

**What this repo does:** Still is a macOS photo library app built with Tauri (a Rust backend with a Svelte web UI). It indexes your photo folders where they are. Each folder keeps its own SQLite index in `.data/`, and a shared "catalog" database copies ("projects") those indexes for the timeline, search and People. Faces are found by a bundled Python worker.

**Load assumed:** one user on one Mac, with a large library: 50k–200k photos and videos in hundreds to thousands of folders. The app runs for hours, and the indexer runs in the background.

---

## Must fix

### 1. Photo dates are off by the user's UTC offset, and editing a date writes a wrong date into the original file
(`src-tauri/src/scanner.rs:419`, `scanner.rs:454`, `src-tauri/src/lib.rs:899`, `src/lib/components/InfoPanel.svelte:221`)
- **What this is:** EXIF stores the capture time as local "wall clock" time with no time zone, for example `2024:06:15 22:00:00`.
- **Problem:** The scanner saves that time as if it were UTC (`parsed.and_utc()`). The UI and the SQL (`'localtime'`) then read it as a real UTC moment. In New York (UTC−5), a photo taken at 22:00 shows as 17:00, and one taken at 02:00 lands on the *previous day* in the timeline. Photos without EXIF use the file mtime, which really is UTC, so the two kinds don't line up. Worse, the date editor fills in the shifted time (17:00). If you click Save without changing anything, Still writes 17:00 into the file's EXIF. Each save moves the date by another 5 hours.
- **Fix:** Read EXIF time as local time in all three places: `chrono::Local.from_local_datetime(&parsed).earliest().map(|d| d.timestamp())`. Use `OffsetTimeOriginal` instead when it exists (`native.m` already reads it). Bump `PARSER_VERSION` to 5 so existing photos are parsed again. The UI needs no change.
- **If we skip it:** Everyone outside UTC sees wrong times and wrong days, and the edit feature slowly corrupts the dates in their original files.

### 2. One unreadable file stops deleted photos from disappearing in that folder
(`src-tauri/src/indexing.rs:733`, `indexing.rs:740`, `indexing.rs:781`)
- **What this is:** After walking a folder, the scanner marks rows it did not see as unavailable, but only if the walk was `complete`.
- **Problem:** A file that fails to parse (a corrupt JPEG, a half-copied video) sets `complete = false`. It also gets no `file_state` row, so it fails again on every scan. From then on, photos deleted from that folder stay in the timeline as broken tiles. On top of that, every scan has an error, so `reconcile` (`lib.rs:120`) emits `index_updated` every minute. That makes the UI reload up to 20,000 rows every minute.
- **Fix:** Only errors from listing the folder (`read_dir`, `file_type`) should set `complete = false`. A file that fails to parse should still go into `seen` and get a `file_state` row with the current `parser_version`, so it is skipped until it changes.
- **If we skip it:** A folder with one bad file never cleans up. Users see ghost photos, and the CPU never goes idle.

### 3. People "fallbacks" can run a second, different merge after any error
(`src/lib/peopleTypes.ts:88-100`, `peopleTypes.ts:149-153`)
- **What this is:** `tryNew` calls the new command. If it fails *for any reason*, it runs a "legacy" path made of old commands.
- **Problem:** The frontend and backend always ship together, so the new commands always exist. The fallback only runs on real errors. Example: `merge_people` fails with "database is locked", and the fallback then reassigns faces one at a time with `assign_face`. If the fallback fails halfway, some faces have already moved, and the first error is only logged to the console. `batchReview` has the same problem.
- **Fix:** Delete `tryNew` and the fallbacks, and call the commands directly so errors reach the user. Then delete the backend commands only the fallbacks used: `get_people`, `get_uncertain_faces`, `confirm_face`, `reject_face`, `assign_face` (`people.rs`). Do the same for `useKeyset` in `src/routes/+page.svelte:48-53`.
- **If we skip it:** A temporary error can leave People in a half-merged state that nobody notices.

---

## Should fix

### 4. Every folder is fully rescanned every 60 seconds, even when nothing changed
(`src-tauri/src/lib.rs:196`)
- **What this is:** Each library root has a file watcher (FSEvents) plus a timer that forces a full `reconcile` every 30 ticks of 2 s.
- **Problem:** A full reconcile walks every folder and opens each folder's database. Opening it re-runs about 50 `PRAGMA table_info` checks plus the migrations, and replays the whole `pending_names`/`pending_faces` log. Each unchanged file costs 4 SQL statements. `pair` and `stacks::regroup` also run in every folder. With 100k photos in 1,000 folders, that is hundreds of thousands of queries per minute on battery, while the watcher already reports every change.
- **Fix:** Only poll on the timer when the watcher failed to start: `if dirty.swap(..) || (watcher_failed && ticks >= 30)`. Or stretch the timer to about 30 minutes as a safety net. Also add `CREATE INDEX IF NOT EXISTS pending_faces_folder ON pending_faces(folder)` in `Indexer::new`.
- **If we skip it:** Fans spin and the battery drains with the app sitting idle, and the cost grows with library size.

### 5. Live Photo pairing is O(stills × videos) per folder, on every scan
(`src-tauri/src/media/metadata.rs:162-193`)
- **What this is:** `pair` matches each unpaired still to a `.mov` with the same content ID, or else the same name stem and a close timestamp.
- **Problem:** For each still it loops over every video, twice (strong and weak pass), and parses paths inside the loop. Ordinary videos never pair, so they stay in the list forever. A folder with 10k photos and 1k videos does about 20 million checks on every reconcile (every minute, see #4).
- **Fix:** Before the loop, build two `HashMap`s over the `.mov` rows: content_id → ids and lowercased stem → ids. Look each still up in those maps. Same rules, linear time.
- **If we skip it:** Big camera-roll folders get slow to index and make #4 worse.

### 6. Thumbnail and face-crop caches grow forever and ignore the cache size limit
(`src-tauri/src/media/cache.rs:82`, `scanner.rs:540-548`, `cache.rs:55`)
- **What this is:** The 60-second sweeper deletes the oldest cache files once the user's limit (1–10 GB) is passed.
- **Problem:** It only looks at `motion`, `anim` and `display`. `thumbs-v4` and `face-crops` are never cleaned. Every edited, renamed or deleted photo leaves an orphan thumbnail behind. The cache keys use `DefaultHasher`, whose output Rust does not promise to keep stable between compiler versions. After a toolchain upgrade, every key can change and the whole thumbnail cache is regenerated next to the old one. Settings counts these files (`directory_bytes`), so users see the cache go over their limit.
- **Fix:** Add `"thumbs-v4"` and `"face-crops"` to the sweep list. Switch both keys to `xxhash_rust::xxh3` (already a dependency) together with a `THUMB_DIR`/version bump, and add the old dir to the `legacy` list at `indexing.rs:268`.
- **If we skip it:** The disk fills up slowly, and a Rust upgrade can double the cache at once.

### 7. Opening the Info panel sends the photo's location to third parties
(`src/lib/components/InfoPanel.svelte:96-101`, `InfoPanel.svelte:114`)
- **What this is:** The map in the Info panel.
- **Problem:** The README promises "No cloud… your photos never leave your Mac." But the map loads tiles from `tile.openstreetmap.org`, and those tile coordinates reveal where the photo was taken. It also loads marker icons from `cdnjs.cloudflare.com` (version 1.7.1, while 1.9 is installed), and location search sends queries to Nominatim.
- **Fix:** Import the marker images from the installed `leaflet/dist/images/*.png` (a 3-line change that drops cdnjs). For tiles and search, either say in the README and Settings that the map is online, or show the map only after a click ("Show map").
- **If we skip it:** A privacy-minded user who checks network traffic will find the promise is not kept.

### 8. The webview can read any file on the disk, through a plugin nobody uses
(`src-tauri/capabilities/default.json:11-15`, `src-tauri/src/lib.rs:1047`, `src-tauri/tauri.conf.json:21`)
- **What this is:** The Tauri capabilities decide what the web UI may do.
- **Problem:** `fs:allow-read` on `**` lets any script in the webview read any file the user can read (SSH keys, browser data). The frontend never imports `@tauri-apps/plugin-fs`, and `csp` is `null`. Svelte escapes text today, but one future injection bug, for example through a photo description or filename, would become full disk read.
- **Fix:** Remove `tauri-plugin-fs` from `Cargo.toml` and `lib.rs`, and remove `fs:default` and the `fs:allow-read` block from the capability. Add a basic CSP that allows `self`, `asset:`, `gmedia:`, `ipc:` and the map hosts.
- **If we skip it:** Any future XSS (cross-site scripting: someone else's script running in the page) becomes a data leak instead of a small bug.

### 9. The core indexing and projection path has no tests
(`src-tauri/src/indexing.rs:331-803`)
- **What this is:** `scan_folder` and `project` decide which photos exist, their dates, and their faces. Every user edit flows through them.
- **Problem:** Tests exist for `bulk`, `edit`, `duplicates` and `face_worker`, but none for the code that writes the most data. Bugs #1 and #2 would each have failed one simple test.
- **Fix:** Add one test in a temp dir. Write 2 JPEGs (the `image` crate can make them), scan, delete one, add a corrupt file, scan again. Then assert that the catalog has 1 available photo, and that `taken_at` matches the EXIF local time.
- **If we skip it:** Regressions in the most important path ship without anyone noticing.

### 10. Dead commands and code paths
- **What this is:** Tauri commands and helpers that nothing calls.
- **Problem:** No caller anywhere in `src/`:
  - `get_file_uri` (`lib.rs:781`)
  - `get_image_metadata` (`lib.rs:865`), plus `scanner::extract_metadata`/`ImageMetadata`, about 70 lines in all
  - `delete_photo` (`lib.rs:993`). Bulk delete calls `remove_photo` directly, so keep that.
  - The `start_watcher` registration. It is only called from Rust, so keep the function and unregister the command.
  - `db::insert_photos` (`db.rs:169`)
  - The legacy People commands from #3

  Each registered command is also something the webview can call.
- **Fix:** Delete them.
- **If we skip it:** More code to read and secure for no benefit.

### 11. Unused Rust dependencies
(`src-tauri/Cargo.toml`)
- **What this is:** Crates listed in Cargo.toml.
- **Problem:** `nom-exif`, `fast_image_resize` and `jwalk` are never referenced anywhere in `src/`. `tauri-plugin-fs` is unused too (see #8). `lazy_static` does what `std::sync::LazyLock` does (2 uses: `scanner.rs:10`, `media/warm.rs:13`). That makes three EXIF libraries, where two are actually used.
- **Fix:** Remove the four unused crates, and replace `lazy_static!` with `static X: LazyLock<..> = LazyLock::new(..)`.
- **If we skip it:** Slower builds, a bigger supply-chain surface, and more confusion about which EXIF reader is the real one.

---

## Nice to have

### 12. Timeline paging copies the whole list on every page
(`src/routes/+page.svelte:80-81`, `:143`, `CollectionView.svelte:55`)
- **What this is:** Infinite scroll, plus "Oldest first", which loads everything.
- **Problem:** Each page rebuilds a `Set` of every loaded id and copies the whole array. With 100k photos, "Oldest first" (`loadAll`) does about 500 pages of work that grows with the list, which is O(n²).
- **Fix:** Keyset paging can't return duplicates, so drop the `seen` filter. Then push in place or concat once (`allPhotos = allPhotos.concat(result)`).
- **If we skip it:** "Oldest first" on a big library takes seconds and the UI stutters.

### 13. City search re-runs the whole query for every "load more"
(`src-tauri/src/lib.rs:330-411`)
- **What this is:** A search that names a city also matches photos within 50 km.
- **Problem:** Each page loads *all* candidates, runs the distance check, then `.skip(offset).take(limit)`. Page 20 does 20× the work of page 1.
- **Fix:** Return all matching ids once and page on the client, or cache the id list per query in `AppState`.
- **If we skip it:** Searching a popular city gets slower the further you scroll.

### 14. `settings.db` is reopened on every call
(`src-tauri/src/indexing.rs:299`)
- **What this is:** `Indexer::settings()`.
- **Problem:** It opens a new SQLite connection each time. `roots()` (called on every watcher tick and twice in `get_library_stats`) and `apply_pending` (called per folder) each pay an open and close.
- **Fix:** Keep one `Mutex<Connection>` in `Indexer`.
- **If we skip it:** A small, steady cost that adds up with #4.

### 15. A condition in `apply_pending` contradicts itself
(`src-tauri/src/indexing.rs:823`)
- **What this is:** It promotes faces of named people to `user_named_group`.
- **Problem:** `assignment_source IN ('cluster','automatic') AND … AND assignment_source='cluster'`. The `'automatic'` case can never match. Either it is dead text, or `'automatic'` faces were meant to be promoted and are not.
- **Fix:** Decide which one is meant. Then drop the `IN (…)` clause, or drop the final `='cluster'`.
- **If we skip it:** The next reader can't tell what was intended.

About 6 smaller items were left out, such as `rename_image` refusing a case-only rename on APFS and 100+ `lock().unwrap()` calls (harmless with `panic = "abort"`).

---

**Verdict:** Fix #1 (date/time zone) first, because it silently changes users' original files. Then fix #2 and #3, which leave data wrong without telling anyone. #4 and #5 are the biggest speed wins.

**Lean:** about −350 lines and −5 dependencies possible (`nom-exif`, `fast_image_resize`, `jwalk`, `tauri-plugin-fs`, `lazy_static`).

**Not checked:** `face_worker.rs` (1,573 lines; only its process model was skimmed), `face_pipeline.py`, `edit.rs`, `bulk.rs`, `duplicates.rs`, `quality.rs`, `video.rs`, `native.m`, most Svelte components except `+page.svelte`, `InfoPanel.svelte` and `peopleTypes.ts`, `site/`, and the CI/release workflow. No build, `cargo check` or tests were run. Unused-code findings come from grep, not the compiler.
