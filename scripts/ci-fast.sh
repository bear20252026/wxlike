#!/usr/bin/env bash
# Local equivalent of the PR fast lane: format + lint only the packages that
# changed against origin/main (or main). Full workspace clippy belongs to the
# release/full tier, not to every local push.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

base="${CI_FAST_BASE:-}"
if [ -z "$base" ]; then
  for ref in origin/main main; do
    if git rev-parse --verify -q "$ref" >/dev/null; then
      base="$(git merge-base HEAD "$ref")"
      break
    fi
  done
fi
if [ -z "$base" ]; then
  base="$(git rev-list --max-parents=0 HEAD | tail -n 1)"
fi

changed="$(mktemp)"
trap 'rm -f "$changed"' EXIT
git diff --name-only "$base"...HEAD > "$changed"

if [ ! -s "$changed" ]; then
  echo "ci-fast: no changes against $base"
  exit 0
fi

if grep -qE '^(ci/|\.github/|\.githooks/)' "$changed"; then
  python3 -m unittest ci.jobs.tests.test_ci
fi

cargo fmt --check

selection="$(python3 ci/jobs/build/select_targets.py --changed-files-file "$changed" --base "$base" --head HEAD --json)"
packages="$(printf '%s' "$selection" | python3 -c '
import json, sys
for manifest in json.load(sys.stdin).get("packages", []):
    print(manifest)
')"

if [ -z "$packages" ]; then
  echo "ci-fast: no Rust package changes; skipping clippy"
  exit 0
fi

while IFS= read -r manifest; do
  [ -n "$manifest" ] || continue
  echo "::group::cargo clippy --manifest-path $manifest"
  cargo clippy --locked --manifest-path "$manifest" --all-targets -- -D warnings
  echo "::endgroup::"
done <<< "$packages"
