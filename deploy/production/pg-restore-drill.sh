#!/usr/bin/env bash
# Verify a pg-backup.sh physical backup artifact offline and record the drill.
#
#   deploy/production/pg-restore-drill.sh --backup /var/backups/wxlike/nightly-... \
#     --out /tmp/pg-restore-drill
#
# This checks manifest hashes, extracts the base backup and runs
# `pg_verifybackup` on the unpacked data directory, then verifies the optional
# WAL archive hash. It does NOT start a PostgreSQL instance or touch a live
# database; full restore/PITR drills that boot a new instance and measure
# RTO/RPO are scripts/pg_physical_restore_drill.sh and scripts/pg_pitr_drill.sh.
set -euo pipefail
umask 077

BACKUP=""
OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --backup) BACKUP="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
[ -n "$BACKUP" ] && [ -n "$OUT" ] || { echo "usage: pg-restore-drill.sh --backup DIR --out DIR" >&2; exit 2; }
[ -f "$BACKUP/manifest.json" ] || { echo "manifest missing in $BACKUP" >&2; exit 1; }
for cmd in tar sha256sum pg_verifybackup python3; do
  command -v "$cmd" >/dev/null || { echo "$cmd is required" >&2; exit 1; }
done

START_EPOCH="$(python3 -c 'import time;print(time.time())')"
DEST="$OUT/restored"
rm -rf "$DEST"
mkdir -p "$DEST/base"

readarray -t BASE_META < <(python3 - "$BACKUP/manifest.json" <<'PY'
import json, sys
m = json.load(open(sys.argv[1], encoding="utf-8"))
base = m.get("base_backup") or {}
wal = m.get("wal_archive") or {}
print(m.get("kind") or "")
print(base.get("path") or "")
print(base.get("sha256") or "")
print(int(base.get("bytes") or 0))
print(wal.get("path") or "")
print(wal.get("sha256") or "")
print(int(wal.get("bytes") or 0))
PY
)
KIND="${BASE_META[0]:-}"
BASE_REL="${BASE_META[1]:-}"
BASE_SHA="${BASE_META[2]:-}"
BASE_BYTES="${BASE_META[3]:-0}"
[ "$KIND" = "pg_basebackup" ] || { echo "manifest kind is not pg_basebackup: $KIND" >&2; exit 1; }
[ -n "$BASE_REL" ] && [ -n "$BASE_SHA" ] || { echo "manifest missing base_backup path/sha256" >&2; exit 1; }
case "$BASE_REL" in
  /*|*..*) echo "manifest base_backup path must stay inside backup: $BASE_REL" >&2; exit 1 ;;
esac
BASE_SRC="$BACKUP/$BASE_REL"
[ -f "$BASE_SRC" ] || { echo "base backup missing: $BASE_SRC" >&2; exit 1; }
ACTUAL_BASE_SHA="$(sha256sum "$BASE_SRC" | cut -d' ' -f1)"
[ "$BASE_SHA" = "$ACTUAL_BASE_SHA" ] || { echo "base backup sha256 mismatch" >&2; exit 1; }
ACTUAL_BASE_BYTES="$(wc -c < "$BASE_SRC" | tr -d ' ')"
[ "$ACTUAL_BASE_BYTES" = "$BASE_BYTES" ] || { echo "base backup size $ACTUAL_BASE_BYTES != manifest $BASE_BYTES" >&2; exit 1; }
tar -xzf "$BASE_SRC" -C "$DEST/base" || { echo "base backup extraction failed" >&2; exit 1; }
pg_verifybackup "$DEST/base"

WAL_VERIFIED=false
WAL_REL="${BASE_META[4]:-}"
WAL_SHA="${BASE_META[5]:-}"
WAL_BYTES="${BASE_META[6]:-0}"
if [ -n "$WAL_REL" ]; then
  case "$WAL_REL" in
    /*|*..*) echo "manifest wal_archive path must stay inside backup: $WAL_REL" >&2; exit 1 ;;
  esac
  WAL_SRC="$BACKUP/$WAL_REL"
  [ -f "$WAL_SRC" ] || { echo "wal archive missing: $WAL_SRC" >&2; exit 1; }
  ACTUAL_WAL_SHA="$(sha256sum "$WAL_SRC" | cut -d' ' -f1)"
  [ "$WAL_SHA" = "$ACTUAL_WAL_SHA" ] || { echo "wal archive sha256 mismatch" >&2; exit 1; }
  ACTUAL_WAL_BYTES="$(wc -c < "$WAL_SRC" | tr -d ' ')"
  [ "$ACTUAL_WAL_BYTES" = "$WAL_BYTES" ] || { echo "wal archive size $ACTUAL_WAL_BYTES != manifest $WAL_BYTES" >&2; exit 1; }
  mkdir -p "$DEST/wal-archive"
  tar -xzf "$WAL_SRC" -C "$DEST/wal-archive" || { echo "wal archive extraction failed" >&2; exit 1; }
  WAL_VERIFIED=true
fi

END_EPOCH="$(python3 -c 'import time;print(time.time())')"
python3 - "$BACKUP/manifest.json" "$OUT/drill.json" "$START_EPOCH" "$END_EPOCH" "$WAL_VERIFIED" <<'PY'
import json, sys
from datetime import datetime, timezone
manifest = json.load(open(sys.argv[1], encoding="utf-8"))
start = float(sys.argv[3])
payload = {
    "schema_version": 1,
    "backup": sys.argv[1],
    "restored_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "rto_ms": int((float(sys.argv[4]) - start) * 1000),
    "integrity_check": "pg_verifybackup_ok",
    "base_backup_sha256": manifest["base_backup"]["sha256"],
    "wal_verified": sys.argv[5] == "true",
    "wal_archive_sha256": (manifest.get("wal_archive") or {}).get("sha256"),
    "source": manifest.get("source") or {},
    "note": "offline artifact verification; live-instance restore/PITR drills are scripts/pg_physical_restore_drill.sh and scripts/pg_pitr_drill.sh",
}
with open(sys.argv[2], "w", encoding="utf-8") as fh:
    json.dump(payload, fh, indent=2)
    fh.write("\n")
PY
chmod 0600 "$OUT/drill.json"
echo "pg restore drill ok: $OUT/drill.json"
cat "$OUT/drill.json"
