"""Masks and erasing: find people, remove background, fill a mask with LaMa (local) or Codex (generative).

Ideas are taken from IOPaint (Apache-2.0): models run locally through onnxruntime, and only the masked area
is replaced. Everything outside the mask keeps the original pixels, even for the generative (Codex) fill.

Models download on first use into models/:
  * yolox_m.onnx          (~100 MB, Megvii YOLOX, Apache-2.0)            - person boxes (every person, any size)
  * u2net_human_seg.onnx  (~170 MB, rembg release, U^2-Net, Apache-2.0)  - silhouette inside each box
  * isnet-general-use.onnx (~170 MB, rembg release, DIS/IS-Net, Apache-2.0) - foreground / background
  * lama_fp32.onnx        (~200 MB, Carve/LaMa-ONNX, Apache-2.0)          - inpainting, 512x512
"""

from __future__ import annotations

import base64
import io
import shutil
import threading
import urllib.request
from collections import deque
from pathlib import Path
from typing import Callable

import numpy as np
from fastapi import APIRouter, File, Form, HTTPException, Request, UploadFile
from fastapi.responses import HTMLResponse, JSONResponse
from PIL import Image, ImageFilter

import codex_runner
from core import BASE, DATA, load_meta, templates
from jobs import Job, JobError, start_job

router = APIRouter()
MODELS_DIR = BASE / "models"
MODELS = {
    "detector": ("yolox_m.onnx", "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_m.onnx"),
    "people": ("u2net_human_seg.onnx", "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2net_human_seg.onnx"),
    "subject": ("isnet-general-use.onnx", "https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx"),
    "lama": ("lama_fp32.onnx", "https://huggingface.co/Carve/LaMa-ONNX/resolve/main/lama_fp32.onnx"),
}
_SESSIONS: dict[str, object] = {}
_MODEL_LOCKS: dict[str, threading.Lock] = {k: threading.Lock() for k in MODELS}  # per model: loading LaMa must not block detection
Log = Callable[[str], None] | None


# ---------- models ----------

def ensure_model(key: str, on_log: Log = None) -> Path:
    name, url = MODELS[key]
    path = MODELS_DIR / name
    if path.exists():
        return path
    MODELS_DIR.mkdir(exist_ok=True)
    part = path.with_suffix(".part")
    if on_log:
        on_log(f"Скачиваю модель {name} (один раз)…")
    with urllib.request.urlopen(url, timeout=60) as r, open(part, "wb") as f:
        total = int(r.headers.get("Content-Length") or 0)
        done, next_mark = 0, 10
        while chunk := r.read(1 << 20):
            f.write(chunk)
            done += len(chunk)
            if total and on_log and done * 100 // total >= next_mark:
                on_log(f"  {name}: {done * 100 // total}% из {total >> 20} МБ")
                next_mark += 10
    part.replace(path)
    return path


def session(key: str, on_log: Log = None):
    with _MODEL_LOCKS[key]:
        if key not in _SESSIONS:
            import onnxruntime as ort  # imported lazily: the app works without it until masks are used
            opts = ort.SessionOptions()
            opts.log_severity_level = 3
            _SESSIONS[key] = ort.InferenceSession(str(ensure_model(key, on_log)), opts,
                                                  providers=["CPUExecutionProvider"])
        return _SESSIONS[key]


# ---------- segmentation ----------

def _segment(key: str, im: Image.Image, size: int, mean, std, on_log: Log = None) -> np.ndarray:
    """rembg-style preprocessing; returns a 0..1 float mask at the image's size."""
    sess = session(key, on_log)
    x = np.asarray(im.convert("RGB").resize((size, size), Image.Resampling.LANCZOS), dtype=np.float32)
    x = x / max(float(x.max()), 1e-6)
    x = (x - np.array(mean, np.float32)) / np.array(std, np.float32)
    x = x.transpose(2, 0, 1)[None]
    out = sess.run(None, {sess.get_inputs()[0].name: x})[0][0, 0]
    out = (out - out.min()) / max(float(out.max() - out.min()), 1e-6)
    return np.asarray(Image.fromarray((out * 255).astype(np.uint8)).resize(im.size, Image.Resampling.BILINEAR),
                      dtype=np.float32) / 255


def people_mask(im: Image.Image, on_log: Log = None) -> np.ndarray:
    return _segment("people", im, 320, (0.485, 0.456, 0.406), (0.229, 0.224, 0.225), on_log)


def subject_mask(im: Image.Image, on_log: Log = None) -> np.ndarray:
    return _segment("subject", im, 1024, (0.5, 0.5, 0.5), (1.0, 1.0, 1.0), on_log)


def detect_people(im: Image.Image, on_log: Log = None, conf: float = 0.35) -> list[tuple[float, float, float, float, float]]:
    """YOLOX (COCO) person boxes in image pixels: [(x0, y0, x1, y1, score)]."""
    sess = session("detector", on_log)
    size = 640
    rgb = im.convert("RGB")
    r = min(size / rgb.width, size / rgb.height)
    resized = rgb.resize((max(1, int(rgb.width * r)), max(1, int(rgb.height * r))), Image.Resampling.BILINEAR)
    canvas = np.full((size, size, 3), 114, np.float32)
    canvas[:resized.height, :resized.width] = np.asarray(resized, np.float32)[..., ::-1]  # YOLOX expects BGR, 0..255
    out = sess.run(None, {sess.get_inputs()[0].name: canvas.transpose(2, 0, 1)[None]})[0][0]
    grids, strides = [], []
    for st in (8, 16, 32):
        g = size // st
        yv, xv = np.meshgrid(np.arange(g), np.arange(g), indexing="ij")
        grids.append(np.stack((xv, yv), -1).reshape(-1, 2))
        strides.append(np.full((g * g, 1), st))
    grids, strides = np.concatenate(grids), np.concatenate(strides)
    xy = (out[:, :2] + grids) * strides
    wh = np.exp(out[:, 2:4]) * strides
    score = out[:, 4] * out[:, 5]  # objectness * P(person); COCO class 0 = person
    keep = score > conf
    xy, wh, score = xy[keep], wh[keep], score[keep]
    boxes = np.concatenate([xy - wh / 2, xy + wh / 2], 1) / r
    order, picked = np.argsort(-score), []
    while order.size:  # NMS
        i = order[0]
        picked.append(i)
        xx0 = np.maximum(boxes[i, 0], boxes[order[1:], 0]); yy0 = np.maximum(boxes[i, 1], boxes[order[1:], 1])
        xx1 = np.minimum(boxes[i, 2], boxes[order[1:], 2]); yy1 = np.minimum(boxes[i, 3], boxes[order[1:], 3])
        inter = np.clip(xx1 - xx0, 0, None) * np.clip(yy1 - yy0, 0, None)
        area = lambda b: (b[..., 2] - b[..., 0]) * (b[..., 3] - b[..., 1])  # noqa: E731
        iou = inter / (area(boxes[i]) + area(boxes[order[1:]]) - inter + 1e-6)
        order = order[1:][iou < 0.45]
    W, H = rgb.size
    return [(max(0.0, b[0]), max(0.0, b[1]), min(W, b[2]), min(H, b[3]), float(score[i]))
            for i in picked for b in [boxes[i]]]


def people_instances(im: Image.Image, on_log: Log = None) -> tuple[np.ndarray, list[dict]]:
    """Every person as its own mask: YOLOX box -> U^2-Net silhouette inside the (padded) box.

    Returns (labels uint8 HxW, 0 = none; people sorted largest first with id = index + 1)."""
    rgb = im.convert("RGB")
    W, H = rgb.size
    boxes = detect_people(rgb, on_log)
    found = []
    for x0, y0, x1, y1, sc in boxes:
        bw, bh = x1 - x0, y1 - y0
        if bw < 4 or bh < 8:
            continue
        px, py = bw * 0.15, bh * 0.08
        cb = (int(max(0, x0 - px)), int(max(0, y0 - py)), int(min(W, x1 + px)), int(min(H, y1 + py)))
        crop = rgb.crop(cb)
        sil = people_mask(crop, on_log) > 0.5
        inner = np.zeros_like(sil)  # keep the silhouette inside the detector box (not the neighbour's)
        ix0, iy0 = int(x0 - cb[0]), int(y0 - cb[1])
        inner[iy0:iy0 + int(bh) + 1, max(0, ix0 - int(px / 2)):ix0 + int(bw + px / 2) + 1] = True
        sil &= inner
        if sil.sum() < 0.12 * bw * bh:  # tiny / unclear person: fall back to an ellipse in the box
            yy, xx = np.mgrid[:sil.shape[0], :sil.shape[1]]
            cx, cy = ix0 + bw / 2, iy0 + bh / 2
            sil = ((xx - cx) / (bw * 0.55)) ** 2 + ((yy - cy) / (bh * 0.55)) ** 2 <= 1
        # silhouettes often miss shoes and the contact shadow: add the bottom of the box under the person
        legs = sil[iy0 + int(bh * 0.72):iy0 + int(bh * 0.86)]
        cols = np.nonzero(legs.sum(axis=0) > 0)[0] if legs.size else np.array([])
        if cols.size:
            foot_top = iy0 + int(bh * 0.86)
            sil[foot_top:min(sil.shape[0], iy0 + int(bh * 1.03)), max(0, cols.min() - 2):cols.max() + 3] = True
        full = np.zeros((H, W), bool)
        full[cb[1]:cb[3], cb[0]:cb[2]] = sil
        found.append({"mask": full, "area": float(full.mean()), "score": round(sc, 2),
                      "bbox": [x0 / W, y0 / H, bw / W, bh / H]})
    found.sort(key=lambda p: -p["area"])
    found = found[:250]
    labels = np.zeros((H, W), np.uint8)
    for i in range(len(found), 0, -1):  # bigger (usually nearer) people win overlapping pixels
        labels[found[i - 1]["mask"]] = i
    people = []
    for i, p in enumerate(found, 1):
        p.pop("mask")
        people.append({"id": i, **p})
    if on_log:
        on_log(f"Найдено людей: {len(people)}")
    return labels, people


def label_components(binary: np.ndarray, max_side: int = 256, min_frac: float = 0.002) -> tuple[np.ndarray, list[dict]]:
    """Connected components (4-neighbour) on a downscaled grid, mapped back to full size.

    Returns (labels uint8 HxW with 0 = none, [{id, area, bbox:[x,y,w,h] fractions}, …] largest first)."""
    H, W = binary.shape
    k = max(H, W) / max_side
    sh, sw = max(1, round(H / k)), max(1, round(W / k))
    small = np.asarray(Image.fromarray(binary.astype(np.uint8) * 255).resize((sw, sh), Image.Resampling.BILINEAR)) > 96
    lab = np.zeros((sh, sw), np.int32)
    comps, cur = [], 0
    for y0, x0 in zip(*np.nonzero(small)):
        if lab[y0, x0]:
            continue
        cur += 1
        q, pts = deque([(y0, x0)]), []
        lab[y0, x0] = cur
        while q:
            y, x = q.popleft()
            pts.append((y, x))
            for ny, nx in ((y + 1, x), (y - 1, x), (y, x + 1), (y, x - 1)):
                if 0 <= ny < sh and 0 <= nx < sw and small[ny, nx] and not lab[ny, nx]:
                    lab[ny, nx] = cur
                    q.append((ny, nx))
        ys, xs = zip(*pts)
        comps.append({"label": cur, "area": len(pts) / (sh * sw),
                      "bbox": [min(xs) / sw, min(ys) / sh, (max(xs) + 1 - min(xs)) / sw, (max(ys) + 1 - min(ys)) / sh]})
    comps = sorted((c for c in comps if c["area"] >= min_frac), key=lambda c: -c["area"])[:250]
    remap = np.zeros(cur + 1, np.uint8)
    for i, c in enumerate(comps, 1):
        remap[c["label"]] = i
        c["id"] = i
        del c["label"]
    small_lab = Image.fromarray(remap[lab])
    full = np.asarray(small_lab.resize((W, H), Image.Resampling.NEAREST)) * binary
    return full.astype(np.uint8), comps


# ---------- inpainting ----------

def _dilate(mask: Image.Image, px: int) -> Image.Image:
    px = max(1, px) | 1
    while px > 1:  # MaxFilter is O(size^2); grow in steps
        step = min(px, 9) | 1
        mask = mask.filter(ImageFilter.MaxFilter(step))
        px -= step - 1
    return mask


def _crop_box(bbox, W: int, H: int, min_side: int, aspects=(1.0,)) -> tuple[int, int, int, int]:
    """Context box around a mask bbox: ~2x the bbox, at least min_side, aspect closest to one of `aspects`."""
    x0, y0, x1, y1 = bbox
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    w, h = max((x1 - x0) * 2, min_side), max((y1 - y0) * 2, min_side)
    a = min(aspects, key=lambda r: abs(np.log((w / h) / r)))
    if w / h < a:
        w = h * a
    else:
        h = w / a
    w, h = min(w, W), min(h, H)
    left = int(min(max(cx - w / 2, 0), W - w))
    top = int(min(max(cy - h / 2, 0), H - h))
    return left, top, left + int(w), top + int(h)


def _protect(m: Image.Image, keep: Image.Image | None) -> Image.Image:
    """Remove protected pixels (people the user kept) from a dilated mask."""
    if keep is None:
        return m
    k = np.asarray(keep.convert("L")) > 127
    return Image.fromarray(np.where(k, 0, np.asarray(m)).astype(np.uint8))


def lama_fill(im: Image.Image, mask: Image.Image, on_log: Log = None, keep: Image.Image | None = None) -> Image.Image:
    """Inpaint each masked region with LaMa (512x512) in its own context crop, paste back only the mask."""
    sess = session("lama", on_log)
    names = [i.name for i in sess.get_inputs()]
    rgb = im.convert("RGB")
    W, H = rgb.size
    grow = max(3, round(max(W, H) * 0.006))
    m = _protect(_dilate(mask.convert("L").point(lambda v: 255 if v > 127 else 0), grow), keep)
    labels, comps = label_components(np.asarray(m) > 0, min_frac=0.00002)
    out = rgb.copy()
    # merge components whose boxes are close, to keep the number of LaMa runs reasonable
    for i, c in enumerate(comps, 1):
        bx, by, bw, bh = c["bbox"]
        box = _crop_box((bx * W, by * H, (bx + bw) * W, (by + bh) * H), W, H, min_side=min(512, W, H))
        region_mask = Image.fromarray(((labels == c["id"]) * 255).astype(np.uint8)).crop(box)
        region_mask = _protect(_dilate(region_mask, 3), keep.crop(box) if keep is not None else None)
        crop = out.crop(box)
        img_t = np.asarray(crop.resize((512, 512), Image.Resampling.BICUBIC), np.float32).transpose(2, 0, 1)[None] / 255
        msk_t = (np.asarray(region_mask.resize((512, 512), Image.Resampling.BILINEAR), np.float32) > 64)[None, None].astype(np.float32)
        res = sess.run(None, {names[0]: img_t, names[1]: msk_t})[0][0].transpose(1, 2, 0)
        if res.max() <= 1.5:  # some exports return 0..1
            res = res * 255
        filled = Image.fromarray(np.clip(res, 0, 255).astype(np.uint8)).resize(crop.size, Image.Resampling.BICUBIC)
        soft = region_mask.filter(ImageFilter.GaussianBlur(max(1, grow / 2)))
        out.paste(Image.composite(filled, crop, soft), box[:2])
        if on_log:
            on_log(f"LaMa: область {i}/{len(comps)} ({box[2] - box[0]}×{box[3] - box[1]})")
    if im.mode == "RGBA":
        out.putalpha(im.getchannel("A"))
    return out


CODEX_FILL_TEMPLATE = """You are a photo retoucher working in the current directory.
Input 1 is `{src}`: a crop of a photo. Input 2 is `{vis}`: the same crop where the area to REMOVE is painted solid magenta.
Task: remove whatever is under the magenta area and fill it with a natural, seamless continuation of the surroundings
(background, textures, lighting, perspective). {hint}
Use your built-in image generation to edit input 1. Keep the exact same framing and composition — only the
magenta area may change; never add magenta to the result.
Save the final image as `{out}` (PNG, same aspect ratio as input 1) in the current directory. Do not create other files.
Reply with one short sentence in Russian describing what you filled in."""


def codex_fill(workdir: Path, im: Image.Image, mask: Image.Image, hint: str, on_log: Log = None,
               keep: Image.Image | None = None) -> tuple[Image.Image, str]:
    """Generative fill through Codex on a context crop; only the (feathered) mask is pasted back."""
    rgb = im.convert("RGB")
    W, H = rgb.size
    grow = max(3, round(max(W, H) * 0.008))
    m = _protect(_dilate(mask.convert("L").point(lambda v: 255 if v > 127 else 0), grow), keep)
    bbox = m.getbbox()
    if not bbox:
        raise JobError("Маска пустая")
    box = _crop_box(bbox, W, H, min_side=min(768, W, H), aspects=(1.0, 2 / 3, 3 / 2))
    crop, mcrop = rgb.crop(box), m.crop(box)
    tmp = workdir / "_fill"
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir()
    crop.save(tmp / "fill_src.png")
    vis = crop.copy()
    vis.paste((255, 0, 255), mask=mcrop)
    vis.save(tmp / "fill_mask.png")
    hint_txt = f"What should be there instead (user hint): {hint.strip()}" if hint.strip() else ""
    prompt = CODEX_FILL_TEMPLATE.format(src="fill_src.png", vis="fill_mask.png", out="fill_out.png", hint=hint_txt)
    run = codex_runner.run_codex(tmp, prompt, [tmp / "fill_src.png", tmp / "fill_mask.png"], on_log)
    result = codex_runner._finish_edit(run, tmp, "fill_out.png", on_log)
    if not result.ok or not result.output:
        raise JobError(result.message)
    with Image.open(result.output) as gen:
        gen = gen.convert("RGB").resize(crop.size, Image.Resampling.LANCZOS)
    soft = mcrop.filter(ImageFilter.GaussianBlur(max(1, grow / 2)))
    out = rgb.copy()
    out.paste(Image.composite(gen, crop, soft), box[:2])
    shutil.rmtree(tmp, ignore_errors=True)
    if im.mode == "RGBA":
        out.putalpha(im.getchannel("A"))
    return out, result.message


# ---------- background ----------

def main_subject_alpha(rgb: Image.Image, on_log: Log = None) -> Image.Image:
    """IS-Net alpha, restricted to the largest connected object (drops half-detected background people etc.)."""
    soft = subject_mask(rgb, on_log)
    labels, comps = label_components(soft > 0.5, min_frac=0.0005)
    if len(comps) > 1:
        keep = Image.fromarray(((labels == comps[0]["id"]) * 255).astype(np.uint8))
        keep = _dilate(keep, max(5, round(max(rgb.size) * 0.01))).filter(ImageFilter.GaussianBlur(3))
        soft = soft * (np.asarray(keep, np.float32) / 255)
    return Image.fromarray((soft * 255).astype(np.uint8))


def _blur_background(rgb: Image.Image, alpha: Image.Image, radius: float) -> Image.Image:
    """Normalized blur of the background only: blur(img*bg) / blur(bg), so the subject does not glow into it."""
    bg_w = 1 - np.asarray(_dilate(alpha.point(lambda v: 255 if v > 20 else 0), 5), np.float32) / 255
    x = np.asarray(rgb, np.float32)

    def gblur(arr: np.ndarray) -> np.ndarray:
        # Pillow blurs only 8-bit images; quantisation is fine once weak areas fall back below
        chans = [np.asarray(Image.fromarray(np.clip(arr[..., c], 0, 255).astype(np.uint8))
                            .filter(ImageFilter.GaussianBlur(radius)), np.float32) for c in range(arr.shape[-1])]
        return np.stack(chans, -1)

    num = gblur(np.concatenate([x * bg_w[..., None], bg_w[..., None] * 255], -1).astype(np.float32))
    out = num[..., :3] / np.clip(num[..., 3:] / 255, 1e-3, None)
    # where the subject covers the whole blur window there is no background to borrow: fall back to a wider blur
    weak = (num[..., 3] / 255 < 0.06)[..., None]
    if weak.any():
        wide = np.asarray(rgb.filter(ImageFilter.GaussianBlur(radius * 2)), np.float32)
        out = np.where(weak, wide, out)
    return Image.fromarray(np.clip(out, 0, 255).astype(np.uint8))


def remove_background(im: Image.Image, mode: str, color: str = "#ffffff", blur: int = 50,
                      on_log: Log = None) -> Image.Image:
    rgb = im.convert("RGB")
    alpha = main_subject_alpha(rgb, on_log)
    if mode == "transparent":
        out = rgb.copy()
        out.putalpha(alpha)
        return out
    if mode == "color":
        c = color.lstrip("#")
        bg = Image.new("RGB", rgb.size, tuple(int(c[i:i + 2], 16) for i in (0, 2, 4)) if len(c) == 6 else (255, 255, 255))
    elif mode == "blur":
        bg = _blur_background(rgb, alpha, max(1.0, max(rgb.size) * blur / 100 * 0.02))
    else:
        raise JobError(f"unknown mode {mode}")
    return Image.composite(rgb, bg, alpha)


# ---------- routes ----------

def _version(pid: str, n: int) -> tuple[dict, dict]:
    meta = load_meta(pid)
    v = next((v for v in meta["versions"] if v["n"] == n), None)
    if v is None:
        raise HTTPException(404, "no such version")
    return meta, v


def _png_data_url(arr: np.ndarray) -> str:
    buf = io.BytesIO()
    Image.fromarray(arr).save(buf, "PNG")
    return "data:image/png;base64," + base64.b64encode(buf.getvalue()).decode()


@router.post("/mask/warm")
def warm():
    """Load already-downloaded models in the background (first LaMa load takes ~40 s on CPU)."""
    def go():
        for key in ("detector", "people", "lama"):
            if (MODELS_DIR / MODELS[key][0]).exists():
                try:
                    session(key)
                except Exception as exc:  # noqa: BLE001
                    print(f"[masks] cannot load {key}: {exc}")
    threading.Thread(target=go, daemon=True).start()
    return JSONResponse({"ok": True})


@router.post("/p/{pid}/mask/people")
def find_people(pid: str, n: int = Form(...)):
    """People components at preview size: label PNG (pixel value = id) + list; largest = likely main subject."""
    from tools import preview_base
    _, v = _version(pid, n)
    im = preview_base(pid, v["file"]).convert("RGB")
    labels, people = people_instances(im)
    return JSONResponse({"labels": _png_data_url(labels), "people": people, "size": im.size})


def _read_mask(upload: UploadFile, size: tuple[int, int]) -> Image.Image:
    with Image.open(upload.file) as m:
        bands = m.getbands()
        m = m.convert("RGBA")
        # the UI paints the mask into the alpha channel; a mask without alpha is read by luminance
        ch = m.getchannel("A") if "A" in bands else m.convert("L")
        return ch.resize(size, Image.Resampling.BILINEAR)


@router.post("/p/{pid}/mask/erase", response_class=HTMLResponse)
def erase(request: Request, pid: str, n: int = Form(...), engine: str = Form("lama"), hint: str = Form(""),
          people: int = Form(0), mask: UploadFile = File(...), keep: UploadFile | None = File(None)):
    meta, v = _version(pid, n)
    with Image.open(DATA / pid / v["file"]) as im:
        size = im.size
    m = _read_mask(mask, size)
    k = _read_mask(keep, size) if keep is not None and keep.filename else None
    coverage = float(np.asarray(m).mean()) / 255
    if coverage < 0.0001:
        raise HTTPException(400, "Маска пустая — закрасьте, что убрать")
    what = f"{people} чел." if people else "выделенное"
    if engine == "codex":
        prompt = f"Стереть {what} (Codex, только по маске){': ' + hint.strip() if hint.strip() else ''}"
    else:
        prompt = f"Стереть {what} (LaMa, локально)"

    def fn(job: Job, meta: dict, base: dict, out_name: str):
        with Image.open(DATA / pid / base["file"]) as im:
            im.load()
            if engine == "codex":
                out, reply = codex_fill(DATA / pid, im, m, hint, job.log.append, keep=k)
            else:
                out, reply = lama_fill(im, m, job.log.append, keep=k), "Стёрто локально через LaMa"
        out.save(DATA / pid / out_name)
        return reply, {"mode": f"erase-{engine}", "mask_coverage": round(coverage, 4)}

    title = "Codex дорисовывает…" if engine == "codex" else "LaMa стирает…"
    job = start_job(pid, prompt, fn, title=title, base_n=n)
    return templates.TemplateResponse(request, "_status.html", {"meta": meta, "job": job})


@router.post("/p/{pid}/mask/background", response_class=HTMLResponse)
def background(request: Request, pid: str, n: int = Form(...), mode: str = Form("transparent"),
               color: str = Form("#ffffff"), blur: int = Form(50)):
    meta, _ = _version(pid, n)
    labels = {"transparent": "Удалить фон (прозрачный)", "color": f"Заменить фон на цвет {color}",
              "blur": f"Размыть фон ({blur}%)"}
    if mode not in labels:
        raise HTTPException(400, "bad mode")

    def fn(job: Job, meta: dict, base: dict, out_name: str):
        with Image.open(DATA / pid / base["file"]) as im:
            im.load()
            out = remove_background(im, mode, color, max(1, min(blur, 100)), job.log.append)
        out.save(DATA / pid / out_name)
        return "Готово локально (IS-Net)", {"mode": f"bg-{mode}"}

    job = start_job(pid, labels[mode], fn, title="Отделяю объект от фона…", base_n=n)
    return templates.TemplateResponse(request, "_status.html", {"meta": meta, "job": job})
