"""Background per-photo jobs (Codex edits, inpainting, background removal) shown in the photo page status box."""

from __future__ import annotations

import threading
import time
from dataclasses import dataclass, field
from typing import Callable

from core import PHOTO_LOCKS, add_version, current_version, load_meta, next_version_n


@dataclass
class Job:
    prompt: str
    title: str = "Codex работает…"
    started: float = field(default_factory=time.time)
    status: str = "running"  # running | done | error
    log: list[str] = field(default_factory=list)
    message: str = ""


# fn(job, meta, base_version, out_name) -> (reply, extra-dict for the version); raise to fail.
JobFn = Callable[[Job, dict, dict, str], tuple[str, dict]]

JOBS: dict[str, Job] = {}
LOCK = threading.Lock()


def _run(pid: str, job: Job, fn: JobFn, base_n: int | None) -> None:
    with PHOTO_LOCKS[pid]:
        try:
            meta = load_meta(pid)
            base = current_version(meta) if base_n is None else next(v for v in meta["versions"] if v["n"] == base_n)
            n = next_version_n(meta)
            out_name = f"v{n}.png"
            reply, extra = fn(job, meta, base, out_name)
            add_version(pid, n, out_name, base["n"], job.prompt, reply, round(time.time() - job.started), **extra)
            job.status, job.message = "done", reply
        except Exception as exc:  # noqa: BLE001 - surface anything to the UI
            job.status, job.message = "error", str(exc) if isinstance(exc, JobError) else f"{type(exc).__name__}: {exc}"
            job.log.append(f"✖ {job.message}")


class JobError(Exception):
    """Expected failure with a user-facing message."""


def start_job(pid: str, prompt: str, fn: JobFn, title: str = "Codex работает…", base_n: int | None = None) -> Job:
    """Start fn in a thread unless the photo is busy; returns the running (or an error) job."""
    with LOCK:
        job = JOBS.get(pid)
        if job and job.status == "running":
            return job
        job = Job(prompt, title)
        if PHOTO_LOCKS[pid].locked():
            job.status, job.message = "error", "Фото сейчас обрабатывается пакетом — подождите"
            return job
        JOBS[pid] = job
        threading.Thread(target=_run, args=(pid, job, fn, base_n), daemon=True).start()
        return job


def photo_busy(pid: str) -> bool:
    job = JOBS.get(pid)
    return bool(job and job.status == "running") or PHOTO_LOCKS[pid].locked()
