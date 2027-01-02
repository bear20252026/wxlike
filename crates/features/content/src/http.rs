//! content-v1 通用动作面（供服务端挂载层 `server/src/content_mount.rs` 调用）。
//!
//! 桥碎片 `domains/content.inc` 把 `moment.* / official.* / channel.* / status.* /
//! notification.*` POST 到 `/api/v1/content/actions/<action>`，挂载层会话鉴权后调
//! [`dispatch`]。未挂载前桥侧收到 404/501，UI 如实显示「待注册/未接入」，不伪造。
//!
//! 注意：`favorite.* / note.* / sticker.*` 由本 crate 的 `favorites` 子模块动作面承载
//! （`wxlike_content::favorites::http::dispatch`，挂载于
//! `/api/v1/favorites/actions/<action>`）；`search.*` 由 `wxlike-search` 承载。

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
///
/// 按业务域把动作拆到 `dispatch_moments_mutations` 等分组函数：每个分组只认领
/// 自己前缀的动作，未命中返回 `None`，由编排器继续尝试下一组；全部未命中才返回
/// 「未注册动作」错误。分组之间动作前缀互不重叠，因此尝试顺序不影响路由结果，
/// 错误码与响应 JSON 与历史单一 match 完全一致。
pub async fn dispatch(svc: &Content, action: &str, params: &Value, viewer: &str) -> Result<Value> {
    macro_rules! try_group {
        ($group:path) => {
            if let Some(out) = $group(svc, action, params, viewer).await? {
                return Ok(out);
            }
        };
    }
    try_group!(dispatch_moments_mutations);
    try_group!(dispatch_moments_reads);
    try_group!(dispatch_official_publishers);
    try_group!(dispatch_official_articles);
    try_group!(dispatch_channel_media);
    try_group!(dispatch_channel_social);
    try_group!(dispatch_channel_governance);
    try_group!(dispatch_status);
    try_group!(dispatch_notifications);
    Err(ContentError::NotImplemented(format!(
        "未注册的内容域动作: {action}"
    )))
}

/// 朋友圈写动作（发布/草稿/点赞/评论/删除/举报）。
async fn dispatch_moments_mutations(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
        "moment.publish" => svc.moment_publish(viewer, params).await?,
        "moment.draft.save" => svc.moment_draft_save(viewer, params).await?,
        "moment.draft.delete" => {
            svc.moment_draft_delete(viewer, s(params, "draft_id")?)?;
            json!({ "deleted": true })
        }
        "moment.delete" => {
            svc.moment_delete(viewer, s(params, "moment_id")?)?;
            json!({ "deleted": true })
        }
        "moment.like" => svc.moment_like(viewer, s(params, "moment_id")?).await?,
        "moment.unlike" => svc.moment_unlike(viewer, s(params, "moment_id")?).await?,
        "moment.comment" => {
            svc.moment_comment(
                viewer,
                s(params, "moment_id")?,
                s(params, "text")?,
                opt_s(params, "reply_to_comment_id"),
            )
            .await?
        }
        "moment.comment.delete" => {
            svc.moment_comment_delete(viewer, s(params, "moment_id")?, s(params, "comment_id")?)?;
            json!({ "deleted": true })
        }
        "moment.report" => {
            svc.report_content(
                viewer,
                "moment",
                s(params, "moment_id")?,
                s(params, "reason")?,
                opt_s(params, "detail").unwrap_or(""),
            )
            .await?
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 朋友圈读动作（草稿列表/信息流/详情/相册）。
async fn dispatch_moments_reads(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
        "moment.draft.list" => svc.moment_draft_list(viewer)?,
        "moment.feed" => {
            svc.moment_feed(viewer, opt_i64(params, "since"), limit(params, 20, 50))
                .await?
        }
        "moment.detail" => svc.moment_detail(viewer, s(params, "moment_id")?).await?,
        "moment.album" => {
            svc.moment_album(viewer, s(params, "owner_id")?, limit(params, 30, 100))
                .await?
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 公众号主体动作（创建/列表/详情/关注/取关/文章列表/未读）。
async fn dispatch_official_publishers(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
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
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 公众号文章动作（创建/更新/详情/已读/反应/删除）。
async fn dispatch_official_articles(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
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
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 视频号媒体动作（发布/信息流/详情/播放）。
async fn dispatch_channel_media(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
        "channel.publish" => {
            svc.video_publish(
                viewer,
                s(params, "media_id")?,
                opt_s(params, "caption").unwrap_or(""),
                opt_i64(params, "duration_ms").unwrap_or(0),
            )
            .await?
        }
        "channel.feed" => {
            svc.video_feed(
                viewer,
                opt_s(params, "mode").unwrap_or("follow"),
                opt_s(params, "cursor"),
                limit(params, 15, 30),
            )
            .await?
        }
        "channel.detail" => svc.video_detail(viewer, s(params, "video_id")?).await?,
        "channel.play" => svc.video_play(viewer, s(params, "video_id")?).await?,
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 视频号社交动作（点赞/评论/关注/删除）。
async fn dispatch_channel_social(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
        "channel.like" => svc.video_like(viewer, s(params, "video_id")?).await?,
        "channel.unlike" => svc.video_unlike(viewer, s(params, "video_id")?).await?,
        "channel.comment" => {
            svc.video_comment(
                viewer,
                s(params, "video_id")?,
                s(params, "text")?,
                opt_s(params, "reply_to_comment_id"),
            )
            .await?
        }
        "channel.follow" => svc.video_follow(viewer, s(params, "creator_id")?)?,
        "channel.unfollow" => svc.video_unfollow(viewer, s(params, "creator_id")?)?,
        "channel.delete" => {
            svc.video_delete(viewer, s(params, "video_id")?)?;
            json!({ "deleted": true })
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 视频号评论治理与举报/审核动作（评论列表/软删、举报、审核）。
///
/// 从 [`dispatch_channel_social`] 拆出，避免社交动作 match 过长触发认知复杂度红线；
/// 分组前缀仍为 `channel.`，与其它 channel 组互不重叠。
async fn dispatch_channel_governance(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
        // 旧 GET /api/videos/{id}/comments parity：评论列表（keyset 分页）。
        "channel.comments" => {
            svc.video_comments_list(
                viewer,
                s(params, "video_id")?,
                opt_s(params, "cursor"),
                limit(params, 20, 100),
            )
            .await?
        }
        // 旧 DELETE /api/videos/{id}/comments/{comment_id} parity：软删评论。
        "channel.comment.delete" => {
            svc.video_comment_delete(viewer, s(params, "video_id")?, s(params, "comment_id")?)?;
            json!({ "deleted": true })
        }
        // 旧 POST /api/videos/{id}/report parity：走注入的举报工单端口（server 接 ReportDesk）。
        "channel.report" => {
            svc.report_content(
                viewer,
                "video",
                s(params, "video_id")?,
                s(params, "reason")?,
                opt_s(params, "detail").unwrap_or(""),
            )
            .await?
        }
        // 旧 POST /api/videos/{id}/review：审核状态机（pending→published/rejected、
        // 索引/撤权/通知/审计）与 admin gate 尚未迁入 content 域；此处诚实 501，
        // 不伪造审核成功。PR2.4 随 platform review_video 迁移 + PG 仓储补齐（见 parity 矩阵）。
        "channel.review" => {
            return Err(ContentError::NotImplemented(
                "视频审核（channel.review）状态机与 admin gate 待 PR2.4 接入；当前不伪造审核结果"
                    .into(),
            ));
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 我的状态动作（发布/列表/详情/清除/背景/反应/过期清扫）。
async fn dispatch_status(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
        "status.set" => svc.status_set(viewer, params).await?,
        "status.list" => {
            svc.status_list(viewer, opt_s(params, "scope").unwrap_or("friends"))
                .await?
        }
        "status.detail" => svc.status_detail(viewer, s(params, "status_id")?).await?,
        "status.clear" => svc.status_clear(viewer, s(params, "status_id")?)?,
        "status.background.save" => {
            svc.status_background_save(viewer, s(params, "media_id")?)
                .await?
        }
        "status.background.get" => svc.status_background_get(viewer)?,
        "status.react" => svc.status_react(viewer, s(params, "status_id")?).await?,
        // status.sweep 是服务端维护动作（到期状态批量失效/撤收藏/写审计），不能由普通
        // 会话用户经通用动作面触发（#654 HIGH content）。管理员/内部调用由 server 挂载层
        // （content_mount）的 x-admin-token 闸门放行后直接调
        // [`Content::status_sweep_expired`]；任何经本 dispatch 的调用一律拒绝。
        "status.sweep" => {
            return Err(ContentError::Forbidden(
                "status.sweep 仅管理员/服务端内部可触发".into(),
            ));
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

/// 通知收件箱动作（列表/已读）。
async fn dispatch_notifications(
    svc: &Content,
    action: &str,
    params: &Value,
    viewer: &str,
) -> Result<Option<Value>> {
    let out = match action {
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
        _ => return Ok(None),
    };
    Ok(Some(out))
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
    "channel.comments",
    "channel.comment.delete",
    "channel.report",
    "channel.review",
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
