#!/bin/bash
# Assemble the release binaries on Ubuntu x86-64. No installation or root required.
set -euo pipefail
umask 022
cd "$(dirname "$0")/../.."
[[ "$(uname -sm)" == "Linux x86_64" ]]
target="$(realpath "${CARGO_TARGET_DIR:-target}")"
out="$target/distribution"
work="$(mktemp -d "$target/package.XXXXXX")"
version="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c \
  'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="lumo"))')"
deb_version="$version~dev"
if [[ "${GITHUB_REF_TYPE:-}" == tag ]]; then
  case "$GITHUB_REF_NAME" in
    "v$version") deb_version="$version" ;;
    "v$version"-*) deb_version="$version~${GITHUB_REF_NAME#v"$version"-}" ;;
    *) echo "Tag does not match Cargo version $version" >&2; exit 1 ;;
  esac
fi
dpkg --validate-version "$deb_version"

name="lumo-$version-linux-x86_64"
stage="$work/$name"
mkdir -p "$stage" "$out"
install -m 755 "$target/release/lumo" "$stage/"
install -m 755 "$target/release/lumo-gui" "$stage/lumo-gui"
for bin in "$stage"/lumo{,-gui}; do
  deps="$(ldd "$bin")"
  printf '%s\n' "$deps"
  # Both tools must work without a development installation of ONNX Runtime.
  if [[ "$deps" == *"not found"* || "$deps" == *libonnxruntime* ]]; then
    echo "Missing or unexpected runtime dependencies in $bin" >&2
    exit 1
  fi
done
bash scripts/release/notices.sh x86_64-unknown-linux-gnu "$work" "$stage"
tar -czf "$out/$name.tar.gz" -C "$work" "$name"

pkg="$work/pkg"
app_id=dev.lumo.Lumo
mkdir -p "$pkg"/{DEBIAN,usr/bin,usr/share/doc/lumo}
cp "$stage"/lumo{,-gui} "$pkg/usr/bin/"
cp "$stage"/{LICENSE,*.md,*.txt} "$pkg/usr/share/doc/lumo/"
install -Dm644 "scripts/release/$app_id.desktop" "$pkg/usr/share/applications/$app_id.desktop"
desktop-file-validate "$pkg/usr/share/applications/$app_id.desktop"
install -Dm644 crates/lumo-gui/assets/icon.svg "$pkg/usr/share/icons/hicolor/scalable/apps/$app_id.svg"

# Resolve the required libc and C++ ABI from the compiled ELFs. The window system
# and file dialog libraries below are loaded at runtime, invisible to shlibdeps.
mkdir "$work/debian"
printf 'Source: lumo\n\nPackage: lumo\nArchitecture: amd64\n' > "$work/debian/control"
deps="$(cd "$work" && dpkg-shlibdeps -O pkg/usr/bin/lumo{,-gui})"
[[ "$deps" == shlibs:Depends=* ]]
cat > "$pkg/DEBIAN/control" <<CONTROL
Package: lumo
Version: $deb_version
Architecture: amd64
Section: graphics
Priority: optional
Maintainer: Lumo contributors <karma-git@users.noreply.github.com>
Homepage: https://github.com/karma-git/lumo
Depends: ${deps#shlibs:Depends=}, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxcb1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libfontconfig1, xdg-desktop-portal, xdg-utils
Recommends: xdg-desktop-portal-gtk | xdg-desktop-portal-kde | xdg-desktop-portal-gnome
Description: Lumo photo editor with a CLI and MCP server
 Edit images locally, save recipes and apply styles across a photo series.
CONTROL
deb="$name.deb"
dpkg-deb --root-owner-group -Zgzip --build "$pkg" "$out/$deb"

# Check the files from the actual packages and launch the relocated app in Xvfb.
mkdir "$work/Smoke test"
tar -xzf "$out/$name.tar.gz" -C "$work/Smoke test"
unpacked="$work/Smoke test/$name"
dpkg-deb -x "$out/$deb" "$work/deb"
for bin in lumo lumo-gui; do
  cmp "$unpacked/$bin" "$work/deb/usr/bin/$bin"
done
"$unpacked/lumo" style-render scripts/release/sample.json \
  tests/fixtures/golden/src_landscape.png "$work/render.png"
test -s "$work/render.png"
xvfb-run -a -s '-screen 0 1366x910x24' python3 scripts/release/screenshots.py --linux-bin "$unpacked"
cd "$out"
sha256sum "$name.tar.gz" "$deb" > SHA256SUMS
sha256sum -c SHA256SUMS
