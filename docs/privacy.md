# Privacy and data

## What stays local

The library stores imported originals, derived versions, prompts, replies, style
references, downloaded models, Instagram drafts and style batches. Batch records
in `batches/` can contain photo names, replies, logs, errors and QA results, even
after a photo is removed. Local tools, recipe
rendering, LUTs, and ONNX inference run on your computer. Downloading missing models
still contacts their upstream hosts.

For referenced imports, the original stays in its current location. The library
records the absolute path, byte count and SHA-256 digest. Photo metadata
returned to CLI or MCP clients may include that path. Back up the source
folders together with the library. Thumbnails, EXIF, edited versions and saved
style examples can still contain private information. File-based editors receive
a temporary working PNG instead of the referenced file.

## Photo metadata

New imports can store EXIF in `data/<photo-id>/v0.exif`. Protect it like the
photo itself. The EXIF can contain GPS location, capture time, camera or lens
identifiers, copyright, and an embedded thumbnail from before any edits. This
sidecar stays separate from working images.

**Export includes EXIF by default**, even for cropped or retouched versions.
For a private copy, choose **Remove EXIF** in the app, use `export --strip-metadata`,
or set MCP `export_photo`'s `strip_metadata` to `true`. This removes the whole
EXIF block from that export and keeps the generic sRGB profile. It leaves the
library sidecar and earlier exports unchanged. The Instagram post exporter
always omits EXIF from its JPEGs.

## What leaves the computer

Features using Codex start your installed `codex` executable. They pass prompts and
selected images, which can include branch history, style references, QA images,
inpainting crops, or images for caption generation. Codex controls authentication,
remote processing, and its own logs/cache. Use your own account and review the
provider's current settings and terms before sending sensitive photos.

[Direct AI providers](cli.md#ai-providers) receive the prompt and selected
images as PNGs without source filenames or embedded EXIF. For structured tasks
the long side is capped at 1280 pixels. Image edits may send full-resolution
inputs. Masked fill sends a context crop and a marked copy. In a generative
batch, enabling QA can send images to **both** configured providers. Stopping a
request locally cannot retract images already sent or prevent a provider charge.

Set API keys in the application environment. Provider selection is stored in
desktop settings when saved. Keys are never saved there or in a library. Only use
trusted compatible endpoints. Remote endpoints require HTTPS, redirects are
refused and custom endpoints use their own optional key.

Lumo does not bundle a shared account or credential. Do not publish credentials,
private photos, or logs containing sensitive prompts in issues or pull requests.

## Desktop application files

[Upgrading to Lumo](installation.md#upgrading-to-lumo) copies the previous
desktop settings if needed. Old profiles, logs and caches stay on disk.
Remove old profiles separately if you want to delete that history.

On Linux the defaults are `~/.config/lumo/settings.json`,
`~/.cache/lumo/` and `~/.local/state/lumo/logs/`. The app respects
`XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME`. The library stays
in the folder you choose.

On macOS the default paths are as follows.

| Data | Default location |
| --- | --- |
| Settings | `~/Library/Application Support/Lumo/settings.json` |
| Cache | `~/Library/Caches/Lumo/` |
| Daily logs | `~/Library/Logs/Lumo/app.log.*` |
| Photos, styles, models, drafts | Chosen library folder |

`LUMO_GUI_PROFILE` redirects settings/cache/logs to `support/`, `cache/`, and
`logs/` beneath an isolated profile. Codex has its own data directories outside this
profile; isolating the GUI does not isolate Codex authentication or history.

## Backups and removal

Quit all Lumo processes and back up the entire library, especially `data/`,
`styles/`, `batches/`, `instagram/`, and customized `presets.yaml`. Copying only the visible
export loses version history, prompts, and style references. Models can be downloaded
again. Application settings are backed up separately from the library.

Deleting a photo is destructive and is not a secure disk erase. Copies can remain
in exports, backups, caches, and Codex-managed storage. Deleting the app does not
remove the library or these other copies.
