"""Run Codex CLI (signed in with a ChatGPT subscription) as a photo-editing agent.

No OpenAI API key is involved: we spawn `codex exec --json`, attach images,
and let the agent use its built-in image generation tool (or Pillow for precise
edits). Events are streamed back as JSONL and turned into human-readable log lines.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable

CODEX_BIN = shutil.which("codex") or "codex"
GENERATED_DIR = Path.home() / ".codex" / "generated_images"
TIMEOUT_SECONDS = 15 * 60
PYTHON = sys.executable  # venv python with Pillow + numpy

Log = Callable[[str], None] | None

EDIT_RULES = """Rules:
- Produce exactly ONE edited image and save it as `{out}` in the current directory.
- For semantic or creative edits (remove/add objects, change background, relight, retouch,
  change style) use your built-in image generation tool to edit the image,
  then copy the generated file to `{out}`.
- For precise deterministic edits (crop, rotate, flip, resize, brightness, contrast,
  exposure, saturation, white balance, sharpen, black-and-white, film look) prefer a small
  Python script with Pillow/numpy and keep the original resolution unless asked otherwise.
  Python with Pillow and numpy installed: `{python}`
- Do not modify or delete `{src}` or any other existing file.
- Finish with one short sentence, in the same language as the user request,
  describing what you changed."""

EDIT_TEMPLATE = """You are a photo editor working in the current directory.
The attached image is the file `{src}`.

User request:
{request}

""" + EDIT_RULES + "\n{history}"

STYLE_APPLY_TEMPLATE = """You are a photo editor working in the current directory.
You must apply a saved STYLE to a new photo so that a whole series looks consistent.

Attached images, in order:
1. `{src}` — the NEW photo to edit (its content and composition must be preserved).
{ref_lines}
Style description:
{brief}

Original edit requests that defined this style:
{steps}

Edit image 1 so it gets the same look/treatment as the reference result, adapted to its own content.
{feedback}""" + EDIT_RULES

JUDGE_TEMPLATE = """You are a strict photo-series QA reviewer. Do NOT create, modify or delete any files.

Attached images, in order:
1. SOURCE — a photo before editing.
2. RESULT — the same photo after an automatic style edit. This is what you are grading.
{ref_lines}
Target style:
{brief}

Grade the RESULT from 1 to 10:
- 9-10: same look as the reference result (colour, tone, contrast, mood, every requested element),
        source content and composition preserved, no artifacts;
- 6-8: clearly the same style with noticeable deviations;
- 1-5: wrong style, missing requested elements, broken content or heavy artifacts.

Reply with ONLY a JSON object, no markdown:
{{"score": <integer 1-10>, "reason": "<one or two sentences in Russian: what differs from the reference and what to fix>"}}"""

COMPILE_TEMPLATE = """You are a photo pipeline engineer working in the current directory.
A user defined a photo editing STYLE that must later be applied to many other photos consistently.

Edit requests that define the style (applied in this order):
{steps}
{ref_block}
Your job:
1. Decide whether the style can be reproduced DETERMINISTICALLY with code (color grading, tone curves,
   exposure, contrast, saturation, white balance, B/W, grain, vignette, crop to aspect ratio, resize,
   rotate, sharpen, blur…) or whether it needs GENERATIVE editing (adding/removing objects, changing
   backgrounds or content, painterly/AI restyling, relighting faces…).
2. If deterministic: write `style.py` in the current directory. Usage: `python style.py INPUT OUTPUT`.
   It must work on any photo (any size/orientation; use relative sizes, not hardcoded pixels),
   use only Pillow and numpy, preserve resolution unless the style is a crop/resize, handle RGBA input,
   and save OUTPUT as PNG. Test it with `{python} style.py {test_in} style_test.png` and make sure the
   result matches the reference result closely; iterate if it does not.
3. Write `style.json` in the current directory:
   {{"kind": "script" or "generative",
     "brief": "<2-4 sentences describing the target look precisely enough to reproduce it on other photos>",
     "summary": "<one short sentence in Russian for the UI>"}}
Do not modify reference images. Finish with the summary sentence."""


@dataclass
class CodexRun:
    thread_id: str | None
    last_message: str
    returncode: int | None
    started: float
    log: list[str] = field(default_factory=list)


@dataclass
class RunResult:
    ok: bool
    output: Path | None
    message: str
    thread_id: str | None = None
    log: list[str] = field(default_factory=list)


def _short(text: str, limit: int = 160) -> str:
    text = " ".join(text.split())
    return text if len(text) <= limit else text[: limit - 1] + "…"


def _describe(event: dict) -> str | None:
    """Turn a codex JSONL event into a log line (or None to skip)."""
    etype = event.get("type")
    item = event.get("item") or {}
    itype = item.get("type")
    if etype == "thread.started":
        return "Codex session started"
    if etype == "item.started" and itype == "command_execution":
        return f"⚙ {_short(item.get('command', ''))}"
    if etype == "item.completed":
        if itype == "agent_message":
            return f"💬 {item.get('text', '').strip()}"
        if itype == "reasoning":
            return f"🧠 {_short(item.get('text', ''))}"
        if itype == "command_execution":
            code = item.get("exit_code")
            return None if code == 0 else f"⚠ command exited with {code}"
        if itype and "image" in itype:
            return "🎨 image generated"
        if itype and itype not in ("todo_list",):
            return f"• {itype}"
    if etype == "turn.completed":
        usage = event.get("usage") or {}
        return f"✓ done ({usage.get('input_tokens', '?')} in / {usage.get('output_tokens', '?')} out tokens)"
    if etype in ("turn.failed", "error"):
        err = event.get("error") or event.get("message") or event
        return f"✖ {_short(err if isinstance(err, str) else json.dumps(err, ensure_ascii=False), 400)}"
    return None


def run_codex(workdir: Path, prompt: str, images: list[Path], on_log: Log = None, model: str | None = None,
              sandbox: str = "workspace-write") -> CodexRun:
    """Spawn `codex exec --json` in workdir with the prompt on stdin and images attached."""
    run = CodexRun(None, "", None, time.time())

    def emit(line: str) -> None:
        run.log.append(line)
        if on_log:
            on_log(line)

    cmd = [CODEX_BIN, "exec", "--json", "--skip-git-repo-check", "--ephemeral",
           "-s", sandbox, "-C", str(workdir)]
    if model:
        cmd += ["-m", model]
    # "-" = read the prompt from stdin (avoids Windows quoting issues); -i is greedy, so it goes last.
    cmd += ["-"]
    if images:
        cmd += ["-i", *[str(p) for p in images]]

    env = os.environ.copy()
    env.pop("OPENAI_API_KEY", None)  # make sure the ChatGPT subscription login is used

    try:
        proc = subprocess.Popen(
            cmd, cwd=workdir, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, encoding="utf-8", errors="replace", env=env,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
    except FileNotFoundError:
        emit("✖ codex CLI not found on PATH")
        run.returncode = -1
        return run

    timer = threading.Timer(TIMEOUT_SECONDS, proc.kill)
    timer.start()
    try:
        assert proc.stdin and proc.stdout
        proc.stdin.write(prompt)
        proc.stdin.close()
        emit("Sent request to Codex…")
        for raw in proc.stdout:
            raw = raw.strip()
            if not raw:
                continue
            try:
                event = json.loads(raw)
            except json.JSONDecodeError:
                if not raw.startswith("Reading"):
                    emit(_short(raw, 300))
                continue
            if event.get("type") == "thread.started":
                run.thread_id = event.get("thread_id")
            item = event.get("item") or {}
            if event.get("type") == "item.completed" and item.get("type") == "agent_message":
                run.last_message = item.get("text", "").strip()
            line = _describe(event)
            if line:
                emit(line)
        proc.wait()
    finally:
        timer.cancel()
    run.returncode = proc.returncode
    return run


def _fallback_generated(thread_id: str | None, since: float) -> Path | None:
    """If the agent forgot to copy the file, take the newest image it generated."""
    candidates: list[Path] = []
    if thread_id and (GENERATED_DIR / thread_id).is_dir():
        candidates = list((GENERATED_DIR / thread_id).iterdir())
    if not candidates and GENERATED_DIR.is_dir():
        candidates = [p for p in GENERATED_DIR.rglob("*") if p.is_file() and p.stat().st_mtime >= since]
    candidates = [p for p in candidates if p.suffix.lower() in (".png", ".jpg", ".jpeg", ".webp")]
    return max(candidates, key=lambda p: p.stat().st_mtime) if candidates else None


def _finish_edit(run: CodexRun, workdir: Path, out_name: str, on_log: Log) -> RunResult:
    out_path = workdir / out_name
    if not out_path.exists():
        fb = _fallback_generated(run.thread_id, run.started)
        if fb:
            if on_log:
                on_log(f"Agent did not save {out_name}; using generated file {fb.name}")
            shutil.copyfile(fb, out_path)
    if out_path.exists():
        return RunResult(True, out_path, run.last_message or "Done", run.thread_id, run.log)
    reason = f"codex exited with code {run.returncode}" if run.returncode else "no output image produced"
    return RunResult(False, None, run.last_message or reason, run.thread_id, run.log)


def run_edit(workdir: Path, src_name: str, out_name: str, request: str,
             history: list[str] | None = None, on_log: Log = None, model: str | None = None) -> RunResult:
    history_block = ""
    if history:
        history_block = "\nEarlier edits already applied to this photo (for context):\n" + "\n".join(
            f"- {h}" for h in history[-8:])
    prompt = EDIT_TEMPLATE.format(src=src_name, out=out_name, request=request.strip(),
                                  python=PYTHON, history=history_block)
    run = run_codex(workdir, prompt, [workdir / src_name], on_log, model)
    return _finish_edit(run, workdir, out_name, on_log)


def apply_style_generative(workdir: Path, src_name: str, out_name: str, brief: str, steps: list[str],
                           ref_before: Path | None, ref_after: Path | None, on_log: Log = None,
                           feedback: str | None = None) -> RunResult:
    images = [workdir / src_name]
    ref_lines = ""
    if ref_before and ref_after:
        images += [ref_before, ref_after]
        ref_lines = ("2. REFERENCE BEFORE — an example photo before the style was applied.\n"
                     "3. REFERENCE AFTER — the same example photo after the style: this is the target look.\n")
    feedback_block = ""
    if feedback:
        feedback_block = ("\nA previous attempt on this photo was REJECTED by the QA reviewer with this feedback — "
                          f"fix exactly these problems:\n{feedback}\n")
    prompt = STYLE_APPLY_TEMPLATE.format(
        src=src_name, out=out_name, ref_lines=ref_lines, brief=brief, feedback=feedback_block,
        steps="\n".join(f"{i}. {s}" for i, s in enumerate(steps, 1)), python=PYTHON)
    run = run_codex(workdir, prompt, images, on_log)
    return _finish_edit(run, workdir, out_name, on_log)


def judge_style(workdir: Path, src_name: str, result_name: str, brief: str,
                ref_before: Path | None, ref_after: Path | None, on_log: Log = None) -> tuple[int | None, str]:
    """Ask Codex (vision) to grade how well a result matches the style. Returns (score 1-10, reason)."""
    import re

    images = [workdir / src_name, workdir / result_name]
    ref_lines = ""
    if ref_before and ref_after:
        images += [ref_before, ref_after]
        ref_lines = ("3. REFERENCE BEFORE — an example photo before the style.\n"
                     "4. REFERENCE AFTER — the example after the style: the target look.\n")
    prompt = JUDGE_TEMPLATE.format(ref_lines=ref_lines, brief=brief)
    run = run_codex(workdir, prompt, images, on_log, sandbox="read-only")
    match = re.search(r"\{.*\}", run.last_message, re.DOTALL)
    if not match:
        return None, run.last_message or "судья не ответил"
    try:
        data = json.loads(match.group(0))
        score = int(data.get("score"))
        return max(1, min(10, score)), str(data.get("reason", "")).strip()
    except (ValueError, TypeError):
        return None, run.last_message


def compile_style(workdir: Path, steps: list[str], before: str | None, after: str | None,
                  test_in: str | None, on_log: Log = None) -> CodexRun:
    """Ask Codex to turn a style into style.py (deterministic) or a generative brief (style.json)."""
    images: list[Path] = []
    ref_block = ""
    if before and after:
        images = [workdir / before, workdir / after]
        ref_block = (f"\nReference pair (attached, in this order): `{before}` = photo BEFORE the style, "
                     f"`{after}` = the same photo AFTER all the edits above. This is the target look.\n")
    elif test_in:
        images = [workdir / test_in]
        ref_block = f"\nA sample photo `{test_in}` is attached; use it for testing.\n"
    prompt = COMPILE_TEMPLATE.format(
        steps="\n".join(f"{i}. {s}" for i, s in enumerate(steps, 1)),
        ref_block=ref_block, python=PYTHON, test_in=before or test_in or "sample.png")
    return run_codex(workdir, prompt, images, on_log)


def run_style_script(script: Path, src: Path, out: Path, timeout: int = 120) -> tuple[bool, str]:
    """Run a compiled deterministic style locally (no Codex involved)."""
    script, src, out = script.resolve(), src.resolve(), out.resolve()
    try:
        proc = subprocess.run(
            [PYTHON, "-I", str(script), str(src), str(out)], cwd=script.parent,
            capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
    except subprocess.TimeoutExpired:
        return False, "style.py timed out"
    if proc.returncode != 0 or not out.exists():
        return False, _short((proc.stderr or proc.stdout or f"exit {proc.returncode}"), 400)
    return True, "Стиль применён скриптом"
