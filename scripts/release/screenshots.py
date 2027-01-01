"""Reproduce the documentation screenshots without a personal library or account."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

REPO = Path(__file__).resolve().parents[2]
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", REPO / "target")).resolve()
# Public-domain and CC0 examples. See THIRD_PARTY_NOTICES.md for attribution.
PHOTOS = {
    "rocket.jpg": ("a1b2c3d4e5f6", [640, 427], "c2dd0de7c538df8d111e479619b129464d0269d0ae5fd18ca91d33a7fdfea95c"),
    "coffee.png": ("9a8b7c6d5e4f", [600, 400], "cc02f8ca188b167c775a7101b5d767d1e71792cf762c33d6fa15a4599b5a8de7"),
    "chelsea.png": ("0f1e2d3c4b5a", [451, 300], "596aa1e7cb875eb79f437e310381d26b338a81c2da23439704a73c4651e8c4bb"),
}


def save(path, data):
    path.write_text(json.dumps(data), encoding="utf-8")


def prepare(root, cli):
    sample = Path(__file__).with_name("sample.json")
    recipe = json.loads(sample.read_text())
    created = 1763200450
    for index, (name, (pid, size, digest)) in enumerate(PHOTOS.items()):
        folder = root / "data" / pid
        folder.mkdir(parents=True)
        source = folder / ("v0" + Path(name).suffix)
        url = f"https://raw.githubusercontent.com/scikit-image/scikit-image/v0.24.0/skimage/data/{name}"
        subprocess.run(["curl", "-fsSL", "--retry", "3", url, "-o", source], check=True)
        if hashlib.sha256(source.read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected sample photo contents for {name}")
        versions = [dict(n=0, file=source.name, parent=None, prompt=None, reply="Original", created=created)]
        edits = [(0, recipe["brief"], recipe["ops"])]
        if index == 0:
            edits.extend([
                (0, "Try monochrome from the original.", [{"op": "bw", "strength": 1.0}]),
                (1, "Add a soft vignette to the color version.", [{"op": "vignette", "amount": -0.5}]),
            ])
        for n, (parent, prompt, ops) in enumerate(edits, 1):
            save(root / "recipe.json", dict(recipe, ops=ops))
            output = folder / f"v{n}.png"
            subprocess.run([cli, "style-render", root / "recipe.json",
                            folder / versions[parent]["file"], output], check=True)
            versions.append(dict(n=n, file=output.name, parent=parent, prompt=prompt,
                                 reply="Rendered locally", created=created+n))
        save(folder / "meta.json", dict(id=pid, name=name, size=size, current=len(edits),
                                         created=created-index, versions=versions))

    sid = "5c4b3a2f1e0d"
    style = root / "styles" / sid
    style.mkdir(parents=True)
    photo = root / "data/a1b2c3d4e5f6"
    shutil.copyfile(photo / "v0.jpg", style / "ref_before.jpg")
    shutil.copyfile(photo / "v1.png", style / "ref_after.png")
    shutil.copyfile(sample, style / "style.json")
    save(style / "style.meta.json", dict(id=sid, name=recipe["summary"], created=created,
         steps=[recipe["brief"]], ref_before="ref_before.jpg", ref_after="ref_after.png",
         status="ready", kind="script", brief=recipe["brief"], summary=recipe["summary"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux-bin", type=Path, help="directory with the extracted Linux executables")
    args = parser.parse_args()
    binaries = args.linux_bin or TARGET / "bundle/Lumo.app/Contents/MacOS"
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp) / "Sample library"
        profile = Path(temp) / "Profile"
        (profile / "support").mkdir(parents=True)
        # Reproduce the local-only editor on machines with or without a Codex account.
        save(profile / "support/settings.json",
             {"root": str(root), "providers": {"vision": "off", "image": "off"}})
        prepare(root, binaries / "lumo")
        shots = Path(temp) / "shots"
        shots.mkdir()
        frames = [f"{pid}@{n}" for n in (0, 1) for pid, _, _ in PHOTOS.values()]
        subprocess.run([binaries / "lumo", "--root", root, "contact-sheet",
                        *frames, "--columns", "3", "-o", shots / "series.jpg"], check=True)
        env = dict(os.environ, LUMO_GUI_PROFILE=str(profile), LUMO_GUI_SHOTS=str(shots),
                   LUMO_GUI_THEME="dark", ICED_BACKEND="tiny-skia")
        subprocess.run([binaries / "lumo-gui"], env=env, timeout=100, check=True)
        dest = TARGET / "shots"
        dest.mkdir(exist_ok=True)
        shutil.copyfile(shots / "series.jpg", dest / "series.jpg")
        for screen in ("gallery", "photo", "style"):
            [capture] = shots.glob(f"*-{screen}.png")
            shutil.copyfile(capture, dest / f"{screen}.png")


if __name__ == "__main__":
    main()
