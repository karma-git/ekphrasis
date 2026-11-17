//! Prompt text copied verbatim from codex_runner.py.

pub const EDIT_RULES: &str = r###"Rules:
- Produce exactly ONE edited image and save it as `{out}` in the current directory.
- For semantic or creative edits (remove/add objects, change background, relight, retouch,
  change style) use your built-in image generation tool to edit the image,
  then copy the generated file to `{out}`.
- For precise deterministic edits (crop, rotate, flip, resize, brightness, contrast,
  exposure, saturation, white balance, sharpen, black-and-white, film look) prefer a small
  Python script with Pillow/numpy and keep the original resolution unless asked otherwise.
  Python with Pillow and numpy installed: `{python}`
- Do not modify or delete `{src}` or any other existing file.
- Finish with one short sentence, in the same language as the user request,
  describing what you changed."###;

pub const EDIT_TEMPLATE: &str = r###"You are a photo editor working in the current directory.
The attached image is the file `{src}`.

User request:
{request}

Rules:
- Produce exactly ONE edited image and save it as `{out}` in the current directory.
- For semantic or creative edits (remove/add objects, change background, relight, retouch,
  change style) use your built-in image generation tool to edit the image,
  then copy the generated file to `{out}`.
- For precise deterministic edits (crop, rotate, flip, resize, brightness, contrast,
  exposure, saturation, white balance, sharpen, black-and-white, film look) prefer a small
  Python script with Pillow/numpy and keep the original resolution unless asked otherwise.
  Python with Pillow and numpy installed: `{python}`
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
- For precise deterministic edits (crop, rotate, flip, resize, brightness, contrast,
  exposure, saturation, white balance, sharpen, black-and-white, film look) prefer a small
  Python script with Pillow/numpy and keep the original resolution unless asked otherwise.
  Python with Pillow and numpy installed: `{python}`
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
1. Decide whether the style can be reproduced DETERMINISTICALLY with code (color grading, tone curves,
   exposure, contrast, saturation, white balance, B/W, grain, vignette, crop to aspect ratio, resize,
   rotate, sharpen, blur…) or whether it needs GENERATIVE editing (adding/removing objects, changing
   backgrounds or content, painterly/AI restyling, relighting faces…).
2. If deterministic: write `style.py` in the current directory. Usage: `python style.py INPUT OUTPUT`.
   It must work on any photo (any size/orientation; use relative sizes, not hardcoded pixels),
   use only Pillow and numpy, preserve resolution unless the style is a crop/resize, handle RGBA input,
   and save OUTPUT as PNG. Test it with `{python} style.py {test_in} style_test.png` and make sure the
   result matches the reference result closely; iterate if it does not.
3. Write `style.json` in the current directory:
   {{"kind": "script" or "generative",
     "brief": "<2-4 sentences describing the target look precisely enough to reproduce it on other photos>",
     "summary": "<one short sentence in Russian for the UI>"}}
Do not modify reference images. Finish with the summary sentence."###;
