//! FFmpeg is optional. Only open local containers, with paths passed as argv.
use super::{t, Picture};
use image::DynamicImage;
use lumo_core::{store::Root, Error, Result};
use lumo_imaging::hud::Hud;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone)]
pub struct Clip {
    pub path: PathBuf,
    pub size: (u32, u32),
    pub duration: f64,
}

fn tool(name: &str) -> Result<Command> {
    let path = which::which(name).map_err(|_| {
        Error::BadInput(
            t(
                "Для видео установите FFmpeg с ffprobe и libx264.",
                "Install FFmpeg with ffprobe and libx264 to use video.",
            )
            .into(),
        )
    })?;
    let mut cmd = Command::new(path);
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm",
    ]);
    Ok(cmd)
}

fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let result = cmd.output()?;
    if result.status.success() {
        Ok(result.stdout)
    } else {
        let detail: String = String::from_utf8_lossy(&result.stderr)
            .chars()
            .take(500)
            .collect();
        Err(Error::Image(format!("FFmpeg · {detail}")))
    }
}

fn invalid() -> Error {
    Error::BadInput(
        t(
            "Выберите видео MP4, MOV, MKV или WebM до 4K.",
            "Choose an MP4, MOV, MKV or WebM video up to 4K.",
        )
        .into(),
    )
}

impl Clip {
    pub fn open(path: PathBuf) -> Result<Self> {
        if !path.is_file() {
            return Err(invalid());
        }
        let info = run(tool("ffprobe")?.args(["-select_streams","V:0","-show_entries",
            "stream=width,height,sample_aspect_ratio,duration:stream_side_data=rotation:format=duration","-of","json","-i"]).arg(&path))?;
        let data: serde_json::Value = serde_json::from_slice(&info)?;
        let v = &data["streams"][0];
        let width = v["width"].as_u64().ok_or_else(invalid)?;
        let height = v["height"].as_u64().ok_or_else(invalid)?;
        if width.saturating_mul(height) > 4096 * 2304 || width == 0 || height == 0 {
            return Err(invalid());
        }
        let sar = v["sample_aspect_ratio"]
            .as_str()
            .and_then(|s| s.split_once(':'))
            .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
            .filter(|s| s.is_finite() && *s > 0.)
            .unwrap_or(1.);
        let even = |x: f64| ((x / 2.).round() as u32).saturating_mul(2);
        let mut size = (even(width as f64 * sar), even(height as f64));
        if size.0.min(size.1) < 2 || size.0.max(size.1) > 4096 || size.0 * size.1 > 4096 * 2304 {
            return Err(invalid());
        }
        let rotation = v["side_data_list"]
            .as_array()
            .and_then(|list| list.iter().find_map(|s| s["rotation"].as_i64()))
            .unwrap_or(0);
        if rotation.rem_euclid(180) == 90 {
            size = (size.1, size.0)
        }
        let duration = [&v["duration"], &data["format"]["duration"]]
            .into_iter()
            .filter_map(|s| s.as_str()?.parse::<f64>().ok())
            .find(|d| d.is_finite() && *d > 0.)
            .unwrap_or(0.);
        Ok(Self {
            path,
            size,
            duration,
        })
    }

    pub fn frame(&self, seconds: f64) -> Result<Picture> {
        let (w, h) = self.size;
        let scale = (1600. / w.max(h) as f64).min(1.);
        let (width, height) = (
            (w as f64 * scale).round().max(1.) as u32,
            (h as f64 * scale).round().max(1.) as u32,
        );
        let raw = run(tool("ffmpeg")?
            .args(["-nostdin", "-ss", &seconds.to_string(), "-i"])
            .arg(&self.path)
            .args([
                "-map",
                "0:V:0",
                "-frames:v",
                "1",
                "-vf",
                &format!("scale={width}:{height},setsar=1"),
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                "pipe:1",
            ]))?;
        if raw.len() != (width * height * 4) as usize {
            return Err(Error::Image(
                t(
                    "Нет кадра, выберите другое время.",
                    "No frame here. Choose another time.",
                )
                .into(),
            ));
        }
        Ok(Picture {
            width,
            height,
            handle: iced::widget::image::Handle::from_rgba(width, height, raw),
        })
    }

    pub fn export(&self, root: &Root, hud: &Hud, dest: &Path) -> Result<()> {
        if dest.try_exists()? {
            return Err(Error::BadInput(
                t(
                    "Выберите новое имя для MP4. Файл уже существует.",
                    "Choose a new MP4 name. This file already exists.",
                )
                .into(),
            ));
        }
        let (w, h) = self.size;
        let overlay = hud.apply_in(Some(root), DynamicImage::new_rgba8(w, h))?;
        let layer = tempfile::Builder::new().suffix(".png").tempfile()?;
        overlay
            .save_with_format(layer.path(), image::ImageFormat::Png)
            .map_err(|e| Error::Image(e.to_string()))?;
        let output = tempfile::Builder::new()
            .suffix(".mp4")
            .tempfile_in(dest.parent().ok_or_else(invalid)?)?;
        // Like frame(), let FFmpeg autorotate before scaling. A queued frame in
        // a multi-input graph can retain its display matrix on FFmpeg 7.1.
        // Strip it after compositing so players never rotate the HUD again.
        let filter = format!(
            "[0:V:0]scale={w}:{h},setsar=1[base];\
             [base][1:v]overlay=eof_action=repeat:format=auto,format=yuv420p,\
             sidedata=mode=delete:type=DISPLAYMATRIX[out]"
        );
        run(tool("ffmpeg")?
            .args(["-nostdin", "-y", "-i"])
            .arg(&self.path)
            .arg("-i")
            .arg(layer.path())
            .args([
                "-filter_complex",
                &filter,
                "-map",
                "[out]",
                "-map",
                "0:a:0?",
            ])
            .args(["-c:v", "libx264", "-crf", "18", "-fps_mode", "vfr"])
            .args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"])
            .arg(output.path()))?;
        if output.as_file().metadata()?.len() == 0 {
            return Err(invalid());
        }
        output.persist_noclobber(dest).map_err(|e| e.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumo_imaging::hud::{pack, Layout};
    use std::fs;

    #[test]
    #[ignore = "requires FFmpeg, ffprobe and libx264"]
    fn export_with_and_without_audio() {
        let temp = lumo_core::testing::test_root();
        let root = Root::new(temp.path());
        let mut hud = Hud::new([""; 3]);
        hud.layout = Layout::Stickers;
        if let Some(path) = std::env::var_os("LUMO_TEST_PACK") {
            let p = pack::import(&root, Path::new(&path)).unwrap();
            hud.stickers.push(pack::Sticker::new(&p, &p.assets[0]));
        }
        let fixture = temp.path().join("test.lumopack");
        fs::write(&fixture, crate::testing::test_pack()).unwrap();
        let pack = pack::import(&root, &fixture).unwrap();
        let mut sticker = pack::Sticker::new(&pack, &pack.assets[0]);
        sticker.position = [1., 0.];
        hud.stickers.push(sticker);

        for sound in [true, false] {
            let input = temp.path().join(format!("test clip {sound}.mp4"));
            let mut gen = Command::new("ffmpeg");
            // A white square appears at the source's top left halfway through.
            gen.args([
                "-v", "error", "-f", "lavfi", "-i",
                "color=black:s=320x240:r=24:d=1,drawbox=x=0:y=0:w=40:h=40:color=white:t=fill:enable='gte(t,0.5)'",
            ]);
            if sound {
                gen.args(["-f", "lavfi", "-i", "sine=duration=1", "-c:a", "aac"]);
            }
            run(gen.args(["-c:v", "libx264"]).arg(&input)).unwrap();
            let rotated = temp.path().join(format!("phone-{sound}.mov"));
            run(Command::new("ffmpeg")
                .args(["-v", "error", "-display_rotation", "90", "-i"])
                .arg(&input)
                .args(["-c", "copy"])
                .arg(&rotated))
            .unwrap();
            check_export(&root, &hud, input, (320, 240), sound);
            check_export(&root, &hud, rotated, (240, 320), sound);
        }
    }

    fn check_export(root: &Root, hud: &Hud, input: PathBuf, size: (u32, u32), sound: bool) {
        let original = fs::read(&input).unwrap();
        let clip = Clip::open(input.clone()).unwrap();
        assert_eq!(clip.size, size);
        let (w, h) = size;
        let marker_y = if w < h { h - 20 } else { 20 };
        let marker = (marker_y * w + 20) as usize;
        for (seconds, white) in [(0., false), (23. / 24., true)] {
            let frame = clip.frame(seconds).unwrap();
            assert_eq!((frame.width, frame.height), size);
            let iced::widget::image::Handle::Rgba { pixels, .. } = frame.handle else {
                panic!("expected an RGBA preview")
            };
            assert_eq!(pixels[marker * 4] > 200, white);
        }
        assert!(clip.export(root, hud, &input).is_err());
        let output = root.base().join(format!("out-{w}-{sound}.mp4"));
        clip.export(root, hud, &output).unwrap();
        assert!(clip.export(root, hud, &output).is_err());
        assert_eq!(fs::read(&input).unwrap(), original);
        let out = Clip::open(output.clone()).unwrap();
        assert_eq!(out.size, size);
        assert!((out.duration - 1.).abs() < 0.05);
        let info = run(tool("ffprobe")
            .unwrap()
            .args([
                "-show_entries",
                "stream=codec_name,width,height:stream_side_data=rotation",
                "-of",
                "json",
                "-i",
            ])
            .arg(&output))
        .unwrap();
        let data: serde_json::Value = serde_json::from_slice(&info).unwrap();
        let streams = data["streams"].as_array().unwrap();
        let video = &streams[0];
        assert_eq!(video["width"], w);
        assert_eq!(video["height"], h);
        assert_eq!(video["codec_name"], "h264");
        assert!(video["side_data_list"]
            .as_array()
            .is_none_or(|list| list
                .iter()
                .all(|s| s["rotation"].as_i64().unwrap_or(0) == 0)));
        assert_eq!(streams.len(), if sound { 2 } else { 1 });
        if sound {
            assert_eq!(streams[1]["codec_name"], "aac");
        }

        let raw = run(tool("ffmpeg").unwrap().arg("-i").arg(&output).args([
            "-map", "0:v:0", "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1",
        ]))
        .unwrap();
        let (frames, remainder) = raw.as_chunks::<{ 320 * 240 * 3 }>();
        assert!(remainder.is_empty());
        assert_eq!(frames.len(), 24);
        for (i, frame) in frames.iter().enumerate() {
            assert_eq!(frame[marker * 3] > 200, i >= 12, "source frame {i}");
            // At 40% of the short side the red sticker covers 96 x 64 pixels.
            let red = |x: u32, y: u32| {
                let j = ((y * w + x) * 3) as usize;
                frame[j] > 200 && frame[j + 1] < 50 && frame[j + 2] < 50
            };
            assert!(red(w - 4, 4) && red(w - 92, 60), "HUD frame {i}");
            assert!(!red(w - 100, 4) && !red(w - 4, 68), "HUD bounds {i}");
        }
    }
}
