# User guide

## Desktop shortcuts

On Linux use Ctrl and on macOS use Command with the keys below.

| Keys | Action |
| --- | --- |
| O / E | Open photos / export the viewed version |
| 1 / 2 | Gallery / Styles |
| [ / ] | Previous / next version |
| Enter | Submit the edit prompt |
| Z | Undo a brush stroke |
| Comma / Q | Settings / quit |

## Import and versions

Import files through the gallery or drag them into the editor. PNG, JPEG, and WebP
are supported by the core importer. The Mac app also converts HEIC/HEIF through
macOS. Import normalizes EXIF orientation and converts ICC-tagged RGB images
(including Display P3) to 8-bit sRGB. Colors outside the sRGB gamut can clip.
Untagged RGB images are treated as sRGB. Unreadable or unsupported profiles can
cause an import to be reported as invalid. The report shows a result for each file
so other images can still import.

The usual import keeps a working copy in the library. To leave originals in
their shoot folders, choose **Reference files…** in Gallery or run
`lumo photos import --reference /path/to/frame.jpg`. Keep that drive
available. If the file moves, choose **Relink** on its gallery card or run
`lumo photos relink PHOTO_ID /new/path/to/frame.jpg`. Relinking checks the
file size and SHA-256, so a different photo cannot silently replace the base of
an edit. Import changed files as new photos. Saved edits remain available when
the original is offline. Removing a reference from the library leaves its
original on disk.

When both AI providers are off, the first photo opens in **Tools**. Lumo
remembers the last usable tab across photos and restarts. If AI becomes
unavailable, Lumo falls back to **Tools**. Choose **AI → Set up AI** to
configure a provider. Opening the editor sends nothing to a provider.

Each photo starts with an original (`v0`). Select a thumbnail to view a saved
version. The toolbar shows the file name, the viewed version and its parent.
For example, **v3 from v1** means the edit branched from v1. **Current v2**
means the photo still opens on v2. **Export v3** saves a copy of v3. Choose
**Make current** to open on v3 next time. Codex receives only the selected
branch's prompt history.

Hover over a shortened name or open **File** to read the full name.
**File → Delete…** asks before removing the photo and every version.
Choose **Cancel** or press Escape to keep them. While a photo is processing,
Lumo blocks deletion and changes to its current version.

In the gallery, select photos and choose **Pick**, **Reject**, or **Clear flag**.
The filter shows all, picked, rejected or unflagged photos. Changing it clears the
selection. To apply a style or create an Instagram draft with only the picks,
filter by **Picked** and choose **Select all**. Keep each draft to 20 photos or fewer.

## Import a LUT

Choose **Styles → Import LUT (.cube)…** or run
`lumo styles import-lut /path/to/film.cube`. A validated copy becomes a
ready local style named after the file. The CLI accepts `--name` for a custom
name. The LUT should use a 3D grid of 2 to 256 samples per axis and a normalized
0–1 input domain. Apply it in the gallery without Codex or a compilation step.

## Edit with words

Opening a photo fills the AI editor with **GTA VI Poster** by default. The
three buttons above the prompt switch illustration styles. Each replaces the
draft, which you can edit before sending. Opening a photo or picking a preset
sends nothing.

| Preset | What it asks the image model to draw |
| --- | --- |
| **GTA VI Poster** | A vertical 4:5 poster with a Vice City sunset and one logo at the bottom center. |
| **Studio Ghibli** | A hand-drawn scene with warm light and a watercolor background, keeping the original setting and aspect ratio. |
| **JJK · Shibuya** | A night scene inspired by the [SPECIALZ opening](https://www.youtube.com/watch?v=5yb2N3pnztU), with deep teal shadows, scarlet rim light and the original aspect ratio. |

Select the photo version you want to use, then choose **Create poster** or
**Illustrate**. With the prompt focused, Ctrl+Enter on Linux or Command+Enter
on macOS also confirms. All three presets use the **Image generation and fill**
provider shown in the editor. If it is unavailable, check **Settings → AI
providers**. The result becomes a new version. Check the composition and any
lettering before exporting, as they can vary.

Choose **Custom prompt** to clear the field for a regular edit. To change the
default for future photos, select a preset or **Custom prompt** in
**Settings → Editor → When opening a photo**.

For regular edits, describe the change and start the edit. By default Lumo runs Codex
as a subprocess and displays its event log. Codex can generate an image or write a
recipe that the Rust renderer executes for precise adjustments. A completed result
becomes a new version. Keep the app open until the job finishes.

Choose [AI providers](cli.md#ai-providers) for vision and image editing in
Settings. The chosen services receive prompts and images. See
[privacy and data](privacy.md) before editing sensitive images.

## PS5 controller prompts

Open a photo or illustration and choose **PS5**. Three white prompts appear
with their buttons on the right. Both the prompts and the character switch
work locally, even with all AI providers switched off.

- Edit a label or clear it to keep just the icon. Click the icon beside a
  label and choose from 21 controls. Use **+ Row**, **↑** and **×** to add,
  reorder and remove prompts.
- Click the shield in any row to add or remove a red alarm icon. **Buttons
  on left** moves the controls to the other side. Under **Car**, choose
  **EN** or **RU** to replace the rows with two prompts, **Slim Jim** (△)
  and **Smash Window** (□). Only the second row has an alarm.
- Choose **+ R1 Jason & Lucia** to add the character switch. Click a portrait
  to highlight it, or click **R1** to toggle the selection. Use the **×**
  beside a layer to hide it. **+** brings it back.
- Drag either layer on the photo. Click a layer to adjust its **Size**,
  **Opacity** or position independently. Click empty space to place the
  selected layer there.
- **Apply** creates a new full-resolution version. Reopen that version in
  **PS5** to edit the prompts over the clean parent photo.
- **Export** saves the photo with all visible layers, even before applying
  them. **Transparent PNG** saves the selected layer on its own. When both
  are visible this button reads **Prompts PNG** or **Characters PNG**.

### Install and use a HUD pack

Open **PNG packs** in the photo's **PS5** tab or in **Video HUD**.

- Choose **Download HUD pack** to get Anna's 79 PNGs (about 9 MB).
  Lumo contacts `media.andrewhorbach.com` only when you start or
  retry the download. It sends no photos or clips. The app checks the
  archive size and SHA-256 before installation. If the download fails,
  choose **Retry HUD pack download**.
- Choose **Import…** to install a local `.lumopack`, a legacy `.ekpack` or a ZIP
  with the same structure. Both editors can use installed packs offline.

Select the pack and a graphic, check its thumbnail and choose **+ Layer**.
The first imported layer hides the untouched default
prompts. Use **+ Prompts** to add them back. Choose **Replace** to swap the
selected graphic while keeping its placement, scale and opacity.

Add up to eight PNG layers. New layers appear on top. Select a layer by
name to reach it when graphics overlap. Text in a PNG is part of the image.
You can still add editable text with the built-in prompts.

Import validates the entire archive and keeps a copy in the library's
`overlay-packs/` folder. Importing the same bytes twice leaves one copy.
Changed packs have a new identifier so earlier edits keep their artwork.
Back up this folder with the library. If a pack is missing, import the
original archive again. The rendered photo version remains viewable.

### Create a pack

From a source checkout, use Python 3 to package a directory of transparent
PNGs. The output path must be new.

```sh
python3 scripts/pack_overlays.py ./graphics my-graphics.lumopack --name "My graphics"
cargo run --locked -p lumo-imaging --example check_pack -- my-graphics.lumopack
```

The optional second command validates and renders each graphic in a temporary
library. A `.lumopack` file is a ZIP containing only `manifest.json` and the PNGs
listed in it, all at the top level. For example, include `heart.png` and
the following UTF-8 manifest.

```json
{
  "version": 1,
  "name": "My graphics",
  "assets": [
    { "name": "Heart", "file": "heart.png", "width": 15 }
  ]
}
```

- `width` is an integer from 1 to 100. At 100% scale it sets the width
  as a percentage of the photo's shorter side. The graphic fits inside the photo.
- Names have 1–64 printable characters. Each file has a unique name of up to
  100 ASCII characters including the lowercase `.png` suffix. Use letters,
  digits, underscores and hyphens in the stem.
- Include 1–256 PNGs with alpha. Each may use up to 8 MiB, 8 million pixels
  and 8192 pixels per side. The total limit is 128 million pixels and
  64 MiB both compressed and uncompressed. The manifest limit is 128 KiB.
  Use stored or deflated ZIP entries.

## Add a HUD to a video

Video HUD needs `ffmpeg` and `ffprobe` on your `PATH`, with the `libx264`
encoder available to FFmpeg. Photo editing works without these tools.

- On macOS with Homebrew, run `brew install ffmpeg`.
- On Linux, install FFmpeg through your package manager. On Ubuntu or
  Debian, run `sudo apt install ffmpeg`.

Run `ffprobe -version` and `ffmpeg -hide_banner -encoders | grep libx264`
to check the installation, then restart Lumo.

1. In **Gallery**, choose **Video HUD…** and open a local MP4, MOV, M4V,
   MKV or WebM clip up to 4K. The clip stays outside the photo library.
2. Move the **Frame** slider and release it to preview another moment.
   Use **PNG packs** or the built-in prompts, drag the layers into place
   and adjust size and opacity. The same layout appears throughout the clip.
3. Choose **Export MP4…** and give the output a new name. The app writes
   H.264 video in the preview orientation and encodes the first audio track
   as AAC if present. Silent clips stay silent. Export leaves the source
   unchanged. Export before leaving the editor because video drafts are
   not saved as photo versions.

## Local tools

In **Tools**, open one section at a time. Switching sections keeps your edits.
Use Tab and Shift+Tab to move between controls and Enter to activate a button.

- **Crop** shows the grid. Choose Free, Original, 1:1, 4:5, 3:2, 2:3, 16:9 or
  9:16. Drag the frame or its handles, or focus the frame and use arrow keys to
  move it and Shift+arrow keys to resize it. You can also flip, rotate by 90°,
  straighten, set the long edge in pixels or use **Smart Crop**.
- **Light & Color** hides the grid. Use **Auto**, drag a slider or focus it
  and press the arrow keys. The highlighted span starts at zero. Double-click
  a slider or press Backspace while it has focus to reset that value.
- **Advanced** opens the [JSON recipe editor](recipes.md#inspect-and-revise-a-version).
  **Render** applies the recipe separately from the manual controls.

**Reset All** clears pending edits. **Create v1** (or the next version number)
applies manual edits to the displayed version at full resolution. Both controls
stay at the bottom of the inspector. Previews use up to 1600 px. The tool
pipeline is flip → rotate → crop → resize → light and color. Tools run locally.

## Erase and background

Paint a mask with the brush, erase unwanted strokes, and undo with the undo button or
Ctrl+Z. Person detection can select bystanders; the largest person is initially
protected. Click detected people to change selection.

Choose LaMa for local inpainting or your image provider for generative filling with an optional
hint. Only the masked region is composited back, with edge blending. Background
operations use a subject mask to produce transparency, a solid color, or blur.
Use PNG export to retain transparency. Local processing still needs its models to
be downloaded once.

## Presets, styles, batches

`presets.yaml` in the library maps button labels to prompt text. Reopen the photo
or the Styles screen after editing it. The desktop app shows the three built-in
illustration presets in older libraries without rewriting that file. To customize
their prompts, use the keys `Постер GTA VI`, `Студия Ghibli` and `JJK · Сибуя`
in either interface language. Presets insert text into photo-edit and new-style
forms.

Save a photo's current branch as a style, or create one from written steps. A style
keeps a brief and, when available, reference before/after images. Codex can choose a local recipe or a generative workflow. Direct vision providers
compile a local recipe. You can change the mode and
recompile. See [recipes](recipes.md) for the operation format.

Apply a style to selected or newly imported photos. “From original” starts at v0.
Otherwise each photo starts from the version selected when the batch was created.
Generative batches permit up to two concurrent AI requests.

For four or more photos, choose **Test batch first**. The app selects three to five
frames with different brightness, tonal distributions and aspect ratios. Only these
frames receive the style until you review the side-by-side previews. Generative tests
use your account just like a full run. Smaller selections run immediately.

- **Approve & run remaining** keeps successful samples and processes the rest.
- **Tweak style** rolls back the samples and opens the editor with the selection
  and “From original” setting preserved. Run a fresh test after adjusting the style.
- **Roll back samples** restores the previously selected versions. Test versions
  remain in history. If you have already switched versions, your choice stays intact.

Open **Styles → Batches** to revisit results or manage the queue. **Pause** lets
active photos finish. **Resume** processes unfinished photos after a pause or
unexpected exit. **Retry failed** repeats only failures. **Cancel Batch** stops
pending work and keeps completed results. Pause before quitting to save your place.
A changed style requires a new batch. If a queued photo's current version changed,
restore its previous selection before retrying or start a new batch.

A compiled recipe can have a baked color LUT. LUTs omit spatial operations such as
crop, blur, grain, and vignette. Optional Lab color harmonization pulls a generative
result toward its reference. Optional QA asks the vision provider to score results and guide retries. It
adds time and account usage and does not guarantee correctness.

## Export and Instagram drafts

Export JPEG, WebP, or PNG with quality and size controls. Export creates a separate
file without changing the library version. CLI and MCP export paths should be outside
the library. MCP explicitly enforces this boundary.

The desktop dialog keeps the photo and version you opened it on. Use Tab or
Shift+Tab to move between controls and Space to cycle formats. Escape or
**Cancel** closes the dialog without saving and returns focus to the editor.
If the selected version becomes unavailable, Export reports an error.

Every exported version includes an sRGB ICC profile and, by default, the original
photo's EXIF. **EXIF may include your location and an uncropped thumbnail.** To
share a file without EXIF, check **Remove EXIF (including GPS and camera data)**
in the export dialog, pass `--strip-metadata` on the CLI, or set
`strip_metadata` to `true` in MCP. The sRGB profile stays in the exported file.
For EXIF too large for JPEG, choose PNG, WebP or remove EXIF.

Select gallery photos and choose the Instagram post action. Arrange square
or 4:5 frames and write a caption, optionally with the vision provider. Save drafts in
`<library>/instagram/`. Export creates a new folder containing numbered JPEGs at
1080×1080 or 1080×1350, `caption.txt`, and `post.json`. The post JPEGs always omit EXIF. Upload to Instagram manually.
