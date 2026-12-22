#!/usr/bin/env bash
# Production Compose preflight + start.
#
#   deploy/production/up.sh                 # docker compose up -d
#   deploy/production/up.sh --force-recreate
#
# The raw compose file interpolates WXLIKE_IMAGE but cannot validate its
# shape. This wrapper loads the protected env file, requires a digest-pinned
# reference, and only then hands control to Docker Compose.
#
# #683：admin 已嵌入 server 容器（进程内回环监听），不再有独立 admin 镜像/
# env 文件；admin 令牌等统一在 wxlike.env 中。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ENV_FILE="${WXLIKE_ENV_FILE:-$ROOT/deploy/production/wxlike.env}"

[ -r "$ENV_FILE" ] || {
  echo "missing or unreadable env file: $ENV_FILE" >&2
  echo "copy deploy/production/wxlike.env.example to wxlike.env and fill every CHANGE_ME value first" >&2
  exit 1
}

# Env file is shell assignments by contract (see the .example file). Load it in
# a subshell, then export the image reference needed for the preflight; the
# compose command still receives the file explicitly.
set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

"$ROOT/deploy/production/check-image-ref.sh" "${WXLIKE_IMAGE:-}"

exec docker compose \
  -f "$ROOT/containers/server/compose.prod.yml" \
  --env-file "$ENV_FILE" \
  up -d "$@"
