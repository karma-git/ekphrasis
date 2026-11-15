import io
import os
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

scratch = os.environ.get("KIROCREW_SCRATCH")
if not scratch:
    raise RuntimeError("KIROCREW_SCRATCH is required; refusing to use real data")
Path(scratch).mkdir(parents=True, exist_ok=True)
project = Path(__file__).resolve().parents[1]
original_mkdir = Path.mkdir


def isolated_mkdir(path, *args, **kwargs):
    if path not in (project / "data", project / "styles"):
        return original_mkdir(path, *args, **kwargs)


with patch.object(Path, "mkdir", isolated_mkdir):
    import core
import app
import jobs
import masks
import styles
import tools
from PIL import Image
from starlette.requests import Request
from starlette.datastructures import UploadFile


def request():
    return Request({"type": "http", "method": "GET", "path": "/", "headers": []})


def upload(name="photo.png", content=None):
    if content is None:
        stream = io.BytesIO()
        Image.new("RGB", (16, 12), "red").save(stream, "PNG")
        content = stream.getvalue()
    return UploadFile(filename=name, file=io.BytesIO(content))


class PhotoTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(dir=scratch)
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.data = self.root / "data"
        self.style_data = self.root / "styles"
        self.data.mkdir()
        self.style_data.mkdir()
        for module in (core, app, styles, tools, masks):
            for attribute, value in (("DATA", self.data), ("STYLES", self.style_data)):
                if hasattr(module, attribute):
                    self.enterContext(patch.object(module, attribute, value))
        self.enterContext(patch.object(masks, "MODELS_DIR", self.root / "models"))
        for target in ("subprocess.Popen", "subprocess.run", "urllib.request.urlopen",
                       "socket.create_connection", "masks.ensure_model", "masks.session"):
            self.enterContext(patch(target, side_effect=AssertionError("External call forbidden")))
        for name in ("run_edit", "compile_style", "run_style_script", "judge_style"):
            if hasattr(app.codex_runner, name):
                self.enterContext(patch.object(app.codex_runner, name,
                                              side_effect=AssertionError("Codex forbidden")))
        jobs.JOBS.clear()
        core.PHOTO_LOCKS.clear()
        styles.BATCHES.clear()
        styles.COMPILE_LOGS.clear()
        if hasattr(core, "UPLOAD_REPORTS"):
            core.UPLOAD_REPORTS.clear()
        self.threads = []
        original_start = threading.Thread.start

        def track_start(thread):
            original_start(thread)
            self.threads.append(thread)

        self.enterContext(patch.object(threading.Thread, "start", track_start))
        self.addCleanup(self.finish_threads)

    def finish_threads(self):
        for thread in self.threads:
            thread.join(3)
            self.assertFalse(thread.is_alive(), "Test left a running thread")
        jobs.JOBS.clear()
        styles.BATCHES.clear()
        core.PHOTO_LOCKS.clear()

    def photo(self):
        incoming = upload()
        return core.import_upload(incoming.file, incoming.filename)

    def style(self):
        sid = "teststyle"
        (self.style_data / sid).mkdir()
        core.save_style({"id": sid, "name": "Test", "status": "ready", "kind": "script",
                         "created": 1, "steps": ["Test"]})
        return sid
