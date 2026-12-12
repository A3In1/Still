//! The face model manifest (`resources/models/manifest.json`) and the thresholds that belong to
//! a model. Similarity scores shift whenever the detector or recogniser changes, so every cut-off
//! the People grouping uses travels with the model files instead of living in the code. Values the
//! manifest leaves out keep today's defaults (tuned for buffalo_l on 2026-12-01).
//!
//! `training/stillface.py` writes manifests and mirrors these names; keep the two in step.
use super::Result;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::RwLock;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tuning {
    /// Detector score a box needs to count as a face.
    pub det_thresh: f32,
    /// Detection score a face needs to seed or shape a group (weaker ones may only join).
    pub min_det: f32,
    /// Stage A: a waiting face joins an existing unnamed group at this similarity, this far ahead
    /// of the runner-up. Stricter than splitting: a wrong join mixes two people.
    pub join: f32,
    pub join_margin: f32,
    /// Stage B: two groups whose averages are this alike are one person.
    pub merge: f32,
    /// Stage C: a left-over face joins the closest group at this similarity and margin, without
    /// changing the group's average.
    pub leftover: f32,
    pub leftover_margin: f32,
    /// Fit check: a face less alike than this to the rest of its group is taken out.
    pub min_fit: f32,
    /// A new face is recognised as a named person at this similarity and margin.
    pub classify: f32,
    pub classify_margin: f32,
    /// On a re-scan with the same model, a face keeps its identity at this similarity.
    pub rematch: f32,
    /// Live photo and animation frames: the same person across frames.
    pub track: f32,
    pub track_overlap: f32,
    /// People whose averages are more alike than this are offered as a merge suggestion.
    pub suggest: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            det_thresh: 0.65,
            min_det: 0.7,
            join: 0.6,
            join_margin: 0.05,
            // On the user's library 2026-12-01, merging at 0.6–0.65 gave the same 36 groups from
            // 86; 0.5 starts joining more.
            merge: 0.6,
            leftover: 0.5,
            leftover_margin: 0.08,
            // On the user's library 2026-12-01, 0.35 removed exactly the odd faces a 2-way split
            // flagged (25 of 1317) and none from the 500-face group; 0.4 starts cutting into it.
            min_fit: 0.35,
            classify: 0.65,
            classify_margin: 0.08,
            rematch: 0.85,
            track: 0.70,
            track_overlap: 0.55,
            suggest: 0.5,
        }
    }
}

impl Tuning {
    fn check(&self) -> Result<()> {
        let all = [
            self.det_thresh, self.min_det, self.join, self.join_margin, self.merge, self.leftover, self.leftover_margin,
            self.min_fit, self.classify, self.classify_margin, self.rematch, self.track, self.track_overlap, self.suggest,
        ];
        if all.iter().any(|v| !v.is_finite() || *v < 0. || *v > 1.) {
            return Err("Invalid face model thresholds".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Manifest {
    /// The embedding space. A new recogniser needs a new version, which re-scans every photo.
    pub version: String,
    #[serde(default)]
    pub sha256: BTreeMap<String, String>,
    /// Where model files missing from the bundle are downloaded, with "{file}" for the name.
    #[serde(default)]
    pub url: Option<String>,
    /// Expected download sizes, so a wrong or endless response stops early.
    #[serde(default)]
    pub size: BTreeMap<String, u64>,
    #[serde(default)]
    pub thresholds: Tuning,
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let m: Self = serde_json::from_slice(bytes).map_err(|e| format!("Invalid face model manifest: {e}"))?;
        if m.version.trim().is_empty() {
            return Err("Invalid face model manifest: no version".into());
        }
        if m.sha256.values().any(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err("Invalid face model manifest: bad checksum".into());
        }
        if let Some(url) = &m.url {
            if !url.starts_with("https://") || !url.contains("{file}") {
                return Err("Invalid face model manifest: bad download address".into());
            }
        }
        m.thresholds.check()?;
        Ok(m)
    }

    pub fn read(dir: &Path) -> Result<Self> {
        Self::parse(&std::fs::read(dir.join("manifest.json")).map_err(|_| "Face models are not bundled".to_string())?)
    }
}

static TUNING: RwLock<Option<Tuning>> = RwLock::new(None);

/// The thresholds of the models in use (defaults until a manifest has been read).
pub fn tuning() -> Tuning {
    TUNING.read().ok().and_then(|t| *t).unwrap_or_default()
}

pub fn set_tuning(t: Tuning) {
    if let Ok(mut g) = TUNING.write() {
        *g = Some(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todays_manifest_keeps_todays_thresholds() {
        let m = Manifest::parse(include_bytes!("../../resources/models/manifest.json")).unwrap();
        assert_eq!(m.thresholds, Tuning::default());
        assert!(m.url.is_none());
    }

    #[test]
    fn thresholds_left_out_keep_their_defaults() {
        let m = Manifest::parse(br#"{"version":"v2","thresholds":{"join":0.55,"det_thresh":0.5}}"#).unwrap();
        assert_eq!(m.thresholds.join, 0.55);
        assert_eq!(m.thresholds.det_thresh, 0.5);
        assert_eq!(m.thresholds.merge, Tuning::default().merge);
    }

    #[test]
    fn rejects_unknown_or_impossible_values() {
        assert!(Manifest::parse(br#"{"version":"v2","thresholds":{"jion":0.55}}"#).is_err());
        assert!(Manifest::parse(br#"{"version":"v2","thresholds":{"join":1.5}}"#).is_err());
        assert!(Manifest::parse(br#"{"version":"v2","url":"http://x/{file}"}"#).is_err());
        assert!(Manifest::parse(br#"{"version":"v2","url":"https://x/model.onnx"}"#).is_err());
        assert!(Manifest::parse(br#"{"version":"v2","sha256":{"a.onnx":"xyz"}}"#).is_err());
        assert!(Manifest::parse(br#"{"version":""}"#).is_err());
    }
}
