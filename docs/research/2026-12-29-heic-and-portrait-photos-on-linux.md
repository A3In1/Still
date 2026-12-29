# How other photo apps show HEIC and iPhone portrait photos on Linux

Research for STILL-17 (GitHub issue #37), 2026-12-29. The owner asked how Immich and similar apps show HEIC and iPhone portrait photos, and how Still compares.

## Short answer

Every app we looked at does the same three things, and Still now does them too:

1. **libheif decodes the photo.** libheif is the open-source HEIF library from strukturag. It hands the HEVC (H.265) picture data to **libde265**, a separate decoder.
2. **Only the main picture is shown.** An iPhone portrait photo is one HEIC file that holds several images: the photo itself, a depth map, a portrait matte and sometimes an HDR gain map. Apps ask libheif for the *primary image* and ignore the rest.
3. **libheif turns the picture upright.** HEIC stores rotation in its own `irot`/`imir` boxes. libheif applies them while decoding, so the app must not apply the EXIF orientation a second time.

When a Linux photo app fails on HEIC, the usual cause is that libde265 isn't installed as a libheif plugin. The library is present, but it has no HEVC decoder.

## Immich

- Immich ships libheif in its own server Docker image. The image builds libheif, libvips, ImageMagick and LibRaw from source, and installs libde265 1.0.16 from Debian testing. Their comment: "libde265 v1.0.16 includes a fix for HDR images". Source: <https://github.com/immich-app/base-images/blob/main/server/Dockerfile>
- Immich never sends the HEIC itself to the browser. For each photo it makes a small JPEG thumbnail, a larger WebP preview and a blurred placeholder (thumbhash). If set up to, it also makes a full-size WebP when the browser can't show the original. Sources: <https://docs.immich.app/FAQ#why-are-there-so-many-thumbnail-generation-jobs>, <https://github.com/immich-app/immich/blob/main/server/src/services/media.service.ts>
- It decodes the original file's main image. It pulls embedded previews only out of RAW files, never out of HEIC. Its code never mentions depth maps or portrait mattes, so portrait photos show as the normal photo. Source: `media.service.ts` above.
- Immich can bundle everything because it runs as a server container. A desktop app installed from a `.deb` or `.rpm` relies on the system's packages instead.

## PhotoPrism

- PhotoPrism decodes HEIC through libvips built with libheif. The `heif-convert` (or `heif-dec`) command-line tool is its fallback. Source: <https://docs.photoprism.app/developer-guide/media/heif/>
- Its docs warn about rotation: libheif already applies `irot`/`imir`, and libvips does not apply the EXIF orientation again. Some early iPhone files store only an EXIF orientation, and those can show up sideways on the libvips path. Same source.
- Thumbnails are made with libvips. Source: <https://docs.photoprism.app/developer-guide/media/thumbnails/>

## libheif itself (used by digiKam, GNOME and the others)

- libheif decodes HEIC with libde265 by default. An ffmpeg decoder exists too, but libheif skips it when libde265 is there, because it "does not work correctly with all streams". Source: <https://github.com/strukturag/libheif>
- Since libheif 1.14, each decoder can be a separately installed **plugin**. `heif_init()` loads the plugins installed in the default plugin folder. Decoders compiled into the library work without it. Source: <https://github.com/strukturag/libheif/blob/master/libheif/api/libheif/heif_library.h>
- `heif_context_get_primary_image_handle` returns "the image that should be displayed primarily". Depth maps and other extra images sit behind separate calls (`heif_image_handle_get_depth_image_handle`, `heif_image_handle_get_auxiliary_image_handle`). An app that only asks for the primary image never sees them. Sources: `heif_context.h` and `heif_aux_images.h` in the same folder.
- `heif_have_decoder_for_format(heif_compression_HEVC)` tells an app whether a HEVC decoder is installed. It has existed since at least libheif 1.14. Source: `heif_decoding.h`.
- libheif reports a missing decoder in more than one way:
  - libheif 1.14 to 1.17 (Ubuntu 24.04 ships 1.17.6): "No decoding plugin installed for this compression format", which is error 11, subcode 6003. Source: <https://github.com/strukturag/libheif/issues/1250>
  - Some releases, including the one on Ubuntu 26.04: the vague "Decoder plugin generated an error: Unspecified" (error 7) for tiled photos, which is how iPhone photos are stored. libheif has since fixed this. Source: <https://github.com/strukturag/libheif/issues/1876>
- Desktop apps get HEIC through libheif too. libheif ships a gdk-pixbuf loader for GNOME apps, and digiKam uses libheif directly. Source: libheif README.

## Packages a Linux user needs

| Distribution | Packages |
|---|---|
| Ubuntu 24.04 and later | `libheif1` and `libheif-plugin-libde265` (the plugin package exists on noble: <https://packages.ubuntu.com/noble/libheif-plugin-libde265>) |
| Debian 13 | `libheif1` and `libheif-plugin-libde265` |
| Fedora | `libheif` plus `libheif-freeworld` from RPM Fusion. Fedora leaves out HEVC because of patents, and RPM Fusion's package adds the HEVC plugins. Source: <https://github.com/rpmfusion/libheif-freeworld/blob/master/libheif-freeworld.spec> |
| Arch | `libheif` (it already depends on `libde265`: <https://archlinux.org/packages/extra/x86_64/libheif/>) |

## How Still compares

| | Immich | PhotoPrism | Still (after PR #24 and this PR) |
|---|---|---|---|
| Decoder | libheif + libde265, bundled in Docker | libvips + libheif, `heif-convert` as fallback | libheif from the system, loaded when Still starts |
| Portrait photos | main image only | main image only | main image only |
| Rotation | applied by the decoder | libheif `irot`/`imir`, EXIF not applied again | libheif `irot`/`imir`, EXIF not applied again |
| Plugins loaded with `heif_init` | yes (built from source) | through libvips | yes (since PR #24) |
| No HEVC decoder | can't happen, it's bundled | error | the message tells the user which package to install (fixed in this PR) |

What this PR changes in Still: PR #24 added a message telling users to install `libheif-plugin-libde265`, but it checked for the wrong error number (3001, "unsupported image type", instead of 3000, "unsupported codec"). It also didn't know the codes real libheif versions use for a missing plugin, so the message almost never appeared. Still now recognises all three ways libheif reports a missing decoder. It also asks libheif directly whether a HEVC decoder is installed. The README now lists the Fedora package.

## Not done, and why

- **Bundling libheif and libde265 inside Still** (the Immich approach). This would work without any setup, but it makes the app bigger and is a new bundled component with its own licence (LGPL) and HEVC patent questions. It's the owner's call, so it's left as a possible follow-up.
- **Using the depth map** (for example, a "change the blur" feature). No other app we looked at does this either.
- **Testing against a real iPhone portrait HEIC on Linux.** There is no such file or Linux desktop on the deck server. CI checks the logic but not a real decode.
