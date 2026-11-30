-- M-09 migration 0004 的回滚：删掉失败计数表（不动 0001-0003 的对象与数据）。
DROP TABLE IF EXISTS g14_audit_failures;

PRAGMA user_version = 3;
