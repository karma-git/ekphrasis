# Architecture

Lumo is a Rust workspace at the repository root. The native app, CLI, and stdio MCP server
share local services. Older Python and web implementations exist only in Git history.

```text
Cargo.toml
Cargo.lock
rust-toolchain.toml
Taskfile.yml             # local and CI commands
.pre-commit-config.yaml  # lint hook and manual test/build hooks
docs/schemas/            # JSON contracts for external consumers
crates/                  # each package has its own Cargo.toml and src/
tests/fixtures/          # shared test data
scripts/                 # bundle and documentation checks
site/                    # Quartz user documentation
```

Run [development tasks](../CONTRIBUTING.md#development) or Cargo from the repository root.

| Crate | Responsibility |
| --- | --- |
| `lumo-core` | Library storage, photo metadata, versions, jobs, locks, import, test isolation |
| `lumo-imaging` | Geometry, adjustments, smart crop, recipes, LUTs, export |
| `lumo-masks` | ONNX model downloads/inference, segmentation, masks, inpainting |
| `lumo-codex` | Prompts, cancellable Codex subprocess, JSONL events and generated output |
| `lumo-styles` | Style compilation, application, batch execution |
| `lumo` | Shared application services, CLI, MCP |
| `lumo-gui` | iced Linux and macOS UI, native integration, settings, previews, Instagram drafts |

The desktop calls the `lumo` library. The sibling `lumo` executable hosts the CLI,
stdio MCP and recipe renderer. Keep domain code handwritten. For example, the
gallery, CLI and MCP all read `Root::list_photos`. The
[photo list schema](schemas/photos-list.schema.json) covers the CLI's successful
JSON projection. The [contract test](../crates/lumo/tests/mcp.rs) runs the CLI on
a disposable library and compares its counts and selection with the gallery and
the MCP version trees. The validator is a test dependency with external
resolution disabled.

## Dependency checks

Run these checks from the workspace root after changing manifests or the lockfile.

```sh
cargo check -p lumo --locked
cargo tree --workspace --locked -e features
cargo tree --workspace --locked -d
cargo tree -p lumo --locked -e features
cargo tree -p lumo --locked -d
```

Inspect the two graphs separately. Workspace feature unification can hide a
missing headless feature. `task lint` rejects desktop dependencies such as iced,
wgpu, winit and native dialogs in the CLI/MCP tree. Each crate requests its
Tokio features locally. Core uses only watch channels (`sync`), while Codex needs
child processes, async pipes, macros and timers. The CLI starts a current-thread
runtime for async commands. Its multithreaded runtime is a test feature.

The Linux graphs use rustls for reqwest and for both uses of ureq. The
`ort-sys` build script downloads the runtime and `lumo-masks` downloads models
on demand. Cargo can show the same ureq version twice under resolver 2 because
the host build enables proxy support and the application enables gzip.
Keep `ort` defaults off and select `tls-rustls` explicitly when updating the
pinned version. Its default `tls-native` would reintroduce a second TLS stack.
The remaining headless version splits come from HTTP and MCP clients (`base64`),
randomness (`getrandom`), codecs (`miniz_oxide`) and macros (`pastey`, `syn`).
The desktop also brings in windowing, font and renderer dependencies.
Keep image processing, ONNX Runtime, masks, ImageIO and FFmpeg in Lumo.

## Desktop logging

Initialize [logging](../crates/lumo-gui/src/logging.rs) once in the executable
before starting workers. Emit events through `tracing`. The desktop installs a
`tracing-subscriber` formatter with ANSI disabled and reads `LUMO_LOG` through
the legacy environment fallback. Missing or invalid filters use
`info,wgpu=warn,naga=warn,iced_wgpu=warn`. For example, run
`LUMO_LOG=info,lumo_gui=debug target/debug/lumo-gui` for desktop diagnostics.

`tracing-appender` rotates `app.log` daily and writes on a background thread.
Keep the returned `WorkerGuard` alive in `main` until the event loop exits so
normal shutdown flushes pending events. The panic hook logs a backtrace and
calls the previous hook. Logs live under `LUMO_GUI_PROFILE/logs` for an explicit
profile, otherwise in `~/Library/Logs/Lumo` on macOS or the Lumo XDG state
directory's `logs` subdirectory on Linux (local data fallback). Keep sensitive
paths, prompts and credentials out of diagnostics. Reserve stdout for CLI
results and stdio MCP frames.

## Floating Tools experiment

The [local material comparison](../CONTRIBUTING.md#local-tools-material-comparison)
keeps the editor and panel in one focus order. A pointer press clears the previous
owner before the top layer handles the event. F8 ends active drags without firing
buttons and keeps the widget tree mounted. Tab reveals a hidden panel. Inside the
floating inspector, focus changes and resizing scroll the focused control and its
ring into view while the footer stays fixed. Reduced transparency uses an explicit
local override. The shader reads only the displayed preview.

## Edit flow

Import creates an original and metadata. An edit selects a version, follows parent
links to construct only its branch history, and acquires the photo's processing lock.
By default Codex is invoked with JSON events, a workspace-write sandbox, the working directory,
attached images, and a prompt on stdin. For recipes, Rust validates and renders the
operation list. Generative output is collected from the working directory or the
Codex generated-image directory. Success appends a version and makes it current.
Failures do not intentionally commit a new version.

The [provider router](../crates/lumo/src/providers/mod.rs) selects structured
or image tasks explicitly. HTTP adapters receive re-encoded pixels and return
text or inline image bytes. Rust validates and renders direct recipes, preserves
their operation snapshots and rejects invalid artifacts. Only Codex uses
generated-file discovery. See [provider configuration](cli.md#ai-providers).

Manual tools use the imaging crate directly. Masked generative fills send a context
crop and a marked mask, then composite the result into the masked region. Styles
can run deterministic recipes, a color LUT, or generative edits with reference images.
Optional harmonization and QA add further processing.

## Library layout

```text
<library>/
  presets.yaml
  data/<photo-id>/
    meta.json
    v0.jpg                 # managed imports only, extension varies
    v0.exif                # optional original TIFF EXIF with orientation reset
    v1.png
    v2.png
  styles/<style-id>/
    style.meta.json
    style.json
    ref_before.jpg         # optional; extension can vary
    ref_after.png          # optional
    style.cube             # optional
  batches/<batch-id>.json  # style batch, selected bases and per-item results
  models/                  # downloaded ONNX weights
  instagram/               # Mac post drafts
```

Referenced originals store a canonical path, byte count and SHA-256 in
`meta.json` under `reference`. The virtual version name `v0.ref.png` identifies
this case. Use `Root::version_image` to read verified, oriented working pixels or
`Root::version_input` for a file-based consumer. Temporary PNGs contain no EXIF
and are removed when the consumer releases the input. All edited versions live
inside the library. See [XMP feasibility](xmp-interoperability.md) for the
separate question of exchanging Adobe adjustment settings.

Metadata records parent version IDs; version numbers alone do not identify a branch.
Do not hand-edit metadata while an application process is using the library.
The importer produces oriented 8-bit sRGB working pixels. It uses moxcms to
transform embedded RGB profiles and macOS ColorSync for HEIC. Keep a separate
backup of the input file if original bytes, full gamut, or higher precision matter.
The optional EXIF sidecar belongs to the photo, so exports from any branch can reuse
it. Older libraries still open without a sidecar. Reimport the source to recover
previously discarded EXIF or to recalculate colors from its embedded profile.

## Atomic local replacement

Use [`replace_file`](../crates/lumo-core/src/atomic.rs) for metadata, batch
checkpoints, settings, drafts and model downloads. The caller creates the parent
directory. Each writer stages a unique `.tmp` file there, checks its content,
syncs it and calls `NamedTempFile::persist`. On Unix, new files start private
(0600 subject to umask). Replacement copies the existing regular file's rwx
bits. Ownership, ACLs and extended attributes are outside this contract.

Readers opening the path see the old or the complete new file. An ordinary
error drops the temporary file. Abrupt exit before rename can leave a staging
file, which a later save ignores. For concurrent saves, the last successful
rename wins. Keep locks for read-modify-write operations and per-model downloads.
This guarantees atomic visibility on local filesystems. Power-loss durability
of the directory entry would also require syncing the parent directory.
Keep create-only imports and protected exports on their separate no-clobber
and original-file checks. Reuse this contract locally before considering a
shared filesystem crate.

## Runtime boundaries

Single-photo jobs live in memory. Each style batch has an exclusive file lock
while active and atomically replaces its JSON as items start and finish. A stale
running record becomes resumable once the owner exits. New versions record their
`batch_id` so an interrupted checkpoint can be reconciled without a duplicate edit.
The queue checks style metadata and the script or LUT digest before continuing.
Gallery picks and rejects are the optional `flag` field in photo metadata.

The application has no built-in network server. Photo locks prevent conflicting
edits. Processes sharing a library operate independently.
The GUI targets Linux x86-64 and macOS on Apple Silicon. Both builds use the
same iced screens. AppKit integration, ImageIO previews and Core Foundation
are compiled only on macOS. Packaging checks run separately from Cargo tests.

The `.kiro/specs/` directory contains historical planning documents. They include
removed Python/HTTP architecture and old product names; they are not current API or
setup documentation. See [the archive note](../.kiro/README.md).

For the separate client and backend investigations, see
[Google Antigravity feasibility](antigravity.md).
