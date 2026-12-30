# Architecture

Lumo is a Rust workspace at the repository root. The native app, CLI, and stdio MCP server
share local services. Older Python and web implementations exist only in Git history.

```text
Cargo.toml
Cargo.lock
rust-toolchain.toml
Taskfile.yml             # local and CI commands
.pre-commit-config.yaml  # shared lint and test hooks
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
