#!/bin/bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
  printf 'This build needs macOS and the Xcode command line tools.\n' >&2
  exit 1
fi

workspace_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$workspace_dir"
target_dir="${CARGO_TARGET_DIR:-$workspace_dir/target}"
assets="$workspace_dir/crates/ekphrasis-mac/assets"
bundle="$target_dir/bundle/Ekphrasis.app"
contents="$bundle/Contents"
iconset="$target_dir/bundle/AppIcon.iconset"

export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --release --locked --target aarch64-apple-darwin \
  -p ekphrasis-mac -p ekphrasis -j "${CARGO_BUILD_JOBS:-2}"
mkdir -p "$contents/MacOS" "$contents/Resources" "$iconset"
for binary in ekphrasis-mac ekphrasis; do
  install -m 755 "$target_dir/aarch64-apple-darwin/release/$binary" "$contents/MacOS/$binary"
  dependencies="$(otool -L "$contents/MacOS/$binary")"
  case "$dependencies" in
    *libonnxruntime*) printf 'Unexpected linked libonnxruntime dependency in %s.\n' "$binary" >&2; exit 1 ;;
  esac
done
cp "$assets/Info.plist" "$contents/Info.plist"

# Keep the vector source editable; rasterize using the macOS SVG reader.
sips -s format png "$assets/icon.svg" --out "$assets/icon.png" >/dev/null
for side in 16 32 128 256 512; do
  sips -z "$side" "$side" "$assets/icon.png" --out "$iconset/icon_${side}x${side}.png" >/dev/null
  twice=$((side * 2))
  sips -z "$twice" "$twice" "$assets/icon.png" --out "$iconset/icon_${side}x${side}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$contents/Resources/AppIcon.icns"

plutil -lint "$contents/Info.plist"
# Sign nested code first so the bundle seals the signed renderer.
codesign --force -s - "$contents/MacOS/ekphrasis"
codesign --force -s - "$bundle"
codesign --verify --deep --strict "$bundle"
"$contents/MacOS/ekphrasis" style-render --help >/dev/null
printf 'Built: %s\n' "$bundle"
