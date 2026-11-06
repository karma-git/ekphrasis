"""Deterministic colour tools: 3D LUTs and colour harmonisation.

* bake_lut()  — turn a compiled style.py into a 3D LUT (.cube) by running it on a
                colour chart. The LUT captures the colour/tone part of the style and
                can be used in Lightroom / Photoshop / DaVinci or applied here.
* apply_lut() — trilinear LUT application (numpy).
* harmonize() — pull a generated image's colour statistics (CIE Lab mean/std)
                towards the style reference, so a generative series stays consistent
                in tone and colour even when the generator drifts.
"""

from __future__ import annotations

from pathlib import Path
from typing import Callable

import numpy as np
from PIL import Image

LUT_SIZE = 17
_BLOCK = 14          # px per chart patch
_CHART = 1600        # chart canvas size; patches live in the centre (vignettes barely touch it)


# ---------- I/O helpers ----------

def _load_rgb(path: Path) -> tuple[np.ndarray, np.ndarray | None]:
    with Image.open(path) as im:
        im = im.convert("RGBA") if "A" in im.getbands() else im.convert("RGB")
        arr = np.asarray(im, dtype=np.float32) / 255.0
    if arr.shape[2] == 4:
        return arr[..., :3], arr[..., 3]
    return arr, None


def _save_rgb(path: Path, rgb: np.ndarray, alpha: np.ndarray | None) -> None:
    rgb8 = (np.clip(rgb, 0, 1) * 255 + 0.5).astype(np.uint8)
    if alpha is not None:
        a8 = (np.clip(alpha, 0, 1) * 255 + 0.5).astype(np.uint8)
        Image.fromarray(np.dstack([rgb8, a8]), "RGBA").save(path)
    else:
        Image.fromarray(rgb8, "RGB").save(path)


# ---------- LUT ----------

def _chart_layout(size: int = LUT_SIZE):
    n = size ** 3
    cols = int(np.ceil(np.sqrt(n)))
    side = cols * _BLOCK
    off = (_CHART - side) // 2
    vals = np.linspace(0, 1, size, dtype=np.float32)
    # r fastest, then g, then b (the .cube convention)
    b, g, r = np.meshgrid(vals, vals, vals, indexing="ij")
    colors = np.stack([r.ravel(), g.ravel(), b.ravel()], axis=1)
    return colors, cols, off


def make_chart(path: Path, size: int = LUT_SIZE) -> None:
    colors, cols, off = _chart_layout(size)
    canvas = np.full((_CHART, _CHART, 3), 0.5, dtype=np.float32)
    for i, c in enumerate(colors):
        y, x = divmod(i, cols)
        y0, x0 = off + y * _BLOCK, off + x * _BLOCK
        canvas[y0:y0 + _BLOCK, x0:x0 + _BLOCK] = c
    _save_rgb(path, canvas, None)


def read_chart(path: Path, size: int = LUT_SIZE) -> np.ndarray | None:
    """Read patch means from a processed chart -> LUT array [b, g, r, 3] or None if geometry changed."""
    rgb, _ = _load_rgb(path)
    if rgb.shape[:2] != (_CHART, _CHART):
        return None
    colors, cols, off = _chart_layout(size)
    out = np.empty_like(colors)
    m = 3  # skip patch borders (blur/sharpen bleed)
    for i in range(len(colors)):
        y, x = divmod(i, cols)
        y0, x0 = off + y * _BLOCK, off + x * _BLOCK
        out[i] = rgb[y0 + m:y0 + _BLOCK - m, x0 + m:x0 + _BLOCK - m].reshape(-1, 3).mean(axis=0)
    return out.reshape(size, size, size, 3)  # indexed [b, g, r]


def write_cube(path: Path, lut: np.ndarray, title: str) -> None:
    size = lut.shape[0]
    # .cube is an ASCII format; keep the title ASCII-only so every editor accepts it
    safe = "".join(ch for ch in title if ch.isascii() and ch.isprintable() and ch != '"').strip() or "Photo Codex style"
    lines = [f'TITLE "{safe}"', f"LUT_3D_SIZE {size}", "DOMAIN_MIN 0.0 0.0 0.0", "DOMAIN_MAX 1.0 1.0 1.0"]
    for rgb in lut.reshape(-1, 3):  # [b, g, r] order => r changes fastest
        lines.append(f"{rgb[0]:.6f} {rgb[1]:.6f} {rgb[2]:.6f}")
    path.write_text("\n".join(lines) + "\n", encoding="ascii")


def read_cube(path: Path) -> np.ndarray:
    size, rows = None, []
    for line in path.read_text(encoding="ascii", errors="ignore").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.upper().startswith("LUT_3D_SIZE"):
            size = int(line.split()[1])
        elif line[0].isdigit() or line[0] in "-.":
            rows.append([float(v) for v in line.split()[:3]])
    if not size or len(rows) != size ** 3:
        raise ValueError("bad .cube file")
    return np.asarray(rows, dtype=np.float32).reshape(size, size, size, 3)


def _lut_lookup(rgb: np.ndarray, lut: np.ndarray) -> np.ndarray:
    size = lut.shape[0]
    x = np.clip(rgb, 0, 1) * (size - 1)
    i0 = np.floor(x).astype(np.int32)
    i1 = np.minimum(i0 + 1, size - 1)
    f = x - i0
    r0, g0, b0 = i0[..., 0], i0[..., 1], i0[..., 2]
    r1, g1, b1 = i1[..., 0], i1[..., 1], i1[..., 2]
    fr, fg, fb = f[..., 0:1], f[..., 1:2], f[..., 2:3]

    def c(b, g, r):
        return lut[b, g, r]

    c00 = c(b0, g0, r0) * (1 - fr) + c(b0, g0, r1) * fr
    c01 = c(b0, g1, r0) * (1 - fr) + c(b0, g1, r1) * fr
    c10 = c(b1, g0, r0) * (1 - fr) + c(b1, g0, r1) * fr
    c11 = c(b1, g1, r0) * (1 - fr) + c(b1, g1, r1) * fr
    c0 = c00 * (1 - fg) + c01 * fg
    c1 = c10 * (1 - fg) + c11 * fg
    return c0 * (1 - fb) + c1 * fb


def apply_lut_array(rgb: np.ndarray, lut: np.ndarray, rows: int = 256) -> np.ndarray:
    out = np.empty_like(rgb)
    for y in range(0, rgb.shape[0], rows):  # chunked to keep memory low on big photos
        out[y:y + rows] = _lut_lookup(rgb[y:y + rows], lut)
    return out


def apply_lut(cube: Path, src: Path, out: Path) -> tuple[bool, str]:
    try:
        lut = read_cube(cube)
        rgb, alpha = _load_rgb(src)
        _save_rgb(out, apply_lut_array(rgb, lut), alpha)
        return True, "Стиль применён LUT-таблицей"
    except Exception as exc:  # noqa: BLE001
        return False, f"LUT: {exc}"


def bake_lut(workdir: Path, title: str,
             run_script: Callable[[Path, Path, Path], tuple[bool, str]],
             fidelity_src: Path | None) -> dict:
    """Run style.py on a colour chart and save style.cube. Returns info for the style meta."""
    chart, processed = workdir / "_lut_chart.png", workdir / "_lut_chart_out.png"
    try:
        make_chart(chart)
        ok, msg = run_script(workdir / "style.py", chart, processed)
        if not ok:
            return {"ok": False, "error": f"style.py на цветовой таблице: {msg}"}
        lut = read_chart(processed)
        if lut is None:
            return {"ok": False, "error": "стиль меняет геометрию кадра (кроп/ресайз) — LUT описывает только цвет"}
        cube = workdir / "style.cube"
        write_cube(cube, lut, title)
        info: dict = {"ok": True, "file": "style.cube", "size": LUT_SIZE}
        # How close is the LUT to the full script? (differences = grain, vignette, local effects)
        if fidelity_src and fidelity_src.exists():
            ref_out = workdir / "_lut_ref_script.png"
            ok, _ = run_script(workdir / "style.py", fidelity_src, ref_out)
            if ok:
                a, _ = _load_rgb(ref_out)
                src_rgb, _ = _load_rgb(fidelity_src)
                if a.shape == src_rgb.shape:
                    b = apply_lut_array(src_rgb, lut)
                    info["mae"] = round(float(np.abs(a - b).mean() * 255), 2)
                ref_out.unlink(missing_ok=True)
        return info
    finally:
        chart.unlink(missing_ok=True)
        processed.unlink(missing_ok=True)


# ---------- harmonisation (Lab statistics transfer) ----------

_M = np.array([[0.4124564, 0.3575761, 0.1804375],
               [0.2126729, 0.7151522, 0.0721750],
               [0.0193339, 0.1191920, 0.9503041]], dtype=np.float32)
_M_INV = np.linalg.inv(_M).astype(np.float32)
_WHITE = np.array([0.95047, 1.0, 1.08883], dtype=np.float32)


def rgb_to_lab(rgb: np.ndarray) -> np.ndarray:
    lin = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
    xyz = lin @ _M.T / _WHITE
    f = np.where(xyz > 0.008856, np.cbrt(xyz), 7.787 * xyz + 16 / 116)
    return np.stack([116 * f[..., 1] - 16, 500 * (f[..., 0] - f[..., 1]), 200 * (f[..., 1] - f[..., 2])], axis=-1)


def lab_to_rgb(lab: np.ndarray) -> np.ndarray:
    fy = (lab[..., 0] + 16) / 116
    fx = fy + lab[..., 1] / 500
    fz = fy - lab[..., 2] / 200
    f = np.stack([fx, fy, fz], axis=-1)
    xyz = np.where(f > 0.206893, f ** 3, (f - 16 / 116) / 7.787) * _WHITE
    lin = np.clip(xyz @ _M_INV.T, 0, None)
    return np.clip(np.where(lin <= 0.0031308, lin * 12.92, 1.055 * lin ** (1 / 2.4) - 0.055), 0, 1)


def _stats(rgb: np.ndarray, alpha: np.ndarray | None) -> tuple[np.ndarray, np.ndarray]:
    step = max(1, int(np.sqrt(rgb.shape[0] * rgb.shape[1] / 250_000)))  # subsample big images
    lab = rgb_to_lab(rgb[::step, ::step]).reshape(-1, 3)
    if alpha is not None:
        mask = alpha[::step, ::step].reshape(-1) > 0.5
        if mask.any():
            lab = lab[mask]
    return lab.mean(axis=0), lab.std(axis=0) + 1e-3


def color_distance(a: Path, b: Path) -> float:
    """Rough 'look' distance between two images: Lab mean + contrast differences."""
    ra, aa = _load_rgb(a)
    rb, ab = _load_rgb(b)
    (ma, sa), (mb, sb) = _stats(ra, aa), _stats(rb, ab)
    return round(float(np.sqrt(((ma - mb) ** 2).sum() + ((sa - sb) ** 2).sum())), 1)


def harmonize(path: Path, reference: Path, strength: float = 0.6) -> tuple[float, float]:
    """In-place: move the image's Lab mean/std towards the reference. Returns (distance before, after)."""
    strength = float(np.clip(strength, 0, 1))
    before = color_distance(path, reference)
    if strength == 0:
        return before, before
    rgb, alpha = _load_rgb(path)
    ref_rgb, ref_alpha = _load_rgb(reference)
    mu_r, sd_r = _stats(ref_rgb, ref_alpha)
    mu_s, sd_s = _stats(rgb, alpha)
    ratio = np.clip(sd_r / sd_s, 0.5, 2.0)
    out = np.empty_like(rgb)
    for y in range(0, rgb.shape[0], 256):
        lab = rgb_to_lab(rgb[y:y + 256])
        matched = (lab - mu_s) * ratio + mu_r
        out[y:y + 256] = lab_to_rgb(lab + strength * (matched - lab))
    _save_rgb(path, out, alpha)
    return before, color_distance(path, reference)
