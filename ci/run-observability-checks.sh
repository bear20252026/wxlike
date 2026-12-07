#!/usr/bin/env bash
# G16-05（#107）可观测性与恢复演练本地检查入口（E 段）。
#
#   health    健康端点 GET /health（无运行环境默认 NOT_RUN；--require-live 时失败即 FAIL）
#   metrics   GET /metrics（需 WXLIKE_ADMIN_TOKEN；缺 token/服务 → NOT_RUN）
#   logs      结构化日志字段 + 密钥脱敏扫描（--log-file 或 WXLIKE_LOG_FILE；缺文件 → NOT_RUN）
#   recovery  恢复 runbook/脚本齐备性静态检查；--drill 时实跑 restore-drill（缺备份/工具 → NOT_RUN）
#   all       顺序执行以上检查
#
# 无真实环境时如实标 NOT_RUN（exit 3），不产出假绿；真实端点不健康 / 日志缺字段 /
# 恢复脚本缺失则 FAIL（exit 1）。
#
# 用法：
#   bash ci/run-observability-checks.sh [all|health|metrics|logs|recovery]
#       [--base-url URL] [--admin-token TOKEN] [--log-file FILE]
#       [--require-live] [--drill] [--backup DIR] [--server-bin FILE]
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TARGET="all"
BASE_URL="${WXLIKE_BASE_URL:-http://127.0.0.1:8099}"
ADMIN_TOKEN="${WXLIKE_ADMIN_TOKEN:-}"
LOG_FILE="${WXLIKE_LOG_FILE:-}"
REQUIRE_LIVE=0
DRILL=0
BACKUP_DIR=""
SERVER_BIN="${WXLIKE_SERVER_BIN:-$ROOT/target/debug/wxlike-server}"
EVIDENCE="$ROOT/tests/e2e/evidence/observability"

while [ $# -gt 0 ]; do
  case "$1" in
    all|health|metrics|logs|recovery) TARGET="$1"; shift ;;
    --base-url) BASE_URL="$2"; shift 2 ;;
    --admin-token) ADMIN_TOKEN="$2"; shift 2 ;;
    --log-file) LOG_FILE="$2"; shift 2 ;;
    --require-live) REQUIRE_LIVE=1; shift ;;
    --drill) DRILL=1; shift ;;
    --backup) BACKUP_DIR="$2"; shift 2 ;;
    --server-bin) SERVER_BIN="$2"; shift 2 ;;
    -h|--help) sed -n '2,16p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

FAIL=0; NOTRUN=0
record() { echo "[$1] $2"; case "$1" in FAIL) FAIL=1 ;; NOT_RUN) NOTRUN=1 ;; esac; }

check_health() {
  echo "===== health: $BASE_URL/health ====="
  if ! command -v curl >/dev/null 2>&1; then record NOT_RUN health; return; fi
  local body rc
  body="$(curl --noproxy '*' -fsS --max-time 5 "$BASE_URL/health" 2>/tmp/health.err)"
  rc=$?
  if [ $rc -ne 0 ]; then
    if [ "$REQUIRE_LIVE" -eq 1 ]; then record FAIL "health（--require-live 但不可达：$(head -1 /tmp/health.err)）"; else record NOT_RUN "health（无运行中的 server：$(head -1 /tmp/health.err)；启动后重跑或加 --require-live）"; fi
    return
  fi
  if ! echo "$body" | grep -q '"ok"[[:space:]]*:[[:space:]]*true'; then
    record FAIL "health 返回非 ok: $body"; return
  fi
  echo "  health OK: $body"
  record PASS health
}

check_metrics() {
  echo "===== metrics: $BASE_URL/metrics ====="
  if ! command -v curl >/dev/null 2>&1; then record NOT_RUN metrics; return; fi
  if [ -z "$ADMIN_TOKEN" ]; then
    record NOT_RUN "metrics（缺 WXLIKE_ADMIN_TOKEN；/metrics 需管理员令牌，匿名 404）"; return
  fi
  local code body
  code="$(curl --noproxy '*' -sS -o /tmp/metrics.body -w '%{http_code}' --max-time 5 \
    -H "Authorization: Bearer $ADMIN_TOKEN" "$BASE_URL/metrics" 2>/tmp/metrics.err)"
  if [ "$code" = "000" ]; then record NOT_RUN "metrics（server 不可达：$(head -1 /tmp/metrics.err)）"; return; fi
  if [ "$code" != "200" ]; then record FAIL "metrics HTTP $code（令牌/权限或端点问题）"; return; fi
  body="$(cat /tmp/metrics.body)"
  if ! echo "$body" | grep -q 'wxlike_'; then
    record FAIL "metrics 200 但未见 wxlike_ 指标前缀"; return
  fi
  echo "  metrics OK（$(echo "$body" | grep -c '^wxlike_') 条 wxlike_ 指标行）"
  record PASS metrics
}

check_logs() {
  echo "===== logs: $LOG_FILE ====="
  if [ -z "$LOG_FILE" ]; then
    record NOT_RUN "logs（缺 --log-file 或 WXLIKE_LOG_FILE；server 日志为 JSON Lines 时可检查字段）"; return
  fi
  if [ ! -f "$LOG_FILE" ]; then record NOT_RUN "logs（文件不存在：$LOG_FILE）"; return; fi
  if ! command -v python3 >/dev/null 2>&1; then record NOT_RUN logs; return; fi
  python3 tools/observability/check_log_fields.py "$LOG_FILE"
  local rc=$?
  if [ $rc -ne 0 ]; then record FAIL "log-fields(rc=$rc)"; else record PASS log-fields; fi
  if [ -f deploy/production/check-log-redaction.py ]; then
    python3 deploy/production/check-log-redaction.py "$LOG_FILE"
    local rrc=$?
    if [ $rrc -ne 0 ]; then record FAIL "log-redaction(rc=$rrc)"; else record PASS log-redaction; fi
  fi
}

check_recovery() {
  echo "===== recovery: runbooks + backup/restore scripts ====="
  local missing=0
  for f in \
    deploy/runbooks/backup-restore.md \
    deploy/runbooks/incident.md \
    deploy/runbooks/rollback.md \
    deploy/runbooks/migration.md \
    deploy/runbooks/release.md \
    deploy/production/backup.sh \
    deploy/production/restore-drill.sh \
    deploy/production/up.sh \
    deploy/production/check-log-redaction.py \
    deploy/production/observability.md; do
    if [ ! -f "$f" ]; then echo "  MISSING $f"; missing=1; fi
  done
  for s in deploy/production/backup.sh deploy/production/restore-drill.sh deploy/production/up.sh; do
    if [ -f "$s" ] && [ ! -x "$s" ]; then echo "  NOT-EXECUTABLE $s"; missing=1; fi
  done
  if [ $missing -ne 0 ]; then record FAIL recovery-static; else echo "  runbook/脚本齐备且可执行"; record PASS recovery-static; fi

  if [ "$DRILL" -eq 1 ]; then
    if [ -z "$BACKUP_DIR" ] || [ ! -d "$BACKUP_DIR" ]; then
      record NOT_RUN "recovery-drill（--backup DIR 缺失或不存在；restore-drill 需要真实备份目录）"; return
    fi
    if ! command -v sqlite3 >/dev/null 2>&1; then
      record NOT_RUN "recovery-drill（缺 sqlite3；SQLite 恢复演练需要它；PG 恢复另需 PG 实例，见 G00-04 阻塞）"; return
    fi
    mkdir -p "$EVIDENCE/restore-drill"
    bash deploy/production/restore-drill.sh --backup "$BACKUP_DIR" --out "$EVIDENCE/restore-drill" --server-bin "$SERVER_BIN"
    local rc=$?
    if [ $rc -eq 0 ]; then record PASS recovery-drill; else record FAIL "recovery-drill(rc=$rc)"; fi
  else
    echo "  （未加 --drill：仅静态检查；实跑恢复演练需 --drill --backup DIR）"
  fi
}

case "$TARGET" in
  health) check_health ;;
  metrics) check_metrics ;;
  logs) check_logs ;;
  recovery) check_recovery ;;
  all) check_health; check_metrics; check_logs; check_recovery ;;
esac

echo
echo "===== observability summary ====="
if [ "$FAIL" -eq 1 ]; then echo "observability: FAIL"; exit 1; fi
if [ "$NOTRUN" -eq 1 ]; then echo "observability: NOT_RUN (no live environment / missing inputs; no fake green)"; exit 3; fi
echo "observability: all applicable checks PASS"
exit 0
