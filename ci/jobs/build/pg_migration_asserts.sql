-- G00-04 / M010 PostgreSQL 迁移冒烟断言（CI 可执行，只读）。
--
-- 执行前提：schema/proposals/G06/0001_ledger_commerce.sql 已被 psql 执行过
-- （CI 的 pg-migration 作业会连跑两次以验证可重入）。本文件不建表、不改结构，
-- 只做存在性与不可变性断言；任何一条失败都会 RAISE EXCEPTION，配合
-- `psql -v ON_ERROR_STOP=1` 让作业非零退出。
--
-- 断言口径：
--   1. ledger_* / commerce_* 关键表存在；
--   2. 四张不可变表的触发器与四个触发函数存在；
--   3. ledger_closing_balances 绑定 ledger_closings_immutable()（提案 :159-162）；
--   4. 不可变表的 UPDATE / DELETE 被触发器拒绝。行级触发器只在有行时触发，
--      所以第 0 步先插入最小 fixtures（重跑安全：全部 ON CONFLICT DO NOTHING）。

\set ON_ERROR_STOP on

-- ---------------------------------------------------------------------------
-- 0. 最小 fixtures
-- ---------------------------------------------------------------------------
INSERT INTO ledger_accounts(name, kind, currency, fund_class, created_at)
VALUES ('m010_assert_acct', 'wallet', 'CNY', 'virtual', 0)
ON CONFLICT (name) DO NOTHING;

INSERT INTO ledger_journals(id, business_key, kind, currency, request_digest, entry_count, created_at)
VALUES ('m010_assert_journal', 'm010_assert_bk', 'assert', 'CNY', 'm010_assert_digest', 2, 0)
ON CONFLICT (id) DO NOTHING;

INSERT INTO ledger_entries(journal_id, seq, account, amount_minor, currency, created_at)
VALUES ('m010_assert_journal', 1, 'm010_assert_acct', 100, 'CNY', 0)
ON CONFLICT (journal_id, seq) DO NOTHING;

INSERT INTO ledger_entries(journal_id, seq, account, amount_minor, currency, created_at)
VALUES ('m010_assert_journal', 2, 'm010_assert_acct', -100, 'CNY', 0)
ON CONFLICT (journal_id, seq) DO NOTHING;

INSERT INTO ledger_closings(day, currency, start_ms, end_ms, debit_minor, credit_minor,
                            entry_count, locked_minor, balance_total, checksum, closed_at)
VALUES ('1970-01-01', 'CNY', 0, 0, 100, -100, 2, 0, 0, 'm010_assert_checksum', 0)
ON CONFLICT (day, currency) DO NOTHING;

INSERT INTO ledger_closing_balances(day, currency, account, balance_minor)
VALUES ('1970-01-01', 'CNY', 'm010_assert_acct', 0)
ON CONFLICT (day, currency, account) DO NOTHING;

-- ---------------------------------------------------------------------------
-- 1. 关键表存在
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('ledger_accounts'), ('ledger_journals'), ('ledger_entries'),
        ('ledger_holds'), ('ledger_closings'), ('ledger_closing_balances'),
        ('commerce_meta'), ('commerce_payment_intents'), ('commerce_payment_events'),
        ('commerce_provider_callbacks'), ('commerce_cards'), ('commerce_topups'),
        ('commerce_withdrawals'), ('commerce_refunds'),
        ('commerce_reconciliation_exceptions'), ('commerce_transfers'),
        ('commerce_nonces'), ('commerce_redpackets'), ('commerce_redpacket_shares'),
        ('commerce_redpacket_claims'), ('commerce_entitlement_rules'),
        ('commerce_entitlements'), ('commerce_redemption_tokens'),
        ('commerce_redemptions'), ('commerce_orders'), ('commerce_outbox')
    ) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M010: 缺表: %', missing;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- 1b. M031 commerce 列级对齐：commerce_redpackets.cover_id 必须存在且非空默认 ''
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    col_type text;
    col_null text;
    col_default text;
BEGIN
    SELECT data_type, is_nullable, column_default
      INTO col_type, col_null, col_default
      FROM information_schema.columns
     WHERE table_schema = 'public'
       AND table_name = 'commerce_redpackets'
       AND column_name = 'cover_id';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M031: commerce_redpackets 缺列 cover_id';
    END IF;
    IF col_type <> 'text' OR col_null <> 'NO' OR col_default NOT LIKE '''''::text%' THEN
        RAISE EXCEPTION 'M031: commerce_redpackets.cover_id 形状不符: type=% null=% default=%',
            col_type, col_null, col_default;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- 2. 触发器存在（用户触发器，不含内部触发器）
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('trg_ledger_entries_immutable'),
        ('trg_ledger_entries_frozen_set'),
        ('trg_ledger_journals_immutable'),
        ('trg_ledger_closings_immutable'),
        ('trg_ledger_closing_balances_immutable')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_trigger
        WHERE tgname = wanted.name AND NOT tgisinternal
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M010: 缺触发器: %', missing;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- 3. 触发函数存在
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('ledger_entries_immutable'),
        ('ledger_entries_frozen_set'),
        ('ledger_journals_immutable'),
        ('ledger_closings_immutable')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_proc p
        JOIN pg_namespace n ON n.oid = p.pronamespace
        WHERE n.nspname = 'public' AND p.proname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M010: 缺函数: %', missing;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- 4. ledger_closing_balances 复用 ledger_closings_immutable()
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    expected oid;
    actual oid;
BEGIN
    SELECT p.oid INTO expected
    FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace
    WHERE n.nspname = 'public' AND p.proname = 'ledger_closings_immutable';

    SELECT tgfoid INTO actual
    FROM pg_trigger
    WHERE tgname = 'trg_ledger_closing_balances_immutable'
      AND tgrelid = 'public.ledger_closing_balances'::regclass
      AND NOT tgisinternal;

    IF actual IS DISTINCT FROM expected THEN
        RAISE EXCEPTION 'M010: trg_ledger_closing_balances_immutable 未绑定 ledger_closings_immutable()';
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- 5. 不可变表：UPDATE / DELETE 必须被触发器拒绝
-- ---------------------------------------------------------------------------
DO $$
BEGIN
    BEGIN
        UPDATE ledger_entries SET memo = 'm010_tamper';
        RAISE EXCEPTION 'ledger_entries UPDATE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_entries is append-only%' THEN
                RAISE EXCEPTION 'ledger_entries UPDATE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
    BEGIN
        DELETE FROM ledger_entries;
        RAISE EXCEPTION 'ledger_entries DELETE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_entries is append-only%' THEN
                RAISE EXCEPTION 'ledger_entries DELETE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
END $$;

DO $$
BEGIN
    BEGIN
        UPDATE ledger_journals SET kind = 'm010_tamper';
        RAISE EXCEPTION 'ledger_journals UPDATE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_journals is append-only%' THEN
                RAISE EXCEPTION 'ledger_journals UPDATE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
    BEGIN
        DELETE FROM ledger_journals;
        RAISE EXCEPTION 'ledger_journals DELETE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_journals is append-only%' THEN
                RAISE EXCEPTION 'ledger_journals DELETE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
END $$;

DO $$
BEGIN
    BEGIN
        UPDATE ledger_closings SET checksum = 'm010_tamper';
        RAISE EXCEPTION 'ledger_closings UPDATE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_closings is an immutable snapshot%' THEN
                RAISE EXCEPTION 'ledger_closings UPDATE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
    BEGIN
        DELETE FROM ledger_closings;
        RAISE EXCEPTION 'ledger_closings DELETE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_closings is an immutable snapshot%' THEN
                RAISE EXCEPTION 'ledger_closings DELETE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
END $$;

DO $$
BEGIN
    BEGIN
        UPDATE ledger_closing_balances SET balance_minor = 1;
        RAISE EXCEPTION 'ledger_closing_balances UPDATE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_closings is an immutable snapshot%' THEN
                RAISE EXCEPTION 'ledger_closing_balances UPDATE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
    BEGIN
        DELETE FROM ledger_closing_balances;
        RAISE EXCEPTION 'ledger_closing_balances DELETE 未被拒绝';
    EXCEPTION
        WHEN OTHERS THEN
            IF SQLERRM NOT LIKE '%ledger_closings is an immutable snapshot%' THEN
                RAISE EXCEPTION 'ledger_closing_balances DELETE 被拒绝但报错不符: %', SQLERRM;
            END IF;
    END;
END $$;

-- ---------------------------------------------------------------------------
-- M032 多设备密钥分发（#684 3B-2a）：security_device_key /
-- security_device_verify / security_rotation 三表、关键列类型、索引与外键。
-- 只读断言，不灌数据（外键指向 identity_user，避免在通用断言库造用户）。
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('security_device_key'), ('security_device_verify'), ('security_rotation')
    ) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M032: 缺表: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    col_type text;
    col_null text;
BEGIN
    -- security_device_key：device_id 主键、epoch BIGINT、时间 BIGINT 毫秒、revoked_at 可空。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'security_device_key'
       AND column_name = 'epoch';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M032: security_device_key.epoch 形状不符: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'security_device_key'
       AND column_name = 'revoked_at';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'YES' THEN
        RAISE EXCEPTION 'M032: security_device_key.revoked_at 必须是可空 BIGINT: type=% null=%', col_type, col_null;
    END IF;

    -- security_rotation：seq 为 BIGSERIAL（bigint 自增），epoch/at 为 NOT NULL BIGINT。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'security_rotation'
       AND column_name = 'seq';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M032: security_rotation.seq 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'security_rotation'
       AND column_name = 'at';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M032: security_rotation.at 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('idx_sdk_user'), ('idx_sdv_peer_device'),
        ('idx_sr_device_at'), ('idx_sr_user_at')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND indexname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M032: 缺索引: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    -- 外键必须指向 M011 identity_user(user_id)（不能指向 users 兼容视图）。
    SELECT string_agg(wanted.conname, ', ' ORDER BY wanted.conname) INTO missing
    FROM (VALUES
        ('security_device_key_user_id_fkey'),
        ('security_device_verify_user_id_fkey'),
        ('security_device_verify_peer_user_fkey'),
        ('security_rotation_user_id_fkey')
    ) AS wanted(conname)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_constraint c
        JOIN pg_namespace n ON n.oid = c.connamespace
        WHERE n.nspname = 'public' AND c.conname = wanted.conname
          AND c.contype = 'f'
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M032: 缺外键: %', missing;
    END IF;
END $$;

-- security_device_verify 复合主键 (user_id, peer_device)。
DO $$
DECLARE
    pk_cols text;
BEGIN
    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.security_device_verify'::regclass
       AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'user_id,peer_device' THEN
        RAISE EXCEPTION 'M032: security_device_verify 主键应为 (user_id,peer_device)，实际: %', pk_cols;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- M033 离线消息队列（#684 3B-3b）：offline_message 表、关键列形状、索引与外键。
-- 只读断言，不灌数据（外键指向 identity_user，避免在通用断言库造用户）。
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES ('offline_message')) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M033: 缺表: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    col_type text;
    col_null text;
    col_default text;
BEGIN
    -- id：BIGSERIAL 主键（bigint NOT NULL）。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'offline_message'
       AND column_name = 'id';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M033: offline_message.id 形状不符: type=% null=%', col_type, col_null;
    END IF;

    -- user_id：TEXT NOT NULL（外键列）。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'offline_message'
       AND column_name = 'user_id';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M033: offline_message.user_id 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;

    -- device_id：可空 TEXT（NULL = any-device）。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'offline_message'
       AND column_name = 'device_id';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'YES' THEN
        RAISE EXCEPTION 'M033: offline_message.device_id 必须是可空 TEXT: type=% null=%', col_type, col_null;
    END IF;

    -- frame：BYTEA NOT NULL。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'offline_message'
       AND column_name = 'frame';
    IF NOT FOUND OR col_type <> 'bytea' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M033: offline_message.frame 必须是 NOT NULL BYTEA: type=% null=%', col_type, col_null;
    END IF;

    -- claimed_until：BIGINT NOT NULL DEFAULT 0（lease 到期毫秒，0=未领取）。
    SELECT data_type, is_nullable, column_default INTO col_type, col_null, col_default
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'offline_message'
       AND column_name = 'claimed_until';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' OR col_default NOT LIKE '0%' THEN
        RAISE EXCEPTION 'M033: offline_message.claimed_until 形状不符: type=% null=% default=%',
            col_type, col_null, col_default;
    END IF;

    -- claim_token：TEXT NOT NULL 且带默认值（DEFAULT ''；渲染文本随 PG 版本可能带 ::text，
    -- 故只断言默认表达式存在，不钉死字面渲染）。
    SELECT data_type, is_nullable, column_default INTO col_type, col_null, col_default
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'offline_message'
       AND column_name = 'claim_token';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' OR col_default IS NULL THEN
        RAISE EXCEPTION 'M033: offline_message.claim_token 形状不符: type=% null=% default=%',
            col_type, col_null, col_default;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('idx_offline_message_user_id'),
        ('idx_offline_message_user_device')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND indexname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M033: 缺索引: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    fk_ref regclass;
    fk_delete text;
BEGIN
    -- 外键必须指向 M011 identity_user(user_id)（不能指向 users 兼容视图），
    -- 且 ON DELETE CASCADE（用户删除级联清理离线队列）。confrelid 是被引用表。
    SELECT c.confrelid, c.confdeltype
      INTO fk_ref, fk_delete
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public'
       AND c.conname = 'offline_message_user_id_fkey'
       AND c.contype = 'f';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M033: 缺外键 offline_message_user_id_fkey';
    END IF;
    IF fk_ref <> 'public.identity_user'::regclass OR fk_delete <> 'c' THEN
        RAISE EXCEPTION 'M033: offline_message_user_id_fkey 应指向 identity_user 且 ON DELETE CASCADE，实际 ref=% delete=%',
            fk_ref, fk_delete;
    END IF;
END $$;

DO $$
DECLARE
    pk_cols text;
BEGIN
    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.offline_message'::regclass
       AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'id' THEN
        RAISE EXCEPTION 'M033: offline_message 主键应为 id，实际: %', pk_cols;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- M034 视频域节点本地 video.db PG 原生落点（#684 3B-3c）：watch_events /
-- video_jobs / video_owners 三表、关键列类型、索引、主键与幂等部分唯一索引。
-- 只读断言，不灌数据（三表无外键，对象二进制不迁）。
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('watch_events'), ('video_jobs'), ('video_owners')
    ) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M034: 缺表: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    col_type text;
    col_null text;
BEGIN
    -- watch_events：时间/进度 BIGINT 毫秒，completed 为 NOT NULL BOOLEAN，event_id 可空。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'watch_events' AND column_name = 'watched_ms';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M034: watch_events.watched_ms 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'watch_events' AND column_name = 'completed';
    IF NOT FOUND OR col_type <> 'boolean' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M034: watch_events.completed 必须是 NOT NULL BOOLEAN: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'watch_events' AND column_name = 'event_id';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'YES' THEN
        RAISE EXCEPTION 'M034: watch_events.event_id 必须是可空 TEXT: type=% null=%', col_type, col_null;
    END IF;

    -- video_jobs：job_id/state 文本，source_size BIGINT，attempts INTEGER，回调时间 BIGINT。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'video_jobs' AND column_name = 'source_size';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M034: video_jobs.source_size 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'video_jobs' AND column_name = 'attempts';
    IF NOT FOUND OR col_type <> 'integer' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M034: video_jobs.attempts 必须是 NOT NULL INTEGER: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'video_jobs' AND column_name = 'callback_next_retry_at';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M034: video_jobs.callback_next_retry_at 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;

    -- video_owners：复合归属表，size BIGINT NOT NULL。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'video_owners' AND column_name = 'size';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M034: video_owners.size 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('watch_events_video'), ('watch_events_idempotent'),
        ('video_jobs_ready'), ('video_jobs_cb_ready'), ('video_jobs_owner'),
        ('video_owners_owner')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND indexname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M034: 缺索引: %', missing;
    END IF;
END $$;

-- 主键：watch_events.id（BIGSERIAL）、video_jobs.job_id、video_owners(video_id,owner)。
DO $$
DECLARE
    pk_cols text;
BEGIN
    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.watch_events'::regclass AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'id' THEN
        RAISE EXCEPTION 'M034: watch_events 主键应为 id，实际: %', pk_cols;
    END IF;

    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.video_jobs'::regclass AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'job_id' THEN
        RAISE EXCEPTION 'M034: video_jobs 主键应为 job_id，实际: %', pk_cols;
    END IF;

    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.video_owners'::regclass AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'video_id,owner' THEN
        RAISE EXCEPTION 'M034: video_owners 主键应为 (video_id,owner)，实际: %', pk_cols;
    END IF;
END $$;

-- watch_events_idempotent 必须是唯一部分索引，谓词限定非空 event_id（与 SQLite 版一致）。
DO $$
DECLARE
    is_unique boolean;
    pred text;
BEGIN
    SELECT i.indisunique, pg_get_expr(i.indpred, i.indrelid)
      INTO is_unique, pred
      FROM pg_index i
      JOIN pg_class c ON c.oid = i.indexrelid
     WHERE c.relname = 'watch_events_idempotent';
    IF NOT FOUND OR NOT is_unique THEN
        RAISE EXCEPTION 'M034: watch_events_idempotent 必须是唯一索引';
    END IF;
    IF upper(pred) NOT LIKE '%EVENT_ID IS NOT NULL%'
       OR upper(pred) NOT LIKE '%EVENT_ID <>%' THEN
        RAISE EXCEPTION 'M034: watch_events_idempotent 谓词必须限定非空 event_id，实际: %', pred;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- M035 小程序控制面（#684 3B-3d）：mini_apps / mini_grants / mini_installs
-- 三表、关键列形状、复合主键、索引与外键。只读断言，不灌数据。
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES ('mini_apps'), ('mini_grants'), ('mini_installs')) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M035: 缺表: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    col_type text;
    col_null text;
    col_default text;
BEGIN
    -- mini_apps.app_id：TEXT NOT NULL（主键）。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_apps' AND column_name = 'app_id';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M035: mini_apps.app_id 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;

    -- mini_apps.name：TEXT NOT NULL。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_apps' AND column_name = 'name';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M035: mini_apps.name 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;

    -- mini_apps.origins / releases：JSON 文本列，NOT NULL DEFAULT '[]'。
    SELECT data_type, is_nullable, column_default INTO col_type, col_null, col_default
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_apps' AND column_name = 'origins';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' OR col_default IS NULL THEN
        RAISE EXCEPTION 'M035: mini_apps.origins 形状不符: type=% null=% default=%', col_type, col_null, col_default;
    END IF;
    SELECT data_type, is_nullable, column_default INTO col_type, col_null, col_default
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_apps' AND column_name = 'releases';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' OR col_default IS NULL THEN
        RAISE EXCEPTION 'M035: mini_apps.releases 形状不符: type=% null=% default=%', col_type, col_null, col_default;
    END IF;

    -- mini_grants.user_id / app_id：TEXT NOT NULL（复合主键 + 外键列）。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_grants' AND column_name = 'user_id';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M035: mini_grants.user_id 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_grants' AND column_name = 'app_id';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M035: mini_grants.app_id 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;

    -- mini_grants.granted_at：BIGINT NOT NULL；expires_at：可空 BIGINT（NULL=永久）。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_grants' AND column_name = 'granted_at';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M035: mini_grants.granted_at 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_grants' AND column_name = 'expires_at';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'YES' THEN
        RAISE EXCEPTION 'M035: mini_grants.expires_at 必须是可空 BIGINT: type=% null=%', col_type, col_null;
    END IF;

    -- mini_installs.version：TEXT NOT NULL；installed_at：BIGINT NOT NULL。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_installs' AND column_name = 'version';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M035: mini_installs.version 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'mini_installs' AND column_name = 'installed_at';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M035: mini_installs.installed_at 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('idx_mini_grants_user_expires'),
        ('idx_mini_grants_app_id'),
        ('idx_mini_installs_app_id')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND indexname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M035: 缺索引: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    pk_cols text;
BEGIN
    -- mini_apps 主键为 app_id。
    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.mini_apps'::regclass AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'app_id' THEN
        RAISE EXCEPTION 'M035: mini_apps 主键应为 app_id，实际: %', pk_cols;
    END IF;

    -- mini_grants 复合主键 (user_id,app_id)。
    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.mini_grants'::regclass AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'user_id,app_id' THEN
        RAISE EXCEPTION 'M035: mini_grants 主键应为 (user_id,app_id)，实际: %', pk_cols;
    END IF;

    -- mini_installs 复合主键 (user_id,app_id)。
    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.mini_installs'::regclass AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'user_id,app_id' THEN
        RAISE EXCEPTION 'M035: mini_installs 主键应为 (user_id,app_id)，实际: %', pk_cols;
    END IF;
END $$;

DO $$
DECLARE
    fk_ref regclass;
    fk_delete text;
BEGIN
    -- mini_grants.user_id → identity_user(user_id) ON DELETE CASCADE。
    SELECT c.confrelid, c.confdeltype INTO fk_ref, fk_delete
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public' AND c.conname = 'mini_grants_user_id_fkey' AND c.contype = 'f';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M035: 缺外键 mini_grants_user_id_fkey';
    END IF;
    IF fk_ref <> 'public.identity_user'::regclass OR fk_delete <> 'c' THEN
        RAISE EXCEPTION 'M035: mini_grants_user_id_fkey 应指向 identity_user 且 ON DELETE CASCADE，实际 ref=% delete=%', fk_ref, fk_delete;
    END IF;

    -- mini_grants.app_id → mini_apps(app_id) ON DELETE CASCADE。
    SELECT c.confrelid, c.confdeltype INTO fk_ref, fk_delete
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public' AND c.conname = 'mini_grants_app_id_fkey' AND c.contype = 'f';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M035: 缺外键 mini_grants_app_id_fkey';
    END IF;
    IF fk_ref <> 'public.mini_apps'::regclass OR fk_delete <> 'c' THEN
        RAISE EXCEPTION 'M035: mini_grants_app_id_fkey 应指向 mini_apps 且 ON DELETE CASCADE，实际 ref=% delete=%', fk_ref, fk_delete;
    END IF;

    -- mini_installs.user_id → identity_user(user_id) ON DELETE CASCADE。
    SELECT c.confrelid, c.confdeltype INTO fk_ref, fk_delete
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public' AND c.conname = 'mini_installs_user_id_fkey' AND c.contype = 'f';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M035: 缺外键 mini_installs_user_id_fkey';
    END IF;
    IF fk_ref <> 'public.identity_user'::regclass OR fk_delete <> 'c' THEN
        RAISE EXCEPTION 'M035: mini_installs_user_id_fkey 应指向 identity_user 且 ON DELETE CASCADE，实际 ref=% delete=%', fk_ref, fk_delete;
    END IF;

    -- mini_installs.app_id → mini_apps(app_id) ON DELETE CASCADE。
    SELECT c.confrelid, c.confdeltype INTO fk_ref, fk_delete
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public' AND c.conname = 'mini_installs_app_id_fkey' AND c.contype = 'f';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M035: 缺外键 mini_installs_app_id_fkey';
    END IF;
    IF fk_ref <> 'public.mini_apps'::regclass OR fk_delete <> 'c' THEN
        RAISE EXCEPTION 'M035: mini_installs_app_id_fkey 应指向 mini_apps 且 ON DELETE CASCADE，实际 ref=% delete=%', fk_ref, fk_delete;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- M036 服务目录订单/报价/幂等（#684 3B-3e）：catalog_quotes / catalog_orders /
-- catalog_idem_records 三表、关键列形状、主键、索引、外键与状态 CHECK。
-- 只读断言，不灌数据（外键指向 identity_user，避免在通用断言库造用户）。
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES ('catalog_quotes'), ('catalog_orders'), ('catalog_idem_records')) AS wanted(name)
    WHERE to_regclass('public.' || wanted.name) IS NULL;
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M036: 缺表: %', missing;
    END IF;
END $$;

-- catalog_idem_records 主键必须是 idem_key（reserve_idem 并发唯一赢的数据库兜底）。
DO $$
DECLARE
    pk_cols text;
BEGIN
    SELECT string_agg(a.attname, ',' ORDER BY k.ord) INTO pk_cols
      FROM pg_constraint c
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = k.attnum
     WHERE c.conrelid = 'public.catalog_idem_records'::regclass
       AND c.contype = 'p';
    IF pk_cols IS DISTINCT FROM 'idem_key' THEN
        RAISE EXCEPTION 'M036: catalog_idem_records 主键应为 idem_key，实际: %', pk_cols;
    END IF;
END $$;

-- catalog_orders 状态机必要列：state NOT NULL TEXT、updated_at_ms/events NOT NULL。
DO $$
DECLARE
    col_type text;
    col_null text;
    col_default text;
BEGIN
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'catalog_orders'
       AND column_name = 'state';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M036: catalog_orders.state 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'catalog_orders'
       AND column_name = 'updated_at_ms';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M036: catalog_orders.updated_at_ms 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable, column_default INTO col_type, col_null, col_default
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'catalog_orders'
       AND column_name = 'events';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' OR col_default IS NULL THEN
        RAISE EXCEPTION 'M036: catalog_orders.events 必须是 NOT NULL TEXT 且带默认值: type=% null=% default=%',
            col_type, col_null, col_default;
    END IF;
END $$;

-- catalog_quotes 报价必要列。
DO $$
DECLARE
    col_type text;
    col_null text;
BEGIN
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'catalog_quotes'
       AND column_name = 'quote_id';
    IF NOT FOUND OR col_type <> 'text' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M036: catalog_quotes.quote_id 必须是 NOT NULL TEXT: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'catalog_quotes'
       AND column_name = 'expires_at_ms';
    IF NOT FOUND OR col_type <> 'bigint' OR col_null <> 'NO' THEN
        RAISE EXCEPTION 'M036: catalog_quotes.expires_at_ms 必须是 NOT NULL BIGINT: type=% null=%', col_type, col_null;
    END IF;
END $$;

-- 关键索引存在。
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('idx_catalog_quotes_actor_expiry'),
        ('idx_catalog_quotes_expiry'),
        ('idx_catalog_orders_actor_updated'),
        ('idx_catalog_orders_actor_quote'),
        ('idx_catalog_orders_quote'),
        ('idx_catalog_idem_done_order')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND indexname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M036: 缺索引: %', missing;
    END IF;
END $$;

-- actor 外键必须指向 M011 identity_user(user_id) 且 ON DELETE CASCADE。
DO $$
DECLARE
    fk_ref regclass;
    fk_delete text;
BEGIN
    SELECT c.confrelid, c.confdeltype INTO fk_ref, fk_delete
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public' AND c.conname = 'catalog_quotes_actor_fkey' AND c.contype = 'f';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M036: 缺外键 catalog_quotes_actor_fkey';
    END IF;
    IF fk_ref <> 'public.identity_user'::regclass OR fk_delete <> 'c' THEN
        RAISE EXCEPTION 'M036: catalog_quotes_actor_fkey 应指向 identity_user 且 ON DELETE CASCADE，实际 ref=% delete=%',
            fk_ref, fk_delete;
    END IF;

    SELECT c.confrelid, c.confdeltype INTO fk_ref, fk_delete
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public' AND c.conname = 'catalog_orders_actor_fkey' AND c.contype = 'f';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M036: 缺外键 catalog_orders_actor_fkey';
    END IF;
    IF fk_ref <> 'public.identity_user'::regclass OR fk_delete <> 'c' THEN
        RAISE EXCEPTION 'M036: catalog_orders_actor_fkey 应指向 identity_user 且 ON DELETE CASCADE，实际 ref=% delete=%',
            fk_ref, fk_delete;
    END IF;
END $$;

-- catalog_orders.state CHECK 约束存在且覆盖十个状态。
DO $$
DECLARE
    check_def text;
BEGIN
    SELECT pg_get_constraintdef(c.oid) INTO check_def
      FROM pg_constraint c
      JOIN pg_namespace n ON n.oid = c.connamespace
     WHERE n.nspname = 'public' AND c.conname = 'catalog_orders_state_check' AND c.contype = 'c';
    IF NOT FOUND THEN
        RAISE EXCEPTION 'M036: 缺 CHECK 约束 catalog_orders_state_check';
    END IF;
    IF check_def NOT LIKE '%pending_reconciliation%' OR check_def NOT LIKE '%fulfilling%' THEN
        RAISE EXCEPTION 'M036: catalog_orders_state_check 状态集合不完整: %', check_def;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- M037 历史归档正文 PG 原生落点（#684 Stage 3B-3a）
-- history_archive_conversations / history_archive_messages：列语义对齐
-- crates/core/src/store.rs 的 conversations/messages；FK 指向归档会话表，
-- msg_id 部分唯一索引去重，(conv_id, seq) 支撑 keyset 分页。
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('history_archive_conversations'), ('history_archive_messages')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_tables
        WHERE schemaname = 'public' AND tablename = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M037: 缺表: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    col_type text;
    col_null text;
BEGIN
    -- history_archive_messages 关键列形状（类型/可空）。
    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'history_archive_messages'
       AND column_name = 'seq';
    IF col_type IS DISTINCT FROM 'bigint' OR col_null IS DISTINCT FROM 'NO' THEN
        RAISE EXCEPTION 'M037: history_archive_messages.seq 应为 NOT NULL bigint: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'history_archive_messages'
       AND column_name = 'body';
    IF col_type IS DISTINCT FROM 'bytea' OR col_null IS DISTINCT FROM 'NO' THEN
        RAISE EXCEPTION 'M037: history_archive_messages.body 应为 NOT NULL bytea: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'history_archive_messages'
       AND column_name = 'withdrawn';
    IF col_type IS DISTINCT FROM 'boolean' OR col_null IS DISTINCT FROM 'NO' THEN
        RAISE EXCEPTION 'M037: history_archive_messages.withdrawn 应为 NOT NULL boolean: type=% null=%', col_type, col_null;
    END IF;

    SELECT data_type, is_nullable INTO col_type, col_null
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'history_archive_conversations'
       AND column_name = 'updated_at_ms';
    IF col_type IS DISTINCT FROM 'bigint' OR col_null IS DISTINCT FROM 'NO' THEN
        RAISE EXCEPTION 'M037: history_archive_conversations.updated_at_ms 应为 NOT NULL bigint: type=% null=%', col_type, col_null;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('idx_history_archive_messages_conv'),
        ('idx_history_archive_messages_msgid')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND indexname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M037: 缺索引: %', missing;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    -- 外键必须指向 history_archive_conversations(id)（归档会话父表）。
    SELECT string_agg(wanted.conname, ', ' ORDER BY wanted.conname) INTO missing
    FROM (VALUES
        ('history_archive_messages_conv_id_fkey')
    ) AS wanted(conname)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_constraint c
        JOIN pg_namespace n ON n.oid = c.connamespace
        WHERE n.nspname = 'public' AND c.conname = wanted.conname
          AND c.contype = 'f'
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M037: 缺外键: %', missing;
    END IF;
END $$;

-- msg_id 部分唯一索引：WHERE msg_id IS NOT NULL（NULL 旧行可共存）。
DO $$
DECLARE
    idxdef text;
BEGIN
    SELECT indexdef INTO idxdef
      FROM pg_indexes
     WHERE schemaname = 'public' AND indexname = 'idx_history_archive_messages_msgid';
    IF idxdef IS NULL OR idxdef NOT ILIKE '%UNIQUE%' OR idxdef NOT ILIKE '%WHERE%msg_id%IS NOT NULL%' THEN
        RAISE EXCEPTION 'M037: idx_history_archive_messages_msgid 应为 msg_id 部分唯一索引，实际: %', idxdef;
    END IF;
END $$;

-- M038 discovery 持久事实（#684 3B-3f）：四张表必须存在且主键/外键符合迁移。
DO $$
DECLARE
    pk_cols text;
    fk_count integer;
BEGIN
    IF to_regclass('public.discovery_opt_in') IS NULL THEN
        RAISE EXCEPTION 'M038: 缺少 public.discovery_opt_in 表';
    END IF;
    IF to_regclass('public.discovery_blocklist') IS NULL THEN
        RAISE EXCEPTION 'M038: 缺少 public.discovery_blocklist 表';
    END IF;
    IF to_regclass('public.discovery_geo_reports') IS NULL THEN
        RAISE EXCEPTION 'M038: 缺少 public.discovery_geo_reports 表';
    END IF;
    IF to_regclass('public.discovery_contact_cards') IS NULL THEN
        RAISE EXCEPTION 'M038: 缺少 public.discovery_contact_cards 表';
    END IF;

    SELECT string_agg(a.attname, ',' ORDER BY k.ord)
      INTO pk_cols
      FROM pg_constraint c
      JOIN pg_class t ON t.oid = c.conrelid
      CROSS JOIN LATERAL unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum
     WHERE c.contype = 'p' AND t.relname = 'discovery_blocklist';
    IF pk_cols IS DISTINCT FROM 'actor,target' THEN
        RAISE EXCEPTION 'M038: discovery_blocklist 主键应为 (actor,target)，实际: %', pk_cols;
    END IF;

    SELECT count(*) INTO fk_count
      FROM pg_constraint c
      JOIN pg_class t ON t.oid = c.conrelid
     WHERE c.contype = 'f' AND t.relname IN
           ('discovery_opt_in','discovery_blocklist','discovery_contact_cards');
    -- opt_in 1 + blocklist 2 + contact_cards 1 = 4 个指向 identity_user 的外键。
    IF fk_count < 4 THEN
        RAISE EXCEPTION 'M038: discovery 事实表应至少有 4 个 identity_user 外键，实际: %', fk_count;
    END IF;

    IF NOT EXISTS (SELECT 1 FROM pg_indexes WHERE schemaname='public' AND indexname='idx_discovery_geo_reports_target') THEN
        RAISE EXCEPTION 'M038: 缺少 idx_discovery_geo_reports_target 索引';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_indexes WHERE schemaname='public' AND indexname='idx_discovery_contact_cards_user') THEN
        RAISE EXCEPTION 'M038: 缺少 idx_discovery_contact_cards_user 索引';
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- M039 全局消息搜索 PG 原生投影（#684 Stage 3B-3g）
-- history_archive_messages.search_text 投影列 + pg_trgm GIN + 可见会话复合索引。
-- 搜索真相仍是 M037 body 归档行；search_text 仅为可重建投影，撤回行 withdrawn=FALSE
-- 过滤，不依赖节点本地 Tantivy/Store。
-- ---------------------------------------------------------------------------
DO $$
DECLARE
    col_type text;
    col_null text;
    col_default text;
BEGIN
    SELECT data_type, is_nullable, column_default INTO col_type, col_null, col_default
      FROM information_schema.columns
     WHERE table_schema = 'public' AND table_name = 'history_archive_messages'
       AND column_name = 'search_text';
    IF col_type IS DISTINCT FROM 'text' OR col_null IS DISTINCT FROM 'NO' THEN
        RAISE EXCEPTION 'M039: history_archive_messages.search_text 应为 NOT NULL text: type=% null=%', col_type, col_null;
    END IF;
    IF col_default IS NULL OR col_default NOT ILIKE '%''%''%' THEN
        RAISE EXCEPTION 'M039: search_text 应有 DEFAULT ''''（空串投影），实际: %', col_default;
    END IF;
END $$;

DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('idx_history_archive_messages_search_trgm'),
        ('idx_history_archive_messages_conv_visible')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_indexes
        WHERE schemaname = 'public' AND indexname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M039: 缺搜索索引: %', missing;
    END IF;
END $$;

-- trigram GIN 索引必须基于 search_text 且使用 gin_trgm_ops（支撑 ILIKE 子串）。
DO $$
DECLARE
    idxdef text;
BEGIN
    SELECT indexdef INTO idxdef
      FROM pg_indexes
     WHERE schemaname = 'public' AND indexname = 'idx_history_archive_messages_search_trgm';
    IF idxdef IS NULL
       OR idxdef NOT ILIKE '%search_text%'
       OR idxdef NOT ILIKE '%gin%'
       OR idxdef NOT ILIKE '%gin_trgm_ops%' THEN
        RAISE EXCEPTION 'M039: idx_history_archive_messages_search_trgm 应为 search_text 上的 GIN(gin_trgm_ops)，实际: %', idxdef;
    END IF;
END $$;

-- pg_trgm 扩展必须可用（ILIKE 子串索引依赖）。
DO $$
DECLARE
    ext text;
BEGIN
    SELECT extname INTO ext FROM pg_extension WHERE extname = 'pg_trgm';
    IF ext IS NULL THEN
        RAISE EXCEPTION 'M039: 缺扩展 pg_trgm（search_text ILIKE GIN 索引依赖）';
    END IF;
END $$;

-- M040：hub delivery_outbox 必须落 PG（表 + pending 索引），PG 组合根注入
-- PgDeliveryOutbox 后 ensure/pending/mark/prune 均走该表。
DO $$
DECLARE
    missing text;
BEGIN
    SELECT string_agg(wanted.name, ', ' ORDER BY wanted.name) INTO missing
    FROM (VALUES
        ('hub_delivery_outbox'),
        ('idx_hub_delivery_pending')
    ) AS wanted(name)
    WHERE NOT EXISTS (
        SELECT 1 FROM pg_class c
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = 'public' AND c.relname = wanted.name
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'M040: 缺 hub delivery_outbox 表/索引: %', missing;
    END IF;
END $$;
