//! Export reusable, transparent PNGs with the same renderer as the desktop editor.
//! cargo run -p ek-imaging --example ps5_assets -- <output-directory>

use ek_imaging::hud::{Button, Hud};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("Expected an output directory")?,
    );
    std::fs::create_dir_all(&dir)?;
    for button in Button::ALL {
        let name = serde_json::to_value(button)?;
        let name = name.as_str().expect("button name");
        button.icon(512).save(dir.join(format!("{name}.png")))?;
    }
    for (lang, labels) in [
        ("ru", ["Разбить окно", "Вскрыть", "Скопировать ключ"]),
        ("en", ["Smash window", "Break in", "Clone key"]),
    ] {
        let menu = Hud::new(labels);
        let size = (4800, 4800);
        menu.layer(size)?
            .save(dir.join(format!("menu-{lang}.png")))?;
        for (row, name) in menu
            .rows
            .iter()
            .zip(["smash-window", "break-in", "clone-key"])
        {
            let item = Hud {
                rows: vec![row.clone()],
                ..menu.clone()
            };
            item.layer(size)?
                .save(dir.join(format!("{name}-{lang}.png")))?;
        }
    }
    Ok(())
}
