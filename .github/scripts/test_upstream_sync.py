# SPDX-License-Identifier: EUPL-1.2
import os
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import upstream_sync as sync

class CheckTests(unittest.TestCase):
    def test_exact_successful_dispatch_run_only(self):
        sha = "a" * 40
        run = {"id": 3, "head_sha": sha, "head_branch": "stage", "event": "workflow_dispatch",
               "status": "completed", "conclusion": "success", "workflow_id": 123,
               "path": ".github/workflows/trusted.yml@stage",
               "repository": {"full_name": sync.REPO},
               "head_repository": {"full_name": sync.REPO}}
        counterfeit = [
            dict(run, id=4, event="pull_request"),
            dict(run, id=9, event="push"),
            dict(run, id=5, head_sha="b"*40),
            dict(run, id=6, workflow_id=987),
            dict(run, id=7, path=".github/workflows/counterfeit.yml@stage"),
            dict(run, id=8, head_repository={"full_name": "other/fork"}),
        ]
        data = [{"workflow_runs": [*counterfeit, run]}]
        self.assertEqual(sync.latest_run(data, "stage", sha, 123, "trusted.yml"), run)
        self.assertIsNone(sync.latest_run(data, "stage", "c"*40, 123, "trusted.yml"))
        self.assertIsNone(sync.latest_run([{"workflow_runs": counterfeit}], "stage", sha, 123, "trusted.yml"))

    def test_all_jobs_must_succeed_from_exact_run(self):
        names = ("source", "audit")
        sha = "a"*40
        job = {"id": 1, "name": "source", "status": "completed", "conclusion": "success",
               "run_id": 3, "head_sha": sha}
        self.assertEqual(sync.job_state([job], names, 3, sha), (["audit"], []))
        self.assertEqual(sync.job_state([job, dict(job, id=2, name="audit", conclusion="skipped")], names, 3, sha), ([], ["audit"]))
        self.assertEqual(sync.job_state([job, dict(job, id=2, name="audit")], names, 3, sha), ([], []))
        self.assertEqual(sync.job_state([job, dict(job, id=2, name="audit", run_id=5)], names, 3, sha), (["audit"], []))
        self.assertEqual(sync.job_state([job, dict(job, id=2, name="audit", head_sha="b"*40)], names, 3, sha), (["audit"], []))

    def test_dispatch_and_validation_are_bound_to_trusted_identity(self):
        sha = "a"*40
        calls = []
        workflow = "trusted.yml"
        run = {"id": 3, "head_sha": sha, "head_branch": "stage", "event": "workflow_dispatch",
               "status": "completed", "conclusion": "success", "workflow_id": 123,
               "path": ".github/workflows/trusted.yml@stage", "run_attempt": 1,
               "repository": {"full_name": sync.REPO}, "head_repository": {"full_name": sync.REPO}}
        def fake_gh(*args, **kwargs):
            calls.append(args)
            if args == ("api", f"repos/{sync.REPO}/actions/workflows/{workflow}"):
                return json.dumps({"id": 123, "path": ".github/workflows/trusted.yml", "state": "active"})
            if args[:2] == ("workflow", "run"):
                self.assertEqual(args, ("workflow", "run", "123", "--repo", sync.REPO, "--ref", "stage"))
                return ""
            if f"repos/{sync.REPO}/actions/workflows/123/runs" in args:
                if not any(call[:2] == ("workflow", "run") for call in calls):
                    return ""
                return json.dumps(run)
            if f"repos/{sync.REPO}/actions/runs/3/attempts/1/jobs?per_page=100" in args:
                return json.dumps({"id": 8, "name": "source", "status": "completed",
                    "conclusion": "success", "run_id": 3, "head_sha": sha})
            self.fail(f"Unexpected API call: {args}")
        with patch.object(sync, "VALIDATION", {workflow: ("source",)}), patch.object(sync, "gh", side_effect=fake_gh):
            sync.wait_for_validation("stage", sha, timeout=0)
            sync.wait_for_validation("stage", sha, timeout=0)
        self.assertEqual(sum(call[:2] == ("workflow", "run") for call in calls), 1)

    # Explicit expected set independent of the production map. This prevents a
    # missing supplemental gate from being silently mirrored by the fixture.
    EXPECTED_VALIDATION = {
        "fork-source-ci.yml": ("Source checks", "Windows x64 source checks"),
        "fork-security.yml": ("Dependency audit", "Workflow and secret scan"),
        "codeql.yml": ("Analyze (rust)", "Analyze (actions)", "Analyze (javascript-typescript)", "Analyze (python)"),
        "sync-tests.yml": ("Upstream sync tests",),
        "update-core.yml": ("Synthetic update core (ubuntu-latest)", "Synthetic update core (windows-latest)"),
        "wasm-profile-checks.yml": ("WASM profile source checks",),
        "windows-performance.yml": ("Windows performance source checks",),
    }

    def validation_fixture(self, missing_job=None, failed_job=None, spoof_workflow=None,
                           spoof_field=None):
        sha = "a"*40
        dispatched = []
        ids = {name: 100 + i for i, name in enumerate(self.EXPECTED_VALIDATION)}
        def fake_gh(*args, **kwargs):
            if args[:2] == ("workflow", "run"):
                self.assertEqual(args[3:], ("--repo", sync.REPO, "--ref", "stage"))
                dispatched.append(int(args[2]))
                return ""
            for workflow, identifier in ids.items():
                run_id = 1000 + identifier
                if args == ("api", f"repos/{sync.REPO}/actions/workflows/{workflow}"):
                    metadata = {"id": identifier, "path": f".github/workflows/{workflow}", "state": "active"}
                    if workflow == spoof_workflow and spoof_field == "metadata":
                        metadata["path"] = ".github/workflows/other.yml"
                    return json.dumps(metadata)
                if f"repos/{sync.REPO}/actions/workflows/{identifier}/runs" in args:
                    if identifier not in dispatched:
                        return ""
                    self.assertIn("event=workflow_dispatch", args)
                    self.assertIn(f"head_sha={sha}", args)
                    self.assertIn("branch=stage", args)
                    run = {"id": run_id, "head_sha": sha, "head_branch": "stage",
                           "event": "workflow_dispatch", "workflow_id": identifier,
                           "path": f".github/workflows/{workflow}@stage",
                           "run_attempt": 1, "status": "completed", "conclusion": "success",
                           "repository": {"full_name": sync.REPO}, "head_repository": {"full_name": sync.REPO}}
                    if workflow == spoof_workflow:
                        if spoof_field == "path":
                            run["path"] = ".github/workflows/other.yml@stage"
                        if spoof_field == "id":
                            run["workflow_id"] = 9999
                    return json.dumps(run)
                if f"repos/{sync.REPO}/actions/runs/{run_id}/attempts/1/jobs?per_page=100" in args:
                    jobs = [
                        {"id": run_id*10+i, "name": name, "status": "completed",
                         "conclusion": "failure" if name == failed_job else "success",
                         "run_id": run_id, "head_sha": sha}
                        for i, name in enumerate(self.EXPECTED_VALIDATION[workflow])
                        if name != missing_job
                    ]
                    return "\n".join(map(json.dumps, jobs))
            self.fail(f"Unexpected API call: {args}")
        return fake_gh, dispatched, ids

    def test_all_seven_workflows_and_thirteen_contexts_required(self):
        self.assertEqual(sync.VALIDATION, self.EXPECTED_VALIDATION)
        self.assertEqual(sum(len(names) for names in sync.VALIDATION.values()), 13)
        fake_gh, dispatched, ids = self.validation_fixture()
        with patch.object(sync, "gh", side_effect=fake_gh):
            sync.wait_for_validation("stage", "a"*40, timeout=0)
        self.assertCountEqual(dispatched, ids.values())

    def test_each_missing_or_failed_required_job_prevents_promotion(self):
        for names in self.EXPECTED_VALIDATION.values():
            for name in names:
                for case in ("missing", "failed"):
                    with self.subTest(job=name, case=case):
                        fake_gh, _, _ = self.validation_fixture(
                            missing_job=name if case == "missing" else None,
                            failed_job=name if case == "failed" else None)
                        def stage(*args):
                            sync.wait_for_validation("stage", "a"*40, timeout=0)
                            return "a"*40
                        with (patch.object(sync, "gh", side_effect=fake_gh),
                              patch.object(sync, "review_paths", return_value=[]),
                              patch.object(sync, "stage", side_effect=stage),
                              patch.object(sync, "publish") as publish):
                            with self.assertRaises(RuntimeError):
                                sync.route_candidate("b"*40, "c"*40, "a"*40, [], {})
                            publish.assert_not_called()

    def test_spoofed_supplemental_workflow_identity_cannot_satisfy_validation(self):
        for workflow in ("update-core.yml", "wasm-profile-checks.yml", "windows-performance.yml"):
            for field in ("metadata", "id", "path"):
                with self.subTest(workflow=workflow, field=field):
                    fake_gh, _, _ = self.validation_fixture(spoof_workflow=workflow, spoof_field=field)
                    with patch.object(sync, "gh", side_effect=fake_gh):
                        with self.assertRaises(RuntimeError):
                            sync.wait_for_validation("stage", "a"*40, timeout=0)

    def test_paginated_open_review_detection_includes_later_pages(self):
        prs = [{"number": n, "state": "open", "head": {"ref": f"feature/{n}", "repo": {"full_name": sync.REPO}}} for n in range(1, 102)]
        prs.append({"number": 102, "state": "open", "head": {"ref": "upstream-review/main/late", "repo": {"full_name": sync.REPO}}})
        with patch.object(sync, "gh", return_value="\n".join(map(json.dumps, prs))) as gh:
            hold = sync.existing_review("a"*40, "b"*40)
        self.assertEqual(hold["number"], 102)
        self.assertIn("--paginate", gh.call_args.args)
        self.assertIn("state=open", gh.call_args.args)

    def test_closed_unmerged_exact_review_holds_but_new_upstream_proceeds(self):
        base, source = "a"*40, "b"*40
        for prefix in ("upstream-review/main/", "upstream-conflict/main/"):
            branch = f"{prefix}{source}-{base}"
            closed = {"number": 103, "state": "closed", "merged_at": None,
                      "head": {"ref": branch, "repo": {"full_name": sync.REPO}}}
            def fake(*args, **kwargs):
                self.assertIn("--paginate", args)
                return json.dumps(closed) if f"head=marcmy:{branch}" in args and "state=all" in args else ""
            with patch.object(sync, "gh", side_effect=fake):
                self.assertEqual(sync.existing_review(base, source)["number"], 103)
                self.assertIsNone(sync.existing_review(base, "c"*40))

    def test_sensitive_validation_infrastructure_paths_reviewed(self):
        paths = ["plugins/sample/.cargo/config.toml", "crates/sample/Cargo.lock",
            "plugins/sample/Cargo.toml", ".gitattributes", "nested/.gitattributes",
            ".gitmodules", "crates/plugin-harness/src/main.rs", "crates/plugin-pack/src/lib.rs",
            "crates/stand-in/src/lib.rs", "crates/stand-in-demo/src/main.rs",
            "crates/sample/tests/fixture.json", "crates/sample/fixtures/data",
            "tools/validate.py", "scripts/test-plugins.nu", "web/tools/bundle-plugins.ts",
            ".gitleaks.toml"]
        for path in paths:
            with self.subTest(path=path):
                self.assertTrue(sync.is_review_path(path))
        self.assertFalse(sync.is_review_path("plugins/sample/src/display.rs"))
        self.assertFalse(sync.is_review_path("crates/runtime-desktop/src/render.rs"))

    def test_git_environment_strips_tokens_and_unsafe_config(self):
        supplied = {"PATH": "/usr/bin", "HOME": "/tmp", "GH_TOKEN": "fixture",
                    "GITHUB_TOKEN": "fixture", "GIT_CONFIG_COUNT": "1",
                    "GIT_CONFIG_KEY_0": "core.hooksPath", "GIT_CONFIG_VALUE_0": "/tmp",
                    "GIT_DIR": "/tmp/bad", "GIT_LFS_SKIP_SMUDGE": "0", "SOME_SECRET": "fixture"}
        clean = sync.command_env(supplied)
        for key in ("GH_TOKEN", "GITHUB_TOKEN", "SOME_SECRET", "GIT_CONFIG_COUNT", "GIT_DIR"):
            self.assertNotIn(key, clean)
        self.assertEqual(clean["GIT_LFS_SKIP_SMUDGE"], "1")
        self.assertEqual(sync.command_env(supplied, authenticated=True)["GH_TOKEN"], "fixture")
        self.assertNotIn("GITHUB_TOKEN", sync.command_env(supplied, authenticated=True))

    def test_windows_source_gate_required(self):
        self.assertIn("Windows x64 source checks", sync.VALIDATION["fork-source-ci.yml"])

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
        # Fixture setup must not inherit a hosted runner's global LFS,
        # filters or other Git configuration. Local fixture config remains
        # active so negative tests can exercise it.
        return subprocess.check_output(["git", *args], text=True, env=sync.command_env()).strip()

    def write(self, filename, text):
        p = Path(filename)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)

    def test_custom_executable_merge_config_rejected_before_checkout(self):
        for setting in ("filter.fixture.smudge", "merge.fixture.driver", "diff.fixture.textconv"):
            self.git("config", setting, "false")
            with self.assertRaisesRegex(RuntimeError, "Executable Git configuration"):
                sync.prepare_merge(self.base, self.source)
            self.assertEqual(self.git("rev-parse", "HEAD"), self.base)
            self.git("config", "--unset", setting)

    def test_candidate_lfs_filter_is_disabled_and_attributes_require_review(self):
        self.git("checkout", "-q", "upstream")
        self.write(".gitattributes", "*.fixture filter=lfs")
        self.write("sample.fixture", "raw fixture bytes")
        pointer = "version https://git-lfs.github.com/spec/v1\noid sha256:" + "0"*64 + "\nsize 0\n"
        self.write("pointer.fixture", pointer)
        self.git("add", ".")
        self.git("commit", "-qm", "add attributes and fixture")
        source = self.git("rev-parse", "HEAD")
        self.assertEqual(self.git("show", f"{source}:sample.fixture"), "raw fixture bytes")
        self.assertEqual(self.git("show", f"{source}:pointer.fixture"), pointer.strip())
        self.git("checkout", "-q", "main")
        self.git("config", "filter.lfs.smudge", "false")
        self.git("config", "filter.lfs.clean", "false")
        self.git("config", "filter.lfs.process", "false")
        self.git("config", "filter.lfs.required", "true")
        candidate, conflicts = sync.prepare_merge(self.base, source)
        self.assertFalse(conflicts)
        self.assertEqual(Path("sample.fixture").read_text(), "raw fixture bytes")
        self.assertEqual(Path("pointer.fixture").read_text(), pointer)
        self.assertEqual(sync.review_paths(self.base, source, candidate), [".gitattributes"])

    def test_hooks_disabled_on_merge_and_authenticated_push(self):
        remote = Path(self.tmp.name) / "remote.git"
        self.git("init", "--bare", "-q", str(remote))
        self.git("remote", "add", "origin", str(remote))
        hooks = Path(self.tmp.name) / "hooks"
        hooks.mkdir()
        for name in ("pre-commit", "pre-push", "post-checkout"):
            p = hooks / name
            p.write_text("#!/bin/sh\nexit 1\n")
            p.chmod(0o755)
        self.git("config", "core.hooksPath", str(hooks))
        candidate, conflicts = sync.prepare_merge(self.base, self.source)
        self.assertFalse(conflicts)
        sync.push(candidate, "refs/heads/stage", dict(os.environ))
        self.assertEqual(sync.remote_tip("refs/heads/stage"), candidate)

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

    def test_stage_rejects_candidate_added_workflow(self):
        remote = Path(self.tmp.name) / "stage.git"
        self.git("init", "--bare", "-q", str(remote))
        self.git("remote", "add", "origin", str(remote))
        candidate, _ = sync.prepare_merge(self.base, self.source)
        self.write(".github/workflows/counterfeit.yml", "name: counterfeit")
        self.git("add", ".github/workflows/counterfeit.yml")
        tree = self.git("write-tree")
        counterfeit = self.git("commit-tree", tree, "-p", self.base, "-p", self.source,
                               "-m", "Candidate with counterfeit workflow")
        ref = f"refs/heads/sync/validated/{self.base}-{self.source}"
        with self.assertRaises(subprocess.CalledProcessError):
            sync.stage(counterfeit, self.base, self.source, dict(os.environ))
        self.assertIsNone(sync.remote_tip(ref))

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

    def test_sensitive_upstream_changes_require_review(self):
        self.git("checkout", "-q", "upstream")
        self.write("crates/loader/src/lib.rs", "upstream loader source")
        self.write("crates/runtime-desktop/src/lib.rs", "runtime source")
        self.write("plugins/sample/src/entitlements.rs", "security-related source")
        self.write(".gitleaksignore", "upstream scanner configuration")
        self.write("plugins/sample/src/display.rs", "ordinary source")
        self.git("add", ".")
        self.git("commit", "-qm", "sensitive and ordinary upstream source")
        source = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        candidate, conflicts = sync.prepare_merge(self.base, source)
        self.assertFalse(conflicts)
        self.assertEqual(sync.review_paths(self.base, source, candidate), [
            ".gitleaksignore", "crates/loader/src/lib.rs", "crates/runtime-desktop/src/lib.rs",
            "plugins/sample/src/entitlements.rs",
        ])
        remote = Path(self.tmp.name) / "review.git"
        self.git("init", "--bare", "-q", str(remote))
        self.git("remote", "add", "origin", str(remote))
        self.git("push", "-q", "origin", f"{self.base}:refs/heads/main")
        calls = []
        with (patch.object(sync, "gh", side_effect=lambda *args, **kw: calls.append(args) or "draft PR"),
              patch.object(sync, "get_workflow_ids", return_value={"source.yml": 123})):
            sync.route_candidate(self.base, source, candidate, conflicts, dict(os.environ))
        ref = f"refs/heads/upstream-review/main/{source}-{self.base}"
        self.assertEqual(sync.remote_tip(ref), candidate)
        self.assertFalse(sync.exists(candidate, ".gitleaksignore"))
        self.assertEqual(sync.remote_tip("refs/heads/main"), self.base)
        self.assertIn("--draft", calls[0])
        with self.assertRaisesRegex(RuntimeError, "require draft review"):
            sync.stage(candidate, self.base, source, dict(os.environ))
        self.assertIsNone(sync.remote_tip(f"refs/heads/sync/validated/{self.base}-{source}"))

    def test_ordinary_changes_need_no_sensitive_review(self):
        self.git("checkout", "-q", "upstream")
        self.write("crates/runtime-desktop/src/render.rs", "normal UI")
        self.write("crates/runtime-mobile/src/layout.rs", "normal UI")
        self.write("crates/runtime/src/performance.rs", "ordinary performance")
        self.write("crates/runtime/src/gateway.rs", "ordinary event routing")
        self.write("plugins/sample/src/display.rs", "ordinary plugin")
        self.git("add", ".")
        self.git("commit", "-qm", "ordinary UI and plugin sources")
        source = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        candidate, _ = sync.prepare_merge(self.base, source)
        self.assertEqual(sync.review_paths(self.base, source, candidate), [])

    def test_sensitive_rename_and_delete_are_not_hidden(self):
        self.git("reset", "--hard", self.root)
        self.write("crates/inject/launch.rs", "launcher")
        self.write("crates/sigs/locator.rs", "locator")
        self.git("add", ".")
        self.git("commit", "-qm", "common sensitive source")
        base = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "-b", "new-upstream")
        self.git("mv", "crates/inject/launch.rs", "ordinary.rs")
        self.git("rm", "crates/sigs/locator.rs")
        self.git("commit", "-qm", "rename and remove")
        source = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        candidate, conflicts = sync.prepare_merge(base, source)
        self.assertFalse(conflicts)
        self.assertEqual(sync.review_paths(base, source, candidate), [
            "crates/inject/launch.rs", "crates/sigs/locator.rs",
        ])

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


    VERSION_FILES = ("Cargo.toml", "Cargo.lock", "plugins/Cargo.lock")

    def version_fixture(self, inherited="true"):
        self.git("reset", "--hard", self.root)
        self.write("Cargo.toml", """[workspace]
members = ["crates/sdk", "crates/sdk-macros"]

[workspace.package]
edition = "2024"
version = "0.9.0"

[workspace.dependencies]
external = "1"
# independent fork-specific setting
other = "1"
""")
        for directory, name in (("sdk", "sunbird-sdk"), ("sdk-macros", "sunbird-sdk-macros")):
            self.write(f"crates/{directory}/Cargo.toml",
                       f'[package]\nname = "{name}"\nversion.workspace = {inherited}\n')
        self.write("plugins/Cargo.toml", '[workspace]\n[workspace.dependencies]\nsunbird-sdk = { path = "../crates/sdk" }\n')
        self.write("crates/sdk/Cargo.toml", Path("crates/sdk/Cargo.toml").read_text()
                   + '\n[dependencies]\nsunbird-sdk-macros = { path = "../sdk-macros" }\n')
        registry = '''[[package]]
name = "other"
version = "0.9.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

'''
        sdk = ''.join(f'[[package]]\nname = "{name}"\nversion = "0.9.0"\n\n'
                      for name in ("sunbird-sdk", "sunbird-sdk-macros"))
        self.write("Cargo.lock", "version = 4\n\n" + registry + sdk)
        self.write("plugins/Cargo.lock", "version = 4\n\n" + registry + sdk
                   + '[[package]]\nname = "sample"\nversion = "0.9.0"\n')
        self.git("add", ".")
        self.git("commit", "-qm", "version common ancestor")
        ancestor = self.git("rev-parse", "HEAD")
        self.git("branch", "version-upstream")
        # Preserve a distinct fork source edit in the final merge.
        self.write("fork-source", "fork custom feature")
        self.git("add", ".")
        self.git("commit", "-qm", "fork customization")
        base = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "version-upstream")
        return ancestor, base

    def bump_workspace_versions(self, old="0.9.0", new="0.9.1"):
        for path in self.VERSION_FILES:
            text = Path(path).read_text()
            if path == "Cargo.toml":
                text = text.replace(f'version = "{old}"', f'version = "{new}"')
            else:
                for name in ("sunbird-sdk", "sunbird-sdk-macros"):
                    text = text.replace(f'name = "{name}"\nversion = "{old}"',
                                        f'name = "{name}"\nversion = "{new}"')
            self.write(path, text)

    def version_candidate(self, base):
        self.git("add", ".")
        self.git("commit", "-qm", "upstream version")
        source = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        candidate, conflicts = sync.prepare_merge(base, source)
        self.assertEqual(conflicts, [])
        self.assertIsNotNone(candidate)
        return source, candidate

    def test_pure_upstream_version_change_needs_no_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("plugins/sample/src/display.rs", "ordinary upstream UI")
        source, candidate = self.version_candidate(base)
        self.assertEqual(Path("fork-source").read_text(), "fork custom feature")
        self.assertIn('name = "other"\nversion = "0.9.0"',
                      Path("Cargo.lock").read_text())
        self.assertIn('name = "sample"\nversion = "0.9.0"',
                      Path("plugins/Cargo.lock").read_text())
        self.assertEqual(sync.review_paths(base, source, candidate), [])

    def test_pure_version_change_preserves_independent_fork_manifest_edits(self):
        _, base = self.version_fixture()
        self.git("checkout", "-q", "main")
        self.write("Cargo.toml", Path("Cargo.toml").read_text() + "\n# fork-only comment\n")
        self.git("commit", "-qam", "fork manifest customization")
        base = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "version-upstream")
        self.bump_workspace_versions()
        source, candidate = self.version_candidate(base)
        self.assertIn("# fork-only comment", Path("Cargo.toml").read_text())
        self.assertEqual(sync.review_paths(base, source, candidate), [])

    def test_mixed_version_and_dependency_changes_need_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("Cargo.toml", Path("Cargo.toml").read_text().replace('external = "1"', 'external = "2"'))
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_mixed_version_and_lock_changes_need_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("Cargo.lock", Path("Cargo.lock").read_text().replace(
            'name = "other"\nversion = "0.9.0"', 'name = "other"\nversion = "0.9.1"'))
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_invalid_toml_version_needs_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("Cargo.toml", Path("Cargo.toml").read_text().replace(
            'version = "0.9.1"', 'version = "0.9.1"\nversion = "0.9.1"'))
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_missing_version_lock_change_needs_review(self):
        _, base = self.version_fixture()
        old_lock = Path("plugins/Cargo.lock").read_text()
        self.bump_workspace_versions()
        self.write("plugins/Cargo.lock", old_lock)
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), {"Cargo.toml", "Cargo.lock"})

    def test_version_only_change_does_not_exempt_other_sensitive_paths(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("crates/hook/src/lib.rs", "sensitive source")
        self.write("crates/sdk/Cargo.toml", Path("crates/sdk/Cargo.toml").read_text()
                   + '\n[build-dependencies]\nhelper = "1"\n')
        source, candidate = self.version_candidate(base)
        paths = sync.review_paths(base, source, candidate)
        self.assertIn("crates/hook/src/lib.rs", paths)
        self.assertIn("crates/sdk/Cargo.toml", paths)

    def test_fork_version_divergence_conflicts_are_not_resolved(self):
        _, base = self.version_fixture()
        self.git("checkout", "-q", "main")
        self.bump_workspace_versions(new="0.9.2")
        self.git("commit", "-qam", "fork divergence")
        base = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "version-upstream")
        self.bump_workspace_versions()
        self.git("commit", "-qam", "upstream version")
        source = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        candidate, conflicts = sync.prepare_merge(base, source)
        self.assertIsNone(candidate)
        self.assertIn("Cargo.toml", conflicts)

    def test_invalid_version_advance_needs_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions(new="0.8.0")
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_version_file_mode_change_needs_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        Path("Cargo.toml").chmod(0o755)
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_merged_tree_version_tampering_needs_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        source, candidate = self.version_candidate(base)
        self.write("Cargo.toml", Path("Cargo.toml").read_text() + "\n[patch.crates-io]\nother = { path = 'local' }\n")
        self.git("add", "Cargo.toml")
        tree = self.git("write-tree")
        tampered = self.git("commit-tree", tree, "-p", base, "-p", source, "-m", "tampered")
        self.assertEqual(set(sync.review_paths(base, source, tampered)), set(self.VERSION_FILES))


    def test_version_sync_promotes_exact_tested_merge_without_pr(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        source, candidate = self.version_candidate(base)
        remote = Path(self.tmp.name) / "version-stage.git"
        self.git("init", "--bare", "-q", str(remote))
        self.git("remote", "add", "origin", str(remote))
        self.git("push", "-q", "origin", f"{base}:refs/heads/main")
        with (patch.object(sync, "wait_for_validation") as wait,
              patch.object(sync, "gh", return_value="") as gh):
            sync.route_candidate(base, source, candidate, [], dict(os.environ))
        staged = f"sync/validated/{base}-{source}"
        wait.assert_called_once_with(staged, candidate)
        self.assertEqual(sync.remote_tip("refs/heads/main"), candidate)
        self.assertEqual(sync.remote_tip("refs/heads/" + staged), candidate)
        self.assertEqual(len(gh.call_args_list), len(sync.VALIDATION))
        self.assertTrue(all(call.args[:2] == ("workflow", "run") for call in gh.call_args_list))

    def test_version_looks_pure_but_non_boolean_inheritance_needs_review(self):
        _, base = self.version_fixture(inherited="1")
        self.bump_workspace_versions()
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_altered_but_valid_toml_representation_needs_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("Cargo.toml", Path("Cargo.toml").read_text().replace(
            'version = "0.9.1"', 'version = "0.9.1" # extra edit'))
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_partial_plugin_sdk_lock_bump_needs_review(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("plugins/Cargo.lock", Path("plugins/Cargo.lock").read_text().replace(
            'name = "sunbird-sdk-macros"\nversion = "0.9.1"',
            'name = "sunbird-sdk-macros"\nversion = "0.9.0"'))
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_independent_plugin_version_is_not_workspace_version(self):
        _, base = self.version_fixture()
        self.bump_workspace_versions()
        self.write("plugins/Cargo.lock", Path("plugins/Cargo.lock").read_text().replace(
            'name = "sample"\nversion = "0.9.0"', 'name = "sample"\nversion = "0.9.1"'))
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

    def test_fork_already_bumped_version_still_requires_review(self):
        _, base = self.version_fixture()
        self.git("checkout", "-q", "main")
        self.bump_workspace_versions()
        self.git("commit", "-qam", "fork independently advances")
        base = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "version-upstream")
        self.bump_workspace_versions()
        source, candidate = self.version_candidate(base)
        self.assertEqual(set(sync.review_paths(base, source, candidate)), set(self.VERSION_FILES))

if __name__ == "__main__":
    unittest.main()
