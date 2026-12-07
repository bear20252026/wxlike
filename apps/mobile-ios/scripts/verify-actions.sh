#!/usr/bin/env bash
# 静态核对 CoreGateway.dispatch 使用的 action id 与 crates/cmd 目录一致。
# 不编译 Swift；只做文本/JSON 静态检查。
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
cd "$REPO_ROOT"
python3 apps/mobile-ios/scripts/verify_actions.py
