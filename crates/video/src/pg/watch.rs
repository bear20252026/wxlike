//! `watch_events` 表的 async PG 仓储：播放事件写入、聚合统计、按人名册与保留期清理。
//!
//! 语义逐列对齐 `crates/video/src/stats.rs` 的 SQLite 实现：事件 append-only，
//! 聚合靠 `COUNT/SUM` 重放；客户端幂等键 `event_id` 命中部分唯一索引时回执原行。

use crate::stats::ViewerWatch;

use super::PgVideo;

/// 播放统计的 DB 侧聚合（不含依赖对象 `meta.json` 的人均完成度，那部分由
/// `VideoStore::watch_stats` 读本地片长后补齐）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchAggregate {
    pub events: u64,
    pub unique_viewers: u64,
    pub total_watched_ms: u64,
    pub first_seen_ms: Option<i64>,
    pub last_seen_ms: Option<i64>,
}

/// 写入一条播放事件的入参（字段语义见 [`PgVideo::insert_watch_event`]）。
#[derive(Debug, Clone, Copy)]
pub struct WatchEventInput<'a> {
    pub video_id: &'a str,
    pub viewer: &'a str,
    pub session_id: &'a str,
    /// 本次累计观看毫秒。
    pub watched_ms: i64,
    /// 当前播放位置毫秒。
    pub position_ms: i64,
    /// 客户端上报是否已看完。
    pub completed: bool,
    /// 客户端幂等键；`None`（老客户端/空串）时不参与幂等去重。
    pub event_id: Option<&'a str>,
    /// 事件落库时间（毫秒时间戳）。
    pub now_ms: i64,
}

impl PgVideo {
    /// 写入一条播放事件，返回事件行 id。
    ///
    /// `event_id` 为 `None`（老客户端/空串）时不参与幂等去重，直接插入；
    /// 非空时命中 `watch_events_idempotent` 部分唯一索引则 `ON CONFLICT DO NOTHING`，
    /// 再回查原行 id（并发重试也不会产生重复事件）。
    ///
    /// `completed` 由域内 bool 直绑 PG BOOLEAN；`watched_ms/position_ms` 为毫秒。
    pub async fn insert_watch_event(&self, event: WatchEventInput<'_>) -> anyhow::Result<i64> {
        let WatchEventInput {
            video_id,
            viewer,
            session_id,
            watched_ms,
            position_ms,
            completed,
            event_id,
            now_ms,
        } = event;
        let inserted: Option<i64> = sqlx::query_scalar(
            "INSERT INTO watch_events(video_id, viewer, session_id, watched_ms, position_ms, \
             completed, created_at, event_id) \
             VALUES($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (video_id, viewer, event_id) \
             WHERE event_id IS NOT NULL AND event_id <> '' DO NOTHING \
             RETURNING id",
        )
        .bind(video_id)
        .bind(viewer)
        .bind(session_id)
        .bind(watched_ms)
        .bind(position_ms)
        .bind(completed)
        .bind(now_ms)
        .bind(event_id)
        .fetch_optional(&self.pool)
        .await?;

        if let Some(id) = inserted {
            return Ok(id);
        }

        // 幂等冲突：回查并发请求刚插入的那一行，回执同一个 id（与 SQLite 版一致）。
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM watch_events \
             WHERE video_id = $1 AND viewer = $2 AND event_id = $3 LIMIT 1",
        )
        .bind(video_id)
        .bind(viewer)
        .bind(event_id)
        .fetch_optional(&self.pool)
        .await?;
        existing.ok_or_else(|| {
            anyhow::anyhow!("watch event idempotent conflict but no row found for {video_id}")
        })
    }

    /// 按客户端幂等键查原事件（回执原 session_id / 落库时间）。
    pub async fn watch_by_event_id(
        &self,
        video_id: &str,
        viewer: &str,
        event_id: &str,
    ) -> anyhow::Result<Option<(i64, String, i64)>> {
        let row = sqlx::query_as::<_, (i64, String, i64)>(
            "SELECT id, session_id, created_at FROM watch_events \
             WHERE video_id = $1 AND viewer = $2 AND event_id = $3 LIMIT 1",
        )
        .bind(video_id)
        .bind(viewer)
        .bind(event_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    /// 聚合：事件数、去重观看者、累计观看毫秒、首/末事件时间。
    pub async fn watch_stats(&self, video_id: &str) -> anyhow::Result<WatchAggregate> {
        let row = sqlx::query_as::<_, (i64, i64, i64, Option<i64>, Option<i64>)>(
            "SELECT COUNT(*), COUNT(DISTINCT viewer), COALESCE(SUM(watched_ms), 0)::BIGINT, \
                    MIN(created_at), MAX(created_at) \
             FROM watch_events WHERE video_id = $1",
        )
        .bind(video_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(WatchAggregate {
            events: row.0.max(0) as u64,
            unique_viewers: row.1.max(0) as u64,
            total_watched_ms: row.2.max(0) as u64,
            first_seen_ms: row.3,
            last_seen_ms: row.4,
        })
    }

    /// 按人拆开的观看名册（handler 侧仍需 stats token 鉴权）。
    pub async fn watch_viewers(
        &self,
        video_id: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<ViewerWatch>> {
        let limit = limit.clamp(1, 500) as i64;
        let rows = sqlx::query_as::<_, (String, i64, i64, i64, i64, Option<bool>, i64)>(
            "SELECT viewer, COUNT(*), COUNT(DISTINCT session_id), COALESCE(SUM(watched_ms), 0)::BIGINT, \
                    MAX(position_ms), BOOL_OR(completed), MAX(created_at) \
             FROM watch_events WHERE video_id = $1 \
             GROUP BY viewer \
             ORDER BY SUM(watched_ms) DESC, MAX(created_at) DESC \
             LIMIT $2",
        )
        .bind(video_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| ViewerWatch {
                viewer: r.0,
                events: r.1.max(0) as u64,
                sessions: r.2.max(0) as u64,
                watched_ms: r.3.max(0) as u64,
                max_position_ms: r.4.max(0) as u64,
                completed: r.5.unwrap_or(false),
                last_seen_ms: r.6,
            })
            .collect())
    }

    /// 每个观看者的累计观看毫秒（人均完成度计算用，不套分页上限）。
    pub async fn watch_viewer_watched_totals(
        &self,
        video_id: &str,
    ) -> anyhow::Result<Vec<(String, i64)>> {
        let rows = sqlx::query_as::<_, (String, i64)>(
            "SELECT viewer, COALESCE(SUM(watched_ms), 0)::BIGINT \
             FROM watch_events WHERE video_id = $1 GROUP BY viewer",
        )
        .bind(video_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    /// 单个视频的事件条数（入库预算/限流用）。
    pub async fn count_watch_events(&self, video_id: &str) -> anyhow::Result<i64> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM watch_events WHERE video_id = $1")
            .bind(video_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    /// 删除 `created_at < before_ms` 的历史事件，返回删除行数（保留期清理）。
    pub async fn prune_watch_events(&self, before_ms: i64) -> anyhow::Result<u64> {
        let result = sqlx::query("DELETE FROM watch_events WHERE created_at < $1")
            .bind(before_ms)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }
}
