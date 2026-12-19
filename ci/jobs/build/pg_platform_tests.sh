#!/usr/bin/env bash
# pg_platform_tests.sh —— 在真实 PostgreSQL 上跑 PG 测试：
#   1. wxlike-platform 的 PG 仓储测试（postgres_/pg_ 族）；
#   2. wxlike-server identity_mount 的真实 HTTP 链路（server/tests/pg_identity_http.rs
#      与 server/tests/pg_identity_sms_qr.rs，postgres_ 族：QR 建票→绑定→轮询→刷新
#      旋转/重放撤销；SMS challenge/verify 与 fail-closed/冷却；qr_exchange→session
#      签发 + refresh 轮换/重放吊销）。
#
# 这些测试原本带 `#[ignore]`（缺 PG 时不跑）。现已降级为「有 WXLIKE_TEST_PG_URL
# 就连真实 PG 跑、没设置就开头 return 跳过」的普通 #[test]（与
# crates/platform/src/storage.rs 中 pg_storage_exposes_postgres_connection 的约定一致）。
# 本脚本供 CI 的 pg-migration job 在迁移完成后调用：
#
#   WXLIKE_TEST_PG_URL=postgresql://postgres:postgres@localhost:5432/wxlike \
#     bash ci/jobs/build/pg_platform_tests.sh
#
# 前提：
#   1. WXLIKE_TEST_PG_URL 指向一个已按 .github/workflows/ci.yml 的 pg-migration
#      顺序应用完 schema/proposals/G02|G04|G05|G06|G00（及 G03、m017 fixture）的库；
#   2. cargo 可用（CI 上已装 Rust toolchain）。
#
# 退出码：0 = 选中的 PG 测试全部通过；非 0 = 编译/测试失败、没有选中任何测试，
# 或选中的测试全部被忽略/跳过（没有真正连 PG 执行）。
#
# 汇总行（可 grep）：
#   PG-PLATFORM-TESTS: passed=N failed=M ignored=K
#   PG-SERVER-TESTS:   passed=N failed=M ignored=K

set -euo pipefail

: "${WXLIKE_TEST_PG_URL:?WXLIKE_TEST_PG_URL must point at a migrated PostgreSQL database}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
cd "${REPO_ROOT}"

# 只选 PG 测试族：测试名以 postgres_ 开头，或位于 db::pg_profile_tests /
# storage 的 pg_* 守卫。libtest 的位置参数是子串过滤器（OR 关系）。
# 相邻的 PG profile 纯单元测试（如 profile_postgres_needs_url）也会被选中，
# 它们不连库、始终通过，计入 passed 不影响结论。
LOG_FILE="$(mktemp -t pg-platform-tests.XXXXXX.log)"
SERVER_LOG_FILE=""
trap 'rm -f "${LOG_FILE}" "${SERVER_LOG_FILE:-}"' EXIT

# 回显时抹掉 DSN 密码（与 crates/platform/src/storage.rs 的 mask_pg_url 一致）。
MASKED_URL="$(printf '%s' "${WXLIKE_TEST_PG_URL}" \
  | sed -E 's#(://[^:/@]+:)[^@]+@#\1***@#')"
echo "PG-PLATFORM-TESTS: running cargo test -p wxlike-platform --lib on ${MASKED_URL}"

# 不用 set -e 直接跑：cargo 失败时也要解析汇总行并打印日志。
set +e
cargo test --locked -p wxlike-platform --lib \
  -- postgres_ pg_ --test-threads=1 \
  >"${LOG_FILE}" 2>&1
CARGO_RC=$?
set -e

# 打印完整测试输出，方便 CI 日志逐条核对。
cat "${LOG_FILE}"

RESULT_LINE="$(grep -E '^test result: ' "${LOG_FILE}" | tail -n 1 || true)"
extract() {
  local pattern="$1"
  local value
  # 先抓 “N passed/failed/ignored” 片段，再取数字，避免贪婪 .* 把 27 截成 7。
  value="$(printf '%s' "${RESULT_LINE}" \
    | grep -oE "[0-9]+ ${pattern}" \
    | grep -oE '[0-9]+' \
    | head -n 1 || true)"
  printf '%s' "${value:-0}"
}

PASSED="$(extract passed)"
FAILED="$(extract failed)"
IGNORED="$(extract ignored)"
TOTAL=$((PASSED + FAILED + IGNORED))
EXECUTED=$((PASSED + FAILED))

echo "PG-PLATFORM-TESTS: passed=${PASSED} failed=${FAILED} ignored=${IGNORED}"

if [[ "${TOTAL}" -eq 0 ]]; then
  echo "PG-PLATFORM-TESTS: FAILURE no tests matched the postgres_/pg_ filter (0 selected)" >&2
  exit 1
fi

if [[ "${FAILED}" -ne 0 || "${CARGO_RC}" -ne 0 ]]; then
  echo "PG-PLATFORM-TESTS: FAILURE cargo exit=${CARGO_RC}, failed=${FAILED}" >&2
  exit 1
fi

if [[ "${EXECUTED}" -eq 0 ]]; then
  echo "PG-PLATFORM-TESTS: FAILURE 0 tests executed against PostgreSQL (all ignored/skipped)" >&2
  exit 1
fi

echo "PG-PLATFORM-TESTS: OK"

# ---------------------------------------------------------------------------
# server identity_mount HTTP 链路（真实 PG）：
#   pg_identity_http    —— QR 建票→绑定→轮询→刷新旋转/重放撤销；
#   pg_identity_sms_qr —— SMS challenge/verify 端口往返 + HTTP fail-closed/冷却，
#                          qr_exchange→平台 session 签发 + refresh 轮换/重放吊销；
#   pg_message_wiring  —— 组合根 PG 读端口装配 + head/fetch/seq_of/conversations 分派；
#   pg_dual_instance   —— 两个 PG 实例（连接池/端口）共享同一库的无状态分裂：
#                          跨实例写读、ack 共享、并发追加无重复 seq。
# 复用同一 WXLIKE_TEST_PG_URL 与已迁移库；只跑 server 集成测试二进制里的 postgres_
# 族。0 选中 / 0 执行 / 失败同样判失败，避免 env-gated 测试被静默跳过。
# ---------------------------------------------------------------------------
SERVER_LOG_FILE="$(mktemp -t pg-server-tests.XXXXXX.log)"
SERVER_BINARIES=(pg_identity_http pg_identity_sms_qr pg_message_wiring pg_dual_instance)
SERVER_CARGO_RC=0

echo "PG-SERVER-TESTS: running cargo test -p wxlike-server --test ${SERVER_BINARIES[*]} on ${MASKED_URL}"
for bin in "${SERVER_BINARIES[@]}"; do
  echo "----- cargo test --test ${bin} -----" >>"${SERVER_LOG_FILE}"
  set +e
  cargo test --locked -p wxlike-server --test "${bin}" \
    -- postgres_ --test-threads=1 >>"${SERVER_LOG_FILE}" 2>&1
  rc=$?
  set -e
  if [[ ${rc} -ne 0 ]]; then
    SERVER_CARGO_RC=${rc}
  fi
done

cat "${SERVER_LOG_FILE}"

# 每个测试二进制各打印一行 `test result:`；跨二进制累加 passed/failed/ignored。
SERVER_RESULT_LINES="$(grep -E '^test result: ' "${SERVER_LOG_FILE}" || true)"
server_sum() {
  local pattern="$1"
  printf '%s\n' "${SERVER_RESULT_LINES}" \
    | grep -oE "[0-9]+ ${pattern}" \
    | grep -oE '[0-9]+' \
    | awk '{s += $1} END {print s + 0}' || true
}

S_PASSED="$(server_sum passed)"
S_FAILED="$(server_sum failed)"
S_IGNORED="$(server_sum ignored)"
S_TOTAL=$((S_PASSED + S_FAILED + S_IGNORED))
S_EXECUTED=$((S_PASSED + S_FAILED))

echo "PG-SERVER-TESTS: passed=${S_PASSED} failed=${S_FAILED} ignored=${S_IGNORED}"

if [[ "${S_TOTAL}" -eq 0 ]]; then
  echo "PG-SERVER-TESTS: FAILURE no tests matched the postgres_ filter (0 selected)" >&2
  exit 1
fi

if [[ "${S_FAILED}" -ne 0 || "${SERVER_CARGO_RC}" -ne 0 ]]; then
  echo "PG-SERVER-TESTS: FAILURE cargo exit=${SERVER_CARGO_RC}, failed=${S_FAILED}" >&2
  exit 1
fi

if [[ "${S_EXECUTED}" -eq 0 ]]; then
  echo "PG-SERVER-TESTS: FAILURE 0 tests executed against PostgreSQL (all ignored/skipped)" >&2
  exit 1
fi

echo "PG-SERVER-TESTS: OK"

# ---- wxlike-message 原生 PG 仓储（issue #571 方向 2）：真实 PG 并发/水位/归档 ----
MESSAGE_LOG_FILE="$(mktemp)"
set +e
cargo test --locked -p wxlike-message --test postgres_message_store -- postgres_ --test-threads=1 \
  >"${MESSAGE_LOG_FILE}" 2>&1
MESSAGE_CARGO_RC=$?
set -e

cat "${MESSAGE_LOG_FILE}"

MESSAGE_RESULT_LINE="$(grep -E '^test result: ' "${MESSAGE_LOG_FILE}" | tail -n 1 || true)"
message_extract() {
  local pattern="$1"
  local value
  value="$(printf '%s' "${MESSAGE_RESULT_LINE}" \
    | grep -oE "[0-9]+ ${pattern}" \
    | grep -oE '[0-9]+' \
    | head -n 1 || true)"
  printf '%s' "${value:-0}"
}

M_PASSED="$(message_extract passed)"
M_FAILED="$(message_extract failed)"
M_IGNORED="$(message_extract ignored)"
M_TOTAL=$((M_PASSED + M_FAILED + M_IGNORED))
M_EXECUTED=$((M_PASSED + M_FAILED))

echo "PG-MESSAGE-TESTS: passed=${M_PASSED} failed=${M_FAILED} ignored=${M_IGNORED}"

if [[ "${M_TOTAL}" -eq 0 ]]; then
  echo "PG-MESSAGE-TESTS: FAILURE no tests matched the postgres_ filter (0 selected)" >&2
  exit 1
fi

if [[ "${M_FAILED}" -ne 0 || "${MESSAGE_CARGO_RC}" -ne 0 ]]; then
  echo "PG-MESSAGE-TESTS: FAILURE cargo exit=${MESSAGE_CARGO_RC}, failed=${M_FAILED}" >&2
  exit 1
fi

if [[ "${M_EXECUTED}" -eq 0 ]]; then
  echo "PG-MESSAGE-TESTS: FAILURE 0 tests executed against PostgreSQL (all ignored/skipped)" >&2
  exit 1
fi

echo "PG-MESSAGE-TESTS: OK"
exit 0
