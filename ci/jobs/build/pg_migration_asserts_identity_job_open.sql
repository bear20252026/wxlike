-- pg_migration_asserts_identity_job_open.sql
-- 阶段 4（#545 双 DB 硬要求）：identity_job 的开放作业部分唯一索引在 PG 上必须
-- 存在且为部分唯一索引，行为与 SQLite ensure_job_open_unique 对齐——同一
-- (user_id, kind) 只允许一条 queued/running。由 scripts/pg_apply_root_migrations.sh 在
-- APPLY_ASSERTS=1 时回放（psql -v ON_ERROR_STOP=1）。

-- 1) 索引存在、唯一、且带部分谓词（indpred IS NOT NULL）。
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1
        FROM pg_indexes
        WHERE schemaname = 'public'
          AND tablename = 'identity_job'
          AND indexname = 'idx_identity_job_one_open'
    ) THEN
        RAISE EXCEPTION 'missing partial unique index idx_identity_job_one_open on identity_job';
    END IF;

    IF NOT EXISTS (
        SELECT 1
        FROM pg_index i
        JOIN pg_class c ON c.oid = i.indexrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = 'public'
          AND c.relname = 'idx_identity_job_one_open'
          AND i.indisunique
          AND i.indpred IS NOT NULL
    ) THEN
        RAISE EXCEPTION 'idx_identity_job_one_open must be a partial unique index';
    END IF;
END $$;

-- 2) 行为断言：同一 (user_id, kind) 插入第二条 queued 必须被唯一索引拒绝。
--    PL/pgSQL 异常块捕获 unique_violation 时回滚块内第一条 INSERT，无需额外清理；
--    若索引缺失，第二条 INSERT 成功后会走到末尾 RAISE EXCEPTION，使 psql 失败。
DO $$
BEGIN
    INSERT INTO identity_job(id, user_id, kind, status, requested_at)
    VALUES ('pg-assert-job-1', 'pg-assert-user', 'export', 'queued', 1);
    INSERT INTO identity_job(id, user_id, kind, status, requested_at)
    VALUES ('pg-assert-job-2', 'pg-assert-user', 'export', 'queued', 2);
    RAISE EXCEPTION 'expected duplicate open identity_job to be rejected';
EXCEPTION
    WHEN unique_violation THEN
        RAISE NOTICE 'idx_identity_job_one_open rejected duplicate open job as expected';
END $$;
