#!/usr/bin/env bash
# G00-04 S2 PostgreSQL 备份/恢复演练。
#
# 前提：DATABASE_URL 指向已执行 M010-M024 的库；PATH 里有 pg_dump / psql。
# 流程：
#   0. 在源库灌入可复现的演练 fixture（固定 ID，ON CONFLICT DO NOTHING，可重入）；
#   1. pg_dump plain SQL -> 过滤客户端版本特有的 SET -> 新库 psql 还原；
#   2. 恢复库上先做“有数据”的断言：逐表 count(*) 源 vs 恢复、关键金额汇总、
#      不可变表 UPDATE/DELETE 必须被触发器拒绝（直接 psql 探测并断言 SQLSTATE）；
#   3. 在新库重跑 M010-M024 断言（对象/约束层面，断言会写最小 fixtures 并自行清理）。
#
# 为什么不用 custom + pg_restore：plain SQL 只过滤客户端版本特有的 SET，
# 保留全部 DDL/DML，跨小版本更稳。CI 用服务容器内的 PG 19.0 pg_dump，
# 避免 runner 自带客户端版本低于服务端时被直接拒绝。
#
# 数据断言口径（不削弱既有对象断言）：
#   * 行数：fixture 覆盖 wallets / ledger / identity_user / identity_session_token /
#     media_object / media_ref / mailbox / message_submit / ledger_* / import_*；
#   * 金额：wallets.balance 汇总、legacy ledger.amount 汇总、ledger_entries
#     总额与借/贷两侧合计、wallet_balances 视图汇总，源库与恢复库必须逐标量相等；
#   * 不可变：ledger_entries / ledger_journals / ledger_closings /
#     ledger_closing_balances 的 UPDATE/DELETE 在恢复库上必须非零退出且报 P0001
#     （RAISE EXCEPTION 默认 SQLSTATE）；命令成功即判失败，不用 `|| true` 吞错。
#
# 用法：
#   DATABASE_URL=postgresql://postgres:postgres@localhost:5432/wxlike \
#   ADMIN_DATABASE_URL=postgresql://postgres:postgres@localhost:5432/postgres \
#   RESTORE_DATABASE_URL=postgresql://postgres:postgres@localhost:5432/wxlike_restore \
#   bash ci/jobs/build/pg_restore_drill.sh
#
# 可选覆盖：PSQL（psql 可执行文件）、DUMP_FILE、RESTORE_DB、PG_DUMP_CONTAINER。

set -euo pipefail

: "${DATABASE_URL:?DATABASE_URL is required}"
ADMIN_DATABASE_URL="${ADMIN_DATABASE_URL:-${DATABASE_URL%/*}/postgres}"
RESTORE_DATABASE_URL="${RESTORE_DATABASE_URL:-${DATABASE_URL%/*}/wxlike_restore}"
RESTORE_DB="${RESTORE_DB:-wxlike_restore}"
DUMP_FILE="${DUMP_FILE:-/tmp/wxlike-restore.sql}"
PSQL="${PSQL:-psql}"

echo "restore drill: seed fixtures -> pg_dump -> filter client-only SET -> psql restore -> data assertions -> same assertions"

# ---------------------------------------------------------------------------
# 0. 可复现 fixture：固定 ID + ON CONFLICT DO NOTHING，连续跑两次不重复插入。
#    金额单位为 BIGINT 最小货币单位（CNY/2，如 1050 = 10.50 元）；
#    零值由 wallets.balance=0 与 legacy ledger.amount=0 的行覆盖。
# ---------------------------------------------------------------------------
seed_drill_fixtures() {
  "$PSQL" -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -q -f - <<'SQL'
-- G05 兼容层 legacy wallets（余额列，CHECK >= 0）：120 行，含零余额与亚元金额。
INSERT INTO wallets(user_id, balance)
SELECT 'drill-w-' || lpad(g::text, 4, '0'),
       CASE WHEN g % 17 = 0 THEN 0 ELSE (g * 137 + 1050) % 99999 END
FROM generate_series(1, 120) AS g
ON CONFLICT (user_id) DO NOTHING;

-- G05 兼容层 legacy ledger（单边流水）：300 行，含 0 金额行。
INSERT INTO ledger(id, user_id, kind, amount, counterparty, ref_id, memo, created_at)
SELECT 9300000000 + g,
       'drill-w-' || lpad(((g % 120) + 1)::text, 4, '0'),
       (ARRAY['fund_in','transfer_in','transfer_out','redpacket_out','redpacket_in','redpacket_refund'])[1 + (g % 6)],
       CASE WHEN g % 17 = 0 THEN 0 ELSE 100 + (g * 73) % 50000 END,
       'drill-cp-' || (g % 13),
       'drill-ref-' || g,
       'drill fixture',
       1760000000000 + g
FROM generate_series(1, 300) AS g
ON CONFLICT (id) DO NOTHING;

-- G02 身份根表 + 访问会话：60 用户 / 120 会话。
INSERT INTO identity_user(user_id, name, pw_hash, created_at)
SELECT 'drill-u-' || lpad(g::text, 4, '0'),
       'drill_user_' || lpad(g::text, 4, '0'),
       'drill-fixture-hash',
       1760000000000 + g
FROM generate_series(1, 60) AS g
ON CONFLICT (user_id) DO NOTHING;

INSERT INTO identity_session_token(token, user_id, created_at, expires_at,
                                  device_id, device_name, ip, last_seen, audience)
SELECT 'drill-sess-' || lpad(g::text, 4, '0'),
       'drill-u-' || lpad(((g % 60) + 1)::text, 4, '0'),
       1760000000000 + g,
       1790000000000 + g,
       'dev-' || (g % 7),
       'drill-device',
       '127.0.0.1',
       1760000000000 + g,
       'user'
FROM generate_series(1, 120) AS g
ON CONFLICT (token) DO NOTHING;

-- G04 媒体对象 + 逻辑引用：40 对象 / 40 引用。
INSERT INTO media_object(object_id, owner, size, digest, mime, status, access_epoch, created_at)
SELECT 'drill-media-' || lpad(g::text, 4, '0'),
       'drill-u-' || lpad(((g % 60) + 1)::text, 4, '0'),
       1024 * (g % 50 + 1),
       'drill-digest-' || g,
       'image/png',
       'ready',
       0,
       1760000000000 + g
FROM generate_series(1, 40) AS g
ON CONFLICT (object_id) DO NOTHING;

INSERT INTO media_ref(ref_id, object_id, ref_type, ref_id_ext, owner, audience, purpose, created_at)
SELECT 'drill-ref-' || lpad(g::text, 4, '0'),
       'drill-media-' || lpad(g::text, 4, '0'),
       'conv',
       'drill-conv-' || (g % 10),
       'drill-u-' || lpad(((g % 60) + 1)::text, 4, '0'),
       'conversation',
       'attachment',
       1760000000000 + g
FROM generate_series(1, 40) AS g
ON CONFLICT (ref_id) DO NOTHING;

-- G03 消息时间线信箱 + 提交幂等账：200 信箱行 / 100 提交行。
INSERT INTO mailbox(owner_type, owner_id, seq, msg_id, sender, type_id, payload,
                    sent_at_ms, withdrawn, sender_device, body_kind, edit_version)
SELECT 'conv',
       'drill-conv-' || lpad(((g % 10) + 1)::text, 2, '0'),
       g,
       'drill-msg-' || g,
       'drill-u-' || lpad(((g % 60) + 1)::text, 4, '0'),
       'text',
       'drill payload ' || g,
       1760000000000 + g,
       0,
       'dev-1',
       'plain',
       0
FROM generate_series(1, 200) AS g
ON CONFLICT (owner_type, owner_id, seq) DO NOTHING;

INSERT INTO message_submit(sender_device, idempotency_key, conv_id, msg_id, seq,
                           payload_hash, created_at)
SELECT 'drill-dev-1',
       'drill-idem-' || g,
       'drill-conv-' || lpad(((g % 10) + 1)::text, 2, '0'),
       'drill-submit-msg-' || g,
       g,
       'drill-hash-' || g,
       1760000000000 + g
FROM generate_series(1, 100) AS g
ON CONFLICT (sender_device, idempotency_key) DO NOTHING;

-- G06 双分录账本：12 个 wallet 账户 + 1 个清算账户；40 笔 journal，每笔 2 条平衡分录。
INSERT INTO ledger_accounts(name, kind, currency, fund_class, owner_id, created_at)
SELECT 'wallet:drill-u-' || lpad(g::text, 4, '0'),
       'wallet', 'CNY', 'virtual',
       'drill-u-' || lpad(g::text, 4, '0'),
       1760000000000
FROM generate_series(1, 12) AS g
ON CONFLICT (name) DO NOTHING;

INSERT INTO ledger_accounts(name, kind, currency, fund_class, owner_id, created_at)
VALUES ('drill:clearing', 'clearing', 'CNY', 'virtual', '', 1760000000000)
ON CONFLICT (name) DO NOTHING;

INSERT INTO ledger_journals(id, business_key, kind, currency, asset, metadata,
                             entry_count, request_digest, created_at)
SELECT 'drill-j-' || lpad(g::text, 4, '0'),
       'drill-j-' || lpad(g::text, 4, '0'),
       'drill.fixture', 'CNY', 'CNY/2', '', 2,
       md5('drill-j-' || g),
       1760000000000 + g
FROM generate_series(1, 40) AS g
ON CONFLICT (id) DO NOTHING;

INSERT INTO ledger_entries(id, journal_id, seq, account, amount_minor, currency, memo, created_at)
SELECT 9400000000 + 2 * (g - 1) + 1,
       'drill-j-' || lpad(g::text, 4, '0'),
       0,
       'wallet:drill-u-' || lpad(((g % 12) + 1)::text, 4, '0'),
       1000 + (g * 137) % 90000,
       'CNY', 'drill fixture debit',
       1760000000000 + g
FROM generate_series(1, 40) AS g
ON CONFLICT (id) DO NOTHING;

INSERT INTO ledger_entries(id, journal_id, seq, account, amount_minor, currency, memo, created_at)
SELECT 9400000000 + 2 * (g - 1) + 2,
       'drill-j-' || lpad(g::text, 4, '0'),
       1,
       'drill:clearing',
       -(1000 + (g * 137) % 90000),
       'CNY', 'drill fixture credit',
       1760000000000 + g
FROM generate_series(1, 40) AS g
ON CONFLICT (id) DO NOTHING;

-- 日结快照与其逐账户余额（供不可变探测；触发器只拦 UPDATE/DELETE，不拦 INSERT）。
INSERT INTO ledger_closings(day, currency, start_ms, end_ms, debit_minor, credit_minor,
                            entry_count, locked_minor, balance_total, checksum, closed_at)
VALUES ('2026-12-04', 'CNY', 0, 1760000000000, 100000, -100000, 2, 0, 0,
        'drill-checksum', 1760000000000)
ON CONFLICT (day, currency) DO NOTHING;

INSERT INTO ledger_closing_balances(day, currency, account, balance_minor)
VALUES ('2026-12-04', 'CNY', 'drill:clearing', 0)
ON CONFLICT (day, currency, account) DO NOTHING;

-- G00 导入控制台账：1 个 run + 3 张表。
INSERT INTO import_run(run_id, source_path, source_sha256, source_data_version,
                       started_at, status, quiescent, notes)
VALUES ('drill-run-0001', 'drill.sql', 'drill-sha256', 1,
        1760000000000, 'verified', true, 'restore drill fixture')
ON CONFLICT (run_id) DO NOTHING;

INSERT INTO import_table(run_id, source_table, target_table, source_rows, loaded_rows,
                         status, started_at, finished_at)
SELECT 'drill-run-0001', t, t, 100, 100, 'verified', 1760000000000, 1760000000001
FROM unnest(ARRAY['wallets', 'ledger', 'identity_user']) AS t
ON CONFLICT (run_id, source_table) DO NOTHING;
SQL
}

seed_drill_fixtures

# ---------------------------------------------------------------------------
# 1. pg_dump（CI 可由外部 PG_DUMP_CONTAINER 走 service 容器内 19.0 客户端）
# ---------------------------------------------------------------------------
DUMP_CMD=(pg_dump)
if [[ -n "${PG_DUMP_CONTAINER:-}" ]]; then
  DUMP_CMD=(docker exec "$PG_DUMP_CONTAINER" pg_dump)
fi

"${DUMP_CMD[@]}" "$DATABASE_URL" \
  --no-owner --no-privileges --format=plain \
  | sed '/transaction_timeout/d' > "$DUMP_FILE"

echo "dump file: $DUMP_FILE ($(wc -c < "$DUMP_FILE") bytes)"

# ---------------------------------------------------------------------------
# 2. 重建恢复目标库
# ---------------------------------------------------------------------------
"$PSQL" -X "$ADMIN_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -c "DROP DATABASE IF EXISTS \"${RESTORE_DB}\" WITH (FORCE);"
"$PSQL" -X "$ADMIN_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -c "CREATE DATABASE \"${RESTORE_DB}\";"

# ---------------------------------------------------------------------------
# 3. 恢复
# ---------------------------------------------------------------------------
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q -f "$DUMP_FILE"

# ---------------------------------------------------------------------------
# 4. 数据级断言（必须在回放 M010-M024 断言之前：那些断言会写自己的 fixture）
# ---------------------------------------------------------------------------
echo "restore drill: data assertions (row counts / amounts / immutability)"

# 4a. 逐表 count(*) 源 vs 恢复库；不一致即 fail 并打印表名与两侧数字。
COMPARE_TABLES=(
  wallets
  ledger
  identity_user
  identity_session_token
  media_object
  media_ref
  mailbox
  message_submit
  ledger_accounts
  ledger_journals
  ledger_entries
  ledger_closings
  ledger_closing_balances
  import_run
  import_table
)
for table in "${COMPARE_TABLES[@]}"; do
  src_count="$("$PSQL" -X "$DATABASE_URL" -Atc "SELECT count(*) FROM ${table};")"
  dst_count="$("$PSQL" -X "$RESTORE_DATABASE_URL" -Atc "SELECT count(*) FROM ${table};")"
  if [[ "$src_count" != "$dst_count" ]]; then
    echo "FAIL row count mismatch on ${table}: source=${src_count} restored=${dst_count}" >&2
    exit 1
  fi
  echo "OK count ${table} = ${src_count}"
done

# 4b. 关键金额汇总：同一标量查询在源库与恢复库各跑一次，逐字相等。
compare_sum() {
  local label="$1" sql="$2"
  local src_sum dst_sum
  src_sum="$("$PSQL" -X "$DATABASE_URL" -Atc "$sql")"
  dst_sum="$("$PSQL" -X "$RESTORE_DATABASE_URL" -Atc "$sql")"
  if [[ "$src_sum" != "$dst_sum" ]]; then
    echo "FAIL amount sum mismatch [${label}]: source=${src_sum} restored=${dst_sum}" >&2
    exit 1
  fi
  echo "OK sum ${label} = ${src_sum}"
}

compare_sum "wallets.balance" \
  "SELECT COALESCE(sum(balance), 0) FROM wallets"
compare_sum "legacy ledger.amount" \
  "SELECT COALESCE(sum(amount), 0) FROM ledger"
compare_sum "ledger_entries.amount_minor total" \
  "SELECT COALESCE(sum(amount_minor), 0) FROM ledger_entries"
compare_sum "ledger_entries debit side (positive)" \
  "SELECT COALESCE(sum(amount_minor), 0) FROM ledger_entries WHERE amount_minor > 0"
compare_sum "ledger_entries credit side (negative)" \
  "SELECT COALESCE(sum(amount_minor), 0) FROM ledger_entries WHERE amount_minor < 0"
compare_sum "wallet_balances view balance" \
  "SELECT COALESCE(sum(balance), 0) FROM wallet_balances"

# 4c. 不可变表 UPDATE/DELETE 必须被拒绝：直接 psql 探测，命令成功即失败；
#     非零退出且输出含 SQLSTATE P0001（raise_exception）才算通过。
assert_immutable_rejected() {
  local label="$1" sql="$2"
  local out rc
  set +e
  out="$("$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 \
        -v VERBOSITY=sqlstate -Atc "$sql" 2>&1)"
  rc=$?
  set -e
  if [[ "$rc" -eq 0 ]]; then
    echo "FAIL immutable probe [${label}] succeeded (expected rejection): ${sql}" >&2
    exit 1
  fi
  if ! printf '%s\n' "$out" | grep -Eq 'P0001'; then
    echo "FAIL immutable probe [${label}] rejected but SQLSTATE P0001 missing; psql output: ${out}" >&2
    exit 1
  fi
  echo "OK immutable ${label} rejected with SQLSTATE P0001: $(printf '%s' "$out" | head -1)"
}

assert_immutable_rejected "ledger_entries UPDATE" \
  "UPDATE ledger_entries SET memo = 'drill-tamper' WHERE id = (SELECT min(id) FROM ledger_entries)"
assert_immutable_rejected "ledger_entries DELETE" \
  "DELETE FROM ledger_entries WHERE id = (SELECT min(id) FROM ledger_entries)"
assert_immutable_rejected "ledger_journals UPDATE" \
  "UPDATE ledger_journals SET kind = 'drill-tamper' WHERE id = (SELECT min(id) FROM ledger_journals)"
assert_immutable_rejected "ledger_journals DELETE" \
  "DELETE FROM ledger_journals WHERE id = (SELECT min(id) FROM ledger_journals)"
assert_immutable_rejected "ledger_closings UPDATE" \
  "UPDATE ledger_closings SET checksum = 'drill-tamper' WHERE day = '2026-12-04' AND currency = 'CNY'"
assert_immutable_rejected "ledger_closings DELETE" \
  "DELETE FROM ledger_closings WHERE day = '2026-12-04' AND currency = 'CNY'"
assert_immutable_rejected "ledger_closing_balances UPDATE" \
  "UPDATE ledger_closing_balances SET balance_minor = 1 WHERE day = '2026-12-04' AND currency = 'CNY'"
assert_immutable_rejected "ledger_closing_balances DELETE" \
  "DELETE FROM ledger_closing_balances WHERE day = '2026-12-04' AND currency = 'CNY'"

# ---------------------------------------------------------------------------
# 5. 恢复出来的库必须能过同一组 M010-M024 断言：这同时验证了
#    表、视图、函数、触发器、序列与索引都完整恢复，而不只是“行数对得上”。
# ---------------------------------------------------------------------------
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_compat.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_content.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_identity_retry.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_identity_session_meta.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_identity_session_meta_table.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_identity_session_meta_cleanup.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_g03.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_import.sql
"$PSQL" -X "$RESTORE_DATABASE_URL" -v ON_ERROR_STOP=1 -q \
  -f ci/jobs/build/pg_migration_asserts_import_compat.sql

echo "restore drill: OK"
