#!/usr/bin/env bash
# G00-04 PG 生产化演练：PostgreSQL 19.0 物理备份/恢复演练（pg_basebackup + WAL 归档）。
#
# 流程（全部在本地自建实例 A:55501 与新实例 55503 上）：
#   1. 在 A 上建演练库 drill_restore，造钱包 + 双分录 + 普通表；
#   2. 强制 WAL 切换并归档，记录最后归档时间 T_last_archive；
#   3. pg_basebackup 全量物理备份到 BACKUP_DIR，pg_verifybackup 校验；
#   4. 备份后写一条“故障点尾部事务”（不切换 WAL、不归档），记录 T_fail，
#      模拟最后一段 WAL 尚未归档即故障 -> RPO = T_fail - T_last_archive；
#   5. 把备份复制到新数据目录 RESTORE_DIR，配 restore_command + recovery.signal，
#      在新端口 55503 启动恢复实例，测量 RTO（开始恢复 -> 可查询）；
#   6. 在恢复实例上跑一致性查询：表数、行数、钱包合计、分录借贷守恒；
#   7. 输出 JSON 报告（RTO/RPO、pg_verifybackup 输出、源/恢复对比、结论）。
#
# 诚实边界：本地单实例、本地归档、无异地备份/副本/连接池；生产备份演练窗口、
# 异地备份、恢复决策与 RTO/RPO 验收由 owner: dba/ops 负责（见 runbook blocker）。
#
# 用法：
#   PGPORT=55501 WAL_DIR=/home/user/pg-drill/wal \
#   BACKUP_DIR=/home/user/pg-drill/restore/backup \
#   RESTORE_DIR=/home/user/pg-drill/restore/data REC_PORT=55503 \
#   OUTPUT_JSON=/home/user/pg-drill/json/restore-drill.json \
#   bash scripts/pg_physical_restore_drill.sh
set -euo pipefail

PGHOST="${PGHOST:-127.0.0.1}"
PGPORT="${PGPORT:-55501}"
PGUSER="${PGUSER:-postgres}"
SRC_DB="${SRC_DB:-drill_restore}"
REC_PORT="${REC_PORT:-55503}"
WAL_DIR="${WAL_DIR:-/home/user/pg-drill/wal}"
BACKUP_DIR="${BACKUP_DIR:-/home/user/pg-drill/restore/backup}"
RESTORE_DIR="${RESTORE_DIR:-/home/user/pg-drill/restore/data}"
RUN_DIR="${RUN_DIR:-/home/user/pg-drill/restore}"
OUTPUT_JSON="${OUTPUT_JSON:-$RUN_DIR/restore-drill.json}"
PG_BIN="${PG_BIN:-/usr/lib/postgresql/19/bin}"
PSQL="${PSQL:-$PG_BIN/psql}"
PG_CTL="${PG_CTL:-$PG_BIN/pg_ctl}"
PG_BASEBACKUP="${PG_BASEBACKUP:-$PG_BIN/pg_basebackup}"
PG_VERIFYBACKUP="${PG_VERIFYBACKUP:-$PG_BIN/pg_verifybackup}"
PG_ISREADY="${PG_ISREADY:-$PG_BIN/pg_isready}"
SOCKET_DIR="${SOCKET_DIR:-/home/user/pg-drill/run}"
export PGHOST PGPORT PGUSER PGPASSWORD="${PGPASSWORD:-}"

mkdir -p "$RUN_DIR/logs" "$WAL_DIR"
LOG="$RUN_DIR/logs/restore-drill.log"
exec > >(tee -a "$LOG") 2>&1

log() { echo "[restore-drill $(date -u +%FT%TZ)] $*"; }
psql_a() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$SRC_DB" "$@"; }
psql_a_maint() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d postgres "$@"; }
scalar_a() { "$PSQL" -X -At -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$SRC_DB" -c "$1"; }
scalar_maint() { "$PSQL" -X -At -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d postgres -c "$1"; }
now_iso() { date -u +%Y-%m-%dT%H:%M:%SZ; }
now_ms() { date +%s%3N; }
wait_archive() {
  local before="$1" i last
  for i in $(seq 1 30); do
    last="$(scalar_maint "SELECT COALESCE(last_archived_wal,'') FROM pg_stat_archiver;")"
    if [ -n "$last" ] && [ "$last" != "$before" ]; then echo "$last"; return 0; fi
    sleep 1
  done
  echo "$before"
}

# 0. 前置
log "preflight source A=$PGHOST:$PGPORT version=$(scalar_maint 'SHOW server_version;')"
[ "$(scalar_maint "SHOW archive_mode;")" = "on" ] || { echo "archive_mode must be on on A" >&2; exit 2; }
[ -d "$WAL_DIR" ] || { echo "WAL_DIR missing: $WAL_DIR" >&2; exit 2; }

# 临时关闭 archive_timeout，避免“故障尾部事务”在恢复准备期间被自动归档（保证 RPO 可测）。
scalar_maint "ALTER SYSTEM SET archive_timeout TO 0;" >/dev/null
scalar_maint "SELECT pg_reload_conf();" >/dev/null
trap 'scalar_maint "ALTER SYSTEM RESET archive_timeout;" >/dev/null 2>&1; scalar_maint "SELECT pg_reload_conf();" >/dev/null 2>&1 || true' EXIT

# 1. 演练库与数据（幂等重建）
log "recreate database $SRC_DB"
psql_a_maint -c "DROP DATABASE IF EXISTS \"$SRC_DB\" WITH (FORCE);"
psql_a_maint -c "CREATE DATABASE \"$SRC_DB\" ENCODING 'UTF8' TEMPLATE template0;"
psql_a -c "
CREATE TABLE restore_wallet (user_id TEXT PRIMARY KEY, balance BIGINT NOT NULL);
CREATE TABLE restore_entry (id BIGINT PRIMARY KEY, account TEXT NOT NULL, amount_minor BIGINT NOT NULL);
CREATE TABLE restore_demo (id BIGINT PRIMARY KEY, note TEXT NOT NULL);
INSERT INTO restore_wallet VALUES ('w-1',100000),('w-2',200000),('w-3',300000),('w-4',400000),('w-5',500000);
-- 5 笔 journal，每笔钱包侧 +X、清算侧 -X，全局借贷合计 0
INSERT INTO restore_entry VALUES
 (1,'wallet:w-1',100000),(2,'clearing',-100000),
 (3,'wallet:w-2',200000),(4,'clearing',-200000),
 (5,'wallet:w-3',300000),(6,'clearing',-300000),
 (7,'wallet:w-4',400000),(8,'clearing',-400000),
 (9,'wallet:w-5',500000),(10,'clearing',-500000);
INSERT INTO restore_demo SELECT g,'demo-'||g FROM generate_series(1,30) AS g;"
SRC_TABLE_COUNT="$(scalar_a "SELECT count(*) FROM information_schema.tables WHERE table_schema='public';")"
SRC_DEMO_COUNT="$(scalar_a 'SELECT count(*) FROM restore_demo;')"
SRC_WALLET_SUM="$(scalar_a 'SELECT COALESCE(sum(balance),0) FROM restore_wallet;')"
SRC_ENTRY_SUM="$(scalar_a 'SELECT COALESCE(sum(amount_minor),0) FROM restore_entry;')"
SRC_ENTRY_COUNT="$(scalar_a 'SELECT count(*) FROM restore_entry;')"
# 分录按 (id-1)/2 配对：(1,2),(3,4)... 每对为一笔 journal，借贷合计应为 0。
SRC_UNBALANCED="$(scalar_a "SELECT count(*) FROM (SELECT (id-1)/2 AS j FROM restore_entry GROUP BY (id-1)/2 HAVING sum(amount_minor)<>0) z;")"
log "source: tables=$SRC_TABLE_COUNT demo=$SRC_DEMO_COUNT wallet_sum=$SRC_WALLET_SUM entry_sum=$SRC_ENTRY_SUM unbalanced=$SRC_UNBALANCED"

# 2. 归档基线 WAL，记录最后归档时间
LAST_WAL_BEFORE="$(scalar_maint "SELECT COALESCE(last_archived_wal,'') FROM pg_stat_archiver;")"
psql_a -c "SELECT pg_switch_wal();" >/dev/null
LAST_ARCHIVED_WAL="$(wait_archive "$LAST_WAL_BEFORE")"
LAST_ARCHIVED_TIME="$(scalar_maint "SELECT to_char(last_archived_time AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"+00\"') FROM pg_stat_archiver WHERE last_archived_wal='$LAST_ARCHIVED_WAL';")"
log "last archived WAL=$LAST_ARCHIVED_WAL at $LAST_ARCHIVED_TIME"

# 3. pg_basebackup 全量 + pg_verifybackup
log "pg_basebackup -> $BACKUP_DIR"
rm -rf "$BACKUP_DIR"
BACKUP_START_ISO="$(now_iso)"; BACKUP_START_MS="$(now_ms)"
"$PG_BASEBACKUP" -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -D "$BACKUP_DIR" \
  -Fp -Xs -c fast --no-password
BACKUP_END_ISO="$(now_iso)"; BACKUP_END_MS="$(now_ms)"
VERIFY_LOG="$RUN_DIR/logs/pg_verifybackup.log"
set +e
"$PG_VERIFYBACKUP" "$BACKUP_DIR" > "$VERIFY_LOG" 2>&1
VERIFY_RC=$?
set -e
log "pg_verifybackup rc=$VERIFY_RC (log $VERIFY_LOG)"
cat "$VERIFY_LOG"

# 4. 故障尾部事务（不切换 WAL），记录 T_fail 与 RPO
psql_a -c "INSERT INTO restore_demo(id,note) VALUES (9999,'tail-lost-at-failure');" >/dev/null
FAIL_ISO="$(now_iso)"; FAIL_MS="$(now_ms)"
RPO_SECONDS=$(( (FAIL_MS - $(date -u -d "$LAST_ARCHIVED_TIME" +%s%3N 2>/dev/null || echo "$FAIL_MS")) / 1000 ))
[ "$RPO_SECONDS" -lt 0 ] && RPO_SECONDS=0
log "failure point $FAIL_ISO; measured RPO(window)=$RPO_SECONDS s (last archive $LAST_ARCHIVED_TIME)"

# 5. 恢复到新数据目录/新端口
log "prepare restore dir $RESTORE_DIR on port $REC_PORT"
if [ -f "$RESTORE_DIR/PG_VERSION" ]; then
  sudo -u postgres "$PG_CTL" -D "$RESTORE_DIR" stop -m fast >/dev/null 2>&1 || true
fi
sudo rm -rf "$RESTORE_DIR"
cp -a "$BACKUP_DIR" "$RESTORE_DIR"
sudo chown -R postgres:postgres "$RESTORE_DIR"
sudo chmod 700 "$RESTORE_DIR"
sudo -u postgres tee -a "$RESTORE_DIR/postgresql.conf" >/dev/null <<EOF

# ---- physical restore drill (managed) ----
port = $REC_PORT
listen_addresses = '127.0.0.1'
unix_socket_directories = '$SOCKET_DIR'
archive_mode = off
restore_command = 'cp $WAL_DIR/%f %p'
recovery_target_action = 'promote'
hot_standby = on
EOF
sudo -u postgres touch "$RESTORE_DIR/recovery.signal"
mkdir -p "$RUN_DIR/logs/pg$REC_PORT" && sudo chown postgres:postgres "$RUN_DIR/logs/pg$REC_PORT"

REC_START_ISO="$(now_iso)"; REC_START_MS="$(now_ms)"
sudo -u postgres "$PG_CTL" -D "$RESTORE_DIR" -l "$RUN_DIR/logs/pg$REC_PORT/restore.log" -w start
for i in $(seq 1 60); do
  if "$PG_ISREADY" -h 127.0.0.1 -p "$REC_PORT" -U "$PGUSER" -d "$SRC_DB" >/dev/null 2>&1; then break; fi
  sleep 1
done
REC_READY_ISO="$(now_iso)"; REC_READY_MS="$(now_ms)"
RTO_SECONDS=$(( (REC_READY_MS - REC_START_MS) / 1000 ))
log "restored instance ready on $REC_PORT in RTO=${RTO_SECONDS}s"

# 6. 恢复实例一致性查询
rec_psql() { "$PSQL" -X -At -h 127.0.0.1 -p "$REC_PORT" -U "$PGUSER" -d "$SRC_DB" "$@"; }
REC_TABLE_COUNT="$(rec_psql -c "SELECT count(*) FROM information_schema.tables WHERE table_schema='public';")"
REC_DEMO_COUNT="$(rec_psql -c 'SELECT count(*) FROM restore_demo;')"
REC_WALLET_SUM="$(rec_psql -c 'SELECT COALESCE(sum(balance),0) FROM restore_wallet;')"
REC_ENTRY_SUM="$(rec_psql -c 'SELECT COALESCE(sum(amount_minor),0) FROM restore_entry;')"
REC_ENTRY_COUNT="$(rec_psql -c 'SELECT count(*) FROM restore_entry;')"
REC_UNBALANCED="$(rec_psql "SELECT count(*) FROM (SELECT (id-1)/2 AS j FROM restore_entry GROUP BY (id-1)/2 HAVING sum(amount_minor)<>0) z;")"
REC_TAIL_PRESENT="$(rec_psql -c "SELECT count(*) FROM restore_demo WHERE id=9999;")"
log "restored: tables=$REC_TABLE_COUNT demo=$REC_DEMO_COUNT wallet_sum=$REC_WALLET_SUM entry_sum=$REC_ENTRY_SUM unbalanced=$REC_UNBALANCED tail_present=$REC_TAIL_PRESENT"

# 7. 停恢复实例
sudo -u postgres "$PG_CTL" -D "$RESTORE_DIR" stop -m fast >/dev/null 2>&1 || true
log "restore instance $REC_PORT stopped"

# 8. 组装 JSON
export PGHOST PGPORT SRC_DB REC_PORT WAL_DIR BACKUP_DIR RESTORE_DIR
export BACKUP_START_ISO BACKUP_START_MS BACKUP_END_ISO BACKUP_END_MS
export LAST_ARCHIVED_WAL LAST_ARCHIVED_TIME FAIL_ISO FAIL_MS RPO_SECONDS
export REC_START_ISO REC_START_MS REC_READY_ISO REC_READY_MS RTO_SECONDS
export VERIFY_RC VERIFY_LOG
export SRC_TABLE_COUNT SRC_DEMO_COUNT SRC_WALLET_SUM SRC_ENTRY_SUM SRC_ENTRY_COUNT SRC_UNBALANCED
export REC_TABLE_COUNT REC_DEMO_COUNT REC_WALLET_SUM REC_ENTRY_SUM REC_ENTRY_COUNT REC_UNBALANCED REC_TAIL_PRESENT
export OUTPUT_JSON
python3 - <<'PY'
import json, os, datetime
def i(k, d=0):
    try: return int(os.environ.get(k, d))
    except ValueError: return d
checks = {
    "pg_verifybackup_ok": i("VERIFY_RC") == 0,
    "restored_table_count_matches_source": i("REC_TABLE_COUNT") == i("SRC_TABLE_COUNT"),
    "restored_demo_count_matches_archived_point": i("REC_DEMO_COUNT") == i("SRC_DEMO_COUNT"),
    "restored_wallet_sum_matches_source": i("REC_WALLET_SUM") == i("SRC_WALLET_SUM"),
    "restored_entry_count_matches_source": i("REC_ENTRY_COUNT") == i("SRC_ENTRY_COUNT"),
    "restored_entry_global_sum_zero": i("REC_ENTRY_SUM") == 0,
    "every_journal_balanced": i("REC_UNBALANCED") == 0,
    "unarchived_tail_lost_as_expected": i("REC_TAIL_PRESENT") == 0,
}
ok = all(checks.values())
payload = {
  "drill": "postgresql-19-physical-pg_basebackup-restore-drill",
  "mode": "NON-PRODUCTION LOCAL DRILL — 本地单实例物理备份恢复；非生产备份演练验收",
  "generated_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
  "source_instance": {"host": os.environ["PGHOST"], "port": i("PGPORT"), "database": os.environ["SRC_DB"]},
  "restore_instance": {"port": i("REC_PORT"), "data_dir": os.environ["RESTORE_DIR"]},
  "backup": {"dir": os.environ["BACKUP_DIR"], "start": os.environ["BACKUP_START_ISO"], "end": os.environ["BACKUP_END_ISO"],
             "pg_verifybackup_rc": i("VERIFY_RC"), "pg_verifybackup_log": os.environ["VERIFY_LOG"]},
  "rpo": {"last_archived_wal": os.environ["LAST_ARCHIVED_WAL"], "last_archived_time_utc": os.environ["LAST_ARCHIVED_TIME"],
          "failure_time_utc": os.environ["FAIL_ISO"], "rpo_window_seconds_measured": i("RPO_SECONDS"),
          "note": "故障尾部事务未归档，恢复到最后归档点；本地演练 RPO 为实测窗口，生产 RPO 取决于归档/备份策略。"},
  "rto": {"recovery_start": os.environ["REC_START_ISO"], "ready": os.environ["REC_READY_ISO"],
          "rto_seconds_measured": i("RTO_SECONDS"), "note": "从 pg_ctl 启动恢复到 pg_isready 可查询；不含备份拷贝与配置时间。"},
  "source_archived_point": {"tables": i("SRC_TABLE_COUNT"), "demo_rows": i("SRC_DEMO_COUNT"),
                            "wallet_sum_minor": i("SRC_WALLET_SUM"), "entry_sum_minor": i("SRC_ENTRY_SUM"),
                            "entry_rows": i("SRC_ENTRY_COUNT"), "unbalanced_journals": i("SRC_UNBALANCED")},
  "restored": {"tables": i("REC_TABLE_COUNT"), "demo_rows": i("REC_DEMO_COUNT"),
               "wallet_sum_minor": i("REC_WALLET_SUM"), "entry_sum_minor": i("REC_ENTRY_SUM"),
               "entry_rows": i("REC_ENTRY_COUNT"), "unbalanced_journals": i("REC_UNBALANCED"),
               "tail_row_present": i("REC_TAIL_PRESENT")},
  "checks": checks,
  "restore_drill_ok": ok,
  "production_note": "生产备份演练窗口、异地备份、副本/连接池拓扑、RTO/RPO 验收与恢复决策为 owner: dba/ops 阻塞项；本地结果不构成生产验收。",
}
with open(os.environ["OUTPUT_JSON"], "w", encoding="utf-8") as f:
    json.dump(payload, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(payload, ensure_ascii=False, indent=2))
PY

python3 -c "import json,sys; d=json.load(open('$OUTPUT_JSON')); sys.exit(0 if d['restore_drill_ok'] else 1)" \
  || { echo "FAIL: restore drill checks failed" >&2; exit 1; }
log "physical restore drill: OK"
