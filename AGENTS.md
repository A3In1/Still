# AGENTS.md

Instructions for anyone (human or agent) changing Still. Read this first. The user-facing overview is in [README.md](README.md).

## Layout

| Path | What it is |
|---|---|
| `src/` | SvelteKit UI (Svelte 5, TypeScript, adapter-static, Vite 8). Built into `build/`. |
| `src-tauri/src/` | Rust backend (Tauri 2): `scanner.rs`, `indexing.rs`, `db.rs`, `edit.rs`, `media/`, `ml/`, `people.rs`, `updates.rs`, … |
| `src-tauri/src/media/native.m` | Objective-C bridge to ImageIO / AVFoundation / Vision. Compiled by `build.rs` on macOS only. |
| `src-tauri/resources/models/` | ONNX models. Downloaded by `npm run fetch:models` and kept out of git. |
| `src-tauri/src/takeout.rs` | Finds the JSON file Google Photos exports put beside a photo, and reads its date. Order in `indexing::date_of`: date inside the file, then Google's, then the file's own (`date_source='file'`, shown as uncertain). |
| `src-tauri/src/places.rs`, `places.bin` | Offline "nearest city" lookup. `scripts/pack_places.mjs` packs the data. |
| `src-tauri/vendor/osakit/` | crates.io source with fewer features turned on; see the note in its `Cargo.toml`. |
| `scripts/fetch_models.sh` | Model download script. Checks every file against a pinned SHA-256. |
| `tests/` | Node tests (`node --test`), e.g. the privacy checks that keep the site and app from loading remote fonts, styles or scripts. |
| `site/` | The static website, deployed to GitHub Pages: `index.html` (download page), `privacy.html` and `about.html` (contact, grievance officer) sharing `legal.css`. Every page links the legal pages from its footer; `tests/privacy.test.mjs` checks that and each page's CSP. |
| `.github/workflows/` | CI, Pages and Release (see below). |

## Build and test

Order matters. Tauri embeds `build/`, so **build the frontend before running cargo**:

```sh
npm ci
npm run build                     # frontend → build/ (cargo fails without it)
npm run check                     # svelte-check; must report 0 errors
npm test                          # vitest run (src/**/*.test.ts, TZ=UTC) && node --test tests/
cd src-tauri && cargo test --locked
```

- Models are **not** needed for `cargo test`. The tests that load models are `#[ignore]`. To run them, first run `npm run fetch:models`, then `cargo test -- --ignored`.
- `npm run fetch:models` reuses `~/.insightface/models/buffalo_l` if it is there. Otherwise it downloads buffalo_l (~280 MB), PP-OCRv5 and DINOv2. Never commit model files. If you change a model, update its SHA-256 in `scripts/fetch_models.sh`.
- `npm run tauri dev` runs the app. `npm run build:desktop` makes a bundle and needs the updater signing key (see "Secrets").
- In frontend tests, mock Tauri APIs with `vi.mock`. Tests run in UTC.

### Keep the build folder small

`src-tauri/target` is about 1.7 GB for a dev build and 1.7 GB for a release build with its bundles. To keep it there:

- Turn on only the crate features Still uses (`cargo tree -e features`), and check `cargo tree -d` before adding a crate that brings a second version of a library.
- Keep `crate-type = ["rlib"]`, and keep debug info off for dependencies in `[profile.dev]`.
- `build.rs` keeps the models from being copied into `target/`; unbundled builds read `resources/models` directly (`ml::model_dir`).
- Cargo never deletes files of old dependency versions. `cargo clean` in `src-tauri` does; the next build then compiles everything again.

### No Rust on the deck server: CI is the source of truth

The Command Deck server has Node but **no Rust toolchain**. On the server, run `npm ci`, `npm run build`, `npm run check` and `npm test`. For `cargo build` and `cargo test`, push the branch and read the CI result. Never claim the Rust tests pass without a green CI run.

## CI and workflows

| Workflow | Runs on | What it does |
|---|---|---|
| `ci.yml` | PRs, pushes to `main` | `npm run check` + `cargo test` on macOS, Windows and Ubuntu, plus `npm test` on Ubuntu only. |
| `ci-retry.yml` | failed `CI` runs | Re-runs the failed jobs (at most twice) only when every job that did not pass never got a runner, e.g. no free macOS runner. Real failures stay red. Logic: `scripts/ci-retry.mjs`, tested by `tests/ci-retry.test.mjs`. |
| `pages.yml` | pushes to `main` that touch `site/**` | Deploys `site/` to GitHub Pages. |
| `release.yml` | `v*` tags | `tauri-action` builds a **draft** release with signed updater files and `latest.json`. |

- `npm test` runs on Linux only. The privacy test hashes inline scripts byte for byte, and Windows checkouts use CRLF.
- Branch protection will require `check (macos-latest)`, `check (windows-latest)` and `check (ubuntu-24.04)`.

## Releasing

```sh
npm version patch                                # package.json is the only version source; commits and tags vX.Y.Z
git push --follow-tags                           # release.yml builds a draft release
gh release edit vX.Y.Z --draft=false --latest    # publishing makes the site and in-app updater pick it up
```

The in-app updater reads `https://github.com/A3In1/Still/releases/latest/download/latest.json` (`src-tauri/tauri.conf.json`). A broken or incomplete `latest.json` leaves every user on the old version. Check the draft's assets before you publish. With several release platforms, the release jobs must run with `max-parallel: 1` (as `release.yml` does). Otherwise parallel jobs overwrite each other's `latest.json` and platforms drop out of it.

Releases, tags and `release.yml` are `one-way` changes. Only the owner merges or triggers them.

## Secrets: never touch them

`release.yml` uses `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (the updater signing key), and later will use Apple signing/notarization secrets. **Never** read, print, log, rotate, recreate or commit them. Never change the updater `pubkey` in `tauri.conf.json`. A wrong key means existing installs reject every future update. If a task needs a secret, stop and ask the owner.

## Conventions

### Paths in the catalog (cross-platform rule)

The catalog stores paths as UTF-8 strings with `/` separators on every OS. SQL and the UI join and split paths on `/`. **Every path that is stored, compared or returned to the UI goes through the `paths` module** (`src-tauri/src/paths.rs`):

- `paths::canonicalize` instead of `std::fs::canonicalize`. It uses `dunce`, so there is no Windows `\\?\` prefix.
- `paths::text` to turn a `Path` into the catalog string (it errors on non-UTF-8 paths).
- `paths::lossy` only for messages and cache file names.

The decision log calls this rule "`paths::key`". The functions above are what the code actually has. Never build catalog strings with `to_string_lossy()` or `display()`.

### Platform-specific code

- **macOS only:** `media/native.m` (ImageIO decode, AVFoundation video frames and metadata, Vision) and the frameworks linked in `build.rs`; CoreML in `ml/mod.rs` (`ort` CoreML execution provider; face vectors made on CoreML carry a `-coreml` version and never mix with CPU vectors); Finder-lock and QoS checks in `edit.rs` and `media/cache.rs`. Guard each one with `#[cfg(target_os = "macos")]`, and give a `#[cfg(not(target_os = "macos"))]` fallback where other platforms need one.
- **Windows and Linux:** ONNX runs on the CPU. Video thumbnails fall back to `ffmpeg` when it is installed. Their decoders for HEIC, AVIF, RAW and JXL are in `media/system.rs` (WIC on Windows; libheif and LibRaw loaded at run time on Linux).
- On the UI side, platform checks go in `src/lib/platform.ts`.

### Users' original files

Still edits users' originals: EXIF dates, metadata and deletes. Data loss cannot be undone for the user, so:

- Every behaviour change in `edit.rs`, `scanner.rs`, `bulk.rs` or anything else that writes, renames or deletes user files needs a test.
- Write through `edit::replace_atomically` (write a temp file, fsync, rename). It keeps file mode and extended attributes. Never truncate an original in place.

### Privacy

Nothing leaves the computer apart from update checks and OpenStreetMap (map tiles when the info panel shows a photo with a location or the user edits one, and place search). `site/privacy.html` lists every network use, so keep it in step with the code. Do not add remote fonts, CDNs, analytics or telemetry. `tests/privacy.test.mjs` and the CSP in `tauri.conf.json` enforce this. If a change needs a new network origin, the owner must approve it.

### Working in this repo

- One PR per change. State its merge danger (`two-way-small`, `two-way-wide`, `one-way`).
- Fixes for an open PR go on that PR's branch. Keep PR #8 current by merging, not rebasing. Never force-push.
- Licensing: there is no license (all rights reserved), and the InsightFace models are non-commercial only. Don't add dependencies or models with incompatible licenses. List new bundled components in `THIRD_PARTY_NOTICES.md`.
