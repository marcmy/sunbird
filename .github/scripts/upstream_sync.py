#!/usr/bin/env python3
# SPDX-License-Identifier: EUPL-1.2
"""Stage a clean upstream merge for source-only CI; never overwrite a reviewed PR."""
import copy
import json
import os
import re
import subprocess
import sys
import time
import tomllib

REPO = "marcmy/sunbird"
BASE_REF = "refs/heads/main"
UPSTREAM_URL = "https://github.com/sunbird-tools/sunbird.git"
UPSTREAM_REF = "refs/heads/main"
PROTECTED_PATHS = (".github", ".gitleaksignore", ".gitleaks.toml")
# Security-sensitive surfaces are review-only regardless of merge cleanliness.
# Broad paths are intentional; this is a safety filter, not a security audit.
REVIEW_PREFIXES = (
    ".cargo/", "crates/loader/", "crates/inject/", "crates/hook/",
    "crates/sigs/", "crates/sigscan/", "crates/patcher/",
    "crates/patcher-web/", "crates/plugin-harness/", "crates/plugin-pack/",
    "crates/stand-in/", "crates/stand-in-demo/", "frida/", "nix/", "web/tools/",
    "tools/", "scripts/",
)
REVIEW_FILES = (
    "cargo.toml", "cargo.lock", "flake.nix", "flake.lock", "crates/platform.rs",
    ".gitleaksignore", ".gitleaks.toml",
    "crates/runtime/src/lib.rs", "crates/runtime-mobile/src/lib.rs",
    "crates/runtime-desktop/src/lib.rs", "crates/runtime/src/platform.rs",
    "scripts/sunbird-linux.sh", "scripts/sunbird-macos.sh",
    "scripts/phoenix.nu", "scripts/site.nu", "web/discord.json",
)
REVIEW_TERMS = (
    "access", "auth", "credential", "entitle", "keychain",
    "launcher", "license", "loader", "locator", "permission", "premium",
    "privilege", "security", "signature", "signing", "unlock", "staff", "membership",
    "install", "release", "publish", "deploy", "distribut", "update",
    "gitleaks", "zizmor", "codeql", "audit",
)
VALIDATION = {
    "fork-source-ci.yml": ("Source checks", "Windows x64 source checks"),
    "fork-security.yml": ("Dependency audit", "Workflow and secret scan"),
    "codeql.yml": ("Analyze (rust)", "Analyze (actions)", "Analyze (javascript-typescript)", "Analyze (python)"),
    "sync-tests.yml": ("Upstream sync tests",),
    "update-core.yml": ("Synthetic update core (ubuntu-latest)", "Synthetic update core (windows-latest)"),
    "wasm-profile-checks.yml": ("WASM profile source checks",),
    "windows-performance.yml": ("Windows performance source checks",),
}
GIT_ARGS = (
    "-c", "core.hooksPath=/dev/null",
    "-c", "core.fsmonitor=false",
    "-c", "core.attributesFile=/dev/null",
    "-c", "filter.lfs.process=",
    "-c", "filter.lfs.smudge=",
    "-c", "filter.lfs.clean=",
    "-c", "filter.lfs.required=false",
    "-c", "credential.helper=",
    "-c", "http.extraheader=",
    "-c", "http.https://github.com/.extraheader=",
    "-c", "protocol.ext.allow=never",
    "-c", "submodule.recurse=false",
    "-c", "fetch.recurseSubmodules=false",
)
PUSH_ARGS = (
    "-c", "credential.helper=!gh auth git-credential",
    "push", "origin",
)
ENV_ALLOW = (
    "PATH", "HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "LC_CTYPE",
    "TMPDIR", "TMP", "TEMP", "GIT_AUTHOR_DATE", "GIT_COMMITTER_DATE",
)

def command_env(env=None, authenticated=False):
    original = os.environ if env is None else env
    clean = {key: original[key] for key in ENV_ALLOW if key in original}
    clean.update({
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_SYSTEM": "/dev/null",
        "GIT_ATTR_NOSYSTEM": "1",
        "GIT_LFS_SKIP_SMUDGE": "1",
        "GIT_TERMINAL_PROMPT": "0",
    })
    if authenticated and original.get("GH_TOKEN"):
        clean["GH_TOKEN"] = original["GH_TOKEN"]
        clean["GH_PROMPT_DISABLED"] = "1"
    return clean

def git_output(*args, env=None, authenticated=False, text=True):
    return subprocess.check_output(["git", *GIT_ARGS, *args], text=text,
        env=command_env(env, authenticated))

def git_process(*args, env=None, **kwargs):
    return subprocess.run(["git", *GIT_ARGS, *args], env=command_env(env), **kwargs)

def git(*args, env=None):
    return git_output(*args, env=env).strip()

def push(commit, ref, env=None):
    git_output(*PUSH_ARGS, f"{commit}:{ref}", env=env, authenticated=True)

def gh(*args, env=None):
    return subprocess.check_output(["gh", *args], text=True,
        env=command_env(env, authenticated=True)).strip()

def validate_git_config():
    # Checkout is from the trusted fork base. Incoming attributes can select
    # preconfigured filters/drivers, so refuse executable local configuration
    # rather than invoking it on any candidate path. LFS is explicitly disabled.
    result = git_process("config", "--includes", "--name-only", "--get-regexp",
        r"^(filter\.|merge\..*\.driver$|diff\..*\.(command|textconv)$|diff\.external$|url\..*\.(insteadof|pushinsteadof)$)",
        capture_output=True, text=True, check=False)
    if result.returncode not in (0, 1):
        raise RuntimeError("Cannot inspect effective Git configuration.")
    harmless = {"filter.lfs.process", "filter.lfs.smudge", "filter.lfs.clean", "filter.lfs.required"}
    if any(key.casefold() not in harmless for key in result.stdout.splitlines()):
        raise RuntimeError("Executable Git configuration present; refuse candidate operations.")

def note(message):
    print(message, flush=True)

def remote_tip(ref):
    result = git("ls-remote", "--heads", "origin", ref)
    return result.split()[0] if result else None

def exists(revision, path):
    return git_process(
        "cat-file", "-e", f"{revision}:{path}",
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
    validate_git_config()
    git_process("merge", "--no-edit", "--no-commit", "--no-ff", source, check=False)
    if git("rev-parse", "--verify", "MERGE_HEAD") != source:
        raise RuntimeError("Merge did not enter the expected state.")
    preserve_automation(base)
    conflict_raw = git_output("diff", "--name-only", "--diff-filter=U", "-z", text=False)
    conflicts = os.fsdecode(conflict_raw).split("\0")[:-1]
    if conflicts:
        git("merge", "--abort")
        return None, conflicts
    git("-c", "commit.gpgsign=false", "commit", "--no-edit")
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
    validate_git_config()
    git("checkout", "--detach", source)
    preserve_automation(base)
    timestamp = git("show", "-s", "--format=%cI", source)
    env = {**os.environ, "GIT_AUTHOR_DATE": timestamp, "GIT_COMMITTER_DATE": timestamp}
    diff = git_process("diff", "--cached", "--quiet", check=False)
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
    result = gh("api", "--paginate", "--jq", f".{field}[]" if field else ".[]", endpoint, *args)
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

def changed_paths(before, after):
    raw = git_output("diff", "--name-only", "--no-renames", "-z", before, after, "--", text=False)
    return os.fsdecode(raw).split("\0")[:-1]

def is_review_path(path):
    lowered = path.casefold()
    # Upstream automation is never taken into the candidate.
    if lowered == ".github" or lowered.startswith(".github/"):
        return False
    components = lowered.split("/")
    words = re.split(r"[^a-z0-9]+", lowered)
    return (lowered in REVIEW_FILES
            or "gate" in words or "gatekeeper" in words
            or lowered.startswith(REVIEW_PREFIXES)
            or components[-1] in ("build.rs", "cargo.toml", "cargo.lock", ".gitattributes", ".gitmodules",
                                  "rust-toolchain", "rust-toolchain.toml", "rustfmt.toml", ".rustfmt.toml",
                                  "pyproject.toml", "package.json", "package-lock.json", "pnpm-lock.yaml",
                                  "yarn.lock", "makefile", "justfile", "cmakelists.txt", "build.ninja",
                                  "test.rs", "tests.rs", "fixture.rs", "fixtures.rs",
                                  "clippy.toml", ".clippy.toml", ".tombi.toml", ".cade", ".coderabbit.yaml")
            or any(part in components for part in (".cargo", "tests", "test", "fixtures", "testdata",
                                                     "benches", "validation", "tooling"))
            or components[-1].startswith(("test_", "test-", "validate_", "validate-"))
            or any(term in lowered for term in REVIEW_TERMS))


# The only exception to manifest/lock review is a canonical, forward-only
# workspace SemVer bump. Both the upstream change and the merged result must
# be exactly the same version substitution, not a dependency refresh.
VERSION_FILES = frozenset(("Cargo.toml", "Cargo.lock", "plugins/Cargo.lock"))
SDK_PACKAGES = frozenset(("sunbird-sdk", "sunbird-sdk-macros"))
SEMVER = re.compile(r"(?:0|[1-9][0-9]{0,5})\.(?:0|[1-9][0-9]{0,5})\.(?:0|[1-9][0-9]{0,5})")
MAX_TOML_BYTES = 2 * 1024 * 1024

def regular_toml(revision, path):
    # Inspect Git objects, not the checked-out working tree. Reject symlinks,
    # executable files, gitlinks, missing files and unexpected object modes.
    raw = git_output("ls-tree", "-z", revision, "--", path, text=False)
    entry = re.fullmatch(rb"100644 blob ([0-9a-f]{40}|[0-9a-f]{64})\t"
                         + re.escape(path.encode("utf-8")) + b"\0", raw)
    if not entry:
        raise ValueError(f"Not an ordinary tracked TOML file: {path}")
    oid = entry[1].decode("ascii")
    if int(git("cat-file", "-s", oid)) > MAX_TOML_BYTES:
        raise ValueError("Unexpectedly large TOML file.")
    blob = git_output("cat-file", "blob", oid, text=False)
    return blob, tomllib.loads(blob.decode("utf-8"))

def workspace_members(revision, manifest):
    paths = manifest["workspace"]["members"]
    if not isinstance(paths, list) or not 0 < len(paths) <= 128:
        raise ValueError("Expected explicit workspace member paths.")
    names = {}
    for path in paths:
        if not isinstance(path, str) or not re.fullmatch(r"crates/[a-z0-9][a-z0-9_-]*", path):
            raise ValueError("Unexpected workspace member path or wildcard.")
        _, member = regular_toml(revision, path + "/Cargo.toml")
        package = member["package"]
        name = package["name"]
        if (not isinstance(name, str) or not re.fullmatch(r"[a-zA-Z0-9_-]+", name)
                or not isinstance(package["version"], dict)
                or set(package["version"]) != {"workspace"}
                or package["version"]["workspace"] is not True
                or name in names):
            raise ValueError("Expected distinct version-inheriting workspace packages.")
        names[name] = path
    if names.get("sunbird-sdk") != "crates/sdk" or names.get("sunbird-sdk-macros") != "crates/sdk-macros":
        raise ValueError("Unexpected SDK workspace layout.")
    # The plugin workspace uses only these two known local SDK packages from
    # the app workspace. Independent plugin versions are untouched.
    _, plugins = regular_toml(revision, "plugins/Cargo.toml")
    if plugins["workspace"]["dependencies"]["sunbird-sdk"] != {"path": "../crates/sdk"}:
        raise ValueError("Unexpected plugin SDK dependency.")
    _, sdk = regular_toml(revision, "crates/sdk/Cargo.toml")
    if sdk["dependencies"]["sunbird-sdk-macros"] != {"path": "../sdk-macros"}:
        raise ValueError("Unexpected SDK macros dependency.")
    return names

def version_line(version):
    return f'version = "{version}"\n'.encode("ascii")

def manifest_version_only(before, after, old, new):
    before_blob, before_doc = before
    after_blob, after_doc = after
    expected_doc = copy.deepcopy(before_doc)
    expected_doc["workspace"]["package"]["version"] = new
    if expected_doc != after_doc:
        return False
    # Byte identity outside the single canonical version line is a second,
    # independent check. Parsed TOML equality alone must not allow hidden edits
    # or alternative representations.
    inside = False
    matches = 0
    lines = before_blob.splitlines(keepends=True)
    for i, line in enumerate(lines):
        if line.startswith(b"["):
            inside = line == b"[workspace.package]\n"
        if inside and line == version_line(old):
            lines[i] = version_line(new)
            matches += 1
    return matches == 1 and b"".join(lines) == after_blob

def lock_version_only(before, after, names, old, new, plugin_lock):
    before_blob, before_doc = before
    after_blob, after_doc = after
    packages = before_doc["package"]
    if before_doc["version"] != 4 or not isinstance(packages, list):
        return False
    expected_doc = copy.deepcopy(before_doc)
    chunks = re.split(rb"(?m)^\[\[package\]\]\n", before_blob)
    if len(chunks) != len(packages) + 1:
        return False
    # A lock's source-less packages are local path/workspace crates. Require
    # the complete set on the root lock; the plugin lock may also contain
    # independent plugin crates, which must not acquire the workspace version.
    local_names = set()
    targets = SDK_PACKAGES if plugin_lock else set(names)
    changed = set()
    for i, package in enumerate(packages):
        name = package["name"]
        if not isinstance(name, str) or not re.fullmatch(r"[a-zA-Z0-9_-]+", name):
            return False
        if "source" in package:
            continue
        if name in local_names:
            return False
        local_names.add(name)
        if name not in targets:
            continue
        if package["version"] != old:
            return False
        chunk = chunks[i + 1]
        # Keep the generated lock format and all other record bytes intact.
        if (chunk.count(f'name = "{name}"\n'.encode("ascii")) != 1
                or len(re.findall(rb"(?m)^" + re.escape(version_line(old)), chunk)) != 1):
            return False
        chunks[i + 1] = re.sub(rb"(?m)^" + re.escape(version_line(old)),
                               lambda _: version_line(new), chunk)
        expected_doc["package"][i]["version"] = new
        changed.add(name)
    if changed != targets:
        return False
    if plugin_lock:
        if local_names.intersection(names) != SDK_PACKAGES:
            return False
    elif local_names != set(names):
        return False
    expected_blob = b"[[package]]\n".join(chunks)
    return expected_doc == after_doc and expected_blob == after_blob

def pure_version_transition(before, after):
    # Any parsing, topology, layout, type, mode or exact-byte uncertainty
    # leaves the original review requirement in place.
    try:
        manifests = regular_toml(before, "Cargo.toml"), regular_toml(after, "Cargo.toml")
        old, new = (doc["workspace"]["package"]["version"] for _, doc in manifests)
        if (not isinstance(old, str) or not isinstance(new, str)
                or not SEMVER.fullmatch(old) or not SEMVER.fullmatch(new)
                or tuple(map(int, old.split("."))) >= tuple(map(int, new.split(".")))):
            return None
        if not manifest_version_only(*manifests, old, new):
            return None
        names = workspace_members(before, manifests[0][1])
        if workspace_members(after, manifests[1][1]) != names:
            return None
        for path in ("Cargo.lock", "plugins/Cargo.lock"):
            if not lock_version_only(regular_toml(before, path), regular_toml(after, path),
                                     names, old, new, path == "plugins/Cargo.lock"):
                return None
        return old, new
    except (subprocess.CalledProcessError, ValueError, KeyError, TypeError, AttributeError,
            RecursionError, OverflowError):
        return None

def review_paths(base, source, candidate):
    # Inspect both upstream's changed paths and the proposed merged tree.
    # Multiple merge bases and rename/delete paths are treated conservatively.
    common = git("merge-base", "--all", base, source).splitlines()
    if not common:
        raise RuntimeError("Unable to determine common ancestry for sensitive-path review.")
    changed = set(changed_paths(base, candidate))
    for ancestor in common:
        changed.update(changed_paths(ancestor, source))
    sensitive = {path for path in changed if is_review_path(path)}
    # Multiple merge bases and other sensitive changes retain review. An
    # independently bumped fork (or a tampered merged version) cannot match
    # the exact old/new transition in both trees.
    if sensitive == VERSION_FILES and len(common) == 1:
        upstream_version = pure_version_transition(common[0], source)
        if upstream_version is not None and pure_version_transition(base, candidate) == upstream_version:
            sensitive.difference_update(VERSION_FILES)
    return sorted(sensitive)

def publish(candidate, base, ref):
    if remote_tip(ref) != base:
        raise RuntimeError("Main advanced during validation; retry from its new tip.")
    # Git rejects concurrent non-fast-forward updates. Never force, never
    # bypass a repository rule, and never recreate the validated merge.
    push(candidate, ref)
    if remote_tip(ref) != candidate:
        raise RuntimeError("Main did not retain the validated SHA; inspect its current tip.")

def stage(candidate, base, source, env):
    ref = f"refs/heads/sync/validated/{base}-{source}"
    expected_tree = git("rev-parse", f"{candidate}^{{tree}}")
    verify_candidate(candidate, base, source, expected_tree)
    if review_paths(base, source, candidate):
        raise RuntimeError("Security-sensitive source changes require draft review, not staging.")
    existing = remote_tip(ref)
    if existing:
        git("fetch", "--no-tags", "origin", ref)
        candidate = git("rev-parse", "FETCH_HEAD")
        if candidate != existing:
            raise RuntimeError("Validation ref changed during fetch.")
        verify_candidate(candidate, base, source, expected_tree)
    else:
        push(candidate, ref, env)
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
        push(candidate, ref, env)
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

def open_review_pr(base, source, candidate, paths, env):
    branch = f"upstream-review/main/{source}-{base}"
    ref = f"refs/heads/{branch}"
    tree = git("rev-parse", f"{candidate}^{{tree}}")
    verify_candidate(candidate, base, source, tree)
    previous = remote_tip(ref)
    if previous:
        git("fetch", "--no-tags", "origin", ref)
        existing = git("rev-parse", "FETCH_HEAD")
        if existing != previous:
            raise RuntimeError("Review ref changed during fetch.")
        # Resume a partial run only if it is exactly the same merge tree and
        # parents. Never overwrite a maintainer's edits.
        verify_candidate(existing, base, source, tree)
        candidate = existing
    else:
        push(candidate, ref, env)
    if remote_tip(ref) != candidate:
        raise RuntimeError("Review ref changed.")
    body = (
        f"Upstream sunbird-tools/sunbird@{source} merges cleanly into main@{base}, "
        "but changes sensitive source paths. This PR is review-only; the sync did not promote it.\n\n"
        "Sensitive changed paths (JSON escaped):\n\n"
        + "".join(f"    {json.dumps(path)}\n" for path in paths)
        + "\nKeep the approved security and access behavior intact. Review independently, "
          "with source-only CI. No packaging, installation, or release is performed."
    )
    note(gh("pr", "create", "--repo", REPO, "--base", "main", "--head", branch,
            "--draft", "--title", "Review security-sensitive upstream changes", "--body", body, env=env))
    for identifier in get_workflow_ids().values():
        gh("workflow", "run", str(identifier), "--repo", REPO, "--ref", branch)

def route_candidate(base, source, candidate, conflicts, env):
    if conflicts:
        open_conflict_pr(base, source, conflicts, env)
        return
    sensitive = review_paths(base, source, candidate)
    if sensitive:
        open_review_pr(base, source, candidate, sensitive, env)
        return
    candidate = stage(candidate, base, source, env)
    publish(candidate, base, BASE_REF)
    note("Promoted exact validated merge " + candidate)
    # A GITHUB_TOKEN push does not start push workflows. Refresh only source-only
    # checks on main; no publication, deployment, or installation workflow.
    for workflow in VALIDATION:
        gh("workflow", "run", workflow, "--repo", REPO, "--ref", "main")
    # Keep validation refs for audit/retry.

def existing_review(base, source):
    prefixes = ("upstream-conflict/main/", "upstream-review/main/")
    endpoint = f"repos/{REPO}/pulls"
    def own(pr):
        return (pr["head"].get("repo") or {}).get("full_name", "").casefold() == REPO.casefold()
    opened = paged_records(endpoint, None, "--method", "GET",
        "-f", "state=open", "-f", "base=main", "-f", "per_page=100")
    for pr in opened:
        if own(pr) and pr["head"]["ref"].startswith(prefixes):
            return pr
    # A closed, unmerged deterministic PR is a rejected or held sync. Don't
    # recreate it until a new base/source pair changes the branch identity.
    for prefix in prefixes:
        branch = f"{prefix}{source}-{base}"
        history = paged_records(endpoint, None, "--method", "GET",
            "-f", "state=all", "-f", "base=main", "-f", f"head=marcmy:{branch}",
            "-f", "per_page=100")
        for pr in history:
            if own(pr) and pr["head"]["ref"] == branch and (
                pr["state"] == "open" or (pr["state"] == "closed" and not pr["merged_at"])
            ):
                return pr
    return None

def main():
    if os.environ.get("GITHUB_REPOSITORY") != REPO or os.environ.get("GITHUB_REF") != BASE_REF:
        raise RuntimeError("Sync runs only on the canonical fork main.")
    if os.environ.get("SYNC_ENABLED") != "true":
        raise RuntimeError("Sync is not enabled by the repository owner.")
    if not os.environ.get("GH_TOKEN"):
        raise RuntimeError("Sync requires the repository-scoped GITHUB_TOKEN.")
    stage_env = os.environ.copy()
    validate_git_config()
    urls = [git("remote", "get-url", "--all", "origin").splitlines(),
            git("remote", "get-url", "--push", "--all", "origin").splitlines()]
    canonical = ("https://github.com/marcmy/sunbird", "https://github.com/marcmy/sunbird.git")
    if any(len(group) != 1 or group[0] not in canonical for group in urls):
        raise RuntimeError("Origin must be the single canonical public HTTPS fork.")
    git("config", "--local", "user.name", "github-actions[bot]")
    git("config", "--local", "user.email", "41898282+github-actions[bot]@users.noreply.github.com")
    base = git("rev-parse", "HEAD")
    if base != os.environ.get("GITHUB_SHA"):
        raise RuntimeError("Checkout is not the workflow event commit.")
    if remote_tip(BASE_REF) != base:
        raise RuntimeError("Main advanced before sync.")
    git("fetch", "--no-tags", UPSTREAM_URL, UPSTREAM_REF)
    source = git("rev-parse", "FETCH_HEAD")
    if git_process("merge-base", "--is-ancestor", source, base, check=False).returncode == 0:
        note("Main already contains upstream.")
        return
    existing = existing_review(base, source)
    if existing:
        note(f"Existing upstream review PR #{existing['number']} remains untouched; "
             "a closed-unmerged review is held until the base/upstream pair changes.")
        return
    candidate, conflicts = prepare_merge(base, source)
    route_candidate(base, source, candidate, conflicts, stage_env)

if __name__ == "__main__":
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError, KeyError, ValueError) as error:
        print(f"Sync stopped: {error}", file=sys.stderr)
        sys.exit(1)
