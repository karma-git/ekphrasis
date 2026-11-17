"""Render every shared template in Jinja2, without importing the application.

Run with .venv/bin/python -I rust/tests/fixtures/make_html.py.
--emit-json emits the artifacts instead of writing them.
"""
import ast
import copy
import json
import sys
from pathlib import Path
from types import SimpleNamespace

from jinja2 import Environment, FileSystemLoader, select_autoescape

REPO = Path(__file__).resolve().parents[3]
FIXTURES = Path(__file__).resolve().parent


def artifacts():
    root = FIXTURES / "root"
    photos = [json.loads(p.read_text()) for p in sorted((root / "data").glob("*/meta.json"))]
    for photo in photos:
        photo["thumb"] = next(v["file"] for v in photo["versions"] if v["n"] == photo["current"])
        photo["busy"] = False
    meta = next(p for p in photos if p["id"] == "a1b2c3d4e5f6")
    style = json.loads((root / "styles/5c4b3a2f1e0d/style.meta.json").read_text())
    ranges = next(ast.literal_eval(node.value) for node in ast.parse((REPO / "tools.py").read_text()).body
                  if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) and node.target.id == "ADJ_RANGES")
    job = dict(status="running", title="Правка", message="", prompt="Тёплый цвет", log=["Работаю", "Готово"])
    items = [dict(pid=meta["id"], name=meta["name"], status=status, base_file="v0.jpg", n=4,
                  seconds=2, score=8 if status == "done" else None, attempts=[], message="Ошибка",
                  phase="Правка", log=["Ждём"])
             for status in ["done", "running", "queued", "error"]]
    items[0]["attempts"] = [dict(file="v4_a1.png", score=6, reason="Цвет", color_dist=[8.1, 4.2]),
                             dict(file="v4_a2.png", score=8, reason="Готово", color_dist=None)]
    batch = dict(id="batch123", style_id=style["id"], style_name=style["name"], items=items,
                 done=False, from_original=True, created=1763200000)
    common = dict(photos=photos, styles=[style], meta=meta, cur=meta["versions"][-1],
                  shown=meta["versions"][-1], original=meta["versions"][0], shown_size=[64, 48],
                  busy=False, job=job, style=style, script="print('style')", has_lut=True, has_test=True,
                  settings=style["settings"], log=style["compile_log"], batch=batch, batches=[batch],
                  report=dict(batch_id="batch123", results=[dict(name="лес.jpg", status="uploaded", photo_id=meta["id"]),
                                                            dict(name="bad.png", status="invalid", photo_id=None)]),
                  presets={"Теплее": "Сделай тёплый цвет", "Ч/Б": "Сделай чёрно-белым"},
                  adj_ranges=ranges, css_v=1234567890)
    cases = [dict(name=p.stem, template=p.name, context={}) for p in sorted((REPO / "templates").glob("*.html"))]
    cases += [dict(name="index_empty", template="index.html", context=dict(photos=[], styles=[])),
              dict(name="status_done", template="_status.html", context=dict(job={**job, "status": "done"})),
              dict(name="status_error", template="_status.html", context=dict(job={**job, "status": "error", "message": "Ошибка"})),
              dict(name="status_empty", template="_status.html", context=dict(job=None)),
              dict(name="upload_expired", template="upload_result.html", context=dict(report=None)),
              dict(name="style_compiling", template="_style_status.html", context=dict(style={**style,"status":"compiling"})),
              dict(name="style_error", template="_style_status.html", context=dict(style={**style,"status":"error","error":"Ошибка"})),
              dict(name="photo_busy", template="photo.html", context=dict(busy=True, shown=meta["versions"][1])),
              dict(name="batch_empty", template="_batch_items.html", context=dict(batch={**batch,"items":[],"done":True}))]
    env = Environment(loader=FileSystemLoader(REPO / "templates"), autoescape=select_autoescape(["html"]))
    result = {"cases.json": json.dumps(dict(common=common, cases=cases), ensure_ascii=False, indent=2) + "\n"}
    for case in cases:
        context = {**copy.deepcopy(common), **copy.deepcopy(case["context"])}
        # The app passes dataclass objects, whose .items is a field, not dict.items().
        context["batch"] = SimpleNamespace(**context["batch"])
        context["batches"] = [SimpleNamespace(**b) for b in context["batches"]]
        result[case["name"] + ".html"] = env.get_template(case["template"]).render(**context)
    return result


if __name__ == "__main__":
    result = artifacts()
    if "--emit-json" in sys.argv:
        print(json.dumps(result, ensure_ascii=False))
    else:
        out = FIXTURES / "html"
        out.mkdir(exist_ok=True)
        for name, body in result.items():
            (out / name).write_text(body, encoding="utf-8")
