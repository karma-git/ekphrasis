# Public release checklist

This source-preparation change does **not** change repository visibility, rewrite
history, publish a binary, or merge its own pull request.

## Audit snapshot — 2026-11-30

- Repository: `karma-git/ekphrasis`, private, default branch `main`.
- Base revision: `290f43cd7c2ae1e365f1cf52d5cbeeab483eddc4`.
- The owner selected MIT for project-authored code and documentation. A root license
  is included; external weights/dependencies keep their upstream terms.
- Gitleaks 8.30.1 scanned all reachable refs using `gitleaks git --log-opts=--all`:
  no findings. The scanner reported 11 non-merge commits and about 1.76 MB scanned.
  This is a pattern-based scan, not proof that every file is suitable for publication.
- A source-only working-tree scan also found no secrets. An unrestricted directory
  scan flagged a private-key marker inside an ignored compiled dependency `.rmeta`
  file; that build artifact is not part of the source or publication.
- Runtime photo/style/model directories are ignored. Test fixtures under
  `tests/fixtures/` intentionally remain tracked.
- Historical `.kiro/specs/` are explicitly marked as an archive; they remain in the
  repository and history for traceability.
- Git history contains author names/email addresses. Making the repo public will
  expose those along with old implementations and commit messages.

## Before changing visibility

- [ ] Review and merge the preparation PR after its documentation and Mac CI pass.
- [x] The maintainer confirmed MIT publication permission for current fixture images
  and app artwork on 2026-11-30; recorded in third-party notices. Review historical
  assets separately as part of the history check.
- [ ] Review old commits, branches, tags, PRs, issues, and attachments for private
  material beyond scanner-detectable secrets. Deleting a file in a new commit does
  not remove it from history.
- [ ] Confirm that any discovered credential was revoked, even if later removed.
- [ ] Enable private vulnerability reporting and available GitHub secret scanning /
  push protection. Verify access to the security reporting channel.
- [ ] Review Actions permissions and branch protection for `main`. The proposed CI
  uses hosted runners, read-only repository permissions, and no project secrets.
- [ ] Review repository description, topics, issue templates, and the default README.
- [ ] Have the owner explicitly authorize changing visibility to public.

## Validation

Local checks passed: all 25 Markdown files passed local-target checks,
`git diff --check`, `cargo fmt --all --check`, Clippy with warnings denied, and the
full workspace test suite. The HEIC test initially failed inside the filesystem
sandbox; the full suite passed when rerun outside it using an isolated scratch
directory. Real-model/performance tests marked ignored were not enabled. Cargo
reported an upstream future-compatibility warning for `block` 0.1.6.

## Before distributing a Mac binary

- [ ] Run `bash scripts/bundle-mac.sh` on macOS/Apple Silicon. Check both
  `ekphrasis-mac` and `ekphrasis` in `Contents/MacOS` and verify the signature
  with `codesign --verify --deep --strict target/bundle/Ekphrasis.app`.
- [ ] Move the bundle to a folder containing spaces on a clean machine with Codex
  configured and no standalone Ekphrasis CLI. Launch with a disposable library
  and isolated `EKPHRASIS_GUI_PROFILE`. Check that Settings → Environment shows
  the moved renderer path. Run a precise edit and compile a script style,
  verifying that both use the bundled `ekphrasis style-render` command.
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
dependencies listed in `.github/workflows/release.yml`, build both release
binaries and run `bash scripts/release/linux.sh`.

The `macos-arm64` artifact contains the disk image, CLI tarball and checksums.
For a local Mac rehearsal, run `bash scripts/bundle-mac.sh` followed by
`bash scripts/release/package.sh` in a fresh checkout. Check the Rust and native
notices when updating dependencies, including the pinned ONNX Runtime release.
With Python 3, `python3 scripts/release/screenshots.py` opens the packaged editor
using a temporary profile and writes three sample captures and a before/after contact sheet to `target/shots/`.

1. Confirm the green commit, matching Cargo and Info.plist versions, release notes
   and the checklist above. Push a version tag such as `v0.1.0-rc.1` for that commit.
2. Both packaging jobs must succeed before the draft job merges the two checksum
   lists, verifies all four downloads and creates a **draft** release.
3. Review the five assets, verify the hashes, and mark release candidates as
   pre-releases before publishing. Include a link to the installation guide and
   call out signing limitations. Keep Homebrew distribution for a future release
   once the installation and versioning process is stable.

## Re-run the source checks

From the repository root, with Gitleaks installed separately:

```sh
python3 scripts/check_docs.py
git diff --check
gitleaks git --redact --log-opts=--all .
export KIROCREW_SCRATCH="$(mktemp -d /tmp/ekphrasis-tests.XXXXXX)"
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

See [Contributing](../CONTRIBUTING.md) for test isolation and GUI checks.
