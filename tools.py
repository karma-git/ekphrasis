"""Manual (non-AI) edits: crop, rotate/flip/straighten, light & colour sliders, resize, export.

Everything is plain Pillow + numpy, runs locally in milliseconds and never calls Codex.
The browser describes an edit as one JSON "ops" object:

    {
      "rotate": 90.0,              # total clockwise degrees (90° steps + fine straighten)
      "flip_h": false, "flip_v": false,
      "crop": {"x": .1, "y": 0, "w": .8, "h": 1},   # fractions of the rotated canvas, or null
      "max_side": 2048,            # downscale so the long side fits, or null
      "adj": {"exposure": .3, "contrast": 10, ...}  # see ADJ_RANGES
    }

Order matches Cropper.js: flip -> rotate (canvas expands) -> crop -> resize -> adjustments.
"""

from __future__ import annotations

import io
import json
import math
import threading
import time
from collections import OrderedDict
from urllib.parse import quote

import numpy as np
from fastapi import APIRouter, Form, HTTPException
from fastapi.responses import JSONResponse, RedirectResponse, Response
from PIL import Image, ImageOps

from core import DATA, PHOTO_LOCKS, add_version, current_version, load_meta, next_version_n, photo_dir

router = APIRouter()

# slider -> (min, max, label, unit)
ADJ_RANGES: dict[str, tuple[float, float, str, str]] = {
    "exposure": (-2.0, 2.0, "Экспозиция", " EV"),
    "contrast": (-100, 100, "Контраст", ""),
    "highlights": (-100, 100, "Света", ""),
    "shadows": (-100, 100, "Тени", ""),
    "temperature": (-100, 100, "Температура", ""),
    "tint": (-100, 100, "Оттенок", ""),
    "saturation": (-100, 100, "Насыщенность", ""),
    "vibrance": (-100, 100, "Сочность", ""),
}
PREVIEW_SIDE = 1600


# ---------- ops parsing ----------

def parse_ops(raw: str | dict | None) -> dict:
    if isinstance(raw, str):
        try:
            raw = json.loads(raw or "{}")
        except json.JSONDecodeError as exc:
            raise HTTPException(400, f"bad ops json: {exc}") from exc
    raw = raw or {}
    if not isinstance(raw, dict):
        raise HTTPException(400, "ops must be an object")
    ops: dict = {
        "rotate": float(raw.get("rotate") or 0) % 360,
        "flip_h": bool(raw.get("flip_h")),
        "flip_v": bool(raw.get("flip_v")),
        "crop": None, "max_side": None, "adj": {},
    }
    if abs(ops["rotate"]) < 1e-6 or abs(ops["rotate"] - 360) < 1e-6:
        ops["rotate"] = 0.0
    c = raw.get("crop")
    if isinstance(c, dict):
        x, y, w, h = (min(max(float(c.get(k, d)), 0.0), 1.0) for k, d in (("x", 0), ("y", 0), ("w", 1), ("h", 1)))
        w, h = min(w, 1 - x), min(h, 1 - y)
        if w > 0.001 and h > 0.001 and not (x < 1e-4 and y < 1e-4 and w > 0.9999 and h > 0.9999):
            ops["crop"] = {"x": x, "y": y, "w": w, "h": h}
            if c.get("aspect"):  # exact w/h ratio chosen in the UI (avoids 895×896 for 1:1)
                ops["crop"]["aspect"] = min(max(float(c["aspect"]), 0.05), 20.0)
    if raw.get("max_side"):
        ops["max_side"] = max(16, min(int(raw["max_side"]), 20000))
    for k, v in (raw.get("adj") or {}).items():
        if k in ADJ_RANGES and v not in (None, ""):
            lo, hi = ADJ_RANGES[k][:2]
            val = min(max(float(v), lo), hi)
            if abs(val) > 1e-6:
                ops["adj"][k] = val
    return ops


def ops_is_noop(ops: dict) -> bool:
    return not (ops["rotate"] or ops["flip_h"] or ops["flip_v"] or ops["crop"] or ops["max_side"] or ops["adj"])


def describe_ops(ops: dict, out_size: tuple[int, int]) -> str:
    """Human/Codex-readable summary; used as the version's prompt (and so in styles)."""
    parts = []
    if ops["flip_h"]:
        parts.append("отражение по горизонтали")
    if ops["flip_v"]:
        parts.append("отражение по вертикали")
    if ops["rotate"]:
        r = ops["rotate"] if ops["rotate"] <= 180 else ops["rotate"] - 360
        parts.append(f"поворот {r:+.1f}°".replace(".0°", "°"))
    if ops["crop"]:
        c = ops["crop"]
        parts.append(f"кроп {c['w'] * 100:.0f}%×{c['h'] * 100:.0f}% кадра")
    if ops["max_side"]:
        parts.append(f"уменьшить до {ops['max_side']} px по длинной стороне")
    for k, v in ops["adj"].items():
        label, unit = ADJ_RANGES[k][2], ADJ_RANGES[k][3]
        parts.append(f"{label.lower()} {v:+.2f}{unit}" if k == "exposure" else f"{label.lower()} {v:+.0f}")
    return "Ручная правка: " + " · ".join(parts) + f" → {out_size[0]}×{out_size[1]}"


# ---------- geometry ----------

def rotated_canvas(im: Image.Image, ops: dict) -> Image.Image:
    if ops["flip_h"]:
        im = ImageOps.mirror(im)
    if ops["flip_v"]:
        im = ImageOps.flip(im)
    if ops["rotate"]:
        r = ops["rotate"]
        quarter = {90.0: Image.Transpose.ROTATE_270, 180.0: Image.Transpose.ROTATE_180, 270.0: Image.Transpose.ROTATE_90}
        if r in quarter:  # lossless
            im = im.transpose(quarter[r])
        else:  # Cropper rotates clockwise, PIL counter-clockwise
            fill = (0, 0, 0, 0) if im.mode == "RGBA" else (0, 0, 0)
            im = im.rotate(-r, resample=Image.Resampling.BICUBIC, expand=True, fillcolor=fill)
    return im


def inscribed_rect(w: float, h: float, angle_deg: float) -> tuple[float, float]:
    """Largest axis-aligned rectangle inside a w×h rectangle rotated by angle (no empty corners)."""
    a = math.radians(angle_deg)
    sin_a, cos_a = abs(math.sin(a)), abs(math.cos(a))
    long_side, short_side = (w, h) if w >= h else (h, w)
    if short_side <= 2 * sin_a * cos_a * long_side or abs(sin_a - cos_a) < 1e-10:
        x = 0.5 * short_side
        return (x / sin_a, x / cos_a) if w >= h else (x / cos_a, x / sin_a)
    cos_2a = cos_a * cos_a - sin_a * sin_a
    return (w * cos_a - h * sin_a) / cos_2a, (h * cos_a - w * sin_a) / cos_2a


def geometry(im: Image.Image, ops: dict) -> Image.Image:
    im = rotated_canvas(im, ops)
    if ops["crop"]:
        c, (W, H) = ops["crop"], im.size
        x0, y0 = round(c["x"] * W), round(c["y"] * H)
        w, h = max(1, round(c["w"] * W)), max(1, round(c["h"] * H))
        if c.get("aspect"):
            h = max(1, round(w / c["aspect"]))
        im = im.crop((x0, y0, min(x0 + w, W), min(y0 + h, H)))
    if ops["max_side"] and max(im.size) > ops["max_side"]:
        im = im.copy()
        im.thumbnail((ops["max_side"], ops["max_side"]), Image.Resampling.LANCZOS)
    return im


# ---------- light & colour ----------

def _luma(rgb: np.ndarray) -> np.ndarray:
    return rgb[..., 0] * 0.2126 + rgb[..., 1] * 0.7152 + rgb[..., 2] * 0.0722


def adjust_array(rgb: np.ndarray, adj: dict) -> np.ndarray:
    """rgb: float32 HxWx3 in 0..1 (sRGB). Returns adjusted copy, clipped."""
    if not adj:
        return rgb
    x = rgb.astype(np.float32, copy=True)
    g = lambda k: adj.get(k, 0.0)  # noqa: E731

    if g("temperature") or g("tint"):
        t, m = g("temperature") / 100, g("tint") / 100
        x[..., 0] *= 1 + 0.18 * t
        x[..., 2] *= 1 - 0.18 * t
        x[..., 1] *= 1 - 0.12 * m
    if g("exposure"):
        lin = np.power(np.clip(x, 0, None), 2.2) * (2.0 ** g("exposure"))
        x = np.power(lin, 1 / 2.2)
    if g("highlights") or g("shadows"):
        L = np.clip(_luma(x), 1e-4, None)
        Lc = np.clip(L, 0, 1)
        new = L + g("shadows") / 100 * 0.35 * (1 - Lc) ** 3 * (1 + Lc) \
                + g("highlights") / 100 * 0.35 * Lc ** 3 * (2 - Lc)
        x *= (np.clip(new, 0, None) / L)[..., None]
    if g("contrast"):
        c = g("contrast") / 100
        x = np.clip(x, 0, 1)
        if c > 0:
            s = x * x * (3 - 2 * x)  # smoothstep S-curve
            x = x + (s - x) * c * 1.6
        else:
            x = 0.5 + (x - 0.5) * (1 + c * 0.6)
    if g("saturation") or g("vibrance"):
        L = _luma(x)[..., None]
        k = 1 + g("saturation") / 100
        if g("vibrance"):
            sat = np.clip(x.max(axis=-1) - x.min(axis=-1), 0, 1)[..., None]
            k = k * (1 + g("vibrance") / 100 * (1 - sat) * 0.9)
        x = L + (x - L) * k
    return np.clip(x, 0, 1)


def adjust_image(im: Image.Image, adj: dict) -> Image.Image:
    if not adj:
        return im
    alpha = im.getchannel("A") if im.mode == "RGBA" else None
    arr = np.asarray(im.convert("RGB"), dtype=np.float32) / 255
    out = Image.fromarray((adjust_array(arr, adj) * 255 + 0.5).astype(np.uint8), "RGB")
    if alpha is not None:
        out.putalpha(alpha)
    return out


def render(im: Image.Image, ops: dict) -> Image.Image:
    if im.mode not in ("RGB", "RGBA"):
        im = im.convert("RGBA" if "A" in im.getbands() else "RGB")
    return adjust_image(geometry(im, ops), ops["adj"])


def auto_adjust(im: Image.Image) -> dict:
    """Suggested slider values: exposure from median brightness, WB from gray-world, contrast from spread."""
    small = im.convert("RGB").copy()
    small.thumbnail((400, 400))
    x = np.asarray(small, dtype=np.float32) / 255
    L = _luma(x)
    med = float(np.median(L))
    # conservative: a suggestion the user tweaks, not a full "auto-fix"
    ev = math.log2(max(0.42 ** 2.2, 1e-4) / max(med ** 2.2, 1e-4)) * 0.45
    # white balance from the brighter neutral-ish pixels (gray-world on highlights is less fooled by scene colour)
    hi = (L > np.percentile(L, 60)) & (L < 0.97) & ((x.max(axis=-1) - x.min(axis=-1)) < 0.25)
    px = x[hi] if hi.sum() > 200 else x[(L > 0.08) & (L < 0.92)]
    if len(px) < 50:
        px = x.reshape(-1, 3)
    r, gg, b = (float(v) for v in px.mean(axis=0))
    temp = (b - r) / (0.18 * (r + b) + 1e-6) * 100 * 0.5
    tint = (1 - ((r + b) / 2) / (gg + 1e-6)) / 0.12 * 100 * 0.5
    # a strong cast is usually the scene itself (sunset, neon), so only fix mild-to-moderate casts
    temp *= math.exp(-(temp / 40) ** 2)
    tint *= math.exp(-(tint / 25) ** 2)
    p2, p98 = np.percentile(L, [2, 98])
    spread = float(p98 - p2)
    contrast = 0.0 if spread > 0.8 else min((0.8 - spread) * 50, 25)
    out = {"exposure": round(min(max(ev, -0.8), 0.8), 2), "temperature": round(min(max(temp, -30), 30)),
           "tint": round(min(max(tint, -20), 20)), "contrast": round(contrast)}
    return {k: v for k, v in out.items() if abs(v) >= (0.05 if k == "exposure" else 2)}


# ---------- smart crop (smartcrop.js-style saliency search) ----------

def _importance(x: np.ndarray) -> np.ndarray:
    L = _luma(x)
    gy, gx = np.gradient(L)
    edge = np.hypot(gx, gy)
    edge = np.clip(edge / (np.percentile(edge, 99) + 1e-6), 0, 1)
    s = x.sum(axis=-1, keepdims=True) + 1e-6
    n = x / s  # chromaticity
    skin_ref = np.array([0.78, 0.57, 0.44]) / (0.78 + 0.57 + 0.44)
    r, g, b = x[..., 0], x[..., 1], x[..., 2]
    skin_like = (r > g + 0.06) & (g > b) & (r - b > 0.15) & (L > 0.2) & (L < 0.95)
    skin = np.clip(1 - np.linalg.norm(n - skin_ref, axis=-1) * 18, 0, 1) * skin_like
    sat = np.clip((x.max(axis=-1) - x.min(axis=-1) - 0.25) * 2, 0, 1) * ((L > 0.05) & (L < 0.9))
    e = edge * 0.7 + skin * 1.0 + sat * 0.6
    k = np.ones(5) / 5  # cheap box blur
    e = np.apply_along_axis(lambda r: np.convolve(r, k, "same"), 1, e)
    e = np.apply_along_axis(lambda c: np.convolve(c, k, "same"), 0, e)
    return e


def _window_weight(w: int, h: int) -> np.ndarray:
    """Per-pixel weight inside a crop window: bonus on the rule-of-thirds lines,
    negative weight in a thin band at the border so cutting through an object is penalised."""
    u, v = np.linspace(0, 1, w), np.linspace(0, 1, h)
    thirds = lambda t: np.maximum(np.exp(-((t - 1 / 3) ** 2) / 0.01), np.exp(-((t - 2 / 3) ** 2) / 0.01))  # noqa: E731
    border = lambda t: np.clip(np.minimum(t, 1 - t) / 0.06, 0, 1) * 2 - 1  # noqa: E731  -1 at the edge .. 1 inside
    b = np.minimum.outer(border(v), border(u))
    return np.where(b > 0, b * (1 + 0.6 * np.outer(thirds(v), thirds(u))), b * 1.5)


def smart_crop(im: Image.Image, ops: dict, aspect: float) -> dict:
    """Best crop window (fractions of the rotated canvas) for the given aspect = w/h."""
    canvas = rotated_canvas(im.convert("RGB"), {**ops, "crop": None})
    W0, H0 = canvas.size
    scale = 200 / max(W0, H0)
    small = canvas.resize((max(1, round(W0 * scale)), max(1, round(H0 * scale))), Image.Resampling.BILINEAR)
    x = np.asarray(small, dtype=np.float32) / 255
    E = _importance(x)
    Hs, Ws = E.shape
    # search only inside the area without empty (rotated-away) corners
    if ops["rotate"] % 90:
        iw, ih = inscribed_rect(im.width, im.height, ops["rotate"])
        aw, ah = iw * scale, ih * scale
    else:
        aw, ah = Ws, Hs
    ax0, ay0 = (Ws - aw) / 2, (Hs - ah) / 2
    total = E[int(ay0):int(ay0 + ah), int(ax0):int(ax0 + aw)].sum() + 1e-6
    best = (-1.0, None)
    for s in (1.0, 0.9, 0.8, 0.7, 0.6):
        if aw / ah > aspect:
            h = ah * s; w = h * aspect
        else:
            w = aw * s; h = w / aspect
        wi, hi = max(2, int(w)), max(2, int(h))
        wt = _window_weight(wi, hi)
        steps_x = max(1, int((aw - wi) / 3)) + 1
        steps_y = max(1, int((ah - hi) / 3)) + 1
        for ix in np.linspace(ax0, ax0 + aw - wi, min(steps_x, 25)):
            for iy in np.linspace(ay0, ay0 + ah - hi, min(steps_y, 25)):
                x0, y0 = int(round(ix)), int(round(iy))
                win = E[y0:y0 + hi, x0:x0 + wi]
                if win.shape != wt.shape:
                    continue
                score = float((win * wt).sum()) / total * (0.9 + 0.1 * s)
                if score > best[0]:
                    best = (score, (x0, y0, wi, hi))
    if best[1] is None:
        return {"x": 0, "y": 0, "w": 1, "h": 1}
    x0, y0, wi, hi = best[1]
    return {"x": x0 / Ws, "y": y0 / Hs, "w": wi / Ws, "h": hi / Hs}


# ---------- caching for live preview ----------

_PREVIEW_CACHE: "OrderedDict[tuple, Image.Image]" = OrderedDict()
_CACHE_LOCK = threading.Lock()


def _open_version(pid: str, n: int | None) -> tuple[dict, dict]:
    meta = load_meta(pid)
    v = current_version(meta) if n is None else next((v for v in meta["versions"] if v["n"] == n), None)
    if v is None:
        raise HTTPException(404, "no such version")
    return meta, v


def preview_base(pid: str, file: str) -> Image.Image:
    path = photo_dir(pid) / file
    key = (pid, file, path.stat().st_mtime)
    with _CACHE_LOCK:
        if key in _PREVIEW_CACHE:
            _PREVIEW_CACHE.move_to_end(key)
            return _PREVIEW_CACHE[key]
    with Image.open(path) as im:
        im = im.convert("RGBA" if "A" in im.getbands() else "RGB")
        im.thumbnail((PREVIEW_SIDE, PREVIEW_SIDE), Image.Resampling.LANCZOS)
    with _CACHE_LOCK:
        _PREVIEW_CACHE[key] = im
        while len(_PREVIEW_CACHE) > 8:
            _PREVIEW_CACHE.popitem(last=False)
    return im


# ---------- routes ----------

@router.get("/p/{pid}/tools/preview")
def tools_preview(pid: str, n: int, adj: str = "{}"):
    """Downscaled base with only light/colour applied (geometry is shown live by Cropper.js)."""
    _, v = _open_version(pid, n)
    ops = parse_ops({"adj": json.loads(adj or "{}")})
    im = adjust_image(preview_base(pid, v["file"]), ops["adj"])
    buf = io.BytesIO()
    im.convert("RGB").save(buf, "JPEG", quality=88)
    return Response(buf.getvalue(), media_type="image/jpeg", headers={"Cache-Control": "no-store"})


@router.get("/p/{pid}/tools/auto")
def tools_auto(pid: str, n: int):
    _, v = _open_version(pid, n)
    return JSONResponse(auto_adjust(preview_base(pid, v["file"])))


@router.post("/p/{pid}/tools/smartcrop")
def tools_smartcrop(pid: str, n: int = Form(...), aspect: float = Form(...), ops: str = Form("{}")):
    if not 0.05 < aspect < 20:
        raise HTTPException(400, "bad aspect")
    _, v = _open_version(pid, n)
    return JSONResponse(smart_crop(preview_base(pid, v["file"]), parse_ops(ops), aspect))


@router.post("/p/{pid}/tools/apply")
def tools_apply(pid: str, n: int = Form(...), ops: str = Form(...)):
    parsed = parse_ops(ops)
    if ops_is_noop(parsed):
        return RedirectResponse(f"/p/{pid}", status_code=303)
    lock = PHOTO_LOCKS[pid]
    if not lock.acquire(blocking=False):
        raise HTTPException(409, "Фото сейчас обрабатывается — подождите")
    try:
        started = time.time()
        meta, base = _open_version(pid, n)
        with Image.open(DATA / pid / base["file"]) as im:
            out = render(im, parsed)
        n_new = next_version_n(meta)
        name = f"v{n_new}.png"
        out.save(DATA / pid / name)
        add_version(pid, n_new, name, base["n"], describe_ops(parsed, out.size),
                    "Готово локально, без Codex", round(time.time() - started), mode="tools", ops=parsed)
    finally:
        lock.release()
    return RedirectResponse(f"/p/{pid}", status_code=303)


EXPORT_FORMATS = {"jpeg": ("JPEG", ".jpg", "image/jpeg"), "webp": ("WEBP", ".webp", "image/webp"),
                  "png": ("PNG", ".png", "image/png")}


@router.get("/p/{pid}/export/{n}")
def export(pid: str, n: int, fmt: str = "jpeg", q: int = 92, max_side: int | None = None):
    if fmt not in EXPORT_FORMATS:
        raise HTTPException(400, "fmt must be jpeg, webp or png")
    meta, v = _open_version(pid, n)
    pil_fmt, ext, mime = EXPORT_FORMATS[fmt]
    with Image.open(DATA / pid / v["file"]) as im:
        im.load()
        if max_side and max(im.size) > max_side:
            im.thumbnail((max_side, max_side), Image.Resampling.LANCZOS)
        if pil_fmt == "JPEG" and im.mode != "RGB":
            bg = Image.new("RGB", im.size, (255, 255, 255))
            bg.paste(im, mask=im.getchannel("A") if "A" in im.getbands() else None)
            im = bg
        buf = io.BytesIO()
        kw = {"quality": max(1, min(q, 100))} if pil_fmt in ("JPEG", "WEBP") else {"optimize": True}
        if pil_fmt == "JPEG":
            kw.update(optimize=True, progressive=True)
        im.save(buf, pil_fmt, **kw)
    stem = meta["name"].rsplit(".", 1)[0]
    filename = f"{stem}-v{n}{'-' + str(max_side) if max_side else ''}{ext}"
    return Response(buf.getvalue(), media_type=mime,
                    headers={"Content-Disposition": f"attachment; filename*=UTF-8''{quote(filename)}"})
