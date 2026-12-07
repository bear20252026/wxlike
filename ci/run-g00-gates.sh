#!/usr/bin/env bash
# G00 E 段离线门禁聚合入口（G00-01/02/03/05）。
#
# 依次跑：
#   1. 组合根注册点清单校验（composition/registration-map.json）
#   2. 契约版本清单校验（contracts/common/contract-versions.json ↔ 代码常量）
#   3. 入口总账/范围冻结校验（composition/entries.json ↔ schema/平台矩阵/种子）
#   4. 文件所有权无二义校验（composition/owners.json ↔ CODEOWNERS 提案）
#   5. 集成请求积压清点（integration-requests/**/*.yaml，清点默认不阻断）
#   6. 组合根/动作注册表独立 Rust 测试（rustc --test，不进 workspace）
#
# 退出码：0 全部 PASS；1 有 FAIL（真实漂移/脚本断言失败）；3 有 NOT_RUN（缺依赖）且无 FAIL。
# 用法：bash ci/run-g00-gates.sh [--skip-rust] [--fail-on-backlog]
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

PYTHON="${PYTHON:-python3}"
SKIP_RUST=0
FAIL_ON_BACKLOG=0
for arg in "$@"; do
  case "$arg" in
    --skip-rust) SKIP_RUST=1 ;;
    --fail-on-backlog) FAIL_ON_BACKLOG=1 ;;
    *) echo "unknown arg: $arg" >&2; exit 2 ;;
  esac
done

declare -a RESULTS=()
record() { RESULTS+=("$1:$2"); }

run_py() {
  local name="$1"; shift
  echo "===== $name ====="
  if ! command -v "$PYTHON" >/dev/null 2>&1; then
    echo "NOT_RUN $name: 缺 python3"
    record "$name" "NOT_RUN"
    return
  fi
  "$PYTHON" "$@"
  local rc=$?
  if [ $rc -eq 0 ]; then record "$name" "PASS"; else record "$name" "FAIL($rc)"; fi
}

run_py "registration-map" tools/composition/check_registration_map.py
run_py "contract-versions" tools/contract-versions/check_versions.py
run_py "entry-ledger" tools/entry-ledger/validate_ledger.py
run_py "ownership" tools/ownership/check_owners.py

BACKLOG_ARGS=(tools/integration-backlog/list_backlog.py)
[ "$FAIL_ON_BACKLOG" -eq 1 ] && BACKLOG_ARGS+=(--fail-on-backlog)
run_py "integration-backlog" "${BACKLOG_ARGS[@]}"

if [ "$SKIP_RUST" -eq 0 ]; then
  echo "===== composition-root rustc tests ====="
  if ! command -v rustc >/dev/null 2>&1; then
    echo "NOT_RUN composition-rust-tests: 缺 rustc（安装 Rust 工具链后可跑；不影响 Python 门禁）"
    record "composition-rust-tests" "NOT_RUN"
  else
    TMP_BIN="$(mktemp -d)/composition-root-tests"
    if rustc --edition 2021 --test composition/composition-root.rs -o "$TMP_BIN" 2>"$TMP_BIN.err"; then
      "$TMP_BIN"
      rc=$?
      [ $rc -eq 0 ] && record "composition-rust-tests" "PASS" || record "composition-rust-tests" "FAIL($rc)"
    else
      cat "$TMP_BIN.err" >&2
      record "composition-rust-tests" "FAIL(compile)"
    fi
    rm -rf "$(dirname "$TMP_BIN")"
  fi
else
  echo "SKIP composition-rust-tests (--skip-rust)"
fi

echo
echo "===== G00 gate summary ====="
FAIL=0; NOTRUN=0
for r in "${RESULTS[@]}"; do
  name="${r%%:*}"; state="${r#*:}"
  printf '  %-28s %s\n' "$name" "$state"
  case "$state" in
    FAIL*) FAIL=1 ;;
    NOT_RUN) NOTRUN=1 ;;
  esac
done
if [ "$FAIL" -eq 1 ]; then
  echo "G00 gates: FAIL"
  exit 1
fi
if [ "$NOTRUN" -eq 1 ]; then
  echo "G00 gates: NOT_RUN (missing dependencies; no fake green)"
  exit 3
fi
echo "G00 gates: all PASS"
exit 0
