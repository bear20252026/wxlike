#!/usr/bin/env bash
# PostgreSQL logical rollback drill (local, non-production).
#
# Simulates a bad post-cutover write/migration, then rolls the drill database
# back to the pre-cutover logical snapshot with pg_dump/pg_restore and verifies
# that row counts, balances and ledger conservation match the snapshot.
#
# Honest boundary: this proves the pg_dump snapshot + pg_restore rollback path
# on a real PostgreSQL instance. Production traffic cutover, application
# connection rollback, dual-write/reverse-sync and owner sign-off are external.
set -euo pipefail
umask 077

PGHOST="${PGHOST:-127.0.0.1}"
PGPORT="${PGPORT:-55501}"
PGUSER="${PGUSER:-postgres}"
DRILL_DB="${DRILL_DB:-drill_rollback}"
WORK_DIR="${WORK_DIR:-/home/user/pg-drill/rollback}"
OUTPUT_JSON="${OUTPUT_JSON:-/home/user/pg-drill/json/pg-rollback.json}"
PG_DUMP="${PG_DUMP:-pg_dump}"
PG_RESTORE="${PG_RESTORE:-pg_restore}"
PSQL="${PSQL:-psql}"
export PGHOST PGPORT PGUSER PGPASSWORD="${PGPASSWORD:-}"

mkdir -p "$WORK_DIR" "$(dirname "$OUTPUT_JSON")"
LOG="$WORK_DIR/rollback.log"
exec > >(tee -a "$LOG") 2>&1
log() { echo "[rollback $(date -u +%FT%TZ)] $*"; }
psql_maint() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d postgres "$@"; }
psql_db() { "$PSQL" -X -v ON_ERROR_STOP=1 -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$DRILL_DB" "$@"; }
scalar_db() { "$PSQL" -X -At -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$DRILL_DB" -c "$1"; }

log "preflight $PGHOST:$PGPORT"
psql_maint -c "DROP DATABASE IF EXISTS \"$DRILL_DB\" WITH (FORCE);" >/dev/null
psql_maint -c "CREATE DATABASE \"$DRILL_DB\" ENCODING 'UTF8' TEMPLATE template0;" >/dev/null
psql_db -c "
CREATE TABLE rollback_wallets (user_id TEXT PRIMARY KEY, balance BIGINT NOT NULL CHECK (balance >= 0));
CREATE TABLE rollback_ledger (id BIGINT PRIMARY KEY, user_id TEXT NOT NULL, amount BIGINT NOT NULL, kind TEXT NOT NULL);
INSERT INTO rollback_wallets(user_id, balance) VALUES ('u-1', 100000), ('u-2', 250000), ('u-3', 400000);
INSERT INTO rollback_ledger(id, user_id, amount, kind) VALUES
 (1,'u-1',100000,'seed'), (2,'u-2',250000,'seed'), (3,'u-3',400000,'seed');" >/dev/null

BASELINE_LEDGER_HASH="$(scalar_db "SELECT md5(string_agg(id||':'||user_id||':'||amount||':'||kind, ',' ORDER BY id)) FROM rollback_ledger;")"
BASELINE_WALLET_HASH="$(scalar_db "SELECT md5(string_agg(user_id||':'||balance, ',' ORDER BY user_id)) FROM rollback_wallets;")"
BASELINE_WALLET_SUM="$(scalar_db "SELECT COALESCE(sum(balance),0) FROM rollback_wallets;")"
BASELINE_LEDGER_SUM="$(scalar_db "SELECT COALESCE(sum(amount),0) FROM rollback_ledger;")"
BASELINE_ROWS="$(scalar_db "SELECT (SELECT count(*) FROM rollback_wallets)||'/'||(SELECT count(*) FROM rollback_ledger);")"

snapshot_file="$WORK_DIR/pre-cutover.dump"
rm -f "$snapshot_file"
"$PG_DUMP" -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$DRILL_DB" --format=custom --no-owner --no-privileges --file="$snapshot_file"
"$PG_RESTORE" --list "$snapshot_file" >/dev/null
SNAPSHOT_SHA="$(sha256sum "$snapshot_file" | cut -d' ' -f1)"
SNAPSHOT_BYTES="$(wc -c < "$snapshot_file" | tr -d ' ')"
log "snapshot ok bytes=$SNAPSHOT_BYTES sha256=$SNAPSHOT_SHA"

# Simulate a bad post-cutover write/migration: wrong balance + bogus ledger row.
psql_db -c "
UPDATE rollback_wallets SET balance = 0 WHERE user_id = 'u-1';
INSERT INTO rollback_ledger(id, user_id, amount, kind) VALUES (999999, 'u-1', -1, 'bad-cutover');" >/dev/null
BAD_WALLET_SUM="$(scalar_db "SELECT COALESCE(sum(balance),0) FROM rollback_wallets;")"
BAD_LEDGER_ROWS="$(scalar_db "SELECT count(*) FROM rollback_ledger;")"
BAD_LEDGER_SUM="$(scalar_db "SELECT COALESCE(sum(amount),0) FROM rollback_ledger;")"
log "bad cutover state: wallet_sum=$BAD_WALLET_SUM ledger_rows=$BAD_LEDGER_ROWS ledger_sum=$BAD_LEDGER_SUM"
START_MS="$(date +%s%3N)"

# Rollback: remove all objects in the target schema and restore the pre-cutover snapshot.
psql_db -c "DROP SCHEMA public CASCADE; CREATE SCHEMA public;" >/dev/null
"$PG_RESTORE" -h "$PGHOST" -p "$PGPORT" -U "$PGUSER" -d "$DRILL_DB" --no-owner --no-privileges --exit-on-error "$snapshot_file"
END_MS="$(date +%s%3N)"
ROLLBACK_RTO_MS=$((END_MS - START_MS))

RESTORED_LEDGER_HASH="$(scalar_db "SELECT md5(string_agg(id||':'||user_id||':'||amount||':'||kind, ',' ORDER BY id)) FROM rollback_ledger;")"
RESTORED_WALLET_HASH="$(scalar_db "SELECT md5(string_agg(user_id||':'||balance, ',' ORDER BY user_id)) FROM rollback_wallets;")"
RESTORED_WALLET_SUM="$(scalar_db "SELECT COALESCE(sum(balance),0) FROM rollback_wallets;")"
RESTORED_LEDGER_SUM="$(scalar_db "SELECT COALESCE(sum(amount),0) FROM rollback_ledger;")"
RESTORED_ROWS="$(scalar_db "SELECT (SELECT count(*) FROM rollback_wallets)||'/'||(SELECT count(*) FROM rollback_ledger);")"
log "restored rows=$RESTORED_ROWS wallet_sum=$RESTORED_WALLET_SUM ledger_sum=$RESTORED_LEDGER_SUM rto_ms=$ROLLBACK_RTO_MS"

python3 - "$OUTPUT_JSON" "$PGHOST" "$PGPORT" "$DRILL_DB" "$snapshot_file" "$SNAPSHOT_SHA" "$SNAPSHOT_BYTES" "$BASELINE_ROWS" "$RESTORED_ROWS" "$BASELINE_WALLET_SUM" "$RESTORED_WALLET_SUM" "$BAD_WALLET_SUM" "$BASELINE_LEDGER_SUM" "$RESTORED_LEDGER_SUM" "$BAD_LEDGER_ROWS" "$BASELINE_WALLET_HASH" "$RESTORED_WALLET_HASH" "$BASELINE_LEDGER_HASH" "$RESTORED_LEDGER_HASH" "$ROLLBACK_RTO_MS" <<'PY'
import datetime, json, sys
(out, host, port, db, snap, sha, nbytes, rows, rrows, wsum, rwsum, bwsum,
 lsum, rlsum, bledger, whash, rwhash, lhash, rlhash, rto) = sys.argv[1:]
checks = {
    "snapshot_restored_rows_match": rows == rrows,
    "snapshot_restored_wallet_sum": wsum == rwsum,
    "snapshot_restored_ledger_sum": lsum == rlsum,
    "bad_cutover_detected_wallet_sum": bwsum != wsum,
    "bad_cutover_detected_ledger_rows": bledger != rows.split("/")[1],
    "snapshot_restored_wallet_hash": whash == rwhash,
    "snapshot_restored_ledger_hash": lhash == rlhash,
}
payload = {
    "drill": "postgresql-logical-rollback-pg_dump-pg_restore",
    "mode": "NON-PRODUCTION LOCAL DRILL — logical snapshot rollback on local PG; production traffic cutover/app rollback remains owner sign-off",
    "generated_at_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "instance": {"host": host, "port": int(port), "database": db},
    "snapshot": {"file": snap, "bytes": int(nbytes), "sha256": sha, "method": "pg_dump --format=custom + pg_restore --list"},
    "baseline": {"rows": rows, "wallet_sum": int(wsum), "ledger_sum": int(lsum), "wallet_hash": whash, "ledger_hash": lhash},
    "bad_cutover": {"wallet_sum": int(bwsum), "ledger_rows": int(bledger)},
    "restored": {"rows": rrows, "wallet_sum": int(rwsum), "ledger_sum": int(rlsum), "wallet_hash": rwhash, "ledger_hash": rlhash},
    "rollback_rto_ms": int(rto),
    "checks": checks,
    "rollback_ok": all(checks.values()),
    "production_note": "Production rollback requires ops-owned stop-write signal, app connection rollback switch, pre-cutover SQLite/PG snapshot retention and a signed rollback decision. This local drill proves the logical restore mechanism only.",
}
with open(out, "w", encoding="utf-8") as fh:
    json.dump(payload, fh, ensure_ascii=False, indent=2); fh.write("\n")
print(json.dumps(payload, ensure_ascii=False, indent=2))
PY
python3 -c "import json,sys; d=json.load(open('$OUTPUT_JSON')); sys.exit(0 if d['rollback_ok'] else 1)" || { echo "FAIL: rollback drill checks failed" >&2; exit 1; }
log "rollback drill: OK"
