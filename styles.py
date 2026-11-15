"""Styles (reusable edit pipelines) and batches that apply a style to many photos.

A style is created from a photo's edit chain (v0 -> current) or from a text prompt.
Codex "compiles" it once:
  * kind=script     -> Codex writes style.py; every photo is then processed locally,
                       deterministically, in seconds, without calling Codex again;
  * kind=generative -> each photo goes through Codex with the reference before/after
                       pair and a style brief, so the series stays consistent.
"""

from __future__ import annotations

import shutil
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field

from fastapi import APIRouter, Form, HTTPException, Request, UploadFile
from fastapi.responses import FileResponse, HTMLResponse, RedirectResponse
from PIL import Image, ImageDraw

import codex_runner
import color
from core import (
    DATA, IMAGE_EXTS, PHOTO_LOCKS, STYLES, add_version, current_version, import_upload, is_valid_image,
    list_photos, list_styles, load_meta, load_style, new_id, next_version_n, photo_dir, read_json,
    save_style, style_dir, templates,
    VersionHistoryError, version_chain,
    import_uploads, save_upload_report,
)

router = APIRouter()

MAX_PARALLEL = 2  # parallel Codex runs; keep low to stay within subscription rate limits
EXECUTOR = ThreadPoolExecutor(max_workers=MAX_PARALLEL, thread_name_prefix="batch")
COMPILE_LOGS: dict[str, list[str]] = {}


def list_ready_styles() -> list[dict]:
    return [s for s in list_styles() if s["status"] == "ready"]


# ---------- compile ----------

def _make_sample(path) -> None:
    """Synthetic test photo for styles created from text only."""
    im = Image.new("RGB", (1200, 800))
    d = ImageDraw.Draw(im)
    for y in range(800):
        d.line([(0, y), (1200, y)], fill=(120 + y // 8, 160 - y // 10, 210 - y // 5))
    d.ellipse((800, 120, 980, 300), fill=(250, 220, 150))
    d.rectangle((0, 560, 1200, 800), fill=(70, 110, 60))
    d.rectangle((200, 380, 420, 600), fill=(180, 80, 60))
    im.save(path)


def compile_worker(sid: str) -> None:
    style = load_style(sid)
    d = STYLES / sid
    log = COMPILE_LOGS.setdefault(sid, [])
    for f in ("style.py", "style.json", "style_test.png", "style.cube"):
        (d / f).unlink(missing_ok=True)
    try:
        run = codex_runner.compile_style(d, style["steps"], style.get("ref_before"), style.get("ref_after"),
                                         style.get("sample"), on_log=log.append)
        spec = {}
        if (d / "style.json").exists():
            try:
                spec = read_json(d / "style.json")
            except ValueError:
                log.append("⚠ style.json is not valid JSON")
        kind = spec.get("kind") if spec.get("kind") in ("script", "generative") else "generative"
        brief = spec.get("brief") or "\n".join(style["steps"])
        summary = spec.get("summary") or run.last_message or ""

        if kind == "script":
            test_src = d / (style.get("ref_before") or style.get("sample"))
            ok, msg = codex_runner.run_style_script(d / "style.py", test_src, d / "style_test.png")
            if ok and is_valid_image(d / "style_test.png"):
                log.append("✓ style.py проверен локально")
            else:
                log.append(f"⚠ style.py не прошёл проверку ({msg}) — переключаюсь на генеративный режим")
                kind = "generative"

        lut = None
        if kind == "script":
            lut = color.bake_lut(d, style["name"], codex_runner.run_style_script,
                                 d / (style.get("ref_before") or style.get("sample")))
            if lut.get("ok"):
                log.append(f"✓ LUT {lut['size']}³ запечён (отличие от скрипта ≈ {lut.get('mae', '?')}/255)")
            else:
                log.append(f"• LUT не построен: {lut.get('error')}")

        style = load_style(sid)
        style.update(status="ready", kind=kind, brief=brief, summary=summary, lut=lut,
                     compiled=time.time(), compile_log=log[-60:], error=None)
        save_style(style)
    except Exception as exc:  # noqa: BLE001
        log.append(f"✖ {type(exc).__name__}: {exc}")
        style = load_style(sid)
        style.update(status="error", error=str(exc), compile_log=log[-60:])
        save_style(style)
    finally:
        COMPILE_LOGS.pop(sid, None)


def start_compile(sid: str) -> None:
    style = load_style(sid)
    style["status"] = "compiling"
    save_style(style)
    COMPILE_LOGS[sid] = []
    threading.Thread(target=compile_worker, args=(sid,), daemon=True).start()


def edit_chain(meta: dict) -> list[dict]:
    """Versions from v0 to the current one, following parent links."""
    return version_chain(meta, meta["current"])


# ---------- batches (in-memory) ----------

@dataclass
class BatchItem:
    pid: str
    name: str
    base_file: str = ""
    status: str = "queued"  # queued | running | done | error
    n: int | None = None
    message: str = ""
    seconds: int | None = None
    log: list[str] = field(default_factory=list)
    score: int | None = None
    attempts: list[dict] = field(default_factory=list)
    phase: str = ""


@dataclass
class Batch:
    id: str
    style_id: str
    style_name: str
    from_original: bool
    items: list[BatchItem]
    created: float = field(default_factory=time.time)

    @property
    def done(self) -> bool:
        return all(i.status in ("done", "error") for i in self.items)


BATCHES: dict[str, Batch] = {}


DEFAULT_SETTINGS = {
    "harmonize": True,          # pull colour/tone of generative results towards the reference
    "harmonize_strength": 0.6,  # 0 = off, 1 = match reference Lab mean/std fully
    "qa": True,                 # let a Codex reviewer grade each generative result
    "qa_threshold": 7,          # accept results scoring >= threshold (1-10)
    "qa_attempts": 2,           # max generation attempts per photo
}


def style_settings(style: dict) -> dict:
    return {**DEFAULT_SETTINGS, **(style.get("settings") or {})}


def _generative_with_qa(style: dict, sdir, pdir, base_file: str, n: int, item: BatchItem) -> tuple[bool, str, str | None]:
    """Generate -> harmonise -> grade, retrying with reviewer feedback. Returns (ok, message, best file)."""
    cfg = style_settings(style)
    ref_before = sdir / style["ref_before"] if style.get("ref_before") else None
    ref_after = sdir / style["ref_after"] if style.get("ref_after") else None
    attempts_max = max(1, int(cfg["qa_attempts"])) if cfg["qa"] else 1
    feedback, last_error = None, ""

    for a in range(1, attempts_max + 1):
        name = f"v{n}_a{a}.png"
        item.phase = f"генерация {a}/{attempts_max}"
        res = codex_runner.apply_style_generative(pdir, base_file, name, style["brief"], style["steps"],
                                                  ref_before, ref_after, on_log=item.log.append, feedback=feedback)
        if not res.ok or not is_valid_image(pdir / name):
            last_error = res.message or "нет результата"
            item.log.append(f"✖ попытка {a}: {last_error}")
            continue
        attempt = {"file": name, "reply": res.message, "score": None, "reason": ""}

        if cfg["harmonize"] and ref_after and cfg["harmonize_strength"] > 0:
            item.phase = "гармонизация цвета"
            d0, d1 = color.harmonize(pdir / name, ref_after, cfg["harmonize_strength"])
            attempt["color_dist"] = [d0, d1]
            item.log.append(f"🎚 цвет подтянут к эталону: расстояние {d0} → {d1}")

        if cfg["qa"]:
            item.phase = f"проверка {a}/{attempts_max}"
            score, reason = codex_runner.judge_style(pdir, base_file, name, style["brief"], ref_before, ref_after,
                                                     on_log=None)
            attempt["score"], attempt["reason"] = score, reason
            item.log.append(f"🧐 оценка {score if score is not None else '?'}/10: {reason}")
        item.attempts.append(attempt)
        if not cfg["qa"] or (attempt["score"] or 0) >= cfg["qa_threshold"]:
            break
        feedback = attempt["reason"]

    if not item.attempts:
        return False, last_error, None
    best = max(item.attempts, key=lambda x: x["score"] or 0)
    item.score = best["score"]
    msg = best["reply"]
    if best["score"] is not None:
        msg += f" · QA {best['score']}/10"
        if best["score"] < cfg["qa_threshold"]:
            msg += f" (ниже порога {cfg['qa_threshold']}, взят лучший из {len(item.attempts)})"
    return True, msg, best["file"]


def apply_item(batch: Batch, item: BatchItem) -> None:
    style = load_style(batch.style_id)
    sdir = STYLES / batch.style_id
    with PHOTO_LOCKS[item.pid]:
        item.status = "running"
        started = time.time()
        try:
            pdir = DATA / item.pid
            meta = load_meta(item.pid)
            base = meta["versions"][0] if batch.from_original else current_version(meta)
            item.base_file = base["file"]
            n = next_version_n(meta)
            out_name = f"v{n}.png"
            out = pdir / out_name
            src = pdir / base["file"]
            extra: dict = {"style": batch.style_id, "mode": style["kind"]}
            if style["kind"] == "script":
                ok, msg = codex_runner.run_style_script(sdir / "style.py", src, out)
            elif style["kind"] == "lut":
                ok, msg = color.apply_lut(sdir / "style.cube", src, out)
            else:
                ok, msg, best = _generative_with_qa(style, sdir, pdir, base["file"], n, item)
                if ok and best:
                    shutil.copyfile(pdir / best, out)
                    extra["attempts"] = item.attempts
                    extra["score"] = item.score
            if ok and not is_valid_image(out):
                ok, msg = False, "результат не является изображением"
            item.seconds = round(time.time() - started)
            item.phase = ""
            if ok:
                add_version(item.pid, n, out_name, base["n"], f"Стиль «{style['name']}»", msg, item.seconds, **extra)
                item.status, item.n, item.message = "done", n, msg
            else:
                item.status, item.message = "error", msg
        except Exception as exc:  # noqa: BLE001
            item.status, item.message = "error", f"{type(exc).__name__}: {exc}"


def start_batch(style: dict, pids: list[str], from_original: bool) -> Batch:
    items = []
    for pid in dict.fromkeys(pids):  # dedupe, keep order
        try:
            items.append(BatchItem(pid, load_meta(pid)["name"]))
        except HTTPException:
            continue
    batch = Batch(new_id(), style["id"], style["name"], from_original, items)
    BATCHES[batch.id] = batch
    for item in items:
        EXECUTOR.submit(apply_item, batch, item)
    return batch


# ---------- routes: styles ----------

@router.get("/styles", response_class=HTMLResponse)
def styles_page(request: Request):
    return templates.TemplateResponse(request, "styles.html", {
        "styles": list_styles(),
        "batches": sorted(BATCHES.values(), key=lambda b: b.created, reverse=True)[:10],
    })


@router.post("/styles/from-photo/{pid}")
def style_from_photo(pid: str, name: str = Form(...)):
    meta = load_meta(pid)
    try:
        chain = edit_chain(meta)
    except VersionHistoryError as exc:
        raise HTTPException(400, "История версий повреждена — выберите другую ветку") from exc
    steps = [v["prompt"] for v in chain if v.get("prompt")]
    if not steps:
        raise HTTPException(400, "У фото нет правок — сначала отредактируйте его")
    sid = new_id()
    d = STYLES / sid
    d.mkdir()
    before_ext = chain[0]["file"].rsplit(".", 1)[-1]
    shutil.copyfile(DATA / pid / chain[0]["file"], d / f"ref_before.{before_ext}")
    shutil.copyfile(DATA / pid / chain[-1]["file"], d / "ref_after.png")
    save_style({
        "id": sid, "name": name.strip() or f"Стиль {sid[:4]}", "created": time.time(), "steps": steps,
        "source": {"photo": pid, "photo_name": meta["name"], "version": chain[-1]["n"]},
        "ref_before": f"ref_before.{before_ext}", "ref_after": "ref_after.png", "sample": None,
        "status": "compiling", "kind": None, "brief": "", "summary": "",
    })
    start_compile(sid)
    return RedirectResponse(f"/styles/{sid}", status_code=303)


@router.post("/styles/new")
def style_from_text(name: str = Form(...), prompt: str = Form(...)):
    steps = [s.strip() for s in prompt.split("\n") if s.strip()]
    if not steps:
        raise HTTPException(400, "empty prompt")
    sid = new_id()
    d = STYLES / sid
    d.mkdir()
    _make_sample(d / "sample.png")
    save_style({
        "id": sid, "name": name.strip() or f"Стиль {sid[:4]}", "created": time.time(), "steps": steps,
        "source": None, "ref_before": None, "ref_after": None, "sample": "sample.png",
        "status": "compiling", "kind": None, "brief": "", "summary": "",
    })
    start_compile(sid)
    return RedirectResponse(f"/styles/{sid}", status_code=303)


@router.get("/styles/{sid}", response_class=HTMLResponse)
def style_page(request: Request, sid: str):
    style = load_style(sid)
    script = (STYLES / sid / "style.py")
    photos = list_photos()
    for m in photos:
        m["thumb"] = current_version(m)["file"]
    return templates.TemplateResponse(request, "style.html", {
        "style": style, "script": script.read_text(encoding="utf-8") if script.exists() else None,
        "log": COMPILE_LOGS.get(sid) or style.get("compile_log") or [],
        "photos": photos, "has_test": (STYLES / sid / "style_test.png").exists(),
        "has_lut": (STYLES / sid / "style.cube").exists(), "settings": style_settings(style),
    })


@router.get("/styles/{sid}/status", response_class=HTMLResponse)
def style_status(request: Request, sid: str):
    style = load_style(sid)
    resp = templates.TemplateResponse(request, "_style_status.html", {
        "style": style, "log": COMPILE_LOGS.get(sid) or style.get("compile_log") or []})
    if style["status"] != "compiling":
        resp.headers["HX-Refresh"] = "true"
    return resp


@router.post("/styles/{sid}/recompile")
def style_recompile(sid: str):
    if load_style(sid)["status"] != "compiling":
        start_compile(sid)
    return RedirectResponse(f"/styles/{sid}", status_code=303)


@router.post("/styles/{sid}/kind")
def style_set_kind(sid: str, kind: str = Form(...)):
    style = load_style(sid)
    required = {"script": "style.py", "lut": "style.cube", "generative": None}
    if kind not in required or (required[kind] and not (STYLES / sid / required[kind]).exists()):
        raise HTTPException(400)
    style["kind"] = kind
    save_style(style)
    return RedirectResponse(f"/styles/{sid}", status_code=303)


@router.post("/styles/{sid}/settings")
def style_update_settings(sid: str, harmonize: str | None = Form(None), harmonize_strength: float = Form(0.6),
                          qa: str | None = Form(None), qa_threshold: int = Form(7), qa_attempts: int = Form(2)):
    style = load_style(sid)
    style["settings"] = {
        "harmonize": harmonize == "1",
        "harmonize_strength": round(min(1.0, max(0.0, harmonize_strength)), 2),
        "qa": qa == "1",
        "qa_threshold": min(10, max(1, qa_threshold)),
        "qa_attempts": min(4, max(1, qa_attempts)),
    }
    save_style(style)
    return RedirectResponse(f"/styles/{sid}", status_code=303)


@router.post("/styles/{sid}/bake-lut")
def style_bake_lut(sid: str):
    style = load_style(sid)
    d = style_dir(sid)
    if not (d / "style.py").exists():
        raise HTTPException(400, "LUT строится из style.py — у стиля нет скрипта")
    style["lut"] = color.bake_lut(d, style["name"], codex_runner.run_style_script,
                                  d / (style.get("ref_before") or style.get("sample")))
    save_style(style)
    return RedirectResponse(f"/styles/{sid}", status_code=303)


@router.get("/styles/{sid}/lut")
def style_lut_download(sid: str):
    path = style_dir(sid) / "style.cube"
    if not path.exists():
        raise HTTPException(404)
    safe = "".join(ch for ch in load_style(sid)["name"] if ch.isalnum() or ch in " -_").strip() or sid
    return FileResponse(path, filename=f"{safe}.cube", media_type="text/plain")


@router.post("/styles/{sid}/delete")
def style_delete(sid: str):
    shutil.rmtree(style_dir(sid))
    return RedirectResponse("/styles", status_code=303)


@router.get("/styles/{sid}/img/{name}")
def style_image(sid: str, name: str):
    d = style_dir(sid)
    path = (d / name).resolve()
    if path.parent != d.resolve() or not path.is_file() or path.suffix.lower() not in IMAGE_EXTS:
        raise HTTPException(404)
    return FileResponse(path, headers={"Cache-Control": "no-cache"})


# ---------- routes: apply / batches ----------

@router.post("/apply")
async def apply(request: Request):
    form = await request.form()
    style = load_style(str(form.get("style_id", "")))
    if style["status"] != "ready":
        raise HTTPException(400, "Стиль ещё не готов")
    pids = [str(p) for p in form.getlist("photo_ids")]
    results = import_uploads(form.getlist("files"))
    pids.extend(item["photo_id"] for item in results if item["status"] == "uploaded")
    if not pids:
        if results:
            report_id = save_upload_report(results)
            return RedirectResponse(f"/uploads/{report_id}", status_code=303)
        raise HTTPException(400, "Не выбрано ни одного фото")
    batch = start_batch(style, pids, from_original=form.get("from_original") == "1")
    if results:
        report_id = save_upload_report(results, batch.id)
        return RedirectResponse(f"/uploads/{report_id}", status_code=303)
    return RedirectResponse(f"/batches/{batch.id}", status_code=303)


def _batch(bid: str) -> Batch:
    batch = BATCHES.get(bid)
    if not batch:
        raise HTTPException(404, "Пакет не найден (сервер перезапускался?)")
    return batch


@router.get("/batches/{bid}", response_class=HTMLResponse)
def batch_page(request: Request, bid: str):
    batch = _batch(bid)
    return templates.TemplateResponse(request, "batch.html", {"batch": batch, "style": load_style(batch.style_id)})


@router.get("/batches/{bid}/items", response_class=HTMLResponse)
def batch_items(request: Request, bid: str):
    return templates.TemplateResponse(request, "_batch_items.html", {"batch": _batch(bid)})
