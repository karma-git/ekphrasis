//! Export reusable, transparent PNGs with the same renderer as the desktop editor.
//! cargo run -p lumo-imaging --example ps5_assets -- <output-directory>

use lumo_imaging::hud::{alarm_icon, Button, Character, Hud, Layer};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("Expected an output directory")?,
    );
    std::fs::create_dir_all(&dir)?;
    let size = (4800, 4800);
    alarm_icon(512).save(dir.join("alarm.png"))?;
    let mut switcher = Hud::new([""; 3]);
    for (name, active) in [("jason", Character::Jason), ("lucia", Character::Lucia)] {
        switcher.switcher.active = active;
        switcher
            .render_layer(Layer::Switch, size)?
            .save(dir.join(format!("switch-{name}.png")))?;
    }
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
        let mut car = menu;
        let slim_jim = if lang == "ru" {
            "Отмычка"
        } else {
            "Slim Jim"
        };
        car.car_menu([slim_jim, labels[0]]);
        car.layer(size)?.save(dir.join(format!("car-{lang}.png")))?;
        for (row, name) in car.rows.iter().zip(["slim-jim", "smash-window-alarm"]) {
            let item = Hud {
                rows: vec![row.clone()],
                ..car.clone()
            };
            item.layer(size)?
                .save(dir.join(format!("{name}-{lang}.png")))?;
        }
    }
    Ok(())
}
