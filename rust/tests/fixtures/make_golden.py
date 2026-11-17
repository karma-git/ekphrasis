"""Reference outputs of the Python manual tools, used by the Rust pixel-parity tests (R2.7).

Run from the repo root:  .venv/bin/python -I rust/tests/fixtures/make_golden.py
Re-running gives identical files. Outputs go to rust/tests/fixtures/golden/.
"""

import json
import shutil
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO))

import color  # noqa: E402
import tools  # noqa: E402

OUT = Path(__file__).resolve().parent / "golden"

OPS = [
    {"rotate": 90},
    {"rotate": 270, "flip_v": True},
    {"flip_h": True},
    {"rotate": 7.5},
    {"rotate": 348, "crop": {"x": 0.15, "y": 0.15, "w": 0.7, "h": 0.7}},
    {"crop": {"x": 0.1, "y": 0.2, "w": 0.5, "h": 0.6}},
    {"crop": {"x": 0.2, "y": 0.1, "w": 0.4, "h": 0.4, "aspect": 1.0}},
    {"max_side": 40},
    {"adj": {"exposure": 0.5, "contrast": 30}},
    {"adj": {"highlights": -40, "shadows": 50, "temperature": 30, "tint": -20}},
    {"adj": {"saturation": -50, "vibrance": 60, "contrast": -40}},
    {"rotate": 180, "crop": {"x": 0.05, "y": 0.05, "w": 0.9, "h": 0.8}, "max_side": 50,
     "adj": {"exposure": -0.3, "saturation": 20}},
]


def scene(w: int, h: int, alpha: bool, warm: bool) -> Image.Image:
    """Smooth gradients plus a few shapes: compresses well and has edges for saliency."""
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    r = 0.25 + 0.6 * x / w
    g = 0.2 + 0.5 * y / h
    b = 0.7 - 0.4 * (x + y) / (w + h)
    if warm:
        r, b = r * 1.1, b * 0.7
    rgb = (np.clip(np.dstack([r, g, b]), 0, 1) * 255).astype(np.uint8)
    im = Image.fromarray(rgb, "RGB")
    d = ImageDraw.Draw(im)
    d.ellipse((w * 0.55, h * 0.2, w * 0.8, h * 0.55), fill=(222, 160, 125))  # skin-like blob
    d.rectangle((w * 0.1, h * 0.6, w * 0.35, h * 0.9), fill=(30, 140, 60))
    d.line((0, h * 0.4, w, h * 0.45), fill=(250, 250, 240), width=2)
    if alpha:
        a = (np.clip(0.3 + 0.7 * x / w, 0, 1) * 255).astype(np.uint8)
        im.putalpha(Image.fromarray(a, "L"))
    return im


def main() -> None:
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir()
    sources = {
        "landscape": scene(96, 64, alpha=False, warm=False),
        "portrait": scene(60, 90, alpha=False, warm=True),
        "alpha": scene(70, 70, alpha=True, warm=False),
    }
    expected: dict = {"ops": OPS, "describe": {}, "auto": {}, "smartcrop": {}, "parsed": []}
    for name, im in sources.items():
        im.save(OUT / f"src_{name}.png")
        for i, raw in enumerate(OPS):
            ops = tools.parse_ops(raw)
            out = tools.render(im, ops)
            out.save(OUT / f"{name}_{i:02d}.png")
            expected["describe"][f"{name}_{i:02d}"] = tools.describe_ops(ops, out.size)
        expected["auto"][name] = tools.auto_adjust(im)
        expected["smartcrop"][name] = tools.smart_crop(im, tools.parse_ops({}), 4 / 5)
    expected["parsed"] = [tools.parse_ops(raw) for raw in OPS]

    # LUT: identity chart colours pushed through a fixed adjustment, written as .cube
    colors, _, _ = color._chart_layout(9)
    lut = tools.adjust_array(colors.reshape(1, -1, 3), {"temperature": 40, "contrast": 25}).reshape(9, 9, 9, 3)
    color.write_cube(OUT / "test.cube", lut, "Тест golden")
    ok, msg = color.apply_lut(OUT / "test.cube", OUT / "src_landscape.png", OUT / "lut_landscape.png")
    assert ok, msg

    # Lab harmonisation of the landscape towards the portrait
    shutil.copyfile(OUT / "src_landscape.png", OUT / "harmonized_landscape.png")
    d0, d1 = color.harmonize(OUT / "harmonized_landscape.png", OUT / "src_portrait.png", 0.6)
    expected["harmonize"] = {"before": d0, "after": d1}
    expected["lab"] = {
        "input": [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.8, 0.3, 0.1], [0.02, 0.5, 0.9]],
        "output": color.rgb_to_lab(np.array([[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.8, 0.3, 0.1],
                                             [0.02, 0.5, 0.9]], dtype=np.float32)).round(4).tolist(),
    }
    (OUT / "expected.json").write_text(json.dumps(expected, ensure_ascii=False, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
