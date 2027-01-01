# Contributing

Open an issue for a bug or a proposed substantial change. Include your platform,
reproduction steps, expected/actual behavior, and redacted logs. Use synthetic or
redistributable images for reproductions.

## Development

Clone the repository and work on a feature branch. Use rustup with the
toolchain in `rust-toolchain.toml`, Python 3.10+, [Task](https://taskfile.dev/)
3.54.0 and pre-commit 4.7.0. Linux and macOS both support the workspace
checks. See [platform requirements](docs/installation.md#build-requirements).

Run the following at the repository root, using an active Python virtual
environment if needed. Install Git hooks only in a checkout you trust.

```sh
python3 -m pip install pre-commit==4.7.0
pre-commit install
task --list
task lint
task test
task build
```

Local commits run the lint hook. CI runs all three hooks through the same Task
commands. The lint hook checks formatting, the
[headless dependency boundary](scripts/check_headless.sh), Clippy and Markdown
links. The manual test hook runs the full workspace suite in disposable libraries with
provider settings and keys cleared. It sets `KIROCREW_SCRATCH` for the
existing test helpers and removes its temporary folder on exit. Never use a
real library for a scratch directory. Ignored model and performance tests
require a separate, explicit run.

The manual build hook behind `task build` produces `target/debug/lumo` and
`target/debug/lumo-gui`. For dependency changes, also run the
[headless and workspace checks](docs/architecture.md#dependency-checks).
`task release` builds and verifies the local installers without publishing.
See the [release checklist](docs/public-release.md) for system dependencies.

For GUI checks, build with `bash scripts/bundle-mac.sh`. Use
`LUMO_GUI_PROFILE` for an isolated settings/cache/log profile and a disposable
library. `LUMO_GUI_SHOTS` points to a screenshot output directory; the app walks
its main screens, saves PNGs, and exits. `LUMO_GUI_THEME=light|dark` overrides the
system theme. `LUMO_LOG` controls the tracing filter.

## Pull requests

Keep changes focused and describe the user-visible result and validation. Use
Conventional Commits, for example `docs: clarify CLI installation` or
`fix: preserve the selected version on failed export`. Do not push directly to the
default branch. Update documentation when commands, storage, or behavior change.
Add meaningful tests for behavioral changes; documentation-only changes need link
and example review rather than tests that repeat the prose.

Do not add real libraries, credentials, model binaries, build output, or personal
screenshots. Preserve existing fixture formats unless a migration is intentional.
Only contribute material you have the right to distribute under the project's MIT
license, and retain any required third-party notices.

Internal planning specifications in `.kiro/specs/` are historical. Current contributor
instructions are in this file; current behavior is described in `docs/` and code.

## User documentation site

The Quartz site publishes only allowlisted user guides. See [site maintenance](site/README.md)
for the content boundary and GitHub Pages workflow. For site changes, run
`bash site/build.sh` with Node 22+ in addition to `python3 scripts/check_docs.py`.
Do not add internal instructions, architecture notes, or release audits to the
publication allowlist.
