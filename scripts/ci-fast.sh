#!/usr/bin/env bash
# Local equivalent of the PR fast lane. Run before push to avoid a full
# CI round-trip for formatting, lint and CI-policy mistakes.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

python3 -m unittest ci.jobs.tests.test_ci
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
