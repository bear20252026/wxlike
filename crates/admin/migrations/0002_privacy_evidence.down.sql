-- M-07 migration 0002 的回滚：删掉隐私证据表（不动 0001 的对象与数据）。
DROP TABLE IF EXISTS g14_privacy_evidence;

PRAGMA user_version = 1;
