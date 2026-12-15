//! Upload import and the in-memory upload reports (port of `core.import_upload` and friends).

use std::collections::VecDeque;
use std::io::{BufRead, Cursor, Read, Seek};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use image::{metadata::Orientation, DynamicImage, ImageDecoder, ImageReader};
use moxcms::{ColorProfile, Layout};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::meta::{Extra, PhotoMeta, Version};
use crate::reference::{Reference, REFERENCE_FILE};
use crate::store::{new_id, now, Root};

/// Pillow's `MAX_IMAGE_PIXELS`; Python turns its warning into a rejection, so this is the limit.
pub const MAX_PIXELS: u64 = 89_478_485;

/// Keep EXIF out of working pixels, previews and files passed to external tools.
/// Existing libraries without this sidecar are valid.
const EXIF_FILE: &str = "v0.exif";

pub struct ImportedImage {
    pub image: DynamicImage,
    pub exif: Option<Vec<u8>>,
}

impl ImportedImage {
    pub fn save_exif(&self, photo_dir: &Path) -> Result<()> {
        if let Some(exif) = &self.exif {
            std::fs::write(photo_dir.join(EXIF_FILE), exif)?;
        }
        Ok(())
    }
}

impl Root {
    pub fn photo_exif(&self, pid: &str) -> Result<Option<Vec<u8>>> {
        let path = self.photo_dir(pid)?.join(EXIF_FILE);
        match std::fs::symlink_metadata(&path) {
            Ok(info) if info.is_file() => Ok(Some(std::fs::read(path)?)),
            Ok(_) => Err(Error::BadInput("Invalid EXIF sidecar".into())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

/// Public, device-independent profile for the editor's 8-bit RGB working space.
pub fn srgb_profile() -> Result<Vec<u8>> {
    // Encode once so the profile creation timestamp stays stable across a batch.
    static ICC: LazyLock<std::result::Result<Vec<u8>, String>> =
        LazyLock::new(|| ColorProfile::new_srgb().encode().map_err(|e| e.to_string()));
    ICC.clone().map_err(Error::Image)
}

/// Decode an image with EXIF orientation applied, refusing anything over `max_pixels`.
pub fn decode_oriented<R: BufRead + Seek>(reader: R, max_pixels: u64) -> Option<DynamicImage> {
    decode(reader, max_pixels).map(|decoded| decoded.image)
}

/// Normalize the working copy once. HEIC is decoded by ColorSync on macOS.
pub fn decode_for_import(bytes: &[u8], max_pixels: u64) -> Option<ImportedImage> {
    decode(Cursor::new(bytes), max_pixels).or_else(|| decode_heic(bytes, max_pixels))
}

fn decode<R: BufRead + Seek>(reader: R, max_pixels: u64) -> Option<ImportedImage> {
    let mut decoder = ImageReader::new(reader)
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > max_pixels {
        return None;
    }
    let mut exif = decoder
        .exif_metadata()
        .ok()?
        .filter(|data| !data.is_empty());
    // WebP writers sometimes include the JPEG APP1 prefix. All encoders here
    // expect the TIFF block alone.
    if let Some(data) = &mut exif {
        if data.starts_with(b"Exif\0\0") {
            data.drain(..6);
        }
    }
    let orientation = match exif
        .as_deref_mut()
        .and_then(Orientation::remove_from_exif_chunk)
    {
        Some(orientation) => orientation,
        None => decoder.orientation().ok()?,
    };
    let icc = decoder.icc_profile().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let mut image = if image.color().has_alpha() {
        DynamicImage::ImageRgba8(image.into_rgba8())
    } else {
        DynamicImage::ImageRgb8(image.into_rgb8())
    };
    if let Some(icc) = icc {
        // Never just retag P3 pixels as sRGB. Reject an unreadable or
        // unsupported embedded profile instead of silently shifting colours.
        let profile = ColorProfile::new_from_slice(&icc).ok()?;
        let (layout, pixels): (_, &mut [u8]) = match &mut image {
            DynamicImage::ImageRgb8(rgb) => (Layout::Rgb, rgb),
            DynamicImage::ImageRgba8(rgba) => (Layout::Rgba, rgba),
            _ => unreachable!(),
        };
        profile
            .create_in_place_transform_8bit(layout, &ColorProfile::new_srgb(), Default::default())
            .ok()?
            .transform(pixels)
            .ok()?;
    }
    Some(ImportedImage { image, exif })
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
        self.register_image(&bytes, filename, max_pixels, None)
    }

    pub fn import_reference(&self, path: &Path) -> Result<Option<String>> {
        let (reference, bytes) = Reference::read(self, path)?;
        self.register_image(
            &bytes,
            path.file_name().and_then(|n| n.to_str()),
            MAX_PIXELS,
            Some(reference),
        )
    }

    fn register_image(
        &self,
        bytes: &[u8],
        filename: Option<&str>,
        max_pixels: u64,
        reference: Option<Reference>,
    ) -> Result<Option<String>> {
        let Some(imported) = decode_for_import(bytes, max_pixels) else {
            return Ok(None);
        };
        let pid = new_id();
        let dir = self.data().join(&pid);
        std::fs::create_dir(&dir)?;
        let result = self.write_original(&dir, &pid, imported, filename, reference);
        if !matches!(result, Ok(Some(_))) {
            let _ = std::fs::remove_dir_all(&dir);
        }
        result
    }

    fn write_original(
        &self,
        dir: &Path,
        pid: &str,
        imported: ImportedImage,
        filename: Option<&str>,
        reference: Option<Reference>,
    ) -> Result<Option<String>> {
        imported.save_exif(dir)?;
        let im = imported.image;
        let lower = filename.unwrap_or_default().to_lowercase();
        let jpeg = !im.color().has_alpha() && (lower.ends_with(".jpg") || lower.ends_with(".jpeg"));
        let mut extra = Extra::new();
        let name = if let Some(reference) = reference {
            extra.insert("reference".into(), serde_json::to_value(reference)?);
            REFERENCE_FILE
        } else if jpeg {
            save_jpeg(&im, &dir.join("v0.jpg"), 95)?;
            "v0.jpg"
        } else {
            im.save(dir.join("v0.png"))
                .map_err(|e| Error::Image(e.to_string()))?;
            "v0.png"
        };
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
            extra,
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
fn decode_heic(bytes: &[u8], max_pixels: u64) -> Option<ImportedImage> {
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
        // Match the source profile (including HEIC colour properties) while
        // ColorSync still has the original, even if PNG omits the ICC chunk.
        .args([
            "--matchTo",
            "/System/Library/ColorSync/Profiles/sRGB Profile.icc",
            "-s",
            "format",
            "png",
        ])
        .arg(&input)
        .arg("--out")
        .arg(&output)
        .output()
        .ok()?;
    if !conversion.status.success() {
        return None;
    }
    let mut imported = decode(
        std::io::BufReader::new(std::fs::File::open(output).ok()?),
        max_pixels,
    )?;
    // PNG conversion can omit camera/GPS fields. Read the original HEIF
    // item directly. The output pixels are already oriented by macOS.
    if let Ok(original) = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)) {
        let mut data = original.buf().to_vec();
        let _ = Orientation::remove_from_exif_chunk(&mut data);
        imported.exif = Some(data);
    }
    Some(imported)
}

#[cfg(not(target_os = "macos"))]
fn decode_heic(_: &[u8], _: u64) -> Option<ImportedImage> {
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
        // Some sips versions move orientation into HEIF properties and
        // omit the EXIF item. Compare against what the encoder actually wrote.
        if let Ok(source) = exif::Reader::new().read_from_container(&mut Cursor::new(&oriented)) {
            let mut expected = source.buf().to_vec();
            let _ = Orientation::remove_from_exif_chunk(&mut expected);
            assert_eq!(root.photo_exif(&pid).unwrap(), Some(expected));
        }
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
        let path = root.data().join(&pid).join("v0.jpg");
        assert!(is_valid_image(&path));
        let sidecar = root.photo_exif(&pid).unwrap().unwrap();
        assert_eq!(
            Orientation::from_exif_chunk(&sidecar),
            Some(Orientation::NoTransforms)
        );
        let mut decoder = ImageReader::open(path).unwrap().into_decoder().unwrap();
        assert!(decoder.exif_metadata().unwrap().is_none());
    }

    #[test]
    fn p3_pixels_are_converted_and_srgb_pixels_and_alpha_are_preserved() {
        use image::{codecs::png::PngEncoder, ImageEncoder};
        let encode = |profile| {
            let mut buf = Vec::new();
            let mut encoder = PngEncoder::new(&mut buf);
            encoder.set_icc_profile(profile).unwrap();
            encoder
                .write_image(&[180, 90, 60, 127], 1, 1, image::ExtendedColorType::Rgba8)
                .unwrap();
            buf
        };
        let srgb = encode(srgb_profile().unwrap());
        let decoded = decode_for_import(&srgb, 1).unwrap();
        assert_eq!(decoded.image.as_bytes(), [180, 90, 60, 127]);
        assert!(decoded.exif.is_none());

        // P3 red has a wider gamut. Merely retagging this pixel would leave
        // all three values unchanged. The expected sRGB values follow the
        // Display P3 to sRGB matrix in linear light and the standard sRGB TRC.
        let p3 = encode(ColorProfile::new_display_p3().encode().unwrap());
        let decoded = decode_for_import(&p3, 1).unwrap();
        let actual = decoded.image.as_bytes();
        for (c, expected) in actual.iter().zip([193, 83, 51]) {
            assert!(c.abs_diff(expected) <= 2, "{actual:?}");
        }
        assert_eq!(actual[3], 127);
        assert!(decode_for_import(&encode(vec![0; 128]), 1).is_none());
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
