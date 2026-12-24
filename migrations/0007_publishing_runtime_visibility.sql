-- #683 R2 返工：发布域运行时投影（/api/miniapps、/api/services 真实读面）。
-- 控制面命令（publishing.visibility_command）与投影同事务写入，避免读接口
-- 只看内存空目录或与下架/恢复状态脱节。
CREATE TABLE IF NOT EXISTS publishing.runtime_visibility (
    subject_kind TEXT NOT NULL,
    subject_id   TEXT NOT NULL,
    state        TEXT NOT NULL,
    note         TEXT NOT NULL DEFAULT '',
    idem         TEXT NOT NULL,
    updated_at   BIGINT NOT NULL,
    updated_by   TEXT NOT NULL,
    PRIMARY KEY (subject_kind, subject_id)
);
CREATE INDEX IF NOT EXISTS idx_publishing_runtime_visibility_state
    ON publishing.runtime_visibility(subject_kind, state);
