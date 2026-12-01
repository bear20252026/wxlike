#!/usr/bin/env bash
# Fail closed unless every image reference is pinned by digest.
#
#   deploy/production/check-image-ref.sh "$WXLIKE_IMAGE" "$WXLIKE_ADMIN_IMAGE"
#
# Compose interpolation cannot validate `${WXLIKE_IMAGE}`. This preflight is
# what turns "the README says use a digest" into a command that refuses a tag
# or a CHANGE_ME placeholder before `docker compose up` starts a container.
set -euo pipefail

[ "$#" -ge 1 ] || {
  echo "usage: check-image-ref.sh IMAGE_REF [IMAGE_REF...]" >&2
  exit 2
}

fail() {
  printf 'image reference rejected: %s\n' "$*" >&2
  exit 1
}

for ref in "$@"; do
  [ -n "$ref" ] || fail "empty reference"
  case "$ref" in
    *CHANGE_ME*) fail "$ref (placeholder is not a digest)" ;;
    *[[:space:]]*) fail "$ref (whitespace is not allowed)" ;;
  esac
  # Accept an optional tag before the digest, but the digest is mandatory.
  if [[ ! "$ref" =~ ^[^[:space:]@]+(@sha256:[0-9a-f]{64})$ ]]; then
    fail "$ref (expected <repository>@sha256:<64 lowercase hex>; tags/latest are not immutable)"
  fi
done

printf 'image references pinned: %s\n' "$*"
