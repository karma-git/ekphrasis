//! Versioned local PNG packs. Archive entry names are never filesystem paths.
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
};

use image::{ImageDecoder, RgbaImage};
use lumo_core::{store::Root, Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const MIB: u64 = 1024 * 1024;
const MAX_ARCHIVE: u64 = 64 * MIB;
const DIR: &str = "overlay-packs";
pub const MAX_STICKERS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub name: String,
    pub file: String,
    /// Percent of the short side at 100% scale.
    pub width: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sticker {
    pub pack: String,
    pub asset: Asset,
    pub position: [f32; 2],
    pub scale: u16,
    pub opacity: u8,
}

fn bad(e: impl std::fmt::Display) -> Error {
    Error::BadInput(format!("Invalid overlay pack: {e}"))
}

fn title(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 64 && !s.chars().any(char::is_control)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Asset {
    fn valid(&self) -> bool {
        title(&self.name)
            && (1..=100).contains(&self.width)
            && self.file.len() <= 100
            && self.file.strip_suffix(".png").is_some_and(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
    }
}

fn member<R: Read + Seek>(zip: &mut ZipArchive<R>, file: &str, limit: u64) -> Result<Vec<u8>> {
    let entry = zip.by_name(file).map_err(bad)?;
    let len = entry.size();
    if !entry.is_file() || entry.is_symlink() || len > limit {
        return Err(bad("expected a bounded regular file"));
    }
    let mut buf = Vec::new();
    entry.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 != len {
        return Err(bad("entry size mismatch"));
    }
    Ok(buf)
}

fn manifest<R: Read + Seek>(zip: &mut ZipArchive<R>, id: String) -> Result<Pack> {
    if !(2..=257).contains(&zip.len())
        || zip
            .decompressed_size()
            .is_none_or(|n| n > u128::from(MAX_ARCHIVE))
    {
        return Err(bad("invalid entry count or size"));
    }
    let m: Manifest = serde_json::from_slice(&member(zip, "manifest.json", 128 * 1024)?)?;
    let mut seen = HashSet::new();
    if m.version != 1
        || !title(&m.name)
        || m.assets.len() + 1 != zip.len()
        || !m
            .assets
            .iter()
            .all(|a| a.valid() && seen.insert(&a.file) && zip.index_for_name(&a.file).is_some())
    {
        return Err(bad("expected manifest v1 and unique PNG entries"));
    }
    Ok(Pack {
        id,
        name: m.name,
        assets: m.assets,
    })
}

fn decode(bytes: &[u8], budget: &mut u64) -> Result<RgbaImage> {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 * MIB);
    let decoder =
        image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(bad)?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    if w.max(h) > 8192
        || pixels > 8_000_000
        || pixels > *budget
        || !decoder.color_type().has_alpha()
    {
        return Err(bad("expected a PNG with alpha within pixel limits"));
    }
    *budget -= pixels;
    Ok(image::DynamicImage::from_decoder(decoder)
        .map_err(bad)?
        .into_rgba8())
}

fn directory(root: &Root) -> Result<PathBuf> {
    let path = root.base().join(DIR);
    if path.is_symlink() {
        return Err(bad("linked pack directory"));
    }
    Ok(path)
}

fn installed(root: &Root, id: &str) -> Result<ZipArchive<File>> {
    if !valid_id(id) {
        return Err(bad("invalid pack identifier"));
    }
    let dir = directory(root)?;
    let mut path = dir.join(format!("{id}.lumopack"));
    // Drafts refer to a content ID, so old packs need no data migration.
    if !path.try_exists()? {
        path.set_extension("ekpack");
    }
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_ARCHIVE)
    {
        return Err(Error::NotFound(format!(
            "Overlay pack {}. Import it again.",
            &id[..8]
        )));
    }
    ZipArchive::new(File::open(path)?).map_err(bad)
}

/// Publish one immutable file only after validating every member.
pub fn import(root: &Root, path: &Path) -> Result<Pack> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(bad("expected a regular file"));
    }
    let mut bytes = Vec::new();
    file.take(MAX_ARCHIVE + 1).read_to_end(&mut bytes)?;
    import_bytes(root, &bytes, None)
}

/// Local and downloaded packs share validation and atomic installation. Check
/// a download's pinned content ID before even opening the ZIP.
pub fn import_bytes(root: &Root, bytes: &[u8], expected_sha256: Option<&str>) -> Result<Pack> {
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err(bad("larger than 64 MiB"));
    }
    use std::fmt::Write as _;
    let mut id = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(id, "{byte:02x}").unwrap();
    }
    if expected_sha256.is_some_and(|expected| expected != id) {
        return Err(bad("downloaded HUD pack SHA-256 mismatch"));
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(bad)?;
    let pack = manifest(&mut zip, id)?;
    let mut budget = 128_000_000;
    for asset in &pack.assets {
        decode(&member(&mut zip, &asset.file, 8 * MIB)?, &mut budget)?;
    }
    let dir = directory(root)?;
    fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{}.lumopack", pack.id));
    let legacy = dest.with_extension("ekpack");
    if !dest.try_exists()?
        && legacy
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
        && fs::read(&legacy)? == bytes
    {
        return Ok(pack);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(bytes)?;
    if let Err(e) = tmp.persist_noclobber(&dest) {
        if e.error.kind() != std::io::ErrorKind::AlreadyExists
            || !dest.symlink_metadata()?.is_file()
            || dest.metadata()?.len() != bytes.len() as u64
            || fs::read(&dest)? != bytes
        {
            return Err(e.error.into());
        }
    }
    Ok(pack)
}

pub fn catalog(root: &Root) -> Result<Vec<Pack>> {
    let dir = directory(root)?;
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let mut packs = Vec::new();
    let mut seen = HashSet::new();
    for file in fs::read_dir(dir)? {
        let path = file?.path();
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("lumopack" | "ekpack")
        ) {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        if let Ok(pack) = installed(root, id).and_then(|mut z| manifest(&mut z, id.to_owned())) {
            packs.push(pack)
        }
    }
    packs.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(packs)
}

impl Sticker {
    pub fn new(pack: &Pack, asset: &Asset) -> Self {
        Self {
            pack: pack.id.clone(),
            asset: asset.clone(),
            position: [0.5, 0.5],
            scale: 100,
            opacity: 100,
        }
    }
    pub(super) fn valid(&self) -> bool {
        valid_id(&self.pack) && self.asset.valid()
    }
    fn image(&self, root: &Root) -> Result<RgbaImage> {
        let mut zip = installed(root, &self.pack)?;
        let bytes = member(&mut zip, &self.asset.file, 8 * MIB)?;
        let mut budget = 8_000_000;
        decode(&bytes, &mut budget)
    }

    pub fn thumbnail(&self, root: &Root) -> Result<RgbaImage> {
        let pixels = self.image(root)?;
        Ok(image::DynamicImage::ImageRgba8(pixels)
            .thumbnail(540, 148)
            .into_rgba8())
    }

    pub(super) fn render(&self, root: &Root, (w, h): (u32, u32)) -> Result<RgbaImage> {
        let mut pixels = self.image(root)?;
        let (sw, sh) = pixels.dimensions();
        let width = w.min(h) as f32 * f32::from(self.asset.width) * f32::from(self.scale) / 10000.;
        let factor = (width.min(w as f32) / sw as f32).min(h as f32 / sh as f32);
        let x = ((sw as f32 * factor).round() as u32).clamp(1, w);
        let y = ((sh as f32 * factor).round() as u32).clamp(1, h);
        // Filter premultiplied colours so transparent edges don't acquire black halos.
        for p in pixels.pixels_mut() {
            let alpha = u16::from(p[3]);
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * alpha + 127) / 255) as u8
            }
        }
        let mut out = image::imageops::resize(&pixels, x, y, image::imageops::FilterType::Triangle);
        super::unpremultiply(&mut out, self.opacity);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::{Hud, Layer, Layout};
    use image::{DynamicImage, ImageFormat, Rgba};
    use zip::write::SimpleFileOptions;

    fn sample(path: &Path, file: &str, version: u32, bytes: &[u8]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        let opts = SimpleFileOptions::default();
        zip.start_file("manifest.json", opts).unwrap();
        let data = serde_json::json!({"version":version,"name":"My pack","assets":[{"file":file,"name":"Test","width":50}]});
        zip.write_all(&serde_json::to_vec(&data).unwrap()).unwrap();
        zip.start_file(file, opts).unwrap();
        zip.write_all(bytes).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn reject_invalid_packs_before_installation() {
        let t = lumo_core::testing::test_root();
        let root = Root::new(t.path());
        let path = t.path().join("bad.zip");
        for (file, version) in [("../a.png", 1), ("a.png", 2), ("a.svg", 1), ("a.png", 1)] {
            sample(&path, file, version, b"not a PNG");
            assert!(import(&root, &path).is_err());
            assert!(catalog(&root).unwrap().is_empty());
        }
        assert!(installed(&root, "../../file").is_err());
    }

    #[test]
    fn legacy_packs_still_render_and_reimport_as_one_catalog_entry() {
        let t = lumo_core::testing::test_root();
        let root = Root::new(t.path());
        let source = t.path().join("stickers.ekpack");
        let mut buf = Cursor::new(Vec::new());
        RgbaImage::from_pixel(8, 4, Rgba([255, 0, 0, 255]))
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        sample(&source, "a.png", 1, buf.get_ref());
        let pack = import(&root, &source).unwrap();
        let current = directory(&root)
            .unwrap()
            .join(format!("{}.lumopack", pack.id));
        fs::rename(&current, current.with_extension("ekpack")).unwrap();
        assert_eq!(catalog(&root).unwrap(), std::slice::from_ref(&pack));
        let sticker = Sticker::new(&pack, &pack.assets[0]);
        assert_eq!(sticker.image(&root).unwrap().dimensions(), (8, 4));
        assert_eq!(import(&root, &source).unwrap(), pack);
        assert!(!current.exists());
        fs::copy(current.with_extension("ekpack"), current).unwrap();
        assert_eq!(catalog(&root).unwrap(), [pack]);
    }

    #[test]
    fn saved_draft_uses_library_copy_and_preserves_layer_positions() {
        let t = lumo_core::testing::test_root();
        let root = Root::new(t.path());
        let path = t.path().join("stickers.zip");
        let mut buf = Cursor::new(Vec::new());
        RgbaImage::from_pixel(8, 4, Rgba([255, 0, 0, 255]))
            .write_to(&mut buf, ImageFormat::Png)
            .unwrap();
        sample(&path, "a.png", 1, buf.get_ref());
        let pack = import(&root, &path).unwrap();
        assert_eq!(import(&root, &path).unwrap(), pack);
        fs::remove_file(path).unwrap();
        assert_eq!(catalog(&root).unwrap(), std::slice::from_ref(&pack));
        let mut hud = Hud::new([""; 3]);
        hud.layout = Layout::Stickers;
        let mut s = Sticker::new(&pack, &pack.assets[0]);
        s.position = [0., 0.];
        hud.stickers.push(s.clone());
        s.position = [1., 1.];
        s.opacity = 50;
        hud.stickers.push(s);
        let saved: Hud = serde_json::from_slice(&serde_json::to_vec(&hud).unwrap()).unwrap();
        assert_eq!(
            saved
                .render_layer_in(Some(&root), Layer::Sticker(0), (120, 80))
                .unwrap()
                .dimensions(),
            (40, 20)
        );
        let out = saved
            .apply_in(Some(&root), DynamicImage::new_rgba8(120, 80))
            .unwrap()
            .into_rgba8();
        assert_eq!(out.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(out.get_pixel(119, 79).0, [255, 0, 0, 128]);
        assert_eq!(out.get_pixel(60, 40)[3], 0);
    }
}
