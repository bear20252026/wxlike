#!/usr/bin/env bash
# Production Compose preflight + start.
#
#   deploy/production/up.sh                 # docker compose up -d
#   deploy/production/up.sh --force-recreate
#
# The raw compose file interpolates WXLIKE_IMAGE / WXLIKE_ADMIN_IMAGE but cannot
# validate their shape. This wrapper loads both protected env files, requires
# digest-pinned references, and only then hands control to Docker Compose.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ENV_FILE="${WXLIKE_ENV_FILE:-$ROOT/deploy/production/wxlike.env}"
ADMIN_ENV_FILE="${WXLIKE_ADMIN_ENV_FILE:-$ROOT/deploy/production/wxlike-admin.env}"

for file in "$ENV_FILE" "$ADMIN_ENV_FILE"; do
  [ -r "$file" ] || {
    echo "missing or unreadable env file: $file" >&2
    echo "copy the .example files and fill every CHANGE_ME value first" >&2
    exit 1
  }
done

# Env files are shell assignments by contract (see the .example files). Load
# them in a subshell, then export only the two image references needed for the
# preflight; the compose command still receives both files explicitly.
set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
# shellcheck disable=SC1090
. "$ADMIN_ENV_FILE"
set +a

"$ROOT/deploy/production/check-image-ref.sh" \
  "${WXLIKE_IMAGE:-}" "${WXLIKE_ADMIN_IMAGE:-}"

exec docker compose \
  -f "$ROOT/containers/server/compose.prod.yml" \
  --env-file "$ENV_FILE" \
  --env-file "$ADMIN_ENV_FILE" \
  up -d "$@"
