#!/usr/bin/env python3
"""Build a reproducible, NON-PRODUCTION representative SQLite snapshot.

The snapshot shape (the committed ``composition/data-import/inventory/sqlite_snapshot.txt``
catalog inventory, currently 119 tables) is created by
``wximport.snapshot.build_snapshot_database`` -- the exact same inventory the CI
census (``pg_data_import_census.sh``) and full-shape import
(``pg_data_import_full_shape.sh``) use; the planned import count (107 under A1)
is derived by ``wximport.plan.build_plan``. Rows are deterministic synthetic
fixtures seeded by this script; they are NOT a production dump and must not be
used to claim production cutover acceptance.

The output SQLite file is written outside git (default
``<repo>/var/snapshot/wxlike-representative.db``; ``/var/`` is git-ignored) together
with ``source-manifest.json`` (per-table row counts, multiset digests, file
SHA-256, SQLite ``data_version`` and generator metadata).

Usage (from the repo root):

    python composition/data-import/build_representative_snapshot.py \
        [--output PATH] [--manifest PATH] [--seed 20261204]

The script only writes the output database/manifest; it never modifies the
repository source tree.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import random
import sqlite3
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE))

from wximport.codec import RowDigest  # noqa: E402
from wximport.snapshot import build_snapshot_database, parse_snapshot  # noqa: E402

DEFAULT_OUTPUT = REPO / "var" / "snapshot" / "wxlike-representative.db"
DEFAULT_MANIFEST = REPO / "var" / "snapshot" / "source-manifest.json"
SNAPSHOT_TXT = REPO / "composition" / "data-import" / "inventory" / "sqlite_snapshot.txt"

# Fixed epoch so the fixture is byte/logically reproducible without wall clock.
BASE_MS = 1_733_000_000_000  # 2024-12-01T00:00:00Z
DAY_MS = 86_400_000

USERS = [f"u-{1001 + i}" for i in range(8)]
CONV_IDS = [f"c-{2001 + i}" for i in range(12)]
CHANNEL_IDS = [f"ch-{3001 + i}" for i in range(6)]
COMMUNITY_IDS = [f"cm-{4001 + i}" for i in range(4)]
GROUP_IDS = [f"g-{5001 + i}" for i in range(6)]
ARTICLE_IDS = [f"a-{6001 + i}" for i in range(10)]
NOTE_IDS = [f"n-{7001 + i}" for i in range(12)]
MOMENT_IDS = [f"m-{8001 + i}" for i in range(12)]
MEDIA_IDS = [f"md-{9001 + i}" for i in range(12)]
THREAD_IDS = [f"t-{10001 + i}" for i in range(8)]
STATUS_IDS = [f"s-{11001 + i}" for i in range(10)]
VIDEO_IDS = [f"v-{12001 + i}" for i in range(8)]
PACKET_IDS = [f"rp-{13001 + i}" for i in range(10)]
PUBLISHER_IDS = [f"pub-{14001 + i}" for i in range(6)]
DEVICE_IDS = [f"dev-{15001 + i}" for i in range(10)]

# Explainable row counts for the high-value / high-volume tables. Every table
# not listed here receives DEFAULT_ROWS rows by the generic filler.
ROW_COUNTS: dict[str, int] = {
    "users": 8,
    "sessions": 12,
    "identity_refresh": 10,
    "identity_session_meta": 10,
    "identity_device": 8,
    "devices": 10,
    "push_device": 8,
    "media": 12,
    "channels": 6,
    "communities": 4,
    "community_members": 12,
    "groups": 6,
    "group_members": 14,
    "group_meta": 6,
    "group_invites": 6,
    "group_announcement": 6,
    "group_mutes": 4,
    "group_join_requests": 6,
    "group_member_acs": 6,
    "group_governance_audit": 10,
    "channel_role": 8,
    "friends": 12,
    "friend_requests": 8,
    "friend_acs": 10,
    "friend_policy": 8,
    "friend_tag": 10,
    "blocks": 8,
    "relations_audit": 12,
    "mailbox": 240,
    "mailbox_change": 60,
    "conversation_projection": 12,
    "conversation_event": 120,
    "conversation_pref": 12,
    "conversation_clear": 8,
    "device_cursor": 20,
    "read_cursor": 20,
    "msg_user_state": 20,
    "delivery_task": 120,
    "threads": 8,
    "thread_messages": 120,
    "thread_subs": 10,
    "articles": 10,
    "article_versions": 20,
    "article_reactions": 30,
    "article_reads": 24,
    "notes": 12,
    "note_versions": 24,
    "moments": 12,
    "moment_comments": 30,
    "moment_likes": 24,
    "moment_drafts": 8,
    "statuses": 10,
    "status_reactions": 20,
    "status_background_drafts": 4,
    "video_posts": 8,
    "video_comments": 20,
    "video_likes": 20,
    "video_follows": 10,
    "video_refs": 8,
    "publishers": 6,
    "publisher_follows": 12,
    "wallets": 8,
    "ledger": 40,
    "wallet_idem": 16,
    "redpackets": 10,
    "reconcile_runs": 6,
    "notifications": 160,
    "notification_settings": 16,
    "audit_log": 240,
    "reports": 12,
    "moderation_queue": 10,
    "contact_log": 30,
    "member_log": 30,
    "member_snapshot": 20,
    "identity_challenge": 10,
    "identity_consent": 8,
    "identity_export_link": 6,
    "identity_governance_audit": 12,
    "identity_governance_label": 10,
    "identity_job": 10,
    "identity_pref": 20,
    "identity_qr": 8,
    "identity_reset_token": 8,
    "identity_retry": 6,
    "identity_step_up": 8,
    "identity_throttle": 8,
    "identity_token_serial": 1,
    "identity_user_governance": 8,
    "recovery_codes": 8,
    "prekey_bundles": 8,
    "content_index": 12,
    "favorites": 24,
    "ephemeral": 16,
    "live_sessions": 6,
    "live_viewers": 18,
    "message_requests": 10,
    "message_submit": 20,
    "idempotency": 12,
    "captcha": 8,
    "secret_settings": 6,
    "secret_verifications": 10,
    "sticker_packs": 6,
    "stickers": 18,
    "user_settings": 8,
    "user_stickers": 16,
    "owner_seq": 10,
    "qr_ticket_creator": 6,
    "conv_owner": 8,
    "content_media_refs": 18,
}
DEFAULT_ROWS = 6

# Column-name -> candidate pool for reference-like TEXT columns.
def pool_for(name: str, i: int) -> str | None:
    n = name.lower()
    if any(k in n for k in ("user_id", "owner_uid", "actor_id", "payee_id", "issuer_id",
                            "from_uid", "to_uid", "uploader", "author", "creator", "host",
                            "reporter", "handler", "granted_by", "pinned_by", "created_by",
                            "sender", "actor", "owner", "subject", "target", "peer_id",
                            "friend_id", "blocked_id", "scanned_by", "verifier", "reporter")):
        return USERS[i % len(USERS)]
    if "conv" in n or n == "forward_of":
        return CONV_IDS[i % len(CONV_IDS)]
    if "channel" in n:
        return CHANNEL_IDS[i % len(CHANNEL_IDS)]
    if "community" in n:
        return COMMUNITY_IDS[i % len(COMMUNITY_IDS)]
    if "group" in n:
        return GROUP_IDS[i % len(GROUP_IDS)]
    if "article" in n:
        return ARTICLE_IDS[i % len(ARTICLE_IDS)]
    if "note" in n:
        return NOTE_IDS[i % len(NOTE_IDS)]
    if "moment" in n:
        return MOMENT_IDS[i % len(MOMENT_IDS)]
    if "media" in n or "avatar" in n or "thumb" in n:
        return MEDIA_IDS[i % len(MEDIA_IDS)]
    if "thread" in n:
        return THREAD_IDS[i % len(THREAD_IDS)]
    if "status" in n:
        return STATUS_IDS[i % len(STATUS_IDS)]
    if "video" in n:
        return VIDEO_IDS[i % len(VIDEO_IDS)]
    if "packet" in n or "redpacket" in n:
        return PACKET_IDS[i % len(PACKET_IDS)]
    if "publisher" in n:
        return PUBLISHER_IDS[i % len(PUBLISHER_IDS)]
    if "device" in n:
        return DEVICE_IDS[i % len(DEVICE_IDS)]
    if "session" in n or n == "sid":
        return f"sid-{USERS[i % len(USERS)]}-{(i % 2) + 1}"
    if "job_id" in n:
        return f"job-{i + 1:04d}"
    if "ticket" in n:
        return f"ticket-{i + 1:04d}"
    if "msg_id" in n or "message" in n:
        return f"msg-{i + 1:05d}"
    if "sticker" in n:
        return f"stk-{i + 1:04d}"
    if "pack_id" in n:
        return f"pack-{i % len(PUBLISHER_IDS) + 1:04d}"
    return None


ENUM_VALUES: dict[str, list[str]] = {
    "status": ["active", "open", "pending", "done", "closed", "archived"],
    "state": ["ready", "queued", "running", "succeeded", "failed", "expired"],
    "kind": ["text", "image", "system", "reaction", "note", "order"],
    "role": ["owner", "admin", "member", "guest"],
    "mode_want": ["read", "write", "admin"],
    "mode_given": ["read", "write", "admin"],
    "level": ["info", "warn", "mute", "block"],
    "decision": ["allow", "deny", "review"],
    "visibility": ["public", "friends", "private"],
    "direction": ["order", "topup"],
    "audience": ["user", "friends", "public"],
    "platform": ["ios", "android", "web", "desktop"],
    "provider": ["mock-provider", "wechat", "alipay"],
    "currency": ["CNY"],
    "action": ["create", "update", "delete", "login", "logout", "reconcile"],
    "purpose": ["login", "export", "reset", "step_up"],
    "ref_kind": ["conv", "public", "moment", "article"],
    "body_kind": ["plain", "markdown", "image"],
    "source_kind": ["message", "moment", "article"],
    "access_auth": ["required", "optional"],
    "access_anon": ["deny", "allow"],
    "auth_level": ["auth", "mfa"],
    "fund_class": ["virtual", "real"],
    "owner_type": ["user", "group", "channel", "community"],
    "target_kind": ["user", "message", "article", "moment"],
    "type_id": ["text", "image", "voice", "video"],
    "audit": ["ok"],
}

FREE_TEXT_HINTS = (
    "body", "text", "doc", "detail", "payload", "response", "trace", "reason", "error",
    "memo", "remark", "bio", "description", "announcement", "preview", "message", "title",
    "name", "label", "tag", "signature", "keywords", "features", "metadata", "claimers",
    "renditions", "labels", "otks", "action_json", "history_json", "before_json", "after_json",
    "rule_json", "payload_json", "result_json", "request_digest", "checksum", "digest",
    "content", "note", "comment", "caption", "quote", "subject", "summary", "extra", "value",
)
HASH_HINTS = ("hash", "secret", "salt", "token", "signature", "key", "digest", "nonce")
BOOL_NAMES = {
    "public", "has_thumb", "starred", "pinned", "muted", "archived", "hidden", "revoked",
    "suspended", "disabled", "totp_enabled", "allow_strangers", "approval", "all_muted",
    "recording", "withdrawn", "deleted", "used", "consumed", "applied", "claimed", "ok",
    "enabled", "trusted", "read", "verified", "is_admin", "default", "frozen",
}
TIMESTAMP_HINTS = ("_at", "_ms", "created_at", "updated_at", "expires_at", "last_seen",
                   "read_at", "saved_at", "published_at", "joined_at", "requested_at",
                   "started_at", "finished_at", "agreed_at", "verified_at", "installed_at",
                   "rotated_at", "used_at", "consumed_at", "revoked_at", "deleted_at",
                   "cleared_at", "frozen_at", "dissolved_at", "until_ms", "blocked_until",
                   "resend_after", "expire_at", "valid_from", "valid_to", "redeemed_at",
                   "claimed_at", "received_at", "sent_at_ms", "at_ms", "changed_at",
                   "updated_at_ms", "last_seen_ms", "created_ms", "scanned_at", "decided_at",
                   "issued_at", "granted_at", "joined_at", "last_ack_seq",
                   "suspended_until_ms", "expires_at", "started_at", "ended_at",
                   "next_at", "lease_until", "updated_at", "created_at",
)
MONEY_HINTS = ("amount", "balance", "total", "sum", "escrow", "supply", "funded_total",
               "claimed_total", "refunded_minor", "wallet_sum", "size", "bytes", "duration_ms",
               "width", "height", "viewers", "peak_viewers", "member_limit", "member_count",
               "users_checked", "mismatches", "claimed", "count",
               )
COUNTER_HINTS = ("version", "serial", "seq", "cursor", "attempts", "generation", "rounds",
                 "epoch", "sort_order", "position", "edit_version", "stored_cursor",
                 "read_cursor", "last_seq", "root_seq", "joined_seq", "left_seq",
                 "last_ack_seq", "member_count", "count", "status", "role",
                 )

EDGE_TEXT = "line1\r\nline2 中文「引号」\"quoted\" emoji😀\t末尾"

# Parent entities whose bare non-PK "id" keeps the canonical semantic pool so
# child "<parent>_id" columns stay coherent. All other tables' bare "id" is
# generated unique per row (see Seeder.text_value).
PARENT_BUSINESS_ID_TABLES = {
    "articles", "moments", "notes", "statuses", "media", "threads", "groups",
    "channels", "communities", "publishers", "video_posts", "stickers",
    "mailbox", "live_sessions",
}


def stable_hex(seed: str, length: int = 64) -> str:
    return hashlib.sha256(seed.encode("utf-8")).hexdigest()[:length]


def is_timestamp(name: str) -> bool:
    return name in TIMESTAMP_HINTS or name.endswith("_at") or name.endswith("_ms")


def is_money(name: str) -> bool:
    return any(h in name for h in MONEY_HINTS) and not is_timestamp(name)


def enum_value(name: str, i: int) -> str | None:
    n = name.lower()
    for key, values in ENUM_VALUES.items():
        if n == key or n.endswith("_" + key) or key in n:
            # Avoid matching e.g. "status_code" oddly; substring is fine for fixtures.
            return values[i % len(values)]
    return None


class Seeder:
    def __init__(self, tables, seed: int):
        self.tables = {t.name: t for t in tables}
        self.rng = random.Random(seed)
        self.pk_seen: dict[str, set[tuple]] = {}
        self.counts: dict[str, int] = {}
        self.strategy: dict[str, str] = {}

    # -- value generators -----------------------------------------------------
    def pk_value(self, table: str, col, i: int, pk_cols) -> object:
        name = col.name
        if col.kind == "int":
            return i + 1
        # TEXT primary key
        if len(pk_cols) == 1:
            if name == "id" or name.endswith("_id") or name in ("token", "sid", "key", "ticket_id"):
                pool = pool_for(name, i)
                if pool and name.endswith("_id"):
                    return pool
                return f"{table[:4]}-{i + 1:04d}"
            return f"{table[:4]}-{name}-{i + 1:04d}"
        # composite PK: prefer a coherent pool value, else a stable component
        pool = pool_for(name, i)
        if pool is not None:
            return pool
        if name in ("kind", "role", "tag", "key", "purpose", "state_type", "ref_kind",
                    "owner_type", "version", "seq"):
            return f"{name}-{i + 1:03d}"
        return f"{table[:4]}-{name}-{i + 1:04d}"

    def nonpk_value(self, table: str, col, i: int) -> object:
        name = col.name
        n = name.lower()
        # NULL for nullable optional columns, deterministic and rare.
        if not col.not_null and self.rng.random() < 0.15 and name not in (
            "user_id", "owner_id", "actor", "sender", "target", "subject", "sid", "token"
        ):
            return None
        if col.kind == "int":
            return self.int_value(table, name, i)
        return self.text_value(table, name, i)

    def int_value(self, table: str, name: str, i: int) -> int:
        # Explicit int64 boundary coverage must win over semantic ranges.
        if i == 0 and (
            (table == "audit_log" and name == "at_ms")
            or (table == "identity_job" and name == "bytes")
            or (table == "media" and name == "size")
        ):
            return 9_223_372_036_854_775_807
        # The PG compatibility view "media" hardcodes has_thumb=0 and recomputes
        # public as 0/1 from media_ref existence; the SQLite source must match
        # that round-trip shape or the target digest differs.
        if table == "media" and name == "has_thumb":
            return 0
        if table == "media" and name == "public":
            return i % 2
        if name in BOOL_NAMES or name.endswith("_enabled") or name.endswith("_deleted"):
            return i % 2
        if is_timestamp(name):
            if name in ("expires_at", "expire_at", "valid_to", "blocked_until", "until_ms",
                        "suspended_until_ms", "resend_after"):
                return BASE_MS + (i + 1) * DAY_MS * 30
            if name in ("ended_at", "finished_at", "used_at", "consumed_at", "revoked_at",
                        "deleted_at", "cleared_at", "frozen_at", "dissolved_at", "read_at",
                        "published_at", "redeemed_at", "claimed_at", "scanned_at", "decided_at"):
                return BASE_MS + i * DAY_MS
            return BASE_MS + i * 3_600_000 + (i * 137) % 1000
        if is_money(name):
            if name in ("size", "bytes", "duration_ms", "width", "height"):
                return 1024 * (i + 1) * (i + 1)
            if name in ("viewers", "peak_viewers", "member_limit", "member_count",
                        "users_checked", "mismatches"):
                return 10 + i * 7
            if name in ("claimed", "count", "claimed_total"):
                return (i % 5) + 1
            return 1000 + i * 137
        if name in COUNTER_HINTS or any(h in name for h in ("version", "serial", "seq", "cursor",
                                                             "attempts", "generation", "rounds",
                                                             "epoch", "sort_order", "position")):
            return i + 1
        return i + 1

    def text_value(self, table: str, name: str, i: int) -> str:
        n = name.lower()
        # explicit empty-string coverage for NOT NULL free-text columns
        if i % 7 == 0 and name in ("memo", "detail", "trace", "error", "remark", "preview",
                                    "signature", "body", "text", "reason", "label", "title",
                                    "description", "announcement", "bio", "message", "extra"):
            return ""
        if name in HASH_HINTS or any(h in n for h in ("hash", "secret", "salt", "signature",
                                                       "nonce", "pkce")):
            return stable_hex(f"{table}.{name}.{i}", 64 if "hash" in n or "secret" in n else 32)
        if n.endswith("_url") or "url" in n:
            return f"https://media.example.invalid/{table}/{i + 1}.bin"
        if name in ("phone_e164",):
            return f"+86138{i % 10:01d}{10000000 + i:08d}"
        if name in ("ip", "ip_hint"):
            return f"10.{i % 250}.{(i * 7) % 250}.{(i * 13) % 250}"
        if name in ("currency",):
            return "CNY"
        ev = enum_value(name, i)
        if ev is not None and name not in ("owner_id", "subject", "target"):
            return ev
        pool = pool_for(name, i)
        if pool is not None:
            return pool
        if any(h in n for h in ("json", "features", "metadata", "claimers", "renditions",
                                 "labels", "otks", "action_json", "history_json", "before_json",
                                 "after_json", "rule_json", "payload_json", "result_json")):
            return json.dumps({"idx": i, "table": table, "ok": True, "tags": ["a", "b"]},
                              ensure_ascii=False, separators=(",", ":"))
        if any(h in n for h in FREE_TEXT_HINTS):
            if i == 0 or i % 11 == 0:
                return EDGE_TEXT
            return f"representative {name} for {table} row {i + 1} 中文内容"
        if name == "id":
            # A bare non-PK "id" is the row's own business key; PostgreSQL
            # often adds a UNIQUE constraint on it (e.g. moment_comments.id).
            # Only known parent entities reuse the semantic pool that child
            # "<parent>_id" columns reference; every other table gets a
            # per-row unique id so the snapshot never violates PG uniqueness.
            if table in PARENT_BUSINESS_ID_TABLES:
                return pool_for(f"{table}_id", i) or f"{table[:4]}-{i + 1:04d}"
            return f"{table[:12]}-id-{i + 1:04d}"
        if n.endswith("_id") or name in ("token", "sid", "key", "ticket_id"):
            return f"{table[:4]}-{name}-{i + 1:04d}"
        return f"{name}-{i + 1}"

    # -- row assembly ---------------------------------------------------------
    def build_generic(self, table_name: str) -> list[dict]:
        table = self.tables[table_name]
        cols = list(table.columns)
        pk_cols = sorted((c for c in cols if c.primary_key_order),
                         key=lambda c: c.primary_key_order)
        n = ROW_COUNTS.get(table_name, DEFAULT_ROWS)
        rows: list[dict] = []
        seen: set[tuple] = set()
        for i in range(n):
            row: dict = {}
            for col in cols:
                if col.primary_key_order:
                    value = self.pk_value(table_name, col, i, pk_cols)
                else:
                    value = self.nonpk_value(table_name, col, i)
                row[col.name] = value
            # guarantee composite PK uniqueness with a deterministic salt bump
            key = tuple(row[c.name] for c in pk_cols)
            salt = 0
            while key in seen:
                salt += 1
                for col in pk_cols:
                    if col.kind == "text":
                        row[col.name] = f"{row[col.name]}-s{salt}"
                key = tuple(row[c.name] for c in pk_cols)
            seen.add(key)
            rows.append(row)
        return rows

    def insert_rows(self, conn: sqlite3.Connection, table_name: str, rows: list[dict]) -> None:
        table = self.tables[table_name]
        col_names = [c.name for c in table.columns]
        quoted = ", ".join(f'"{c}"' for c in col_names)
        placeholders = ", ".join("?" for _ in col_names)
        sql = f'INSERT INTO "{table_name}" ({quoted}) VALUES ({placeholders})'
        for row in rows:
            conn.execute(sql, [row.get(c) for c in col_names])
        self.counts[table_name] = len(rows)


# ---------------------------------------------------------------------------
# Custom coherent builders for the wallet/ledger core and identity root.
# ---------------------------------------------------------------------------

def build_users() -> list[dict]:
    rows = []
    for i, uid in enumerate(USERS):
        rows.append({
            "id": uid,
            "name": f"代表用户{i + 1}",
            "pw_salt": stable_hex(f"salt-{uid}", 32),
            "pw_hash": stable_hex(f"hash-{uid}", 64),
            "pw_rounds": 120_000 + i * 1000,
            "pw_algo": "argon2id",
            "totp_secret": None if i == 2 else stable_hex(f"totp-{uid}", 32),
            "totp_enabled": 1 if i in (0, 1, 2) else 0,
            "avatar": f"https://avatar.example.invalid/{uid}.png",
            "signature": EDGE_TEXT if i == 3 else f"签名 {i + 1} 中文",
            "created_at": BASE_MS + i * DAY_MS,
            "deleted_at": BASE_MS + 40 * DAY_MS if i == 6 else None,
            "suspended": 1 if i == 4 else 0,
            "disabled": 1 if i == 5 else 0,
            "suspended_until_ms": BASE_MS + 30 * DAY_MS if i == 4 else None,
        })
    return rows


def build_sessions() -> list[dict]:
    rows = []
    for i in range(12):
        uid = USERS[i % len(USERS)]
        j = i % 2 + 1
        rows.append({
            "token": f"tok-{uid}-{j}-{stable_hex(f'tok-{i}', 16)}",
            "user_id": uid,
            "created_at": BASE_MS + i * 3_600_000,
            "expires_at": BASE_MS + (i + 1) * DAY_MS,
            "sid": f"sid-{i + 1:02d}",
            "device_id": DEVICE_IDS[i % len(DEVICE_IDS)],
            "device_name": f"代表设备 {i + 1}",
            "ip": f"10.{i % 250}.{(i * 7) % 250}.{(i * 13) % 250}",
            "last_seen": BASE_MS + i * 60_000,
            "audience": "user",
        })
    return rows


def build_identity_refresh() -> list[dict]:
    rows = []
    for i in range(10):
        uid = USERS[i % len(USERS)]
        j = i % 2 + 1
        rows.append({
            "token_hash": stable_hex(f"refresh-{i}", 64),
            "sid": f"sid-{i + 1:02d}",
            "user_id": uid,
            "device_id": DEVICE_IDS[i % len(DEVICE_IDS)],
            "audience": "user",
            "generation": i + 1,
            "created_at": BASE_MS + i * 3_600_000,
            "expires_at": BASE_MS + (i + 30) * DAY_MS,
            "used_at": BASE_MS + i * 3_600_000 + 60_000 if i % 3 == 0 else None,
            "revoked_at": BASE_MS + 10 * DAY_MS if i % 4 == 0 else None,
        })
    return rows


def build_identity_session_meta() -> list[dict]:
    rows = []
    for i in range(10):
        uid = USERS[i % len(USERS)]
        j = i % 2 + 1
        rows.append({
            "sid": f"sid-{i + 1:02d}",
            "user_id": uid,
            "auth_level": "mfa" if i % 3 == 0 else "auth",
            "features": json.dumps({"push": True, "biometric": i % 2 == 0}, ensure_ascii=False),
            "serial": 1000 + i,
            "issued_at": BASE_MS + i * 3_600_000,
            "expires_at": BASE_MS + (i + 30) * DAY_MS,
        })
    return rows


def build_identity_token_serial() -> list[dict]:
    # PG CHECK identity_token_serial_id_check: id = 1
    return [{"id": 1, "serial": 100, "rotated_at": BASE_MS}]


def build_wallets_ledger() -> tuple[list[dict], list[dict]]:
    """Coherent wallets + ledger using the M013 sign convention.

    transfer_out / redpacket_out are negative; fund_in / transfer_in /
    redpacket_in / redpacket_refund are positive. wallet.balance equals the
    signed sum of that user's ledger rows (strict M013 migration passes).
    """
    wallets: list[dict] = []
    ledger: list[dict] = []
    ledger_id = 1
    out_kinds = ["transfer_out", "redpacket_out"]
    in_kinds = ["fund_in", "transfer_in", "redpacket_in", "redpacket_refund"]
    for ui, uid in enumerate(USERS):
        balance = 0
        # opening fund-in, large enough to cover later outs
        fund = 500_000 + ui * 50_000
        balance += fund
        ledger.append({
            "id": ledger_id, "user_id": uid, "kind": "fund_in", "amount": fund,
            "counterparty": "system", "ref_id": f"fund-{uid}", "memo": "开户入账",
            "created_at": BASE_MS + ui * DAY_MS,
        })
        ledger_id += 1
        # 2-4 outbound/inbound rows
        for k in range(3 + (ui % 2)):
            kind = out_kinds[(ui + k) % len(out_kinds)] if k % 2 == 0 else in_kinds[(ui + k) % len(in_kinds)]
            amount = 10_000 + (ui * 1000 + k * 137) % 40_000
            signed = -amount if kind in out_kinds else amount
            if signed < 0 and balance + signed < 0:
                kind = "transfer_in"
                signed = amount
            balance += signed
            memo = EDGE_TEXT if (ui == 0 and k == 0) else f"{kind} 流水 {k + 1}"
            ledger.append({
                "id": ledger_id, "user_id": uid, "kind": kind, "amount": amount,
                "counterparty": USERS[(ui + k + 1) % len(USERS)],
                "ref_id": f"ref-{uid}-{k}", "memo": memo,
                "created_at": BASE_MS + ui * DAY_MS + (k + 1) * 3_600_000,
            })
            ledger_id += 1
        wallets.append({"user_id": uid, "balance": balance})
    return wallets, ledger


def build_redpackets() -> list[dict]:
    rows = []
    for i in range(10):
        count = 3 + (i % 6)
        total = 100_000 + i * 10_000
        claimed = min(count, 1 + (i % count))
        claimed_total = total // 2 if claimed else 0
        rows.append({
            "id": PACKET_IDS[i],
            "from_uid": USERS[i % len(USERS)],
            "conv_id": CONV_IDS[i % len(CONV_IDS)],
            "total": total,
            "count": count,
            "claimed": claimed,
            "claimed_total": claimed_total,
            "claimers": json.dumps(USERS[:claimed], ensure_ascii=False),
            "memo": f"代表红包 {i + 1}",
            "status": "claimed" if claimed == count else "open",
            "created_at": BASE_MS + i * 3_600_000,
            "expire_at": BASE_MS + (i + 1) * DAY_MS,
        })
    return rows


def build_reconcile_runs(wallets: list[dict]) -> list[dict]:
    total = sum(w["balance"] for w in wallets)
    rows = []
    for i in range(6):
        rows.append({
            "id": i + 1,
            "at_ms": BASE_MS + i * DAY_MS,
            "users_checked": len(USERS),
            "wallet_sum": total,
            "escrow": 0,
            "supply": total,
            "funded_total": total,
            "mismatches": 0,
            "detail": json.dumps({"users": len(USERS), "note": "synthetic representative run"},
                                 ensure_ascii=False),
            "ok": 1,
        })
    return rows


CUSTOM_BUILDERS = {
    "users": build_users,
    "sessions": build_sessions,
    "identity_refresh": build_identity_refresh,
    "identity_session_meta": build_identity_session_meta,
    "identity_token_serial": build_identity_token_serial,
    "redpackets": build_redpackets,
}


def file_sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def git_commit() -> str:
    git = r"C:\Program Files\Git\cmd\git.exe"
    try:
        out = subprocess.run([git, "rev-parse", "HEAD"], cwd=REPO, capture_output=True,
                             text=True, timeout=20)
        if out.returncode == 0:
            return out.stdout.strip()
    except Exception:
        pass
    return "unknown"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--seed", type=int, default=20261204)
    args = parser.parse_args()

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.manifest.parent.mkdir(parents=True, exist_ok=True)

    tables = parse_snapshot(SNAPSHOT_TXT.read_text(encoding="utf-8"))
    # build_snapshot_database excludes schema_migrations (engine bookkeeping).
    built = build_snapshot_database(SNAPSHOT_TXT, args.output)
    table_names = [t.name for t in built]
    print(f"schema: {len(table_names)} business tables -> {args.output}")

    seeder = Seeder(tables, args.seed)
    conn = sqlite3.connect(args.output)
    try:
        conn.execute("PRAGMA foreign_keys=OFF")
        conn.execute("BEGIN")
        # wallets/ledger are built together for strict coherence.
        wallets, ledger = build_wallets_ledger()
        seeder.insert_rows(conn, "wallets", wallets)
        seeder.strategy["wallets"] = "custom-coherent"
        seeder.insert_rows(conn, "ledger", ledger)
        seeder.strategy["ledger"] = "custom-coherent"
        seeder.insert_rows(conn, "reconcile_runs", build_reconcile_runs(wallets))
        seeder.strategy["reconcile_runs"] = "custom-coherent"

        for name in table_names:
            if name in ("wallets", "ledger", "reconcile_runs"):
                continue
            if name in CUSTOM_BUILDERS:
                rows = CUSTOM_BUILDERS[name]()
                seeder.insert_rows(conn, name, rows)
                seeder.strategy[name] = "custom"
            else:
                rows = seeder.build_generic(name)
                seeder.insert_rows(conn, name, rows)
                seeder.strategy[name] = "generic"
        conn.commit()
    finally:
        conn.close()

    # Compact for deterministic file layout, then reopen read-only for manifest.
    vac = sqlite3.connect(args.output)
    vac.execute("VACUUM")
    vac.close()

    ro = sqlite3.connect(args.output.as_uri() + "?mode=ro", uri=True)
    ro.row_factory = sqlite3.Row
    manifest_tables: dict[str, dict] = {}
    total_rows = 0
    try:
        for name in table_names:
            table = seeder.tables[name]
            col_names = [c.name for c in table.columns]
            kinds = [c.kind for c in table.columns]
            cur = ro.execute(f'SELECT {", ".join(chr(34) + c + chr(34) for c in col_names)} '
                             f'FROM "{name}"')
            digest = RowDigest()
            count = 0
            for row in cur:
                values = []
                for c, kind in zip(col_names, kinds):
                    v = row[c]
                    if v is None:
                        values.append(None)
                    elif kind == "int":
                        values.append(int(v))
                    else:
                        values.append(str(v))
                digest.add(values, kinds)
                count += 1
            manifest_tables[name] = {
                "rows": count,
                "columns": len(col_names),
                "seed_strategy": seeder.strategy.get(name, "generic"),
                "digest_sha256": digest.finish(),
            }
            total_rows += count
        data_version = int(ro.execute("PRAGMA data_version").fetchone()[0])
        sqlite_version = ro.execute("SELECT sqlite_version()").fetchone()[0]
    finally:
        ro.close()

    manifest = {
        "label": "NON-PRODUCTION REPRESENTATIVE FIXTURE — synthetic deterministic data; "
                 "NOT a production snapshot; must not be used to claim production cutover acceptance.",
        "generator": "composition/data-import/build_representative_snapshot.py",
        "generator_seed": args.seed,
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "source_schema_inventory": "composition/data-import/inventory/sqlite_snapshot.txt",
        "source_git_commit": git_commit(),
        "sqlite_file": str(args.output),
        "sqlite_file_sha256": file_sha256(args.output),
        "sqlite_data_version": data_version,
        "sqlite_version": sqlite_version,
        "table_count": len(table_names),
        "total_rows": total_rows,
        "tables": manifest_tables,
    }
    args.manifest.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
                             encoding="utf-8")
    print(f"manifest: {len(table_names)} tables, {total_rows} rows -> {args.manifest}")
    print(f"file sha256: {manifest['sqlite_file_sha256']}")
    print(f"data_version: {data_version}, sqlite: {sqlite_version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
