# Privacy and data

## What stays local

The library stores imported originals, derived versions, prompts, replies, style
references, downloaded models, Mac Instagram drafts and style batches. Batch records
in `batches/` can contain photo names, replies, logs, errors and QA results, even
after a photo is removed. Local tools, recipe
rendering, LUTs, and ONNX inference run on your computer. Downloading missing models
still contacts their upstream hosts.

## What leaves the computer

Features using Codex start your installed `codex` executable. They pass prompts and
selected images, which can include branch history, style references, QA images,
inpainting crops, or images for caption generation. Codex controls authentication,
remote processing, and its own logs/cache. Use your own account and review the
provider's current settings and terms before sending sensitive photos.

Ekphrasis does not bundle a shared account or credential. Do not publish credentials,
private photos, or logs containing sensitive prompts in issues or pull requests.

## Mac application files

| Data | Default location |
| --- | --- |
| Settings | `~/Library/Application Support/Ekphrasis/settings.json` |
| Cache | `~/Library/Caches/Ekphrasis/` |
| Daily logs | `~/Library/Logs/Ekphrasis/app.log.*` |
| Photos, styles, models, drafts | Chosen library folder |

`EKPHRASIS_GUI_PROFILE` redirects settings/cache/logs to `support/`, `cache/`, and
`logs/` beneath an isolated profile. Codex has its own data directories outside this
profile; isolating the GUI does not isolate Codex authentication or history.

## Backups and removal

Quit all Ekphrasis processes and back up the entire library, especially `data/`,
`styles/`, `batches/`, `instagram/`, and customized `presets.yaml`. Copying only the visible
export loses version history, prompts, and style references. Models can be downloaded
again. Application settings are backed up separately from the library.

Deleting a photo is destructive and is not a secure disk erase. Copies can remain
in exports, backups, caches, and Codex-managed storage. Deleting the app does not
remove the library or these other copies.
