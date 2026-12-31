# SPDX-License-Identifier: EUPL-1.2
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import upstream_sync as sync

class CheckTests(unittest.TestCase):
    def test_exact_successful_push_run_only(self):
        sha = "a" * 40
        run = {"id": 3, "head_sha": sha, "head_branch": "stage", "event": "push",
               "status": "completed", "conclusion": "success"}
        data = [{"workflow_runs": [dict(run, id=4, event="pull_request"),
                                    dict(run, id=5, head_sha="b"*40), run]}]
        self.assertEqual(sync.latest_run(data, "stage", sha), run)
        self.assertIsNone(sync.latest_run(data, "stage", "c"*40))

    def test_all_jobs_must_succeed(self):
        names = ("source", "audit")
        job = {"id": 1, "name": "source", "status": "completed", "conclusion": "success"}
        self.assertEqual(sync.job_state([job], names), (["audit"], []))
        self.assertEqual(sync.job_state([job, dict(job, id=2, name="audit", conclusion="skipped")], names), ([], ["audit"]))
        self.assertEqual(sync.job_state([job, dict(job, id=2, name="audit")], names), ([], []))

class GitTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.old = Path.cwd()
        self.addCleanup(os.chdir, self.old)
        os.chdir(self.tmp.name)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.invalid")
        self.write("source", "original")
        self.write(".github/workflows/ci.yml", "original workflow")
        self.write("LICENSE", "original license")
        self.git("add", ".")
        self.git("commit", "-qm", "root")
        self.root = self.git("rev-parse", "HEAD")
        self.git("branch", "upstream")
        self.write(".github/workflows/ci.yml", "fork workflow")
        self.git("add", ".")
        self.git("commit", "-qm", "fork")
        self.base = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "upstream")
        self.write(".github/workflows/ci.yml", "upstream workflow")
        self.write(".github/workflows/new.yml", "new workflow")
        self.write("new_source", "upstream source")
        self.git("add", ".")
        self.git("commit", "-qm", "upstream")
        self.source = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")

    def git(self, *args):
        return subprocess.check_output(["git", *args], text=True).strip()

    def write(self, filename, text):
        p = Path(filename)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)

    def test_clean_merge_preserves_automation_and_ancestry(self):
        candidate, conflicts = sync.prepare_merge(self.base, self.source)
        self.assertFalse(conflicts)
        self.assertEqual(self.git("rev-list", "--parents", "-n", "1", candidate).split(), [candidate, self.base, self.source])
        self.assertEqual(self.git("show", f"{candidate}:.github/workflows/ci.yml"), "fork workflow")
        self.assertFalse(Path(".github/workflows/new.yml").exists())
        self.assertEqual(Path("new_source").read_text(), "upstream source")
        sync.verify_candidate(candidate, self.base, self.source, self.git("rev-parse", f"{candidate}^{{tree}}"))
        with self.assertRaises(RuntimeError):
            sync.verify_candidate(candidate, self.base, self.root, self.git("rev-parse", f"{candidate}^{{tree}}"))

    def test_source_conflict_preserves_base_and_pr_candidate(self):
        self.write("source", "fork edit")
        self.git("commit", "-qam", "fork edit")
        base = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "upstream")
        self.write("source", "upstream edit")
        self.git("commit", "-qam", "upstream edit")
        source = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        candidate, conflicts = sync.prepare_merge(base, source)
        self.assertIsNone(candidate)
        self.assertEqual(conflicts, ["source"])
        self.assertEqual(self.git("rev-parse", "HEAD"), base)
        pr = sync.conflict_candidate(base, source)
        self.assertEqual(self.git("rev-parse", f"{pr}^"), source)
        self.assertEqual(self.git("show", f"{pr}:.github/workflows/ci.yml"), "fork workflow")

    def test_stage_resume_uses_existing_validated_commit(self):
        remote = Path(self.tmp.name) / "stage.git"
        self.git("init", "--bare", "-q", str(remote))
        self.git("remote", "add", "origin", str(remote))
        candidate, _ = sync.prepare_merge(self.base, self.source)
        env = dict(os.environ)
        with patch.object(sync, "wait_for_validation") as wait:
            staged = sync.stage(candidate, self.base, self.source, env)
            self.assertEqual(staged, candidate)
            self.assertEqual(wait.call_args.args[1], candidate)
        # Same parents/tree, newly constructed merge commit with another date.
        second = self.git("commit-tree", candidate+"^{tree}", "-p", self.base,
                          "-p", self.source, "-m", "Recreated candidate")
        self.assertNotEqual(candidate, second)
        with patch.object(sync, "wait_for_validation") as wait:
            staged = sync.stage(second, self.base, self.source, env)
            self.assertEqual(staged, candidate)
            self.assertEqual(wait.call_args.args[1], candidate)

    def test_stage_mutation_stops_before_promotion(self):
        remote = Path(self.tmp.name) / "stage.git"
        self.git("init", "--bare", "-q", str(remote))
        self.git("remote", "add", "origin", str(remote))
        candidate, _ = sync.prepare_merge(self.base, self.source)
        self.git("push", "-q", "origin", f"{self.base}:refs/heads/main")
        def mutate(branch, sha):
            self.write("untrusted", "changed stage")
            self.git("add", "untrusted")
            self.git("commit", "-qm", "changed stage")
            self.git("push", "-q", "origin", f"HEAD:refs/heads/{branch}")
        with patch.object(sync, "wait_for_validation", side_effect=mutate):
            with self.assertRaisesRegex(RuntimeError, "Validation ref changed"):
                sync.stage(candidate, self.base, self.source, dict(os.environ))
        self.assertEqual(sync.remote_tip("refs/heads/main"), self.base)

    def test_no_force_promotion_and_changed_base_rejected(self):
        remote = Path(self.tmp.name) / "remote.git"
        self.git("init", "--bare", "-q", str(remote))
        self.git("remote", "add", "origin", str(remote))
        self.git("push", "-q", "origin", f"{self.base}:refs/heads/main")
        candidate, _ = sync.prepare_merge(self.base, self.source)
        sync.publish(candidate, self.base, "refs/heads/main")
        self.assertEqual(sync.remote_tip("refs/heads/main"), candidate)
        with self.assertRaises(RuntimeError):
            sync.publish(candidate, self.base, "refs/heads/main")

if __name__ == "__main__":
    unittest.main()
