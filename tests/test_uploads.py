import io
import asyncio
from types import SimpleNamespace
from unittest.mock import patch, AsyncMock
from starlette.datastructures import FormData
from PIL import Image
from support import PhotoTest, core, upload, app, request, styles


class UploadTests(PhotoTest):
    def test_image_fixture(self):
        meta = core.load_meta(self.photo())
        self.assertEqual(meta["size"], [16, 12])

    def test_mixed_and_duplicate_names(self):
        results = core.import_uploads([upload("same.png"), upload("bad.png", b"bad"),
                                       upload("same.png"), upload("empty.png", b""), upload("", b"")])
        self.assertEqual([item["status"] for item in results], ["uploaded", "invalid", "uploaded", "invalid"])
        self.assertNotEqual(results[0]["photo_id"], results[2]["photo_id"])
        self.assertEqual(len(list(self.data.iterdir())), 2)

    def test_all_invalid_and_truncated(self):
        incoming = upload()
        results = core.import_uploads([upload("bad.png", b"bad"), upload("cut.png", incoming.file.read()[:45])])
        self.assertEqual([item["status"] for item in results], ["invalid", "invalid"])
        self.assertEqual(list(self.data.iterdir()), [])

    def test_bomb_warning_and_error(self):
        for error in (Image.DecompressionBombWarning, Image.DecompressionBombError):
            with patch.object(core.Image, "open", side_effect=error("too large")):
                self.assertEqual(core.import_uploads([upload()])[0]["status"], "invalid")
            self.assertEqual(list(self.data.iterdir()), [])

    def test_write_failures_clean_up_and_preserve_success(self):
        pid = self.photo()
        for target in ("core.Image.Image.save", "core.save_meta"):
            incoming = upload()
            with patch(target, side_effect=OSError("disk full")):
                with self.assertRaises(OSError):
                    core.import_upload(incoming.file, incoming.filename)
            self.assertEqual([entry.name for entry in self.data.iterdir()], [pid])

    def test_exif_orientation(self):
        stream = io.BytesIO()
        image = Image.new("RGB", (20, 10), "blue")
        exif = image.getexif()
        exif[274] = 6
        image.save(stream, "JPEG", exif=exif)
        stream.seek(0)
        pid = core.import_upload(stream, "oriented.jpg")
        self.assertEqual(core.load_meta(pid)["size"], [10, 20])

    def test_report_lifetime_and_capacity(self):
        with patch("core.time.monotonic", return_value=0):
            oldest = core.save_upload_report([])
            self.assertEqual(len(oldest), 32)
        with patch("core.time.monotonic", return_value=10):
            for number in range(100):
                newest = core.save_upload_report([])
            self.assertEqual(len(core.UPLOAD_REPORTS), 100)
            self.assertIsNone(core.get_upload_report(oldest))
            self.assertIsNotNone(core.get_upload_report(newest))
            self.assertIsNotNone(core.get_upload_report(newest))
        with patch("core.time.monotonic", return_value=1810):
            self.assertIsNone(core.get_upload_report(newest))
            replacement = core.save_upload_report([])
            self.assertEqual(list(core.UPLOAD_REPORTS), [replacement])

    def test_report_html_and_missing(self):
        results = core.import_uploads([upload('<script>alert(1)</script>.png'), upload('bad.png', b'bad')])
        report_id = core.save_upload_report(results, "batchid")
        response = app.upload_report(request(), report_id)
        body = response.body.decode()
        self.assertEqual(response.status_code, 200)
        self.assertNotIn('<script>alert(1)</script>', body)
        self.assertIn('&lt;script&gt;', body)
        self.assertIn('Загружено', body)
        self.assertIn('Не удалось открыть изображение', body)
        self.assertIn('/batches/batchid', body)
        self.assertIn('/p/' + results[0]['photo_id'], body)
        response = app.upload_report(request(), 'missing')
        self.assertEqual(response.status_code, 404)
        self.assertIn('Отчёт загрузки недоступен', response.body.decode())

    def test_gallery_routes(self):
        for files, statuses in (([upload()], ['uploaded']),
                                ([upload(), upload('bad.png', b'bad')], ['uploaded', 'invalid']),
                                ([upload('bad.png', b'bad')], ['invalid'])):
            response = asyncio.run(app.upload(files))
            self.assertEqual(response.status_code, 303)
            report_id = response.headers['location'].rsplit('/', 1)[-1]
            self.assertEqual([item['status'] for item in core.get_upload_report(report_id)['results']], statuses)
            count = len(core.list_photos())
            for repeat in range(2):
                self.assertEqual(app.upload_report(request(), report_id).status_code, 200)
            self.assertEqual(len(core.list_photos()), count)
        with self.assertRaises(app.HTTPException) as caught:
            asyncio.run(app.upload([]))
        self.assertEqual(caught.exception.status_code, 400)

    def apply_form(self, entries):
        incoming = request()
        with patch.object(incoming, 'form', AsyncMock(return_value=FormData(entries))):
            return asyncio.run(styles.apply(incoming))

    def test_style_upload_routes(self):
        sid = self.style()
        old_pid = self.photo()
        with patch.object(styles, 'start_batch', return_value=SimpleNamespace(id='batchid')) as start:
            response = self.apply_form([('style_id', sid), ('photo_ids', old_pid),
                                        ('files', upload()), ('files', upload('bad.png', b'bad'))])
            self.assertEqual(response.status_code, 303)
            report_id = response.headers['location'].rsplit('/', 1)[-1]
            report = core.get_upload_report(report_id)
            self.assertEqual(report['batch_id'], 'batchid')
            self.assertEqual(start.call_args.args[1], [old_pid, report['results'][0]['photo_id']])
            for repeat in range(2):
                app.upload_report(request(), report_id)
            start.assert_called_once()
            start.reset_mock()
            response = self.apply_form([('style_id', sid), ('files', upload('bad.png', b'bad'))])
            report = core.get_upload_report(response.headers['location'].rsplit('/', 1)[-1])
            self.assertIsNone(report['batch_id'])
            start.assert_not_called()
            response = self.apply_form([('style_id', sid), ('photo_ids', old_pid),
                                        ('files', upload('bad.png', b'bad'))])
            self.assertEqual(start.call_args.args[1], [old_pid])
            start.reset_mock()
            response = self.apply_form([('style_id', sid), ('photo_ids', old_pid)])
            self.assertEqual(response.headers['location'], '/batches/batchid')
            with self.assertRaises(app.HTTPException) as caught:
                self.apply_form([('style_id', sid)])
            self.assertEqual(caught.exception.status_code, 400)

    def test_style_not_ready_before_import(self):
        sid = self.style()
        style = core.load_style(sid)
        style['status'] = 'compiling'
        core.save_style(style)
        with self.assertRaises(app.HTTPException) as caught:
            self.apply_form([('style_id', sid), ('files', upload())])
        self.assertEqual(caught.exception.status_code, 400)
        self.assertEqual(core.list_photos(), [])
