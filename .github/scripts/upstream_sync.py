#!/usr/bin/env python3
# SPDX-License-Identifier: EUPL-1.2
"""Stage a clean upstream merge for source-only CI; never overwrite a reviewed PR."""
import json
import os
import subprocess
import sys
import time

REPO = "marcmy/sunbird"
BASE_REF = "refs/heads/main"
UPSTREAM_URL = "https://github.com/sunbird-tools/sunbird.git"
UPSTREAM_REF = "refs/heads/main"
PROTECTED_PATHS = (".github",)
VALIDATION = {
    "fork-source-ci.yml": ("Source checks", "Windows x64 source checks"),
    "fork-security.yml": ("Dependency audit", "Workflow and secret scan"),
    "codeql.yml": ("Analyze (rust)", "Analyze (actions)", "Analyze (javascript-typescript)", "Analyze (python)"),
    "sync-tests.yml": ("Upstream sync tests",),
}
PUSH_ARGS = (
    "-c", "http.https://github.com/.extraheader=",
    "-c", "credential.helper=",
    "-c", "credential.helper=!gh auth git-credential",
    "push", "origin",
)

def git(*args, env=None):
    return subprocess.check_output(["git", *args], text=True, env=env).strip()

def gh(*args, env=None):
    return subprocess.check_output(["gh", *args], text=True, env=env).strip()

def note(message):
    print(message, flush=True)

def remote_tip(ref):
    result = git("ls-remote", "--heads", "origin", ref)
    return result.split()[0] if result else None

def exists(revision, path):
    return subprocess.run(
        ["git", "cat-file", "-e", f"{revision}:{path}"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    ).returncode == 0

def preserve_automation(base):
    for path in PROTECTED_PATHS:
        git("rm", "-r", "-q", "-f", "--ignore-unmatch", "--", path)
        if exists(base, path):
            git("checkout", base, "--", path)
    git("diff", "--cached", "--exit-code", base, "--", *PROTECTED_PATHS)

def prepare_merge(base, source):
    if git("rev-parse", "HEAD") != base:
        raise RuntimeError("Unexpected base checkout.")
    subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "merge", "--no-edit",
                    "--no-commit", "--no-ff", source], check=False)
    if git("rev-parse", "--verify", "MERGE_HEAD") != source:
        raise RuntimeError("Merge did not enter the expected state.")
    preserve_automation(base)
    conflict_raw = subprocess.check_output(["git", "diff", "--name-only", "--diff-filter=U", "-z"])
    conflicts = os.fsdecode(conflict_raw).split("\0")[:-1]
    if conflicts:
        git("merge", "--abort")
        return None, conflicts
    git("-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", "commit", "--no-edit")
    candidate = git("rev-parse", "HEAD")
    verify_candidate(candidate, base, source, git("rev-parse", "HEAD^{tree}"))
    return candidate, []

def verify_candidate(candidate, base, source, expected_tree):
    if git("rev-list", "--parents", "-n", "1", candidate).split() != [candidate, base, source]:
        raise RuntimeError("Candidate must have the exact fork and upstream parents.")
    if git("rev-parse", f"{candidate}^{{tree}}") != expected_tree:
        raise RuntimeError("Candidate tree differs from the freshly merged tree.")
    git("diff", "--exit-code", base, candidate, "--", *PROTECTED_PATHS)

def conflict_candidate(base, source):
    # Use upstream as the parent, so GitHub itself shows the real conflicts.
    git("checkout", "--detach", source)
    preserve_automation(base)
    timestamp = git("show", "-s", "--format=%cI", source)
    env = {**os.environ, "GIT_AUTHOR_DATE": timestamp, "GIT_COMMITTER_DATE": timestamp}
    diff = subprocess.run(["git", "diff", "--cached", "--quiet"], check=False)
    if diff.returncode == 1:
        git("-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false", "commit",
            "-m", "Preserve fork automation for main", env=env)
    elif diff.returncode != 0:
        raise RuntimeError("Cannot inspect conflict candidate.")
    candidate = git("rev-parse", "HEAD")
    git("diff", "--exit-code", base, candidate, "--", *PROTECTED_PATHS)
    return candidate

def latest_run(pages, branch, sha, workflow_id, workflow):
    path = f".github/workflows/{workflow}"
    candidates = [run for page in pages for run in page["workflow_runs"]
                  if run["head_sha"] == sha and run["head_branch"] == branch
                  and run["event"] == "workflow_dispatch"
                  and run["workflow_id"] == workflow_id
                  and run["path"].split("@", 1)[0] == path
                  and (run.get("repository") or {}).get("full_name") == REPO
                  and (run.get("head_repository") or {}).get("full_name") == REPO]
    return max(candidates, key=lambda run: run["id"], default=None)

def job_state(jobs, required, run_id, sha):
    latest = {}
    for job in jobs:
        name = job["name"]
        if (name in required and job["run_id"] == run_id and job["head_sha"] == sha
                and (name not in latest or job["id"] > latest[name]["id"])):
            latest[name] = job
    pending, failed = [], []
    for name in required:
        job = latest.get(name)
        if not job or job["status"] != "completed":
            pending.append(name)
        elif job["conclusion"] != "success":
            failed.append(name)
    return pending, failed

def paged_records(endpoint, field, *args):
    # --jq emits one JSON object per record and works on older gh releases as
    # well as new ones. Avoid --slurp, which requires a newer gh.
    result = gh("api", "--paginate", "--jq", f".{field}[]", endpoint, *args)
    return [json.loads(line) for line in result.splitlines() if line.strip()]

def get_workflow_ids():
    identifiers = {}
    for workflow in VALIDATION:
        detail = json.loads(gh("api", f"repos/{REPO}/actions/workflows/{workflow}"))
        if detail["path"] != f".github/workflows/{workflow}" or detail["state"] != "active":
            raise RuntimeError(f"Trusted workflow {workflow} missing or inactive.")
        identifiers[workflow] = detail["id"]
    return identifiers

def workflow_run(workflow, identifier, branch, sha):
    runs = paged_records(f"repos/{REPO}/actions/workflows/{identifier}/runs", "workflow_runs",
        "--method", "GET", "-f", "event=workflow_dispatch", "-f", f"branch={branch}",
        "-f", f"head_sha={sha}", "-f", "per_page=100")
    return latest_run([{"workflow_runs": runs}], branch, sha, identifier, workflow)

def wait_for_validation(branch, sha, timeout=45*60, interval=30):
    deadline = time.monotonic() + timeout
    identifiers = get_workflow_ids()
    # Built-in GITHUB_TOKEN pushes suppress push events. Dispatch only
    # the trusted source workflows on the exact staged branch, resuming
    # previous launches for the same SHA when a run already exists.
    for workflow, identifier in identifiers.items():
        if not workflow_run(workflow, identifier, branch, sha):
            gh("workflow", "run", str(identifier), "--repo", REPO, "--ref", branch)
    while True:
        pending = []
        for workflow, required in VALIDATION.items():
            run = workflow_run(workflow, identifiers[workflow], branch, sha)
            if not run or run["status"] != "completed":
                pending.append(workflow)
                continue
            if run["conclusion"] != "success":
                raise RuntimeError(f"{workflow} failed on staged candidate.")
            # Successful workflows may contain skipped matrix jobs. Every named
            # source/security gate must independently finish with success.
            jobs = paged_records(
                f"repos/{REPO}/actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100",
                "jobs")
            missing, failed = job_state(jobs, required, run["id"], sha)
            if failed:
                raise RuntimeError(f"{workflow} unsuccessful required jobs: {failed}")
            pending.extend(missing)
        if not pending:
            note("All required dispatched workflows and jobs passed on " + sha)
            return
        if time.monotonic() >= deadline:
            raise RuntimeError(f"Timed out waiting for required validation: {pending}")
        note(f"Waiting for staged checks: {pending}")
        time.sleep(interval)

def publish(candidate, base, ref):
    if remote_tip(ref) != base:
        raise RuntimeError("Main advanced during validation; retry from its new tip.")
    # Git rejects concurrent non-fast-forward updates. Never force, never
    # bypass a repository rule, and never recreate the validated merge.
    git(*PUSH_ARGS, f"{candidate}:{ref}")
    if remote_tip(ref) != candidate:
        raise RuntimeError("Main did not retain the validated SHA; inspect its current tip.")

def stage(candidate, base, source, env):
    ref = f"refs/heads/sync/validated/{base}-{source}"
    expected_tree = git("rev-parse", f"{candidate}^{{tree}}")
    verify_candidate(candidate, base, source, expected_tree)
    existing = remote_tip(ref)
    if existing:
        git("fetch", "--no-tags", "origin", ref)
        candidate = git("rev-parse", "FETCH_HEAD")
        if candidate != existing:
            raise RuntimeError("Validation ref changed during fetch.")
        verify_candidate(candidate, base, source, expected_tree)
    else:
        git(*PUSH_ARGS, f"{candidate}:{ref}", env=env)
    if remote_tip(ref) != candidate:
        raise RuntimeError("Staged ref is not the expected commit.")
    wait_for_validation(ref.removeprefix("refs/heads/"), candidate)
    if remote_tip(ref) != candidate:
        raise RuntimeError("Validation ref changed during CI.")
    return candidate

def open_conflict_pr(base, source, conflicts, env):
    # Scope to existing same-repository PRs. Never replace a reviewed branch.
    branch = f"upstream-conflict/main/{source}-{base}"
    ref = f"refs/heads/{branch}"
    candidate = conflict_candidate(base, source)
    previous = remote_tip(ref)
    if previous and previous != candidate:
        raise RuntimeError("Conflict ref differs from generated commit; inspect it manually.")
    if not previous:
        git(*PUSH_ARGS, f"{candidate}:{ref}", env=env)
    if remote_tip(ref) != candidate:
        raise RuntimeError("Conflict ref changed.")
    body = (
        f"Upstream sunbird-tools/sunbird@{source} conflicts with fork main@{base}.\n\n"
        "Conflicting paths (JSON escaped):\n\n"
        + "".join(f"    {json.dumps(path)}\n" for path in conflicts)
        + "\nResolve on this branch and use Create Merge Commit to preserve upstream ancestry. "
          "Keep fork automation intact. Review source validation and any fork-specific behavior before merging."
    )
    note(gh("pr", "create", "--repo", REPO, "--base", "main", "--head", branch,
            "--draft", "--title", "Resolve upstream merge conflicts on main",
            "--body", body, env=env))
    # Bot PR creation/push suppresses ordinary push/PR events. Diagnostics on
    # the upstream-based head are useful, but NOT evidence of a resolved merge.
    # A maintainer must resolve the conflicts and review actual PR checks.
    for identifier in get_workflow_ids().values():
        gh("workflow", "run", str(identifier), "--repo", REPO, "--ref", branch)

def main():
    if os.environ.get("GITHUB_REPOSITORY") != REPO or os.environ.get("GITHUB_REF") != BASE_REF:
        raise RuntimeError("Sync runs only on the canonical fork main.")
    if os.environ.get("SYNC_ENABLED") != "true":
        raise RuntimeError("Sync is not enabled by the repository owner.")
    if not os.environ.get("GH_TOKEN"):
        raise RuntimeError("Sync requires the repository-scoped GITHUB_TOKEN.")
    stage_env = os.environ.copy()
    base = git("rev-parse", "HEAD")
    if remote_tip(BASE_REF) != base:
        raise RuntimeError("Main advanced before sync.")
    git("fetch", "--no-tags", UPSTREAM_URL, UPSTREAM_REF)
    source = git("rev-parse", "FETCH_HEAD")
    if subprocess.run(["git", "merge-base", "--is-ancestor", source, base], check=False).returncode == 0:
        note("Main already contains upstream.")
        return
    existing = json.loads(gh("pr", "list", "--repo", REPO, "--state", "open", "--base", "main",
                             "--limit", "100", "--json", "number,headRefName,isCrossRepository"))
    for pr in existing:
        if not pr["isCrossRepository"] and pr["headRefName"].startswith("upstream-conflict/main/"):
            note(f"Existing conflict PR #{pr['number']} remains untouched; rerun sync after review.")
            return
    candidate, conflicts = prepare_merge(base, source)
    if conflicts:
        open_conflict_pr(base, source, conflicts, stage_env)
        return
    candidate = stage(candidate, base, source, stage_env)
    publish(candidate, base, BASE_REF)
    note("Promoted exact validated merge " + candidate)
    # A GITHUB_TOKEN push does not start push workflows. Refresh only source-only
    # checks on main; no publication, deployment, or installation workflow.
    for workflow in VALIDATION:
        gh("workflow", "run", workflow, "--repo", REPO, "--ref", "main")
    # Keep validation refs for audit/retry. Cleanup and recurring sync activation
    # are deliberately separate decisions, not part of this initial workflow.

if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError, KeyError, ValueError) as error:
        print(f"Sync stopped: {error}", file=sys.stderr)
        sys.exit(1)
