//! `meta.json` and `style.meta.json` in the exact shape the Python app writes (design §2).
//!
//! Fields the Rust code does not know are kept in `extra` and written back unchanged,
//! so the Python version never loses data written by either side.

use std::{io::Write, path::Path};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::Result;

pub type Extra = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotoMeta {
    pub id: String,
    pub name: String,
    pub created: f64,
    pub size: (u32, u32),
    pub current: u32,
    pub versions: Vec<Version>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub n: u32,
    pub file: String,
    pub parent: Option<u32>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub reply: String,
    pub created: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    /// `mode`, `ops`, `style`, `attempts`, `score`, `mask_coverage`, …
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleMeta {
    pub id: String,
    pub name: String,
    pub created: f64,
    pub steps: Vec<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub brief: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub ref_before: Option<String>,
    #[serde(default)]
    pub ref_after: Option<String>,
    #[serde(default)]
    pub sample: Option<String>,
    /// `source`, `settings`, `lut`, `compiled`, `compile_log`, `error`, …
    #[serde(flatten)]
    pub extra: Extra,
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

/// Same format as Python `json.dumps(data, ensure_ascii=False, indent=2)`.
pub fn write_json<T: Serialize>(path: &Path, data: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(data)?;
    crate::atomic::replace_file(path, |file| file.write_all(&bytes))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fixture_root, FIXTURE_PHOTOS, FIXTURE_STYLE};

    fn assert_round_trip<T>(path: &Path)
    where
        T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let original: Value = read_json(path).unwrap();
        let typed: T = read_json(path).unwrap();
        write_json(path, &typed).unwrap();
        let again: T = read_json(path).unwrap();
        assert_eq!(typed, again);
        let written: Value = read_json(path).unwrap();
        assert_eq!(original, written, "{}", path.display());
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn photo_meta_round_trips_every_field() {
        let root = fixture_root();
        for pid in FIXTURE_PHOTOS {
            assert_round_trip::<PhotoMeta>(&root.path().join("data").join(pid).join("meta.json"));
        }
    }

    #[test]
    fn style_meta_round_trips_every_field() {
        let root = fixture_root();
        let path = root
            .path()
            .join("styles")
            .join(FIXTURE_STYLE)
            .join("style.meta.json");
        assert_round_trip::<StyleMeta>(&path);
    }

    #[test]
    fn legacy_metadata_retains_nested_key_order_and_fractional_timestamps() {
        let root = fixture_root();
        let path = root.path().join("data/0f1e2d3c4b5a/meta.json");
        let mut photo: PhotoMeta = read_json(&path).unwrap();
        photo.created = 1763200400.1234567;
        write_json(&path, &photo).unwrap();
        let saved: PhotoMeta = read_json(&path).unwrap();
        assert_eq!(saved.created.to_bits(), photo.created.to_bits());
        let ops = saved.versions[1].extra["ops"].as_object().unwrap();
        assert_eq!(
            ops.keys().map(String::as_str).collect::<Vec<_>>(),
            ["rotate", "flip_h", "flip_v", "crop", "max_side", "adj"]
        );
        assert_eq!(ops["adj"]["exposure"], 0.3);
    }

    #[test]
    fn unknown_fields_are_kept() {
        let root = fixture_root();
        let path = root.path().join("data/0f1e2d3c4b5a/meta.json");
        let meta: PhotoMeta = read_json(&path).unwrap();
        let v1 = &meta.versions[1];
        assert_eq!(v1.extra["mode"], "tools");
        assert_eq!(v1.extra["ops"]["crop"]["w"], 0.5);
        assert_eq!(meta.versions[0].seconds, None);
    }

    #[test]
    fn written_json_matches_python_layout() {
        let root = fixture_root();
        let path = root.path().join("data/a1b2c3d4e5f6/meta.json");
        let meta: PhotoMeta = read_json(&path).unwrap();
        write_json(&path, &meta).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("\"name\": \"лес.jpg\""),
            "non-ASCII must not be escaped"
        );
        assert!(text.contains("\n  \"versions\": [\n    {\n      \"n\": 0,"));
        assert!(text.contains("\"created\": 1763200000.5"));
    }
}
