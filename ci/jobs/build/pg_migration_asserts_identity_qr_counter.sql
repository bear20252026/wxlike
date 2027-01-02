-- pg_migration_asserts_identity_qr_counter.sql
-- M027（#545 G02 双份迁移收尾核对）：identity_qr_create_counter 扫码建票共享
-- 限流桶在 PG 上必须存在、主键/过期索引与 G02/0010 DDL 一致，且 UPSERT 原子
-- 计数语义与 Rust 侧 `qr_rate::count_and_check_with`（crates/features/identity/src/
-- qr_rate.rs）对齐：同一 (key, bucket_start) 首次插入 count=1，冲突后 DO UPDATE
-- 自增返回 2。由 scripts/pg_apply_root_migrations.sh 在 APPLY_ASSERTS=1 时回放
-- （pg-integration CI 作业以 APPLY_ASSERTS=1 调用该脚本）。
--
-- 只读 catalog 断言 + 自清理夹具行；不修改任何业务数据，可重复回放。

-- 1) 形状断言：表、复合主键、过期索引、列类型（key TEXT，其余 BIGINT）。
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1
        FROM pg_tables
        WHERE schemaname = 'public'
          AND tablename = 'identity_qr_create_counter'
    ) THEN
        RAISE EXCEPTION 'missing table identity_qr_create_counter (M027 G02/0010)';
    END IF;

    IF NOT EXISTS (
        SELECT 1
        FROM pg_constraint c
        JOIN pg_class t ON t.oid = c.conrelid
        JOIN pg_namespace n ON n.oid = t.relnamespace
        WHERE n.nspname = 'public'
          AND t.relname = 'identity_qr_create_counter'
          AND c.contype = 'p'
          AND c.conname = 'pk_identity_qr_create_counter'
    ) THEN
        RAISE EXCEPTION 'missing primary key pk_identity_qr_create_counter on identity_qr_create_counter';
    END IF;

    IF NOT EXISTS (
        SELECT 1
        FROM pg_indexes
        WHERE schemaname = 'public'
          AND tablename = 'identity_qr_create_counter'
          AND indexname = 'idx_identity_qr_counter_expiry'
    ) THEN
        RAISE EXCEPTION 'missing index idx_identity_qr_counter_expiry on identity_qr_create_counter';
    END IF;

    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_schema = 'public'
          AND table_name = 'identity_qr_create_counter'
          AND column_name = 'key' AND data_type = 'text'
    ) THEN
        RAISE EXCEPTION 'identity_qr_create_counter.key must be text';
    END IF;

    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_schema = 'public'
          AND table_name = 'identity_qr_create_counter'
          AND column_name = 'bucket_start' AND data_type = 'bigint'
    ) THEN
        RAISE EXCEPTION 'identity_qr_create_counter.bucket_start must be bigint';
    END IF;

    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_schema = 'public'
          AND table_name = 'identity_qr_create_counter'
          AND column_name = 'count' AND data_type = 'bigint'
    ) THEN
        RAISE EXCEPTION 'identity_qr_create_counter.count must be bigint';
    END IF;

    IF NOT EXISTS (
        SELECT 1 FROM information_schema.columns
        WHERE table_schema = 'public'
          AND table_name = 'identity_qr_create_counter'
          AND column_name = 'expires_at' AND data_type = 'bigint'
    ) THEN
        RAISE EXCEPTION 'identity_qr_create_counter.expires_at must be bigint';
    END IF;
END $$;

-- 2) 行为断言：同键同桶两次 UPSERT，count 1 -> 2（跨进程原子计数）。
--    固定断言键，先清场、末尾清理，保证断言可重复回放且不污染后续导入普查/恢复演练。
DO $$
DECLARE
    v_count bigint;
BEGIN
    DELETE FROM identity_qr_create_counter WHERE key = 'pg-assert-qr-counter';

    INSERT INTO identity_qr_create_counter(key, bucket_start, count, expires_at)
    VALUES ('pg-assert-qr-counter', 1700000000000, 1, 1999999999999)
    ON CONFLICT (key, bucket_start) DO UPDATE
        SET count = identity_qr_create_counter.count + 1,
            expires_at = EXCLUDED.expires_at
    RETURNING count INTO v_count;

    IF v_count <> 1 THEN
        RAISE EXCEPTION 'identity_qr_create_counter first upsert expected count=1, got %', v_count;
    END IF;

    INSERT INTO identity_qr_create_counter(key, bucket_start, count, expires_at)
    VALUES ('pg-assert-qr-counter', 1700000000000, 1, 1999999999999)
    ON CONFLICT (key, bucket_start) DO UPDATE
        SET count = identity_qr_create_counter.count + 1,
            expires_at = EXCLUDED.expires_at
    RETURNING count INTO v_count;

    IF v_count <> 2 THEN
        RAISE EXCEPTION 'identity_qr_create_counter second upsert expected count=2, got %', v_count;
    END IF;

    DELETE FROM identity_qr_create_counter WHERE key = 'pg-assert-qr-counter';
END $$;
