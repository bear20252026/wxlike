//! #682 PR2.2 parity 行为测试：旧平台 64 路由中补齐的 content 动作面。
//!
//! 覆盖：
//! * `channel.comments`（旧 `GET /api/videos/{id}/comments`）列表/分页；
//! * `channel.comment.delete`（旧 `DELETE /api/videos/{id}/comments/{comment_id}`）软删与权限；
//! * `channel.report` / `moment.report`（旧视频/朋友圈举报）经可注入举报端口落工单；
//! * `channel.review` 诚实 501（审核状态机/admin gate 留 PR2.4，不伪造成功）；
//! * 新动作已登记进 `CONTENT_ACTIONS`。
//!
//! 全部走公开 API + 内存 SQLite，不依赖内部实现；PG 仓储动作面随 PR2.4 PG mount 补齐
//! （当前 `dispatch` 仅接 SQLite `Content`，PG 仓储尚未接 server mount）。

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use wxlike_content::{
    dispatch, Content, ContentError, ContentReportPort, DenyRelations, MediaGate,
    NoopFavoriteRevoke, CONTENT_ACTIONS,
};

/// 测试用媒体闸：本人上传 + 转码成功（视频发布唯一门禁）。
struct AllowMedia;

#[async_trait]
impl MediaGate for AllowMedia {
    async fn owns_uploaded(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
    async fn transcode_succeeded(&self, _media_id: &str) -> bool {
        true
    }
    async fn image_owned(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
}

/// 可注入举报端口：`fail=true` 时模拟后端故障（必须映射 500，而非 404/成功）。
struct MockReport {
    fail: bool,
}

#[async_trait]
impl ContentReportPort for MockReport {
    async fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: &str,
        detail: &str,
    ) -> wxlike_content::Result<Value> {
        if self.fail {
            return Err(ContentError::Internal("report backend down".into()));
        }
        Ok(json!({
            "ticket_id": "ticket-1",
            "reporter": reporter,
            "target_kind": target_kind,
            "target_id": target_id,
            "reason": reason,
            "detail": detail,
            "state": "open",
        }))
    }
}

fn video_svc(report: Option<Arc<dyn ContentReportPort>>) -> Content {
    let content = Content::open_with_ports(
        None,
        Arc::new(DenyRelations),
        Arc::new(AllowMedia),
        Arc::new(NoopFavoriteRevoke),
    )
    .expect("in-memory content with ports");
    match report {
        Some(port) => content.with_report_port(port),
        None => content,
    }
}

async fn publish_video(c: &Content, author: &str) -> String {
    c.video_publish(author, "media-1", "caption", 1000)
        .await
        .expect("publish video")["video_id"]
        .as_str()
        .expect("video_id")
        .to_string()
}

async fn publish_public_moment(c: &Content, author: &str) -> String {
    c.moment_publish(author, &json!({"text": "hello", "visibility": "public"}))
        .await
        .expect("publish moment")["moment_id"]
        .as_str()
        .expect("moment_id")
        .to_string()
}

#[tokio::test]
async fn channel_comments_list_and_soft_delete() {
    let c = video_svc(None);
    let vid = publish_video(&c, "alice").await;

    let cid = c
        .video_comment("bob", &vid, "nice video", None)
        .await
        .expect("comment")["comment_id"]
        .as_str()
        .expect("comment_id")
        .to_string();

    // 列表：公开视频对陌生人可见，返回评论与 next_cursor。
    let listed = c
        .video_comments_list("carol", &vid, None, 20)
        .await
        .expect("list comments");
    assert_eq!(listed["items"].as_array().map(|a| a.len()), Some(1));
    assert_eq!(listed["items"][0]["id"], cid);
    // 复合游标 `created_at:id`（可还原，同毫秒跨页不丢/重）；空页才为 null。
    let cursor = listed["next_cursor"]
        .as_str()
        .expect("next_cursor 为复合字符串");
    let (cursor_ts, cursor_id) = cursor
        .split_once(':')
        .expect("cursor 必须是 created_at:id 形状");
    assert_eq!(cursor_id, cid);
    assert_eq!(
        cursor_ts.parse::<i64>().ok(),
        listed["items"][0]["created_at"].as_i64(),
        "游标时间戳必须等于本页末条评论 created_at"
    );

    // 评论作者可软删；删除后列表为空。
    c.video_comment_delete("bob", &vid, &cid)
        .expect("author deletes own comment");
    let after = c.video_comments_list("bob", &vid, None, 20).await.unwrap();
    assert_eq!(after["items"].as_array().map(|a| a.len()), Some(0));

    // 重复删除 → 404（防探测，不返回成功）。
    assert!(matches!(
        c.video_comment_delete("bob", &vid, &cid),
        Err(ContentError::NotFound(_))
    ));
}

#[tokio::test]
async fn channel_comment_delete_authorization() {
    let c = video_svc(None);
    let vid = publish_video(&c, "alice").await;
    let cid = c
        .video_comment("bob", &vid, "comment by bob", None)
        .await
        .expect("comment")["comment_id"]
        .as_str()
        .expect("comment_id")
        .to_string();

    // 既非视频作者也非评论作者 → 403。
    assert!(matches!(
        c.video_comment_delete("carol", &vid, &cid),
        Err(ContentError::Forbidden(_))
    ));

    // 视频作者可删他人评论（旧语义：视频作者或评论作者均可删）。
    c.video_comment_delete("alice", &vid, &cid)
        .expect("video author deletes comment");
}

#[tokio::test]
async fn channel_comments_missing_video_is_404() {
    let c = video_svc(None);
    assert!(matches!(
        c.video_comments_list("bob", "vid-missing", None, 20).await,
        Err(ContentError::NotFound(_))
    ));
}

#[tokio::test]
async fn channel_report_and_moment_report_use_injected_port() {
    let c = video_svc(Some(Arc::new(MockReport { fail: false })));
    let vid = publish_video(&c, "alice").await;
    let mid = publish_public_moment(&c, "alice").await;

    // 经 action dispatch 走 channel.report（旧 POST /api/videos/{id}/report）。
    let out = dispatch(
        &c,
        "channel.report",
        &json!({"video_id": vid, "reason": "spam", "detail": "x"}),
        "bob",
    )
    .await
    .expect("channel.report dispatch");
    assert_eq!(out["ticket_id"], "ticket-1");
    assert_eq!(out["target_kind"], "video");

    // moment.report（旧朋友圈举报）。
    let out = dispatch(
        &c,
        "moment.report",
        &json!({"moment_id": mid, "reason": "abuse"}),
        "bob",
    )
    .await
    .expect("moment.report dispatch");
    assert_eq!(out["target_kind"], "moment");

    // 不可见/不存在对象 → 404 防探测，且不调用端口（这里用成功端口也应先被拦）。
    let missing = dispatch(
        &c,
        "channel.report",
        &json!({"video_id": "vid-nope", "reason": "spam"}),
        "bob",
    )
    .await;
    assert!(matches!(missing, Err(ContentError::NotFound(_))));
}

#[tokio::test]
async fn report_backend_failure_is_500_not_404_or_success() {
    let c = video_svc(Some(Arc::new(MockReport { fail: true })));
    let vid = publish_video(&c, "alice").await;
    let err = dispatch(
        &c,
        "channel.report",
        &json!({"video_id": vid, "reason": "spam"}),
        "bob",
    )
    .await
    .expect_err("backend failure must propagate");
    assert!(matches!(err, ContentError::Internal(_)));
    assert_eq!(err.status(), 500);
}

#[tokio::test]
async fn report_without_port_is_honest_501() {
    let c = video_svc(None);
    let vid = publish_video(&c, "alice").await;
    let err = dispatch(
        &c,
        "channel.report",
        &json!({"video_id": vid, "reason": "spam"}),
        "bob",
    )
    .await
    .expect_err("no port => not implemented");
    assert!(matches!(err, ContentError::NotImplemented(_)));
    assert_eq!(err.status(), 501);
}

#[tokio::test]
async fn channel_review_is_honest_501_without_fake_success() {
    let c = video_svc(None);
    let vid = publish_video(&c, "alice").await;
    let err = dispatch(
        &c,
        "channel.review",
        &json!({"video_id": vid, "action": "publish"}),
        "admin",
    )
    .await
    .expect_err("review not migrated => 501");
    assert!(matches!(err, ContentError::NotImplemented(_)));
    assert_eq!(err.status(), 501);
}

#[test]
fn new_actions_registered_in_content_actions() {
    for action in [
        "channel.comments",
        "channel.comment.delete",
        "channel.report",
        "channel.review",
        "moment.report",
    ] {
        assert!(
            CONTENT_ACTIONS.contains(&action),
            "missing registered action: {action}"
        );
    }
}
