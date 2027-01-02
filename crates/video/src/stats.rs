//! E1 之三：播放统计——"谁看了多久"。
//!
//! 形状照搬 `crates/ledger`：事件 append-only，聚合靠重放，不做原地累加列。
//! 为什么这样：观看上报是**增量**（心跳 delta），任何"读—改—写"的计数字段在
//! 多实例部署下都会丢更新；事件表 + `SUM` 天然幂等，重复上报只是多几行，不会
//! 把一个数加两遍再加一遍。
//!
//! 隐私边界（合同 §1.4 内部测试模式）：聚合数（多少人在看、看了多久）任何调用方
//! 可读；**按人拆开**的名单必须配 `WXLIKE_VIDEO_STATS_TOKEN` 并带匹配的
//! `x-wxlike-video-stats-token` 才给——没配就 503 明确拒绝，绝不返回空名单
//! 假装"没人看"。
//!
//! `viewer` 是**客户端自报**的标识：本服务的点播面不鉴权（`server/src/lib.rs`
//! 直接把 `/api/video/*` 挂在公开路由上，Zone E 不许改装配），所以这里能算出
//! "谁看了多久"，但不能当作可信的身份。要把 viewer 绑到 user_id，得由命令面
//! （`crates/cmd`）加一条带鉴权的入口，已写进 PR 交集成方。

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use wxlike_api::{ApiError, ApiJson, ApiResult};
use wxlike_sqlstore::{params, Connection, OptionalExtension};

use crate::{timing::constant_time_eq, VideoState, VideoStore};

/// 单条上报允许的观看时长上限（12 小时）。
///
/// 上限不是为了"防攻击"，是把客户端算错的数量级（把秒当毫秒、把整部剧集的总时长
/// 算进一条心跳）挡在门外——一条 40 小时的"观看"会把平均完成度压成 0，而 0 比
/// 报错更难查。
pub const MAX_WATCHED_MS: u64 = 12 * 60 * 60 * 1000;
/// `viewer` / `session_id` 的长度上限。
pub const MAX_WATCH_ID_CHARS: usize = 128;
/// 名单一页最多多少人。
pub const MAX_VIEWER_PAGE: u32 = 500;
/// 名单默认页大小。
pub const DEFAULT_VIEWER_PAGE: u32 = 50;
/// 名单鉴权所需的环境变量与请求头。
pub const STATS_TOKEN_ENV: &str = "WXLIKE_VIDEO_STATS_TOKEN";
/// 名单鉴权请求头。
pub const STATS_TOKEN_HEADER: &str = "x-wxlike-video-stats-token";
/// 客户端幂等键的长度上限。
pub const MAX_EVENT_ID_CHARS: usize = 64;
/// 单个 viewer 的上报速率：突发 30 条，之后每秒补 5 条。
///
/// 值是照"播放器 4 秒一条心跳 + 暂停/拖动时的补发"定的：正常客户端永远碰不到，
/// 而一个脚本化的上报循环会在几十条内被挡住。
pub const WATCH_BURST: f64 = 30.0;
pub const WATCH_REFILL_PER_SEC: f64 = 5.0;
/// 单个视频的全局上报速率（所有 viewer 合计）：突发 600 条，之后每秒 200 条。
///
/// 匿名端点不能只按 viewer 限流——viewer 是客户端自报的，换一个字符串就是新桶。
pub const WATCH_VIDEO_BURST: f64 = 600.0;
pub const WATCH_VIDEO_REFILL_PER_SEC: f64 = 200.0;
/// 单个视频允许保留的事件条数上限（跨重启从库里数）。
pub const WATCH_MAX_EVENTS_PER_VIDEO: u64 = 200_000;
/// 事件保留天数：`watch_events` 是明细，聚合要看的是最近的行为。
pub const WATCH_RETENTION_DAYS: i64 = 90;
/// 限流表最多记多少个 key（超过就整体清空：宁可短时放宽，也不让表无限长）。
const WATCH_LIMITER_MAX_KEYS: usize = 20_000;
/// 两次清理之间的最小间隔。
const PRUNE_INTERVAL_MS: i64 = 3_600_000;
/// 一天的毫秒数（保留期换算用）。
const DAY_MS: i64 = 86_400_000;

/// 一次观看上报（客户端心跳，或暂停/关闭时补发最后一段）。
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct WatchEvent {
    /// 观看者标识，客户端自报（见模块头最后一段）。
    pub viewer: String,
    /// 一次播放会话（同一个人打开两次 = 两个会话）。留空则服务端补一个。
    #[serde(default)]
    pub session_id: String,
    /// 本次**新增**的观看时长。必须为正：0 时长的"我还活着"不该进统计。
    pub watched_ms: u64,
    /// 播放器当前进度（用来回答"看到了第几分钟"）。
    #[serde(default)]
    pub position_ms: u64,
    /// 客户端自报看完。服务端不猜（进度到末尾 ≠ 看完）。
    #[serde(default)]
    pub completed: bool,
    /// 客户端生成的幂等键（可选）：同一个键重复上报只算一条。
    /// 老客户端不传也不会受影响——不传就没有去重，与本字段出现之前一致。
    #[serde(default)]
    pub event_id: String,
}

/// 一条聚合结果。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WatchStats {
    pub video_id: String,
    /// 上报条数（一次会话通常有多条心跳）。
    pub events: u64,
    pub unique_viewers: u64,
    pub total_watched_ms: u64,
    /// 人均观看时长 = `total_watched_ms / unique_viewers`（没人看时是 0）。
    pub avg_watched_ms_per_viewer: u64,
    /// 平均完成度：每人累计时长 ÷ 片长（封顶 1.0）再取人均。
    /// 片长未知时是 `None`——不是 `Some(0.0)`，"不知道"和"没人看完"是两件事。
    pub avg_completion: Option<f64>,
    pub first_seen_ms: Option<i64>,
    pub last_seen_ms: Option<i64>,
}

/// 按人拆开的一行。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ViewerWatch {
    pub viewer: String,
    pub events: u64,
    pub sessions: u64,
    pub watched_ms: u64,
    /// 这个人到达过的最远进度。
    pub max_position_ms: u64,
    pub completed: bool,
    pub last_seen_ms: i64,
}

/// 上报被接受后回执给客户端的内容（后续心跳要沿用同一个 `session_id`）。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WatchEventRecord {
    pub event_id: i64,
    pub viewer: String,
    pub session_id: String,
    pub recorded_at_ms: i64,
}

/// 记录失败的三种原因，handler 一一对到 404 / 422 / 500。
///
/// 分开是必须的：把"库坏了"和"参数不对"都回 422，运维会去查客户端而实际上
/// 该查磁盘。
#[derive(Debug)]
pub enum WatchError {
    /// 参数非法（长度、范围、空值）
    Invalid(String),
    /// 这个 video_id 没有对应对象
    UnknownVideo,
    /// 存储层出错
    Store(anyhow::Error),
    /// 上报太频繁（按 viewer 或按视频的令牌桶空了）
    RateLimited(String),
    /// 这个视频的事件条数到了上限
    Quota(String),
}

impl std::fmt::Display for WatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(msg) => write!(f, "invalid watch report: {msg}"),
            Self::UnknownVideo => write!(f, "no such video"),
            Self::Store(err) => write!(f, "watch store: {err:#}"),
            Self::RateLimited(msg) | Self::Quota(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for WatchError {}

impl From<wxlike_sqlstore::Error> for WatchError {
    fn from(err: wxlike_sqlstore::Error) -> Self {
        Self::Store(err.into())
    }
}

/// 校验观看事件的两个自由字段；返回去空白后的 viewer 与最终 session_id。
fn watch_fields(event: &WatchEvent) -> Result<(String, String, String), WatchError> {
    let viewer = event.viewer.trim();
    if viewer.is_empty() {
        return Err(WatchError::Invalid("viewer must not be empty".into()));
    }
    if viewer.chars().count() > MAX_WATCH_ID_CHARS {
        return Err(WatchError::Invalid(format!(
            "viewer longer than {MAX_WATCH_ID_CHARS} chars"
        )));
    }
    if event.watched_ms == 0 || event.watched_ms > MAX_WATCHED_MS {
        return Err(WatchError::Invalid(format!(
            "watched_ms must be 1..={MAX_WATCHED_MS}"
        )));
    }
    let raw_session = event.session_id.trim();
    if raw_session.chars().count() > MAX_WATCH_ID_CHARS {
        return Err(WatchError::Invalid(format!(
            "session_id longer than {MAX_WATCH_ID_CHARS} chars"
        )));
    }
    let session_id = if raw_session.is_empty() {
        format!("s-{}", random_hex(8))
    } else {
        raw_session.to_string()
    };
    let event_id = validate_event_id(event)?;
    Ok((viewer.to_string(), session_id, event_id))
}

fn validate_event_id(event: &WatchEvent) -> Result<String, WatchError> {
    let event_id = event.event_id.trim();
    if event_id.chars().count() > MAX_EVENT_ID_CHARS {
        return Err(WatchError::Invalid(format!(
            "event_id longer than {MAX_EVENT_ID_CHARS} chars"
        )));
    }
    if event_id.chars().any(|c| c.is_control()) {
        return Err(WatchError::Invalid("event_id contains controls".into()));
    }
    Ok(event_id.to_string())
}

/// 匿名上报端点的准入：按 viewer 与按视频两道令牌桶，外加每视频事件上限。
///
/// 为什么两道：viewer 是客户端自报的，只按 viewer 限流，换个字符串就能绕过；
/// 只按视频限流，一个正常的爆款会把所有人的心跳一起挡掉。两道都过才收。
///
/// 状态在内存里，进程重启即清零——这层挡的是"脚本化刷量"，不是计费，
/// 所以不追求跨实例一致；真正的账在 `watch_events` 的条数上限与保留期上。
pub struct WatchLimiter {
    viewers: Mutex<HashMap<String, Bucket>>,
    videos: Mutex<HashMap<String, Bucket>>,
    /// 每个视频已记的条数（首见时从库里数一次，之后只增不减）。
    counts: Mutex<HashMap<String, u64>>,
    last_prune_ms: AtomicI64,
    max_events_per_video: u64,
    retention_days: i64,
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn new(burst: f64) -> Self {
        Self {
            tokens: burst,
            at: Instant::now(),
        }
    }

    /// 取一个令牌；不够就返回 false（不等待——匿名端点不该让请求排队）。
    fn take(&mut self, burst: f64, per_sec: f64) -> bool {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        self.tokens = (self.tokens + elapsed * per_sec).min(burst);
        self.at = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

fn take_from(
    map: &Mutex<HashMap<String, Bucket>>,
    key: &str,
    burst: f64,
    per_sec: f64,
    what: &str,
    max_keys: usize,
) -> Result<(), WatchError> {
    let mut guard = map.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= max_keys && !guard.contains_key(key) {
        // 有界淘汰：只移除一个最久未活动的桶（LRU 近似），绝不清空整张表。
        // 旧实现 `guard.clear()` 会把所有合法观看者/视频的限流计数一起抹掉，
        // 攻击者灌爆 20k 个 key 即可让全员限流窗口失效（HIGH：限流绕过）。
        if let Some(victim) = guard
            .iter()
            .min_by_key(|(_, bucket)| bucket.at)
            .map(|(victim, _)| victim.clone())
        {
            guard.remove(&victim);
        }
    }
    let bucket = guard
        .entry(key.to_string())
        .or_insert_with(|| Bucket::new(burst));
    if bucket.take(burst, per_sec) {
        Ok(())
    } else {
        Err(WatchError::RateLimited(format!(
            "{what} 上报过于频繁，请稍后再试"
        )))
    }
}

impl Default for WatchLimiter {
    fn default() -> Self {
        Self::new(WATCH_MAX_EVENTS_PER_VIDEO, WATCH_RETENTION_DAYS)
    }
}

impl WatchLimiter {
    pub fn new(max_events_per_video: u64, retention_days: i64) -> Self {
        Self {
            viewers: Mutex::new(HashMap::new()),
            videos: Mutex::new(HashMap::new()),
            counts: Mutex::new(HashMap::new()),
            last_prune_ms: AtomicI64::new(0),
            max_events_per_video,
            retention_days,
        }
    }

    fn check_viewer(&self, viewer: &str) -> Result<(), WatchError> {
        take_from(
            &self.viewers,
            viewer,
            WATCH_BURST,
            WATCH_REFILL_PER_SEC,
            "该观看者",
            WATCH_LIMITER_MAX_KEYS,
        )
    }

    fn check_video(&self, video_id: &str) -> Result<(), WatchError> {
        take_from(
            &self.videos,
            video_id,
            WATCH_VIDEO_BURST,
            WATCH_VIDEO_REFILL_PER_SEC,
            "该视频",
            WATCH_LIMITER_MAX_KEYS,
        )
    }

    /// 计入一条事件前先查上限。`seed` 只在该视频第一次出现时调用一次。
    /// 生产路径直接用 [`Self::note_event_count`]（库外先数清条数再喂内存限流器）；
    /// 本闭包播种变体只保留给限流单元测试。
    #[cfg(test)]
    fn note_event(
        &self,
        video_id: &str,
        seed: impl FnOnce() -> Result<u64, WatchError>,
    ) -> Result<(), WatchError> {
        let mut guard = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let count = match guard.get(video_id) {
            Some(n) => *n,
            None => {
                let n = seed()?;
                guard.insert(video_id.to_string(), n);
                n
            }
        };
        if count >= self.max_events_per_video {
            return Err(WatchError::Quota(format!(
                "该视频的观看事件已达上限（{} 条）",
                self.max_events_per_video
            )));
        }
        guard.insert(video_id.to_string(), count + 1);
        Ok(())
    }

    /// PG 后端的预算播种：进程内首次见到某视频时，用 PG 里的真实事件数
    /// 作为初始计数，再做上限校验并 +1（与 [`Self::note_event`] 同一套上限语义）。
    ///
    /// 内存计数只是限流近似，重启后从 PG 重新播种；PG 侧另有 `watch_events`
    /// 部分唯一索引兜幂等，二者不冲突。
    pub(crate) fn note_event_count(&self, video_id: &str, current: u64) -> Result<(), WatchError> {
        let mut guard = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let count = match guard.get(video_id) {
            Some(existing) => *existing,
            None => {
                guard.insert(video_id.to_string(), current);
                current
            }
        };
        if count >= self.max_events_per_video {
            return Err(WatchError::Quota(format!(
                "该视频的观看事件已达上限（{} 条）",
                self.max_events_per_video
            )));
        }
        guard.insert(video_id.to_string(), count + 1);
        Ok(())
    }

    /// PG 后端保留期清理的节流窗口：到点返回应清理到的时间戳，未到点返回 `None`。
    /// 与 SQLite 路径的 `maybe_prune` 共用 `last_prune_ms` 节奏，避免每个事件都扫表。
    pub(crate) fn prune_cutoff_if_due(&self, now_ms: i64) -> Option<i64> {
        let last = self.last_prune_ms.load(Ordering::Relaxed);
        if last != 0 && now_ms.saturating_sub(last) < PRUNE_INTERVAL_MS {
            return None;
        }
        self.last_prune_ms.store(now_ms, Ordering::Relaxed);
        Some(now_ms.saturating_sub(self.retention_days.saturating_mul(DAY_MS)))
    }

    /// 每小时最多清一次过期事件。
    async fn maybe_prune(&self, conn: &Connection) {
        let now = wxlike_core::types::now_ms() as i64;
        let last = self.last_prune_ms.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < PRUNE_INTERVAL_MS {
            return;
        }
        self.last_prune_ms.store(now, Ordering::Relaxed);
        let cutoff = now.saturating_sub(self.retention_days.saturating_mul(DAY_MS));
        match conn
            .execute(
                "DELETE FROM watch_events WHERE created_at < ?1",
                params![cutoff],
            )
            .await
        {
            Ok(0) => {}
            Ok(n) => tracing::info!(deleted = n, "清理过期观看事件"),
            Err(err) => tracing::warn!(error = %err, "清理过期观看事件失败"),
        }
    }
}

/// 冲突时只取 id；拿不到就交给调用方报 500，不要在这里猜。
async fn watch_id_of(c: &Connection, video_id: &str, viewer: &str, event_id: &str) -> Option<i64> {
    c.query_row(
        "SELECT id FROM watch_events
         WHERE video_id = ?1 AND viewer = ?2 AND event_id = ?3
         LIMIT 1",
        params![video_id, viewer, event_id],
        |row| row.get(0),
    )
    .await
    .ok()
}

impl VideoStore {
    /// 记一条观看事件。
    ///
    /// 顺序是刻意的：先认幂等键，再限流，最后才落库。客户端重试被去重时
    /// **不消耗**限流令牌，否则网络抖动会把正常用户挡在门外。
    /// PG 后端走原生 async 仓储；SQLite 走统一 async SQL 端口。
    pub async fn record_watch(
        &self,
        video_id: &str,
        event: &WatchEvent,
    ) -> Result<WatchEventRecord, WatchError> {
        let (viewer, session_id, event_id) = watch_fields(event)?;
        if !self.contains(video_id) {
            return Err(WatchError::UnknownVideo);
        }
        if let Some(pg) = self.pg() {
            return self
                .record_watch_pg(video_id, event, pg, viewer, session_id, event_id)
                .await;
        }
        if !event_id.is_empty() {
            if let Some(existing) = self
                .watch_by_event_id_sqlite(video_id, &viewer, &event_id)
                .await?
            {
                return Ok(existing);
            }
        }
        self.watch_limiter().check_viewer(&viewer)?;
        self.watch_limiter().check_video(video_id)?;
        let now = wxlike_core::types::now_ms() as i64;
        let event_id = self
            .insert_watch_sqlite(video_id, &viewer, &session_id, &event_id, event, now)
            .await?;
        Ok(WatchEventRecord {
            event_id,
            viewer,
            session_id,
            recorded_at_ms: now,
        })
    }

    /// 幂等键命中时把**原来那条**原样回执，客户端看到的是同一个 event_id。
    async fn watch_by_event_id_sqlite(
        &self,
        video_id: &str,
        viewer: &str,
        event_id: &str,
    ) -> Result<Option<WatchEventRecord>, WatchError> {
        let db = self.db().await.map_err(WatchError::Store)?;
        let conn = db.conn();
        let row = conn
            .query_row(
                "SELECT id, session_id, created_at FROM watch_events
                 WHERE video_id = ?1 AND viewer = ?2 AND event_id = ?3
                 LIMIT 1",
                params![video_id, viewer, event_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .await
            .optional()?;
        Ok(
            row.map(|(event_id, session_id, recorded_at_ms)| WatchEventRecord {
                event_id,
                viewer: viewer.to_string(),
                session_id,
                recorded_at_ms,
            }),
        )
    }

    /// 一次完成 INSERT + last_insert_rowid：分两次的话，中间别人插过一行，
    /// 回执里的 event_id 就不是自己那条了。
    async fn insert_watch_sqlite(
        &self,
        video_id: &str,
        viewer: &str,
        session_id: &str,
        event_id: &str,
        event: &WatchEvent,
        now: i64,
    ) -> Result<i64, WatchError> {
        let db = self.db().await.map_err(WatchError::Store)?;
        let conn = db.conn();
        // 上限检查：先在库外数清"已有多少条"，再喂给内存限流器（不持库连接跨 await）。
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM watch_events WHERE video_id = ?1",
                params![video_id],
                |row| row.get(0),
            )
            .await?;
        self.watch_limiter()
            .note_event_count(video_id, n.max(0) as u64)?;
        self.watch_limiter().maybe_prune(&conn).await;
        let stored = conn
            .execute(
                "INSERT INTO watch_events(video_id, viewer, session_id, watched_ms,
                                          position_ms, completed, created_at, event_id)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    video_id,
                    viewer,
                    session_id,
                    event.watched_ms as i64,
                    event.position_ms as i64,
                    i64::from(event.completed),
                    now,
                    if event_id.is_empty() {
                        None
                    } else {
                        Some(event_id)
                    }
                ],
            )
            .await;
        match stored {
            Ok(1) => Ok(conn.last_insert_rowid().await),
            Ok(n) => Err(WatchError::Store(anyhow::anyhow!(
                "watch insert affected {n} rows"
            ))),
            // 幂等键撞上了唯一索引：说明并发的另一条请求刚插进去，
            // 回执用那一行，不报 500。
            Err(err) if err.is_unique_violation() && !event_id.is_empty() => {
                let existing = watch_id_of(&conn, video_id, viewer, event_id).await;
                existing.ok_or_else(|| {
                    WatchError::Store(anyhow::anyhow!("watch event_id conflict but no row found"))
                })
            }
            Err(err) => Err(WatchError::Store(err.into())),
        }
    }

    /// 聚合：多少事件、多少人、看了多久、平均完成度。
    pub async fn watch_stats(&self, video_id: &str) -> anyhow::Result<WatchStats> {
        let Some(pg) = self.pg() else {
            return self.watch_stats_sqlite(video_id).await;
        };
        let agg = pg.watch_stats(video_id).await?;
        let avg_completion = self.avg_completion_pg(pg, video_id).await?;
        let avg_watched_ms_per_viewer = agg
            .total_watched_ms
            .checked_div(agg.unique_viewers)
            .unwrap_or(0);
        Ok(WatchStats {
            video_id: video_id.to_string(),
            events: agg.events,
            unique_viewers: agg.unique_viewers,
            total_watched_ms: agg.total_watched_ms,
            avg_watched_ms_per_viewer,
            avg_completion,
            first_seen_ms: agg.first_seen_ms,
            last_seen_ms: agg.last_seen_ms,
        })
    }

    async fn watch_stats_sqlite(&self, video_id: &str) -> anyhow::Result<WatchStats> {
        let db = self.db().await?;
        let conn = db.conn();
        let (events, unique_viewers, total_watched_ms, first_seen_ms, last_seen_ms) = conn
            .query_row(
                "SELECT COUNT(*), COUNT(DISTINCT viewer), COALESCE(SUM(watched_ms), 0),
                        MIN(created_at), MAX(created_at)
                 FROM watch_events WHERE video_id = ?1",
                params![video_id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u64,
                        r.get::<_, i64>(1)? as u64,
                        r.get::<_, i64>(2)? as u64,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                    ))
                },
            )
            .await?;
        // 没人看时是 0，不是除零：`checked_div` 把这件事写成一行
        let avg_watched_ms_per_viewer = total_watched_ms.checked_div(unique_viewers).unwrap_or(0);
        Ok(WatchStats {
            video_id: video_id.to_string(),
            events,
            unique_viewers,
            total_watched_ms,
            avg_watched_ms_per_viewer,
            avg_completion: self.avg_completion_sqlite(&conn, video_id).await?,
            first_seen_ms,
            last_seen_ms,
        })
    }

    /// 按人拆开的名册（handler 侧还要过 stats token 这道门）。
    pub async fn watch_viewers(
        &self,
        video_id: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<ViewerWatch>> {
        let limit = limit.clamp(1, MAX_VIEWER_PAGE);
        let Some(pg) = self.pg() else {
            return self.watch_viewers_sqlite(video_id, limit).await;
        };
        pg.watch_viewers(video_id, limit).await
    }

    async fn watch_viewers_sqlite(
        &self,
        video_id: &str,
        limit: u32,
    ) -> anyhow::Result<Vec<ViewerWatch>> {
        let db = self.db().await?;
        let conn = db.conn();
        let mut stmt = conn.prepare(
            "SELECT viewer, COUNT(*), COUNT(DISTINCT session_id), SUM(watched_ms),
                    MAX(position_ms), MAX(completed), MAX(created_at)
             FROM watch_events WHERE video_id = ?1
             GROUP BY viewer
             ORDER BY SUM(watched_ms) DESC, MAX(created_at) DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![video_id, limit as i64], |r| {
                Ok(ViewerWatch {
                    viewer: r.get(0)?,
                    events: r.get::<_, i64>(1)? as u64,
                    sessions: r.get::<_, i64>(2)? as u64,
                    watched_ms: r.get::<_, i64>(3)? as u64,
                    max_position_ms: r.get::<_, i64>(4)? as u64,
                    completed: r.get::<_, i64>(5)? != 0,
                    last_seen_ms: r.get(6)?,
                })
            })
            .await?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 人均完成度：先算每人看了整片的几成（封顶 1.0），再取平均。
    ///
    /// 片长来自 `meta.json`。读不到时返回 `None` 而不是 0.0，并分两种情况记日志：
    /// 对象已经不在（被清理）是 `debug`，对象在但 `meta.json` 读不出来是 `warn`——
    /// 后者说明存储坏了，必须看得见。
    async fn avg_completion_sqlite(
        &self,
        conn: &Connection,
        video_id: &str,
    ) -> anyhow::Result<Option<f64>> {
        let duration_ms = match self.meta(video_id) {
            Ok(meta) => u64::from(meta.duration_ms),
            Err(err) => {
                if self.contains(video_id) {
                    tracing::warn!(video_id, error = %err, "对象在但 meta.json 读不出来：完成度记为未知");
                } else {
                    tracing::debug!(video_id, error = %err, "对象已不存在：完成度记为未知");
                }
                return Ok(None);
            }
        };
        if duration_ms == 0 {
            return Ok(None);
        }
        let mut stmt = conn.prepare(
            "SELECT SUM(watched_ms) FROM watch_events WHERE video_id = ?1 GROUP BY viewer",
        )?;
        let rows = stmt
            .query_map(params![video_id], |r| r.get::<_, i64>(0))
            .await?;
        let per_viewer: Vec<i64> = rows.collect::<Result<Vec<_>, _>>()?;
        if per_viewer.is_empty() {
            return Ok(Some(0.0));
        }
        let sum: f64 = per_viewer
            .iter()
            .map(|w| ((*w as f64) / duration_ms as f64).min(1.0))
            .sum();
        Ok(Some(sum / per_viewer.len() as f64))
    }

    /// PG 版观看写入：与 SQLite 路径共用纯校验、对象存在性、幂等、内存限流与
    /// 保留期清理节奏；差异只在持久化与预算 seed 的数据来源。
    async fn record_watch_pg(
        &self,
        video_id: &str,
        event: &WatchEvent,
        pg: &crate::PgVideo,
        viewer: String,
        session_id: String,
        event_id: String,
    ) -> Result<WatchEventRecord, WatchError> {
        // 幂等：同一 (video, viewer, event_id) 已落库就直接回读，不重复写。
        if !event_id.is_empty() {
            if let Some((existing_id, existing_session, created_at)) = pg
                .watch_by_event_id(video_id, &viewer, &event_id)
                .await
                .map_err(WatchError::Store)?
            {
                return Ok(WatchEventRecord {
                    event_id: existing_id,
                    viewer,
                    session_id: existing_session,
                    recorded_at_ms: created_at,
                });
            }
        }
        self.watch_limiter().check_viewer(&viewer)?;
        self.watch_limiter().check_video(video_id)?;
        let now = wxlike_core::types::now_ms() as i64;
        // 预算 seed：用 PG 真实条数喂内存限流器（首见播种），再做上限校验。
        let current = pg
            .count_watch_events(video_id)
            .await
            .map_err(WatchError::Store)? as u64;
        self.watch_limiter().note_event_count(video_id, current)?;
        // 保留期清理：与 SQLite `maybe_prune` 同一节流窗口，失败只告警不阻断写入。
        if let Some(cutoff) = self.watch_limiter().prune_cutoff_if_due(now) {
            if let Err(err) = pg.prune_watch_events(cutoff).await {
                tracing::warn!(error = %err, "PG 清理过期观看事件失败");
            }
        }
        let id = pg
            .insert_watch_event(crate::pg::WatchEventInput {
                video_id,
                viewer: &viewer,
                session_id: &session_id,
                watched_ms: event.watched_ms as i64,
                position_ms: event.position_ms as i64,
                completed: event.completed,
                event_id: if event_id.is_empty() {
                    None
                } else {
                    Some(event_id.as_str())
                },
                now_ms: now,
            })
            .await
            .map_err(WatchError::Store)?;
        Ok(WatchEventRecord {
            event_id: id,
            viewer,
            session_id,
            recorded_at_ms: now,
        })
    }

    /// PG 版人均完成度：片长取自本地 `meta.json`（对象仍留本地），
    /// 每人累计观看毫秒取自 PG 聚合，公式与 SQLite [`Self::avg_completion_sqlite`] 一致。
    async fn avg_completion_pg(
        &self,
        pg: &crate::PgVideo,
        video_id: &str,
    ) -> anyhow::Result<Option<f64>> {
        let duration_ms = match self.meta(video_id) {
            Ok(meta) => u64::from(meta.duration_ms),
            Err(err) => {
                if self.contains(video_id) {
                    tracing::warn!(video_id, error = %err, "对象在但 meta.json 读不出来：完成度记为未知");
                } else {
                    tracing::debug!(video_id, error = %err, "对象已不存在：完成度记为未知");
                }
                return Ok(None);
            }
        };
        if duration_ms == 0 {
            return Ok(None);
        }
        let totals = pg.watch_viewer_watched_totals(video_id).await?;
        if totals.is_empty() {
            return Ok(Some(0.0));
        }
        let sum: f64 = totals
            .iter()
            .map(|(_, watched_ms)| ((*watched_ms as f64) / duration_ms as f64).min(1.0))
            .sum();
        Ok(Some(sum / totals.len() as f64))
    }
}

/// 名单分页参数。
#[derive(Deserialize, Debug, Default)]
pub struct ViewerPage {
    /// 返回前 N 人（默认 50，上限 500）
    pub limit: Option<u32>,
}

pub(crate) fn routes(state: VideoState) -> Router {
    Router::new()
        .route("/api/video/{video_id}/view", post(record_view))
        .route("/api/video/{video_id}/stats", get(get_stats))
        .route("/api/video/{video_id}/stats/viewers", get(get_viewers))
        .with_state(state)
}

async fn record_view(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
    ApiJson(event): ApiJson<WatchEvent>,
) -> ApiResult<(StatusCode, Json<WatchEventRecord>)> {
    crate::check_id(&video_id)?;
    match state.store.record_watch(&video_id, &event).await {
        Ok(record) => Ok((StatusCode::CREATED, Json(record))),
        Err(WatchError::Invalid(msg)) => Err(ApiError::unprocessable(msg)),
        Err(WatchError::UnknownVideo) => Err(ApiError::not_found("no such video")),
        Err(WatchError::RateLimited(msg)) | Err(WatchError::Quota(msg)) => {
            Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, msg))
        }
        Err(err @ WatchError::Store(_)) => Err(ApiError::internal(err.to_string())),
    }
}

async fn get_stats(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
) -> ApiResult<Json<WatchStats>> {
    crate::check_id(&video_id)?;
    state
        .store
        .watch_stats(&video_id)
        .await
        .map(Json)
        .map_err(|e| crate::internal_error(&e, "watch stats query failed"))
}

async fn get_viewers(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
    headers: HeaderMap,
    Query(page): Query<ViewerPage>,
) -> ApiResult<Json<Vec<ViewerWatch>>> {
    crate::check_id(&video_id)?;
    require_stats_token(&headers)?;
    let limit = page.limit.unwrap_or(DEFAULT_VIEWER_PAGE);
    state
        .store
        .watch_viewers(&video_id, limit)
        .await
        .map(Json)
        .map_err(|e| crate::internal_error(&e, "watch viewers query failed"))
}

/// 按人名单的门：没配 `WXLIKE_VIDEO_STATS_TOKEN` 就直接拒绝。
///
/// 用 503 而不是 403：这是"服务没配这项能力"，不是"你没权限"。让运维看一眼
/// 就知道去配环境变量，而不是去查用户角色。
fn require_stats_token(headers: &HeaderMap) -> ApiResult<()> {
    let expected = std::env::var(STATS_TOKEN_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let Some(expected) = expected else {
        return Err(ApiError::unavailable(format!(
            "viewer identity breakdown needs {STATS_TOKEN_ENV} to be configured"
        )));
    };
    let given = headers
        .get(STATS_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    // 常数时间比较：这是共享密钥，不该按字节提前返回
    if constant_time_eq(given.as_bytes(), expected.as_bytes()) {
        Ok(())
    } else {
        Err(ApiError::forbidden(format!(
            "viewer identity breakdown needs a matching {STATS_TOKEN_HEADER}"
        )))
    }
}

/// 客户端没给 `session_id` 时补一个。形状照搬 `crates/platform/src/auth.rs` 的
/// `random_hex`（同仓库；`rand` + `hex` 都已是 workspace 依赖）。
fn random_hex(n: usize) -> String {
    use rand::RngCore as _;
    let mut buf = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_counts_from_the_seed_only_once() {
        let limiter = WatchLimiter::new(2, 90);
        let mut seeds = 0;
        limiter
            .note_event("v1", || {
                seeds += 1;
                Ok(0)
            })
            .unwrap();
        limiter
            .note_event("v1", || {
                seeds += 1;
                Ok(0)
            })
            .unwrap();
        assert!(matches!(
            limiter.note_event("v1", || {
                seeds += 1;
                Ok(0)
            }),
            Err(WatchError::Quota(_))
        ));
        assert_eq!(seeds, 1, "第二次起不该再数库");

        // 库里已经满了的视频，第一条新事件就该被挡，而不是先写进去再说
        let full = WatchLimiter::new(2, 90);
        assert!(matches!(
            full.note_event("v2", || Ok(2)),
            Err(WatchError::Quota(_))
        ));
    }

    #[test]
    fn buckets_are_per_key_and_exhaust_after_the_burst() {
        let limiter = WatchLimiter::new(10, 90);
        for _ in 0..WATCH_BURST as usize {
            assert!(limiter.check_viewer("a").is_ok());
        }
        assert!(matches!(
            limiter.check_viewer("a"),
            Err(WatchError::RateLimited(_))
        ));
        // 换个人、换个视频各有各的桶
        assert!(limiter.check_viewer("b").is_ok());
        assert!(limiter.check_video("vid").is_ok());
    }

    #[test]
    fn capacity_evicts_one_bucket_instead_of_clearing_all() {
        let map: Mutex<HashMap<String, Bucket>> = Mutex::new(HashMap::new());
        // cap=2、burst=1、不补充令牌，便于确定性观察淘汰与计数保留。
        take_from(&map, "a", 1.0, 0.0, "t", 2).unwrap();
        take_from(&map, "b", 1.0, 0.0, "t", 2).unwrap();
        // 第三个新 key 触发容量淘汰：只移除一个最旧桶，绝不能 clear 整张表。
        take_from(&map, "c", 1.0, 0.0, "t", 2).unwrap();
        let keys: Vec<String> = map.lock().unwrap().keys().cloned().collect();
        assert_eq!(keys.len(), 2, "淘汰后容量必须仍有界");
        assert!(keys.contains(&"c".to_string()));
        let survivor = ["a", "b"]
            .iter()
            .copied()
            .find(|key| keys.iter().any(|stored| stored == key))
            .expect("至少一个旧桶应被保留，而不是被 clear 清空");
        // 幸存旧桶此前已耗尽令牌；若实现退回 clear()，它会被重建为满桶而放行。
        assert!(
            matches!(
                take_from(&map, survivor, 1.0, 0.0, "t", 2),
                Err(WatchError::RateLimited(_))
            ),
            "幸存桶的限流计数必须保留"
        );
    }
}
