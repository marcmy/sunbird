#!/usr/bin/env bash
# SPDX-License-Identifier: EUPL-1.2
# Test only the two changed non-native plugins from external catalog PR #10.
# This verifies the check-only catalog pin and never packs/distributes plugins.
set -euo pipefail
repo="$(git rev-parse --show-toplevel)"
cd "$repo"
revision=ef57c7f7744c637b976e58d0d855158c0d5931a9
temp="$(mktemp -d)"
trap 'rm -rf -- "$temp"' EXIT

# Public immutable commit; never reuse a checkout's hooks or credentials.
git -c core.hooksPath=/dev/null init -q "$temp/catalog"
GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 \
  git -C "$temp/catalog" -c core.hooksPath=/dev/null -c credential.helper= \
  -c protocol.ext.allow=never fetch --depth=1 --no-tags \
  https://github.com/sunbird-tools/plugins.git "$revision"
test "$(git -C "$temp/catalog" rev-parse FETCH_HEAD)" = "$revision"
# The fixture script uses only HEAD and git archive. Avoid checking out the
# external tree (and running any checkout filters) altogether.
git -C "$temp/catalog" -c core.hooksPath=/dev/null update-ref --no-deref HEAD "$revision"
test "$(git -C "$temp/catalog" rev-parse HEAD)" = "$revision"

# Do not accept a changed repair or fixture without an explicit review.
printf '%s  %s\n' \
  a2de387f25c673cd02f5ffd2c8401202faa18db96acf1b7883d8eeeb962934bb scripts/message-logger-retention.patch \
  84148690900c622eba399ab40c4f69482acf60dacf49710a7ae9b9beed0bb7d7 scripts/test-message-logger-retention.py \
  | sha256sum --check

# Direct Rust queue/helper tests and synthetic SQLite fixtures from the
# pinned external archive. GitHub's Linux runner has rustup's stable toolchain.
bash scripts/check-message-logger-retention.sh "$temp/catalog"

# For compatibility, use the *current checked-out* SDK, exactly like the
# external catalog's Nix test workspace, but with only the two non-native
# changed plugins. No actual host crate is built or client launched.
mkdir "$temp/external" "$temp/host"
git -C "$temp/catalog" archive "$revision" message-logger role-color-everywhere \
  | tar -xf - -C "$temp/external"
git -C "$temp/external" apply --check "$repo/scripts/message-logger-retention.patch"
git -C "$temp/external" apply "$repo/scripts/message-logger-retention.patch"
# Build only the patch-only Nix derivation used as the external tests' input.
# Compare its result with the independently hashed Git archive and exact patch.
nix eval --no-update-lock-file --raw .#checks.x86_64-linux.external-catalog-patched-source.drvPath
printf '\n'
patched_source="$(nix build --no-update-lock-file --no-link --print-out-paths \
  .#checks.x86_64-linux.external-catalog-patched-source)"
test -d "$patched_source"
diff -r "$temp/external/message-logger" "$patched_source/message-logger"
diff -r "$temp/external/role-color-everywhere" "$patched_source/role-color-everywhere"
printf '%s\n' "Nix check-only patched source is byte-identical to the independent Git archive verification."

# A non-writing override of the prior catalog must be blocked by the
# reviewed-input guard rather than silently compiling a different catalog.
if nix eval --no-write-lock-file --override-input plugins \
  github:sunbird-tools/plugins/0d8cad249a7948523b84892d1156cf236e13f3eb \
  --raw .#checks.x86_64-linux.external-catalog-patched-source.drvPath \
  >"$temp/override.log" 2>&1; then
  echo "Unexpected acceptance of a different external catalog input" >&2
  exit 1
fi
grep -F "External catalog input does not match the reviewed locked revision and hash" "$temp/override.log"
git archive HEAD Cargo.toml Cargo.lock crates plugins wit \
  | tar -xf - -C "$temp/host"

# Add exactly the two local package entries to a TEMPORARY copy of the
# existing plugin lockfile so cargo can type-check --locked --offline
# without resolving new registry packages or rewriting any tracked file.
python3 - "$temp/host" "$temp/external" <<'PY'
from copy import deepcopy
from pathlib import Path
import shutil
import sys
import tomllib

host, external = map(Path, sys.argv[1:])
workspace = host / "plugins"
repo_dir = workspace / "repo"
repo_dir.mkdir()
packages = [
    ("message-logger", "0.6.0", "cdec3eb97afc9db66ec8cce32b023ae900bc2626"),
    ("role-color-everywhere", "0.3.0", "5ab005699dbdf9d6b1c1c9f0370e425c82cf2f05"),
]
members = [f"repo/{name}" for name, _, _ in packages]
expected_local_deps = {"sunbird-sdk": {"workspace": True}}

manifest_path = workspace / "Cargo.toml"
manifest = manifest_path.read_text()
manifest_before = tomllib.loads(manifest)
assert manifest.count("members  = [") == 1
assert manifest_before["workspace"]["dependencies"]["sunbird-sdk"] == {"path": "../crates/sdk"}
assert not set(members) & set(manifest_before["workspace"]["members"])
manifest_after = manifest.replace("members  = [", "members  = [\n" + "".join(
    f'  "{member}",\n' for member in members
).rstrip("\n"), 1)
parsed_manifest = tomllib.loads(manifest_after)
expected_manifest = deepcopy(manifest_before)
expected_manifest["workspace"]["members"] = members + expected_manifest["workspace"]["members"]
assert parsed_manifest == expected_manifest
manifest_path.write_text(manifest_after)

lock_path = workspace / "Cargo.lock"
lock = lock_path.read_text()
lock_before = tomllib.loads(lock)
assert len([p for p in lock_before["package"] if p["name"] == "sunbird-sdk"]) == 1
assert not any(p["name"] in {name for name, _, _ in packages} for p in lock_before["package"])
preamble, *sections = lock.split("[[package]]")
additions = []
for name, version, sdk_revision in packages:
    src = external / name
    assert not (src / "native").exists()
    assert all(not p.is_symlink() for p in src.rglob("*"))
    dst = repo_dir / name
    shutil.copytree(src, dst)
    manifest_path = dst / "Cargo.toml"
    manifest = manifest_path.read_text()
    manifest_before = tomllib.loads(manifest)
    assert manifest_before["package"]["name"] == name
    assert manifest_before["package"]["version"] == version
    assert manifest_before["dependencies"] == {"sunbird-sdk": {
        "git": "https://github.com/sunbird-tools/sunbird", "rev": sdk_revision,
    }}
    from_line = (
        'sunbird-sdk = { git = "https://github.com/sunbird-tools/sunbird", '
        f'rev = "{sdk_revision}" }}'
    )
    assert manifest.splitlines().count(from_line) == 1
    updated = manifest.replace(from_line, "sunbird-sdk = { workspace = true }", 1)
    expected_manifest = deepcopy(manifest_before)
    expected_manifest["dependencies"] = expected_local_deps
    assert tomllib.loads(updated) == expected_manifest
    manifest_path.write_text(updated)

    # Existing lock entries, versions, checksums and dependency lists are
    # preserved byte-for-byte; only two source-local packages are inserted.
    addition = {"name": name, "version": version, "dependencies": ["sunbird-sdk"]}
    section = f'\nname = "{name}"\nversion = "{version}"\ndependencies = [\n "sunbird-sdk",\n]\n\n'
    assert tomllib.loads("[[package]]" + section)["package"] == [addition]
    index = next((i for i, chunk in enumerate(sections)
                  if tomllib.loads("[[package]]" + chunk)["package"][0]["name"] > name),
                 len(sections))
    sections.insert(index, section)
    additions.append(addition)

lock_updated = preamble + "[[package]]".join([""] + sections)
lock_after = tomllib.loads(lock_updated)
assert [p for p in lock_after["package"] if p["name"] not in {a["name"] for a in additions}] == lock_before["package"]
assert [p for p in lock_after["package"] if p["name"] in {a["name"] for a in additions}] == additions
assert {k: v for k, v in lock_after.items() if k != "package"} == {k: v for k, v in lock_before.items() if k != "package"}
lock_path.write_text(lock_updated)
print("Only two external source packages added to temporary current-SDK workspace.")
PY

# The earlier plugin metadata step has already fetched the current locked
# dependencies. Only check the selected WASM crates; no plugin-pack, native
# shader library, loader, installer, release, or client execution.
lock_sha="$(sha256sum "$temp/host/plugins/Cargo.lock")"
nix develop --no-update-lock-file .#source-ci --command cargo check \
  --offline --locked --manifest-path "$temp/host/plugins/Cargo.toml" \
  --target wasm32-unknown-unknown -p message-logger -p role-color-everywhere
test "$(sha256sum "$temp/host/plugins/Cargo.lock")" = "$lock_sha"
printf '%s\n' "Pinned external source compatibility passed; native shader and distribution intentionally untested."
