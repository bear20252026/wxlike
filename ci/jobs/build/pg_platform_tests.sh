#!/usr/bin/env bash
# pg_platform_tests.sh —— 在真实 PostgreSQL 上跑 PG 测试：
#   1. wxlike-platform 的 PG 仓储测试（postgres_/pg_ 族，--lib）；
#   2. wxlike-server 集成测试中所有声明了 `postgres_` 测试函数的二进制
#      （自动发现 server/tests/*.rs 中含 `postgres_` 测试函数声明的文件，替代硬编码
#      白名单；新增 server/tests/pg_*.rs 且内含 postgres_ 测试即自动纳入，不写死名称）；
#   3. wxlike-message 原生 PG 仓储测试：自动发现 crates/message/tests/postgres_*.rs
#      全部测试二进制（新增 postgres_*.rs 文件自动纳入，不写死名称/数量），
#      逐个 `cargo test --test <bin> -- postgres_` 并聚合；
#   4. wxlike-content 原生 PG 仓储测试（#682 PR 2.1；PR2.2 起 favorites 并入
#      wxlike-content::favorites）：自动发现 crates/features/content/tests/ 下
#      postgres_favorites_*.rs 与 postgres_content_*.rs，逐二进制运行并聚合；
#   5. wxlike-ledger 原生 PG 测试（#684 3B-1d）：自动发现
#      crates/ledger/tests/pg_*/main.rs 全部测试二进制，filter `pg_ledger_`；
#   6. wxlike-commerce PG 集成测试（#684 3B-1d）：自动发现
#      crates/features/commerce/tests/postgres_commerce_*.rs，filter `postgres_`；
#   7. wxlike-identity PG 测试（#684 3B-2b）：自动发现 crates/features/identity/tests/*.rs
#      与 tests/*/main.rs（含 qr_challenge_consent 子目录拆分出的 *.rs 子模块）中声明
#      postgres_ 测试函数的二进制，逐个 filter `postgres_` 运行并聚合。
#      内联单测会因 identity↔platform dev-dependency 环出现两份 SqlExec trait，
#      故 identity PG parity 全部放在 integration test 目标（如 postgres_parity.rs）。
#   8. wxlike-video 原生 PG 仓储测试（#684 3B-3c）：自动发现
#      crates/video/tests/postgres_video_*.rs，filter `postgres_`。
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
#   PG-PLATFORM-TESTS:   passed=N failed=M ignored=K
#   PG-SERVER-TESTS:     binaries=(...) passed=N failed=M ignored=K
#   PG-MESSAGE-TESTS:    binaries=(...) passed=N failed=M ignored=K
#   PG-FAVORITES-TESTS:  binaries=(...) passed=N failed=M ignored=K
#   PG-CONTENT-TESTS:    binaries=(...) passed=N failed=M ignored=K
#   PG-MEDIA-TESTS:      binaries=(...) passed=N failed=M ignored=K
#   PG-LEDGER-TESTS:     binaries=(...) passed=N failed=M ignored=K
#   PG-COMMERCE-TESTS:   binaries=(...) passed=N failed=M ignored=K
#   PG-IDENTITY-TESTS:   binaries=(...) passed=N failed=M ignored=K
#   PG-VIDEO-TESTS:       binaries=(...) passed=N failed=M ignored=K
#
# 反作弊约定（#657）：禁止硬编码测试二进制白名单（新增 postgres_* 文件必须自动纳入）、
# 禁止 `|| true`/continue-on-error 吞失败；发现为空、0 选中、0 执行、failed>0 或
# cargo 退出码非 0 一律 exit 1。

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
MESSAGE_LOG_FILE=""
FAVORITES_LOG_FILE=""
CONTENT_LOG_FILE=""
MEDIA_LOG_FILE=""
IDENTITY_LOG_FILE=""
RELATIONS_LOG_FILE=""
VIDEO_LOG_FILE=""
BIN_TMP_DIRS=""
trap 'rm -f "${LOG_FILE}" "${SERVER_LOG_FILE:-}" "${MESSAGE_LOG_FILE:-}" "${FAVORITES_LOG_FILE:-}" "${CONTENT_LOG_FILE:-}" "${MEDIA_LOG_FILE:-}" "${IDENTITY_LOG_FILE:-}" "${RELATIONS_LOG_FILE:-}" "${VIDEO_LOG_FILE:-}"; rm -rf ${BIN_TMP_DIRS:-}' EXIT

# 回显时抹掉 DSN 密码（与 crates/platform/src/storage.rs 的 mask_pg_url 一致）。
MASKED_URL="$(printf '%s' "${WXLIKE_TEST_PG_URL}" \
  | sed -E 's#(://[^:/@]+:)[^@]+@#\1***@#')"

# aggregate_result_lines <log_file>
# 单次 awk 扫描所有 `test result:` 行并累加 passed/failed/ignored，
# 输出 "passed failed ignored result_line_count"。awk 对空日志也正常退出 0，
# 不在 set -euo pipefail 下因 grep 无匹配而中断；空日志输出 0 0 0 0，
# 是否判失败由调用方按 result_line_count / total / executed 决定（不用 `|| true`）。
aggregate_result_lines() {
  local log_file="$1"
  awk '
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
  ' "${log_file}"
}

# run_test_segment <label> <pkg> <filter> <log_file> <bin...>
# 逐个二进制执行：每个二进制写独立日志并单独校验（至少一条 `test result:` 且
# executed>0），避免某个被发现的二进制过滤后 0 测试被其他二进制的汇总掩盖；
# 跨二进制聚合 passed/failed/ignored。任一二进制 0 选中 / 0 执行 / failed>0 /
# cargo 非零都在汇总后 exit 1（保持既有失败语义，不吞 cargo 退出码）。
run_test_segment() {
  local label="$1" pkg="$2" filter="$3" log_file="$4"
  shift 4
  local bins=("$@")
  local cargo_rc=0 segment_failed=0
  local total_p=0 total_f=0 total_i=0
  local bin_dir bin bin_log rc summary bp bf bi br
  bin_dir="$(mktemp -d -t pg-segment.XXXXXX)"
  BIN_TMP_DIRS="${BIN_TMP_DIRS} ${bin_dir}"

  for bin in "${bins[@]}"; do
    bin_log="${bin_dir}/${bin}.log"
    echo "===== ${label}: cargo test -p ${pkg} --test ${bin} -- ${filter} --test-threads=1 on ${MASKED_URL} =====" \
      >>"${log_file}"
    set +e
    cargo test --locked -p "${pkg}" --test "${bin}" -- "${filter}" --test-threads=1 \
      >>"${bin_log}" 2>&1
    rc=$?
    set -e
    cat "${bin_log}" >>"${log_file}"
    if [[ ${rc} -ne 0 ]]; then
      cargo_rc=${rc}
      segment_failed=1
    fi

    summary="$(aggregate_result_lines "${bin_log}")"
    read -r bp bf bi br <<<"${summary}"
    total_p=$((total_p + bp))
    total_f=$((total_f + bf))
    total_i=$((total_i + bi))

    # 逐二进制校验：br=0（无 test result 行）= 过滤后 0 选中（如编译失败）；
    # bp+bf=0 = 全被忽略/跳过（0 执行）；bf>0 = 该二进制有失败用例。
    if [[ "${br}" -eq 0 ]]; then
      echo "${label}: FAILURE binary=${bin} no test result line (0 selected by ${filter})" >&2
      segment_failed=1
    elif [[ $((bp + bf)) -eq 0 ]]; then
      echo "${label}: FAILURE binary=${bin} 0 tests executed against PostgreSQL (all ignored/skipped)" >&2
      segment_failed=1
    elif [[ "${bf}" -ne 0 ]]; then
      echo "${label}: FAILURE binary=${bin} failed=${bf}" >&2
      segment_failed=1
    fi
  done

  cat "${log_file}"

  local total executed
  total=$((total_p + total_f + total_i))
  executed=$((total_p + total_f))
  echo "${label}: binaries=(${bins[*]}) passed=${total_p} failed=${total_f} ignored=${total_i}"

  if [[ "${total}" -eq 0 ]]; then
    echo "${label}: FAILURE no tests matched the ${filter} filter (0 selected across all binaries)" >&2
    exit 1
  fi
  if [[ "${segment_failed}" -ne 0 || "${cargo_rc}" -ne 0 ]]; then
    echo "${label}: FAILURE cargo exit=${cargo_rc}, failed=${total_f}" >&2
    exit 1
  fi
  if [[ "${executed}" -eq 0 ]]; then
    echo "${label}: FAILURE 0 tests executed against PostgreSQL (all ignored/skipped)" >&2
    exit 1
  fi
  # 成功 OK 由调用方在本函数正常返回后打印字面量（CI 审计测试按源码字面量断言三段 OK）；
  # 任一失败路径都在上方 exit 1，脚本终止，不会执行到调用方的 OK 回显。
}

# ---------------------------------------------------------------------------
# 1) wxlike-platform --lib（postgres_/pg_ 族）
# ---------------------------------------------------------------------------
echo "PG-PLATFORM-TESTS: running cargo test -p wxlike-platform --lib on ${MASKED_URL}"

# 不用 set -e 直接跑：cargo 失败时也要解析汇总行并打印日志。
set +e
cargo test --locked -p wxlike-platform --lib \
  -- postgres_ pg_ --test-threads=1 \
  >"${LOG_FILE}" 2>&1
PLATFORM_CARGO_RC=$?
set -e

# 打印完整测试输出，方便 CI 日志逐条核对。
cat "${LOG_FILE}"

read -r P_PASSED P_FAILED P_IGNORED P_RESULT_LINES <<<"$(aggregate_result_lines "${LOG_FILE}")"
P_TOTAL=$((P_PASSED + P_FAILED + P_IGNORED))
P_EXECUTED=$((P_PASSED + P_FAILED))

echo "PG-PLATFORM-TESTS: passed=${P_PASSED} failed=${P_FAILED} ignored=${P_IGNORED} result_lines=${P_RESULT_LINES}"

if [[ "${P_TOTAL}" -eq 0 ]]; then
  echo "PG-PLATFORM-TESTS: FAILURE no tests matched the postgres_/pg_ filter (0 selected)" >&2
  exit 1
fi

if [[ "${P_FAILED}" -ne 0 || "${PLATFORM_CARGO_RC}" -ne 0 ]]; then
  echo "PG-PLATFORM-TESTS: FAILURE cargo exit=${PLATFORM_CARGO_RC}, failed=${P_FAILED}" >&2
  exit 1
fi

if [[ "${P_EXECUTED}" -eq 0 ]]; then
  echo "PG-PLATFORM-TESTS: FAILURE 0 tests executed against PostgreSQL (all ignored/skipped)" >&2
  exit 1
fi

echo "PG-PLATFORM-TESTS: OK"

# ---------------------------------------------------------------------------
# 2) wxlike-server 集成测试：自动发现声明了 `postgres_` 测试函数的二进制。
#    替代硬编码 SERVER_BINARIES 白名单：新增 server/tests/pg_*.rs（内含
#    `pub[(...)] async fn postgres_...` / `async fn postgres_...` / `fn postgres_...`）
#    会自动纳入；发现为空判失败。
#    只跑 server 集成测试二进制里的 postgres_ 族。0 选中 / 0 执行 / 失败同样判失败，
#    避免 env-gated 测试被静默跳过。
# ---------------------------------------------------------------------------
SERVER_BINS=()
for test_file in server/tests/*.rs; do
  if [[ ! -e "${test_file}" ]]; then
    continue
  fi
  # 锚定函数声明行（允许缩进、可选 pub/pub(...) 可见性与 async 修饰），
  # 避免把注释里的 "postgres_" 字样误判为二进制；GNU/BSD grep -E 均兼容 [[:space:]]。
  if grep -qE '^[[:space:]]*(pub(\([^)]*\))?[[:space:]]+)?(async[[:space:]]+)?fn[[:space:]]+postgres_[A-Za-z0-9_]+[[:space:]]*\(' \
    "${test_file}"; then
    SERVER_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#SERVER_BINS[@]}" -eq 0 ]]; then
  echo "PG-SERVER-TESTS: FAILURE no server/tests/*.rs binary declares a postgres_ test fn" >&2
  exit 1
fi

SERVER_LOG_FILE="$(mktemp -t pg-server-tests.XXXXXX.log)"
run_test_segment "PG-SERVER-TESTS" "wxlike-server" "postgres_" \
  "${SERVER_LOG_FILE}" "${SERVER_BINS[@]}"
echo "PG-SERVER-TESTS: OK"

# ---------------------------------------------------------------------------
# 3) wxlike-message 原生 PG 仓储（issue #571 方向 2 / #652 HIGH 3）：
#    自动发现 crates/message/tests/postgres_*.rs 全部测试二进制（不得硬编码
#    测试二进制白名单——曾因只跑单个二进制，导致拆分出的新 postgres_* 测试文件
#    在 CI 零执行）。发现为空直接判失败；逐个运行并聚合 passed/failed/ignored。
# ---------------------------------------------------------------------------
MESSAGE_BINS=()
for test_file in crates/message/tests/postgres_*.rs; do
  if [[ -e "${test_file}" ]]; then
    MESSAGE_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#MESSAGE_BINS[@]}" -eq 0 ]]; then
  echo "PG-MESSAGE-TESTS: FAILURE no crates/message/tests/postgres_*.rs test binaries discovered" >&2
  exit 1
fi

MESSAGE_LOG_FILE="$(mktemp -t pg-message-tests.XXXXXX.log)"
run_test_segment "PG-MESSAGE-TESTS" "wxlike-message" "postgres_" \
  "${MESSAGE_LOG_FILE}" "${MESSAGE_BINS[@]}"
echo "PG-MESSAGE-TESTS: OK"

# ---------------------------------------------------------------------------
# 4) wxlike-content 原生 PG 仓储（issue #682 PR 2.1；#682 PR2.2 起 favorites 已并入
#    wxlike-content::favorites，测试二进制同处 crates/features/content/tests/）：
#    按 postgres_favorites_* / postgres_content_* 两段自动发现全部测试二进制（不得
#    硬编码白名单）；任一段发现为空直接判失败；逐个运行并聚合 passed/failed/ignored。
#    测试函数统一 postgres_ 前缀，缺 WXLIKE_TEST_PG_URL 时测试内部 early-return
#    （不计 ignored），但 CI 已注入并迁移，run_test_segment 仍要求 executed>0。
# ---------------------------------------------------------------------------
FAVORITES_BINS=()
for test_file in crates/features/content/tests/postgres_favorites_*.rs; do
  if [[ -e "${test_file}" ]]; then
    FAVORITES_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#FAVORITES_BINS[@]}" -eq 0 ]]; then
  echo "PG-FAVORITES-TESTS: FAILURE no crates/features/content/tests/postgres_favorites_*.rs test binaries discovered" >&2
  exit 1
fi

FAVORITES_LOG_FILE="$(mktemp -t pg-favorites-tests.XXXXXX.log)"
run_test_segment "PG-FAVORITES-TESTS" "wxlike-content" "postgres_" \
  "${FAVORITES_LOG_FILE}" "${FAVORITES_BINS[@]}"
echo "PG-FAVORITES-TESTS: OK"

CONTENT_BINS=()
for test_file in crates/features/content/tests/postgres_content_*.rs; do
  if [[ -e "${test_file}" ]]; then
    CONTENT_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#CONTENT_BINS[@]}" -eq 0 ]]; then
  echo "PG-CONTENT-TESTS: FAILURE no crates/features/content/tests/postgres_content_*.rs test binaries discovered" >&2
  exit 1
fi

CONTENT_LOG_FILE="$(mktemp -t pg-content-tests.XXXXXX.log)"
run_test_segment "PG-CONTENT-TESTS" "wxlike-content" "postgres_" \
  "${CONTENT_LOG_FILE}" "${CONTENT_BINS[@]}"
echo "PG-CONTENT-TESTS: OK"

# ---------------------------------------------------------------------------
# 5) wxlike-media 原生 PG 元数据（#683 Stage 3A）：
#    自动发现 crates/features/media/tests/postgres_*.rs；缺 WXLIKE_TEST_PG_URL 时
#    测试内部 early-return，CI 已注入并迁移，run_test_segment 要求 executed>0。
# ---------------------------------------------------------------------------
MEDIA_BINS=()
for test_file in crates/features/media/tests/postgres_*.rs; do
  if [[ -e "${test_file}" ]]; then
    MEDIA_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#MEDIA_BINS[@]}" -eq 0 ]]; then
  echo "PG-MEDIA-TESTS: FAILURE no crates/features/media/tests/postgres_*.rs test binaries discovered" >&2
  exit 1
fi

MEDIA_LOG_FILE="$(mktemp -t pg-media-tests.XXXXXX.log)"
run_test_segment "PG-MEDIA-TESTS" "wxlike-media" "postgres_" \
  "${MEDIA_LOG_FILE}" "${MEDIA_BINS[@]}"
echo "PG-MEDIA-TESTS: OK"


# ---------------------------------------------------------------------------
# 6) wxlike-admin 原生 PG 运行时（#683 Stage 3A）：
#    自动发现 crates/admin/tests/postgres_*.rs；缺 WXLIKE_TEST_PG_URL 时测试
#    内部 early-return，CI 已注入并迁移，run_test_segment 要求 executed>0。
# ---------------------------------------------------------------------------
ADMIN_BINS=()
for test_file in crates/admin/tests/postgres_*.rs; do
  if [[ -e "${test_file}" ]]; then
    ADMIN_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#ADMIN_BINS[@]}" -eq 0 ]]; then
  echo "PG-ADMIN-TESTS: FAILURE no crates/admin/tests/postgres_*.rs test binaries discovered" >&2
  exit 1
fi

ADMIN_LOG_FILE="$(mktemp -t pg-admin-tests.XXXXXX.log)"
run_test_segment "PG-ADMIN-TESTS" "wxlike-admin" "postgres_" \
  "${ADMIN_LOG_FILE}" "${ADMIN_BINS[@]}"
echo "PG-ADMIN-TESTS: OK"


LEDGER_BINS=()
for main_file in crates/ledger/tests/pg_*/main.rs; do
  if [[ -e "${main_file}" ]]; then
    LEDGER_BINS+=("$(basename "$(dirname "${main_file}")")")
  fi
done

if [[ "${#LEDGER_BINS[@]}" -eq 0 ]]; then
  echo "PG-LEDGER-TESTS: FAILURE no crates/ledger/tests/pg_*/main.rs test binaries discovered" >&2
  exit 1
fi

LEDGER_LOG_FILE="$(mktemp -t pg-ledger-tests.XXXXXX.log)"
run_test_segment "PG-LEDGER-TESTS" "wxlike-ledger" "pg_ledger_" \
  "${LEDGER_LOG_FILE}" "${LEDGER_BINS[@]}"
echo "PG-LEDGER-TESTS: OK"

COMMERCE_BINS=()
for test_file in crates/features/commerce/tests/postgres_commerce_*.rs; do
  if [[ -e "${test_file}" ]]; then
    COMMERCE_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#COMMERCE_BINS[@]}" -eq 0 ]]; then
  echo "PG-COMMERCE-TESTS: FAILURE no crates/features/commerce/tests/postgres_commerce_*.rs test binaries discovered" >&2
  exit 1
fi

COMMERCE_LOG_FILE="$(mktemp -t pg-commerce-tests.XXXXXX.log)"
run_test_segment "PG-COMMERCE-TESTS" "wxlike-commerce" "postgres_" \
  "${COMMERCE_LOG_FILE}" "${COMMERCE_BINS[@]}"
echo "PG-COMMERCE-TESTS: OK"

# ---------------------------------------------------------------------------
# 7) wxlike-identity 集成测试（#684 3B-2b）：自动发现声明了 postgres_ 测试函数的
#    测试二进制，不硬编码白名单：
#      * 顶层 crates/features/identity/tests/*.rs（corrupt/governance/concurrency/
#        postgres_parity/session_device_lifecycle 等）；
#      * 子目录 tests/<dir>/main.rs（当前为 qr_challenge_consent）；其 3 个 postgres_
#        用例拆分在 tests/qr_challenge_consent/*.rs 子模块里，随 main.rs 二进制一起编译，
#        因此发现时扫描该目录下全部 *.rs（main.rs + 子模块）。
#    只跑 filter postgres_；0 选中 / 0 执行 / failed>0 / cargo 非零均判失败。
# ---------------------------------------------------------------------------
IDENTITY_BINS=()
for test_file in crates/features/identity/tests/*.rs; do
  if [[ ! -e "${test_file}" ]]; then
    continue
  fi
  if grep -qE '^[[:space:]]*(pub(\([^)]*\))?[[:space:]]+)?(async[[:space:]]+)?fn[[:space:]]+postgres_[A-Za-z0-9_]+[[:space:]]*\(' \
    "${test_file}"; then
    IDENTITY_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

for main_file in crates/features/identity/tests/*/main.rs; do
  if [[ ! -e "${main_file}" ]]; then
    continue
  fi
  identity_bin_dir="$(dirname "${main_file}")"
  identity_bin_name="$(basename "${identity_bin_dir}")"
  # 扫描该二进制目录下全部 .rs（main.rs 与其 mod 子模块），覆盖拆分文件中的 postgres_ 用例。
  if grep -qE '^[[:space:]]*(pub(\([^)]*\))?[[:space:]]+)?(async[[:space:]]+)?fn[[:space:]]+postgres_[A-Za-z0-9_]+[[:space:]]*\(' \
    "${identity_bin_dir}"/*.rs; then
    IDENTITY_BINS+=("${identity_bin_name}")
  fi
done

if [[ "${#IDENTITY_BINS[@]}" -eq 0 ]]; then
  echo "PG-IDENTITY-TESTS: FAILURE no crates/features/identity/tests test binary declares a postgres_ test fn" >&2
  exit 1
fi

IDENTITY_LOG_FILE="$(mktemp -t pg-identity-tests.XXXXXX.log)"
run_test_segment "PG-IDENTITY-TESTS" "wxlike-identity" "postgres_" \
  "${IDENTITY_LOG_FILE}" "${IDENTITY_BINS[@]}"
echo "PG-IDENTITY-TESTS: OK"

# ---------------------------------------------------------------------------
# 8) wxlike-relations 原生 PG 仓储集成测试（#684 3B-5）：自动发现
#    crates/features/relations/tests/postgres_*.rs，filter `postgres_`。
#    缺 WXLIKE_TEST_PG_URL 时测试内部 early-return；CI 已注入并迁移，
#    run_test_segment 要求 executed>0。
# ---------------------------------------------------------------------------
RELATIONS_BINS=()
for test_file in crates/features/relations/tests/postgres_*.rs; do
  if [[ -e "${test_file}" ]]; then
    RELATIONS_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#RELATIONS_BINS[@]}" -eq 0 ]]; then
  echo "PG-RELATIONS-TESTS: FAILURE no crates/features/relations/tests/postgres_*.rs test binaries discovered" >&2
  exit 1
fi

RELATIONS_LOG_FILE="$(mktemp -t pg-relations-tests.XXXXXX.log)"
run_test_segment "PG-RELATIONS-TESTS" "wxlike-relations" "postgres_" \
  "${RELATIONS_LOG_FILE}" "${RELATIONS_BINS[@]}"
echo "PG-RELATIONS-TESTS: OK"

# ---------------------------------------------------------------------------
# 9) wxlike-video 原生 PG 仓储集成测试（#684 3B-3c）：自动发现
#    crates/video/tests/postgres_video_*.rs，filter `postgres_`。
# ---------------------------------------------------------------------------
VIDEO_BINS=()
for test_file in crates/video/tests/postgres_video_*.rs; do
  if [[ -e "${test_file}" ]]; then
    VIDEO_BINS+=("$(basename "${test_file}" .rs)")
  fi
done

if [[ "${#VIDEO_BINS[@]}" -eq 0 ]]; then
  echo "PG-VIDEO-TESTS: FAILURE no crates/video/tests/postgres_video_*.rs test binaries discovered" >&2
  exit 1
fi

VIDEO_LOG_FILE="$(mktemp -t pg-video-tests.XXXXXX.log)"
run_test_segment "PG-VIDEO-TESTS" "wxlike-video" "postgres_" \
  "${VIDEO_LOG_FILE}" "${VIDEO_BINS[@]}"
echo "PG-VIDEO-TESTS: OK"

exit 0
