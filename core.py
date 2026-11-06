"""Shared storage, locks and templates for photos and styles."""

from __future__ import annotations

import json
import shutil
import threading
import time
import uuid
from collections import defaultdict
from pathlib import Path
from typing import BinaryIO

from fastapi import HTTPException
from fastapi.templating import Jinja2Templates
from PIL import Image, ImageOps, UnidentifiedImageError

BASE = Path(__file__).parent
DATA = BASE / "data"
STYLES = BASE / "styles"
DATA.mkdir(exist_ok=True)
STYLES.mkdir(exist_ok=True)

templates = Jinja2Templates(directory=BASE / "templates")
# cache-busting for /static/style.css
templates.env.globals["css_v"] = int((BASE / "static" / "style.css").stat().st_mtime)
IMAGE_EXTS = (".png", ".jpg", ".jpeg", ".webp")

# One edit at a time per photo (manual edits and batch items share this).
PHOTO_LOCKS: defaultdict[str, threading.Lock] = defaultdict(threading.Lock)


def new_id() -> str:
    return uuid.uuid4().hex[:12]


def read_json(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path: Path, data: dict) -> None:
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp.replace(path)


def is_valid_image(path: Path) -> bool:
    try:
        with Image.open(path) as im:
            im.verify()
        return True
    except (UnidentifiedImageError, OSError):
        return False


# ---------- photos ----------

def photo_dir(pid: str) -> Path:
    if not pid.isalnum():
        raise HTTPException(404)
    d = DATA / pid
    if not d.is_dir():
        raise HTTPException(404)
    return d


def load_meta(pid: str) -> dict:
    return read_json(photo_dir(pid) / "meta.json")


def save_meta(meta: dict) -> None:
    write_json(DATA / meta["id"] / "meta.json", meta)


def list_photos() -> list[dict]:
    metas = [read_json(d / "meta.json") for d in DATA.iterdir() if (d / "meta.json").exists()]
    return sorted(metas, key=lambda m: m["created"], reverse=True)


def current_version(meta: dict) -> dict:
    return next(v for v in meta["versions"] if v["n"] == meta["current"])


def next_version_n(meta: dict) -> int:
    return max(v["n"] for v in meta["versions"]) + 1


def add_version(pid: str, n: int, file: str, parent: int, prompt: str, reply: str, seconds: int, **extra) -> None:
    meta = load_meta(pid)
    meta["versions"].append({
        "n": n, "file": file, "parent": parent, "prompt": prompt, "reply": reply,
        "created": time.time(), "seconds": seconds, **extra,
    })
    meta["current"] = n
    save_meta(meta)


def import_upload(fileobj: BinaryIO, filename: str | None) -> str | None:
    """Normalize an uploaded image into data/<id>/v0.* and return the photo id."""
    pid = new_id()
    d = DATA / pid
    d.mkdir()
    try:
        with Image.open(fileobj) as im:
            im = ImageOps.exif_transpose(im)
            if im.mode not in ("RGB", "RGBA"):
                im = im.convert("RGBA" if "A" in im.getbands() else "RGB")
            jpeg = im.mode == "RGB" and (filename or "").lower().endswith((".jpg", ".jpeg"))
            name = "v0.jpg" if jpeg else "v0.png"
            if jpeg:
                im.save(d / name, quality=95)
            else:
                im.save(d / name)
            size = im.size
    except (UnidentifiedImageError, OSError):
        shutil.rmtree(d, ignore_errors=True)
        return None
    now = time.time()
    save_meta({
        "id": pid, "name": filename or name, "created": now, "size": size, "current": 0,
        "versions": [{"n": 0, "file": name, "parent": None, "prompt": None, "reply": "Оригинал", "created": now}],
    })
    return pid


# ---------- styles ----------

def style_dir(sid: str) -> Path:
    if not sid.isalnum():
        raise HTTPException(404)
    d = STYLES / sid
    if not d.is_dir():
        raise HTTPException(404)
    return d


def load_style(sid: str) -> dict:
    return read_json(style_dir(sid) / "style.meta.json")


def save_style(style: dict) -> None:
    write_json(STYLES / style["id"] / "style.meta.json", style)


def list_styles() -> list[dict]:
    items = [read_json(d / "style.meta.json") for d in STYLES.iterdir() if (d / "style.meta.json").exists()]
    return sorted(items, key=lambda s: s["created"], reverse=True)
