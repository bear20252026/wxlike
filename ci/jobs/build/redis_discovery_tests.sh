#!/usr/bin/env bash
# redis_discovery_tests.sh —— 在真实 Redis 上跑 discovery 临时态后端测试（#684 Stage 3B-3f）。
#
# 覆盖 crates/features/discovery 的 Redis 后端（server/tests/redis_discovery_redis.rs，
# `#![cfg(feature = "redis")]`）：
#   1. presence/nearby 网格写入/读取/列举/删除 + 滑动窗口限流；
#   2. 摇一摇 ticket/proposal/冷却；
#   3. location_share 活跃会话与成员位置；
#   4. 扫码一次性 nonce（同步客户端 SET NX EX）。
#
# 与 pg_platform_tests.sh 同一反作弊口径（#657）：
#   * 必须注入 WXLIKE_TEST_REDIS_URL，缺失直接 fail-closed（不静默跳过）；
#   * 固定 `--features redis` 编译，确保 `#![cfg(feature="redis")]` 测试二进制非空；
#   * 解析 `test result:` 汇总行，要求至少一条结果行、executed(passed+failed)>0、
#     failed=0、cargo 退出码=0；任一不满足 exit 1；
#   * 禁止 `|| true` / continue-on-error 吞失败。
#
# 供 CI 的 redis-integration job 在 redis service 容器就绪后调用：
#
#   WXLIKE_TEST_REDIS_URL=redis://localhost:6379/0 \
#     bash ci/jobs/build/redis_discovery_tests.sh
#
# 退出码：0 = Redis 测试全部真实执行并通过；非 0 = 编译/测试失败、0 执行或 cargo 非零。
#
# 汇总行（可 grep）：
#   REDIS-DISCOVERY-TESTS: passed=N failed=M ignored=K result_lines=L

set -euo pipefail

: "${WXLIKE_TEST_REDIS_URL:?WXLIKE_TEST_REDIS_URL must point at a Redis instance}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
cd "${REPO_ROOT}"

LOG_FILE="$(mktemp -t redis-discovery-tests.XXXXXX.log)"
trap 'rm -f "${LOG_FILE}"' EXIT

# 回显时抹掉 DSN 密码（与 pg_platform_tests.sh 的 mask 口径一致）。
MASKED_URL="$(printf '%s' "${WXLIKE_TEST_REDIS_URL}" \
  | sed -E 's#(://[^:/@]+:)[^@]+@#\1***@#')"

echo "REDIS-DISCOVERY-TESTS: cargo test -p wxlike-server --features redis --test redis_discovery_redis -- redis_ --test-threads=1 on ${MASKED_URL}"

# 不用 set -e 直接跑：cargo 失败时也要解析汇总行并打印日志。
set +e
cargo test --locked -p wxlike-server --features redis --test redis_discovery_redis \
  -- redis_ --test-threads=1 >"${LOG_FILE}" 2>&1
CARGO_RC=$?
set -e

cat "${LOG_FILE}"

# 单次 awk 扫描所有 `test result:` 行累加 passed/failed/ignored；空日志输出 0 0 0 0，
# 是否判失败由调用方按 result_lines / executed / failed / cargo rc 决定（不用 `|| true`）。
read -r R_PASSED R_FAILED R_IGNORED R_RESULT_LINES <<<"$(awk '
  /^test result: / {
    result_lines += 1
    for (i = 1; i <= NF; i++) {
      if ($i ~ /^[0-9]+$/ && i + 1 <= NF) {
        kind = $(i + 1)
        sub(/;$/, "", kind)
        if (kind == "passed") passed += $i
        else if (kind == "failed") failed += $i
        else if (kind == "ignored") ignored += $i
      }
    }
  }
  END { printf "%d %d %d %d\n", passed + 0, failed + 0, ignored + 0, result_lines + 0 }
' "${LOG_FILE}")"

R_EXECUTED=$((R_PASSED + R_FAILED))
echo "REDIS-DISCOVERY-TESTS: passed=${R_PASSED} failed=${R_FAILED} ignored=${R_IGNORED} result_lines=${R_RESULT_LINES}"

if [[ "${R_RESULT_LINES}" -eq 0 ]]; then
  echo "REDIS-DISCOVERY-TESTS: FAILURE no test result line (binary failed to compile or did not run)" >&2
  exit 1
fi

if [[ "${R_EXECUTED}" -eq 0 ]]; then
  echo "REDIS-DISCOVERY-TESTS: FAILURE 0 tests executed against Redis (feature off or all skipped)" >&2
  exit 1
fi

if [[ "${R_FAILED}" -ne 0 || "${CARGO_RC}" -ne 0 ]]; then
  echo "REDIS-DISCOVERY-TESTS: FAILURE cargo exit=${CARGO_RC}, failed=${R_FAILED}" >&2
  exit 1
fi

echo "REDIS-DISCOVERY-TESTS: OK"
