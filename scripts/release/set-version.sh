#!/usr/bin/env bash
# scripts/release/set-version.sh
#
# WxLike 版本单一真源回写入口（薄包装，逻辑在 set-version.mjs）。
# 幂等改写各版本源，改完自动跑 version-lint.sh。不做任何 git 写操作。
#
# 用法:
#   bash scripts/release/set-version.sh <x.y.z> [--platform desktop|android|all]
#                                              [--version-code N] [--dry-run] [--no-lint]
#
# 退出码: 0=成功; 1=lint/回写失败; 2=参数/环境错误。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if ! command -v node >/dev/null 2>&1; then
  echo "[FATAL] 未找到 node（set-version 需要 Node.js >= 18）。" >&2
  exit 2
fi

exec node "$SCRIPT_DIR/set-version.mjs" "$@"
