#!/bin/bash
# Run after bundle-mac.sh in a clean Apple Silicon build.
set -euo pipefail
cd "$(dirname "$0")/../.."
target="${CARGO_TARGET_DIR:-$PWD/target}"
bundle="$target/bundle/Ekphrasis.app"
out="$target/distribution"
work="$(mktemp -d "$target/package.XXXXXX")"
cli="$work/cli"
dmg="$work/dmg"
mkdir -p "$cli" "$dmg" "$out"

version="$(plutil -extract CFBundleShortVersionString raw "$bundle/Contents/Info.plist")"
if [[ "${GITHUB_REF_TYPE:-}" == tag ]]; then
  case "$GITHUB_REF_NAME" in
    "v$version"|"v$version"-*) ;;
    *) echo "Tag does not match app version $version" >&2; exit 1 ;;
  esac
fi

# Never include a developer library, downloaded model weights, or the build tree.
ditto "$bundle" "$dmg/Ekphrasis.app"
ln -s /Applications "$dmg/Applications"
cp "$bundle/Contents/MacOS/ekphrasis" "$cli/"
for bin in "$dmg/Ekphrasis.app/Contents/MacOS/"{ekphrasis,ekphrasis-mac} "$cli/ekphrasis"; do
  lipo "$bin" -verify_arch arm64
  codesign --verify --strict "$bin"
done
codesign --verify --deep --strict "$dmg/Ekphrasis.app"

# Include the resolved Rust graph, native WebP copyright/patent notices and ORT notices.
cp LICENSE THIRD_PARTY_NOTICES.md docs/installation.md "$cli/"
fetch() {
  curl --proto '=https' --proto-redir '=https' --fail --location --retry 3 "$1" -o "$2"
  printf '%s  %s\n' "$3" "$2" | shasum -a 256 -c -
}
about=cargo-about-0.9.3-aarch64-apple-darwin
fetch "https://github.com/EmbarkStudios/cargo-about/releases/download/0.9.3/$about.tar.gz" \
  "$work/about.tar.gz" 45520df8680978a6e7c4023ace0e3f311c73efc208cd68e5a7f4ed4822fa0349
tar -xzf "$work/about.tar.gz" -C "$work" "$about/cargo-about"
"$work/$about/cargo-about" generate --locked --workspace --fail \
  -c scripts/release/about.toml scripts/release/licenses.hbs -o "$cli/RUST-LICENSES.txt"
test -s "$cli/RUST-LICENSES.txt"
webp="$(cargo metadata --locked --format-version 1 --filter-platform aarch64-apple-darwin | \
  python3 -c 'import json,sys,pathlib; print(next(pathlib.Path(p["manifest_path"]).parent / "vendor" for p in json.load(sys.stdin)["packages"] if p["name"]=="libwebp-sys"))')"
cat "$webp/COPYING" "$webp/PATENTS" > "$cli/WEBP-NOTICES.txt"
ort=https://raw.githubusercontent.com/microsoft/onnxruntime/v1.31.0
fetch "$ort/LICENSE" "$cli/ORT-LICENSE.txt" 2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c
fetch "$ort/ThirdPartyNotices.txt" "$cli/ORT-NOTICES.txt" 143764b952fdb1a7c69ce653bfba74a7744d6a8a573bfb73e235fba356c83de3
cp "$cli"/{LICENSE,*.md,*.txt} "$dmg/"

# Exercise the relocated, signed CLI, including an actual render from a path with spaces.
mkdir "$work/CLI smoke"
cp "$cli/ekphrasis" "$work/CLI smoke/"
"$work/CLI smoke/ekphrasis" style-render scripts/release/sample.json \
  tests/fixtures/golden/src_landscape.png "$work/render.png"
test -s "$work/render.png"
image="Ekphrasis-$version-macos-arm64.dmg"
archive="ekphrasis-$version-macos-arm64.tar.gz"
# Automatic sizing can run out of space inside the image while copying the app.
# Count the staged file sizes without following the Applications symlink.
payload_bytes="$(find "$dmg" -type f -exec stat -f %z {} + | awk '{n += $1} END {printf "%.0f", n}')"
image_mib=$(( (payload_bytes + 1048575) / 1048576 + 64 ))
echo "Staging $payload_bytes bytes in a $image_mib MiB volume"
df -h "$out"
hdiutil create -volname Ekphrasis -size "${image_mib}m" -fs HFS+ \
  -srcfolder "$dmg" -format UDZO "$out/$image"
hdiutil verify "$out/$image"
COPYFILE_DISABLE=1 tar -czf "$out/$archive" -C "$cli" .
tar -tzf "$out/$archive"
cd "$out"
shasum -a 256 "$image" "$archive" > SHA256SUMS
shasum -a 256 -c SHA256SUMS
