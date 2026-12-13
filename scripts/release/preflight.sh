#!/usr/bin/env bash
# scripts/release/preflight.sh
#
# WxLike 本地发布门禁（fail-fast，退出码真实，不伪造 PASS）。
#
# 固定顺序（任一失败立即 exit 非 0）：
#   1. version   版本单一真源校验        scripts/release/version-lint.sh
#   2. bindings 移动端绑定导出契约      node scripts/mobile/verify-bindings.mjs --check-exports
#   3. tsc       桌面 TypeScript 类型检查 apps/desktop-web: tsc --noEmit
#   4. vitest    桌面单元测试（vmThreads；无预构建 wasm 时显式白名单跳过 wasm-core.test.ts）
#   5. cargo     Rust 快测               cargo test -p wxlike-translation
#
# 用法:
#   bash scripts/release/preflight.sh [--only=version,bindings] [--only version,tsc]
#   SKIP_SLOW=1 bash scripts/release/preflight.sh     # 只跑 fast 组（version/bindings）
#
# 退出码:
#   0  所有被选中的步骤通过（被显式跳过/白名单跳过的步骤不计失败，但会打印 SKIP 及原因）
#   1  某步骤真实失败（fail-fast，立即停止）
#   2  参数错误 / 前置环境缺失到无法启动
#
# 说明:
#   - 本脚本只做本地可跑的门禁；Android release 签名产物、macOS 公证、真机冒烟等
#     无法在本机完成的项见 docs/release/workflow-patch-android-release.md 与报告 BLOCKED。
#   - 不做任何 git 写操作，不修改业务代码。
set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
cd "$ROOT"

# ---------- 参数解析 ----------
ONLY_RAW=""
while [ $# -gt 0 ]; do
  case "$1" in
    --only=*) ONLY_RAW="${1#--only=}"; shift ;;
    --only)   shift; ONLY_RAW="${1:-}"; shift ;;
    -h|--help)
      sed -n '2,30p' "$0"
      exit 0
      ;;
    *)
      echo "[FATAL] 未知参数: $1（用法见 --help）" >&2
      exit 2
      ;;
  esac
done

SKIP_SLOW="${SKIP_SLOW:-0}"

# ---------- 步骤定义（顺序即执行顺序）----------
STEP_IDS=(version bindings tsc vitest cargo)
STEP_LABEL=(
  "版本单一真源 version-lint"
  "移动端绑定导出校验 verify-bindings --check-exports"
  "桌面 tsc --noEmit (apps/desktop-web)"
  "桌面 vitest run --pool=vmThreads"
  "cargo test -p wxlike-translation"
)
STEP_GROUP=(fast fast slow slow slow)

declare -A STEP_FUNC=(
  [version]=step_version
  [bindings]=step_bindings
  [tsc]=step_tsc
  [vitest]=step_vitest
  [cargo]=step_cargo
)

# ---------- 各步骤实现 ----------
step_version() {
  bash "$ROOT/scripts/release/version-lint.sh"
}

step_bindings() {
  node "$ROOT/scripts/mobile/verify-bindings.mjs" --check-exports
}

step_tsc() {
  cd "$ROOT/apps/desktop-web" || return 2
  if [ ! -x "./node_modules/.bin/tsc" ]; then
    echo "[FATAL] 缺少 apps/desktop-web/node_modules/.bin/tsc，请先 npm ci。" >&2
    return 2
  fi
  ./node_modules/.bin/tsc --noEmit
}

step_vitest() {
  cd "$ROOT/apps/desktop-web" || return 2
  if [ ! -x "./node_modules/.bin/vitest" ]; then
    echo "[FATAL] 缺少 apps/desktop-web/node_modules/.bin/vitest，请先 npm ci。" >&2
    return 2
  fi

  # 已知前置缺失：packages/wasm-client 是 wasm-pack 产物（gitignored）。
  # 无预构建时 wasm-core.test.ts 动态 import 失败，属环境前置缺失而非代码回归；
  # 显式白名单排除并打印原因，绝不把它伪装成 PASS。
  local wasm_present=0
  if [ -f "$ROOT/packages/wasm-client/package.json" ] && \
     compgen -G "$ROOT/packages/wasm-client/*.wasm" >/dev/null 2>&1; then
    wasm_present=1
  fi

  local -a vitest_args=(run --pool=vmThreads)
  if [ "$wasm_present" -ne 1 ]; then
    echo "[WHITELIST-SKIP] 显式排除 src/shell/adapters/wasm-core.test.ts"
    echo "  原因: packages/wasm-client 无预构建 wasm（需先在仓库根执行 bash scripts/build-wasm.sh）。"
    echo "  该测试在无预构建时必然失败，属前置缺失；此处白名单跳过并如实记录，不计入 PASS。"
    vitest_args+=(--exclude "**/wasm-core.test.ts")
  else
    echo "[INFO] 检测到预构建 wasm-client，运行全部 vitest（含 wasm-core.test.ts）。"
  fi

  ./node_modules/.bin/vitest "${vitest_args[@]}"
}

step_cargo() {
  # 非交互 shell 可能未加载 ~/.cargo/bin。
  export PATH="$HOME/.cargo/bin:$PATH"
  if ! command -v cargo >/dev/null 2>&1; then
    echo "[FAIL] 未找到 cargo/rustc（PATH 与 \$HOME/.cargo/bin 均无）。" >&2
    echo "       请安装 Rust 工具链: https://rustup.rs ；或用 SKIP_SLOW=1 跳过本步。" >&2
    return 127
  fi
  cargo test -p wxlike-translation
}

# ---------- 选择子集 ----------
SELECTED=()
if [ -n "$ONLY_RAW" ]; then
  IFS=',' read -ra REQ <<< "$ONLY_RAW"
  for req in "${REQ[@]}"; do
    req="$(echo "$req" | xargs)"
    [ -z "$req" ] && continue
    known=0
    for id in "${STEP_IDS[@]}"; do [ "$id" = "$req" ] && known=1; done
    if [ "$known" -ne 1 ]; then
      echo "[FATAL] --only 含未知步骤: $req（可选: ${STEP_IDS[*]}）" >&2
      exit 2
    fi
    SELECTED+=("$req")
  done
else
  SELECTED=("${STEP_IDS[@]}")
fi

# ---------- 执行器（计时 + 真实退出码 + fail-fast）----------
TOTAL_START=$(date +%s)
PASSED=0; SKIPPED=0; FAILED=0
declare -A STATUS

run_step() {
  local id="$1" label="$2" func="$3"
  local log; log="$(mktemp -t preflight-${id}-XXXXXX.log)"
  local start end dur rc
  start=$(date +%s)
  echo
  echo "===== [$id] $label ====="
  # 输出同时落日志与终端；PIPESTATUS[0] 取步骤自身退出码（不用 tee 的码）。
  "$func" 2>&1 | tee "$log"
  rc=${PIPESTATUS[0]}
  end=$(date +%s); dur=$((end - start))
  if [ "$rc" -eq 0 ]; then
    echo "[PASS] $id 完成（${dur}s）"
    STATUS[$id]=PASS; PASSED=$((PASSED+1))
  else
    echo "[FAIL] $id 失败（${dur}s，exit=$rc）—— fail-fast，停止后续步骤。"
    echo "----- $id 输出末尾（完整日志: $log）-----"
    tail -n 40 "$log" >&2
    STATUS[$id]=FAIL; FAILED=$((FAILED+1))
    exit 1
  fi
  rm -f "$log"
}

echo "== WxLike 本地发布门禁 =="
echo "仓库根: $ROOT"
echo "选中步骤: ${SELECTED[*]}"
[ "$SKIP_SLOW" = "1" ] && echo "SKIP_SLOW=1：跳过 slow 组（tsc/vitest/cargo）"

for id in "${SELECTED[@]}"; do
  # 找 label/group
  idx=-1
  for i in "${!STEP_IDS[@]}"; do [ "${STEP_IDS[$i]}" = "$id" ] && idx=$i; done
  label="${STEP_LABEL[$idx]}"
  group="${STEP_GROUP[$idx]}"

  if [ "$SKIP_SLOW" = "1" ] && [ "$group" = "slow" ]; then
    echo
    echo "===== [$id] $label ====="
    echo "[SKIP] $id 因 SKIP_SLOW=1 跳过（slow 组）；需要时去掉该变量完整运行。"
    STATUS[$id]=SKIP; SKIPPED=$((SKIPPED+1))
    continue
  fi

  run_step "$id" "$label" "${STEP_FUNC[$id]}"
done

TOTAL_END=$(date +%s)
echo
echo "== 门禁汇总 =="
for id in "${SELECTED[@]}"; do
  printf '  %-9s %s\n' "$id" "${STATUS[$id]:-NOT-RUN}"
done
echo "通过=$PASSED 跳过=$SKIPPED 失败=$FAILED 总耗时=$((TOTAL_END-TOTAL_START))s"
if [ "$FAILED" -eq 0 ]; then
  echo "RESULT: PASS（选中步骤均通过；被跳过项已显式标注，不代表全量发布验证）"
  exit 0
fi
echo "RESULT: FAIL" >&2
exit 1
