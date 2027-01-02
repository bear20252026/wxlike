//! 第三轮自查修复的真 PG 集成测试（issue #682 PR2.5）。
//!
//! 独立文件以避免 `postgres_content_dispatch.rs` 越过测试文件 1200 行硬线；
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（CI `postgres_content_*.rs` glob 自动发现）。
//! 覆盖：
//! * B1 official.article.create 写 IDOR（非 owner 持他人 publisher_id → 403 且零行）；
//! * B2 moment.publish 缺省 friends、groups 必须带 audience_group、响应补 moment_id；
//! * B3 channel.feed 拉黑过滤、detail 不泄漏 play_url、非法 mode 400；
//! * N1① moment.comment.delete 允许朋友圈作者删除他人评论。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde_json::{json, Value};
use wxlike_content::pg_dispatch::PgContentDispatcher;
use wxlike_content::{ContentError, ContentReportPort, MediaGate, PgContentStore, RelationGraph};

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn unique_tag() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pgr3-{}-{nanos}", std::process::id())
}

async fn connect() -> Option<(PgContentStore, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let content = PgContentStore::open(&url)
        .await
        .expect("connect content store");
    Some((content, tag))
}

/// 仅清理本文件四个用例写入的表（按 tag 前缀；best-effort 显式 eprintln，不静默吞错）。
async fn cleanup(content: &PgContentStore, tag: &str) {
    let pool = content.pool();
    let like = format!("{tag}%");
    let statements = [
        "DELETE FROM content.articles WHERE author_id LIKE $1",
        "DELETE FROM content.publishers WHERE owner_id LIKE $1",
        "DELETE FROM content.moment_comments WHERE moment_id IN (SELECT id FROM content.moments WHERE author_id LIKE $1)",
        "DELETE FROM content.moments WHERE author_id LIKE $1",
        "DELETE FROM content.video_likes WHERE video_id IN (SELECT id FROM content.video_posts WHERE author_id LIKE $1)",
        "DELETE FROM content.video_follows WHERE creator_id IN (SELECT id FROM content.video_posts WHERE author_id LIKE $1) OR user_id LIKE $1",
        "DELETE FROM content.video_posts WHERE author_id LIKE $1",
    ];
    for sql in statements {
        if let Err(e) = sqlx::query(sql).bind(&like).execute(pool).await {
            eprintln!("cleanup [{tag}] failed for `{sql}`: {e}");
        }
    }
}

struct AllowRelations;
#[async_trait]
impl RelationGraph for AllowRelations {
    async fn is_friend(&self, _a: &str, _b: &str) -> bool {
        true
    }
    async fn friend_group(&self, _owner: &str, _friend: &str) -> Option<String> {
        None
    }
    async fn blocked_either(&self, _a: &str, _b: &str) -> bool {
        false
    }
}

struct DenyRelations;
#[async_trait]
impl RelationGraph for DenyRelations {
    async fn is_friend(&self, _a: &str, _b: &str) -> bool {
        false
    }
    async fn friend_group(&self, _owner: &str, _friend: &str) -> Option<String> {
        None
    }
    async fn blocked_either(&self, _a: &str, _b: &str) -> bool {
        false
    }
}

struct BlockRelations {
    blocked_viewer: String,
    blocked_author: String,
}
#[async_trait]
impl RelationGraph for BlockRelations {
    async fn is_friend(&self, _a: &str, _b: &str) -> bool {
        false
    }
    async fn friend_group(&self, _a: &str, _b: &str) -> Option<String> {
        None
    }
    async fn blocked_either(&self, a: &str, b: &str) -> bool {
        (a == self.blocked_viewer && b == self.blocked_author)
            || (a == self.blocked_author && b == self.blocked_viewer)
    }
}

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

struct NoopReports;
#[async_trait]
impl ContentReportPort for NoopReports {
    async fn create_report(
        &self,
        _reporter: &str,
        _target_kind: &str,
        _target_id: &str,
        _reason: &str,
        _detail: &str,
    ) -> Result<Value, ContentError> {
        Ok(json!({ "ticket_id": "pgr3-ticket", "state": "open" }))
    }
}

fn content_dispatcher(
    content: &PgContentStore,
    relations: Arc<dyn RelationGraph>,
) -> PgContentDispatcher {
    PgContentDispatcher::new(
        content.clone(),
        relations,
        Arc::new(AllowMedia),
        Arc::new(NoopReports),
    )
}

/// B1：official.article.create 写 IDOR——非 owner 持他人 publisher_id 发文必须 403 且零行。
#[tokio::test]
async fn postgres_article_create_publisher_owner_idor() {
    let Some((content, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 article 写 IDOR 测试");
        return;
    };
    let owner = tag.clone();
    let other = format!("other-{tag}");
    let publisher = content
        .create_publisher(&owner, &format!("{tag}-pub"), "")
        .await
        .expect("seed publisher");
    let disp = content_dispatcher(&content, Arc::new(AllowRelations));

    for publish in [false, true] {
        let err = disp
            .dispatch(
                "official.article.create",
                &json!({
                    "publisher_id": publisher.id, "title": "越权", "doc": "{}",
                    "body_html": "<p>x</p>", "publish": publish
                }),
                &other,
            )
            .await
            .expect_err("非 owner 发文必须拒绝");
        assert_eq!(err.status(), 403, "publish={publish} 非 owner 必须 403");
    }
    let leaked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM content.articles WHERE publisher_id=$1 AND author_id=$2",
    )
    .bind(&publisher.id)
    .bind(&other)
    .fetch_one(content.pool())
    .await
    .unwrap_or(0);
    assert_eq!(leaked, 0, "越权发文不得落库");

    let ok = disp
        .dispatch(
            "official.article.create",
            &json!({
                "publisher_id": publisher.id, "title": "合法", "doc": "{}",
                "body_html": "<p>x</p>", "publish": true
            }),
            &owner,
        )
        .await
        .expect("owner 本人发文应成功");
    assert!(ok["id"].as_str().is_some());

    cleanup(&content, &tag).await;
}

/// B2：moment.publish 缺省 friends（防默认泄露）、groups 必须带 audience_group、响应补 moment_id。
#[tokio::test]
async fn postgres_moment_publish_default_friends_and_groups_validation() {
    let Some((content, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 moment 默认可见性测试");
        return;
    };
    let owner = tag.clone();
    let stranger = format!("stranger-{tag}");
    let allow = content_dispatcher(&content, Arc::new(AllowRelations));
    let deny = content_dispatcher(&content, Arc::new(DenyRelations));

    let pubm = allow
        .dispatch("moment.publish", &json!({ "text": "默认可见性" }), &owner)
        .await
        .expect("默认发布应成功");
    let mid = pubm["moment_id"].as_str().expect("响应补 moment_id");
    assert_eq!(pubm["visibility"], "friends");
    assert!(pubm["created_at"].as_i64().is_some());
    let db_vis: String = sqlx::query_scalar("SELECT visibility FROM content.moments WHERE id=$1")
        .bind(mid)
        .fetch_one(content.pool())
        .await
        .expect("db row");
    assert_eq!(db_vis, "friends");

    let detail = deny
        .dispatch("moment.detail", &json!({ "moment_id": mid }), &stranger)
        .await
        .expect_err("陌生人不得看 friends 朋友圈");
    assert_eq!(detail.status(), 404);
    let feed = deny
        .dispatch("moment.feed", &json!({ "limit": 50 }), &stranger)
        .await
        .expect("feed 应返回");
    let ids: Vec<String> = feed["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .collect();
    assert!(
        !ids.contains(&mid.to_string()),
        "friends 朋友圈不得进陌生人 feed"
    );

    let bad = allow
        .dispatch(
            "moment.publish",
            &json!({ "text": "g", "visibility": "groups" }),
            &owner,
        )
        .await
        .expect_err("groups 缺 audience_group 必须 400");
    assert_eq!(bad.status(), 400);
    let groups = allow
        .dispatch(
            "moment.publish",
            &json!({ "text": "g2", "visibility": "groups", "audience_group": "g1" }),
            &owner,
        )
        .await
        .expect("groups 带 audience_group 应成功");
    assert_eq!(groups["visibility"], "groups");

    cleanup(&content, &tag).await;
}

/// B3：channel feed 拉黑过滤、detail 不泄漏 play_url、非法 mode 400。
#[tokio::test]
async fn postgres_channel_feed_block_filter_and_no_play_url() {
    let Some((content, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 channel feed/play_url 测试");
        return;
    };
    let owner = tag.clone();
    let blocked = format!("blocked-{tag}");
    let vid = content
        .publish_video(
            &owner,
            &format!("{tag}-m"),
            "cap",
            "http://secret-play",
            1000,
        )
        .await
        .expect("seed video");
    let allow = content_dispatcher(&content, Arc::new(AllowRelations));
    let block = content_dispatcher(
        &content,
        Arc::new(BlockRelations {
            blocked_viewer: blocked.clone(),
            blocked_author: owner.clone(),
        }),
    );

    let feed = block
        .dispatch(
            "channel.feed",
            &json!({ "mode": "hot", "limit": 50 }),
            &blocked,
        )
        .await
        .expect("feed 应返回");
    let ids: Vec<String> = feed["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|v| v["id"].as_str().map(str::to_string))
        .collect();
    assert!(!ids.contains(&vid.id), "被拉黑作者视频不得进 feed");

    let det = allow
        .dispatch("channel.detail", &json!({ "video_id": vid.id }), &owner)
        .await
        .expect("owner detail 应成功");
    assert!(det.get("play_url").is_none(), "detail 不得泄漏 play_url");
    assert!(det.get("my_liked").is_some(), "detail 应带 my_liked");
    assert!(
        det.get("my_following_creator").is_some(),
        "detail 应带 my_following_creator"
    );

    let bad = allow
        .dispatch("channel.feed", &json!({ "mode": "bogus" }), &owner)
        .await
        .expect_err("非法 mode 必须 400");
    assert_eq!(bad.status(), 400);

    cleanup(&content, &tag).await;
}

/// N1①：moment.comment.delete 允许朋友圈作者删除他人评论（对齐 SQLite）。
#[tokio::test]
async fn postgres_moment_comment_delete_by_moment_author() {
    let Some((content, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 moment 作者删评论测试");
        return;
    };
    let owner = tag.clone();
    let commenter = format!("commenter-{tag}");
    let allow = content_dispatcher(&content, Arc::new(AllowRelations));

    let m = allow
        .dispatch(
            "moment.publish",
            &json!({ "text": "m", "visibility": "public" }),
            &owner,
        )
        .await
        .expect("publish moment");
    let mid = m["id"].as_str().expect("mid");
    let c = allow
        .dispatch(
            "moment.comment",
            &json!({ "moment_id": mid, "text": "评论" }),
            &commenter,
        )
        .await
        .expect("comment");
    let cid = c["id"].as_str().expect("cid");

    let del = allow
        .dispatch(
            "moment.comment.delete",
            &json!({ "moment_id": mid, "comment_id": cid }),
            &owner,
        )
        .await
        .expect("朋友圈作者应能删除他人评论");
    assert_eq!(del["deleted"], true);
    let state: String = sqlx::query_scalar("SELECT state FROM content.moment_comments WHERE id=$1")
        .bind(cid)
        .fetch_one(content.pool())
        .await
        .expect("comment row");
    assert_eq!(state, "deleted");

    cleanup(&content, &tag).await;
}
