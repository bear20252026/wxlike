//! content-v1 通用动作面（供服务端挂载层 `server/src/content_mount.rs` 调用）。
//!
//! 桥碎片 `domains/content.inc` 把 `moment.* / official.* / channel.* / status.* /
//! notification.*` POST 到 `/api/v1/content/actions/<action>`，挂载层会话鉴权后调
//! [`dispatch`]。未挂载前桥侧收到 404/501，UI 如实显示「待注册/未接入」，不伪造。
//!
//! 注意：`favorite.* / note.* / sticker.*` 由 `wxlike-favorites` 的动作面承载
//! （`/api/v1/favorites/actions/<action>`）；`search.*` 由 `wxlike-search` 承载。

use serde_json::{json, Value};

use crate::error::{ContentError, Result};
use crate::Content;

fn s<'a>(p: &'a Value, k: &str) -> Result<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| ContentError::BadInput(format!("缺少参数 {k}")))
}
fn opt_s<'a>(p: &'a Value, k: &str) -> Option<&'a str> {
    p.get(k)
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
}
fn i64(p: &Value, k: &str) -> Result<i64> {
    p.get(k)
        .and_then(Value::as_i64)
        .ok_or_else(|| ContentError::BadInput(format!("缺少参数 {k}")))
}
fn opt_i64(p: &Value, k: &str) -> Option<i64> {
    p.get(k).and_then(Value::as_i64)
}
fn limit(p: &Value, d: i64, max: i64) -> i64 {
    p.get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(d)
        .clamp(1, max)
}
fn str_list(p: &Value, k: &str) -> Vec<String> {
    p.get(k)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 动作分发。`viewer` 为已鉴权用户 id（挂载层从会话提取，不信任请求体）。
pub fn dispatch(svc: &Content, action: &str, params: &Value, viewer: &str) -> Result<Value> {
    let out = match action {
        // ---------------- 朋友圈 ----------------
        "moment.publish" => svc.moment_publish(viewer, params)?,
        "moment.draft.save" => svc.moment_draft_save(viewer, params)?,
        "moment.draft.list" => svc.moment_draft_list(viewer)?,
        "moment.draft.delete" => {
            svc.moment_draft_delete(viewer, s(params, "draft_id")?)?;
            json!({ "deleted": true })
        }
        "moment.feed" => {
            svc.moment_feed(viewer, opt_i64(params, "since"), limit(params, 20, 50))?
        }
        "moment.detail" => svc.moment_detail(viewer, s(params, "moment_id")?)?,
        "moment.delete" => {
            svc.moment_delete(viewer, s(params, "moment_id")?)?;
            json!({ "deleted": true })
        }
        "moment.like" => svc.moment_like(viewer, s(params, "moment_id")?)?,
        "moment.unlike" => svc.moment_unlike(viewer, s(params, "moment_id")?)?,
        "moment.comment" => svc.moment_comment(
            viewer,
            s(params, "moment_id")?,
            s(params, "text")?,
            opt_s(params, "reply_to_comment_id"),
        )?,
        "moment.comment.delete" => {
            svc.moment_comment_delete(viewer, s(params, "moment_id")?, s(params, "comment_id")?)?;
            json!({ "deleted": true })
        }
        "moment.album" => {
            svc.moment_album(viewer, s(params, "owner_id")?, limit(params, 30, 100))?
        }
        "moment.report" => {
            // 举报工单流由 G14/report 域承载（crates/report TARGET_KINDS 需加 moment）。
            return Err(ContentError::NotImplemented(
                "朋友圈举报走 G14/report 工单流（/api/reports）；content 动作面不重复实现，待 G14 注册 target_kind=moment".into(),
            ));
        }

        // ---------------- 公众号 / 文章 ----------------
        "official.publisher.create" => svc.publisher_create(
            viewer,
            s(params, "name")?,
            opt_s(params, "bio").unwrap_or(""),
        )?,
        "official.publisher.list" => {
            svc.publisher_list(opt_s(params, "q").unwrap_or(""), limit(params, 20, 50))?
        }
        "official.publisher.get" => svc.publisher_get(s(params, "publisher_id")?)?,
        "official.publisher.follow" => svc.publisher_follow(viewer, s(params, "publisher_id")?)?,
        "official.publisher.unfollow" => {
            svc.publisher_unfollow(viewer, s(params, "publisher_id")?)?
        }
        "official.publisher.articles" => {
            svc.publisher_articles(viewer, s(params, "publisher_id")?)?
        }
        "official.publisher.unread" => svc.publisher_unread(viewer, s(params, "publisher_id")?)?,
        "official.article.create" => svc.article_create(
            viewer,
            opt_s(params, "publisher_id"),
            s(params, "title")?,
            params.get("doc").unwrap_or(&json!({"blocks":[]})),
            params
                .get("publish")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )?,
        "official.article.update" => svc.article_update(
            viewer,
            s(params, "article_id")?,
            s(params, "title")?,
            params.get("doc").unwrap_or(&json!({"blocks":[]})),
            i64(params, "expected_version")?,
            params
                .get("publish")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )?,
        "official.article.get" => svc.article_get(viewer, s(params, "article_id")?)?,
        "official.article.read" => svc.article_read(viewer, s(params, "article_id")?)?,
        "official.article.react" => {
            svc.article_react(viewer, s(params, "article_id")?, s(params, "kind")?)?
        }
        "official.article.delete" => {
            svc.article_delete(viewer, s(params, "article_id")?)?;
            json!({ "deleted": true })
        }

        // ---------------- 视频号 ----------------
        "channel.publish" => svc.video_publish(
            viewer,
            s(params, "media_id")?,
            opt_s(params, "caption").unwrap_or(""),
            opt_i64(params, "duration_ms").unwrap_or(0),
        )?,
        "channel.feed" => svc.video_feed(
            viewer,
            opt_s(params, "mode").unwrap_or("follow"),
            opt_s(params, "cursor"),
            limit(params, 15, 30),
        )?,
        "channel.detail" => svc.video_detail(viewer, s(params, "video_id")?)?,
        "channel.play" => svc.video_play(viewer, s(params, "video_id")?)?,
        "channel.like" => svc.video_like(viewer, s(params, "video_id")?)?,
        "channel.unlike" => svc.video_unlike(viewer, s(params, "video_id")?)?,
        "channel.comment" => svc.video_comment(
            viewer,
            s(params, "video_id")?,
            s(params, "text")?,
            opt_s(params, "reply_to_comment_id"),
        )?,
        "channel.follow" => svc.video_follow(viewer, s(params, "creator_id")?)?,
        "channel.unfollow" => svc.video_unfollow(viewer, s(params, "creator_id")?)?,
        "channel.delete" => {
            svc.video_delete(viewer, s(params, "video_id")?)?;
            json!({ "deleted": true })
        }

        // ---------------- 我的状态 ----------------
        "status.set" => svc.status_set(viewer, params)?,
        "status.list" => svc.status_list(viewer, opt_s(params, "scope").unwrap_or("friends"))?,
        "status.detail" => svc.status_detail(viewer, s(params, "status_id")?)?,
        "status.clear" => svc.status_clear(viewer, s(params, "status_id")?)?,
        "status.background.save" => svc.status_background_save(viewer, s(params, "media_id")?)?,
        "status.background.get" => svc.status_background_get(viewer)?,
        "status.react" => svc.status_react(viewer, s(params, "status_id")?)?,
        "status.sweep" => svc.status_sweep_expired()?,

        // ---------------- 通知收件箱 ----------------
        "notification.list" => svc.notifications_list(
            viewer,
            opt_i64(params, "before_seq"),
            limit(params, 30, 100),
        )?,
        "notification.read" => svc.notifications_read(
            viewer,
            opt_i64(params, "up_to_seq"),
            &str_list(params, "ids"),
        )?,

        other => {
            return Err(ContentError::NotImplemented(format!(
                "未注册的内容域动作: {other}"
            )))
        }
    };
    Ok(out)
}

/// 本 crate 登记的全部 action_id（供挂载层/桥碎片/能力目录核对）。
pub const CONTENT_ACTIONS: &[&str] = &[
    "moment.publish",
    "moment.draft.save",
    "moment.draft.list",
    "moment.draft.delete",
    "moment.feed",
    "moment.detail",
    "moment.delete",
    "moment.like",
    "moment.unlike",
    "moment.comment",
    "moment.comment.delete",
    "moment.album",
    "moment.report",
    "official.publisher.create",
    "official.publisher.list",
    "official.publisher.get",
    "official.publisher.follow",
    "official.publisher.unfollow",
    "official.publisher.articles",
    "official.publisher.unread",
    "official.article.create",
    "official.article.update",
    "official.article.get",
    "official.article.read",
    "official.article.react",
    "official.article.delete",
    "channel.publish",
    "channel.feed",
    "channel.detail",
    "channel.play",
    "channel.like",
    "channel.unlike",
    "channel.comment",
    "channel.follow",
    "channel.unfollow",
    "channel.delete",
    "status.set",
    "status.list",
    "status.detail",
    "status.clear",
    "status.background.save",
    "status.background.get",
    "status.react",
    "status.sweep",
    "notification.list",
    "notification.read",
];
