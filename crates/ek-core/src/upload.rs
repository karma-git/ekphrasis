//! Upload import and the in-memory upload reports (port of `core.import_upload` and friends).

use std::collections::VecDeque;
use std::io::{BufRead, Cursor, Read, Seek};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageDecoder, ImageReader};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::meta::{Extra, PhotoMeta, Version};
use crate::store::{new_id, now, Root};

/// Pillow's `MAX_IMAGE_PIXELS`; Python turns its warning into a rejection, so this is the limit.
pub const MAX_PIXELS: u64 = 89_478_485;

/// Decode an image with EXIF orientation applied, refusing anything over `max_pixels`.
/// `Ok(None)` means "not a usable image" (the upload is reported as invalid).
pub fn decode_oriented<R: BufRead + Seek>(reader: R, max_pixels: u64) -> Option<DynamicImage> {
    let mut decoder = ImageReader::new(reader)
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > max_pixels {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut im = DynamicImage::from_decoder(decoder).ok()?;
    im.apply_orientation(orientation);
    Some(im)
}

/// Like Pillow `verify()`: the file has a known format and a readable header.
pub fn is_valid_image(path: &Path) -> bool {
    ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .is_some()
}

impl Root {
    /// Normalize an upload into `data/<id>/v0.*`; `Ok(None)` when it is not an image.
    pub fn import_upload(
        &self,
        mut file: impl Read,
        filename: Option<&str>,
    ) -> Result<Option<String>> {
        self.import_upload_limited(&mut file, filename, MAX_PIXELS)
    }

    pub fn import_upload_limited(
        &self,
        file: &mut dyn Read,
        filename: Option<&str>,
        max_pixels: u64,
    ) -> Result<Option<String>> {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let pid = new_id();
        let dir = self.data().join(&pid);
        std::fs::create_dir(&dir)?;
        let result = self.write_original(&dir, &pid, &bytes, filename, max_pixels);
        if !matches!(result, Ok(Some(_))) {
            let _ = std::fs::remove_dir_all(&dir);
        }
        result
    }

    fn write_original(
        &self,
        dir: &Path,
        pid: &str,
        bytes: &[u8],
        filename: Option<&str>,
        max_pixels: u64,
    ) -> Result<Option<String>> {
        let Some(im) = decode_oriented(Cursor::new(bytes), max_pixels)
            .or_else(|| decode_heic(bytes, max_pixels))
        else {
            return Ok(None);
        };
        let im = if im.color().has_alpha() {
            DynamicImage::ImageRgba8(im.into_rgba8())
        } else {
            DynamicImage::ImageRgb8(im.into_rgb8())
        };
        let lower = filename.unwrap_or_default().to_lowercase();
        let jpeg = !im.color().has_alpha() && (lower.ends_with(".jpg") || lower.ends_with(".jpeg"));
        let name = if jpeg { "v0.jpg" } else { "v0.png" };
        if jpeg {
            save_jpeg(&im, &dir.join(name), 95)?;
        } else {
            im.save(dir.join(name))
                .map_err(|e| Error::Image(e.to_string()))?;
        }
        let created = now();
        self.save_meta(&PhotoMeta {
            id: pid.to_owned(),
            name: filename.unwrap_or(name).to_owned(),
            created,
            size: (im.width(), im.height()),
            current: 0,
            versions: vec![Version {
                n: 0,
                file: name.into(),
                parent: None,
                prompt: None,
                reply: "Оригинал".into(),
                created,
                seconds: None,
                extra: Extra::new(),
            }],
            extra: Extra::new(),
        })?;
        Ok(Some(pid.to_owned()))
    }

    /// Import several files; one bad file never stops the others.
    pub fn import_uploads<'a, I, R>(&self, files: I) -> Result<Vec<UploadResult>>
    where
        I: IntoIterator<Item = (&'a str, R)>,
        R: Read,
    {
        let mut out = Vec::new();
        for (name, reader) in files {
            if name.is_empty() {
                continue;
            }
            let pid = self.import_upload(reader, Some(name))?;
            out.push(UploadResult {
                name: name.to_owned(),
                status: if pid.is_some() { "uploaded" } else { "invalid" }.into(),
                photo_id: pid,
            });
        }
        Ok(out)
    }
}

/// macOS supplies its own HEIF decoder. Conversion uses private temporary files;
/// the caller's original is never modified. Check dimensions before decoding.
#[cfg(target_os = "macos")]
fn decode_heic(bytes: &[u8], max_pixels: u64) -> Option<DynamicImage> {
    if bytes.get(4..8)? != b"ftyp"
        || !bytes
            .get(8..32)
            .unwrap_or(&[])
            .as_chunks::<4>()
            .0
            .iter()
            .any(|brand| matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1"))
    {
        return None;
    }
    let dir = tempfile::tempdir().ok()?;
    let input = dir.path().join("source.heic");
    let output = dir.path().join("decoded.png");
    std::fs::write(&input, bytes).ok()?;
    let properties = std::process::Command::new("/usr/bin/sips")
        .args(["-g", "pixelWidth", "-g", "pixelHeight"])
        .arg(&input)
        .output()
        .ok()?;
    if !properties.status.success() {
        return None;
    }
    let properties = String::from_utf8_lossy(&properties.stdout);
    let dimension = |key: &str| {
        properties
            .lines()
            .find_map(|line| line.trim().strip_prefix(key)?.trim().parse::<u64>().ok())
    };
    let (w, h) = (dimension("pixelWidth:")?, dimension("pixelHeight:")?);
    if w == 0 || h == 0 || w.checked_mul(h)? > max_pixels {
        return None;
    }
    let conversion = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "png"])
        .arg(&input)
        .arg("--out")
        .arg(&output)
        .output()
        .ok()?;
    if !conversion.status.success() {
        return None;
    }
    decode_oriented(
        std::io::BufReader::new(std::fs::File::open(output).ok()?),
        max_pixels,
    )
}

#[cfg(not(target_os = "macos"))]
fn decode_heic(_: &[u8], _: u64) -> Option<DynamicImage> {
    None
}

pub fn save_jpeg(im: &DynamicImage, path: &Path, quality: u8) -> Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(file, quality);
    im.to_rgb8()
        .write_with_encoder(enc)
        .map_err(|e| Error::Image(e.to_string()))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UploadResult {
    pub name: String,
    pub status: String,
    pub photo_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UploadReport {
    pub results: Vec<UploadResult>,
    pub batch_id: Option<String>,
}

/// Reports live 30 minutes, at most 100 at once, oldest evicted first.
pub struct UploadReports {
    ttl: Duration,
    limit: usize,
    items: Mutex<VecDeque<(String, Instant, UploadReport)>>,
}

impl Default for UploadReports {
    fn default() -> Self {
        Self::new(Duration::from_secs(30 * 60), 100)
    }
}

impl UploadReports {
    pub fn new(ttl: Duration, limit: usize) -> Self {
        Self {
            ttl,
            limit,
            items: Mutex::new(VecDeque::new()),
        }
    }

    pub fn save(&self, report: UploadReport) -> String {
        self.save_at(report, Instant::now())
    }

    pub fn get(&self, id: &str) -> Option<UploadReport> {
        self.get_at(id, Instant::now())
    }

    pub fn save_at(&self, report: UploadReport, now: Instant) -> String {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut items = self.items.lock().unwrap();
        items.retain(|(_, created, _)| now.duration_since(*created) < self.ttl);
        items.push_back((id.clone(), now, report));
        while items.len() > self.limit {
            items.pop_front();
        }
        id
    }

    pub fn get_at(&self, id: &str, now: Instant) -> Option<UploadReport> {
        let mut items = self.items.lock().unwrap();
        let pos = items.iter().position(|(key, _, _)| key == id)?;
        if now.duration_since(items[pos].1) >= self.ttl {
            items.remove(pos);
            return None;
        }
        Some(items[pos].2.clone())
    }

    pub fn ids(&self) -> Vec<String> {
        self.items
            .lock()
            .unwrap()
            .iter()
            .map(|(k, _, _)| k.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::test_root;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(w, h)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn jpeg_with_orientation(w: u32, h: u32, orientation: u16) -> Vec<u8> {
        let mut jpg = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(w, h)
            .write_to(&mut jpg, image::ImageFormat::Jpeg)
            .unwrap();
        let jpg = jpg.into_inner();
        // APP1 Exif segment with one IFD0 entry: Orientation (0x0112), SHORT, count 1.
        let mut tiff =
            b"MM\x00\x2a\x00\x00\x00\x08\x00\x01\x01\x12\x00\x03\x00\x00\x00\x01".to_vec();
        tiff.extend_from_slice(&orientation.to_be_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut app1 = b"Exif\x00\x00".to_vec();
        app1.extend_from_slice(&tiff);
        let len = (app1.len() + 2) as u16;
        let mut out = jpg[..2].to_vec();
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpg[2..]);
        out
    }

    #[test]
    fn mixed_uploads_keep_good_files() {
        let t = test_root();
        let root = Root::new(t.path());
        let good = png(16, 12);
        let files: Vec<(&str, &[u8])> = vec![
            ("a.png", &good),
            ("bad.png", b"not an image"),
            ("a.png", &good),
            ("cut.png", &good[..40]),
        ];
        let results = root.import_uploads(files).unwrap();
        let statuses: Vec<_> = results.iter().map(|r| r.status.as_str()).collect();
        assert_eq!(statuses, ["uploaded", "invalid", "uploaded", "invalid"]);
        assert_ne!(results[0].photo_id, results[2].photo_id);
        assert_eq!(std::fs::read_dir(root.data()).unwrap().count(), 2);
        let meta = root
            .load_meta(results[0].photo_id.as_ref().unwrap())
            .unwrap();
        assert_eq!(meta.size, (16, 12));
        assert_eq!(meta.versions[0].file, "v0.png");
        assert_eq!(meta.name, "a.png");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn heic_import_uses_macos_and_respects_pixel_limit() {
        let t = test_root();
        let original = t.path().join("fixture.png");
        std::fs::write(&original, png(40, 24)).unwrap();
        let heic = t.path().join("fixture.HEIC");
        let status = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(&original)
            .arg("--out")
            .arg(&heic)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
        let bytes = std::fs::read(&heic).unwrap();
        let root = Root::new(t.path());
        assert!(root
            .import_upload_limited(&mut Cursor::new(&bytes), Some("fixture.HEIC"), 100)
            .unwrap()
            .is_none());
        let pid = root
            .import_upload(Cursor::new(&bytes), Some("fixture.HEIC"))
            .unwrap()
            .unwrap();
        let meta = root.load_meta(&pid).unwrap();
        assert_eq!(meta.name, "fixture.HEIC");
        assert_eq!(meta.size, (40, 24));
        assert_eq!(meta.versions[0].file, "v0.png");
        assert_eq!(std::fs::read(&heic).unwrap(), bytes);
        let rotated_jpeg = t.path().join("orientation.jpg");
        std::fs::write(&rotated_jpeg, jpeg_with_orientation(40, 24, 6)).unwrap();
        let rotated = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(&rotated_jpeg)
            .arg("--out")
            .arg(&heic)
            .output()
            .unwrap();
        assert!(
            rotated.status.success(),
            "{}",
            String::from_utf8_lossy(&rotated.stderr)
        );
        let oriented = std::fs::read(&heic).unwrap();
        let pid = root
            .import_upload(Cursor::new(&oriented), Some("rotated.HEIC"))
            .unwrap()
            .unwrap();
        assert_eq!(root.load_meta(&pid).unwrap().size, (24, 40));
        assert_eq!(std::fs::read(&heic).unwrap(), oriented);
        assert!(decode_heic(b"broken", MAX_PIXELS).is_none());
    }

    #[test]
    fn jpeg_stays_jpeg_and_exif_is_applied() {
        let t = test_root();
        let root = Root::new(t.path());
        let pid = root
            .import_upload(Cursor::new(jpeg_with_orientation(20, 10, 6)), Some("p.JPG"))
            .unwrap()
            .unwrap();
        let meta = root.load_meta(&pid).unwrap();
        assert_eq!(meta.size, (10, 20));
        assert_eq!(meta.versions[0].file, "v0.jpg");
        assert!(is_valid_image(&root.data().join(&pid).join("v0.jpg")));
    }

    #[test]
    fn oversized_images_are_rejected_without_leftovers() {
        let t = test_root();
        let root = Root::new(t.path());
        let res = root
            .import_upload_limited(&mut Cursor::new(png(16, 12)), Some("a.png"), 100)
            .unwrap();
        assert_eq!(res, None);
        assert_eq!(std::fs::read_dir(root.data()).unwrap().count(), 0);
    }

    #[test]
    fn write_failure_cleans_up() {
        let t = test_root();
        let root = Root::new(t.path());
        let ok = root
            .import_upload(Cursor::new(png(4, 4)), Some("ok.png"))
            .unwrap()
            .unwrap();
        struct Failing;
        impl Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk"))
            }
        }
        assert!(root.import_upload(Failing, Some("x.png")).is_err());
        let names: Vec<_> = std::fs::read_dir(root.data())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, [ok]);
    }

    #[test]
    fn reports_expire_and_are_capped() {
        let reports = UploadReports::default();
        let report = || UploadReport {
            results: vec![],
            batch_id: None,
        };
        let t0 = Instant::now();
        let oldest = reports.save_at(report(), t0);
        assert_eq!(oldest.len(), 32);
        let mut newest = String::new();
        for _ in 0..100 {
            newest = reports.save_at(report(), t0);
        }
        assert_eq!(reports.ids().len(), 100);
        assert!(reports.get_at(&oldest, t0).is_none());
        assert!(reports.get_at(&newest, t0).is_some());
        let late = t0 + Duration::from_secs(30 * 60);
        assert!(reports
            .get_at(&newest, late - Duration::from_secs(1))
            .is_some());
        assert!(reports.get_at(&newest, late).is_none());
        let replacement = reports.save_at(report(), late);
        assert_eq!(reports.ids(), [replacement]);
    }
}
