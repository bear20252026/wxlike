#!/usr/bin/env bash
# G01-03（#102 SEAM）packages/wasm-client 构建闭环（E 段）。
#
# 真实调用既有只读构建脚本 scripts/build-wasm.sh（wasm-pack build crates/client-web
# --target web --out-dir packages/wasm-client --release），构建后立即跑 headless 冒烟。
# 缺工具链 / 构建失败 / 产物缺失都以非零退出码如实报错，绝不返回假成功。
#
# 退出码：0 构建+冒烟通过；3 缺工具链（fail-with-reason）；1 构建或冒烟失败；2 用法错误。
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

echo "== wasm-client build preflight =="
MISSING=0
for tool in cargo rustc wasm-pack; do
  if command -v "$tool" >/dev/null 2>&1; then
    printf '  [ok] %s -> %s\n' "$tool" "$(command -v "$tool")"
  else
    printf '  [missing] %s\n' "$tool"
    MISSING=1
  fi
done

if [ "$MISSING" -ne 0 ]; then
  cat >&2 <<'EOF'
BUILD_FAIL_REASON: 缺少 Rust/wasm-pack 工具链。
  安装：rustup toolchain install stable --target wasm32-unknown-unknown
        cargo install wasm-pack
  说明：本脚本不会用旧产物冒充构建成功；可改用 `ci/run-wasm-client.sh`（默认仅冒烟现有产物）。
EOF
  exit 3
fi

if ! rustup target list --installed 2>/dev/null | grep -q wasm32-unknown-unknown; then
  echo "BUILD_FAIL_REASON: 缺少 wasm32-unknown-unknown target（rustup target add wasm32-unknown-unknown）" >&2
  exit 3
fi

echo "== wasm-pack build (scripts/build-wasm.sh) =="
if ! bash scripts/build-wasm.sh "$@"; then
  echo "BUILD_FAIL: scripts/build-wasm.sh 非零退出；不得视为构建成功" >&2
  exit 1
fi

echo "== headless smoke =="
node tools/wasm-client/smoke.mjs
rc=$?
if [ "$rc" -ne 0 ]; then
  echo "BUILD_FAIL: 构建产物冒烟失败（smoke exit=$rc）" >&2
  exit 1
fi
echo "wasm-client build+smoke OK"
exit 0
