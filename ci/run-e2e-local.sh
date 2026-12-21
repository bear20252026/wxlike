#!/usr/bin/env bash
# G16-04（#107）端到端 / 故障注入 / 容量门禁本地可执行 runner（E 段）。
#
# 能跑的套件真实执行；缺 server 二进制 / python 依赖时标 NOT_RUN 并说明，不产出假绿。
#   e2e   → tests/e2e/ci.sh（happy/error/timeout/restart + 故障/权限套件，自管 server 生命周期）
#   fault → tests/fault/run.py（故障注入；本 runner 负责起停 server，镜像 tests/e2e/ci.sh 环境）
#   perf  → tests/perf/run.py（容量预算；runner 自行 spawn server 并采 /health 样本）
#   all   → 顺序执行以上三套
#
# 退出码：0 全部 RUN 且通过；1 有套件 FAIL；3 有 NOT_RUN（缺依赖/二进制）且无 FAIL；2 用法错误。
# 用法：
#   bash ci/run-e2e-local.sh [--suite e2e|fault|perf|all] [--build] [--evidence-dir DIR]
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

SUITE="all"
BUILD=0
EVIDENCE="$ROOT/tests/e2e/evidence/local"
while [ $# -gt 0 ]; do
  case "$1" in
    --suite) SUITE="$2"; shift 2 ;;
    --build) BUILD=1; shift ;;
    --evidence-dir) EVIDENCE="$2"; shift 2 ;;
    -h|--help) sed -n '2,14p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

BIN="${WXLIKE_SERVER_BIN:-$ROOT/target/debug/wxlike-server}"
mkdir -p "$EVIDENCE"

FAIL=0; NOTRUN=0
record() { echo "[$1] $2"; case "$1" in FAIL) FAIL=1 ;; NOT_RUN) NOTRUN=1 ;; esac; }

ensure_binary() {
  if [ -x "$BIN" ]; then return 0; fi
  if [ "$BUILD" -eq 1 ]; then
    echo "== building wxlike-server (--build) =="
    cargo build --locked -p wxlike-server || return 1
    [ -x "$BIN" ] && return 0
  fi
  echo "NOT_RUN server-binary: 缺 $BIN（先 cargo build --locked -p wxlike-server，或 WXLIKE_SERVER_BIN=... 指向已构建二进制；也可加 --build）"
  return 3
}

run_e2e() {
  echo "===== e2e (tests/e2e/ci.sh) ====="
  ensure_binary || { record NOT_RUN e2e; return; }
  WXLIKE_SERVER_BIN="$BIN" WXLIKE_E2E_EVIDENCE="$EVIDENCE/e2e" bash tests/e2e/ci.sh
  local rc=$?
  if [ $rc -eq 0 ]; then record PASS e2e; else record FAIL "e2e(rc=$rc)"; fi
}

FAULT_PID=""
FAULT_PORT=18098
FAULT_BASE="http://127.0.0.1:${FAULT_PORT}"
FAULT_TOKEN="fault-$(date +%s)-$RANDOM"
FAULT_TMP="$(mktemp -d)"

stop_fault_server() {
  if [ -n "$FAULT_PID" ] && kill -0 "$FAULT_PID" 2>/dev/null; then
    kill -TERM "$FAULT_PID" 2>/dev/null || true
    for _ in $(seq 1 100); do kill -0 "$FAULT_PID" 2>/dev/null || break; sleep 0.1; done
    kill -KILL "$FAULT_PID" 2>/dev/null || true
    wait "$FAULT_PID" 2>/dev/null || true
  fi
  FAULT_PID=""
}
trap stop_fault_server EXIT

start_fault_server() {
  WXLIKE_DB="$FAULT_TMP/wxlike.db" \
  WXLIKE_MEDIA_DIR="$FAULT_TMP/media" \
  WXLIKE_HTTP="127.0.0.1:${FAULT_PORT}" \
  WXLIKE_QUIC="127.0.0.1:19444" \
  WXLIKE_MQ=memory \
  WXLIKE_DEV_INSECURE=1 \
  WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1 \
  WXLIKE_DEV_FAUCET=1 \
  WXLIKE_ADMIN_TOKEN="$FAULT_TOKEN" \
  WXLIKE_LIVE_INGEST_SECRET="fault-ingest-$RANDOM" \
    "$BIN" >"$FAULT_TMP/server.log" 2>&1 &
  FAULT_PID=$!
  for _ in $(seq 1 120); do
    if curl --noproxy '*' -fsS "$FAULT_BASE/health" >/dev/null 2>&1; then return 0; fi
    if ! kill -0 "$FAULT_PID" 2>/dev/null; then
      echo "[fault] server exited during startup" >&2; cat "$FAULT_TMP/server.log" >&2; return 1
    fi
    sleep 0.25
  done
  echo "[fault] server did not become healthy" >&2; cat "$FAULT_TMP/server.log" >&2; return 1
}

run_fault() {
  echo "===== fault (tests/fault/run.py) ====="
  if ! command -v python3 >/dev/null 2>&1; then record NOT_RUN fault; return; fi
  ensure_binary || { record NOT_RUN fault; return; }
  start_fault_server || { record FAIL fault-server-start; return; }
  python3 tests/fault/run.py \
    --base-url "$FAULT_BASE" --admin-token "$FAULT_TOKEN" \
    --server-bin "$BIN" --suite all --evidence-dir "$EVIDENCE/fault"
  local rc=$?
  stop_fault_server
  if [ $rc -eq 0 ]; then record PASS fault; else record FAIL "fault(rc=$rc)"; fi
}

run_perf() {
  echo "===== perf (tests/perf/run.py) ====="
  if ! command -v python3 >/dev/null 2>&1; then record NOT_RUN perf; return; fi
  ensure_binary || { record NOT_RUN perf; return; }
  python3 tests/perf/run.py \
    --server-bin "$BIN" \
    --budgets ci/jobs/performance/budgets.json \
    --evidence-dir "$EVIDENCE/perf"
  local rc=$?
  if [ $rc -eq 0 ]; then record PASS perf; else record FAIL "perf(rc=$rc)"; fi
}

case "$SUITE" in
  e2e) run_e2e ;;
  fault) run_fault ;;
  perf) run_perf ;;
  all) run_e2e; run_fault; run_perf ;;
  *) echo "unknown --suite: $SUITE（e2e|fault|perf|all）" >&2; exit 2 ;;
esac

echo
echo "===== e2e/fault/perf summary ====="
if [ "$FAIL" -eq 1 ]; then echo "local e2e: FAIL"; exit 1; fi
if [ "$NOTRUN" -eq 1 ]; then echo "local e2e: NOT_RUN (missing dependencies; no fake green)"; exit 3; fi
echo "local e2e: all RUN and PASS"
exit 0
