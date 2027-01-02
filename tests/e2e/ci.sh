#!/usr/bin/env bash
# CI driver for the native server: covers happy path, error paths, timeouts,
# a real restart on the same PostgreSQL instance, and the fault/privilege suites.
#
# The full stack is PG-only: the server connects to a real PostgreSQL instance.
# The DSN comes from WXLIKE_PG_URL (or WXLIKE_TEST_PG_URL); there is no SQLite
# file fallback. If neither is set the driver fails explicitly instead of
# silently booting a legacy SQLite profile.
#
#   tests/e2e/ci.sh                     # builds are done by the workflow
#   WXLIKE_SERVER_BIN=target/debug/wxlike-server tests/e2e/ci.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN="${WXLIKE_SERVER_BIN:-$ROOT/target/debug/wxlike-server}"
PORT="${WXLIKE_E2E_PORT:-18099}"
BASE="http://127.0.0.1:${PORT}"
TMP="$(mktemp -d)"
EVIDENCE="${WXLIKE_E2E_EVIDENCE:-$TMP/evidence}"
ADMIN_TOKEN="e2e-$(date +%s)-$RANDOM"
PYTHON="${PYTHON:-python3}"
PG_URL="${WXLIKE_PG_URL:-${WXLIKE_TEST_PG_URL:-}}"
if [ -z "$PG_URL" ]; then
  echo "[e2e] WXLIKE_PG_URL/WXLIKE_TEST_PG_URL 未设置：full-stack 已 PG-only，拒绝回退 SQLite" >&2
  exit 1
fi
mkdir -p "$EVIDENCE"
PID=""

if [ ! -x "$BIN" ]; then
  echo "server binary not found: $BIN" >&2
  exit 1
fi

stop_server() {
  if [ -n "$PID" ] && kill -0 "$PID" 2>/dev/null; then
    kill -TERM "$PID"
    for _ in $(seq 1 100); do
      kill -0 "$PID" 2>/dev/null || break
      sleep 0.1
    done
    kill -0 "$PID" 2>/dev/null && kill -KILL "$PID" || true
    wait "$PID" 2>/dev/null || true
  fi
  PID=""
}

cleanup() {
  stop_server
  if [ -z "${WXLIKE_E2E_EVIDENCE:-}" ]; then rm -rf "$TMP"; fi
}
trap cleanup EXIT

start_server() {
  WXLIKE_STORAGE=postgres \
  WXLIKE_PG_URL="$PG_URL" \
  WXLIKE_TEST_PG_URL="$PG_URL" \
  WXLIKE_PG_PARTIAL_OPT_IN=1 \
  WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1 \
  WXLIKE_MEDIA_DIR="$TMP/media" \
  WXLIKE_HTTP="127.0.0.1:${PORT}" \
  WXLIKE_QUIC="127.0.0.1:19443" \
  WXLIKE_MQ=memory \
  WXLIKE_DEV_INSECURE=1 \
  WXLIKE_DEV_FAUCET=1 \
  WXLIKE_ADMIN_TOKEN="$ADMIN_TOKEN" \
  WXLIKE_LIVE_INGEST_SECRET="e2e-ingest-$RANDOM" \
    "$BIN" >"$TMP/server.log" 2>&1 &
  PID=$!
  for _ in $(seq 1 120); do
    if curl --noproxy '*' -fsS "$BASE/health" >/dev/null 2>&1; then return 0; fi
    if ! kill -0 "$PID" 2>/dev/null; then
      echo "[e2e] server exited during startup" >&2
      cat "$TMP/server.log" >&2
      return 1
    fi
    sleep 0.25
  done
  echo "[e2e] server did not become healthy" >&2
  cat "$TMP/server.log" >&2
  return 1
}

run_e2e() {
  "$PYTHON" "$ROOT/tests/e2e/run.py" \
    --base-url "$BASE" --admin-token "$ADMIN_TOKEN" \
    --suite "$1" --evidence-dir "$EVIDENCE"
}

echo "[e2e] starting native server on $BASE"
start_server
run_e2e all

# 0.6.0 真实 HTTP/WS 冒烟（强化断言：风控超阈值必须 429 + 正 retry_after_ms；
# 登出后 /api/conversations 纯文本 401、/api/me JSON 401）。附加到已运行的 server
# （--base-url），不起新进程；证据写入 $EVIDENCE 供 CI 汇总与 artifact 上传。
echo "[e2e] 0.6.0 real HTTP/WS smoke (strengthened 429/401 assertions)"
"$PYTHON" "$ROOT/tests/e2e/smoke_0_6_0.py" \
  --base-url "$BASE" --evidence-dir "$EVIDENCE"

run_e2e restart-seed

echo "[e2e] SIGTERM, restart on the same PostgreSQL instance"
stop_server
start_server
run_e2e restart-recovery

echo "[e2e] fault and privilege suites"
# restart-during-send is covered here by restart-seed/restart-recovery; the
# docker --restart-cmd variant is exercised by containers/server/smoke.sh.
for suite in privileges migration; do
  "$PYTHON" "$ROOT/tests/fault/run.py" \
    --base-url "$BASE" --admin-token "$ADMIN_TOKEN" \
    --suite "$suite" --evidence-dir "$EVIDENCE" \
    --server-bin "$BIN"
done

echo "[e2e] passed; evidence in $EVIDENCE"
