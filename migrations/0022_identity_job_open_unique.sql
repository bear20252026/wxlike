-- ============================================================================
-- 0022_identity_job_open_unique.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G02/0009_identity_job_open_unique.sql
-- ============================================================================

-- M026 — identity_job 每个 user/kind 只允许一条开放作业（M-47）
--
-- 背景：`request_export` / `request_delete` 先 `find_open_with` 再 INSERT，
-- 两个并发请求可以都看不到对方的行，最后产生两条 queued 作业；同一个账号
-- 会被重复打包，注销作业也可能重复清理。应用层已经用
-- `ON CONFLICT DO NOTHING` 回头取赢家，但数据库约束才是最终裁决。
--
-- 旧库可能已有重复开放行：先把同一 `(user_id, kind)` 中较老的行标成 failed
-- （保留 requested_at 作为 finished_at 的近似值，不丢时间线），再建部分唯一
-- 索引。索引只约束 queued/running，历史 done/failed/cancelled 行可以保留多条。
--
-- expand-only、先收敛后建索引，可重入；不删除任何历史行。
-- 回滚：DROP INDEX idx_identity_job_one_open。重复行已经失败化，回滚不会复活
-- 它们；旧代码仍可继续排队（但会重新暴露 M-47 的重复风险）。


UPDATE identity_job AS j
SET status = 'failed',
    error = 'superseded open job',
    finished_at = COALESCE(j.finished_at, j.requested_at)
WHERE j.status IN ('queued', 'running')
  AND EXISTS (
      SELECT 1
      FROM identity_job newer
      WHERE newer.user_id = j.user_id
        AND newer.kind = j.kind
        AND newer.status IN ('queued', 'running')
        AND (
            (j.status = 'queued' AND newer.status = 'running')
            OR (
                newer.status = j.status
                AND (newer.requested_at > j.requested_at
                     OR (newer.requested_at = j.requested_at AND newer.id > j.id))
            )
        )
  );

CREATE UNIQUE INDEX IF NOT EXISTS idx_identity_job_one_open
    ON identity_job(user_id, kind)
    WHERE status IN ('queued', 'running');

