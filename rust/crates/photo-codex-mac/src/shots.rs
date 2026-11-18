//! Developer screenshots: `PHOTO_CODEX_GUI_SHOTS=<dir>` walks the main screens, saves each
//! window as `<dir>/NN-name.png` and quits. The window captures itself, so no screen-recording
//! permission is needed. Used to review visual changes.

use std::path::PathBuf;

use iced::window::Screenshot;
use photo_codex::app::App;

use crate::app::Route;

pub const ENV: &str = "PHOTO_CODEX_GUI_SHOTS";

/// Wait for async thumbnails and previews before each capture.
pub const SETTLE: std::time::Duration = std::time::Duration::from_millis(2500);

pub fn dir() -> Option<PathBuf> {
    std::env::var_os(ENV).map(PathBuf::from)
}

/// Screens to capture, in order.
pub fn routes(app: &App) -> Vec<(&'static str, Route)> {
    let mut out = vec![("gallery", Route::Gallery)];
    if let Some(p) = app
        .root
        .list_photos()
        .ok()
        .and_then(|v| v.into_iter().next())
    {
        out.push(("photo", Route::Photo(p.id)));
    }
    out.push(("styles", Route::Styles));
    if let Some(s) = app
        .root
        .list_styles()
        .ok()
        .and_then(|v| v.into_iter().next())
    {
        out.push(("style", Route::Style(s.id)));
    }
    out.push(("settings", Route::Settings));
    out
}

pub fn save(shot: &Screenshot, name: &str, index: usize) -> Option<PathBuf> {
    let dir = dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{index:02}-{name}.png"));
    let image = image::RgbaImage::from_raw(shot.size.width, shot.size.height, shot.rgba.to_vec())?;
    image.save(&path).ok()?;
    Some(path)
}
