#!/usr/bin/env bash
# G16-01（#107）离线 CI 门禁聚合入口（E 段）。
#
# 把可在本机离线执行的门禁串成一个 runner，全部调用仓库内真实检查器，不做假绿：
#   cargo-fmt          cargo fmt --all -- --check（只读）
#   cargo-clippy       cargo clippy（默认 --quick 走 ui/src-tauri manifest；--full 走 workspace）
#   cargo-check        cargo check（同上）
#   tsc                apps/desktop-web npm run typecheck（缺 node_modules → NOT_RUN）
#   lock-policy        node scripts/lock-policy/validate.mjs contracts/lock-policy.json
#   catalog-drift      cargo test -p wxlike-ui --test catalog_drift
#   contract-drift      ci/jobs/contract/check_contracts.py + tools/contract-versions + types fixture
#   ir-audit           ci/jobs/audit/check_integration_requests.py
#
# 退出码：0 全部 PASS；1 有 FAIL（真实漂移/编译/类型错误）；3 有 NOT_RUN（缺工具链/依赖）且无 FAIL。
# 用法：
#   bash ci/run-local-gates.sh [--quick|--full] [--only a,b] [--skip a,b]
# 例：
#   bash ci/run-local-gates.sh --only lock-policy,contract-drift,ir-audit
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

MODE="quick"
ONLY=""
SKIP=""
while [ $# -gt 0 ]; do
  case "$1" in
    --quick) MODE="quick"; shift ;;
    --full) MODE="full"; shift ;;
    --only) ONLY="$2"; shift 2 ;;
    --skip) SKIP="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

WANT=()
if [ -n "$ONLY" ]; then IFS=',' read -ra WANT <<< "$ONLY"; fi
SKIP_ARR=()
if [ -n "$SKIP" ]; then IFS=',' read -ra SKIP_ARR <<< "$SKIP"; fi

selected() {
  local name="$1"
  if [ ${#WANT[@]} -gt 0 ]; then
    local w; for w in "${WANT[@]}"; do [ "$w" = "$name" ] && return 0; done
    return 1
  fi
  local s; for s in "${SKIP_ARR[@]}"; do [ "$s" = "$name" ] && return 1; done
  return 0
}

declare -a RESULTS=()
record() { RESULTS+=("$1:$2"); }

have() { command -v "$1" >/dev/null 2>&1; }

# 每个 gate 函数：0 PASS / 1 FAIL / 3 NOT_RUN
gate_cargo_fmt() {
  if ! have cargo; then echo "NOT_RUN cargo-fmt: 缺 cargo（安装 Rust 工具链）"; return 3; fi
  cargo fmt --all -- --check
}

gate_cargo_clippy() {
  if ! have cargo; then echo "NOT_RUN cargo-clippy: 缺 cargo"; return 3; fi
  if [ "$MODE" = "full" ]; then
    cargo clippy --workspace --locked --all-targets -- -D warnings
  else
    cargo clippy --locked --manifest-path ui/src-tauri/Cargo.toml -- -D warnings
  fi
}

gate_cargo_check() {
  if ! have cargo; then echo "NOT_RUN cargo-check: 缺 cargo"; return 3; fi
  if [ "$MODE" = "full" ]; then
    cargo check --workspace --locked
  else
    cargo check --locked --manifest-path ui/src-tauri/Cargo.toml
  fi
}

gate_tsc() {
  if [ ! -x apps/desktop-web/node_modules/.bin/tsc ]; then
    echo "NOT_RUN tsc: 缺 apps/desktop-web/node_modules（先 npm --prefix apps/desktop-web ci）"
    return 3
  fi
  npm --prefix apps/desktop-web run typecheck
}

gate_lock_policy() {
  if ! have node; then echo "NOT_RUN lock-policy: 缺 node"; return 3; fi
  node scripts/lock-policy/validate.mjs contracts/lock-policy.json
}

gate_catalog_drift() {
  if ! have cargo; then echo "NOT_RUN catalog-drift: 缺 cargo"; return 3; fi
  cargo test --locked --manifest-path ui/src-tauri/Cargo.toml --test catalog_drift
}

gate_contract_drift() {
  local rc=0
  if ! have python3; then echo "NOT_RUN contract-drift: 缺 python3"; return 3; fi
  python3 ci/jobs/contract/check_contracts.py || rc=1
  python3 tools/contract-versions/check_versions.py || rc=1
  if have node; then
    node crates/types/fixtures/run_conformance.mjs || rc=1
  else
    echo "NOT_RUN contract-drift(js fixture): 缺 node"
    return 3
  fi
  return $rc
}

gate_ir_audit() {
  if ! have python3; then echo "NOT_RUN ir-audit: 缺 python3"; return 3; fi
  python3 ci/jobs/audit/check_integration_requests.py
}

# 环境缺依赖/SDK 的典型签名（链接器找不到系统库、cargo 子命令缺失等）；
# 命中时把该 gate 归类 NOT_RUN(3)，避免把"本机跑不了"误报成"代码失败"。
MISSING_DEP_RE='unable to find library|cannot find -l|error: linker|no such subcommand|pkg-config.*not found|webkit2gtk|libgtk-3|cargo-ndk|wasm-pack: not found'

run_gate() {
  local name="$1"; shift
  if ! selected "$name"; then
    record "$name" "SKIP"
    return
  fi
  echo "===== $name ====="
  local log; log="$(mktemp)"
  "$@" >"$log" 2>&1
  local rc=$?
  cat "$log"
  if [ $rc -eq 0 ]; then
    record "$name" "PASS"
  elif [ $rc -eq 3 ]; then
    record "$name" "NOT_RUN"
  elif grep -Eq "$MISSING_DEP_RE" "$log"; then
    echo "NOT_RUN $name: 输出命中缺系统依赖/SDK 签名（本机环境限制，非代码漂移；CI 装齐依赖后复跑）"
    record "$name" "NOT_RUN"
  else
    record "$name" "FAIL($rc)"
  fi
  rm -f "$log"
}

run_gate cargo-fmt gate_cargo_fmt
run_gate cargo-clippy gate_cargo_clippy
run_gate cargo-check gate_cargo_check
run_gate tsc gate_tsc
run_gate lock-policy gate_lock_policy
run_gate catalog-drift gate_catalog_drift
run_gate contract-drift gate_contract_drift
run_gate ir-audit gate_ir_audit

echo
echo "===== G16-01 local gate summary (mode=$MODE) ====="
FAIL=0; NOTRUN=0
for r in "${RESULTS[@]}"; do
  name="${r%%:*}"; state="${r#*:}"
  printf '  %-18s %s\n' "$name" "$state"
  case "$state" in
    FAIL*) FAIL=1 ;;
    NOT_RUN) NOTRUN=1 ;;
  esac
done
if [ "$FAIL" -eq 1 ]; then echo "local gates: FAIL"; exit 1; fi
if [ "$NOTRUN" -eq 1 ]; then echo "local gates: NOT_RUN (missing dependencies; no fake green)"; exit 3; fi
echo "local gates: all PASS"
exit 0
