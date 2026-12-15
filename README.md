# Ekphrasis

A Rust photo editor with a native Linux and macOS app, a CLI, and an MCP server.
Describe an edit in words, refine it with local tools, and keep every result in a
branching version history.

*Ekphrasis* (ἔκφρασις) means a verbal description of a work of art. The project was
previously called Photo Codex.

[Download a pre-release](https://github.com/karma-git/ekphrasis/releases)
and verify its checksum before opening. These builds are experimental.

| Platform | Download | Installation |
| --- | --- | --- |
| Linux x86-64 | Desktop app and CLI together in a `.deb` or `.tar.gz` | [Ubuntu 24.04 and compatible systems](docs/installation.md#download-for-linux) |
| macOS 13+ on Apple Silicon | App DMG or standalone CLI archive | [Ad-hoc signing and first launch](docs/installation.md#download-for-apple-silicon) |

There is no web UI or built-in HTTP server.

![The Mac editor with a launch photo and four versions](site/content/screens/photo.png)

The thumbnails show two branches from the original **v0**. The color edit
**v1** and monochrome **v2** share the same starting point. Selecting **v1**
and adding a vignette creates **v3** while keeping both earlier edits.

## What it does

- **Natural-language editing** uses your selected AI provider. Precise edits use
  Rust-rendered recipes. Generative edits can change backgrounds, objects and style.
- **Local tools:** crop, rotate, straighten, resize, exposure and color adjustments,
  automatic adjustments, and smart crop.
- **Masks:** brush/eraser, person selection, local LaMa inpainting, and background
  removal, recoloring, or blur using downloaded ONNX models.
- **Reusable styles** let you save a recipe, import a 3D LUT, preview a few frames
  and approve the rest of the batch. Resume interrupted batches after a restart.
- **Library** imports can copy photos or reference them in place. Relink a moved
  original and keep the edit history.
- **Version history:** continue from an earlier version without overwriting the
  original. Export JPEG, WebP, or PNG separately.
- **Desktop workflow** includes a Russian/English UI and Instagram carousel drafts
  with image and caption export. The Mac app also imports HEIC/HEIF.
- **Automation:** CLI and stdio MCP tools share the editor's Rust services.

Local tools work independently of AI. Codex CLI is the default for AI features.
[Provider settings](docs/cli.md#ai-providers) let you use a local vision model or
a direct multimodal API and choose a separate provider for generated images.
Check account limits and [privacy](docs/privacy.md) before sending photos.

## One recipe, three photos

> Warm the highlights, keep the shadows blue and add a subtle film grain.

Save the edit as **Dusk on film**. Compare the original with the reference
and choose which photos to process. This example uses a local recipe, so
you can try it without a Codex account.

![Dusk on film with before and after previews and batch options](site/content/screens/style.png)

The first row shows each original. The second shows the result of the same
[example recipe](scripts/release/sample.json) on each image. The CLI
`contact-sheet` command labels every frame with its photo ID and version.

![Before and after the Dusk on film recipe](site/content/screens/series.jpg)

## Build and try it

Install Rust (stable), Xcode Command Line Tools on macOS, and optionally Codex CLI
for AI features. Authenticate Codex independently before using those features.

```sh
git clone https://github.com/karma-git/ekphrasis.git
cd ekphrasis
cargo build --release --locked -p ekphrasis
export PATH="$PWD/target/release:$PATH"
mkdir -p "$HOME/Pictures/Ekphrasis"
ekphrasis --root "$HOME/Pictures/Ekphrasis" photos import /absolute/path/photo.jpg
ekphrasis --root "$HOME/Pictures/Ekphrasis" photos list
```

Use an ID from the list:

```sh
export EKPHRASIS_ROOT="$HOME/Pictures/Ekphrasis"
ekphrasis tools auto PHOTO_ID
ekphrasis edit PHOTO_ID "Make the light warmer"
ekphrasis export PHOTO_ID --format jpeg -o "$HOME/Desktop/edited.jpg"
```

For the [Linux desktop app](docs/installation.md#linux-desktop-build), build both
executables and keep them together. For the native Mac app, run from the repository root:

```sh
bash scripts/bundle-mac.sh
open target/bundle/Ekphrasis.app
```

Choose a separate library folder for your photos. See [installation](docs/installation.md)
for signing, dependency checks, and troubleshooting.

## Documentation

The [user documentation site](https://karma-git.github.io/ekphrasis/) covers
installation and editor features. Repository-only development and agent documents
are excluded from its build.

| Guide | Contents |
| --- | --- |
| [Installation](docs/installation.md) | Linux packages, CLI, Mac bundle, Codex, models, troubleshooting |
| [User guide](docs/user-guide.md) | Import, tools, masks, versions, styles, batches, export |
| [CLI reference](docs/cli.md) | Commands, examples, root selection, exit codes |
| [MCP reference](docs/mcp.md) | Client configuration, tool names, asynchronous jobs |
| [Style recipes](docs/recipes.md) | Recipe schema, operations, LUTs, legacy styles |
| [Architecture](docs/architecture.md) | Crates, processing flow, storage, limitations |
| [Privacy and data](docs/privacy.md) | Local files, external calls, backups |
| [Contributing](CONTRIBUTING.md) | Development, isolated tests, pull requests |
| [Security](SECURITY.md) | Reporting vulnerabilities |
| [Third-party notices](THIRD_PARTY_NOTICES.md) | Dependencies, models, assets |
| [Public release checklist](docs/public-release.md) | Maintainer checks before changing visibility |

## Limits

Individual jobs stop at process exit. Style batches save progress in the library.
Resume interrupted batches from **Styles → Batches** or MCP. Each photo allows one
running edit. Different photos can run concurrently. Generative results are
nondeterministic and can alter small details or text. Local models require a first
network download and can take time to initialize. Keep backups of valuable photos.

## License

Project-authored code and documentation are available under the [MIT License](LICENSE).
Third-party dependencies, model weights, and user images retain their own terms;
see [third-party notices](THIRD_PARTY_NOTICES.md).
