#!/usr/bin/env bash
# G00-04 S4 full-schema census: build an empty SQLite database from the reviewed
# schema snapshot (full SQLite catalog inventory, currently 119 tables), then
# prove every planned source table has a writable PostgreSQL target shape. The
# import plan count is derived by wximport.plan.build_plan (snapshot minus the
# engine ledger minus explicit, reason-bearing skips); the exact skipped set is
# asserted below. No row is copied here; failures name the migration that must
# be fixed before a real snapshot import is allowed.
set -euo pipefail

: "${DATABASE_URL:?DATABASE_URL is required}"
export WXLIKE_PG_URL="$DATABASE_URL"
OUT="$(mktemp /tmp/wxlike-census-XXXXXX.json)"
trap 'rm -f "$OUT"' EXIT

PYTHONPATH=composition/data-import python3 composition/data-import/census.py \
  --snapshot crates/platform/tests/schema_snapshot.txt \
  --output "$OUT"

python3 - "$OUT" <<'PY'
import json
import sys

payload = json.load(open(sys.argv[1], encoding="utf-8"))
assert payload["ok"], payload["failures"]
# A1 真实导入数：119 快照表 - 1 引擎账本(schema_migrations) - 10 既有 skip
# - 1 服务端运行期表(call_session) = 107（#683 退役旧 SQLite media 表后 120→119）。
assert payload["tables"] == 107, payload["tables"]
assert payload["verified"] == 107, payload["verified"]
assert len(payload["failures"]) == 0

# skipped 必须是精确集合（不是"非空"）：10 张既有 skip + call_session。
skipped = {s["table"]: s["reason"] for s in payload["skipped"]}
expected_skipped = {
    "wallets",
    "ledger",
    "identity_session_token",
    "local_history_cursor",
    "local_history_message",
    "local_history_retention",
    "session_unread_flag",
    "session_local_delete",
    "identity_qr_create_counter",
    "identity_sms_resend_cooldown",
    "call_session",
}
assert set(skipped) == expected_skipped, (
    "skipped set drift: extra=%r missing=%r"
    % (sorted(set(skipped) - expected_skipped), sorted(expected_skipped - set(skipped)))
)
assert all(isinstance(reason, str) and reason.strip() for reason in skipped.values()), skipped
assert skipped["call_session"], "call_session must carry a non-empty runtime-state reason"

# 结构化非导入源清单：kind + reason 可断言，不是散落字符串。
non_import = {item["table"]: item for item in payload.get("non_import_source", [])}
assert non_import["call_session"]["kind"] == "runtime_state", non_import["call_session"]
assert non_import["call_session"]["reason"].strip()

# A1：group_mentions 保留在导入计划内（历史 @ 台账不可完整重建，剔除即数据损失）。
assert "group_mentions" not in skipped, "A1 keeps group_mentions in the import plan"
assert "group_mentions" in payload["planned_tables"], "group_mentions must be planned"

print("G00-04 full-schema census: OK (107 planned/verified, 11 exact skips)")
PY
