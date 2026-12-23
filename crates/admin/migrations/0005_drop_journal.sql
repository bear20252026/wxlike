-- #683 Stage 3A：停掉 admin 自带的第 3 套账本（g14_journal）。
-- 人工补账统一走 wxlike-ledger 公开账本；旧表只保留在历史迁移里，这里删除。
DROP TRIGGER IF EXISTS g14_journal_no_delete;
DROP TRIGGER IF EXISTS g14_journal_no_update;
DROP TABLE IF EXISTS g14_journal;

PRAGMA user_version = 5;
