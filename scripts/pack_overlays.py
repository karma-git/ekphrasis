"""Build a reproducible local .lumopack from a directory of transparent PNGs."""
import argparse
import io
import json
from pathlib import Path
import struct
from zipfile import ZipFile, ZipInfo


def build(source, name):
    buf = io.BytesIO()
    assets = []
    pixels = 0
    with ZipFile(buf, "w") as archive:
        for path in sorted(source.rglob("*.png")):
            if path.is_symlink() or not path.is_file():
                continue
            if len(assets) >= 256 or path.stat().st_size > 8 * 1024**2:
                raise ValueError(f"Too many assets or file too large: {path}")
            data = path.read_bytes()
            if not data.startswith(b"\x89PNG\r\n\x1a\n") or len(data) < 33:
                raise ValueError(f"Invalid PNG: {path}")
            w, h = struct.unpack(">II", data[16:24])
            pixels += w * h
            if max(w, h) > 8192 or w * h > 8_000_000 or pixels > 128_000_000:
                raise ValueError(f"Pixel budget exceeded at {path}")
            filename = f"{len(assets)+1:03}.png"
            label = " / ".join(path.relative_to(source).with_suffix("").parts)
            # Default sticker footprint, relative to a 3000px short side.
            width = max(8, min(94, round(w / 30)))
            assets.append(dict(file=filename, name=label, width=width))
            archive.writestr(ZipInfo(filename), data)
            if buf.tell() > 64 * 1024**2:
                raise ValueError("Pack too large")
        if not assets:
            raise ValueError("No PNG files found")
        for value in [name] + [item["name"] for item in assets]:
            if not value.strip() or len(value) > 64 or not value.isprintable():
                raise ValueError(f"Use 1–64 printable characters: {value!r}")
        manifest = dict(version=1, name=name, assets=assets)
        archive.writestr(ZipInfo("manifest.json"), json.dumps(manifest, ensure_ascii=False).encode())
    if buf.tell() > 64 * 1024**2:
        raise ValueError("Pack too large")
    return buf.getvalue()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--name")
    args = parser.parse_args()
    data = build(args.folder, args.name or args.folder.name)
    with args.output.open("xb") as output:
        output.write(data)
