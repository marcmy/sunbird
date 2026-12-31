#!/usr/bin/env bash
# SPDX-License-Identifier: EUPL-1.2
# Verify the standalone source patch against an explicitly cloned upstream revision.
set -euo pipefail
if [ "$#" -ne 1 ]; then
  printf '%s\n' "Usage: bash $0 PATH_TO_EXTERNAL_PLUGINS_CHECKOUT" >&2
  exit 2
fi
revision=ef57c7f7744c637b976e58d0d855158c0d5931a9
repo="$(cd -- "$1" && pwd)"
here="$(cd -- "$(dirname -- "$0")" && pwd)"
test "$(git -C "$repo" rev-parse HEAD)" = "$revision"
temp="$(mktemp -d)"
trap 'rm -rf -- "$temp"' EXIT
# git archive selects only the pinned public source, ignoring local uncommitted changes.
git -C "$repo" archive "$revision" | tar -xf - -C "$temp"
(
  cd "$temp"
  git apply --check "$here/message-logger-retention.patch"
  git apply "$here/message-logger-retention.patch"
  rustc +stable --edition 2024 --test message-logger/src/history_queue.rs -o history-queue-tests
  ./history-queue-tests
  PYTHONDONTWRITEBYTECODE=1 python3 "$here/test-message-logger-retention.py" .
)
