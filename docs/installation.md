# Installation

## Upgrading to Lumo

Lumo was previously called Ekphrasis. Releases through v0.1.0-rc.2 still
use the old filenames and commands. Follow the
[installation guide for those builds](https://github.com/karma-git/lumo/blob/v0.1.0-rc.2/docs/installation.md)
or build Lumo from source with the instructions below.

1. Quit the old editor and back up your library. Keep the same library folder.
   Originals, versions, styles, drafts and existing overlay packs work in place.
2. Launch Lumo. If no Lumo settings exist, it copies the previous
   `settings.json` on Linux and macOS. On Mac it also checks the earlier
   Photo Codex profile. The old settings, caches and logs stay in place.
   An explicit GUI profile skips automatic migration.
3. Switch scripts to `lumo` and rename `EKPHRASIS_*` environment variables
   to `LUMO_*`. Lumo reads older settings when their replacements are unset.
   Update the custom API base URL and its key together. Lumo never combines
   a URL from one prefix with a key from the other.
4. Replace any previous MCP entry with the output of
   `lumo --root "/path/to/library" mcp config CLIENT` and restart the client.
   See [MCP setup](mcp.md) for the client names.

## Download for Linux

On x86-64, choose the Linux `.deb` or `.tar.gz` and `SHA256SUMS` from the
same [GitHub pre-release](https://github.com/karma-git/lumo/releases).
Both packages include the editor (`lumo-gui`) and CLI/MCP server
(`lumo`). Builds use Ubuntu 24.04. Use a compatible glibc system with
a graphical session for the editor. The CLI works without a display.

In a new folder containing the download and checksums, run
`sha256sum --check --ignore-missing SHA256SUMS`. Confirm that your exact
download is listed as **OK**. Stop on any mismatch.

**Ubuntu or Debian package** — install the downloaded file with APT. Open
Lumo from the application menu or run `lumo-gui`.

```sh
sudo apt install ./lumo-*-linux-x86_64.deb
```

**Archive** — extract into a folder you own. Keep both executables together
so the app can find the recipe renderer. To use the CLI from other directories,
add the extracted folder to your PATH.

```sh
tar -xzf lumo-*-linux-x86_64.tar.gz
cd lumo-*-linux-x86_64
./lumo --help
./lumo-gui
```

The desktop uses X11 or Wayland, system fonts and an XDG desktop portal
with a file chooser backend. If the file dialog fails, check your desktop's
portal service. Use `ICED_BACKEND=tiny-skia ./lumo-gui` for software
rendering. Choose an empty library to start. Try PNG, JPEG or WebP files.
HEIC/HEIF conversion, pinch gestures and the system color panel are Mac
features. On Linux use the zoom controls, swatches or a hex color.

## Download for Apple Silicon

Use [GitHub Releases](https://github.com/karma-git/lumo/releases) on an
Apple Silicon Mac with macOS 13 or later. Pre-release builds are experimental.
Keep backups and try a disposable library first. Choose the DMG for the app
or the CLI archive for terminal and MCP use. Each app already contains the
recipe renderer. Prebuilt downloads need neither Rust nor Xcode.

1. Save the chosen asset and `SHA256SUMS` from the same release in a new
   folder. In Terminal, change to that folder. Compare the output of
   `shasum -a 256 *.dmg` or `shasum -a 256 *.tar.gz` with the matching line in
   `SHA256SUMS`. Stop if the hash differs. If you downloaded both files,
   run `grep macos-arm64 SHA256SUMS | shasum -a 256 -c -`.
2. For the app, open the disk image, drag **Lumo** to **Applications**,
   eject the image and launch the app. For the CLI, extract the archive in an
   empty folder with `tar -xzf lumo-*-macos-arm64.tar.gz` and run
   `./lumo --help`. Keep the license notices alongside the executable.
3. The binaries use ad-hoc signatures and have no Apple notarization. If
   macOS blocks first launch, verify the release source and checksum. Only
   for a build you trust, use **System Settings → Privacy & Security → Open
   Anyway** after the blocked attempt. Leave Gatekeeper enabled. See
   [Apple's instructions](https://support.apple.com/en-us/102445).
4. Choose a separate folder for your library. Local adjustments work offline.
   Downloaded models and external AI services have additional requirements.

## Build requirements

- Rust with rustup. The pinned toolchain includes Cargo, rustfmt and Clippy.
- Linux x86-64 with a C/C++ toolchain and pkg-config, or macOS 13+ on Apple
  Silicon with Xcode Command Line Tools.
- Codex CLI available on PATH and authenticated for Codex features.
- Internet access for dependency installation, Codex, and first-use model downloads.

The editor and CLI run without Python or PyTorch.

## Linux desktop build

From the repository root on Ubuntu 24.04 with Rust installed, run

```sh
sudo apt install build-essential pkg-config libxkbcommon-x11-0 xdg-desktop-portal xdg-desktop-portal-gtk xdg-utils
cargo build --release --locked -p lumo -p lumo-gui
./target/release/lumo-gui
```

Keep `lumo-gui` and `lumo` together so the editor can locate the recipe renderer.

## CLI

To build from source, run from the repository root:

```sh
cargo build --release --locked -p lumo
./target/release/lumo --help
```

Add `target/release` to PATH or use the absolute binary path. Set
`LUMO_ROOT` to a library folder outside the checkout. Without `--root` or this
variable, the CLI checks the legacy root setting before using the current directory.

```sh
export LUMO_ROOT="$HOME/Pictures/Lumo"
lumo doctor
```

`doctor` checks the [selected AI providers](cli.md#ai-providers), recipe renderer,
model availability and write access. Local adjustments work independently of
AI providers. ONNX models download on demand.

## Mac app

To build from source, run from the repository root:

```sh
bash scripts/bundle-mac.sh
open target/bundle/Lumo.app
```

The script builds the Mac app and CLI for `aarch64-apple-darwin`, packages them
together in `target/bundle/Lumo.app`, and verifies an ad-hoc signature.
Move the entire bundle to Applications or another folder. The app finds its
`lumo` recipe renderer beside `lumo-gui` in `Contents/MacOS` after
the move. Precise edits and style compilation need no separate Lumo CLI
installation. Codex features still require the authenticated Codex CLI.

This Apple Silicon build is locally signed and lacks Apple notarization. If macOS
blocks your own trusted build, use the system's Open/Open Anyway flow. Keep
Gatekeeper enabled.

Choose a new empty library folder or an existing Lumo library. Presets are
seeded into a new library. Settings → Environment shows dependency status. The UI
uses Russian for a Russian system language and English otherwise; restart after
changing the system language.

## Models

The application downloads missing ONNX files into `<library>/models/` when needed.
Inference uses ONNX Runtime on CPU. Opening the mask tab can warm models in advance.
Initial downloads and startup are slower than subsequent uses.

Exact filenames and upstream sources are listed in
[third-party notices](../THIRD_PARTY_NOTICES.md). Weights are not included in the
repository and are not relicensed by Lumo.

## Troubleshooting

- **Codex not found:** verify it runs from a terminal. Restart the desktop app after
  installing it and check Settings → Environment.
- **AI edit fails:** verify the selected provider, account access, image-generation
  availability, and connectivity. Local tools can be used independently.
- **Model download fails:** check connectivity to GitHub and Hugging Face and write
  permissions for the library. Do not rename unrelated models to expected filenames.
- **Photo busy:** wait for its current job to finish before changing or deleting it.
- **Unexpected library:** pass an absolute `--root` and inspect `LUMO_ROOT`.
- **Recipe renderer unavailable:** check the `renderer` row in Settings → Environment.
  If the bundled CLI is missing or cannot run, rebuild or reinstall the complete
  app and restart it. The app uses the sibling executable regardless of PATH.
