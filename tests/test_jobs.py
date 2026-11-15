import threading
from unittest.mock import patch
from support import PhotoTest, core, jobs, app, styles, tools


class JobTests(PhotoTest):
    def test_locks_are_per_photo(self):
        self.assertIsNot(core.PHOTO_LOCKS[self.photo()], core.PHOTO_LOCKS[self.photo()])

    def finish(self):
        for thread in self.threads:
            thread.join(2)
            self.assertFalse(thread.is_alive())

    def write_result(self, job, meta, base, out_name):
        (self.data / meta["id"] / out_name).write_bytes((self.data / meta["id"] / base["file"]).read_bytes())
        return "done", {}

    def test_atomic_start_and_reuse(self):
        pid = self.photo()
        entered, release = threading.Event(), threading.Event()
        self.addCleanup(release.set)
        def work(*args):
            entered.set()
            self.assertTrue(release.wait(2))
            return self.write_result(*args)
        barrier = threading.Barrier(3, timeout=2)
        results = []
        def launch():
            barrier.wait()
            results.append(jobs.start_job(pid, "edit", work))
        callers = [threading.Thread(target=launch) for number in range(2)]
        for thread in callers:
            thread.start()
        barrier.wait()
        self.assertTrue(entered.wait(2))
        for thread in callers:
            thread.join(2)
        self.assertEqual(len(results), 2)
        self.assertIs(results[0], results[1])
        self.assertTrue(core.PHOTO_LOCKS[pid].locked())
        release.set()
        self.finish()
        self.assertEqual([version["n"] for version in core.load_meta(pid)["versions"]], [0, 1])
        self.assertFalse(core.PHOTO_LOCKS[pid].locked())
        jobs.start_job(pid, "again", self.write_result)
        self.finish()
        self.assertEqual(core.load_meta(pid)["current"], 2)

    def test_failure_releases_lock(self):
        pid = self.photo()
        def fail(*args):
            raise jobs.JobError("failed")
        job = jobs.start_job(pid, "edit", fail)
        self.finish()
        self.assertEqual(job.status, "error")
        self.assertFalse(core.PHOTO_LOCKS[pid].locked())
        self.assertEqual(core.load_meta(pid)["current"], 0)
        jobs.start_job(pid, "again", self.write_result)
        self.finish()
        self.assertEqual(core.load_meta(pid)["current"], 1)

    def test_start_failure_and_missing_photo(self):
        pid = self.photo()
        with patch("jobs.threading.Thread.start", side_effect=RuntimeError("no thread")):
            with self.assertRaises(RuntimeError):
                jobs.start_job(pid, "edit", self.write_result)
        self.assertNotIn(pid, jobs.JOBS)
        self.assertFalse(core.PHOTO_LOCKS[pid].locked())
        for photo_id, base in (("missing", None), (pid, 99)):
            with self.assertRaises(app.HTTPException) as caught:
                jobs.start_job(photo_id, "edit", self.write_result, base_n=base)
            self.assertEqual(caught.exception.status_code, 404)
            self.assertFalse(core.PHOTO_LOCKS[photo_id].locked())

    def test_busy_lock(self):
        pid = self.photo()
        with core.PHOTO_LOCKS[pid]:
            job = jobs.start_job(pid, "edit", self.write_result)
        self.assertEqual(job.status, "error")
        self.assertEqual(job.message, "Фото сейчас обрабатывается — подождите")

    def test_edit_blocks_mutations_but_not_other_photos(self):
        pid, other = self.photo(), self.photo()
        entered, release = threading.Event(), threading.Event()
        self.addCleanup(release.set)
        def work(*args):
            entered.set()
            self.assertTrue(release.wait(2))
            return self.write_result(*args)
        jobs.start_job(pid, "edit", work)
        self.assertTrue(entered.wait(2))
        before = core.load_meta(pid)
        for action in (lambda: app.set_current(pid, 0), lambda: app.delete(pid),
                       lambda: tools.tools_apply(pid, 0, '{"rotate":90}')):
            with self.assertRaises(app.HTTPException) as caught:
                action()
            self.assertEqual(caught.exception.status_code, 409)
            self.assertEqual(caught.exception.detail, "Фото сейчас обрабатывается — подождите")
        self.assertEqual(core.load_meta(pid), before)
        other_done = threading.Event()
        def independent(*args):
            result = self.write_result(*args)
            other_done.set()
            return result
        jobs.start_job(other, "independent", independent)
        self.assertTrue(other_done.wait(2))
        release.set()
        self.finish()
        self.assertEqual(core.load_meta(other)["versions"][-1]["n"], 1)

    def test_select_and_delete_before_edit(self):
        pid = self.photo()
        core.add_version(pid, 1, "v0.png", 0, "old", "", 0)
        app.set_current(pid, 0)
        jobs.start_job(pid, "edit", self.write_result)
        self.finish()
        self.assertEqual(core.load_meta(pid)["versions"][-1]["parent"], 0)
        lock = core.PHOTO_LOCKS[pid]
        app.delete(pid)
        self.assertIs(core.PHOTO_LOCKS[pid], lock)
        self.assertFalse(lock.locked())
        with self.assertRaises(app.HTTPException) as caught:
            jobs.start_job(pid, "edit", self.write_result)
        self.assertEqual(caught.exception.status_code, 404)
        self.assertFalse((self.data / pid).exists())

    def test_waiting_batch_after_delete(self):
        pid = self.photo()
        sid = self.style()
        item = styles.BatchItem(pid, "photo")
        batch = styles.Batch("batch", sid, "Test", False, [item])
        entered, release = threading.Event(), threading.Event()
        self.addCleanup(release.set)
        original_load_style = styles.load_style
        def pause_style(style_id):
            entered.set()
            self.assertTrue(release.wait(2))
            return original_load_style(style_id)
        with patch.object(styles, "load_style", pause_style):
            thread = threading.Thread(target=styles.apply_item, args=(batch, item))
            thread.start()
            self.assertTrue(entered.wait(2))
            app.delete(pid)
            release.set()
            self.finish()
        self.assertEqual(item.status, "error")
        self.assertFalse((self.data / pid).exists())
        self.assertFalse(core.PHOTO_LOCKS[pid].locked())

    def test_manual_edit_holds_same_lock(self):
        pid = self.photo()
        entered, release = threading.Event(), threading.Event()
        self.addCleanup(release.set)
        original_render = tools.render
        def slow_render(*args):
            entered.set()
            self.assertTrue(release.wait(2))
            return original_render(*args)
        with patch.object(tools, "render", slow_render):
            thread = threading.Thread(target=tools.tools_apply, args=(pid, 0, '{"rotate":90}'))
            thread.start()
            self.assertTrue(entered.wait(2))
            job = jobs.start_job(pid, "edit", self.write_result)
            self.assertEqual(job.status, "error")
            release.set()
            self.finish()
        self.assertEqual(core.load_meta(pid)["current"], 1)
