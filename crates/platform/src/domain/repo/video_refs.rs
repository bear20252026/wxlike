//! **仓储层**（`video_refs`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::domain::video_refs::{CallbackResult, RefRow};
use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};


/// 转码回调落库所需的全部字段。
pub(in crate::domain) struct VideoRefStoreInput<'a> {
    pub result: &'a CallbackResult,
    pub job_id: &'a str,
    pub state: &'a str,
    pub renditions: &'a str,
    pub attempts: i64,
    pub at: i64,
}

/// 转码回调的幂等落库：`video_id` 是主键，后到的覆盖先到的。
pub(in crate::domain) async fn store(
    conn: &StorageConnection,
    input: &VideoRefStoreInput<'_>,
) -> Result<()> {
    let VideoRefStoreInput { result, job_id, state, renditions, attempts, at } = *input;
    conn.execute(
        r#"
        INSERT INTO video_refs (
            video_id, job_id, state, playlist_url, play_url, thumb_url,
            duration_ms, width, height, renditions, attempts, updated_at_ms
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        ON CONFLICT(video_id) DO UPDATE SET
            job_id       = excluded.job_id,
            state        = excluded.state,
            playlist_url = excluded.playlist_url,
            play_url     = excluded.play_url,
            thumb_url    = excluded.thumb_url,
            duration_ms  = excluded.duration_ms,
            width        = excluded.width,
            height       = excluded.height,
            renditions   = excluded.renditions,
            attempts     = excluded.attempts,
            updated_at_ms= excluded.updated_at_ms
        "#,
        params![
            result.video_id,
            job_id,
            state,
            result.playlist_url,
            result.play_url.as_deref().unwrap_or_default(),
            result.thumb_url.as_deref().unwrap_or_default(),
            result.duration_ms as i64,
            result.width as i64,
            result.height as i64,
            renditions,
            attempts,
            at,
        ],
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn load(
    conn: &StorageConnection,
    video_id: &str,
) -> Result<Option<RefRow>> {
    conn
        .query_row(
            r#"
            SELECT video_id, job_id, state, playlist_url, play_url, thumb_url,
                   duration_ms, width, height, renditions, attempts, updated_at_ms
            FROM video_refs WHERE video_id = ?1
            "#,
            params![video_id],
            |r| wxlike_core::row_tuple!(r; 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11),
        )
        .await.optional()
}
