# Installation

## Download for Apple Silicon

Use [GitHub Releases](https://github.com/karma-git/ekphrasis/releases) on an
Apple Silicon Mac with macOS 13 or later. Pre-release builds are experimental.
Keep backups and try a disposable library first. Choose the DMG for the app
or the CLI archive for terminal and MCP use. Each app already contains the
recipe renderer. Prebuilt downloads need neither Rust nor Xcode.

1. Save the chosen asset and `SHA256SUMS` from the same release in a new
   folder. In Terminal, change to that folder. Compare the output of
   `shasum -a 256 *.dmg` or `shasum -a 256 *.tar.gz` with the matching line in
   `SHA256SUMS`. Stop if the hash differs. If you downloaded both files,
   run `shasum -a 256 -c SHA256SUMS`.
2. For the app, open the disk image, drag **Ekphrasis** to **Applications**,
   eject the image and launch the app. For the CLI, extract the archive in an
   empty folder with `tar -xzf ekphrasis-*-macos-arm64.tar.gz` and run
   `./ekphrasis --help`. Keep the license notices alongside the executable.
3. The binaries use ad-hoc signatures and have no Apple notarization. If
   macOS blocks first launch, verify the release source and checksum. Only
   for a build you trust, use **System Settings → Privacy & Security → Open
   Anyway** after the blocked attempt. Leave Gatekeeper enabled. See
   [Apple's instructions](https://support.apple.com/en-us/102445).
4. Choose a separate folder for your library. Local adjustments work offline.
   Downloaded models and external AI services have additional requirements.

## Build requirements

- Rust stable with Cargo. `rust-toolchain.toml` requests rustfmt and Clippy.
- macOS 13+ on Apple Silicon for the native app; Xcode Command Line Tools.
- Codex CLI available on PATH and authenticated for Codex features.
- Internet access for dependency installation, Codex, and first-use model downloads.

Python and PyTorch are not required by the current Rust application. The CLI is a
separate Cargo package; building the entire workspace also builds macOS-specific GUI code.
Other CLI platforms are not covered by the Mac build instructions or Mac CI.

## CLI

To build from source, run from the repository root:

```sh
cargo build --release --locked -p ekphrasis
./target/release/ekphrasis --help
```

Add `target/release` to PATH or use the absolute binary path. Set
`EKPHRASIS_ROOT` to a library folder outside the checkout. Without `--root` or this
variable, the CLI uses the current directory. The library is not the source tree.

```sh
export EKPHRASIS_ROOT="$HOME/Pictures/Ekphrasis"
ekphrasis doctor
```

`doctor` checks the [selected AI providers](cli.md#ai-providers), recipe renderer,
model availability and write access. Local adjustments work independently of
AI providers. ONNX models download on demand.

## Mac app

To build from source, run from the repository root:

```sh
bash scripts/bundle-mac.sh
open target/bundle/Ekphrasis.app
```

The script builds the Mac app and CLI for `aarch64-apple-darwin`, packages them
together in `target/bundle/Ekphrasis.app`, and verifies an ad-hoc signature.
Move the entire bundle to Applications or another folder. The app finds its
`ekphrasis` recipe renderer beside `ekphrasis-mac` in `Contents/MacOS` after
the move. Precise edits and style compilation need no separate Ekphrasis CLI
installation. Codex features still require the authenticated Codex CLI.

This Apple Silicon build is locally signed and lacks Apple notarization. If macOS
blocks your own trusted build, use the system's Open/Open Anyway flow. Keep
Gatekeeper enabled.

Choose a new empty library folder or an existing Ekphrasis library. Presets are
seeded into a new library. Settings → Environment shows dependency status. The UI
uses Russian for a Russian system language and English otherwise; restart after
changing the system language.

## Models

The application downloads missing ONNX files into `<library>/models/` when needed.
Inference uses ONNX Runtime on CPU. Opening the mask tab can warm models in advance.
Initial downloads and startup are slower than subsequent uses.

Exact filenames and upstream sources are listed in
[third-party notices](../THIRD_PARTY_NOTICES.md). Weights are not included in the
repository and are not relicensed by Ekphrasis.

## Troubleshooting

- **Codex not found:** verify it runs from a terminal. Restart the Mac app after
  installing it and check Settings → Environment.
- **AI edit fails:** verify the selected provider, account access, image-generation
  availability, and connectivity. Local tools can be used independently.
- **Model download fails:** check connectivity to GitHub and Hugging Face and write
  permissions for the library. Do not rename unrelated models to expected filenames.
- **Photo busy:** wait for its current job to finish before changing or deleting it.
- **Unexpected library:** pass an absolute `--root` and inspect `EKPHRASIS_ROOT`.
- **Recipe renderer unavailable:** check the `renderer` row in Settings → Environment.
  If the bundled CLI is missing or cannot run, rebuild or reinstall the complete
  app and restart it. The Mac app uses the sibling executable regardless of PATH.

For older Photo Codex installations, settings/cache/log directories are migrated to
Ekphrasis on first launch. Update scripts to use `ekphrasis` and `EKPHRASIS_*`, and
register MCP again with the new binary path.
