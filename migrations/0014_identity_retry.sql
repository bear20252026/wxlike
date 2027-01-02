-- ============================================================================
-- 0014_identity_retry.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G02/0003_identity_retry.sql
-- ============================================================================

-- M015：身份域“凭据重试预算”表（identity_retry）。
--
-- 背景：`identity_challenge` 的 max_attempts 只约束单枚验证码；重发会换一行
-- 新挑战，跨重发的累计试错必须落在独立的预算桶上。SQLite 侧一直有这张表，
-- 但 M014 的 PG 兼容层漏了它，导致 `throttle::check_budget` 等函数只能在
-- SQLite 上跑。本迁移只补表与过期索引，expand-only。
--
-- 幂等：CREATE TABLE / INDEX IF NOT EXISTS；可重复执行。
-- 回滚：DROP TABLE identity_retry（会丢失尚未到期的重试计数，不影响会话）。


CREATE TABLE IF NOT EXISTS identity_retry (
    bucket      TEXT PRIMARY KEY,
    attempts    BIGINT NOT NULL,
    created_at  BIGINT NOT NULL,
    updated_at  BIGINT NOT NULL,
    expires_at  BIGINT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_identity_retry_expiry
    ON identity_retry(expires_at);

