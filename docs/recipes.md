# Style recipes

The Rust renderer accepts a JSON object with 1–64 operations. A v3 recipe can
combine global color, selective grading, spatial effects and geometry. Existing
v2 and unversioned recipes still work. Operations run in array order with one
exception. `auto_normalize` always runs first, even if appended later.

The [parser](../crates/ek-imaging/src/recipe.rs) rejects unknown operations and
operation fields. It clamps supported numeric settings to their ranges.

```json
{
  "version": 3,
  "kind": "script",
  "brief": "Warm film with gentle contrast",
  "summary": "Warm film",
  "ops": [
    {"op": "auto_normalize", "strength": 0.7},
    {"op": "adjust", "temperature": 25, "contrast": 12, "shadows": 15},
    {"op": "hsl", "bands": {"orange": {"luminance": 12}, "green": {"hue": -8, "saturation": -20}}},
    {"op": "clarity", "amount": 0.2},
    {"op": "curves", "rgb": [[0, 0.06], [0.5, 0.52], [1, 0.96]]},
    {"op": "split_toning", "shadows": {"hue": 210, "sat": 0.2}, "highlights": {"hue": 40, "sat": 0.25}},
    {"op": "vignette", "amount": -0.3},
    {"op": "grain", "amount": 0.05}
  ]
}
```

| Operation | Parameters |
| --- | --- |
| `adjust` | `exposure`: −2..2 EV; `contrast`, `highlights`, `shadows`, `temperature`, `tint`, `saturation`, `vibrance`: −100..100 |
| `auto_normalize` | Once per recipe. `strength` 0..1, default 1. Uses median exposure and a conservative white-balance estimate from the frame, leaving creative contrast to later ops |
| `hsl` | `bands` maps one or more of `red`, `orange`, `yellow`, `green`, `aqua`, `blue`, `purple`, `magenta` to adjustments. `hue` −180..180 degrees, `saturation` and `luminance` −100..100, all default to zero. Neighboring bands blend smoothly |
| `clarity` | `amount` −1..1. Enhance or soften local midtone contrast |
| `dehaze` | `amount` −1..1. Estimate and reduce local haze, or add haze with a negative amount |
| `curves` | `rgb`, `r`, `g`, `b`: 2..32 `[x,y]` points in 0..1; monotone cubic spline |
| `split_toning` | `shadows`, `highlights`: `{hue: 0..360, sat: 0..1}`; `balance`: −1..1 |
| `bw` | `mix`: `[r,g,b]` (Rec.709 luminance by default); `strength`: 0..1 |
| `lut` | `file`: a `.cube` file in the style directory, other than reserved `style.cube`; `strength`: 0..1 |
| `vignette` | `amount`: −1..1 (negative darkens); `radius`: 0..1.5; `softness` |
| `grain` | `amount`: 0..1; `size`: fraction of long side (default 0.0005); `seed` |
| `sharpen` | `amount`: 0..5; `radius_px` |
| `blur` | `radius`: sigma as a fraction of long side |
| `crop_aspect` | `aspect`: width/height; `anchor`: center/top/bottom/left/right |
| `rotate` | `degrees`: 90/180/270 clockwise |
| `flip` | `h`, `v` |
| `resize` | `max_side`: pixels |
| `crop` | One-off edits only: `x`, `y`, `w`, `h` as fractions in 0..1 |
| `canvas` | Manual framing. Clockwise `degrees` with expanded canvas, then optional `crop` object with fractional `x`, `y`, `w`, `h` and optional exact width/height `aspect` |
| `straighten` | One-off edits only: `degrees` −45..45 clockwise; empty corners are trimmed |

## Selective grading

`adjust`, `hsl`, `curves`, `split_toning`, `bw`, `lut`, `clarity`, `dehaze` and
`vignette` accept a `mask`. Choose `subject`, `background` or `people`, or supply
an object with `target`, `feather` (0..100 pixels) and `invert` (default false).

```json
{"ops":[
  {"op":"adjust","exposure":0.25,"mask":"subject"},
  {"op":"dehaze","amount":0.3,"mask":{"target":"background","feather":6}},
  {"op":"clarity","amount":-0.15,"mask":"people"}
]}
```

Masks use the local ONNX subject model and the people detector and segmenter.
First use may download model weights to the library's `models/` directory.
Masks are reused until a geometry change. An empty detection skips the op, even
for an inverted or background selection. A model error stops the render.

## Inspect and revise a version

The Mac **Tools** panel, CLI `tools apply --ops` and MCP `apply_tools` all
accept a recipe object. The manual controls and existing `adj`, `crop`,
`rotate` and `max_side` objects produce the same ordered recipe format.
Manual versions retain their legacy `ops` field too. Inline recipes cannot
read external LUTs.

New manual, script-style and precise recipe versions store the editable
`recipe` and the base version number in `parent`. View them in **Tools → JSON
recipe**, `ekphrasis --json photos show PHOTO_ID` or MCP `show_photo`.
Edit the JSON and click **Render** to create a sibling from the same parent.
This preserves the existing versions and avoids applying the grade twice.
MCP clients can pass that parent as `from` with the revised operation stack.

```sh
ekphrasis tools apply PHOTO_ID --from 0 --ops '{"ops":[{"op":"bw"}]}'
ekphrasis tools rerender PHOTO_ID --version 1
ekphrasis tools rerender PHOTO_ID --version 1 --ops '{"ops":[{"op":"bw","strength":0.6}]}'
```

Here version 1 is the result of the first command. Substitute the actual number
if the photo already has edits. Each new render reads the base photo again.
Keep any referenced `.cube` files in their original style or photo folder.
The recipe records their names, so changing a file changes the next render.

## Render and compare

```sh
ekphrasis style-render style.json before.jpg rendered.png --compare after.png
```

This hidden CLI command prints dimensions and mean difference from the optional
reference. Style compilation gives Codex the command to check its recipe.
For masks, the renderer uses `--root` or `EKPHRASIS_ROOT` to locate the
library's `models/` directory. Without an explicit root it reuses the library
when launched in a photo or style folder, otherwise it uses the working directory.

## LUTs and legacy styles

Compilation can bake color operations into a 17³ `.cube` LUT. Only global per-pixel operations, including HSL, can be baked. Recipes with masks,
normalization, local contrast, geometry or other spatial effects produce a LUT
marked `partial`. These effects are omitted from the LUT. The style screen reports how the LUT differs from the full recipe.

Legacy `style.py` files are no longer executed. Existing baked LUTs or generative
mode can still be used; recompiling converts a style to the current recipe workflow
and removes the old script. Back up a library before migrating older styles.
