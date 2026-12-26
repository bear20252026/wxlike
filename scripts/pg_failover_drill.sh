#!/usr/bin/env bash
# PostgreSQL streaming-standby failover drill (local, non-production).
#
# Flow (two real PostgreSQL server processes on the same host):
#   1. pg_basebackup -R from the primary onto a fresh standby data dir;
#   2. start the standby and wait until pg_stat_replication reports `streaming`;
#   3. create a drill database/table on the primary, insert a row, wait for the
#      standby to replay that WAL LSN and verify the row is visible on standby;
#   4. stop the primary immediately (simulated crash), promote the standby,
#      wait until it accepts writes, measure failover RTO;
#   5. verify the pre-failover row survived and a post-failover write succeeds;
#   6. stop the promoted standby and write a JSON evidence file.
#
# This is a local drill: no etcd/Patroni, no VIP/proxy switch, no off-host WAL.
# Production topology switch/decision remains owner: dba/ops sign-off.
set -euo pipefail
umask 077

PGHOST="${PGHOST:-127.0.0.1}"
PRIMARY_PORT="${PRIMARY_PORT:-55501}"
STANDBY_PORT="${STANDBY_PORT:-55511}"
PGUSER="${PGUSER:-postgres}"
PG_OS_USER="${PG_OS_USER:-postgres}"
PRIMARY_DATA="${PRIMARY_DATA:-/home/user/pg-drill/data}"
STANDBY_DIR="${STANDBY_DIR:-/home/user/pg-drill/failover/standby}"
RUN_DIR="${RUN_DIR:-/home/user/pg-drill/failover}"
OUTPUT_JSON="${OUTPUT_JSON:-/home/user/pg-drill/json/failover.json}"
SOCKET_DIR="${SOCKET_DIR:-/home/user/pg-drill/run}"
PG_BIN="${PG_BIN:-/usr/lib/postgresql/14/bin}"
PSQL="${PSQL:-$PG_BIN/psql}"
PG_CTL="${PG_CTL:-$PG_BIN/pg_ctl}"
PG_BASEBACKUP="${PG_BASEBACKUP:-$PG_BIN/pg_basebackup}"
PG_ISREADY="${PG_ISREADY:-$PG_BIN/pg_isready}"
export PGHOST PGUSER PGPASSWORD="${PGPASSWORD:-}"

mkdir -p "$RUN_DIR/logs" "$(dirname "$OUTPUT_JSON")"
# umask 077 is for artifacts; PostgreSQL OS user still needs traversal to logs/standby.
chmod 0755 "$RUN_DIR" "$RUN_DIR/logs"
LOG="$RUN_DIR/logs/failover.log"
exec > >(tee -a "$LOG") 2>&1
log() { echo "[failover $(date -u +%FT%TZ)] $*"; }
psql_primary() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PRIMARY_PORT" -U "$PGUSER" -d postgres "$@"; }
psql_standby() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$STANDBY_PORT" -U "$PGUSER" -d "$DRILL_DB" "$@"; }
scalar_primary() { "$PSQL" -X -At -h "$PGHOST" -p "$PRIMARY_PORT" -U "$PGUSER" -d postgres -c "$1"; }
scalar_standby() { "$PSQL" -X -At -h "$PGHOST" -p "$STANDBY_PORT" -U "$PGUSER" -d "$DRILL_DB" -c "$1"; }
scalar_standby_maint() { "$PSQL" -X -At -h "$PGHOST" -p "$STANDBY_PORT" -U "$PGUSER" -d postgres -c "$1"; }
now_ms() { date +%s%3N; }

DRILL_DB="drill_failover"

log "preflight primary=$PGHOST:$PRIMARY_PORT"
"$PG_ISREADY" -h "$PGHOST" -p "$PRIMARY_PORT" -U "$PGUSER" -d postgres >/dev/null
[ -d "$PRIMARY_DATA" ] || { echo "PRIMARY_DATA missing: $PRIMARY_DATA" >&2; exit 2; }
[ "$(scalar_primary 'SHOW wal_level;')" = "replica" ] || { echo "wal_level must be replica" >&2; exit 2; }

log "base backup standby -> $STANDBY_DIR"
if [ -f "$STANDBY_DIR/PG_VERSION" ]; then
  sudo -u "$PG_OS_USER" "$PG_CTL" -D "$STANDBY_DIR" stop -m immediate >/dev/null 2>&1 || true
fi
sudo rm -rf "$STANDBY_DIR"
sudo mkdir -p "$STANDBY_DIR" "$RUN_DIR/logs/standby"
sudo chown -R "$PG_OS_USER": "$STANDBY_DIR" "$RUN_DIR/logs/standby"
sudo chmod 700 "$STANDBY_DIR"
sudo -u "$PG_OS_USER" "$PG_BASEBACKUP" -h "$PGHOST" -p "$PRIMARY_PORT" -U "$PGUSER" \
  -D "$STANDBY_DIR" -Fp -Xs -R -c fast --no-password
sudo -u "$PG_OS_USER" tee -a "$STANDBY_DIR/postgresql.conf" >/dev/null <<CONF

# ---- failover drill standby (managed) ----
port = $STANDBY_PORT
listen_addresses = '127.0.0.1'
unix_socket_directories = '$SOCKET_DIR'
hot_standby = on
CONF

log "start standby on $STANDBY_PORT"
sudo -u "$PG_OS_USER" "$PG_CTL" -D "$STANDBY_DIR" -l "$RUN_DIR/logs/standby/standby.log" -w start
for _ in $(seq 1 60); do
  if "$PG_ISREADY" -h "$PGHOST" -p "$STANDBY_PORT" -U "$PGUSER" -d postgres >/dev/null 2>&1; then break; fi
  sleep 1
done
for _ in $(seq 1 60); do
  state="$(scalar_primary "SELECT COALESCE(state,'') FROM pg_stat_replication LIMIT 1;")"
  if [ "$state" = "streaming" ]; then break; fi
  sleep 1
done
[ "$state" = "streaming" ] || { echo "standby did not reach streaming state (got '$state')" >&2; exit 1; }
log "replication state=$state"

psql_primary -c "DROP DATABASE IF EXISTS \"$DRILL_DB\" WITH (FORCE);" >/dev/null
psql_primary -c "CREATE DATABASE \"$DRILL_DB\" ENCODING 'UTF8' TEMPLATE template0;" >/dev/null
"$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PRIMARY_PORT" -U "$PGUSER" -d "$DRILL_DB" -c "
CREATE TABLE failover_probe (id BIGINT PRIMARY KEY, phase TEXT NOT NULL, created_at BIGINT NOT NULL);
INSERT INTO failover_probe VALUES (1, 'before-failover', extract(epoch from now())::bigint);" >/dev/null
pre_lsn="$(scalar_primary 'SELECT pg_current_wal_lsn();')"
echo "PRE_LSN=$pre_lsn"

# Wait until the standby has replayed the committed row before crashing primary,
# so this drill measures crash failover (RPO=0 for confirmed writes), not async loss.
replayed_ok=f
for _ in $(seq 1 60); do
  lsn_ready="$(scalar_standby_maint "SELECT pg_last_wal_replay_lsn() >= '$pre_lsn'::pg_lsn;" 2>/dev/null || echo f)"
  if [ "$lsn_ready" = "t" ]; then
    row_ready="$(scalar_standby 'SELECT count(*) FROM failover_probe WHERE id=1;' 2>/dev/null || echo 0)"
    if [ "$row_ready" = "1" ]; then replayed_ok=t; break; fi
  fi
  sleep 1
done
if [ "$replayed_ok" != "t" ]; then
  echo "standby did not replay pre-failover row in time" >&2; exit 1
fi
PRE_STANDBY_COUNT="$(scalar_standby 'SELECT count(*) FROM failover_probe;')"
log "standby replayed pre-failover row count=$PRE_STANDBY_COUNT lsn=$pre_lsn"

log "simulate primary crash: stop -m immediate"
FAIL_START_MS="$(now_ms)"
sudo -u "$PG_OS_USER" "$PG_CTL" -D "$PRIMARY_DATA" stop -m immediate >/dev/null
log "promote standby"
sudo -u "$PG_OS_USER" "$PG_CTL" -D "$STANDBY_DIR" promote >/dev/null
for _ in $(seq 1 60); do
  in_rec="$(scalar_standby 'SELECT pg_is_in_recovery();' 2>/dev/null || echo t)"
  if [ "$in_rec" = "f" ]; then break; fi
  sleep 0.5
done
PROMOTED_MS="$(now_ms)"
FAILOVER_RTO_MS=$((PROMOTED_MS - FAIL_START_MS))
[ "$in_rec" = "f" ] || { echo "standby did not promote" >&2; exit 1; }

psql_standby -c "INSERT INTO failover_probe VALUES (2, 'after-promotion', extract(epoch from now())::bigint);" >/dev/null
POST_ROWS="$(scalar_standby 'SELECT count(*) FROM failover_probe;')"
PRE_ROW_PRESENT="$(scalar_standby 'SELECT count(*) FROM failover_probe WHERE id=1;')"
POST_ROW_PRESENT="$(scalar_standby 'SELECT count(*) FROM failover_probe WHERE id=2;')"
psql_standby -c "CHECKPOINT;" >/dev/null
PROMOTED_WAL="$(scalar_standby 'SELECT pg_walfile_name(pg_current_wal_lsn());')"
TIMELINE="${PROMOTED_WAL:0:8}"
log "promoted writable rows=$POST_ROWS pre=$PRE_ROW_PRESENT post=$POST_ROW_PRESENT timeline_prefix=$TIMELINE wal=$PROMOTED_WAL rto_ms=$FAILOVER_RTO_MS"

sudo -u "$PG_OS_USER" "$PG_CTL" -D "$STANDBY_DIR" stop -m fast >/dev/null 2>&1 || true

python3 - "$OUTPUT_JSON" "$PGHOST" "$PRIMARY_PORT" "$STANDBY_PORT" "$DRILL_DB" "$pre_lsn" "$PRE_STANDBY_COUNT" "$POST_ROWS" "$PRE_ROW_PRESENT" "$POST_ROW_PRESENT" "$TIMELINE" "$FAILOVER_RTO_MS" <<'PY'
import datetime, json, sys
out, host, pport, sport, db, lsn, pre, rows, pre_row, post_row, timeline, rto_ms = sys.argv[1:]
def i(v):
    return int(v) if str(v).isdigit() else 0
checks = {
    "standby_reached_streaming": True,
    "standby_replayed_pre_failover_row": i(pre) == 1,
    "pre_failover_row_survived_promotion": i(pre_row) == 1,
    "post_failover_write_accepted": i(post_row) == 1,
    "row_count_after_failover": i(rows) == 2,
    "promoted_new_timeline": timeline != "00000001",
}
payload = {
    "drill": "postgresql-streaming-standby-failover",
    "mode": "NON-PRODUCTION LOCAL DRILL — single-host primary/standby, immediate stop + promote; not production topology sign-off",
    "generated_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "primary": {"host": host, "port": i(pport), "database": db},
    "standby": {"host": host, "port": i(sport)},
    "pre_failover_lsn": lsn,
    "failover_rto_ms": i(rto_ms),
    "promoted_timeline_prefix": timeline,
    "verification": {
        "standby_pre_row_count": i(pre),
        "post_failover_row_count": i(rows),
        "pre_row_present": i(pre_row),
        "post_row_present": i(post_row),
    },
    "checks": checks,
    "failover_ok": all(checks.values()),
    "production_note": "Production failover requires managed topology (VIP/proxy/Patroni/etcd), synchronous/async replication policy, split-brain fencing, application reconnect/rollback switch and owner sign-off. This local drill only proves streaming replication promotion mechanics.",
}
with open(out, "w", encoding="utf-8") as fh:
    json.dump(payload, fh, ensure_ascii=False, indent=2)
    fh.write("\n")
print(json.dumps(payload, ensure_ascii=False, indent=2))
PY
python3 -c "import json,sys; d=json.load(open('$OUTPUT_JSON')); sys.exit(0 if d['failover_ok'] else 1)" || { echo "FAIL: failover drill checks failed" >&2; exit 1; }
log "failover drill: OK"
