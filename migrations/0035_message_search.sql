-- ============================================================================
-- 0035_message_search.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G03/0005_message_search_pg.sql
-- ============================================================================

-- M039：全局消息搜索 PG 原生投影（#684 Stage 3B-3g）。
--
-- 背景：GET /api/search/messages 此前用节点本地 Tantivy `SearchIndex`（写侧
-- SearchIndexer 挂在节点本地 wxlike_core::Store 的 AppendListener）生成候选，
-- 再用节点本地 Store 做撤回/TTL/可见性裁决。PG 模式新消息归档写 M037
-- history_archive_messages（crates/message PgHistoryArchive），节点本地 Store
-- 不再持有 PG 归档真相，Tantivy 索引与真相脱节且多实例不一致。本迁移在 M037
-- 归档表上增加可重建的搜索投影列 search_text（写入时由 PgHistoryArchive::append
-- 用与 Tantivy 写侧一致的 MsgBody::preview_text() 填充），并建 pg_trgm GIN
-- 索引支撑 ILIKE 子串匹配；PG 模式搜索直接查 M037 表，跨实例共享，不依赖节点
-- 本地 Store 或本地 Tantivy。SQLite 模式仍走 Tantivy + core::Store 兼容路径，
-- 不使用本迁移（SQLite 不执行 schema/proposals PG 轨道）。
--
-- 设计要点：
--   * search_text 是 M037 归档行上的**投影列**（非第二份真相）：正文真相仍是
--     body BYTEA=bincode(MsgBody)；撤回时 withdraw 同时把 search_text 置空，且
--     查询固定带 withdrawn = FALSE，撤回行绝不命中。
--   * 子串/大小写不敏感：ILIKE + pg_trgm GIN（gin_trgm_ops）。用户输入里的
--     % / _ / \ 由应用层按 ESCAPE '\\' 转义为字面量，通配符不被当作模式元字符。
--   * 可见会话过滤在 SQL 内用 conv_id = ANY($allowed) 下推（授权集由 server
--     allowed_convs 计算），handler 仍逐候选复核 conv 归属、撤回、TTL 与正文。
--   * 幂等：CREATE EXTENSION / ADD COLUMN / CREATE INDEX 均 IF NOT EXISTS，
--     首次 + 重跑安全。pg_trgm 是官方 postgres 镜像自带 contrib 扩展（CI
--     postgres:19.0 已含）；托管 PG 通常允许创建可信扩展。
-- 回滚：DROP INDEX 与 DROP COLUMN（扩展保留无害，避免影响其它对象）。
--
-- 编号说明：M033=Offline / M034=video / M035=mini / M036=catalog / M037=history 归档 /
-- M038=discovery；本片（3B-3g 消息搜索）续号 M039，registry next_id 前移到 M040。
-- media 元数据由基线 #716 根迁移 0003_media_native.sql 覆盖，不占本 proposals 编号。


-- pg_trgm 提供 ILIKE 子串匹配的 GIN 索引操作符类。
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- 搜索投影列：append 时同步填充 preview_text；M039 之前写入的旧行为空串，
-- 可由应用层按 body 解码重建（投影可弃可重建，不影响 body 真相）。
ALTER TABLE history_archive_messages
    ADD COLUMN IF NOT EXISTS search_text TEXT NOT NULL DEFAULT '';

-- ILIKE '%needle%' 的 trigram GIN 索引（前导通配符子串检索）。
CREATE INDEX IF NOT EXISTS idx_history_archive_messages_search_trgm
    ON history_archive_messages USING gin (search_text gin_trgm_ops);

-- 可见会话 + 未撤回过滤 + 时间倒序的复合索引，支撑
-- WHERE conv_id = ANY(...) AND withdrawn = FALSE ORDER BY sent_at_ms DESC, seq DESC。
CREATE INDEX IF NOT EXISTS idx_history_archive_messages_conv_visible
    ON history_archive_messages (conv_id, withdrawn, sent_at_ms DESC, seq DESC);

