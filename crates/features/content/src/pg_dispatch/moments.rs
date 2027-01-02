//! `moment.*` 动作的原生 PG 分发（#682 PR2.5 §9.3④）。
//!
//! 每个动作都真实读写 `PgContentStore`；可见性复用 [`crate::visibility::moment_visible`]，
//! 媒体归属走注入的 [`crate::model::MediaGate`]，举报走 [`crate::report_port::ContentReportPort`]。

use serde_json::{json, Value};

use crate::error::ContentError;
use crate::model::{MOMENT_MAX_MEDIA, MOMENT_VISIBILITIES};
use crate::pg_store::{PgMoment, PgMomentComment};
use crate::visibility::moment_visible;

use super::{map_pg_err, p_i64, p_str, p_str_arr, page_limit, req_str, PgContentDispatcher};

pub(crate) async fn handle(
    d: &PgContentDispatcher,
    action: &str,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    match action {
        "moment.publish" => publish(d, p, viewer).await,
        "moment.draft.save" => draft_save(d, p, viewer).await,
        "moment.draft.list" => draft_list(d, p, viewer).await,
        "moment.draft.delete" => draft_delete(d, p, viewer).await,
        "moment.feed" => feed(d, p, viewer).await,
        "moment.detail" => detail(d, p, viewer).await,
        "moment.delete" => delete(d, p, viewer).await,
        "moment.like" => like(d, p, viewer).await,
        "moment.unlike" => unlike(d, p, viewer).await,
        "moment.comment" => comment(d, p, viewer).await,
        "moment.comment.delete" => comment_delete(d, p, viewer).await,
        "moment.album" => album(d, p, viewer).await,
        "moment.report" => report(d, p, viewer).await,
        other => Err(ContentError::NotImplemented(format!(
            "PG moment action 未注册: {other}"
        ))),
    }
}

fn media_array(json_text: &str) -> Value {
    serde_json::from_str::<Value>(json_text).unwrap_or_else(|_| json!([]))
}

fn moment_json(m: &PgMoment) -> Value {
    json!({
        "id": m.id,
        "author_id": m.author_id,
        "text": m.text,
        "visibility": m.visibility,
        "audience_group": m.audience_group,
        "media_ids": media_array(&m.media_ids_json),
        "like_count": m.like_count,
        "comment_count": m.comment_count,
        "created_at": m.created_at,
        "updated_at": m.updated_at,
    })
}

fn comment_json(c: &PgMomentComment) -> Value {
    json!({
        "id": c.id,
        "moment_id": c.moment_id,
        "author_id": c.author_id,
        "parent_id": c.parent_id,
        "depth": c.depth,
        "text": c.text,
        "created_at": c.created_at,
    })
}

/// 取活跃朋友圈并做读时可见性裁决；不存在/已删/不可见统一 NotFound（防探测）。
async fn require_visible_moment(
    d: &PgContentDispatcher,
    moment_id: &str,
    viewer: &str,
) -> Result<PgMoment, ContentError> {
    let m = d
        .store
        .get_moment(moment_id)
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| ContentError::NotFound(format!("moment {moment_id}")))?;
    if m.state != "active" {
        return Err(ContentError::NotFound(format!("moment {moment_id}")));
    }
    if !moment_visible(
        viewer,
        &m.author_id,
        &m.visibility,
        &m.audience_group,
        &*d.relations,
    )
    .await
    {
        return Err(ContentError::NotFound(format!("moment {moment_id}")));
    }
    Ok(m)
}

async fn publish(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let text = p_str(p, "text").unwrap_or("").to_string();
    let media_ids = p_str_arr(p, "media_ids");
    if text.trim().is_empty() && media_ids.is_empty() {
        return Err(ContentError::BadInput(
            "text 与 media_ids 不能同时为空".into(),
        ));
    }
    // 对齐 SQLite validate_moment_text：≤5000 字、拒绝除 \n 外控制字符。
    if text.chars().count() > 5000 {
        return Err(ContentError::BadInput("text 最长 5000 字".into()));
    }
    if text.contains(|c: char| c.is_control() && c != '\n') {
        return Err(ContentError::BadInput("text 含非法控制字符".into()));
    }
    if media_ids.len() > MOMENT_MAX_MEDIA {
        return Err(ContentError::BadInput(format!(
            "最多 {MOMENT_MAX_MEDIA} 张图"
        )));
    }
    for mid in &media_ids {
        if !d.media.owns_uploaded(viewer, mid).await {
            return Err(ContentError::Forbidden(format!("媒体 {mid} 非本人上传")));
        }
    }
    // 缺省可见性为 friends（防默认泄露），对齐 SQLite parse_visibility；groups 必须带 audience_group。
    let visibility = p_str(p, "visibility").unwrap_or("friends").to_string();
    if !MOMENT_VISIBILITIES.contains(&visibility.as_str()) {
        return Err(ContentError::BadInput(format!(
            "非法 visibility: {visibility}"
        )));
    }
    let audience_group = p_str(p, "audience_group").unwrap_or("").to_string();
    if visibility == "groups" && audience_group.trim().is_empty() {
        return Err(ContentError::BadInput(
            "visibility=groups 时 audience_group 必填".into(),
        ));
    }
    let m = d
        .store
        .publish_moment(viewer, &text, &visibility, &audience_group, &media_ids)
        .await
        .map_err(map_pg_err)?;
    let mut out = moment_json(&m);
    // 兼容 SQLite 发布响应：额外回 moment_id（=id）。
    out["moment_id"] = json!(m.id);
    Ok(out)
}

async fn draft_save(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let text = p_str(p, "text").unwrap_or("").to_string();
    let media_ids = p_str_arr(p, "media_ids");
    let visibility = p_str(p, "visibility").unwrap_or("private").to_string();
    let audience_group = p_str(p, "audience_group").unwrap_or("").to_string();
    let draft_id = p_str(p, "draft_id");
    let draft = d
        .store
        .save_moment_draft(
            viewer,
            draft_id,
            &text,
            &visibility,
            &audience_group,
            &media_ids,
        )
        .await
        .map_err(map_pg_err)?;
    Ok(json!({
        "id": draft.id,
        "author_id": draft.author_id,
        "text": draft.text,
        "visibility": draft.visibility,
        "audience_group": draft.audience_group,
        "media_ids": media_array(&draft.media_ids_json),
        "updated_at": draft.updated_at,
    }))
}

async fn draft_list(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let limit = page_limit(p);
    let rows = d
        .store
        .list_moment_drafts(viewer, limit)
        .await
        .map_err(map_pg_err)?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.id, "text": r.text, "visibility": r.visibility,
                "audience_group": r.audience_group, "media_ids": media_array(&r.media_ids_json),
                "updated_at": r.updated_at,
            })
        })
        .collect();
    Ok(json!({ "items": items }))
}

async fn draft_delete(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let draft_id = req_str(p, "draft_id")?;
    let deleted = d
        .store
        .delete_moment_draft(viewer, &draft_id)
        .await
        .map_err(map_pg_err)?;
    if !deleted {
        return Err(ContentError::NotFound(format!("draft {draft_id}")));
    }
    Ok(json!({ "deleted": true, "id": draft_id }))
}

async fn feed(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let limit = page_limit(p);
    let offset = p_i64(p, "offset").unwrap_or(0).max(0);
    let rows = d
        .store
        .list_active_moments(limit, offset)
        .await
        .map_err(map_pg_err)?;
    let mut kept: Vec<Value> = Vec::new();
    for m in &rows {
        if moment_visible(
            viewer,
            &m.author_id,
            &m.visibility,
            &m.audience_group,
            &*d.relations,
        )
        .await
        {
            kept.push(moment_json(m));
        }
    }
    Ok(json!({ "items": kept, "limit": limit, "offset": offset }))
}

async fn detail(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let moment_id = req_str(p, "moment_id")?;
    let m = require_visible_moment(d, &moment_id, viewer).await?;
    Ok(moment_json(&m))
}

async fn delete(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let moment_id = req_str(p, "moment_id")?;
    // 作者校验在 PG 事务内（FOR UPDATE）；非作者/不存在统一 NotFound。
    let revoked = d
        .store
        .delete_moment_and_revoke_favorites(viewer, &moment_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "deleted": true, "moment_id": moment_id, "revoked_favorites": revoked }))
}

async fn like(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let moment_id = req_str(p, "moment_id")?;
    let m = require_visible_moment(d, &moment_id, viewer).await?;
    let inserted = d
        .store
        .like_moment(viewer, &moment_id)
        .await
        .map_err(map_pg_err)?;
    let fresh = d.store.get_moment(&moment_id).await.map_err(map_pg_err)?;
    Ok(json!({
        "moment_id": moment_id,
        "liked": inserted,
        "like_count": fresh.map(|x| x.like_count).unwrap_or(m.like_count + 1),
    }))
}

async fn unlike(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let moment_id = req_str(p, "moment_id")?;
    require_visible_moment(d, &moment_id, viewer).await?;
    let removed = d
        .store
        .unlike_moment(viewer, &moment_id)
        .await
        .map_err(map_pg_err)?;
    let fresh = d.store.get_moment(&moment_id).await.map_err(map_pg_err)?;
    Ok(json!({
        "moment_id": moment_id,
        "unliked": removed,
        "like_count": fresh.map(|x| x.like_count).unwrap_or(0),
    }))
}

async fn comment(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let moment_id = req_str(p, "moment_id")?;
    let text = req_str(p, "text")?;
    require_visible_moment(d, &moment_id, viewer).await?;
    let parent_id = p_str(p, "parent_id").unwrap_or("").to_string();
    let depth = p_i64(p, "depth")
        .unwrap_or(0)
        .clamp(0, crate::model::COMMENT_MAX_DEPTH);
    let c = d
        .store
        .comment_moment(viewer, &moment_id, &parent_id, depth, &text)
        .await
        .map_err(map_pg_err)?;
    Ok(comment_json(&c))
}

async fn comment_delete(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let moment_id = req_str(p, "moment_id")?;
    let comment_id = req_str(p, "comment_id")?;
    d.store
        .delete_moment_comment(viewer, &moment_id, &comment_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "deleted": true, "comment_id": comment_id }))
}

async fn album(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let owner_id = req_str(p, "owner_id")?;
    let limit = page_limit(p);
    let offset = p_i64(p, "offset").unwrap_or(0).max(0);
    let rows = d
        .store
        .list_author_moments(&owner_id, limit, offset)
        .await
        .map_err(map_pg_err)?;
    let mut kept: Vec<Value> = Vec::new();
    for m in &rows {
        if moment_visible(
            viewer,
            &m.author_id,
            &m.visibility,
            &m.audience_group,
            &*d.relations,
        )
        .await
        {
            kept.push(moment_json(m));
        }
    }
    Ok(json!({ "owner_id": owner_id, "items": kept, "limit": limit, "offset": offset }))
}

async fn report(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let moment_id = req_str(p, "moment_id")?;
    let reason = req_str(p, "reason")?;
    let detail = p_str(p, "detail").unwrap_or("").to_string();
    // 先可见性授权（不可见 → 404 防探测），再调举报端口。
    require_visible_moment(d, &moment_id, viewer).await?;
    let ticket = d
        .reports
        .create_report(viewer, "moment", &moment_id, &reason, &detail)
        .await
        .map_err(|e| ContentError::Internal(format!("举报工单失败: {e}")))?;
    Ok(ticket)
}
