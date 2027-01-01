<p align="center">
  <img src="site/icon.png" width="96" alt="Still app icon">
</p>

<h1 align="center">Still</h1>

<p align="center">
  A private, local photo library for macOS, Windows and Linux. Your photos stay in your folders and never leave your computer.<br>
  <a href="https://a3in1.github.io/Still/"><b>Download</b></a> ·
  <a href="https://github.com/A3In1/Still/releases">Releases</a>
</p>

![Still timeline](.github/screenshots/timeline.png)

## Features

- **Your folders, no import.** Point Still at any folder (or several). It reads photos where they are and keeps watching for new, changed or deleted files.
- **Timeline.** Every photo and video arranged by the date it was taken, with All / Months / Years zoom levels, a date scrubber and a "By year" sidebar. `⌘+` / `⌘−` (`Ctrl+` / `Ctrl−` on Windows and Linux) change the grid size.
- **People.** On-device face detection and grouping. Name a person once and Still recognises them in new photos; **Review faces** lets you confirm, reject or reassign uncertain matches, and you can merge duplicate people.
- **Rich media.** HEIC, Live Photos (they play on hover), GIF/animated images, long exposures and videos.
- **Details and places.** An info panel shows the camera, date, size, dimensions and location on a map. You can edit the name, date, location and description.
- **Real dates from Google Photos exports.** A photo with no date inside it gets the one from the small `.json` file Google Takeout puts beside it. Without either, Still uses the file's own date and says it is uncertain. Extract all parts of an export into one folder, so each photo sits next to its `.json` file. Still only reads those files.
- **Search.** `⌘K` (`Ctrl+K`) or `/` opens the command palette to find photos and people fast.
- **Private by design.** No account, no cloud, no telemetry. Indexes live next to your photos (`.data/` in each folder) and in the app's own data folder. Face models run locally. Fonts are bundled with the app. Network use is limited to update checks, OpenStreetMap map tiles when the info panel shows a photo with a location (or you edit one), and OpenStreetMap place search when you look up a place. See the [privacy policy](https://a3in1.github.io/Still/privacy.html).
- **Light and dark themes**, and automatic updates.

![People](.github/screenshots/people.png)

## Install

### macOS

1. Download the latest `.dmg` from the [website](https://a3in1.github.io/Still/) or [Releases](https://github.com/A3In1/Still/releases/latest).
   Requires **macOS 11+**, on Apple Silicon or Intel.
2. Open the DMG and drag **Still** into **Applications**.
3. The first time you open it, macOS may say it can't verify the developer, because the app isn't notarized yet. Go to **System Settings → Privacy & Security** and click **Open Anyway**. Or run:
   ```sh
   xattr -dr com.apple.quarantine /Applications/Still.app
   ```

### Windows

1. Download `Still_x.y.z_x64-setup.exe` from [Releases](https://github.com/A3In1/Still/releases/latest) and run it. It installs for your user only, with no admin rights. Requires Windows 10 or 11 (64-bit).
2. The installer isn't code-signed yet, so SmartScreen may say "Windows protected your PC". Click **More info → Run anyway**.
3. For iPhone photos (HEIC) and videos, install Microsoft's **HEIF Image Extensions** and **HEVC Video Extensions** from the Microsoft Store. AVIF needs the **AV1 Video Extension** and camera RAW the **Raw Image Extension** (built into Windows 11). Still reads these through Windows' own image system, so whatever Windows can open, Still can.
4. For videos, install [ffmpeg](https://ffmpeg.org/download.html) and make sure `ffmpeg` and `ffprobe` are on your PATH (for example `winget install Gyan.FFmpeg`). Still uses it for video thumbnails, lengths and Live Photo pairing.

### Linux

Download the `.AppImage` (updates itself), `.deb` or `.rpm` from [Releases](https://github.com/A3In1/Still/releases/latest). Needs WebKitGTK 4.1 and glibc 2.38 or later (Ubuntu 24.04+, Debian 13+, Fedora 39+). The `.deb` and `.rpm` recommend the rest; with the AppImage, install them yourself:

- **Videos:** `ffmpeg` (thumbnails, lengths, Live Photo pairing) and the GStreamer plugins for playback (`gstreamer1.0-plugins-good`, `-bad`, `-libav` on Ubuntu).
- **HEIC and AVIF:** `libheif1`, plus `libheif-plugin-libde265` on Ubuntu 24.04 and later and Debian 13. On Fedora, add `libheif-freeworld` from RPM Fusion: Fedora's own libheif has no HEVC decoder, so it can't open iPhone photos.
- **Camera RAW:** LibRaw (`libraw23` on Ubuntu 24.04).

Still loads libheif and LibRaw when it starts, so it runs without them and just can't open those formats.

### What differs on Windows and Linux

Live Photo effects (loop, bounce, long exposure) and the "Use Apple hardware for face recognition" setting are macOS only, so Windows and Linux hide them. Faces run on the CPU there, which is slower on large libraries. JPEG XL opens on Windows with Microsoft's extension but not yet on Linux. The info panel shows camera details for photos; video details (codec, frame rate) are Mac only for now. Everything else (timeline, folders, People, text search, look-alikes, edits, trash, Live Photo playback and key photos) works the same.

### Updating

Still checks for updates every time it launches. You can also use **Still → Check for Updates…** in the menu bar (**Help → Check for Updates…** on Windows and Linux). When a new version has been downloaded, the item changes to **Restart to Update**. Click it and Still relaunches on the new version.

## How to use

1. **Choose a folder.** On first launch, pick the folder that holds your photos. Add more later with **Import** in the top bar or under **Settings → Library → Folders**.
2. **Browse.** Scroll the timeline, jump to a year from the sidebar, or switch between All / Months / Years. Double-click (or press Enter on) a photo to open it, then use ← → to move between photos.
3. **See details.** Open the info panel in the viewer for camera, date and location. Edit them inline; changes are written to the file's metadata.
4. **Find people.** Open **People** and run **Find faces**. Name the groups Still finds, then use **Review faces** to tidy up uncertain matches. The scan runs in the background and can be paused.
5. **Tune it.** **Settings** has the theme, the indexed folders, Live Photo and animation playback, and the media cache size limit.

Still never moves or deletes your originals unless you explicitly delete a photo from inside the app.

## Build from source

Requirements: Node.js, Rust and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system (on Linux: `libwebkit2gtk-4.1-dev` and friends; on Windows: the MSVC build tools). No Python is needed. On Windows, run the npm scripts from Git Bash, because `fetch:models` is a bash script.

```sh
npm install
npm run fetch:models   # face, text (OCR) and look-alike models into src-tauri/resources/models, checked by SHA-256
npm run tauri dev
```

The models run inside the app through ONNX Runtime (the `ort` crate; its prebuilt library is fetched by Cargo on the first build), on macOS, Windows and Linux. `fetch:models` reuses `~/.insightface/models/buffalo_l` when present, otherwise downloads buffalo_l once (~280 MB); PP-OCRv5 mobile (~21 MB) and DINOv2-small int8 (~24 MB) come from Hugging Face. Model weights are excluded from git.

To build a local app bundle, run `npm run build:desktop`. Because update signing is turned on, it needs the updater key:
`TAURI_SIGNING_PRIVATE_KEY=~/.tauri/still.key TAURI_SIGNING_PRIVATE_KEY_PASSWORD=… npm run build:desktop`

## Releasing (maintainers)

```sh
npm version patch            # bumps package.json (the single version source), commits, tags vX.Y.Z
git push --follow-tags       # GitHub Actions builds the DMG + updater files into a draft release
gh release edit vX.Y.Z --draft=false --latest   # publish: the website and in-app updater pick it up
```

The website in `site/` deploys to GitHub Pages automatically on push to `main`.

## License

No license has been chosen yet, so all rights are reserved for now. Bundled third-party components and their licenses are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). The InsightFace face models are for non-commercial use only.
