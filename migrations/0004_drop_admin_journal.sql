-- #683 Stage 3A：停掉 admin 自带的第 3 套账本（admin.g14_journal）。
-- 人工补账统一走 wxlike-ledger 公开账本；已存在的 admin schema 也一并清理。
DROP TRIGGER IF EXISTS g14_journal_no_mutate ON admin.g14_journal;
DROP TABLE IF EXISTS admin.g14_journal;
DROP FUNCTION IF EXISTS admin.g14_journal_immutable();
