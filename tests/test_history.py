import copy
from types import SimpleNamespace
from unittest.mock import patch
from support import PhotoTest, core, app, jobs, styles


class HistoryTests(PhotoTest):
    def test_existing_metadata(self):
        meta = core.load_meta(self.photo())
        self.assertEqual(meta["versions"][0]["parent"], None)

    def branch(self):
        pid = self.photo()
        meta = core.load_meta(pid)
        for number, parent, prompt in ((1, 0, " first "), (2, 0, "sibling"), (3, 1, "third")):
            core.add_version(pid, number, "v0.png", parent, prompt, "", 0)
        return pid, core.load_meta(pid)

    def test_branch_and_parent(self):
        pid, meta = self.branch()
        before = copy.deepcopy(meta)
        self.assertEqual([entry["n"] for entry in core.version_chain(meta, 3)], [0, 1, 3])
        self.assertEqual(meta, before)
        with patch.object(app.codex_runner, "run_edit", return_value=SimpleNamespace(
                ok=True, output=None, message="done")) as runner:
            job = jobs.start_job(pid, "new", app.codex_edit_fn("new"))
            for thread in self.threads:
                thread.join(2)
            self.assertEqual(job.status, "done")
            self.assertEqual(runner.call_args.kwargs["history"], ["first", "third"])
        self.assertEqual(core.load_meta(pid)["versions"][-1]["parent"], 3)
        self.assertEqual([entry["n"] for entry in styles.edit_chain(meta)], [0, 1, 3])

    def test_invalid_chains(self):
        pid, meta = self.branch()
        for mutate in (lambda value: value["versions"].append(value["versions"][0]),
                       lambda value: value["versions"][-1].update(parent=99),
                       lambda value: value["versions"][-1].update(parent=3)):
            broken = copy.deepcopy(meta)
            mutate(broken)
            with self.assertRaises(core.VersionHistoryError):
                core.version_chain(broken, 3)
            with self.assertRaises(jobs.JobError):
                app.codex_edit_fn("new")(jobs.Job("new"), broken, broken["versions"][-1], "out.png")
            core.save_meta(broken)
            with self.assertRaises(app.HTTPException) as caught:
                styles.style_from_photo(pid, "style")
            self.assertEqual(caught.exception.status_code, 400)
            self.assertEqual(list(self.style_data.iterdir()), [])
        with self.assertRaises(core.VersionHistoryError):
            core.version_chain(meta, 99)

    def test_root_and_blank_prompts(self):
        pid, meta = self.branch()
        meta["versions"][1]["prompt"] = "  "
        with patch.object(app.codex_runner, "run_edit", return_value=SimpleNamespace(
                ok=True, output=None, message="done")) as runner:
            for base, expected in ((meta["versions"][0], []), (meta["versions"][-1], ["third"])):
                app.codex_edit_fn("new")(jobs.Job("new"), meta, base, "out.png")
                self.assertEqual(runner.call_args.kwargs["history"], expected)
