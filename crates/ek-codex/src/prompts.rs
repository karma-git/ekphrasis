//! Prompts for Codex. Placeholders like `{src}` are filled once by `runner::format_prompt`;
//! `{{`/`}}` in a template are literal braces. Values (such as [`RECIPE_OPS`]) are inserted
//! as-is, so they use single braces.

pub const EDIT_TEMPLATE: &str = r###"You are a photo editor working in the current directory.
The attached image is the file `{src}`.

User request:
{request}

Rules:
- Produce exactly ONE edited image and save it as `{out}` in the current directory.
- For semantic or creative edits (remove/add objects, change background, relight, retouch,
  change style) use your built-in image generation tool to edit the image,
  then copy the generated file to `{out}`.
- For precise deterministic edits (crop, straighten, rotate, flip, resize, brightness, contrast,
  exposure, saturation, white balance, curves, sharpen, black-and-white, film look) do NOT write
  code. Write a JSON recipe `_recipe.json` = {{"ops": [ ... ]}} with the ops listed below and render it:
  `{renderer} style-render _recipe.json {src} {out}`
  Keep the original resolution unless asked otherwise. Recipe ops (run in order):
{ops}
- Do not modify or delete `{src}` or any other existing file.
- Finish with one short sentence, in the same language as the user request,
  describing what you changed.
{history}"###;

pub const STYLE_APPLY_TEMPLATE: &str = r###"You are a photo editor working in the current directory.
You must apply a saved STYLE to a new photo so that a whole series looks consistent.

Attached images, in order:
1. `{src}` — the NEW photo to edit (its content and composition must be preserved).
{ref_lines}
Style description:
{brief}

Original edit requests that defined this style:
{steps}

Edit image 1 so it gets the same look/treatment as the reference result, adapted to its own content.
{feedback}Rules:
- Produce exactly ONE edited image and save it as `{out}` in the current directory.
- For semantic or creative edits (remove/add objects, change background, relight, retouch,
  change style) use your built-in image generation tool to edit the image,
  then copy the generated file to `{out}`.
- For precise deterministic edits (crop, straighten, rotate, flip, resize, brightness, contrast,
  exposure, saturation, white balance, curves, sharpen, black-and-white, film look) do NOT write
  code. Write a JSON recipe `_recipe.json` = {{"ops": [ ... ]}} with the ops listed below and render it:
  `{renderer} style-render _recipe.json {src} {out}`
  Keep the original resolution unless asked otherwise. Recipe ops (run in order):
{ops}
- Do not modify or delete `{src}` or any other existing file.
- Finish with one short sentence, in the same language as the user request,
  describing what you changed."###;

pub const JUDGE_TEMPLATE: &str = r###"You are a strict photo-series QA reviewer. Do NOT create, modify or delete any files.

Attached images, in order:
1. SOURCE — a photo before editing.
2. RESULT — the same photo after an automatic style edit. This is what you are grading.
{ref_lines}
Target style:
{brief}

Grade the RESULT from 1 to 10:
- 9-10: same look as the reference result (colour, tone, contrast, mood, every requested element),
        source content and composition preserved, no artifacts;
- 6-8: clearly the same style with noticeable deviations;
- 1-5: wrong style, missing requested elements, broken content or heavy artifacts.

Reply with ONLY a JSON object, no markdown:
{{"score": <integer 1-10>, "reason": "<one or two sentences in Russian: what differs from the reference and what to fix>"}}"###;

pub const COMPILE_TEMPLATE: &str = r###"You are a photo pipeline engineer working in the current directory.
A user defined a photo editing STYLE that must later be applied to many other photos consistently.

Edit requests that define the style (applied in this order):
{steps}
{ref_block}
Your job:
1. Decide whether the style can be reproduced DETERMINISTICALLY with the operations listed below (colour
   grading, tone curves, exposure, contrast, saturation, white balance, B/W, split toning, grain, vignette,
   sharpen, blur, crop to aspect ratio, resize, 90° rotations, flips) or whether it needs GENERATIVE
   editing (adding/removing objects, changing backgrounds or content, painterly/AI restyling, relighting
   faces…). Do NOT write Python or any other code: the style is a declarative JSON recipe executed by
   Ekphrasis itself.
2. Write `style.json` in the current directory:
   {{"version": 3,
     "kind": "script" or "generative",
     "brief": "<2-4 sentences describing the target look precisely enough to reproduce it on other photos>",
     "summary": "<one short sentence in Russian for the UI>",
     "ops": [ ... ]}}
   `ops` is required when kind is "script" (omit it for "generative").
{ops}
   The recipe must work on any photo (any size/orientation), so never hardcode pixel positions.
   Keep resolution unless the style is a crop/resize. {test_block}
Do not modify reference images. Finish with the summary sentence."###;

/// Recipe ops shared by style compilation and precise edits (`ek_imaging::recipe`).
pub const RECIPE_OPS: &str = r###"   Ops run in order; colours are 0..1 floats; every field except `op` is optional unless marked
   required; unknown ops or fields are errors.
   - {"op":"adjust","exposure":-2..2 (EV),"contrast":-100..100,"highlights":-100..100,"shadows":-100..100,
      "temperature":-100..100 (+ warmer),"tint":-100..100 (+ magenta),"saturation":-100..100,
      "vibrance":-100..100} — the same sliders as the manual editor.
   - {"op":"auto_normalize","strength":0..1} — adaptive exposure and white balance once before all other ops.
   - {"op":"hsl","bands":{"orange":{"hue":-180..180 (degrees),"saturation":-100..100,"luminance":-100..100}}}
     Include one or more bands: red, orange, yellow, green, aqua, blue, purple, magenta.
   - {"op":"clarity","amount":-1..1} or {"op":"dehaze","amount":-1..1} for local contrast.
   - For selective light or color on adjust, hsl, clarity, dehaze, curves, split_toning, bw, lut,
     or vignette, add "mask":"subject"|"background"|"people" or
     "mask":{"target":"subject","feather":0..100 (px),"invert":false}. Requires local ONNX models.
   - {"op":"curves","rgb":[[x,y],…],"r":[…],"g":[…],"b":[…]} — monotone tone curves through 2..32 points
      in 0..1 (at least one curve; `rgb` first, then per channel). Use it for faded blacks, S-curves, cross-process.
   - {"op":"split_toning","shadows":{"hue":0..360,"sat":0..1},"highlights":{"hue":…,"sat":…},"balance":-1..1}
   - {"op":"bw","mix":[r,g,b] (channel weights, default luminance),"strength":0..1 (default 1)}
   - {"op":"lut","file":"<name>.cube" (required, a .cube file you create in this folder; not style.cube),
      "strength":0..1}
   - {"op":"vignette","amount":-1..1 (required; negative darkens corners),"radius":0..1.5 (default 0.75,
      1 = corner),"softness":0.01..1 (default 0.5)}
   - {"op":"grain","amount":0..1 (required, 0.03-0.1 is typical film),"size":0.0001..0.01 (grain cell as a
      fraction of the long side, default 0.0005),"seed":<integer>}
   - {"op":"sharpen","amount":0..5 (required),"radius_px":0.3..10 (default 1)}
   - {"op":"blur","radius":0..0.05 (required, Gaussian sigma as a fraction of the long side)}
   - {"op":"crop_aspect","aspect":<width/height, required>,"anchor":"center"|"top"|"bottom"|"left"|"right"}
   - {"op":"rotate","degrees":90|180|270 (required, clockwise)}
   - {"op":"flip","h":true|false,"v":true|false}
   - {"op":"resize","max_side":<pixels, required>} — downscale so the long side fits."###;

/// Extra ops for one-off edits only: they take photo-specific numbers, so styles never use them.
pub const EDIT_ONLY_OPS: &str = r###"   - {"op":"crop","x":0..1,"y":0..1,"w":0..1,"h":0..1} (all required) — keep this rectangle, as
      fractions of the current frame (x, y = top-left corner).
   - {"op":"straighten","degrees":-45..45 (required, clockwise)} — level the horizon; the empty
      corners are trimmed automatically."###;
