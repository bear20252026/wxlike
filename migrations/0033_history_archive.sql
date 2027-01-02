-- ============================================================================
-- 0033_history_archive.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G03/0004_history_archive_pg.sql
-- ============================================================================

-- M037：历史归档正文 PG 原生落点（#684 Stage 3B-3a）。
--
-- 背景：server/src/history_archive.rs 与 server/src/history/ 此前直接读节点本地
-- SQLite `wxlike_core::Store`（conversations/messages 归档正文与消息查询）。PG 模式
-- 下多实例各自持有本地 SQLite，A 实例写入的归档正文在 B 实例读不到，history_archive
-- 轮询正文就绪会 503（history archive pending）。本迁移把归档正文的物理表搬到
-- PostgreSQL，由 crates/message/src/pg_history_archive.rs 的纯 async sqlx 仓储读写，
-- server 侧经后端无关的 HistoryArchivePort 按后端分派（SQLite 仍走 core::Store，
-- 零回归）。
--
-- 与现有 message PG schema 的关系（避免重复真相）：
--   * M019/M020 的 mailbox / conversation_projection 是「排序、未读、投递」真相，
--     其 payload 只镜像 Text/Notice/注册 Custom（见 wxlike_message::mirror_of），
--     丢失图片字节、quote_of、recipients、Recall 占位等归档渲染所需字段，不能单独
--     承载归档正文；故本迁移新建归档正文表，与 SQLite 侧 core::Store 的
--     conversations/messages 一一对应（同一套列语义），mailbox 仍负责时间线顺序。
--   * 表名加 history_archive_ 前缀，避免与 M014 G05/0003 的 79 张 PG 兼容表
--     （conv_owner / favorites / redpackets 等）及 M019 mailbox 同名冲突。
--
-- 列形状逐列对齐 SQLite crates/core/src/store.rs：
--   history_archive_conversations(id, title, updated_at_ms)
--   history_archive_messages(seq BIGSERIAL PK, conv_id FK, sender, kind SMALLINT,
--                             body BYTEA=bincode(MsgBody), sent_at_ms, sealed,
--                             msg_id BYTEA 可空, quote_of BYTEA, recipients JSON 文本,
--                             withdrawn BOOLEAN)
-- 幂等：CREATE TABLE/INDEX IF NOT EXISTS；部分唯一索引对齐 SQLite
-- idx_messages_msgid（NULL msg_id 的历史行不参与去重）。首次 + 重跑均安全。
-- 回滚：DROP 本文件新建的 2 张表与 2 个索引（先 DROP 子表 messages 再 DROP 父表）。
--
-- 编号说明：M033=Offline / M034=video / M035=mini / M036=catalog 已被并行切片预留
-- （本分支基线 3fab6dbb 的 registry 尚未包含），本切片续号 M037，registry next_id
-- 前移到 M038；并行切片合入时按各自编号回填，互不覆盖。


CREATE TABLE IF NOT EXISTS history_archive_conversations (
    id            TEXT PRIMARY KEY,
    title         TEXT NOT NULL DEFAULT '',
    updated_at_ms BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS history_archive_messages (
    seq          BIGSERIAL PRIMARY KEY,
    conv_id      TEXT NOT NULL
                 REFERENCES history_archive_conversations(id) ON DELETE CASCADE,
    sender       TEXT NOT NULL,
    kind         SMALLINT NOT NULL,
    body         BYTEA NOT NULL,
    sent_at_ms   BIGINT NOT NULL,
    sealed       BOOLEAN NOT NULL DEFAULT FALSE,
    msg_id       BYTEA,
    quote_of     BYTEA,
    recipients   TEXT NOT NULL DEFAULT '[]',
    withdrawn    BOOLEAN NOT NULL DEFAULT FALSE
);

-- 会话内 keyset 分页 / message_at(conv, seq)：对齐 SQLite idx_messages_conv。
CREATE INDEX IF NOT EXISTS idx_history_archive_messages_conv
    ON history_archive_messages(conv_id, seq);

-- msg_id 去重与按 id 批量取正文：部分唯一索引，NULL（旧版无 msg_id）行可共存。
CREATE UNIQUE INDEX IF NOT EXISTS idx_history_archive_messages_msgid
    ON history_archive_messages(msg_id)
    WHERE msg_id IS NOT NULL;

