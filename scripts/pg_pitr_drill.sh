#!/usr/bin/env bash
# G00-04 PG 生产化演练：PostgreSQL 19 真实 PITR（时间点恢复）。
#
# 在【自建实例 A:55501】上：
#   1. 建库 drill_pitr，造基线数据（demo 行 + wallet 余额）；
#   2. pg_basebackup 全量基础备份到 pitr-base（恢复基点）；
#   3. 写入“目标时间点”数据（marker 行 + 钱包更新），记录 recovery_target_time；
#   4. 破坏数据（TRUNCATE 两张表）；
#   5. 把基础备份复制到新数据目录 pitr-recover，配 restore_command +
#      recovery_target_time，在【新端口 55502】启动恢复实例；
#   6. 验证恢复后行数/余额 == 目标点，输出 pg_waldump 与归档清单证据。
#
# 诚实边界：本地单实例、本地归档目录、无异地备份/无生产保留策略；生产 PITR 保留、
# 异地备份、恢复窗口与决策由 owner: dba/ops 负责（见 runbook 剩余 blocker）。
#
# 用法：
#   PGPORT=55501 WAL_DIR=/home/user/pg-drill/wal \
#   BASE_DIR=/home/user/pg-drill/pitr-base REC_DIR=/home/user/pg-drill/pitr-recover \
#   REC_PORT=55502 OUTPUT_JSON=/home/user/pg-drill/json/pitr.json \
#   bash scripts/pg_pitr_drill.sh
set -euo pipefail

PGHOST="${PGHOST:-127.0.0.1}"
PGPORT="${PGPORT:-55501}"
PGUSER="${PGUSER:-postgres}"
SRC_DB="${SRC_DB:-drill_pitr}"
REC_PORT="${REC_PORT:-55502}"
WAL_DIR="${WAL_DIR:-/home/user/pg-drill/wal}"
BASE_DIR="${BASE_DIR:-/home/user/pg-drill/pitr-base}"
REC_DIR="${REC_DIR:-/home/user/pg-drill/pitr-recover}"
RUN_DIR="${RUN_DIR:-/home/user/pg-drill/pitr}"
OUTPUT_JSON="${OUTPUT_JSON:-$RUN_DIR/pitr.json}"
PG_BIN="${PG_BIN:-/usr/lib/postgresql/19/bin}"
PSQL="${PSQL:-$PG_BIN/psql}"
PG_CTL="${PG_CTL:-$PG_BIN/pg_ctl}"
PG_BASEBACKUP="${PG_BASEBACKUP:-$PG_BIN/pg_basebackup}"
PG_WALDUMP="${PG_WALDUMP:-$PG_BIN/pg_waldump}"
PG_ISREADY="${PG_ISREADY:-$PG_BIN/pg_isready}"
SOCKET_DIR="${SOCKET_DIR:-/home/user/pg-drill/run}"
export PGHOST PGPORT PGUSER PGPASSWORD="${PGPASSWORD:-}"

mkdir -p "$RUN_DIR/logs" "$WAL_DIR"
LOG="$RUN_DIR/logs/pitr-drill.log"
exec > >(tee -a "$LOG") 2>&1

log() { echo "[pitr $(date -u +%FT%TZ)] $*"; }
psql_a() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$SRC_DB" "$@"; }
psql_a_maint() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d postgres "$@"; }
scalar_a() { "$PSQL" -X -At -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$SRC_DB" -c "$1"; }
scalar_maint() { "$PSQL" -X -At -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d postgres -c "$1"; }
now_iso() { date -u +%Y-%m-%dT%H:%M:%SZ; }
now_ms() { date +%s%3N; }
wait_archive() {
  local before="$1" i
  for i in $(seq 1 30); do
    local last
    last="$(scalar_maint "SELECT COALESCE(last_archived_wal,'') FROM pg_stat_archiver;")"
    if [ -n "$last" ] && [ "$last" != "$before" ]; then echo "$last"; return 0; fi
    sleep 1
  done
  echo "$before"
}

# 0. 前置
log "preflight A=$PGHOST:$PGPORT version=$(scalar_maint 'SHOW server_version;')"
[ "$(scalar_maint "SHOW archive_mode;")" = "on" ] || { echo "archive_mode must be on on A" >&2; exit 2; }
[ -d "$WAL_DIR" ] || { echo "WAL_DIR missing: $WAL_DIR" >&2; exit 2; }

# 1. 基线数据（幂等重建库）
log "recreate database $SRC_DB"
psql_a_maint -c "DROP DATABASE IF EXISTS \"$SRC_DB\" WITH (FORCE);"
psql_a_maint -c "CREATE DATABASE \"$SRC_DB\" ENCODING 'UTF8' TEMPLATE template0;"
psql_a -c "
CREATE TABLE pitr_demo (id BIGINT PRIMARY KEY, note TEXT NOT NULL, amount BIGINT NOT NULL);
CREATE TABLE pitr_wallet (user_id TEXT PRIMARY KEY, balance BIGINT NOT NULL);
INSERT INTO pitr_demo(id,note,amount)
  SELECT g, 'baseline-'||g, 1000+(g*137)%90000 FROM generate_series(1,20) AS g;
INSERT INTO pitr_wallet(user_id,balance) VALUES ('u-1',1000),('u-2',2000),('u-3',3000);"
BASELINE_DEMO_COUNT="$(scalar_a 'SELECT count(*) FROM pitr_demo;')"
BASELINE_DEMO_SUM="$(scalar_a 'SELECT COALESCE(sum(amount),0) FROM pitr_demo;')"
BASELINE_WALLET_SUM="$(scalar_a 'SELECT COALESCE(sum(balance),0) FROM pitr_wallet;')"
log "baseline demo count=$BASELINE_DEMO_COUNT sum=$BASELINE_DEMO_SUM wallet_sum=$BASELINE_WALLET_SUM"
# 在建表后、TRUNCATE 破坏前捕获 OID/relfilenode（TRUNCATE 会更换 relfilenode，waldump 需匹配破坏前的 WAL）。
TABLE_OID="$(scalar_a "SELECT oid FROM pg_class WHERE relname='pitr_demo';")"
TABLE_RELFILENODE="$(scalar_a "SELECT relfilenode FROM pg_class WHERE relname='pitr_demo';")"
log "pitr_demo oid=$TABLE_OID relfilenode=$TABLE_RELFILENODE (pre-destroy)"

# 2. 基础备份（恢复基点）
log "pg_basebackup -> $BASE_DIR"
rm -rf "$BASE_DIR"
BACKUP_START_ISO="$(now_iso)"; BACKUP_START_MS="$(now_ms)"
"$PG_BASEBACKUP" -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -D "$BASE_DIR" \
  -Fp -Xs -c fast --no-password
BACKUP_END_ISO="$(now_iso)"; BACKUP_END_MS="$(now_ms)"
BACKUP_LABEL="$BASE_DIR/backup_label"
[ -f "$BACKUP_LABEL" ] && log "backup_label present" || log "WARNING: no backup_label"
# 归档基线 WAL
LAST_WAL_BEFORE="$(scalar_maint "SELECT COALESCE(last_archived_wal,'') FROM pg_stat_archiver;")"
psql_a -c "SELECT pg_switch_wal();" >/dev/null
wait_archive "$LAST_WAL_BEFORE" >/dev/null

# 3. 目标时间点数据
log "write target-point data (markers + wallet update)"
psql_a -c "
INSERT INTO pitr_demo(id,note,amount)
  SELECT 1000+g, 'target-marker-'||g, 50000+g FROM generate_series(1,5) AS g;
UPDATE pitr_wallet SET balance = balance + 500 WHERE user_id='u-1';"
MARKER_COUNT="$(scalar_a "SELECT count(*) FROM pitr_demo WHERE note LIKE 'target-marker-%';")"
MARKER_SUM="$(scalar_a "SELECT COALESCE(sum(amount),0) FROM pitr_demo WHERE note LIKE 'target-marker-%';")"
TARGET_WALLET_SUM="$(scalar_a 'SELECT COALESCE(sum(balance),0) FROM pitr_wallet;')"
TARGET_U1="$(scalar_a "SELECT balance FROM pitr_wallet WHERE user_id='u-1';")"
sleep 2
TARGET_TIME_ISO="$(scalar_a "SELECT to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"+00\"');")"
TARGET_TIME_MS="$(now_ms)"
log "target_time=$TARGET_TIME_ISO markers=$MARKER_COUNT sum=$MARKER_SUM wallet_sum=$TARGET_WALLET_SUM u1=$TARGET_U1"
LAST_WAL_TARGET="$(scalar_maint "SELECT COALESCE(last_archived_wal,'') FROM pg_stat_archiver;")"
psql_a -c "SELECT pg_switch_wal();" >/dev/null
wait_archive "$LAST_WAL_TARGET" >/dev/null

# 4. 破坏数据
log "DESTROY data (TRUNCATE both tables)"
FAIL_ISO="$(now_iso)"; FAIL_MS="$(now_ms)"
psql_a -c "TRUNCATE pitr_demo, pitr_wallet;"
DESTROYED_DEMO_COUNT="$(scalar_a 'SELECT count(*) FROM pitr_demo;')"
DESTROYED_WALLET_SUM="$(scalar_a 'SELECT COALESCE(sum(balance),0) FROM pitr_wallet;')"
LAST_WAL_FAIL="$(scalar_maint "SELECT COALESCE(last_archived_wal,'') FROM pg_stat_archiver;")"
psql_a -c "SELECT pg_switch_wal();" >/dev/null
wait_archive "$LAST_WAL_FAIL" >/dev/null
log "after destroy demo_count=$DESTROYED_DEMO_COUNT wallet_sum=$DESTROYED_WALLET_SUM"

# 5. 准备恢复实例（新数据目录 + 新端口）
log "prepare recovery dir $REC_DIR on port $REC_PORT"
if [ -f "$REC_DIR/PG_VERSION" ]; then
  sudo -u postgres "$PG_CTL" -D "$REC_DIR" stop -m fast >/dev/null 2>&1 || true
fi
sudo rm -rf "$REC_DIR"
cp -a "$BASE_DIR" "$REC_DIR"
sudo chown -R postgres:postgres "$REC_DIR"
sudo chmod 700 "$REC_DIR"
sudo -u postgres tee -a "$REC_DIR/postgresql.conf" >/dev/null <<EOF

# ---- pitr recovery drill (managed) ----
port = $REC_PORT
listen_addresses = '127.0.0.1'
unix_socket_directories = '$SOCKET_DIR'
archive_mode = off
restore_command = 'cp $WAL_DIR/%f %p'
recovery_target_time = '$TARGET_TIME_ISO'
recovery_target_action = 'promote'
hot_standby = on
EOF
sudo -u postgres touch "$REC_DIR/recovery.signal"
mkdir -p "$RUN_DIR/logs/pg$REC_PORT" && sudo chown postgres:postgres "$RUN_DIR/logs/pg$REC_PORT"

# 6. 启动恢复
REC_START_ISO="$(now_iso)"; REC_START_MS="$(now_ms)"
sudo -u postgres "$PG_CTL" -D "$REC_DIR" -l "$RUN_DIR/logs/pg$REC_PORT/recovery.log" -w start
for i in $(seq 1 60); do
  if "$PG_ISREADY" -h 127.0.0.1 -p "$REC_PORT" -U "$PGUSER" -d "$SRC_DB" >/dev/null 2>&1; then break; fi
  sleep 1
done
REC_READY_ISO="$(now_iso)"; REC_READY_MS="$(now_ms)"
RTO_RECOVERY_SECONDS=$(( (REC_READY_MS - REC_START_MS) / 1000 ))
log "recovery instance ready on $REC_PORT in ${RTO_RECOVERY_SECONDS}s"

# 7. 恢复后校验（连恢复实例 55502）
rec_psql() { "$PSQL" -X -At -h 127.0.0.1 -p "$REC_PORT" -U "$PGUSER" -d "$SRC_DB" "$@"; }
REC_DEMO_COUNT="$(rec_psql -c 'SELECT count(*) FROM pitr_demo;')"
REC_DEMO_SUM="$(rec_psql -c 'SELECT COALESCE(sum(amount),0) FROM pitr_demo;')"
REC_MARKER_COUNT="$(rec_psql -c "SELECT count(*) FROM pitr_demo WHERE note LIKE 'target-marker-%';")"
REC_WALLET_SUM="$(rec_psql -c 'SELECT COALESCE(sum(balance),0) FROM pitr_wallet;')"
REC_U1="$(rec_psql -c "SELECT balance FROM pitr_wallet WHERE user_id='u-1';")"
EXPECTED_DEMO_COUNT=$((BASELINE_DEMO_COUNT + MARKER_COUNT))
EXPECTED_DEMO_SUM=$((BASELINE_DEMO_SUM + MARKER_SUM))
log "recovered demo count=$REC_DEMO_COUNT (expect $EXPECTED_DEMO_COUNT) sum=$REC_DEMO_SUM (expect $EXPECTED_DEMO_SUM) markers=$REC_MARKER_COUNT"
log "recovered wallet_sum=$REC_WALLET_SUM (expect $TARGET_WALLET_SUM) u1=$REC_U1 (expect $TARGET_U1)"

# 8. pg_waldump / 归档清单证据（WAL 段文件 600 属 postgres，需 sudo 读取）
ARCHIVE_LIST="$RUN_DIR/logs/archive-list.txt"
ls -1 "$WAL_DIR" | sort > "$ARCHIVE_LIST"
ARCHIVE_FILES="$(wc -l < "$ARCHIVE_LIST")"
WALDUMP_LOG="$RUN_DIR/logs/pitr-pg_waldump.log"
# TABLE_OID / TABLE_RELFILENODE 已在破坏前捕获（见步骤 1）。
: > "$WALDUMP_LOG"
for f in "$WAL_DIR"/*; do
  [ -f "$f" ] || continue
  echo "===== pg_waldump $(basename "$f") =====" >> "$WALDUMP_LOG"
  sudo -u postgres "$PG_WALDUMP" "$f" >> "$WALDUMP_LOG" 2>&1 || true
done
# pg_waldump Heap 记录格式为 `rel <spc>/<db>/<relfilenode> blk ...`；TRUNCATE 前 pitr_demo 的 relfilenode=oid。
WALDUMP_HITS="$(grep -cE "rel [0-9]+/[0-9]+/${TABLE_RELFILENODE}( |$)" "$WALDUMP_LOG" || true)"
WALDUMP_SNIPPET="$RUN_DIR/logs/pitr-pg_waldump-snippet.txt"
grep -E "rel [0-9]+/[0-9]+/${TABLE_RELFILENODE}( |$)" "$WALDUMP_LOG" | head -20 > "$WALDUMP_SNIPPET" || true
ARCHIVER_STATS="$RUN_DIR/logs/pg-stat-archiver.txt"
scalar_maint "SELECT last_archived_wal,last_archived_time,failed_count,archived_count FROM pg_stat_archiver;" > "$ARCHIVER_STATS" 2>&1 || true
log "archive files=$ARCHIVE_FILES waldump_relfilenode_hits=$WALDUMP_HITS"

# 9. 停恢复实例（保留数据目录与日志）
sudo -u postgres "$PG_CTL" -D "$REC_DIR" stop -m fast >/dev/null 2>&1 || true
log "recovery instance $REC_PORT stopped"

# 10. 组装 JSON
export PGHOST PGPORT SRC_DB REC_PORT WAL_DIR BASE_DIR REC_DIR
export BACKUP_START_ISO BACKUP_START_MS BACKUP_END_ISO BACKUP_END_MS
export TARGET_TIME_ISO TARGET_TIME_MS FAIL_ISO FAIL_MS
export REC_START_ISO REC_START_MS REC_READY_ISO REC_READY_MS RTO_RECOVERY_SECONDS
export BASELINE_DEMO_COUNT BASELINE_DEMO_SUM BASELINE_WALLET_SUM
export MARKER_COUNT MARKER_SUM TARGET_WALLET_SUM TARGET_U1
export DESTROYED_DEMO_COUNT DESTROYED_WALLET_SUM
export REC_DEMO_COUNT REC_DEMO_SUM REC_MARKER_COUNT REC_WALLET_SUM REC_U1
export EXPECTED_DEMO_COUNT EXPECTED_DEMO_SUM
export ARCHIVE_LIST ARCHIVE_FILES WALDUMP_LOG WALDUMP_HITS TABLE_OID TABLE_RELFILENODE WALDUMP_SNIPPET ARCHIVER_STATS
export OUTPUT_JSON
python3 - <<'PY'
import json, os, datetime
def i(k, d=0):
    try: return int(os.environ.get(k, d))
    except ValueError: return d
checks = {
    "recovered_demo_count_matches_target": i("REC_DEMO_COUNT") == i("EXPECTED_DEMO_COUNT"),
    "recovered_demo_sum_matches_target": i("REC_DEMO_SUM") == i("EXPECTED_DEMO_SUM"),
    "recovered_marker_count": i("REC_MARKER_COUNT") == i("MARKER_COUNT"),
    "recovered_wallet_sum_matches_target": i("REC_WALLET_SUM") == i("TARGET_WALLET_SUM"),
    "recovered_wallet_u1_matches_target": i("REC_U1") == i("TARGET_U1"),
    "destroy_state_was_empty": i("DESTROYED_DEMO_COUNT") == 0 and i("DESTROYED_WALLET_SUM") == 0,
}
ok = all(checks.values())
payload = {
  "drill": "postgresql-19-pitr-recovery_target_time",
  "mode": "NON-PRODUCTION LOCAL DRILL — 本地单实例 + 本地归档；非生产 PITR 验收",
  "generated_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
  "source_instance": {"host": os.environ["PGHOST"], "port": i("PGPORT"), "database": os.environ["SRC_DB"]},
  "recovery_instance": {"port": i("REC_PORT"), "data_dir": os.environ["REC_DIR"]},
  "timeline": {
    "backup_start": os.environ["BACKUP_START_ISO"], "backup_end": os.environ["BACKUP_END_ISO"],
    "target_recovery_time": os.environ["TARGET_TIME_ISO"],
    "destroy_at": os.environ["FAIL_ISO"],
    "recovery_start": os.environ["REC_START_ISO"], "recovery_ready": os.environ["REC_READY_ISO"],
    "recovery_rto_seconds": i("RTO_RECOVERY_SECONDS"),
  },
  "baseline": {"demo_count": i("BASELINE_DEMO_COUNT"), "demo_sum_minor": i("BASELINE_DEMO_SUM"), "wallet_sum_minor": i("BASELINE_WALLET_SUM")},
  "target_point": {"marker_count": i("MARKER_COUNT"), "marker_sum_minor": i("MARKER_SUM"), "wallet_sum_minor": i("TARGET_WALLET_SUM"), "wallet_u1": i("TARGET_U1")},
  "destroyed": {"demo_count": i("DESTROYED_DEMO_COUNT"), "wallet_sum_minor": i("DESTROYED_WALLET_SUM")},
  "recovered": {"demo_count": i("REC_DEMO_COUNT"), "demo_sum_minor": i("REC_DEMO_SUM"), "marker_count": i("REC_MARKER_COUNT"), "wallet_sum_minor": i("REC_WALLET_SUM"), "wallet_u1": i("REC_U1")},
  "expected_target": {"demo_count": i("EXPECTED_DEMO_COUNT"), "demo_sum_minor": i("EXPECTED_DEMO_SUM"), "wallet_sum_minor": i("TARGET_WALLET_SUM")},
  "wal_evidence": {
    "archive_dir": os.environ["WAL_DIR"], "archive_file_count": i("ARCHIVE_FILES"),
    "archive_list": os.environ["ARCHIVE_LIST"], "pg_waldump_log": os.environ["WALDUMP_LOG"],
    "pitr_demo_oid": i("TABLE_OID"), "pitr_demo_relfilenode": i("TABLE_RELFILENODE"),
    "waldump_relfilenode_hits": i("WALDUMP_HITS"), "waldump_snippet": os.environ["WALDUMP_SNIPPET"],
    "waldump_match_pattern": "rel <spc>/<db>/<relfilenode> (Heap blkref)",
    "archiver_stats": os.environ["ARCHIVER_STATS"],
  },
  "checks": checks,
  "pitr_ok": ok,
  "production_note": "生产 PITR 保留策略、异地 WAL/备份、恢复窗口、决策人与演练频率为 owner: dba/ops 阻塞项；本地演练不构成生产恢复验收。",
}
with open(os.environ["OUTPUT_JSON"], "w", encoding="utf-8") as f:
    json.dump(payload, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(payload, ensure_ascii=False, indent=2))
PY

python3 -c "import json,sys; d=json.load(open('$OUTPUT_JSON')); sys.exit(0 if d['pitr_ok'] else 1)" \
  || { echo "FAIL: PITR checks failed" >&2; exit 1; }
log "PITR drill: OK"
