#!/usr/bin/env bash
# scripts/release/version-lint.sh
#
# WxLike 版本单一真源校验入口（薄包装，逻辑在 version-lint.mjs）。
# 读根 VERSION + scripts/release/platforms.json，校验各版本源一致；
# 任一强制源不一致则 exit 1 并列出差异。只读，不改文件。
#
# 用法:
#   bash scripts/release/version-lint.sh [--root <repo-root>] [--json]
#
# 退出码: 0=通过; 1=不一致; 2=用法/环境错误。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if ! command -v node >/dev/null 2>&1; then
  echo "[FATAL] 未找到 node（version-lint 需要 Node.js >= 18）。" >&2
  exit 2
fi

exec node "$SCRIPT_DIR/version-lint.mjs" "$@"
