-- ============================================================================
-- 0029_offline_message.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G03/0004_offline_message.sql
-- ============================================================================

-- M033：离线消息队列（OfflineStore）原生 PostgreSQL 物理落点（#684 3B-3b）。
--
-- 背景：SQLite 侧 `crates/net/src/offline.rs` 的 `offline_inbox` 表实现
-- claim/ack/release 队列语义（按用户/设备隔离、lease 过期懒回收、全局预算、
-- 每用户容量裁剪、claim token 幂等边界）。服务端 PG 模式此前仍在节点本地
-- SQLite 跑 `SqliteOffline`，多实例下实例 A 写入、实例 B 领取会丢补发。
-- 本迁移把同一套语义落到共享 PG 表 `offline_message`，由
-- `crates/net/src/offline_pg.rs::PgOfflineStore` 原生 async sqlx 驱动；
-- SQLite 后端保留给客户端/测试，不在本迁移范围。
--
-- 列形状逐列对齐 SQLite `offline_inbox`（INTEGER -> BIGINT/BIGSERIAL，
-- BLOB -> BYTEA，TEXT 不变）：
--   id            BIGSERIAL PK（SQLite AUTOINCREMENT 的单调序号）
--   user_id       TEXT NOT NULL（SQLite `user`；PG 中 user 是关键字，改名 user_id）
--   device_id     TEXT NULL（NULL = any-device 行，任一台设备可领；否则仅该设备）
--   frame         BYTEA NOT NULL（离线帧字节）
--   enqueued_at   BIGINT NOT NULL（入队毫秒时间戳）
--   claimed_until BIGINT NOT NULL DEFAULT 0（0 = 未领取；否则 lease 到期毫秒）
--   claim_token   TEXT NOT NULL DEFAULT ''（本次 claim 的 ownership proof）
--
-- 并发 claim：仓储用 `UPDATE ... WHERE id IN (SELECT ... FOR UPDATE SKIP LOCKED)`
-- 原子认领，多节点/多任务并发不重复；lease 过期（claimed_until <= now）后
-- 新 claimant 拿到新 token，旧 token 的 ack/release 影响 0 行（与 SQLite 一致）。
--
-- 外键口径与 M032 一致：user_id 指向 M011 `identity_user(user_id)`
-- （PG 外键不能指向 users 兼容视图），用户删除时级联清理其离线队列。
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS 可重入；首次 + 重跑均安全。
-- 回滚：DROP TABLE offline_message（含索引与外键）；不触碰 M019/M020/M030
-- 的消息表。


CREATE TABLE IF NOT EXISTS offline_message (
    id            BIGSERIAL    PRIMARY KEY,
    user_id       TEXT         NOT NULL,
    device_id     TEXT,
    frame         BYTEA        NOT NULL,
    enqueued_at   BIGINT       NOT NULL,
    claimed_until BIGINT       NOT NULL DEFAULT 0,
    claim_token   TEXT         NOT NULL DEFAULT '',
    CONSTRAINT offline_message_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES identity_user (user_id) ON DELETE CASCADE
);

-- 对齐 SQLite idx_offline_user(user, id)：按用户取最老行 / depth 计数。
CREATE INDEX IF NOT EXISTS idx_offline_message_user_id
    ON offline_message (user_id, id);

-- 对齐 SQLite idx_offline_user_device(user, device, id)：设备隔离 claim 过滤。
CREATE INDEX IF NOT EXISTS idx_offline_message_user_device
    ON offline_message (user_id, device_id, id);

