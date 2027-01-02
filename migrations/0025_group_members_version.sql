-- ============================================================================
-- 0025_group_members_version.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G02/0012_group_members_version_pg.sql
-- ============================================================================

-- M029 — 群成员名单跨节点缓存版本（#636 P2）。
--
-- 背景：Platform 进程内 `group_cache` 只在本节点成员变更时 invalidate；多节点
-- 共享同一 PG 库时，A 节点加人/踢人不会清掉 B 节点的进程内缓存。给 `groups`
-- 增加单调 `members_version`，`group_members` 行的 INSERT/DELETE 由触发器在
-- 同一事务内原子自增；平台 `cached_members` 读时比对该版本，落后即回库重载，
-- 跨节点失效由 DB 版本校验完成，不靠短 TTL 假装一致。
--
-- 与 SQLite 迁移 `migrate_group_members_version` 对齐（SQLite 直接挂两个
-- AFTER 触发器；PG 用同一个 plpgsql 函数挂 INSERT/DELETE 两个触发器）。
-- expand-only、ADD COLUMN IF NOT EXISTS / CREATE OR REPLACE / DROP TRIGGER
-- IF EXISTS，首次 + 重跑均幂等。
-- 回滚：DROP TRIGGER + DROP FUNCTION；列保留无害（需要时 ALTER TABLE DROP COLUMN）。


ALTER TABLE groups ADD COLUMN IF NOT EXISTS members_version BIGINT NOT NULL DEFAULT 0;

CREATE OR REPLACE FUNCTION trg_group_members_bump_version()
RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        UPDATE groups SET members_version = members_version + 1
         WHERE id = NEW.group_id;
        RETURN NEW;
    ELSIF TG_OP = 'DELETE' THEN
        UPDATE groups SET members_version = members_version + 1
         WHERE id = OLD.group_id;
        RETURN OLD;
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS trg_group_members_ai ON group_members;
CREATE TRIGGER trg_group_members_ai
AFTER INSERT ON group_members
FOR EACH ROW
EXECUTE FUNCTION trg_group_members_bump_version();

DROP TRIGGER IF EXISTS trg_group_members_ad ON group_members;
CREATE TRIGGER trg_group_members_ad
AFTER DELETE ON group_members
FOR EACH ROW
EXECUTE FUNCTION trg_group_members_bump_version();

