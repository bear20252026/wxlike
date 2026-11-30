-- M-09：留痕写入失败次数跨重启累计。
-- 单行表：失败是"这个进程/这份库有没有丢掉追责链上的动作"的事实，
-- 不是按天统计的指标；进程重启不该把已经发生的缺口抹掉。
CREATE TABLE IF NOT EXISTS g14_audit_failures (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    failures   INTEGER NOT NULL DEFAULT 0,
    last_at_ms INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO g14_audit_failures (id, failures, last_at_ms) VALUES (1, 0, 0);

PRAGMA user_version = 4;
