//! `channel.*` 视频号动作的原生 PG 分发（#682 PR2.5 §9.3④）。
//!
//! 评论列表使用复合游标 `(created_at,id)`（与 SQLite 同构），作者名经注入端口投影；
//! 审核 `channel.review` 的管理员路径在 server mount 经 `platform.admin_ok` 后直接调
//! `PgContentStore::review_video`，会话分发内保留 fail-closed 安全分支（同 SQLite http.rs）。

use serde_json::{json, Value};

use crate::error::ContentError;
use crate::pg_store::PgVideoPost;
use crate::pg_store_comments::PgVideoComment;

use super::{map_pg_err, p_i64, p_str, page_limit, req_str, PgContentDispatcher};

pub(crate) async fn handle(
    d: &PgContentDispatcher,
    action: &str,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    match action {
        "channel.publish" => publish(d, p, viewer).await,
        "channel.feed" => feed(d, p, viewer).await,
        "channel.detail" => detail(d, p, viewer).await,
        "channel.play" => play(d, p, viewer).await,
        "channel.like" => like(d, p, viewer).await,
        "channel.unlike" => unlike(d, p, viewer).await,
        "channel.comment" => comment(d, p, viewer).await,
        "channel.comments" => comments(d, p, viewer).await,
        "channel.comment.delete" => comment_delete(d, p, viewer).await,
        "channel.report" => report(d, p, viewer).await,
        "channel.review" => Err(ContentError::Forbidden(
            "channel.review 仅管理员经挂载层审核路径调用".into(),
        )),
        "channel.follow" => follow(d, p, viewer).await,
        "channel.unfollow" => unfollow(d, p, viewer).await,
        "channel.delete" => delete(d, p, viewer).await,
        other => Err(ContentError::NotImplemented(format!(
            "PG channel action 未注册: {other}"
        ))),
    }
}

fn video_json(v: &PgVideoPost) -> Value {
    json!({
        "id": v.id,
        "author_id": v.author_id,
        "media_id": v.media_id,
        "caption": v.caption,
        "title": v.caption,
        "state": v.state,
        "play_url": v.play_url,
        "duration_ms": v.duration_ms,
        "like_count": v.like_count,
        "comment_count": v.comment_count,
        "created_at": v.created_at,
        "published_at": v.published_at,
    })
}

fn comment_json(c: &PgVideoComment) -> Value {
    json!({
        "id": c.id,
        "video_id": c.video_id,
        "author_id": c.author_id,
        "author_name": c.author_name,
        "parent_id": c.parent_id,
        "depth": c.depth,
        "text": c.text,
        "created_at": c.created_at,
    })
}

/// 解析复合游标 `created_at:id`（rsplitn 还原，id 本身不含冒号）。
fn parse_comment_cursor(raw: &str) -> Option<(i64, String)> {
    let mut parts = raw.rsplitn(2, ':');
    let id = parts.next()?.to_string();
    let ts = parts.next()?.parse::<i64>().ok()?;
    Some((ts, id))
}

async fn require_video(
    d: &PgContentDispatcher,
    video_id: &str,
) -> Result<PgVideoPost, ContentError> {
    d.store
        .get_video(video_id)
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| ContentError::NotFound(format!("video {video_id}")))
}

async fn publish(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let media_id = req_str(p, "media_id")?;
    if !d.media.transcode_succeeded(&media_id) {
        return Err(ContentError::Forbidden(
            "视频媒体未转码成功，禁止发布".into(),
        ));
    }
    let caption = p_str(p, "caption")
        .or_else(|| p_str(p, "title"))
        .unwrap_or("")
        .to_string();
    let play_url = p_str(p, "play_url").unwrap_or(&media_id).to_string();
    let duration_ms = p_i64(p, "duration_ms").unwrap_or(0);
    let v = d
        .store
        .publish_video(viewer, &media_id, &caption, &play_url, duration_ms)
        .await
        .map_err(map_pg_err)?;
    Ok(video_json(&v))
}

async fn feed(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let limit = page_limit(p);
    let offset = p_i64(p, "offset").unwrap_or(0).max(0);
    let mode = p_str(p, "mode").unwrap_or("hot");
    let mut rows = d
        .store
        .list_video_feed(limit, offset)
        .await
        .map_err(map_pg_err)?;
    if mode == "follow" {
        let creators = d
            .store
            .list_followed_video_creators(viewer)
            .await
            .map_err(map_pg_err)?;
        rows.retain(|v| creators.iter().any(|c| c == &v.author_id));
    }
    Ok(json!({
        "mode": mode,
        "items": rows.iter().map(video_json).collect::<Vec<_>>(),
        "limit": limit, "offset": offset,
    }))
}

async fn detail(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let v = require_video(d, &video_id).await?;
    if v.state != "published" && v.author_id != viewer {
        return Err(ContentError::NotFound(format!("video {video_id}")));
    }
    Ok(video_json(&v))
}

async fn play(d: &PgContentDispatcher, p: &Value, _viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let v = d.store.play_video(&video_id).await.map_err(map_pg_err)?;
    Ok(video_json(&v))
}

async fn like(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    require_video(d, &video_id).await?;
    let inserted = d
        .store
        .like_video(viewer, &video_id)
        .await
        .map_err(map_pg_err)?;
    let fresh = require_video(d, &video_id).await?;
    Ok(json!({ "video_id": video_id, "liked": inserted, "like_count": fresh.like_count }))
}

async fn unlike(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    require_video(d, &video_id).await?;
    let removed = d
        .store
        .unlike_video(viewer, &video_id)
        .await
        .map_err(map_pg_err)?;
    let fresh = require_video(d, &video_id).await?;
    Ok(json!({ "video_id": video_id, "unliked": removed, "like_count": fresh.like_count }))
}

async fn comment(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let text = req_str(p, "text")?;
    require_video(d, &video_id).await?;
    let parent_id = p_str(p, "parent_id");
    let depth = p_i64(p, "depth")
        .unwrap_or(0)
        .clamp(0, crate::model::COMMENT_MAX_DEPTH);
    let c = d
        .store
        .create_video_comment(&video_id, viewer, parent_id, depth, &text)
        .await
        .map_err(map_pg_err)?;
    Ok(comment_json(&c))
}

async fn comments(
    d: &PgContentDispatcher,
    p: &Value,
    _viewer: &str,
) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let limit = page_limit(p);
    let cursor = p_str(p, "cursor").and_then(parse_comment_cursor);
    let rows = d
        .store
        .video_comments_list(&video_id, cursor, limit, d.author_names.as_deref())
        .await
        .map_err(map_pg_err)?;
    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|c| format!("{}:{}", c.created_at, c.id))
    } else {
        None
    };
    Ok(json!({
        "video_id": video_id,
        "items": rows.iter().map(comment_json).collect::<Vec<_>>(),
        "next_cursor": next_cursor,
    }))
}

async fn comment_delete(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let comment_id = req_str(p, "comment_id")?;
    d.store
        .video_comment_delete(viewer, &video_id, &comment_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "deleted": true, "comment_id": comment_id }))
}

async fn report(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let reason = req_str(p, "reason")?;
    let detail = p_str(p, "detail").unwrap_or("").to_string();
    let v = require_video(d, &video_id).await?;
    if v.state != "published" && v.author_id != viewer {
        return Err(ContentError::NotFound(format!("video {video_id}")));
    }
    let ticket = d
        .reports
        .create_report(viewer, "video", &video_id, &reason, &detail)
        .map_err(|e| ContentError::Internal(format!("举报工单失败: {e}")))?;
    Ok(ticket)
}

async fn follow(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let v = require_video(d, &video_id).await?;
    d.store
        .follow_video(viewer, &v.author_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "followed": true, "creator_id": v.author_id }))
}

async fn unfollow(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    let v = require_video(d, &video_id).await?;
    let removed = d
        .store
        .unfollow_video(viewer, &v.author_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "unfollowed": removed, "creator_id": v.author_id }))
}

async fn delete(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    d.store
        .delete_video(viewer, &video_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "deleted": true, "video_id": video_id }))
}
