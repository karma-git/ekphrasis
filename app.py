"""Photo editor prototype: FastAPI + server-side rendering (Jinja2 + htmx),
edits are done by Codex CLI using a ChatGPT subscription (no API key)."""

from __future__ import annotations

import shutil
from pathlib import Path

import yaml
from PIL import Image
from fastapi import FastAPI, File, Form, HTTPException, Request, UploadFile
from fastapi.responses import FileResponse, HTMLResponse, RedirectResponse, Response
from fastapi.staticfiles import StaticFiles

import codex_runner
import styles
import masks
import tools
from jobs import JOBS, LOCK, Job, JobError, photo_busy, start_job
from core import (
    BASE, DATA, IMAGE_EXTS, PHOTO_LOCKS, add_version, current_version, import_upload, is_valid_image,
    list_photos, load_meta, next_version_n, photo_dir, save_meta, templates,
    VersionHistoryError, version_chain,
    get_upload_report, import_uploads, save_upload_report,
)

app = FastAPI(title="Photo Codex")
app.mount("/static", StaticFiles(directory=BASE / "static"), name="static")
app.include_router(styles.router)
app.include_router(tools.router)
app.include_router(masks.router)

PRESETS_FILE = BASE / "presets.yaml"


def load_presets(path: Path = PRESETS_FILE) -> dict[str, str]:
    """Read `name: |\\n  multi-line prompt` pairs from presets.yaml (once, at startup)."""
    if not path.exists():
        print(f"[presets] {path.name} not found — no presets")
        return {}
    try:
        data = yaml.safe_load(path.read_text(encoding="utf-8")) or {}
    except yaml.YAMLError as exc:
        print(f"[presets] cannot parse {path.name}: {exc}")
        return {}
    if not isinstance(data, dict):
        print(f"[presets] {path.name} must be a mapping of name -> prompt")
        return {}
    presets = {str(k).strip(): str(v).strip() for k, v in data.items() if v is not None and str(v).strip()}
    print(f"[presets] loaded {len(presets)} from {path.name}")
    return presets


PRESETS = load_presets()
templates.env.globals["presets"] = PRESETS
templates.env.globals["adj_ranges"] = tools.ADJ_RANGES  # available in every template (photo + styles pages)


# ---------- manual Codex edits (background jobs, see jobs.py) ----------

def codex_edit_fn(prompt: str):
    def fn(job: Job, meta: dict, base: dict, out_name: str) -> tuple[str, dict]:
        try:
            chain = version_chain(meta, base["n"])
        except VersionHistoryError as exc:
            raise JobError("История версий повреждена — выберите другую ветку") from exc
        history = [version["prompt"].strip() for version in chain
                   if version.get("prompt") and version["prompt"].strip()]
        result = codex_runner.run_edit(DATA / meta["id"], base["file"], out_name, prompt,
                                       history=history, on_log=job.log.append)
        if result.ok and result.output and not is_valid_image(result.output):
            raise JobError("Codex produced a file that is not a valid image")
        if not result.ok:
            raise JobError(result.message)
        return result.message, {}
    return fn


# ---------- pages ----------

@app.get("/", response_class=HTMLResponse)
def index(request: Request):
    photos = list_photos()
    for m in photos:
        m["thumb"] = current_version(m)["file"]
        m["busy"] = photo_busy(m["id"])
    return templates.TemplateResponse(request, "index.html", {"photos": photos, "styles": styles.list_ready_styles()})


@app.post("/upload")
async def upload(files: list[UploadFile] = File(default=[])):
    results = import_uploads(files)
    if not results:
        raise HTTPException(400, "Не выбрано ни одного файла")
    report_id = save_upload_report(results)
    return RedirectResponse(f"/uploads/{report_id}", status_code=303)


@app.get("/p/{pid}", response_class=HTMLResponse)
def photo_page(request: Request, pid: str, view: int | None = None):
    meta = load_meta(pid)
    cur = current_version(meta)
    shown = next((v for v in meta["versions"] if v["n"] == view), cur)
    with Image.open(DATA / pid / shown["file"]) as im:
        shown_size = im.size
    return templates.TemplateResponse(request, "photo.html", {
        "shown_size": shown_size,
        "meta": meta, "cur": cur, "shown": shown, "original": meta["versions"][0],
        "job": JOBS.get(pid), "presets": PRESETS, "busy": photo_busy(pid),
        "styles": styles.list_ready_styles(),
    })


@app.get("/uploads/{report_id}", response_class=HTMLResponse)
def upload_report(request: Request, report_id: str):
    report = get_upload_report(report_id)
    return templates.TemplateResponse(request, "upload_result.html", {"report": report},
                                      status_code=200 if report else 404)


@app.post("/p/{pid}/edit", response_class=HTMLResponse)
def edit(request: Request, pid: str, prompt: str = Form(...)):
    photo_dir(pid)
    prompt = prompt.strip()
    if not prompt:
        raise HTTPException(400, "empty prompt")
    job = start_job(pid, prompt, codex_edit_fn(prompt))
    return templates.TemplateResponse(request, "_status.html", {"meta": load_meta(pid), "job": job})


@app.get("/p/{pid}/status", response_class=HTMLResponse)
def status(request: Request, pid: str):
    job = JOBS.get(pid)
    resp = templates.TemplateResponse(request, "_status.html", {"meta": load_meta(pid), "job": job})
    if job and job.status == "done":
        resp.headers["HX-Refresh"] = "true"  # reload the page to show the new version
        with LOCK:
            if JOBS.get(pid) is job:
                JOBS.pop(pid, None)
    return resp


@app.post("/p/{pid}/current/{n}")
def set_current(pid: str, n: int):
    lock = PHOTO_LOCKS[pid]
    if not lock.acquire(blocking=False):
        raise HTTPException(409, "Фото сейчас обрабатывается — подождите")
    try:
        meta = load_meta(pid)
        if not any(v["n"] == n for v in meta["versions"]):
            raise HTTPException(404)
        meta["current"] = n
        save_meta(meta)
    finally:
        lock.release()
    return RedirectResponse(f"/p/{pid}", status_code=303)


@app.post("/p/{pid}/delete")
def delete(pid: str):
    lock = PHOTO_LOCKS[pid]
    if not lock.acquire(blocking=False):
        raise HTTPException(409, "Фото сейчас обрабатывается — подождите")
    try:
        shutil.rmtree(photo_dir(pid))
        with LOCK:
            JOBS.pop(pid, None)
    finally:
        lock.release()
    return RedirectResponse("/", status_code=303)


@app.get("/img/{pid}/{name}")
def image(pid: str, name: str, download: bool = False):
    d = photo_dir(pid)
    path = (d / name).resolve()
    if path.parent != d.resolve() or not path.is_file() or path.suffix.lower() not in IMAGE_EXTS:
        raise HTTPException(404)
    headers = {"Cache-Control": "no-cache"}
    if download:
        stem = Path(load_meta(pid)["name"]).stem
        return FileResponse(path, filename=f"{stem}-{path.stem}{path.suffix}", headers=headers)
    return FileResponse(path, headers=headers)


@app.get("/favicon.ico")
def favicon():
    return Response(status_code=204)
