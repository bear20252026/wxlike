-- M-08 migration 0003 的回滚：只删触发器，不动 0001/0002 的对象与数据。
DROP TRIGGER IF EXISTS g14_journal_no_delete;

PRAGMA user_version = 2;
