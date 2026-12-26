#!/usr/bin/env bash
# PostgreSQL physical base backup + manifest (+ optional WAL archive snapshot).
#
#   deploy/production/pg-backup.sh --pg-url "postgresql://..." \
#     --out /var/backups/wxlike --label nightly
#   # optional: include the archive WAL directory so the backup is self-contained
#   # for PITR (large; production normally relies on continuous WAL shipping):
#   deploy/production/pg-backup.sh --pg-url-file /run/secrets/wxlike_pg_url \
#     --wal-archive /var/lib/wxlike/wal-archive --out /var/backups/wxlike
#
# Output:
#   <out>/<label>-<stamp>/base.tar.gz      physical base backup (plain format)
#   <out>/<label>-<stamp>/wal-archive.tar.gz (only with --wal-archive)
#   <out>/<label>-<stamp>/manifest.json    sha256/bytes + source metadata
#
# The base backup is verified with `pg_verifybackup` BEFORE it is compressed
# and hashed; a backup that does not verify is never reported as ok.
# Restore/PITR drills: scripts/pg_physical_restore_drill.sh and
# scripts/pg_pitr_drill.sh (see docs/ops/pg-cutover-runbook.md).
set -euo pipefail
umask 077

PG_URL=""
PG_URL_FILE=""
OUT=""
LABEL="manual"
WAL_ARCHIVE=""
while [ $# -gt 0 ]; do
  case "$1" in
    --pg-url) PG_URL="$2"; shift 2 ;;
    --pg-url-file) PG_URL_FILE="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --label) LABEL="$2"; shift 2 ;;
    --wal-archive) WAL_ARCHIVE="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
if [ -n "$PG_URL_FILE" ]; then
  [ -r "$PG_URL_FILE" ] || { echo "pg url file not readable: $PG_URL_FILE" >&2; exit 1; }
  IFS= read -r PG_URL < "$PG_URL_FILE" || true
fi
[ -n "$PG_URL" ] && [ -n "$OUT" ] || {
  echo "usage: pg-backup.sh (--pg-url URL | --pg-url-file FILE) --out DIR [--label NAME] [--wal-archive DIR]" >&2
  exit 2
}
for cmd in pg_basebackup pg_verifybackup psql tar sha256sum; do
  command -v "$cmd" >/dev/null || { echo "$cmd is required" >&2; exit 1; }
done
if [ -n "$WAL_ARCHIVE" ]; then
  [ -d "$WAL_ARCHIVE" ] || { echo "wal archive directory not found: $WAL_ARCHIVE" >&2; exit 1; }
  [ -r "$WAL_ARCHIVE" ] || { echo "wal archive directory not readable: $WAL_ARCHIVE" >&2; exit 1; }
fi

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
DEST="$OUT/${LABEL}-${STAMP}"
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/wxlike-pg-base-XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$DEST"
chmod 0700 "$DEST"
STARTED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

# Source metadata captured before the backup (no passwords included).
META="$(psql "$PG_URL" -X -At -F $'\t' -v ON_ERROR_STOP=1 -c \
  "SELECT current_setting('server_version'), current_setting('archive_mode'), COALESCE(current_setting('archive_command', true), ''), COALESCE((SELECT last_archived_wal FROM pg_stat_archiver), '')")"
IFS=$'\t' read -r SERVER_VERSION ARCHIVE_MODE ARCHIVE_COMMAND LAST_ARCHIVED_WAL <<< "$META"

pg_basebackup --dbname="$PG_URL" --pgdata="$STAGE/base" --format=plain \
  --wal-method=stream --checkpoint=fast --progress
pg_verifybackup "$STAGE/base"
START_WAL="$(sed -n 's/^START WAL LOCATION: //p' "$STAGE/base/backup_label" | head -1 || true)"

tar -czf "$DEST/base.tar.gz" -C "$STAGE/base" .
chmod 0600 "$DEST/base.tar.gz"
BASE_SHA="$(sha256sum "$DEST/base.tar.gz" | cut -d' ' -f1)"
BASE_BYTES="$(wc -c < "$DEST/base.tar.gz" | tr -d ' ')"

WAL_INCLUDED=false
WAL_SHA=""
WAL_BYTES=0
if [ -n "$WAL_ARCHIVE" ]; then
  tar -czf "$DEST/wal-archive.tar.gz" -C "$WAL_ARCHIVE" .
  chmod 0600 "$DEST/wal-archive.tar.gz"
  WAL_SHA="$(sha256sum "$DEST/wal-archive.tar.gz" | cut -d' ' -f1)"
  WAL_BYTES="$(wc -c < "$DEST/wal-archive.tar.gz" | tr -d ' ')"
  WAL_INCLUDED=true
fi
FINISHED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

python3 - "$DEST/manifest.json" <<PY
import json, sys
payload = {
    "schema_version": 1,
    "kind": "pg_basebackup",
    "label": "${LABEL}",
    "started_at": "${STARTED}",
    "finished_at": "${FINISHED}",
    "base_backup": {
        "path": "base.tar.gz",
        "sha256": "${BASE_SHA}",
        "bytes": int("${BASE_BYTES}"),
        "start_wal_location": "${START_WAL}",
    },
    "wal_archive": {
        "included": "${WAL_INCLUDED}" == "true",
        "path": "wal-archive.tar.gz" if "${WAL_INCLUDED}" == "true" else None,
        "sha256": "${WAL_SHA}" or None,
        "bytes": int("${WAL_BYTES}"),
    },
    "source": {
        "server_version": "${SERVER_VERSION}",
        "archive_mode": "${ARCHIVE_MODE}",
        "archive_command": "${ARCHIVE_COMMAND}",
        "last_archived_wal": "${LAST_ARCHIVED_WAL}",
    },
    "integrity_check": "pg_verifybackup_ok",
}
with open(sys.argv[1], "w", encoding="utf-8") as fh:
    json.dump(payload, fh, indent=2)
    fh.write("\n")
PY
chmod 0600 "$DEST/manifest.json"
chmod 0700 "$DEST"

echo "pg base backup ok: $DEST"
echo "  base=${BASE_BYTES}B sha256=${BASE_SHA} start_wal=${START_WAL:-unknown}"
echo "  archive_mode=${ARCHIVE_MODE} last_archived_wal=${LAST_ARCHIVED_WAL:-none} wal_included=${WAL_INCLUDED}"
echo "  verify/restore drills: scripts/pg_physical_restore_drill.sh, scripts/pg_pitr_drill.sh"
