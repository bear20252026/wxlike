#!/usr/bin/env bash
# G00-04 PG 生产化演练：可复用的「受控停写窗口」脚本（本地 PG19 演练版）。
#
# 流程：停写(DB 级 read-only) -> 窗口内快照(pg_dump，可选 SQLite VACUUM INTO)
#       -> 导入/恢复到临时库 -> 一致性校验 -> resume(RESET) -> 恢复后写探针。
#
# 重要诚实边界：
#   * 本脚本在【本地自建 PG19 实例】上真实执行，没有生产流量、没有生产停写信号、
#     没有真实连接池/副本拓扑。它证明的是「脚本可复用 + 停写/拒绝/恢复机制在 PG19
#     上成立 + 窗口时长与一致性可度量」，【不是生产割接验收】。
#   * 生产环境的停写信号、应用侧协调、连接池排空、副本/主从切换由 owner: ops 负责，
#     见 docs/ops/pg-cutover-runbook.md「剩余 blocker」。
#
# 机制：ALTER DATABASE <db> SET default_transaction_read_only=on；
#       新会话的写事务被拒（SQLSTATE 25006 cannot execute ... in a read-only transaction），
#       读事务不受影响。resume 用 RESET 并以新会话写探针证明恢复。
#
# 用法（在自建实例 55501 上）：
#   PGPORT=55501 PGDATABASE=drill_window \
#   WORK_DIR=/home/user/pg-drill/window \
#   OUTPUT_JSON=/home/user/pg-drill/json/stop-window.json \
#   bash scripts/pg_stop_write_window.sh
#
# 可调环境变量：
#   PGHOST(127.0.0.1) PGPORT(55501) PGUSER(postgres) PGPASSWORD(可选)
#   PGDATABASE(drill_window) PGMAINT_DB(postgres) PSQL(psql) PG_DUMP(pg_dump)
#   BLOCKED_PROBES(5) INIT_DEMO(1) KEEP_RESTORE_DB(0)
#   SQLITE_SNAPSHOT(可选，窗口内对该 SQLite 做 VACUUM INTO 一致性快照)
#   WORK_DIR(默认 mktemp -d) OUTPUT_JSON(默认 $WORK_DIR/stop-window.json)
set -euo pipefail

PGHOST="${PGHOST:-127.0.0.1}"
PGPORT="${PGPORT:-55501}"
PGUSER="${PGUSER:-postgres}"
PGDATABASE="${PGDATABASE:-drill_window}"
PGMAINT_DB="${PGMAINT_DB:-postgres}"
PSQL="${PSQL:-psql}"
PG_DUMP="${PG_DUMP:-pg_dump}"
BLOCKED_PROBES="${BLOCKED_PROBES:-5}"
INIT_DEMO="${INIT_DEMO:-1}"
KEEP_RESTORE_DB="${KEEP_RESTORE_DB:-0}"
SQLITE_SNAPSHOT="${SQLITE_SNAPSHOT:-}"
WORK_DIR="${WORK_DIR:-$(mktemp -d /tmp/pg-stop-window-XXXXXX)}"
OUTPUT_JSON="${OUTPUT_JSON:-$WORK_DIR/stop-window.json}"
RESTORE_DB="${PGDATABASE}_restore"
mkdir -p "$WORK_DIR"

export PGHOST PGPORT PGUSER PGPASSWORD="${PGPASSWORD:-}"
PSQL_COMMON=(-X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PGPORT" -U "$PGUSER")

log() { echo "[stop-window $(date -u +%FT%TZ)] $*"; }

psql_maint() { "$PSQL" "${PSQL_COMMON[@]}" -d "$PGMAINT_DB" "$@"; }
psql_target() { "$PSQL" "${PSQL_COMMON[@]}" -d "$PGDATABASE" "$@"; }
scalar() { "$PSQL" "${PSQL_COMMON[@]}" -d "$1" -At -c "$2"; }

now_ms() { date +%s%3N; }
now_iso() { date -u +%Y-%m-%dT%H:%M:%SZ; }

# --- 0. 前置检查 -----------------------------------------------------------
log "preflight: psql connectivity to $PGHOST:$PGPORT/$PGMAINT_DB"
SERVER_VERSION="$(scalar "$PGMAINT_DB" "SHOW server_version;")"
log "server_version=$SERVER_VERSION"
[ -n "$SERVER_VERSION" ] || { echo "cannot connect to PG" >&2; exit 2; }

# 目标库不存在则创建（只在自建演练实例上；绝不触碰共享 5432 集群生命周期）。
DB_EXISTS="$(scalar "$PGMAINT_DB" "SELECT count(*) FROM pg_database WHERE datname='$PGDATABASE';")"
if [ "$DB_EXISTS" = "0" ]; then
  log "creating database $PGDATABASE"
  psql_maint -c "CREATE DATABASE \"$PGDATABASE\" ENCODING 'UTF8' TEMPLATE template0;"
fi

# 重跑安全：先清掉上一轮可能残留的只读 GUC，再做种子写入。
psql_maint -c "ALTER DATABASE \"$PGDATABASE\" RESET default_transaction_read_only;" >/dev/null

if [ "$INIT_DEMO" = "1" ]; then
  log "init demo table window_demo (idempotent)"
  psql_target -v ON_ERROR_STOP=1 -c "
    CREATE TABLE IF NOT EXISTS window_demo (
      id BIGINT PRIMARY KEY, note TEXT NOT NULL, amount BIGINT NOT NULL
    );
    INSERT INTO window_demo(id,note,amount)
    SELECT g, 'window-demo-'||g, 1000 + (g*137)%90000
    FROM generate_series(1,12) AS g
    ON CONFLICT (id) DO NOTHING;"
fi

read -r BEFORE_COUNT BEFORE_SUM < <(psql_target -At -F ' ' -c \
  "SELECT count(*), COALESCE(sum(amount),0) FROM window_demo;")
log "before window: count=$BEFORE_COUNT sum=$BEFORE_SUM"

# --- 1. 停写窗口开始 -------------------------------------------------------
START_ISO="$(now_iso)"; START_MS="$(now_ms)"
log "STOP WRITE window start $START_ISO ($START_MS)"
psql_maint -c "ALTER DATABASE \"$PGDATABASE\" SET default_transaction_read_only = on;"
sleep 1

# --- 2. 窗口内被拒写入探针 -------------------------------------------------
BLOCKED=0; SQLSTATES=""; SAMPLE_ERROR=""
for i in $(seq 1 "$BLOCKED_PROBES"); do
  PROBE_ID=$((900000 + i))
  set +e
  ERR="$(psql_target -v VERBOSITY=sqlstate -c \
    "INSERT INTO window_demo(id,note,amount) VALUES ($PROBE_ID,'blocked-probe',1);" 2>&1)"
  RC=$?
  set -e
  if [ "$RC" -ne 0 ] && printf '%s' "$ERR" | grep -q '25006'; then
    BLOCKED=$((BLOCKED + 1))
    SQLSTATES="${SQLSTATES:+$SQLSTATES,}25006"
    [ -z "$SAMPLE_ERROR" ] && SAMPLE_ERROR="$(printf '%s' "$ERR" | head -1)"
  else
    log "WARNING: probe $i was NOT rejected (rc=$RC): $ERR"
  fi
done
log "blocked_writes=$BLOCKED/$BLOCKED_PROBES"

# --- 3. 窗口内只读校验（停写期间读仍可用） --------------------------------
read -r DURING_COUNT DURING_SUM < <(psql_target -At -F ' ' -c \
  "SELECT count(*), COALESCE(sum(amount),0) FROM window_demo;")
log "during read-only: count=$DURING_COUNT sum=$DURING_SUM"

# --- 4. 窗口内快照：pg_dump 一致性逻辑快照 ---------------------------------
DUMP_FILE="$WORK_DIR/window-dump.sql"
"$PG_DUMP" -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$PGDATABASE" \
  --no-owner --no-privileges --format=plain -f "$DUMP_FILE"
DUMP_BYTES="$(stat -c%s "$DUMP_FILE")"
DUMP_SHA="$(sha256sum "$DUMP_FILE" | awk '{print $1}')"
log "pg_dump snapshot: $DUMP_FILE bytes=$DUMP_BYTES sha256=$DUMP_SHA"

# 可选：SQLite 一致性快照（VACUUM INTO），用于割接源侧快照演练。
SQLITE_SNAP_FILE=""
SQLITE_SNAP_SHA=""
if [ -n "$SQLITE_SNAPSHOT" ] && [ -f "$SQLITE_SNAPSHOT" ]; then
  SQLITE_SNAP_FILE="$WORK_DIR/window-sqlite-snapshot.db"
  rm -f "$SQLITE_SNAP_FILE"
  # 用标准库 sqlite3 执行 VACUUM INTO（不依赖 sqlite3 CLI）；best-effort，
  # 失败只告警，不阻断 PG 停写窗口主证据。
  if python3 - "$SQLITE_SNAPSHOT" "$SQLITE_SNAP_FILE" <<'PY'
import sqlite3, sys
src, dst = sys.argv[1], sys.argv[2]
conn = sqlite3.connect(f"file:{src}?mode=ro", uri=True)
try:
    conn.execute("VACUUM INTO ?", (dst,))
finally:
    conn.close()
PY
  then
    SQLITE_SNAP_SHA="$(sha256sum "$SQLITE_SNAP_FILE" | awk '{print $1}')"
    log "sqlite VACUUM INTO: $SQLITE_SNAP_FILE sha256=$SQLITE_SNAP_SHA"
  else
    log "WARNING: sqlite VACUUM INTO failed; continuing without SQLite snapshot"
    SQLITE_SNAP_FILE=""
  fi
fi

# --- 5. 窗口内导入/恢复到临时库（真实 psql 还原） --------------------------
psql_maint -c "DROP DATABASE IF EXISTS \"$RESTORE_DB\" WITH (FORCE);"
psql_maint -c "CREATE DATABASE \"$RESTORE_DB\" ENCODING 'UTF8' TEMPLATE template0;"
"$PSQL" "${PSQL_COMMON[@]}" -d "$RESTORE_DB" -v ON_ERROR_STOP=1 -q -f "$DUMP_FILE"
read -r RESTORED_COUNT RESTORED_SUM < <("$PSQL" "${PSQL_COMMON[@]}" -d "$RESTORE_DB" -At -F ' ' -c \
  "SELECT count(*), COALESCE(sum(amount),0) FROM window_demo;")
log "restored import: count=$RESTORED_COUNT sum=$RESTORED_SUM"

# --- 6. 一致性校验 ---------------------------------------------------------
CONSISTENT="false"
if [ "$DURING_COUNT" = "$BEFORE_COUNT" ] && [ "$DURING_SUM" = "$BEFORE_SUM" ] \
   && [ "$RESTORED_COUNT" = "$BEFORE_COUNT" ] && [ "$RESTORED_SUM" = "$BEFORE_SUM" ]; then
  CONSISTENT="true"
fi
log "consistency=$CONSISTENT"

# --- 7. 窗口结束 / resume --------------------------------------------------
END_ISO="$(now_iso)"; END_MS="$(now_ms)"
DURATION_MS=$((END_MS - START_MS))
log "STOP WRITE window end $END_ISO duration_ms=$DURATION_MS"

psql_maint -c "ALTER DATABASE \"$PGDATABASE\" RESET default_transaction_read_only;"
sleep 1
# resume 后新会话写探针必须成功
POST_PROBE_ID=$((900000 + BLOCKED_PROBES + 1))
psql_target -c "INSERT INTO window_demo(id,note,amount) VALUES ($POST_PROBE_ID,'post-resume-probe',1);" >/dev/null
POST_WRITE_OK="true"
read -r AFTER_COUNT AFTER_SUM < <(psql_target -At -F ' ' -c \
  "SELECT count(*), COALESCE(sum(amount),0) FROM window_demo;")
log "after resume: count=$AFTER_COUNT sum=$AFTER_SUM post_resume_write_ok=$POST_WRITE_OK"

# 清理临时恢复库（保留 dump 文件作为证据）
if [ "$KEEP_RESTORE_DB" != "1" ]; then
  psql_maint -c "DROP DATABASE IF EXISTS \"$RESTORE_DB\" WITH (FORCE);" >/dev/null
fi

# --- 8. 组装 JSON ----------------------------------------------------------
export START_ISO START_MS END_ISO END_MS DURATION_MS
export SERVER_VERSION PGDATABASE PGHOST PGPORT
export BLOCKED BLOCKED_PROBES SQLSTATES SAMPLE_ERROR
export BEFORE_COUNT BEFORE_SUM DURING_COUNT DURING_SUM AFTER_COUNT AFTER_SUM
export RESTORED_COUNT RESTORED_SUM CONSISTENT POST_WRITE_OK
export DUMP_FILE DUMP_BYTES DUMP_SHA SQLITE_SNAP_FILE SQLITE_SNAP_SHA
export OUTPUT_JSON
python3 - <<'PY'
import json, os
def i(k, d=0):
    try: return int(os.environ.get(k, d))
    except ValueError: return d
payload = {
    "drill": "pg-controlled-stop-write-window",
    "mode": "NON-PRODUCTION LOCAL DRILL — 非生产窗口；不代表生产割接验收",
    "generated_at_utc": __import__("datetime").datetime.now(__import__("datetime").timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "instance": {"host": os.environ["PGHOST"], "port": i("PGPORT"), "server_version": os.environ["SERVER_VERSION"]},
    "target_database": os.environ["PGDATABASE"],
    "window": {
        "start_iso": os.environ["START_ISO"], "start_ms": i("START_MS"),
        "end_iso": os.environ["END_ISO"], "end_ms": i("END_MS"),
        "duration_ms": i("DURATION_MS"),
    },
    "stop_mechanism": "ALTER DATABASE ... SET default_transaction_read_only=on; writes rejected SQLSTATE 25006; reads allowed",
    "blocked_writes": {
        "attempted": i("BLOCKED_PROBES"), "rejected": i("BLOCKED"),
        "sqlstates": [s for s in os.environ["SQLSTATES"].split(",") if s],
        "sample_error": os.environ["SAMPLE_ERROR"],
    },
    "resume": {"reset_done": True, "post_resume_write_ok": os.environ["POST_WRITE_OK"] == "true"},
    "row_counts": {
        "before": {"count": i("BEFORE_COUNT"), "sum_amount": i("BEFORE_SUM")},
        "during_readonly": {"count": i("DURING_COUNT"), "sum_amount": i("DURING_SUM")},
        "restored_import": {"count": i("RESTORED_COUNT"), "sum_amount": i("RESTORED_SUM")},
        "after_resume": {"count": i("AFTER_COUNT"), "sum_amount": i("AFTER_SUM")},
    },
    "snapshot": {
        "method": "pg_dump plain SQL (consistent, read-only session)",
        "file": os.environ["DUMP_FILE"], "bytes": i("DUMP_BYTES"), "sha256": os.environ["DUMP_SHA"],
        "sqlite_vacuum_into": os.environ["SQLITE_SNAP_FILE"] or None,
        "sqlite_sha256": os.environ["SQLITE_SNAP_SHA"] or None,
    },
    "verify": {
        "during_matches_before": i("DURING_COUNT") == i("BEFORE_COUNT") and i("DURING_SUM") == i("BEFORE_SUM"),
        "restored_matches_before": i("RESTORED_COUNT") == i("BEFORE_COUNT") and i("RESTORED_SUM") == i("BEFORE_SUM"),
        "consistent": os.environ["CONSISTENT"] == "true",
    },
    "notes": "本地自建 PG19 实例演练；生产停写信号/应用协调/连接池排空/主从拓扑为 owner: ops 阻塞项。",
}
with open(os.environ["OUTPUT_JSON"], "w", encoding="utf-8") as f:
    json.dump(payload, f, ensure_ascii=False, indent=2)
    f.write("\n")
print(json.dumps(payload, ensure_ascii=False, indent=2))
PY

log "JSON evidence -> $OUTPUT_JSON"
# 断言：被拒次数=探针数、一致性成立、resume 写成功
[ "$BLOCKED" = "$BLOCKED_PROBES" ] || { echo "FAIL: blocked $BLOCKED != $BLOCKED_PROBES" >&2; exit 1; }
[ "$CONSISTENT" = "true" ] || { echo "FAIL: consistency check failed" >&2; exit 1; }
[ "$POST_WRITE_OK" = "true" ] || { echo "FAIL: post-resume write failed" >&2; exit 1; }
log "stop-write window drill: OK"
