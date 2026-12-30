#!/usr/bin/env bash
# Preflight for a public/NAT LiveKit + coturn deployment.
#
# This validates the production config shape and certificate files before
# `docker compose --profile rtc up`. It does NOT prove public reachability or
# replace the production NAT/TLS sign-off recorded in deploy/rtc/README.md.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
LIVEKIT_CONFIG="${WXLIKE_LIVEKIT_CONFIG:-$ROOT/deploy/rtc/livekit.prod.yaml}"
CERT_DIR="${WXLIKE_TURN_CERT_DIR:-$ROOT/deploy/rtc/certs}"
CERT_FILE="${WXLIKE_TURN_CERT:-/etc/coturn/certs/turn.crt}"
KEY_FILE="${WXLIKE_TURN_KEY:-/etc/coturn/certs/turn.key}"

fail() {
  echo "rtc prod preflight rejected: $*" >&2
  exit 1
}

[ -r "$LIVEKIT_CONFIG" ] || fail "livekit config not readable: $LIVEKIT_CONFIG"
grep -Eq '^[[:space:]]*use_external_ip:[[:space:]]*true([[:space:]]|$)' "$LIVEKIT_CONFIG" \
  || fail "livekit config must set rtc.use_external_ip: true"

case "${WXLIKE_LIVEKIT_URL:-}" in
  wss://*) ;;
  *) fail "WXLIKE_LIVEKIT_URL must be a client-reachable wss:// URL" ;;
esac

case "${WXLIKE_TURN_URL:-}" in
  turns:*) ;;
  turn:*) fail "production should expose turns:// (TLS) rather than plain turn://" ;;
  *) fail "WXLIKE_TURN_URL must be turn(s)://..." ;;
esac

[ -n "${WXLIKE_LIVEKIT_API_KEY:-}" ] || fail "WXLIKE_LIVEKIT_API_KEY is empty"
[ -n "${WXLIKE_LIVEKIT_API_SECRET:-}" ] || fail "WXLIKE_LIVEKIT_API_SECRET is empty"
[ "${#WXLIKE_LIVEKIT_API_SECRET}" -ge 32 ] || fail "WXLIKE_LIVEKIT_API_SECRET must be at least 32 bytes"
[ -n "${WXLIKE_TURN_SECRET:-}" ] || fail "WXLIKE_TURN_SECRET is empty"

EXTERNAL_IP="${WXLIKE_TURN_EXTERNAL_IP:-}"
[ -n "$EXTERNAL_IP" ] || fail "WXLIKE_TURN_EXTERNAL_IP is empty (set PUBLIC_IP or PUBLIC_IP/PRIVATE_IP behind 1:1 NAT)"
if ! [[ "$EXTERNAL_IP" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}(/[0-9]{1,3}(\.[0-9]{1,3}){3})?$ ]] \
  && ! [[ "$EXTERNAL_IP" =~ ^\[[0-9a-fA-F:]+\](/[0-9a-fA-F:]+)?$ ]]; then
  fail "WXLIKE_TURN_EXTERNAL_IP must be IPv4 or IPv4/IPv4 (or bracketed IPv6)"
fi

case "$CERT_FILE" in
  /etc/coturn/certs/*) ;;
  *) fail "WXLIKE_TURN_CERT must point inside /etc/coturn/certs (container mount)" ;;
esac
case "$KEY_FILE" in
  /etc/coturn/certs/*) ;;
  *) fail "WXLIKE_TURN_KEY must point inside /etc/coturn/certs (container mount)" ;;
esac
[ -r "$CERT_DIR/turn.crt" ] || fail "missing readable certificate: $CERT_DIR/turn.crt"
[ -r "$CERT_DIR/turn.key" ] || fail "missing readable key: $CERT_DIR/turn.key"

echo "rtc prod preflight ok: config=$LIVEKIT_CONFIG cert_dir=$CERT_DIR public_ip=$EXTERNAL_IP"
echo "  note: configuration-only check; public wss/turns/NAT reachability still requires production sign-off"
