//! **仓储层**（`live`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};


/// 在播会话的展示字段；峰值观众只在库里维护，读模型不需要。
pub(in crate::domain) struct LiveSnapshot {
    pub host: String,
    pub recording: i64,
    pub viewers: i64,
}

/// 停播需要定位的会话（id 与主播）。
pub(in crate::domain) struct LiveSessionRef {
    pub id: String,
    pub host: String,
}

/// 推流鉴权定位到的活跃会话：公开 channel id 与会话状态。
///
/// `/api/live/ingest/authorize` 的 body 只有 `{stream_key, token}`，平台必须凭
/// 私有 stream_key 从会话行反查公开 channel_id，才能按 `channel|stream_key|exp`
/// 校验 HMAC（#669 HIGH #4 频道绑定）。
pub(in crate::domain) struct LiveStreamAuth {
    pub channel_id: String,
    pub state: String,
}

pub(in crate::domain) async fn live_state_for_stream(
    c: &StorageConnection,
    stream_key: &str,
) -> Result<Option<LiveStreamAuth>> {
    let row = c
        .query_row(
            "SELECT channel_id, state FROM live_sessions WHERE stream_key = ?1 ORDER BY started_at DESC LIMIT 1",
            params![stream_key],
            |r| {
                Ok(LiveStreamAuth {
                    channel_id: r.get(0)?,
                    state: r.get(1)?,
                })
            },
        )
        .await.optional()?;
    Ok(row)
}

pub(in crate::domain) async fn active_session_exists(
    c: &StorageConnection,
    channel: &str,
) -> Result<bool> {
    let id = c
        .query_row(
            "SELECT id FROM live_sessions WHERE channel_id = ?1 AND state = 'live'",
            params![channel],
            |r| r.get::<_, String>(0),
        )
        .await.optional()?;
    Ok(id.is_some())
}

pub(in crate::domain) async fn insert_live_session(
    c: &StorageConnection,
    id: &str,
    channel: &str,
    host: &str,
    stream_key: &str,
    recording: bool,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO live_sessions(id, channel_id, host, stream_key, state, recording,
                               started_at, ended_at, viewers, peak_viewers)
         VALUES(?1, ?2, ?3, ?4, 'live', ?5, ?6, NULL, 0, 0)",
        params![id, channel, host, stream_key, i64::from(recording), now],
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn active_session_ref(
    c: &StorageConnection,
    channel: &str,
) -> Result<Option<LiveSessionRef>> {
    let row = c
        .query_row(
            "SELECT id, host FROM live_sessions WHERE channel_id = ?1 AND state = 'live'",
            params![channel],
            |r| {
                Ok(LiveSessionRef {
                    id: r.get(0)?,
                    host: r.get(1)?,
                })
            },
        )
        .await.optional()?;
    Ok(row)
}

pub(in crate::domain) async fn end_live_session(
    c: &StorageConnection,
    id: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "UPDATE live_sessions SET state = 'ended', ended_at = ?2 WHERE id = ?1",
        params![id, now],
    ).await?;
    c.execute(
        "DELETE FROM live_viewers WHERE session_id = ?1",
        params![id],
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn active_live_snapshot(
    c: &StorageConnection,
    channel: &str,
) -> Result<Option<LiveSnapshot>> {
    let row = c
        .query_row(
            "SELECT host, recording, viewers
             FROM live_sessions WHERE channel_id = ?1 AND state = 'live'",
            params![channel],
            |r| {
                Ok(LiveSnapshot {
                    host: r.get(0)?,
                    recording: r.get(1)?,
                    viewers: r.get(2)?,
                })
            },
        )
        .await.optional()?;
    Ok(row)
}

pub(in crate::domain) async fn active_session_id(
    c: &StorageConnection,
    channel: &str,
) -> Result<Option<String>> {
    let id = c
        .query_row(
            "SELECT id FROM live_sessions WHERE channel_id = ?1 AND state = 'live'",
            params![channel],
            |r| r.get::<_, String>(0),
        )
        .await.optional()?;
    Ok(id)
}

pub(in crate::domain) async fn insert_viewer(
    c: &StorageConnection,
    session: &str,
    user: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO live_viewers(session_id, user_id, joined_at) VALUES(?1, ?2, ?3)
         ON CONFLICT(session_id, user_id) DO NOTHING",
        params![session, user, now],
    ).await?;
    Ok(())
}

/// 重算观众数并同步峰值，返回当前观众数。
pub(in crate::domain) async fn refresh_viewer_counts(
    c: &StorageConnection,
    session: &str,
) -> Result<i64> {
    c.execute(
        "UPDATE live_sessions SET viewers = (SELECT COUNT(*) FROM live_viewers WHERE session_id = ?1),
            peak_viewers = MAX(peak_viewers, (SELECT COUNT(*) FROM live_viewers WHERE session_id = ?1))
         WHERE id = ?1",
        params![session],
    ).await?;
    let viewers = c.query_row(
        "SELECT viewers FROM live_sessions WHERE id = ?1",
        params![session],
        |r| r.get(0),
    ).await?;
    Ok(viewers)
}

pub(in crate::domain) async fn delete_viewer(
    c: &StorageConnection,
    session: &str,
    user: &str,
) -> Result<()> {
    c.execute(
        "DELETE FROM live_viewers WHERE session_id = ?1 AND user_id = ?2",
        params![session, user],
    ).await?;
    Ok(())
}

/// 弹幕收件人：当前在房且不含发送者自己。
pub(in crate::domain) async fn danmaku_recipients(
    c: &StorageConnection,
    session: &str,
    sender: &str,
) -> Result<Vec<String>> {
    let stmt =
        c.prepare("SELECT user_id FROM live_viewers WHERE session_id = ?1 AND user_id <> ?2")?;
    let rows = stmt.query_map(params![session, sender], |r| r.get::<_, String>(0)).await?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}
