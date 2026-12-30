#!/bin/bash
# Called by the platform packagers from the repository root.
set -euo pipefail
triple="$1"
work="$2"
dest="$3"

# Include the resolved Rust graph, native WebP copyright/patent notices and ORT notices.
cp LICENSE THIRD_PARTY_NOTICES.md docs/installation.md "$dest/"
cp crates/lumo-imaging/assets/fonts/Apache-2.0.txt "$dest/OPEN-SANS-LICENSE.txt"
fetch() {
  curl --proto '=https' --proto-redir '=https' --fail --location --retry 3 "$1" -o "$2"
  printf '%s  %s\n' "$3" "$2" | shasum -a 256 -c -
}
case "$triple" in
  aarch64-apple-darwin)
    about=cargo-about-0.9.3-aarch64-apple-darwin
    digest=45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349
    ;;
  x86_64-unknown-linux-gnu)
    about=cargo-about-0.9.3-x86_64-unknown-linux-musl
    digest=3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4
    ;;
  *) echo "Unsupported platform: $triple" >&2; exit 1 ;;
esac
fetch "https://github.com/EmbarkStudios/cargo-about/releases/download/0.9.3/$about.tar.gz" \
  "$work/about.tar.gz" "$digest"
tar -xzf "$work/about.tar.gz" -C "$work" "$about/cargo-about"
"$work/$about/cargo-about" generate --locked --workspace --fail --target "$triple" \
  -c scripts/release/about.toml scripts/release/licenses.hbs -o "$dest/RUST-LICENSES.txt"
test -s "$dest/RUST-LICENSES.txt"
webp="$(cargo metadata --locked --format-version 1 --filter-platform "$triple" | \
  python3 -c 'import json,sys,pathlib; print(next(pathlib.Path(p["manifest_path"]).parent / "vendor" for p in json.load(sys.stdin)["packages"] if p["name"]=="libwebp-sys"))')"
cat "$webp/COPYING" "$webp/PATENTS" > "$dest/WEBP-NOTICES.txt"
ort=https://raw.githubusercontent.com/microsoft/onnxruntime/v1.31.0
fetch "$ort/LICENSE" "$dest/ORT-LICENSE.txt" 2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c
fetch "$ort/ThirdPartyNotices.txt" "$dest/ORT-NOTICES.txt" 143764b952fdb1a7c69ce653bfba74a7744d6a8a573bfb73e235fba356c83de3
