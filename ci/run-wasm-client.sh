#!/usr/bin/env bash
# G01-03（#102 SEAM）wasm-client 闭环入口（E 段）。
#
# 用法：
#   bash ci/run-wasm-client.sh                 # 默认：对现有产物跑 Node headless 加载冒烟
#   bash ci/run-wasm-client.sh --build         # wasm-pack 重新构建 + 冒烟（需 Rust/wasm-pack）
#   bash ci/run-wasm-client.sh --runtime       # 冒烟 + 尝试 WxlikeCore.new（Node 无 IndexedDB 时 NOT_RUN exit 3）
#   bash ci/run-wasm-client.sh --help
#
# 退出码：0 冒烟通过；1 产物坏/实例化失败；2 产物缺失；3 缺工具链或运行时依赖（fail-with-reason）。
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

case "${1:-}" in
  -h|--help)
    sed -n '2,12p' "$0"
    exit 0
    ;;
  --build)
    exec bash tools/wasm-client/build.sh "${@:2}"
    ;;
  --runtime)
    exec node tools/wasm-client/smoke.mjs --runtime "${@:2}"
    ;;
  *)
    exec node tools/wasm-client/smoke.mjs "$@"
    ;;
esac
