#!/usr/bin/env bash
# Validate the production PostgreSQL topology manifest and optionally probe a
# live PostgreSQL primary/replica. Configuration-only checks are NOT production
# sign-off; pass --pg-url on the real primary during cutover and archive the JSON
# evidence together with the DBA/ops sign-off ticket.
#
#   deploy/production/check-pg-topology.sh --manifest deploy/production/pg-topology.json
#   deploy/production/check-pg-topology.sh --manifest deploy/production/pg-topology.json \
#     --pg-url "postgresql://..." --json-out /var/backups/wxlike/pg-topology.json
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MANIFEST=""
PG_URL=""
JSON_OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --manifest) MANIFEST="$2"; shift 2 ;;
    --pg-url) PG_URL="$2"; shift 2 ;;
    --json-out) JSON_OUT="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[ -n "$MANIFEST" ] || {
  echo "usage: check-pg-topology.sh --manifest FILE [--pg-url URL] [--json-out FILE]" >&2
  exit 2
}
[ -r "$MANIFEST" ] || { echo "manifest not readable: $MANIFEST" >&2; exit 1; }
command -v python3 >/dev/null || { echo "python3 is required" >&2; exit 1; }

python3 - "$MANIFEST" <<'PY'
import json, re, sys
p = sys.argv[1]
raw = json.load(open(p, encoding="utf-8"))
errors = []
def need_str(obj, path, allow_change=False):
    value = obj.get(path) if isinstance(obj, dict) else None
    if not isinstance(value, str) or not value.strip():
        errors.append(f"{path} must be a non-empty string")
    elif not allow_change and "CHANGE_ME" in value:
        errors.append(f"{path} still contains CHANGE_ME")
    return value

if raw.get("schema_version") != 1:
    errors.append("schema_version must be 1")
topology = raw.get("topology")
if topology not in ("single-primary", "primary-replica"):
    errors.append("topology must be single-primary or primary-replica")
for section in ("primary",):
    obj = raw.get(section) or {}
    need_str(obj, "host")
    if not isinstance(obj.get("port"), int) or not (1 <= obj["port"] <= 65535):
        errors.append(f"{section}.port must be 1..65535")
    need_str(obj, "database")
if topology == "primary-replica":
    obj = raw.get("replica") or {}
    need_str(obj, "host")
    if not isinstance(obj.get("port"), int) or not (1 <= obj["port"] <= 65535):
        errors.append("replica.port must be 1..65535")
    need_str(obj, "database")
    if not isinstance(obj.get("max_lag_bytes"), int) or obj["max_lag_bytes"] <= 0:
        errors.append("replica.max_lag_bytes must be > 0")
max_conn = raw.get("max_connections")
if not isinstance(max_conn, int) or max_conn < 50:
    errors.append("max_connections must be >= 50")
pool = raw.get("pool") or {}
pool_max = pool.get("max_connections")
if not isinstance(pool_max, int) or pool_max <= 0 or (isinstance(max_conn, int) and pool_max > max_conn):
    errors.append("pool.max_connections must be positive and <= max_connections")
if not isinstance(pool.get("min_connections"), int) or pool["min_connections"] < 0:
    errors.append("pool.min_connections must be >= 0")
elif isinstance(pool_max, int) and pool["min_connections"] > pool_max:
    errors.append("pool.min_connections must be <= pool.max_connections")
if not isinstance(pool.get("acquire_timeout_s"), int) or pool["acquire_timeout_s"] <= 0:
    errors.append("pool.acquire_timeout_s must be > 0")
backup = raw.get("backup") or {}
window = backup.get("window_utc")
if not isinstance(window, str) or not re.fullmatch(r"\d{2}:\d{2}-\d{2}:\d{2}", window):
    errors.append("backup.window_utc must be HH:MM-HH:MM UTC")
need_str(backup, "base_backup_cron")
need_str(backup, "wal_archive_dir")
need_str(backup, "offsite_bucket")
need_str(backup, "encryption")
for key, minimum in (("retention_days", 7), ("rpo_minutes", 1), ("rto_minutes", 1)):
    value = backup.get(key)
    if not isinstance(value, int) or value < minimum:
        errors.append(f"backup.{key} must be >= {minimum}")
owners = raw.get("owners") or {}
need_str(owners, "ops")
need_str(owners, "dba")
signoff = raw.get("signoff") or {}
if not isinstance(signoff.get("date"), str) or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", signoff.get("date") or ""):
    errors.append("signoff.date must be YYYY-MM-DD (production sign-off date)")
need_str(signoff, "ticket")
if errors:
    print("pg topology preflight rejected:", file=sys.stderr)
    for e in errors:
        print(f"  - {e}", file=sys.stderr)
    sys.exit(1)
PY

LIVE_CHECKS=false
if [ -n "$PG_URL" ]; then
  command -v psql >/dev/null || { echo "psql is required for --pg-url checks" >&2; exit 1; }
  META="$(psql "$PG_URL" -X -At -F $'\t' -v ON_ERROR_STOP=1 -c \
    "SELECT pg_is_in_recovery(), current_setting('max_connections'), current_setting('archive_mode'), current_setting('wal_level'), COALESCE((SELECT last_archived_wal FROM pg_stat_archiver), '')")"
  IFS=$'\t' read -r IN_RECOVERY LIVE_MAX_CONN ARCHIVE_MODE WAL_LEVEL LAST_WAL <<< "$META"
  [ "$ARCHIVE_MODE" = "on" ] || { echo "pg topology rejected: archive_mode must be on (got $ARCHIVE_MODE)" >&2; exit 1; }
  case "$WAL_LEVEL" in
    replica|logical) ;;
    *) echo "pg topology rejected: wal_level must be replica or logical (got $WAL_LEVEL)" >&2; exit 1 ;;
  esac
  python3 - "$MANIFEST" "$LIVE_MAX_CONN" "$PG_URL" <<'PY'
import json, sys
m = json.load(open(sys.argv[1], encoding="utf-8"))
if int(sys.argv[2]) < int(m["pool"]["max_connections"]) + 20:
    print("pg topology rejected: max_connections must leave at least 20 admin/reserved slots above pool.max_connections", file=sys.stderr)
    sys.exit(1)
PY
  if [ "$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["topology"])' "$MANIFEST")" = "primary-replica" ] && [ "$IN_RECOVERY" = "f" ]; then
    REPLICAS="$(psql "$PG_URL" -X -At -v ON_ERROR_STOP=1 -c "SELECT count(*) FROM pg_stat_replication WHERE state = 'streaming'")"
    [ "$REPLICAS" -ge 1 ] || { echo "pg topology rejected: primary-replica requires at least one streaming replica (got $REPLICAS)" >&2; exit 1; }
  fi
  LIVE_CHECKS=true
fi

OUT="${JSON_OUT:-}"
if [ -n "$OUT" ]; then
  mkdir -p "$(dirname "$OUT")"
  python3 - "$MANIFEST" "$OUT" "$LIVE_CHECKS" "${IN_RECOVERY:-unknown}" "${LIVE_MAX_CONN:-}" "${ARCHIVE_MODE:-}" "${WAL_LEVEL:-}" "${LAST_WAL:-}" <<'PY'
import json, sys
from datetime import datetime, timezone
manifest = json.load(open(sys.argv[1], encoding="utf-8"))
payload = {
    "schema_version": 1,
    "kind": "pg_topology_preflight",
    "checked_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "manifest": sys.argv[1],
    "topology": manifest.get("topology"),
    "live_checks": sys.argv[3] == "true",
    "production_signoff": False,
    "observed": {
        "in_recovery": sys.argv[4],
        "max_connections": sys.argv[5] or None,
        "archive_mode": sys.argv[6] or None,
        "wal_level": sys.argv[7] or None,
        "last_archived_wal": sys.argv[8] or None,
    },
    "note": "configuration and read-only server probe only; DBA/ops production topology and failover sign-off remain required",
}
with open(sys.argv[2], "w", encoding="utf-8") as fh:
    json.dump(payload, fh, indent=2)
    fh.write("\n")
PY
  chmod 0600 "$OUT"
  echo "pg topology preflight json: $OUT"
fi
echo "pg topology preflight ok: manifest=$MANIFEST live_checks=$LIVE_CHECKS"
echo "  note: production sign-off is NOT implied; attach the DBA/ops ticket after live cutover evidence"
