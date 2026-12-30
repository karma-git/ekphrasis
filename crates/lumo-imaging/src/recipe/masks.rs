//! A narrow boundary so the recipe interpreter does not depend on ONNX.

use image::{imageops, DynamicImage, GrayImage};
use lumo_core::Result;
use serde::Deserialize;

use super::{bad, finite};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskSource {
    Subject,
    People,
}

pub type MaskResolver<'a> =
    dyn Fn(MaskSource, &DynamicImage) -> Result<GrayImage> + Send + Sync + 'a;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Target {
    Subject,
    Background,
    People,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Selector {
    Short(Target),
    Detailed {
        target: Target,
        #[serde(default)]
        feather: f32,
        #[serde(default)]
        invert: bool,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Mask {
    source: MaskSource,
    feather: f32,
    invert: bool,
}

impl Selector {
    pub(super) fn resolve(self) -> Result<Mask> {
        let (target, feather, invert) = match self {
            Self::Short(target) => (target, 0.0, false),
            Self::Detailed {
                target,
                feather,
                invert,
            } => (target, feather, invert),
        };
        Ok(Mask {
            source: match target {
                Target::Subject | Target::Background => MaskSource::Subject,
                Target::People => MaskSource::People,
            },
            feather: finite("feather", feather)?.clamp(0.0, 100.0),
            invert: invert ^ matches!(target, Target::Background),
        })
    }
}

/// Reuse each expensive segmentation until geometry changes.
#[derive(Default)]
pub(super) struct Masks {
    subject: Option<GrayImage>,
    people: Option<GrayImage>,
}

impl Masks {
    pub(super) fn resolve(
        &mut self,
        mask: Mask,
        frame: impl FnOnce() -> DynamicImage,
        resolver: &MaskResolver<'_>,
    ) -> Result<Option<GrayImage>> {
        let slot = match mask.source {
            MaskSource::Subject => &mut self.subject,
            MaskSource::People => &mut self.people,
        };
        if slot.is_none() {
            let image = frame();
            let weights = resolver(mask.source, &image)?;
            if weights.dimensions() != (image.width(), image.height()) {
                return Err(bad("mask size differs from the current frame"));
            }
            *slot = Some(weights);
        }
        let weights = slot.as_ref().unwrap();
        // An empty detection must never turn into a full-frame edit, even if inverted.
        if !weights.iter().any(|&v| v != 0) || (mask.invert && weights.iter().all(|&v| v == 255)) {
            return Ok(None);
        }
        let mut weights = if mask.feather > 0.0 {
            imageops::fast_blur(weights, mask.feather)
        } else {
            weights.clone()
        };
        if mask.invert {
            imageops::invert(&mut weights);
        }
        Ok(Some(weights))
    }
}
