//! `channel.*` 视频号动作的原生 PG 分发（#682 PR2.5 §9.3④）。
//!
//! 评论列表使用复合游标 `(created_at,id)`（与 SQLite 同构），作者名经注入端口投影；
//! 视频读/写/播放动作统一先过 [`assert_video_visible`]（与 SQLite
//! `Content::assert_video_visible` 同语义：存在 + `state='published'` + 未被作者拉黑，
//! 不可见/不存在统一 404 防探测；SQLite 无 owner 草稿豁免，PG 同样不豁免）。
//! `channel.review` 会话分发与 SQLite `http.rs` 一致返回 501（审核状态机/admin gate
//! 尚未在 HTTP mount 接线；`PgContentStore::review_video` 仓储原语已备但无调用方）。

use serde_json::{json, Value};

use crate::error::ContentError;
use crate::pg_store::PgVideoPost;
use crate::pg_store_comments::PgVideoComment;
use crate::visibility::public_content_visible;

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
        // 与 SQLite http.rs::dispatch_channel_governance 一致：审核状态机/admin gate
        // 尚未在 HTTP 动作面接线，诚实 501，不伪造审核成功（仓储 review_video 已备）。
        "channel.review" => Err(ContentError::NotImplemented(
            "视频审核（channel.review）状态机与 admin gate 尚未接入；当前不伪造审核结果".into(),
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
    // 刻意不输出 play_url：播放地址只能经 channel.play 播放权裁决（当前诚实 501），
    // detail/feed/publish 均不得绕过裁决泄漏播放地址（对齐 SQLite map_video）。
    json!({
        "id": v.id,
        "author_id": v.author_id,
        "media_id": v.media_id,
        "caption": v.caption,
        "title": v.caption,
        "state": v.state,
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

/// 与 SQLite `Content::assert_video_visible`（videos.rs:460）同语义的 PG 可见性闸：
/// 视频必须存在、`state='published'`、且 viewer 未被作者拉黑（`public_content_visible`
/// 对作者本人放行关系闸，但**不**豁免 published 状态——草稿对作者同样 404）。
/// 不存在/草稿/被拉黑统一返回 404，避免探测泄漏；仓储故障经 `map_pg_err` 保持 500。
async fn assert_video_visible(
    d: &PgContentDispatcher,
    viewer: &str,
    video_id: &str,
) -> Result<PgVideoPost, ContentError> {
    let v = require_video(d, video_id).await?;
    if v.state != "published" {
        return Err(ContentError::NotFound(format!("video {video_id}")));
    }
    if !public_content_visible(viewer, &v.author_id, &*d.relations).await {
        return Err(ContentError::NotFound(format!("video {video_id}")));
    }
    Ok(v)
}

async fn publish(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let media_id = req_str(p, "media_id")?;
    if !d.media.transcode_succeeded(&media_id).await {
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
    if !crate::model::VIDEO_FEED_MODES.contains(&mode) {
        return Err(ContentError::BadInput(format!("非法 mode: {mode}")));
    }
    let mut rows = d
        .store
        .list_video_feed(limit, offset)
        .await
        .map_err(map_pg_err)?;
    // 先做拉黑/关系可见性过滤（对齐 SQLite feed 的 visible 裁决），再按 follow 模式过滤关注。
    let mut kept: Vec<_> = Vec::new();
    for v in rows {
        if public_content_visible(viewer, &v.author_id, &*d.relations).await {
            kept.push(v);
        }
    }
    rows = kept;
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
    // 与 SQLite video_detail 一致：仅 published + 未拉黑可见（无 owner 草稿豁免）。
    let v = assert_video_visible(d, viewer, &video_id).await?;
    let (my_liked, my_following_creator) = d
        .store
        .video_viewer_flags(viewer, &v.id, &v.author_id)
        .await
        .map_err(map_pg_err)?;
    let mut out = video_json(&v);
    out["my_liked"] = json!(my_liked);
    out["my_following_creator"] = json!(my_following_creator);
    Ok(out)
}

async fn play(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    // 先过可见性闸（不存在/草稿/被拉黑 → 404，绝不向无权者泄漏 play_url）；
    // 播放权通过后与 SQLite video_play 一致诚实返回 501（桌面播放器/转码流未接入）。
    assert_video_visible(d, viewer, &video_id).await?;
    Err(ContentError::NotImplemented(
        "视频播放权已校验，但桌面播放器/转码流播放未接入（G05-04 仅提供创作者流与播放权裁决）；请在 G04 播放器注册后启用 channel.play".into(),
    ))
}

async fn like(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    assert_video_visible(d, viewer, &video_id).await?;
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
    assert_video_visible(d, viewer, &video_id).await?;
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
    assert_video_visible(d, viewer, &video_id).await?;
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

async fn comments(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    // B1 修复：评论列表先做与 SQLite video_comments_list 相同的视频可见性裁决
    // （存在 + published + 未拉黑），不可见/不存在统一 404，不返回任何评论行。
    assert_video_visible(d, viewer, &video_id).await?;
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
        .await
        .map_err(|e| ContentError::Internal(format!("举报工单失败: {e}")))?;
    Ok(ticket)
}

async fn follow(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    // 与 SQLite dispatch_channel_social 一致：follow 以 creator_id 为入参（非 video_id）。
    let creator_id = req_str(p, "creator_id")?;
    if viewer == creator_id {
        return Err(ContentError::BadInput("不能关注自己".into()));
    }
    // 关系/拉黑闸：被拉黑创作者不可关注（public_content_visible 同口径，blocked→404）。
    if !public_content_visible(viewer, &creator_id, &*d.relations).await {
        return Err(ContentError::NotFound("创作者不存在".into()));
    }
    if !d
        .store
        .video_creator_exists(&creator_id)
        .await
        .map_err(map_pg_err)?
    {
        return Err(ContentError::NotFound("创作者不存在".into()));
    }
    d.store
        .follow_video(viewer, &creator_id)
        .await
        .map_err(map_pg_err)?;
    // 响应键对齐 SQLite video_follow：{following:true, creator_id}。
    Ok(json!({ "following": true, "creator_id": creator_id }))
}

async fn unfollow(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    // 与 SQLite video_unfollow 一致：creator_id 入参，DELETE 本人关注行（幂等，无可见性闸；
    // 被拉黑后仍允许取消关注）。
    let creator_id = req_str(p, "creator_id")?;
    d.store
        .unfollow_video(viewer, &creator_id)
        .await
        .map_err(map_pg_err)?;
    // 响应键对齐 SQLite video_unfollow：{following:false, creator_id}。
    Ok(json!({ "following": false, "creator_id": creator_id }))
}

async fn delete(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let video_id = req_str(p, "video_id")?;
    d.store
        .delete_video(viewer, &video_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "deleted": true, "video_id": video_id }))
}
