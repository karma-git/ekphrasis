# Contributing

Open an issue for a bug or a proposed substantial change. Include your platform,
reproduction steps, expected/actual behavior, and redacted logs. Use synthetic or
redistributable images for reproductions.

## Development

Clone the repository and work on a feature branch. The workspace is under `rust/`.
Rust stable, rustfmt, and Clippy are selected by `rust/rust-toolchain.toml`. The whole
workspace includes a macOS-specific GUI; use macOS for the full check set.

```sh
cd rust
export KIROCREW_SCRATCH="$(mktemp -d /tmp/ekphrasis-tests.XXXXXX)"
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

`KIROCREW_SCRATCH` is the existing test-isolation variable, retained for compatibility.
Tests refuse to create their photo/style roots without it. Never point it at a real
library. Most Codex and model operations are stubbed; ignored model smoke tests need
explicit local weights and are not part of the default suite.

Check documentation from the repository root:

```sh
python3 scripts/check_docs.py
```

For GUI checks, build with `bash rust/scripts/bundle-mac.sh`. Use
`EKPHRASIS_GUI_PROFILE` for an isolated settings/cache/log profile and a disposable
library. `EKPHRASIS_GUI_SHOTS` points to a screenshot output directory; the app walks
its main screens, saves PNGs, and exits. `EKPHRASIS_GUI_THEME=light|dark` overrides the
system theme. `EKPHRASIS_LOG` controls the tracing filter.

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
