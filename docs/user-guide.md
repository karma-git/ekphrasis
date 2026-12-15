# User guide

## Import and versions

Import files through the gallery or drag them into the Mac app. PNG, JPEG, and WebP
are supported by the core importer; the Mac app also converts HEIC/HEIF through
macOS. Import normalizes EXIF orientation and converts ICC-tagged RGB images
(including Display P3) to 8-bit sRGB. Colors outside the sRGB gamut can clip.
Untagged RGB images are treated as sRGB. Unreadable or unsupported profiles can
cause an import to be reported as invalid. The report shows a result for each file
so other images can still import.

The usual import keeps a working copy in the library. To leave originals in
their shoot folders, choose **Reference files…** in Gallery or run
`ekphrasis photos import --reference /path/to/frame.jpg`. Keep that drive
available. If the file moves, choose **Relink** on its gallery card or run
`ekphrasis photos relink PHOTO_ID /new/path/to/frame.jpg`. Relinking checks the
file size and SHA-256, so a different photo cannot silently replace the base of
an edit. Import changed files as new photos. Saved edits remain available when
the original is offline. Removing a reference from the library leaves its
original on disk.

Each photo has an ID, an imported original (`v0`), metadata, and a tree of derived
versions. Continue from any version to make a new branch. An AI edit receives only
that branch's prompt history. While a photo is processing, deletion and changes to
its current version are refused. Export preserves the version tree.

## Import a LUT

Choose **Styles → Import LUT (.cube)…** or run
`ekphrasis styles import-lut /path/to/film.cube`. A validated copy becomes a
ready local style named after the file. The CLI accepts `--name` for a custom
name. The LUT should use a 3D grid of 2 to 256 samples per axis and a normalized
0–1 input domain. Apply it in the gallery without Codex or a compilation step.

## Edit with words

Select a photo/version, describe the change, and start the edit. Ekphrasis runs Codex
as a subprocess and displays its event log. Codex can generate an image or write a
recipe that the Rust renderer executes for precise adjustments. A completed result
becomes a new version. Keep the app open until the job finishes.

Prompts and images used by these features are sent through Codex. See
[privacy and data](privacy.md) before editing sensitive images.

## Local tools

The Tools tab provides crop, flip, 90° rotation, straightening, resize, and light/color
adjustments. Crop ratios include free/original, square, portrait, and landscape
formats. Smart crop estimates a useful crop from image features. Auto adjusts light
and color. Double-click a slider to reset it.

Preview adjustments run on an image up to 1600 px; applying uses the full image and
creates a new version. The tool pipeline is flip → rotate → crop → resize → light
and color. Tools apply to the displayed version and do not call Codex.

## Erase and background

Paint a mask with the brush, erase unwanted strokes, and undo with the undo button or
Ctrl+Z. Person detection can select bystanders; the largest person is initially
protected. Click detected people to change selection.

Choose LaMa for local inpainting or Codex for generative filling with an optional
hint. Only the masked region is composited back, with edge blending. Background
operations use a subject mask to produce transparency, a solid color, or blur.
Use PNG export to retain transparency. Local processing still needs its models to
be downloaded once.

## Presets, styles, batches

`presets.yaml` in the library maps button labels to prompt text. Restart after editing
it. Presets insert text into photo-edit and new-style forms.

Save a photo's current branch as a style, or create one from written steps. A style
keeps a brief and, when available, reference before/after images. Compilation uses
Codex to choose a local recipe or a generative workflow. You can change the mode and
recompile. See [recipes](recipes.md) for the operation format.

Apply a style to selected or newly imported photos. “From original” starts at v0;
otherwise processing starts from the current version. Generative batches permit up
to two concurrent Codex runs. Results become new versions. Styles persist on disk;
running batches do not survive application exit.

A compiled recipe can have a baked color LUT. LUTs omit spatial operations such as
crop, blur, grain, and vignette. Optional Lab color harmonization pulls a generative
result toward its reference. Optional QA asks Codex to score results and retry; it
adds time and account usage and does not guarantee correctness.

## Export and Instagram drafts

Export JPEG, WebP, or PNG with quality and size controls. Export creates a separate
file without changing the library version. CLI and MCP export paths should be outside
the library. MCP explicitly enforces this boundary.

Every exported version includes an sRGB ICC profile and, by default, the original
photo's EXIF. **EXIF may include your location and an uncropped thumbnail.** To
share a file without EXIF, check **Remove EXIF (including GPS and camera data)**
in the Mac export dialog, pass `--strip-metadata` on the CLI, or set
`strip_metadata` to `true` in MCP. The sRGB profile stays in the exported file.
For EXIF too large for JPEG, choose PNG, WebP or remove EXIF.

On Mac, select gallery photos and choose the Instagram post action. Arrange square
or 4:5 frames and write a caption, optionally with Codex. Save drafts in
`<library>/instagram/`. Export creates a new folder containing numbered JPEGs at
1080×1080 or 1080×1350, `caption.txt`, and `post.json`. The post JPEGs always omit EXIF. Upload to Instagram manually.
