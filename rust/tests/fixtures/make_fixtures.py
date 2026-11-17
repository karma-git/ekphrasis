"""Build rust/tests/fixtures/root: a small project root written the way the Python app writes it.

Run once from the repo root: .venv/bin/python -I rust/tests/fixtures/make_fixtures.py
Re-running gives identical files (fixed ids, timestamps and pixels).
"""

import json
import shutil
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent / "root"


def write_json(path: Path, data: dict) -> None:
    # same call as core.write_json
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")


def image(path: Path, w: int, h: int, seed: int, alpha: bool = False) -> None:
    im = Image.new("RGBA" if alpha else "RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            r, g, b = (x * 7 + seed) % 256, (y * 11 + seed * 3) % 256, ((x + y) * 5 + seed * 7) % 256
            px[x, y] = (r, g, b, (x * 4) % 256) if alpha else (r, g, b)
    if path.suffix == ".jpg":
        im.save(path, quality=95)
    else:
        im.save(path)


def version(n, file, parent, prompt, reply, created, **extra):
    v = {"n": n, "file": file, "parent": parent, "prompt": prompt, "reply": reply, "created": created}
    if n:
        v["seconds"] = extra.pop("seconds", 3)
    v.update(extra)
    return v


def main() -> None:
    if ROOT.exists():
        shutil.rmtree(ROOT)
    (ROOT / "data").mkdir(parents=True)
    (ROOT / "styles").mkdir()

    # 1. branches: v0 -> v1 -> v3, v0 -> v2; current is v3
    pid = "a1b2c3d4e5f6"
    d = ROOT / "data" / pid
    d.mkdir()
    image(d / "v0.jpg", 64, 48, 1)
    for n in (1, 2, 3):
        image(d / f"v{n}.png", 64, 48, 10 + n)
    write_json(d / "meta.json", {
        "id": pid, "name": "лес.jpg", "created": 1763200000.5, "size": [64, 48], "current": 3,
        "versions": [
            version(0, "v0.jpg", None, None, "Оригинал", 1763200000.5),
            version(1, "v1.png", 0, "сделай теплее", "Сделал теплее.", 1763200100.25),
            version(2, "v2.png", 0, "убери людей", "Убрал людей.", 1763200200.0),
            version(3, "v3.png", 1, "добавь зерно", "Добавил зерно.", 1763200300.75),
        ],
    })

    # 2. manual edit with ops, PNG original with alpha
    pid = "0f1e2d3c4b5a"
    d = ROOT / "data" / pid
    d.mkdir()
    image(d / "v0.png", 40, 60, 2, alpha=True)
    image(d / "v1.png", 30, 30, 3, alpha=True)
    ops = {"rotate": 90.0, "flip_h": True, "flip_v": False, "crop": {"x": 0.1, "y": 0.0, "w": 0.5, "h": 0.5},
           "max_side": None, "adj": {"exposure": 0.3, "contrast": 10.0}}
    write_json(d / "meta.json", {
        "id": pid, "name": "logo.png", "created": 1763200400.0, "size": [40, 60], "current": 1,
        "versions": [
            version(0, "v0.png", None, None, "Оригинал", 1763200400.0),
            version(1, "v1.png", 0, "отражение по горизонтали, поворот +90°, кроп 50%×50% кадра",
                    "Готово локально, без Codex", 1763200410.0, seconds=0, mode="tools", ops=ops),
        ],
    })

    # 3. generative style result with QA attempts
    pid = "9a8b7c6d5e4f"
    d = ROOT / "data" / pid
    d.mkdir()
    image(d / "v0.jpg", 48, 64, 4)
    image(d / "v1_a1.png", 48, 64, 5)
    image(d / "v1.png", 48, 64, 5)
    attempts = [{"file": "v1_a1.png", "reply": "Готово.", "score": 8, "reason": "Похоже на эталон.",
                 "color_dist": [11.5, 4.7]}]
    write_json(d / "meta.json", {
        "id": pid, "name": "портрет.jpg", "created": 1763200500.0, "size": [48, 64], "current": 1,
        "versions": [
            version(0, "v0.jpg", None, None, "Оригинал", 1763200500.0),
            version(1, "v1.png", 0, "Стиль «Плёнка»", "Готово. · QA 8/10", 1763200600.0, seconds=95,
                    style="5c4b3a2f1e0d", mode="generative", attempts=attempts, score=8),
        ],
    })

    # style made from photo 1
    sid = "5c4b3a2f1e0d"
    s = ROOT / "styles" / sid
    s.mkdir()
    shutil.copyfile(ROOT / "data" / "a1b2c3d4e5f6" / "v0.jpg", s / "ref_before.jpg")
    shutil.copyfile(ROOT / "data" / "a1b2c3d4e5f6" / "v3.png", s / "ref_after.png")
    write_json(s / "style.json", {"kind": "generative", "brief": "Тёплая плёнка с зерном.",
                                  "summary": "Тёплая плёнка"})
    write_json(s / "style.meta.json", {
        "id": sid, "name": "Плёнка", "created": 1763200450.0, "steps": ["сделай теплее", "добавь зерно"],
        "source": {"photo": "a1b2c3d4e5f6", "photo_name": "лес.jpg", "version": 3},
        "ref_before": "ref_before.jpg", "ref_after": "ref_after.png", "sample": None,
        "status": "ready", "kind": "generative", "brief": "Тёплая плёнка с зерном.", "summary": "Тёплая плёнка",
        "lut": None, "compiled": 1763200460.0, "compile_log": ["Codex анализирует стиль…", "✓ готово"],
        "error": None,
        "settings": {"harmonize": True, "harmonize_strength": 0.6, "qa": True, "qa_threshold": 7, "qa_attempts": 2},
    })

    (ROOT / "presets.yaml").write_text(
        "Тёплая плёнка: |\n  Сделай в стиле тёплой цветной плёнки:\n  - тёплый баланс белого;\n"
        "Ч/Б: Сделай чёрно-белым\n", encoding="utf-8")


if __name__ == "__main__":
    main()
