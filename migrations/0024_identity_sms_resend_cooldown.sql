-- ============================================================================
-- 0024_identity_sms_resend_cooldown.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G02/0011_identity_sms_resend_cooldown_pg.sql
-- ============================================================================

-- M028 — identity_sms_resend_cooldown 的 PG 对应表（短信重发冷却共享存储）
--
-- 背景：`sms_cooldown::check_and_record_with` 用
--   INSERT ... ON CONFLICT(key) DO UPDATE SET last_sent_at = excluded.last_sent_at,
--     expires_at = excluded.expires_at
--   WHERE excluded.last_sent_at - identity_sms_resend_cooldown.last_sent_at >= window
--   RETURNING key
-- 做跨进程原子判定；SQLite 侧由 `wxlike_identity::sms_cooldown::migrate` 建表。
-- 旧实现是 server 进程内 Arc<Mutex<HashMap>>，多实例各算各的；本表单键一行，
-- 60s 重发间隔在数据库层判定，不依赖进程内状态。
--
-- 列类型/主键/索引与 SQLite 逐列对齐：
--   * 主键 key：限流键（phone:<e164> 或 cid:<challenge_id>）；
--   * last_sent_at/expires_at 用 BIGINT（对应 identity 域 i64 毫秒时间戳）；
--   * expires_at 索引供 sweeper 按过期时间限量删除。
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS，可重入；不删除任何历史行。
-- 回滚：DROP TABLE IF EXISTS identity_sms_resend_cooldown;

CREATE TABLE IF NOT EXISTS identity_sms_resend_cooldown (
    key          TEXT   NOT NULL,
    last_sent_at BIGINT NOT NULL,
    expires_at   BIGINT NOT NULL,
    CONSTRAINT pk_identity_sms_resend_cooldown PRIMARY KEY (key)
);

CREATE INDEX IF NOT EXISTS idx_identity_sms_cooldown_expiry
    ON identity_sms_resend_cooldown(expires_at);
