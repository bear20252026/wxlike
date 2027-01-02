-- ============================================================================
-- 0026_message_device_local.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G03/0003_message_device_local.sql
-- ============================================================================

-- M030：会话列表的设备本地语义表（手动未读基线 + 仅本机删除墓碑）。
--
-- 背景：SQLite 侧这两张表由 `crates/message/src/store/mod.rs` 的 SCHEMA_SQL 建出，
-- 写路径在 `crates/message/src/session_manage.rs`（session_mark_unread /
-- session_clear_unread_flag / session_delete_local / session_restore_local /
-- session_local_delete_get / session_list_deleted / session_purge_expired_local_deletes），
-- 读路径在 `crates/message/src/conversations.rs` 的 list_page_query 里 LEFT JOIN：
--   * session_unread_flag.manual_unread_seq —— 本机手动未读基线，不回写共享
--     read_cursor；列表未读 = max(派生未读, last_seq - 基线)，manual_unread 字段
--     由 last_seq - manual_unread_seq 饱和减法得到；
--   * session_local_delete(status, recover_until_ms) —— “仅本机删除”墓碑与 7 天
--     恢复窗口；默认列表隐藏窗口内 deleted 行，回收站（include_deleted）可见，
--     过期或 restored 行回到默认列表。
--
-- #571 方向 2 之前这两张表被 `crates/platform/src/storage.rs` 的 DEVICE_LOCAL_TABLES
-- 豁免 PG 启动守卫与 pg_schema_parity；本迁移补齐 PG 物理落点后，从该豁免清单移除，
-- PgMessageStore::conversations 直接 JOIN 读取，语义与 SQLite 逐字段等价。
--
-- 表形状逐列对齐 SQLite（INTEGER -> BIGINT，TEXT 不变），不额外加 SQLite 没有的
-- 外键 / CHECK（与 M019/M020 一致，先保列与主键/索引）：
--   session_unread_flag(user_id, conv_id, manual_unread_seq, marked_at_ms)
--   session_local_delete(user_id, conv_id, status, deleted_at_ms,
--                        recover_until_ms, restored_at_ms)
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS 可重入；首次 + 重跑均安全。
-- 回滚：DROP 本文件新建的 2 张表与 2 个索引；不触碰 M019/M020 的会话表
-- （idx_mailbox_owner_id_seq 建在 M019 的 mailbox 上，回滚仅 DROP 该索引）。
--
-- 编号说明：schema/registry/migrations.json 的登记线当前止于 M026（其
-- next_id=M027 被 crates/features/media/tests/migration_registry.rs 硬编码校验）；
-- M027/M028/M029 已是 scripts/pg_apply_migrations.sh 先行应用的 PG-only 迁移
-- （G02/0010-0012，尚未回填 registry）。本迁移沿用脚本实际编号线取 M030，
-- 待 registry 对账批次统一回填 M027-M030 并前移 next_id。


-- 手动“标记未读”是本机视图状态，不回写共享 read_cursor（避免跨设备回退）。
-- manual_unread_seq = 标记时的已读边界；未读 = max(派生未读, last_seq - 该边界)。
CREATE TABLE IF NOT EXISTS session_unread_flag (
    user_id           TEXT NOT NULL,
    conv_id           TEXT NOT NULL,
    manual_unread_seq BIGINT NOT NULL DEFAULT 0,
    marked_at_ms      BIGINT NOT NULL,
    PRIMARY KEY (user_id, conv_id)
);

-- 本地删除（只影响本机列表、消息仍在服务端信箱与本地历史库）。
-- status: 'deleted'=恢复窗口内（默认列表隐藏）；'restored'=已恢复（墓碑保留审计）。
CREATE TABLE IF NOT EXISTS session_local_delete (
    user_id          TEXT NOT NULL,
    conv_id          TEXT NOT NULL,
    status           TEXT NOT NULL DEFAULT 'deleted',
    deleted_at_ms    BIGINT NOT NULL,
    recover_until_ms BIGINT NOT NULL,
    restored_at_ms   BIGINT,
    PRIMARY KEY (user_id, conv_id)
);
-- 回收站 / 过期清理按 (status, recover_until_ms) 过滤，与 SQLite idx_sld_recover 对齐。
CREATE INDEX IF NOT EXISTS idx_sld_recover
    ON session_local_delete(status, recover_until_ms);

-- #652 MEDIUM：mailbox 的 owner_id 前导索引。stored_ack 的投递任务收口子查询为
-- `WHERE owner_type = $ot AND owner_id = $oid AND seq <= $seq`，修正后该谓词已被
-- M019 的 idx_mailbox_owner(owner_type, owner_id, seq) 覆盖；本索引额外服务仅按
-- owner_id 的元数据查找（owner_kind_of）与 owner_id+seq 范围扫描。M019 已在生产
-- 应用、本单不改 M019 文件与 pg_apply_migrations.sh，故借本文件（脚本每次幂等重跑）
-- 追加 CREATE INDEX IF NOT EXISTS；expand-only，重跑安全。
CREATE INDEX IF NOT EXISTS idx_mailbox_owner_id_seq
    ON mailbox(owner_id, seq);

