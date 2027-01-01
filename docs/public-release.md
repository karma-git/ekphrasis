# Release checklist

Lumo is a public repository. Use a reviewed commit from `main` for release
candidates. The [original source audit](https://github.com/karma-git/lumo/blob/fd39fd86377a873dd8a26000cc901ce2cd80ac1e/docs/public-release.md)
records the pre-publication checks and fixture approvals.

## Before packaging

- [ ] Run `task lint`, `task test` and `task build` on the release revision.
  Review the Linux and macOS checks and the user documentation build.
- [ ] Verify that dependencies and assets have notices and redistribution
  terms. Keep model weights, personal libraries, profiles, credentials and
  private screenshots out of packages.
- [ ] Verify the repository's fork workflow approval setting requires approval
  for **all outside collaborators**. Use GitHub-hosted runners and check that
  pull request jobs have read-only repository permissions.
- [ ] Review any new upload, subprocess or provider path against the
  [privacy guide](privacy.md). Review the vulnerability reporting channel and
  repository security settings.

## Before distributing a Mac binary

- [ ] Run `bash scripts/bundle-mac.sh` on macOS/Apple Silicon. Check both
  `lumo-gui` and `lumo` in `Contents/MacOS` and verify the signature
  with `codesign --verify --deep --strict target/bundle/Lumo.app`.
- [ ] Move the bundle to a folder containing spaces on a clean machine with Codex
  configured and no standalone Lumo CLI. Launch with a disposable library
  and isolated `LUMO_GUI_PROFILE`. Check that Settings → Environment shows
  the moved renderer path. Run a precise edit and compile a script style,
  verifying that both use the bundled `lumo style-render` command.
- [ ] Review dependency and native-runtime license notices for the locked graph;
  include required license texts in the distributed artifact.
- [ ] Keep downloaded model weights out of the artifact unless their exact
  redistribution terms have been checked.
- [ ] Decide whether to provide Developer ID signing and Apple notarization. A local
  ad-hoc signature is not notarization.
- [ ] Publish accurate platform requirements, known limitations, and checksums.

## Package and publish

Run **Desktop distribution** manually to rehearse both packages. The
`linux-x86_64` artifact contains a desktop/CLI tarball, Debian package and
checksums. The job compares the extracted binaries and exercises the renderer
and GUI under Xvfb. To reproduce it on Ubuntu 24.04, install the packaging
dependencies listed in the [distribution workflow](../.github/workflows/release.yml)
and run `task release`.

The `macos-arm64` artifact contains the disk image, CLI tarball and checksums.
For a local Mac rehearsal, run `task release` in a fresh checkout. Check the Rust and native
notices when updating dependencies, including the pinned ONNX Runtime release.
With Python 3, `python3 scripts/release/screenshots.py` opens the packaged editor
using a temporary profile and writes three sample captures and a before/after contact sheet to `target/shots/`.

1. Confirm the green commit, matching Cargo and Info.plist versions, release notes
   and the checklist above. After release approval, push a new tag matching the Cargo version.
2. Both packaging jobs must succeed before the draft job merges the two checksum
   lists, verifies all four downloads and creates a **draft** release.
3. Review the five assets, verify the hashes, and mark release candidates as
   pre-releases before publishing. Include a link to the installation guide and
   call out signing limitations. Keep Homebrew distribution for a future release
   once the installation and versioning process is stable.

## Source checks

Run the following from the repository root with Gitleaks installed separately.

```sh
task lint
task test
task build
git diff --check
gitleaks git --redact --log-opts=--all .
```

See [Contributing](../CONTRIBUTING.md) for test isolation and GUI checks.
