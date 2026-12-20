# Third-party notices

The [MIT license](LICENSE) covers Ekphrasis-authored material. It does not replace
licenses for dependencies, downloaded model weights, or user-provided images/LUTs.

## Rust dependencies

Direct dependencies are declared in `Cargo.toml` and each crate manifest;
`Cargo.lock` records the resolved graph. Notable components include iced, image,
ONNX Runtime via `ort`, rmcp, Tokio, and macOS integration crates. When distributing
binaries, collect the license texts/notices for the resolved dependency graph and
native runtime components. This file is not a complete binary-distribution notice
bundle or a legal clearance for every transitive dependency.

## Algorithm and workflow references

- Smart cropping uses a saliency approach inspired by
  [smartcrop.js](https://github.com/jwagner/smartcrop.js), whose upstream
  [license](https://github.com/jwagner/smartcrop.js/blob/main/LICENSE) is MIT.
- The mask/inpainting workflow was informed by
  [IOPaint](https://github.com/Sanster/IOPaint). Its upstream materials have their own
  [license](https://github.com/Sanster/IOPaint/blob/main/LICENSE).

These are attribution references, not statements that their code is vendored here.
Retain any required notices if copying or adapting upstream code in future changes.

## Downloaded models

Weights are downloaded on demand and are excluded from Git. The source URLs are
implemented in [`models.rs`](crates/ek-masks/src/models.rs).

| File | Purpose | Upstream |
| --- | --- | --- |
| `yolox_m.onnx` | Person detection | [YOLOX release](https://github.com/Megvii-BaseDetection/YOLOX/releases/tag/0.1.1rc0) |
| `u2net_human_seg.onnx` | Human segmentation | [rembg model release](https://github.com/danielgatis/rembg/releases/tag/v0.0.0), [U²-Net](https://github.com/xuebinqin/U-2-Net) |
| `isnet-general-use.onnx` | Subject/background segmentation | [rembg model release](https://github.com/danielgatis/rembg/releases/tag/v0.0.0), [DIS](https://github.com/xuebinqin/DIS) |
| `lama_fp32.onnx` | Inpainting | [Carve/LaMa-ONNX model card](https://huggingface.co/Carve/LaMa-ONNX), [LaMa](https://github.com/advimman/lama) |

Review the upstream code, checkpoint, conversion, and dataset terms for the exact
weights before redistributing them. Do not infer weight licensing from the rembg
wrapper's license or label every model MIT. The Carve model card currently identifies
its LaMa conversion as Apache-2.0. Models are not bundled in this source release.

## Repository assets

The PS5 photo overlay embeds the unmodified Open Sans Condensed Bold typeface
from the Debian `fonts-open-sans` package. Digitized data copyright (c) 2010–2011,
Google Corporation. The font is distributed under the
[Apache License 2.0](crates/ek-imaging/assets/fonts/Apache-2.0.txt).
Ekphrasis draws the controller icons, alarm shield, heart and selection
frames in code. The transparent double portrait in
`crates/ek-imaging/assets/hud/jason-lucia.webp` is an original illustration
created with OpenAI ImageGen for the photo overlay. No game files or
screenshots are bundled.

Fixture images in `tests/fixtures/` and app artwork in
`crates/ekphrasis-mac/assets/` are included under the project's MIT license.
The maintainer confirmed permission to publish these assets under MIT on 2026-11-30.
This confirmation does not extend to user photos, downloaded weights, or future
third-party sample images.


## Documentation screenshots

The Mac app displays a disposable library made by
[`screenshots.py`](scripts/release/screenshots.py). The source photos come from
[scikit-image 0.24.0](https://github.com/scikit-image/scikit-image/blob/v0.24.0/skimage/data/_fetchers.py).

- **DSCOVR launch** by SpaceX, public domain.
- **Coffee** by Rachel Michetti, courtesy of Pikolo Espresso Bar, CC0.
- **Chelsea** by Stefan van der Walt, CC0.

The example edits use the bundled Rust renderer. The downloaded originals are
kept in a temporary directory during capture and excluded from the packages.
