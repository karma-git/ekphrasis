import io
import shutil
from types import SimpleNamespace
from unittest.mock import patch
from PIL import Image
from support import PhotoTest, core, app, jobs, styles, tools, request


class CompatibilityTests(PhotoTest):
    def test_old_photo_and_style(self):
        self.assertEqual(len(core.list_photos()), 0)
        self.photo()
        self.assertEqual(len(core.list_photos()), 1)
        self.assertEqual(core.load_style(self.style())["kind"], "script")

    def test_old_pages_open_without_schema_changes(self):
        pid, sid = self.photo(), self.style()
        before_photo = core.load_meta(pid)
        before_style = core.load_style(sid)
        for response in (app.index(request()), app.photo_page(request(), pid),
                         styles.styles_page(request()), styles.style_page(request(), sid)):
            self.assertEqual(response.status_code, 200)
            self.assertTrue(response.body)
        self.assertEqual(core.load_meta(pid), before_photo)
        self.assertEqual(core.load_style(sid), before_style)

    def test_manual_export_and_branches(self):
        pid = self.photo()
        original = (self.data / pid / 'v0.png').read_bytes()
        core.add_version(pid, 1, 'v0.png', 0, 'sibling', '', 0)
        response = tools.tools_apply(pid, 0, '{"rotate":90}')
        self.assertEqual(response.status_code, 303)
        meta = core.load_meta(pid)
        self.assertEqual([version['n'] for version in meta['versions']], [0, 1, 2])
        self.assertEqual(meta['versions'][-1]['parent'], 0)
        self.assertEqual(meta['current'], 2)
        self.assertEqual((self.data / pid / 'v0.png').read_bytes(), original)
        for fmt in ('png', 'jpeg', 'webp'):
            response = tools.export(pid, 2, fmt)
            with Image.open(io.BytesIO(response.body)) as image:
                self.assertEqual(image.size, (12, 16))
        for version in meta['versions']:
            self.assertTrue((self.data / pid / version['file']).is_file())

    def test_codex_edit_and_style_creation(self):
        pid = self.photo()
        def fake_edit(directory, source, output, prompt, **kwargs):
            shutil.copyfile(directory / source, directory / output)
            return SimpleNamespace(ok=True, output=directory / output, message='edited')
        with patch.object(app.codex_runner, 'run_edit', side_effect=fake_edit) as runner:
            jobs.start_job(pid, 'warm', app.codex_edit_fn('warm'))
            for thread in self.threads:
                thread.join(2)
            self.assertEqual(jobs.JOBS[pid].status, 'done')
            runner.assert_called_once()
        meta = core.load_meta(pid)
        self.assertEqual(meta['current'], 1)
        self.assertEqual(meta['versions'][-1]['parent'], 0)
        self.assertTrue(core.is_valid_image(self.data / pid / 'v1.png'))
        with patch.object(styles, 'start_compile') as compile_style:
            response = styles.style_from_photo(pid, 'Warm')
            self.assertEqual(response.status_code, 303)
            compile_style.assert_called_once()
        saved = core.load_style(compile_style.call_args.args[0])
        self.assertEqual(saved['steps'], ['warm'])
        self.assertEqual(saved['source']['version'], 1)

    def test_batch_deduplication_and_output(self):
        pid, sid = self.photo(), self.style()
        def local_style(script, source, output):
            shutil.copyfile(source, output)
            return True, 'done'
        def immediate_submit(function, *args):
            function(*args)
        with patch.object(styles.EXECUTOR, 'submit', side_effect=immediate_submit) as submit:
            with patch.object(styles.codex_runner, 'run_style_script', side_effect=local_style):
                batch = styles.start_batch(core.load_style(sid), [pid, pid], from_original=True)
        self.assertEqual(submit.call_count, 1)
        self.assertTrue(batch.done)
        self.assertEqual(batch.items[0].status, 'done')
        meta = core.load_meta(pid)
        self.assertEqual(meta['versions'][-1]['parent'], 0)
        self.assertEqual(meta['versions'][-1]['style'], sid)
        self.assertTrue(core.is_valid_image(self.data / pid / meta['versions'][-1]['file']))
        self.assertFalse(core.PHOTO_LOCKS[pid].locked())
