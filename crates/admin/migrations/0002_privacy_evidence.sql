-- M-07：隐私请求的域侧执行证据（导出产物 / 注销清点）与一次性取件状态。
--
-- 0001 的 `g14_privacy_request` 只有"申请 / 交付"的 bookkeeping 字段：审计指出
-- 它可以被标成完成，而既没有导出产物、也没有真的删数据。0002 把域侧作业句柄、
-- 终态与产物单独落一张表：`fulfilled` 只认 `domain_state = 'done'` 且有产物，
-- 下载令牌在这里记 `claimed_at`，第二次兑换直接拒。
CREATE TABLE IF NOT EXISTS g14_privacy_evidence (
    request_id    TEXT PRIMARY KEY REFERENCES g14_privacy_request(id) ON DELETE CASCADE,
    domain_job_id TEXT NOT NULL DEFAULT '',
    domain_kind   TEXT NOT NULL DEFAULT '',
    domain_state  TEXT NOT NULL DEFAULT '',
    artifact_sha  TEXT NOT NULL DEFAULT '',
    artifact_size INTEGER NOT NULL DEFAULT 0,
    artifact      BLOB,
    fetched_at    INTEGER,
    claimed_at    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_g14_privacy_evidence_job
    ON g14_privacy_evidence(domain_job_id);

PRAGMA user_version = 2;
