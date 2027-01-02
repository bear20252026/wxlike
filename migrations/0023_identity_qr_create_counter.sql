-- ============================================================================
-- 0023_identity_qr_create_counter.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G02/0010_identity_qr_create_counter_pg.sql
-- ============================================================================

-- M027 — identity_qr_create_counter 的 PG 对应表（扫码建票共享限流桶）
--
-- 背景：`qr_rate::count_and_check_with` 用
--   INSERT ... ON CONFLICT(key, bucket_start) DO UPDATE SET count = count + 1,
--   expires_at = excluded.expires_at RETURNING count
-- 做跨进程原子计数；SQLite 侧由 `wxlike_identity::qr_rate::migrate` 建表。
-- 阶段 4（#560）曾把该表归入 `DEVICE_LOCAL_TABLES` 豁免 PG 启动守卫与
-- pg_schema_parity，未补 PG DDL；阶段 5（#545 线 B）identity_mount 的 QR HTTP
-- 链路改走后端无关执行器（`Db::with_identity_exec` → identity `SqlExec`）后，
-- PG 下建票先写该计数桶，故在此补齐 PG 表，列类型/主键/索引与 SQLite 逐列对齐：
--   * 复合主键 (key, bucket_start)：同一限流键同一对齐桶一行；
--   * count/expires_at 用 BIGINT（对应 identity 域 i64 毫秒时间戳与计数）；
--   * expires_at 索引供 sweeper 按过期时间限量删除。
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS，可重入；不删除任何历史行。
-- 回滚：DROP TABLE IF EXISTS identity_qr_create_counter;

CREATE TABLE IF NOT EXISTS identity_qr_create_counter (
    key          TEXT   NOT NULL,
    bucket_start BIGINT NOT NULL,
    count        BIGINT NOT NULL DEFAULT 0,
    expires_at   BIGINT NOT NULL,
    CONSTRAINT pk_identity_qr_create_counter PRIMARY KEY (key, bucket_start)
);

CREATE INDEX IF NOT EXISTS idx_identity_qr_counter_expiry
    ON identity_qr_create_counter(expires_at);
