//! Desktop illustration presets, including libraries created before they shipped.

use std::{fmt, sync::LazyLock};

use ek_core::store::{parse_presets, Root};
use ekphrasis::app::EditMode;
use serde::{Deserialize, Serialize};

use crate::i18n;

pub const PRESETS: &str = include_str!("../../../presets.yaml");
static BUNDLED: LazyLock<Vec<(String, String)>> = LazyLock::new(|| parse_presets(PRESETS));

const POSTER_EN: &str = "Redraw the photo as a vertical GTA VI poster (4:5) with a single logo at the bottom center.
Preserve the main subject and camera angle. Keep each person's likeness, expression, age, skin tone, hair, clothes and pose. Add no people. Extend the background as needed.
Use crisp dark outlines, sculpted cel shading, violet shadows and turquoise highlights. Set the scene against Vice City palms and Art Deco hotels at a pink and peach sunset, with neon reflecting off a car.
Stack the white words “grand theft auto” in three lines with black outlines over a large VI with a violet, pink and gold gradient. Leave a margin and keep faces clear. No other lettering, logos or UI.";

const GHIBLI_EN: &str = "Redraw the photo as a warm, hand-drawn Studio Ghibli film still. Keep the aspect ratio, framing, camera angle and distinctive details of the location.
Preserve the main subject. Keep everyone's likeness, age, skin tone, hair, pose, expression and clothes. Use delicate, lively lines, soft cel shading and natural proportions.
Paint the background in watercolor and gouache with diffuse golden light, cool blue shadows and small everyday details. Suggest a soft breeze and a quiet sense of wonder.
Do not add characters, lettering, borders or logos.";

const SHIBUYA_EN: &str = "Redraw the photo as a single cinematic anime still inspired by SPECIALZ, the opening of the Shibuya Incident arc of Jujutsu Kaisen. Preserve the aspect ratio, main subject, camera angle and composition.
Keep each person's likeness, expression, age, skin tone, hairstyle, pose and clothing. Use sharp, fine ink lines, angular folds and bold planes of cel shading.
Shibuya at night. Deep blue-green shadows, a scarlet rim light along the silhouette, a narrow band of warm light across the face. Defocused traffic signals, glass and the diagonals of a city crossing in the distance. A tense pause just before movement.
No characters from the series, credits, logos, letterboxing or collage.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    #[default]
    GtaVi,
    Ghibli,
    Shibuya,
    Custom,
}

impl Preset {
    pub const ART: [Self; 3] = [Self::GtaVi, Self::Ghibli, Self::Shibuya];
    pub const OPTIONS: [Self; 4] = [Self::GtaVi, Self::Ghibli, Self::Shibuya, Self::Custom];

    fn key(self) -> &'static str {
        match self {
            Self::GtaVi => "Постер GTA VI",
            Self::Ghibli => "Студия Ghibli",
            Self::Shibuya => "JJK · Сибуя",
            Self::Custom => "Свой запрос",
        }
    }

    pub fn label(self) -> &'static str {
        i18n::tr(self.key())
    }

    pub fn mode(self) -> EditMode {
        if self == Self::Custom {
            EditMode::Prompt
        } else {
            EditMode::Generate
        }
    }

    fn english(self) -> &'static str {
        match self {
            Self::GtaVi => POSTER_EN,
            Self::Ghibli => GHIBLI_EN,
            Self::Shibuya => SHIBUYA_EN,
            Self::Custom => "",
        }
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

pub struct Presets {
    art: [(Preset, String); 3],
    pub others: Vec<(String, String)>,
}

impl Presets {
    /// Resolve embedded defaults without patching user files. Translate only unchanged prompts.
    pub fn load(root: &Root) -> Self {
        let mut others = root.presets();
        let art = Preset::ART.map(|preset| {
            let key = preset.key();
            let (_, bundled) = BUNDLED
                .iter()
                .find(|(name, _)| name == key)
                .expect("missing bundled illustration preset");
            let prompt = others
                .iter()
                .position(|(name, _)| name == key)
                .map(|index| others.remove(index).1)
                .filter(|text| text != bundled)
                .unwrap_or_else(|| i18n::choose(bundled, preset.english()).to_owned());
            (preset, prompt)
        });
        Self { art, others }
    }

    pub fn prompt(&self, preset: Preset) -> &str {
        self.art
            .iter()
            .find(|(kind, _)| *kind == preset)
            .map_or("", |(_, prompt)| prompt)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.art
            .iter()
            .map(|(kind, body)| (kind.label(), body.as_str()))
            .chain(
                self.others
                    .iter()
                    .map(|(name, body)| (i18n::tr(name), body.as_str())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_are_available_once_and_do_not_rewrite_old_libraries() {
        let t = tempfile::tempdir().unwrap();
        let prepared = crate::bootstrap::prepare(t.path()).unwrap();
        let root = &prepared.root;
        let presets = Presets::load(root);
        assert_eq!(presets.iter().count(), root.presets().len());
        assert!(presets
            .prompt(Preset::GtaVi)
            .contains("одним логотипом внизу по центру"));
        assert!(presets.prompt(Preset::Ghibli).contains("Studio Ghibli"));
        assert!(presets.prompt(Preset::Shibuya).contains("SPECIALZ"));
        assert!(presets.prompt(Preset::Custom).is_empty());

        let path = t.path().join("presets.yaml");
        let legacy = "Мой стиль: светлее\nВторой: темнее\n";
        std::fs::write(&path, legacy).unwrap();
        let restored = Presets::load(root);
        assert_eq!(restored.art, presets.art);
        let names: Vec<_> = restored.iter().map(|(name, _)| name).collect();
        assert_eq!(
            names,
            [
                "Постер GTA VI",
                "Студия Ghibli",
                "JJK · Сибуя",
                "Мой стиль",
                "Второй"
            ]
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);

        std::fs::write(&path, format!("{legacy}Студия Ghibli: Мой рисунок")).unwrap();
        let custom = Presets::load(root);
        assert_eq!(custom.iter().count(), 5);
        assert_eq!(custom.prompt(Preset::Ghibli), "Мой рисунок");
    }
}
