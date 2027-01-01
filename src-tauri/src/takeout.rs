//! Capture dates from a Google Photos export (Google Takeout).
//!
//! Google writes a small JSON file beside each photo and video. It holds the date Google Photos shows
//! for it, which is often the only one left: WhatsApp pictures, screenshots and many videos carry none
//! themselves. Still only reads these files.
//!
//! Google names them in several ways, all covered by the tests below:
//! - `IMG_1.jpg.json` in older exports, `IMG_1.jpg.supplemental-metadata.json` since late 2024.
//! - Everything before `.json` is cut to 46 characters, wherever that falls: `….mp4.supplemental-metada.json`,
//!   `….jpg..json`, or in the middle of a long photo name.
//! - Of several photos with one name, `IMG_1(2).jpg` belongs to `IMG_1.jpg.supplemental-metadata(2).json`.
//! - An edited copy (`IMG_1-edited.jpg`, in the account's language) and the video half of a Live Photo
//!   have no file of their own; they share the original's.
//!
//! A photo whose file is not plainly its own gets none: an uncertain date is better than a wrong one.
use std::{collections::HashMap, io::Read, path::PathBuf};

const SUFFIX: &str = ".supplemental-metadata";
/// A cut name is 46 characters long. A little slack, as it is unclear whether Google counts
/// characters or bytes, and whether a number like `(2)` counts; the title in the file has the last word.
const CUT: std::ops::RangeInclusive<usize> = 40..=47;
/// Real ones are a few KB.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// "-edited" as Google translates it, from the immich-go project's list. macOS may hand the accents and
/// Korean syllables back in pieces, so those are listed in both forms.
const EDITED: &[&str] = &[
    "-edited",
    "-editado",
    "-ha editado",
    "-modifié",
    "-modifie\u{301}",
    "-bearbeitet",
    "-modificato",
    "-bewerkt",
    "-edytowane",
    "-redigeret",
    "-muokattu",
    "-upravené",
    "-upravene\u{301}",
    "-отредактировано",
    "-відредаговано",
    "-编辑",
    "-編集済み",
    "-편집됨",
    "-\u{1111}\u{1167}\u{11ab}\u{110c}\u{1175}\u{11b8}\u{1103}\u{116c}\u{11b7}",
];
/// What the still half of a Live Photo, or the original of an edited copy, can be.
const STILLS: &[&str] = &["HEIC", "heic", "JPG", "jpg", "jpeg", "JPEG", "HEIF", "heif", "png", "PNG", "webp", "dng"];

pub struct Sidecar {
    name: String,
    /// The 2 of `IMG_1.jpg.supplemental-metadata(2).json`.
    number: Option<u32>,
    /// Changes when the file does, or when another one takes its place.
    pub stamp: String,
}

/// The JSON files of one folder, by what stands before the number and `.json`.
pub struct Sidecars {
    dir: PathBuf,
    files: HashMap<String, Vec<Sidecar>>,
}

impl Sidecars {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, files: HashMap::new() }
    }

    /// Takes any folder entry and keeps the JSON files. Links are not followed.
    pub fn add(&mut self, name: &std::ffi::OsStr, meta: &std::fs::Metadata) {
        let Some(name) = name.to_str().filter(|n| meta.is_file() && !n.starts_with('.')) else { return };
        let Some(base) = name.strip_suffix(".json") else { return };
        let (base, number) = split_number(base);
        let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
        self.files.entry(base.to_owned()).or_default().push(Sidecar {
            name: name.to_owned(),
            number,
            stamp: format!("{name}:{}:{}", modified.as_nanos(), meta.len()),
        });
    }

    /// The JSON file that describes the photo or video called `media`.
    pub fn find(&self, media: &str) -> Option<&Sidecar> {
        if self.files.is_empty() {
            return None;
        }
        let (stem, ext) = media.rsplit_once('.')?;
        // The literal name first: a photo can have been called "beach(1).jpg" before Google saw it.
        if let Some(own) = self.named(media, None) {
            return Some(own);
        }
        let (plain, number) = split_number(stem);
        if number.is_some() {
            if let Some(own) = self.named(&format!("{plain}.{ext}"), number) {
                return Some(own);
            }
        }
        if let Some(own) = self.without_extension(plain, number) {
            return Some(own);
        }
        let other_still = |stem: &str, number| STILLS.iter().find_map(|e| self.named(&format!("{stem}.{e}"), number));
        for original in originals(plain) {
            // "IMG_1-edited(2)" is how Google numbers it; "IMG_1(2)-edited" is the same photo.
            let (original, number) = match split_number(original) {
                (o, Some(n)) if number.is_none() => (o, Some(n)),
                _ => (original, number),
            };
            if let Some(shared) = self.named(&format!("{original}.{ext}"), number).or_else(|| other_still(original, number)) {
                return Some(shared);
            }
        }
        if ["mov", "mp4", "m4v"].iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            return other_still(plain, number);
        }
        None
    }

    /// The date Google Photos shows, in unix seconds. It is an exact instant, unlike most EXIF dates.
    pub fn taken(&self, sidecar: &Sidecar) -> Option<i64> {
        let json = self.read(sidecar)?;
        let value = &json["photoTakenTime"]["timestamp"];
        let taken = value.as_str().and_then(|t| t.trim().parse().ok()).or_else(|| value.as_i64())?;
        crate::scanner::clock_was_set(taken).then_some(taken)
    }

    fn read(&self, sidecar: &Sidecar) -> Option<serde_json::Value> {
        let file = std::fs::File::open(self.dir.join(&sidecar.name)).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES).read_to_end(&mut bytes).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn title(&self, sidecar: &Sidecar) -> Option<String> {
        let title = self.read(sidecar)?["title"].as_str()?.to_owned();
        Some(title.replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    }

    fn exact(&self, base: &str, number: Option<u32>) -> Option<&Sidecar> {
        self.files.get(base)?.iter().find(|s| s.number == number)
    }

    fn named(&self, media: &str, number: Option<u32>) -> Option<&Sidecar> {
        let full = format!("{media}{SUFFIX}");
        if let Some(found) = (media.len()..=full.len()).rev().find_map(|end| self.exact(&full[..end], number)) {
            return Some(found);
        }
        // The cut fell inside the photo's own name, so other long names may start the same way. The title
        // in the file is never cut, and tells them apart.
        let stem = media.rsplit_once('.').map_or(media, |(stem, _)| stem);
        for (end, _) in media.char_indices().rev() {
            let base = &media[..end];
            if base.len() < *CUT.start() {
                break;
            }
            let Some(files) = self.files.get(base).filter(|_| CUT.contains(&base.len()) || CUT.contains(&base.chars().count())) else {
                continue;
            };
            let fits = |s: &&Sidecar| self.title(s).is_some_and(|t| starts_like(&t, stem));
            let same = files.iter().find(|s| s.number == number);
            if let Some(found) = same.filter(fits) {
                return Some(found);
            }
            // Two names that differ only after the cut: Google numbers the second JSON file, not the photo.
            if number.is_none() && same.is_some() {
                if let Some(found) = files.iter().find(fits) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// A photo that had no extension in Google Photos gets one in the export, but its JSON file does not.
    fn without_extension(&self, stem: &str, number: Option<u32>) -> Option<&Sidecar> {
        let full = format!("{stem}{SUFFIX}");
        (stem.len()..=full.len())
            .rev()
            .find_map(|end| self.exact(&full[..end], number))
            .filter(|s| self.title(s).is_some_and(|t| t.chars().count() == stem.chars().count() && starts_like(&t, stem)))
    }
}

/// "IMG_1(2)" → ("IMG_1", 2).
fn split_number(name: &str) -> (&str, Option<u32>) {
    (|| {
        let (base, digits) = name.strip_suffix(')')?.rsplit_once('(')?;
        let plain = !base.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        Some((base, Some(digits.parse().ok().filter(|_| plain)?)))
    })()
    .unwrap_or((name, None))
}

/// The original's name, if `stem` is that of an edited copy. In a long name, "-edited" may be cut too.
fn originals(stem: &str) -> impl Iterator<Item = &str> {
    let long = stem.chars().count() >= *CUT.start();
    EDITED.iter().filter_map(move |suffix| {
        let cuts = suffix.char_indices().map(|(at, _)| at).filter(|at| long && *at >= 3);
        std::iter::once(suffix.len()).chain(cuts.rev()).find_map(|end| stem.strip_suffix(&suffix[..end]))
    })
    .filter(|original| !original.is_empty())
}

/// Whether a photo titled `title` can have been saved as `stem`, which may be shortened. Google replaces
/// characters that are not allowed in file names with "_".
fn starts_like(title: &str, stem: &str) -> bool {
    let mut title = title.chars();
    stem.chars().all(|s| title.next().is_some_and(|t| s == t || s == '_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which of `json` (name, title) each media file gets, in a folder holding all of them.
    fn check(case: &str, json: &[(&str, &str)], media: &[(&str, Option<&str>)]) {
        let dir = std::env::temp_dir().join(format!("still-takeout-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, title) in json {
            std::fs::write(dir.join(name), format!(r#"{{"title":"{title}","photoTakenTime":{{"timestamp":"1408104000"}}}}"#)).unwrap();
        }
        let mut sidecars = Sidecars::new(dir.clone());
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            sidecars.add(&entry.file_name(), &entry.metadata().unwrap());
        }
        for (name, expected) in media {
            assert_eq!(sidecars.find(name).map(|s| s.name.as_str()), *expected, "{case}: {name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_new_and_cut_names() {
        check(
            "names",
            &[
                ("IMG_1.jpg.json", "IMG_1.jpg"),
                ("IMG_2.JPG.supplemental-metadata.json", "IMG_2.JPG"),
                ("PXL_20240817_202602411.mp4.supplemental-metada.json", "PXL_20240817_202602411.mp4"),
                ("Screenshot_2019-03-04-10-11-12-345_app.png.sup.json", "Screenshot_2019-03-04-10-11-12-345_app.png"),
                ("a_photo_name_that_is_exactly_45_chars_lon.jpg..json", "a_photo_name_that_is_exactly_45_chars_lon.jpg"),
                ("metadata.json", "Photos from 2014"),
            ],
            &[
                ("IMG_1.jpg", Some("IMG_1.jpg.json")),
                ("IMG_2.JPG", Some("IMG_2.JPG.supplemental-metadata.json")),
                ("PXL_20240817_202602411.mp4", Some("PXL_20240817_202602411.mp4.supplemental-metada.json")),
                ("Screenshot_2019-03-04-10-11-12-345_app.png", Some("Screenshot_2019-03-04-10-11-12-345_app.png.sup.json")),
                ("a_photo_name_that_is_exactly_45_chars_lon.jpg", Some("a_photo_name_that_is_exactly_45_chars_lon.jpg..json")),
                // Neighbours never lend their date.
                ("IMG_3.jpg", None),
                ("IMG_1.png", None),
                ("IMG_11.jpg", None),
                ("IMG_1-2.jpg", None),
                ("metadata.jpg", None),
                ("noextension", None),
            ],
        );
    }

    #[test]
    fn numbered_duplicates() {
        check(
            "numbers",
            &[
                ("IMG_1.jpg.supplemental-metadata.json", "IMG_1.jpg"),
                ("IMG_1.jpg.supplemental-metadata(1).json", "IMG_1.jpg"),
                ("IMG_2.HEIC.json", "IMG_2.HEIC"),
                ("IMG_2.HEIC(2).json", "IMG_2.HEIC"),
                ("received_850086244414253.jpeg.suppl(1).json", "received_850086244414253.jpeg"),
                ("beach(1).jpg.supplemental-metadata.json", "beach(1).jpg"),
            ],
            &[
                ("IMG_1.jpg", Some("IMG_1.jpg.supplemental-metadata.json")),
                ("IMG_1(1).jpg", Some("IMG_1.jpg.supplemental-metadata(1).json")),
                // Its own file is missing. Another photo's date would be wrong.
                ("IMG_1(2).jpg", None),
                ("IMG_2(2).HEIC", Some("IMG_2.HEIC(2).json")),
                ("IMG_2(1).HEIC", None),
                ("received_850086244414253(1).jpeg", Some("received_850086244414253.jpeg.suppl(1).json")),
                ("received_850086244414253.jpeg", None),
                ("beach(1).jpg", Some("beach(1).jpg.supplemental-metadata.json")),
                ("beach.jpg", None),
            ],
        );
    }

    #[test]
    fn names_longer_than_the_limit_go_by_the_title() {
        let base = "Backyard_ceremony_wedding_photography_xxxxxxx_";
        assert_eq!(base.len(), 46);
        check(
            "long",
            &[
                (&format!("{base}.json"), &format!("{base}magnolia-181.jpg")),
                (&format!("{base}(1).json"), &format!("{base}rose-7.jpg")),
                ("original_1d4caa6f-16c6-4c3d-901b-9387de10e528_.json", "original_1d4caa6f-16c6-4c3d-901b-9387de10e528_PXL_1.jpg"),
                ("original_1d4caa6f-16c6-4c3d-901b-9387de10e528_(1).json", "original_1d4caa6f-16c6-4c3d-901b-9387de10e528_PXL_1.jpg"),
                ("What_s_this__It_s_a_very_long_name__isn_t_it_.json", "What&#39;s this? It&#39;s a very long name, isn&#39;t it, Mum.jpg"),
            ],
            &[
                (&format!("{base}magnolia-181.jpg"), Some(&format!("{base}.json"))),
                (&format!("{base}m.jpg"), Some(&format!("{base}.json"))),
                (&format!("{base}r.jpg"), Some(&format!("{base}(1).json"))),
                (&format!("{base}x.jpg"), None),
                ("original_1d4caa6f-16c6-4c3d-901b-9387de10e528_P.jpg", Some("original_1d4caa6f-16c6-4c3d-901b-9387de10e528_.json")),
                ("original_1d4caa6f-16c6-4c3d-901b-9387de10e528_P(1).jpg", Some("original_1d4caa6f-16c6-4c3d-901b-9387de10e528_(1).json")),
                ("original_1d4caa6f-16c6-4c3d-901b-9387de10e528_P(2).jpg", None),
                ("What_s_this__It_s_a_very_long_name__isn_t_it__.jpg", Some("What_s_this__It_s_a_very_long_name__isn_t_it_.json")),
            ],
        );
    }

    #[test]
    fn edited_copies_and_live_photo_videos_share_the_originals() {
        check(
            "shared",
            &[
                ("IMG_1.jpg.supplemental-metadata.json", "IMG_1.jpg"),
                ("IMG_1.jpg.supplemental-metadata(1).json", "IMG_1.jpg"),
                ("IMG_2.HEIC.supplemental-metadata.json", "IMG_2.HEIC"),
                ("IMG_2.HEIC.supplemental-metadata(1).json", "IMG_2.HEIC"),
                ("PXL_20220405_090200110.PORTRAIT.jpg.json", "PXL_20220405_090200110.PORTRAIT.jpg"),
                ("A_rather_long_photo_name_from_2014_x12345.jpg..json", "A_rather_long_photo_name_from_2014_x12345.jpg"),
                ("clip.mp4.supplemental-metadata.json", "clip.mp4"),
            ],
            &[
                ("IMG_1-edited.jpg", Some("IMG_1.jpg.supplemental-metadata.json")),
                ("IMG_1-edited(1).jpg", Some("IMG_1.jpg.supplemental-metadata(1).json")),
                ("IMG_1(1)-edited.jpg", Some("IMG_1.jpg.supplemental-metadata(1).json")),
                ("IMG_1-edited(2).jpg", None),
                ("IMG_2-bearbeitet.jpg", Some("IMG_2.HEIC.supplemental-metadata.json")),
                ("PXL_20220405_090200110.PORTRAIT-modifié.jpg", Some("PXL_20220405_090200110.PORTRAIT.jpg.json")),
                ("PXL_20220405_090200110.PORTRAIT-modifie\u{301}.jpg", Some("PXL_20220405_090200110.PORTRAIT.jpg.json")),
                ("A_rather_long_photo_name_from_2014_x12345-edite.jpg", Some("A_rather_long_photo_name_from_2014_x12345.jpg..json")),
                ("IMG_2.MOV", Some("IMG_2.HEIC.supplemental-metadata.json")),
                ("IMG_2(1).MP4", Some("IMG_2.HEIC.supplemental-metadata(1).json")),
                ("IMG_2(3).MP4", None),
                // The other way round is no Live Photo: a still beside a video's file.
                ("clip.jpg", None),
                ("-edited.jpg", None),
            ],
        );
    }

    #[test]
    fn photos_without_an_extension_in_google_photos() {
        check(
            "bare",
            &[("holiday.supplemental-metadata.json", "holiday"), ("IMG_1.json", "something else")],
            &[("holiday.jpg", Some("holiday.supplemental-metadata.json")), ("IMG_1.jpg", None)],
        );
    }

    #[test]
    fn only_a_real_date_counts() {
        let dir = std::env::temp_dir().join(format!("still-takeout-date-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let taken = |body: &str| {
            std::fs::write(dir.join("a.jpg.json"), body).unwrap();
            let mut sidecars = Sidecars::new(dir.clone());
            sidecars.add("a.jpg.json".as_ref(), &std::fs::metadata(dir.join("a.jpg.json")).unwrap());
            sidecars.taken(sidecars.find("a.jpg").unwrap())
        };
        assert_eq!(
            taken(
                r#"{"title":"a.jpg","description":"","imageViews":"12","creationTime":{"timestamp":"1766570000","formatted":"24 Dec 2025, 09:53:20 UTC"},
                "photoTakenTime":{"timestamp":"1408104000","formatted":"15 Aug 2014, 12:00:00 UTC"},"geoData":{"latitude":0.0,"longitude":0.0,"altitude":0.0}}"#
            ),
            Some(1_408_104_000)
        );
        assert_eq!(taken(r#"{"photoTakenTime":{"timestamp":"-94694400"}}"#), Some(-94_694_400), "scanned, dated 1967");
        assert_eq!(taken(r#"{"photoTakenTime":{"timestamp":1408104000}}"#), Some(1_408_104_000));
        for nothing in [
            r#"{"photoTakenTime":{"timestamp":"0"}}"#,
            r#"{"photoTakenTime":{"timestamp":"99999999999"}}"#,
            r#"{"photoTakenTime":{"timestamp":"soon"}}"#,
            r#"{"creationTime":{"timestamp":"1408104000"}}"#,
            r#"[{"SourceFile":"a.jpg"}]"#,
            "not json",
            "",
        ] {
            assert_eq!(taken(nothing), None, "{nothing}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
