#!/usr/bin/env bash
# scripts/release/version-lint.sh
#
# WxLike 版本单一真源校验入口（薄包装，逻辑在 version-lint.mjs）。
# 读根 VERSION + scripts/release/platforms.json，校验各版本源一致，
# 并执行合并进来的结构/策略检查（desktop 五源 / android 分轨 / flutter 盘点 / 文档）；
# 任一强制源不一致、cargo metadata 失败或结构漂移则 exit 1 并列出差异。只读，不改文件。
#
# 用法:
#   bash scripts/release/version-lint.sh [--root <repo-root>] [--json]
#
# 退出码: 0=通过; 1=不一致/结构漂移/cargo 校验失败; 2=用法/环境错误。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if ! command -v node >/dev/null 2>&1; then
  echo "[FATAL] 未找到 node（version-lint 需要 Node.js >= 18）。" >&2
  exit 2
fi

# cargo_metadata 源需要 cargo；非交互 shell 可能未加载 ~/.cargo/bin（与 preflight.sh 同策略）。
# 仅补 PATH，不做任何错误吞掉；cargo 确实缺失时由 version-lint.mjs fail-closed 报 FAIL。
if [ -d "$HOME/.cargo/bin" ]; then
  case ":$PATH:" in
    *":$HOME/.cargo/bin:"*) ;;
    *) export PATH="$HOME/.cargo/bin:$PATH" ;;
  esac
fi

exec node "$SCRIPT_DIR/version-lint.mjs" "$@"
