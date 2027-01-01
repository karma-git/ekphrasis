//! Project root, photos, version tree, styles and presets (port of `core.py`, design §2).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::error::{Error, Result};
use crate::meta::{read_json, write_json, Extra, PhotoMeta, StyleMeta, Version};

pub const IMAGE_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];
pub const BROKEN_HISTORY: &str = "История версий повреждена — выберите другую ветку";

/// The project directory with `data/`, `styles/`, `models/`, `presets.yaml`.
#[derive(Debug, Clone)]
pub struct Root {
    base: PathBuf,
    /// Tests set this: model downloads and other network access fail instead of running.
    pub offline: bool,
}

impl Root {
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self {
            base: base.into(),
            offline: false,
        }
    }

    /// `--root` / `LUMO_ROOT` when given, otherwise the current directory.
    pub fn resolve(arg: Option<PathBuf>) -> Result<Self> {
        let base = match arg {
            Some(p) => p,
            None => std::env::current_dir()?,
        };
        Ok(Self::new(std::path::absolute(base)?))
    }

    pub fn base(&self) -> &Path {
        &self.base
    }
    pub fn data(&self) -> PathBuf {
        self.base.join("data")
    }
    pub fn styles(&self) -> PathBuf {
        self.base.join("styles")
    }
    pub fn models(&self) -> PathBuf {
        self.base.join("models")
    }

    /// Create `data/` and `styles/`.
    pub fn ensure_dirs(&self) -> Result<()> {
        std::fs::create_dir_all(self.data())?;
        std::fs::create_dir_all(self.styles())?;
        Ok(())
    }

    // ---------- photos ----------

    pub fn photo_dir(&self, pid: &str) -> Result<PathBuf> {
        let d = self.data().join(checked_id(pid)?);
        if d.is_dir() {
            Ok(d)
        } else {
            Err(Error::NotFound(format!("photo {pid}")))
        }
    }

    pub fn load_meta(&self, pid: &str) -> Result<PhotoMeta> {
        read_json(&self.photo_dir(pid)?.join("meta.json"))
    }

    pub fn save_meta(&self, meta: &PhotoMeta) -> Result<()> {
        write_json(
            &self.data().join(checked_id(&meta.id)?).join("meta.json"),
            meta,
        )
    }

    /// Newest first, with stable ordering across processes for simultaneous imports.
    pub fn list_photos(&self) -> Result<Vec<PhotoMeta>> {
        let mut metas: Vec<PhotoMeta> = list_json(&self.data(), "meta.json")?;
        metas.sort_by(|a, b| {
            b.created
                .total_cmp(&a.created)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(metas)
    }

    /// Append a version and make it current.
    pub fn add_version(&self, pid: &str, new: NewVersion) -> Result<PhotoMeta> {
        let mut meta = self.load_meta(pid)?;
        meta.versions.push(Version {
            n: new.n,
            file: new.file,
            parent: Some(new.parent),
            prompt: Some(new.prompt),
            reply: new.reply,
            created: now(),
            seconds: Some(new.seconds),
            extra: new.extra,
        });
        meta.current = new.n;
        self.save_meta(&meta)?;
        Ok(meta)
    }

    // ---------- styles ----------

    pub fn style_dir(&self, sid: &str) -> Result<PathBuf> {
        let d = self.styles().join(checked_id(sid)?);
        if d.is_dir() {
            Ok(d)
        } else {
            Err(Error::NotFound(format!("style {sid}")))
        }
    }

    pub fn load_style(&self, sid: &str) -> Result<StyleMeta> {
        read_json(&self.style_dir(sid)?.join("style.meta.json"))
    }

    pub fn save_style(&self, style: &StyleMeta) -> Result<()> {
        write_json(
            &self
                .styles()
                .join(checked_id(&style.id)?)
                .join("style.meta.json"),
            style,
        )
    }

    pub fn list_styles(&self) -> Result<Vec<StyleMeta>> {
        let mut items: Vec<StyleMeta> = list_json(&self.styles(), "style.meta.json")?;
        items.sort_by(|a, b| b.created.total_cmp(&a.created));
        Ok(items)
    }

    pub fn presets(&self) -> Vec<(String, String)> {
        load_presets(&self.base.join("presets.yaml"))
    }
}

/// Everything `add_version` needs besides the timestamp.
#[derive(Debug, Clone, Default)]
pub struct NewVersion {
    pub n: u32,
    pub file: String,
    pub parent: u32,
    pub prompt: String,
    pub reply: String,
    pub seconds: u64,
    pub extra: Extra,
}

impl NewVersion {
    pub fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.extra.insert(key.to_owned(), value.into());
        self
    }
}

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// 12 hex characters, like `uuid.uuid4().hex[:12]`.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_owned()
}

/// Only ASCII letters and digits; anything else is treated as "not found".
pub fn checked_id(id: &str) -> Result<&str> {
    if !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(id)
    } else {
        Err(Error::NotFound(format!("id {id:?}")))
    }
}

fn list_json<T: serde::de::DeserializeOwned>(dir: &Path, file: &str) -> Result<Vec<T>> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(out);
    };
    for entry in entries {
        let path = entry?.path().join(file);
        if path.exists() {
            out.push(read_json(&path)?);
        }
    }
    Ok(out)
}

// ---------- version tree ----------

pub fn version(meta: &PhotoMeta, n: u32) -> Result<&Version> {
    meta.versions
        .iter()
        .find(|v| v.n == n)
        .ok_or_else(|| Error::NotFound("Нет такой версии".into()))
}

pub fn current_version(meta: &PhotoMeta) -> Result<&Version> {
    version(meta, meta.current)
}

pub fn next_version_n(meta: &PhotoMeta) -> u32 {
    meta.versions.iter().map(|v| v.n).max().map_or(0, |n| n + 1)
}

/// Versions from the root to `base_n` following parent links; errors on cycles, gaps and duplicates.
pub fn version_chain(meta: &PhotoMeta, base_n: u32) -> Result<Vec<&Version>> {
    let mut by_number = std::collections::HashMap::new();
    for v in &meta.versions {
        if by_number.insert(v.n, v).is_some() {
            return Err(Error::History("Duplicate version numbers".into()));
        }
    }
    let mut chain = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut number = Some(base_n);
    while let Some(n) = number {
        let v = by_number
            .get(&n)
            .filter(|_| visited.insert(n))
            .ok_or_else(|| Error::History("Missing version or cycle".into()))?;
        chain.push(*v);
        number = v.parent;
    }
    chain.reverse();
    Ok(chain)
}

/// Non-blank prompts of the branch ending at `base_n`, oldest first, trimmed.
pub fn branch_history(meta: &PhotoMeta, base_n: u32) -> Result<Vec<String>> {
    let chain = version_chain(meta, base_n).map_err(|_| Error::History(BROKEN_HISTORY.into()))?;
    Ok(chain
        .iter()
        .filter_map(|v| v.prompt.as_deref().map(str::trim))
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect())
}

// ---------- presets ----------

/// `name: prompt` pairs in file order; a missing or broken file gives no presets.
pub fn load_presets(path: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_presets(&text)
}

/// Parse a library or embedded preset file with the same ordering and trimming.
pub fn parse_presets(text: &str) -> Vec<(String, String)> {
    let Ok(serde_yaml_ng::Value::Mapping(map)) = serde_yaml_ng::from_str(text) else {
        return Vec::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let key = yaml_text(k)?.trim().to_owned();
            let value = yaml_text(v)?.trim().to_owned();
            (!value.is_empty()).then_some((key, value))
        })
        .collect()
}

fn yaml_text(v: serde_yaml_ng::Value) -> Option<String> {
    match v {
        serde_yaml_ng::Value::String(s) => Some(s),
        serde_yaml_ng::Value::Number(n) => Some(n.to_string()),
        serde_yaml_ng::Value::Bool(b) => Some(if b { "True" } else { "False" }.into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fixture_root, test_root};

    fn root_of(t: &crate::testing::TestRoot) -> Root {
        Root::new(t.path())
    }

    fn branched() -> (crate::testing::TestRoot, PhotoMeta) {
        let t = fixture_root();
        let meta = root_of(&t).load_meta("a1b2c3d4e5f6").unwrap();
        (t, meta)
    }

    #[test]
    fn chain_follows_parents_only() {
        let (_t, meta) = branched();
        let ns: Vec<u32> = version_chain(&meta, 3)
            .unwrap()
            .iter()
            .map(|v| v.n)
            .collect();
        assert_eq!(ns, [0, 1, 3]);
        assert_eq!(
            branch_history(&meta, 3).unwrap(),
            ["сделай теплее", "добавь зерно"]
        );
        assert!(branch_history(&meta, 0).unwrap().is_empty());
    }

    #[test]
    fn blank_prompts_are_skipped_and_trimmed() {
        let (_t, mut meta) = branched();
        meta.versions[1].prompt = Some("  ".into());
        meta.versions[3].prompt = Some("  третий ".into());
        assert_eq!(branch_history(&meta, 3).unwrap(), ["третий"]);
    }

    #[test]
    fn broken_chains_are_rejected() {
        let (_t, meta) = branched();
        let mutations: [fn(&mut PhotoMeta); 3] = [
            |m| {
                let dup = m.versions[0].clone();
                m.versions.push(dup)
            },
            |m| m.versions[3].parent = Some(99),
            |m| m.versions[3].parent = Some(3),
        ];
        for mutate in mutations {
            let mut broken = meta.clone();
            mutate(&mut broken);
            assert!(matches!(version_chain(&broken, 3), Err(Error::History(_))));
            assert!(
                matches!(branch_history(&broken, 3), Err(Error::History(m)) if m == BROKEN_HISTORY)
            );
        }
        assert!(version_chain(&meta, 99).is_err());
    }

    #[test]
    fn add_version_links_parent_and_becomes_current() {
        let t = fixture_root();
        let root = root_of(&t);
        let meta = root
            .add_version(
                "a1b2c3d4e5f6",
                NewVersion {
                    n: 4,
                    file: "v4.png".into(),
                    parent: 2,
                    prompt: "ещё".into(),
                    reply: "ok".into(),
                    seconds: 1,
                    ..Default::default()
                }
                .with("mode", "tools"),
            )
            .unwrap();
        assert_eq!(meta.current, 4);
        assert_eq!(next_version_n(&meta), 5);
        let v = version(&root.load_meta("a1b2c3d4e5f6").unwrap(), 4)
            .unwrap()
            .clone();
        assert_eq!(v.parent, Some(2));
        assert_eq!(v.extra["mode"], "tools");
    }

    #[test]
    fn listing_is_newest_first_and_ids_are_checked() {
        let t = fixture_root();
        let root = root_of(&t);
        let ids: Vec<String> = root
            .list_photos()
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["9a8b7c6d5e4f", "0f1e2d3c4b5a", "a1b2c3d4e5f6"]);
        assert_eq!(root.list_styles().unwrap().len(), 1);
        for bad in ["", "../data", "a.b", "абв"] {
            assert!(matches!(root.load_meta(bad), Err(Error::NotFound(_))));
        }
        assert!(matches!(
            root.load_meta("ffffffffffff"),
            Err(Error::NotFound(_))
        ));
        assert_eq!(new_id().len(), 12);
    }

    #[test]
    fn legacy_presets_keep_scalar_values_and_order_after_yaml_round_trip() {
        let text = include_str!("../../../tests/fixtures/legacy-profile/presets.yaml");
        let expected = [
            (
                "Warm light",
                "Make the shadows warmer.\nKeep the highlights.",
            ),
            ("Exposure", "0.12345678901234568"),
            ("Ч/Б", "Мягкий контраст"),
            ("Automatic", "True"),
            ("01", "001"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert_eq!(parse_presets(text), expected);
        let yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).unwrap();
        let saved = serde_yaml_ng::to_string(&yaml).unwrap();
        assert_eq!(parse_presets(&saved), expected);
        assert!(parse_presets("broken: [").is_empty());
    }

    #[test]
    fn presets_keep_file_order() {
        let t = fixture_root();
        let presets = root_of(&t).presets();
        assert_eq!(presets.len(), 2);
        assert_eq!(presets[0].0, "Тёплая плёнка");
        assert!(presets[0]
            .1
            .starts_with("Сделай в стиле тёплой цветной плёнки:\n- тёплый"));
        assert_eq!(presets[1], ("Ч/Б".into(), "Сделай чёрно-белым".into()));
        assert!(root_of(&test_root()).presets().is_empty());
    }
}
