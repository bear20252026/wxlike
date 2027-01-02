#!/usr/bin/env bash
# Consistent backup + optional media archive + manifest.
#
# SQLite (default, zero-regression path):
#   deploy/production/backup.sh --db /var/lib/wxlike/wxlike.db \
#     --media /var/lib/wxlike/media --out /var/backups/wxlike
#
# PostgreSQL (logical dump; for physical base backup + WAL/PITR use
# pg-backup.sh and docs/ops/pg-cutover-runbook.md):
#   deploy/production/backup.sh --pg-url "postgresql://..." --out /var/backups/wxlike
#   (prefer --pg-url-file /run/secrets/wxlike_pg_url or PGPASSWORD so the DSN
#    password does not appear in process arguments)
#
# SQLite is copied with `.backup`, not cp: a live WAL database copied byte-wise
# can be torn. The copy is then integrity-checked before it is accepted.
# PostgreSQL uses `pg_dump --format=custom` (consistent snapshot) and verifies
# the archive with `pg_restore --list`.
#
# Output is private even when the caller's umask is permissive: the backup
# directory is 0700 and every file in it is 0600.
set -euo pipefail
umask 077

DB=""
PG_URL=""
PG_URL_FILE=""
MEDIA=""
OUT=""
LABEL="manual"
while [ $# -gt 0 ]; do
  case "$1" in
    --db) DB="$2"; shift 2 ;;
    --pg-url) PG_URL="$2"; shift 2 ;;
    --pg-url-file) PG_URL_FILE="$2"; shift 2 ;;
    --media) MEDIA="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --label) LABEL="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
if [ -n "$PG_URL_FILE" ]; then
  [ -r "$PG_URL_FILE" ] || { echo "pg url file not readable: $PG_URL_FILE" >&2; exit 1; }
  IFS= read -r PG_URL < "$PG_URL_FILE" || true
fi
if [ -n "$PG_URL" ] && [ -n "$DB" ]; then
  echo "use exactly one database source: --db (SQLite) or --pg-url (PostgreSQL)" >&2
  exit 2
fi
[ -n "$DB" ] || [ -n "$PG_URL" ] || {
  echo "usage: backup.sh (--db FILE | --pg-url URL | --pg-url-file FILE) --out DIR [--media DIR] [--label NAME]" >&2
  exit 2
}
[ -n "$OUT" ] || { echo "usage: backup.sh (--db FILE | --pg-url URL) --out DIR [--media DIR]" >&2; exit 2; }
if [ -n "$MEDIA" ] && [ ! -d "$MEDIA" ]; then
  echo "media directory not found: $MEDIA (omit --media for a database-only backup)" >&2
  exit 1
fi

PG_MODE=false
if [ -n "$PG_URL" ]; then
  PG_MODE=true
  command -v pg_dump >/dev/null || { echo "pg_dump is required" >&2; exit 1; }
  command -v pg_restore >/dev/null || { echo "pg_restore is required" >&2; exit 1; }
  command -v psql >/dev/null || { echo "psql is required" >&2; exit 1; }
else
  [ -f "$DB" ] || { echo "database not found: $DB" >&2; exit 1; }
  command -v sqlite3 >/dev/null || { echo "sqlite3 is required" >&2; exit 1; }
fi

# Git Bash on Windows runs a native sqlite3 that does not understand /tmp paths.
sqlpath() { if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi; }

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
DEST="$OUT/${LABEL}-${STAMP}"
mkdir -p "$DEST"
chmod 0700 "$DEST"
STARTED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

if [ "$PG_MODE" = true ]; then
  # Logical dump of the whole database (all schemas, including media/identity
  # etc.). --no-owner/--no-privileges keeps restore portable across roles.
  pg_dump --dbname="$PG_URL" --format=custom --no-owner --no-privileges \
    --file="$DEST/wxlike.pg.dump"
  chmod 0600 "$DEST/wxlike.pg.dump"
  # TOC verification: a truncated/corrupt custom archive fails here.
  pg_restore --list "$DEST/wxlike.pg.dump" >/dev/null
  INTEGRITY="pg_restore_list_ok"
  SCHEMA_VERSION=0
  USERS="$(psql "$PG_URL" -X -At -v ON_ERROR_STOP=1 -c "SELECT count(*) FROM users;" 2>/dev/null || echo 0)"
  MESSAGES="$(psql "$PG_URL" -X -At -v ON_ERROR_STOP=1 -c "SELECT count(*) FROM messages;" 2>/dev/null || echo 0)"
  DB_FILE="$DEST/wxlike.pg.dump"
  DB_REL="wxlike.pg.dump"
  DB_KIND="postgres"
else
  sqlite3 "$(sqlpath "$DB")" ".backup '$(sqlpath "$DEST/wxlike.db")'"
  chmod 0600 "$DEST/wxlike.db"
  INTEGRITY="$(sqlite3 "$(sqlpath "$DEST/wxlike.db")" 'PRAGMA integrity_check;')"
  [ "$INTEGRITY" = "ok" ] || { echo "backup failed integrity_check: $INTEGRITY" >&2; exit 1; }
  SCHEMA_VERSION="$(sqlite3 "$(sqlpath "$DEST/wxlike.db")" 'PRAGMA user_version;')"
  USERS="$(sqlite3 "$(sqlpath "$DEST/wxlike.db")" "SELECT count(*) FROM users;" 2>/dev/null || echo 0)"
  MESSAGES="$(sqlite3 "$(sqlpath "$DEST/wxlike.db")" "SELECT count(*) FROM messages;" 2>/dev/null || echo 0)"
  DB_FILE="$DEST/wxlike.db"
  DB_REL="wxlike.db"
  DB_KIND="sqlite"
fi

if [ -n "$MEDIA" ]; then
  tar -czf "$DEST/media.tar.gz" -C "$MEDIA" .
  chmod 0600 "$DEST/media.tar.gz"
  MEDIA_SHA="$(sha256sum "$DEST/media.tar.gz" | cut -d' ' -f1)"
  MEDIA_BYTES="$(wc -c < "$DEST/media.tar.gz" | tr -d ' ')"
else
  MEDIA_SHA=""
  MEDIA_BYTES=0
fi

DB_SHA="$(sha256sum "$DB_FILE" | cut -d' ' -f1)"
DB_BYTES="$(wc -c < "$DB_FILE" | tr -d ' ')"
FINISHED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

python3 - "$(sqlpath "$DEST/manifest.json")" <<PY
import json, sys
payload = {
    "schema_version": 1,
    "label": "${LABEL}",
    "started_at": "${STARTED}",
    "finished_at": "${FINISHED}",
    "database": {
        "kind": "${DB_KIND}",
        "path": "${DB_REL}",
        "sha256": "${DB_SHA}",
        "bytes": int("${DB_BYTES}"),
        "schema_version": int("${SCHEMA_VERSION}" or 0),
    },
    "media": {"included": bool("${MEDIA_SHA}"), "path": "media.tar.gz" if "${MEDIA_SHA}" else None, "sha256": "${MEDIA_SHA}" or None, "bytes": int("${MEDIA_BYTES}")},
    "counts": {"users": int("${USERS}" or 0), "messages": int("${MESSAGES}" or 0)},
    "integrity_check": "${INTEGRITY}",
}
with open(sys.argv[1], "w", encoding="utf-8") as fh:
    json.dump(payload, fh, indent=2)
    fh.write("\n")
PY
chmod 0600 "$DEST/manifest.json"
chmod 0700 "$DEST"

echo "backup ok: $DEST"
echo "  db=${DB_BYTES}B kind=${DB_KIND} sha256=${DB_SHA} users=${USERS} messages=${MESSAGES} schema=${SCHEMA_VERSION}"
[ -n "$MEDIA_SHA" ] && echo "  media=${MEDIA_BYTES}B sha256=${MEDIA_SHA}"
echo "  RPO is the backup schedule, not this script; see deploy/runbooks/backup-restore.md"
