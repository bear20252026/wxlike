//! `status.*` / `notification.*` 动作的原生 PG 分发（#682 PR2.5 §9.3④）。
//!
//! status 受众可见性复用 [`crate::visibility::status_visible`]；`status.sweep` 的管理员
//! 路径在 server mount 经 `platform.admin_ok` 后直接调 `PgContentStore::sweep_expired_statuses`
//! （同事务撤收藏 + 审计），会话分发内保留 fail-closed 安全分支。

use serde_json::{json, Value};

use crate::error::ContentError;
use crate::model::STATUS_AUDIENCES;
use crate::pg_store::{PgNotification, PgStatus};
use crate::visibility::status_visible;

use super::{map_pg_err, p_i64, p_str, p_str_arr, page_limit, req_str, PgContentDispatcher};

pub(crate) async fn handle(
    d: &PgContentDispatcher,
    action: &str,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    match action {
        "status.set" => set(d, p, viewer).await,
        "status.list" => list(d, p, viewer).await,
        "status.detail" => detail(d, p, viewer).await,
        "status.clear" => clear(d, p, viewer).await,
        "status.background.save" => background_save(d, p, viewer).await,
        "status.background.get" => background_get(d, p, viewer).await,
        "status.react" => react(d, p, viewer).await,
        "status.sweep" => Err(ContentError::Forbidden(
            "status.sweep 仅管理员/服务端内部经挂载层触发".into(),
        )),
        "notification.list" => notification_list(d, p, viewer).await,
        "notification.read" => notification_read(d, p, viewer).await,
        other => Err(ContentError::NotImplemented(format!(
            "PG status/notification action 未注册: {other}"
        ))),
    }
}

fn status_json(s: &PgStatus) -> Value {
    json!({
        "id": s.id,
        "owner_id": s.owner_id,
        "kind": s.kind,
        "text": s.text,
        "media_id": s.media_id,
        "audience": s.audience,
        "background_media_id": s.background_media_id,
        "version": s.version,
        "state": s.state,
        "created_at": s.created_at,
        "expires_at": s.expires_at,
        "cleared_at": s.cleared_at,
    })
}

fn notification_json(n: &PgNotification) -> Value {
    json!({
        "id": n.id,
        "user_id": n.user_id,
        "seq": n.seq,
        "kind": n.kind,
        "actor_id": n.actor_id,
        "target_kind": n.target_kind,
        "target_id": n.target_id,
        "text": n.text,
        "read_at": n.read_at,
        "created_at": n.created_at,
    })
}

async fn require_visible_status(
    d: &PgContentDispatcher,
    status_id: &str,
    viewer: &str,
) -> Result<PgStatus, ContentError> {
    let s = d
        .store
        .get_status(status_id)
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| ContentError::NotFound(format!("status {status_id}")))?;
    if s.state != "active" {
        return Err(ContentError::NotFound(format!("status {status_id}")));
    }
    if !status_visible(viewer, &s.owner_id, &s.audience, &*d.relations).await {
        return Err(ContentError::NotFound(format!("status {status_id}")));
    }
    Ok(s)
}

async fn set(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let kind = p_str(p, "kind").unwrap_or("text").to_string();
    let text = p_str(p, "text").unwrap_or("").to_string();
    let media_id = p_str(p, "media_id").unwrap_or("").to_string();
    let audience = p_str(p, "audience").unwrap_or("friends").to_string();
    if !STATUS_AUDIENCES.contains(&audience.as_str()) {
        return Err(ContentError::BadInput(format!("非法 audience: {audience}")));
    }
    if !media_id.is_empty() && !d.media.image_owned(viewer, &media_id).await {
        return Err(ContentError::Forbidden(format!(
            "媒体 {media_id} 非本人上传"
        )));
    }
    let background = p_str(p, "background_media_id").unwrap_or("").to_string();
    if !background.is_empty() && !d.media.image_owned(viewer, &background).await {
        return Err(ContentError::Forbidden(format!(
            "背景 {background} 非本人上传"
        )));
    }
    let ttl_ms = p_i64(p, "ttl_ms").unwrap_or(crate::model::STATUS_TTL_MS);
    let s = d
        .store
        .set_status(
            viewer,
            &kind,
            &text,
            &media_id,
            &audience,
            &background,
            ttl_ms,
        )
        .await
        .map_err(map_pg_err)?;
    Ok(status_json(&s))
}

async fn list(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let limit = page_limit(p);
    let rows = d
        .store
        .list_all_active_statuses(limit)
        .await
        .map_err(map_pg_err)?;
    let mut kept: Vec<Value> = Vec::new();
    for s in &rows {
        if status_visible(viewer, &s.owner_id, &s.audience, &*d.relations).await {
            kept.push(status_json(s));
        }
    }
    Ok(json!({ "items": kept, "limit": limit }))
}

async fn detail(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let status_id = req_str(p, "status_id")?;
    let s = require_visible_status(d, &status_id, viewer).await?;
    Ok(status_json(&s))
}

async fn clear(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let status_id = req_str(p, "status_id")?;
    let cleared = d
        .store
        .clear_status(viewer, &status_id)
        .await
        .map_err(map_pg_err)?;
    if !cleared {
        return Err(ContentError::NotFound(format!("active status {status_id}")));
    }
    Ok(json!({ "cleared": true, "status_id": status_id, "audit": "clear/manual" }))
}

async fn background_save(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let media_id = req_str(p, "media_id")?;
    if !d.media.image_owned(viewer, &media_id).await {
        return Err(ContentError::Forbidden(format!(
            "媒体 {media_id} 非本人上传"
        )));
    }
    d.store
        .save_status_background(viewer, &media_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "saved": true, "media_id": media_id }))
}

async fn background_get(
    d: &PgContentDispatcher,
    _p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let media_id = d
        .store
        .get_status_background(viewer)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "media_id": media_id }))
}

async fn react(d: &PgContentDispatcher, p: &Value, viewer: &str) -> Result<Value, ContentError> {
    let status_id = req_str(p, "status_id")?;
    require_visible_status(d, &status_id, viewer).await?;
    d.store
        .react_status(viewer, &status_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "reacted": true, "status_id": status_id }))
}

async fn notification_list(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let limit = page_limit(p);
    let offset = p_i64(p, "offset").unwrap_or(0).max(0);
    let rows = d
        .store
        .list_notifications(viewer, limit, offset)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({
        "items": rows.iter().map(notification_json).collect::<Vec<_>>(),
        "limit": limit, "offset": offset,
    }))
}

async fn notification_read(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let ids = p_str_arr(p, "ids");
    let n = d
        .store
        .mark_notifications_read(viewer, &ids)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "read": n, "ids": ids }))
}
