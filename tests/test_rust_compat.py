"""Python reads photo/style data produced by the Rust CLI, without real Codex."""
import json
import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

from support import PhotoTest, core, styles, Image, project

# PhotoTest blocks subprocess globally. Only this test's explicit Rust CLI
# calls use these saved functions; all Python app external calls stay blocked.
_run = subprocess.run
_popen = subprocess.Popen
BINARY = project / "rust" / "target" / "debug" / "photo-codex"


@unittest.skipUnless(BINARY.is_file(), "build rust/target/debug/photo-codex first")
class RustCompatibilityTest(PhotoTest):
    def test_import_manual_codex_style_and_python_round_trip(self):
        source = self.root / "source.png"
        Image.new("RGB", (24, 16), (60, 100, 140)).save(source)
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        fake = bin_dir / "codex"
        fake.write_text(
            f"#!{sys.executable}\n"
            "import json,re,sys\nfrom pathlib import Path\nfrom PIL import Image\n"
            "prompt=sys.stdin.read()\n"
            "if 'strict photo-series QA reviewer' in prompt:\n"
            "    reply=json.dumps({'score':9,'reason':'test'})\n"
            "else:\n"
            "    out=re.search(r'save it as `([^`]+)`',prompt).group(1)\n"
            "    src=sys.argv[sys.argv.index('-i')+1]\n"
            "    with Image.open(src) as im: im.save(Path.cwd()/out,'PNG')\n"
            "    reply='test edit'\n"
            "print(json.dumps({'type':'item.completed','item':"
            "{'type':'agent_message','text':reply}}))\n",
            encoding="utf-8",
        )
        fake.chmod(0o755)
        env = dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ.get("PATH", ""),
                   PHOTO_CODEX_PYTHON="/missing/python")

        def cli(*args):
            with patch.object(subprocess, "Popen", _popen):
                result = _run([str(BINARY), "--root", str(self.root), "--json", *args],
                              env=env, capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            return json.loads(result.stdout)

        report = cli("photos", "import", str(source))
        pid = report[0]["photo_id"]
        imported = core.load_meta(pid)
        self.assertEqual(imported["current"], 0)
        self.assertEqual(core.current_version(imported)["parent"], None)
        imported["future_field"] = {"text": "Сохранить"}
        core.save_meta(imported)

        cli("tools", "apply", pid, "--ops", '{"rotate":90,"adj":{"contrast":10}}')
        manual = core.load_meta(pid)
        self.assertEqual(manual["current"], 1)
        self.assertEqual(core.current_version(manual)["ops"]["rotate"], 90)
        self.assertEqual(manual["future_field"], imported["future_field"])
        cli("edit", pid, "make warm", "--from", "0")
        edited = core.load_meta(pid)
        self.assertEqual([v["n"] for v in core.version_chain(edited, 2)], [0, 2])
        self.assertEqual([v["n"] for v in core.version_chain(edited, 1)], [0, 1])

        style = cli("styles", "create", "--name", "Rust style", "--from-photo", pid)
        sid = style["id"]
        python_style = core.load_style(sid)
        self.assertEqual(python_style["kind"], "generative")
        self.assertEqual(python_style["status"], "ready")
        self.assertEqual(python_style["steps"], ["make warm"])
        cli("styles", "apply", sid, pid, "--from-original")
        final = core.load_meta(pid)
        version = core.current_version(final)
        self.assertEqual(version["n"], 3)
        self.assertEqual(version["parent"], 0)
        self.assertEqual(version["style"], sid)
        self.assertTrue(version["attempts"])
        self.assertEqual(version["score"], 9)
        for item in final["versions"] + version["attempts"]:
            with Image.open(self.data / pid / item["file"]) as image:
                image.verify()
        self.assertEqual(styles.edit_chain(final)[-1]["n"], 3)
        core.save_meta(final)
        core.save_style(python_style)
        self.assertEqual(cli("photos", "show", pid), final)
        self.assertEqual(cli("styles", "show", sid), python_style)


if __name__ == "__main__":
    unittest.main()
