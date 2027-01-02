//! #544 跨边界质量治理 · content 域自然重构的行为回归测试。
//!
//! 只验证重构后可观察行为（可见性裁决、发布/更新、状态事务、候选查询、dispatch 路由），
//! 不依赖内部实现。每个用例对应一个被抽取的领域步骤，注入错误行为时测试应变红。

use serde_json::json;
use wxlike_content::{dispatch, Content, ContentError};

fn svc() -> Content {
    Content::in_memory().expect("in-memory content store")
}

async fn publish_moment(c: &Content, viewer: &str, text: &str, visibility: &str) -> String {
    c.moment_publish(viewer, &json!({"text": text, "visibility": visibility}))
        .await
        .expect("publish moment")["moment_id"]
        .as_str()
        .expect("moment_id")
        .to_string()
}

fn publish_article(c: &Content, viewer: &str, title: &str, publish: bool) -> String {
    c.publisher_create(viewer, "Pub", "bio")
        .expect("create publisher");
    let doc = json!({"blocks": [{"type": "p", "text": "body"}]});
    c.article_create(viewer, None, title, &doc, publish)
        .expect("create article")["article_id"]
        .as_str()
        .expect("article_id")
        .to_string()
}

#[tokio::test]
async fn moment_publish_rejects_oversized_text_and_bad_visibility() {
    let c = svc();
    // 长度校验（>5000 字拒绝）；空文本/纯空白的拒绝由 legacy_platform_parity 的
    // legacy_moments_publish_validation_and_media_gate 覆盖。
    let oversized = "x".repeat(5001);
    let too_long = c
        .moment_publish("alice", &json!({"text": oversized, "visibility": "public"}))
        .await;
    assert!(
        matches!(too_long, Err(ContentError::BadInput(_))),
        "text over 5000 chars must be rejected"
    );
    let bad_vis = c
        .moment_publish("alice", &json!({"text": "hi", "visibility": "bogus"}))
        .await;
    assert!(
        matches!(bad_vis, Err(ContentError::BadInput(_))),
        "bad visibility must be rejected"
    );
    let groups_without_audience = c
        .moment_publish(
            "alice",
            &json!({"text": "hi", "visibility": "groups", "audience_group": "  "}),
        )
        .await;
    assert!(
        matches!(groups_without_audience, Err(ContentError::BadInput(_))),
        "groups visibility without audience_group must be rejected"
    );
}

#[tokio::test]
async fn moment_comment_validates_text_target_and_reply_parent() {
    let c = svc();
    let mid = publish_moment(&c, "alice", "hello", "public").await;

    let blank = c.moment_comment("bob", &mid, "   ", None).await;
    assert!(
        matches!(blank, Err(ContentError::BadInput(_))),
        "blank comment rejected"
    );

    let missing_moment = c.moment_comment("bob", "missing-moment", "hi", None).await;
    assert!(
        missing_moment.is_err(),
        "comment on missing moment fails closed"
    );

    let missing_parent = c
        .moment_comment("bob", &mid, "reply", Some("no-such-comment"))
        .await;
    assert!(missing_parent.is_err(), "reply to missing parent fails");

    let ok = c
        .moment_comment("bob", &mid, "nice", None)
        .await
        .expect("comment ok");
    assert_eq!(ok["comment_count"].as_i64(), Some(1));
}

#[tokio::test]
async fn article_draft_visibility_and_update_version() {
    let c = svc();
    let draft = publish_article(&c, "alice", "Draft", false);
    // 草稿：陌生人不可见，作者本人可见。
    assert!(!c.object_visible("bob", "article", &draft).await.unwrap());
    assert!(c.object_visible("alice", "article", &draft).await.unwrap());

    let published = publish_article(&c, "alice", "Pub", true);
    assert!(c
        .object_visible("bob", "article", &published)
        .await
        .unwrap());

    let doc = json!({"blocks": [{"type": "p", "text": "body2"}]});
    let updated = c
        .article_update("alice", &published, "Pub2", &doc, 1, true)
        .expect("update v2");
    assert_eq!(updated["version"].as_i64(), Some(2));

    // 乐观锁：仍以 expected_version=1 更新必须冲突。
    let conflict = c.article_update("alice", &published, "Pub3", &doc, 1, true);
    assert!(conflict.is_err(), "stale version must conflict");

    // 标题校验（抽取的 validate_article_title）。
    let bad_title = c.article_create("alice", None, "  ", &doc, true);
    assert!(matches!(bad_title, Err(ContentError::BadInput(_))));
}

#[tokio::test]
async fn status_set_clears_previous_active_and_is_searchable() {
    let c = svc();
    let first = c
        .status_set(
            "alice",
            &json!({"kind": "text", "text": "first", "audience": "public"}),
        )
        .await
        .expect("first status");
    let id1 = first["status_id"].as_str().unwrap().to_string();

    let second = c
        .status_set(
            "alice",
            &json!({"kind": "text", "text": "second", "audience": "public"}),
        )
        .await
        .expect("second status");
    let id2 = second["status_id"].as_str().unwrap().to_string();
    assert_ne!(id1, id2);

    // 同一 owner 旧 active 被原子置 cleared：旧状态不可见，新状态可见。
    assert!(!c.object_visible("bob", "status", &id1).await.unwrap());
    assert!(c.object_visible("bob", "status", &id2).await.unwrap());

    // statuses 候选查询臂（run_candidate_query 的 status 分支）能取到新状态。
    let hits = c
        .search_candidates("status", &[], None, i64::MAX, "\u{10ffff}", 10)
        .expect("status candidates");
    assert!(hits.iter().any(|(id, _)| id == &id2));

    // 非法类型 / 受众在写库前被拒。
    assert!(c
        .status_set("alice", &json!({"kind": "bogus", "text": "x"}))
        .await
        .is_err());
    assert!(c
        .status_set("alice", &json!({"kind": "text", "audience": "nope"}))
        .await
        .is_err());
}

#[tokio::test]
async fn object_visible_fails_closed_for_missing_and_unknown_kind() {
    let c = svc();
    assert!(!c.object_visible("bob", "moment", "nope").await.unwrap());
    assert!(!c.object_visible("bob", "article", "nope").await.unwrap());
    assert!(!c.object_visible("bob", "video", "nope").await.unwrap());
    assert!(!c.object_visible("bob", "status", "nope").await.unwrap());
    assert!(!c.object_visible("bob", "unknown", "nope").await.unwrap());
}

#[tokio::test]
async fn video_feed_rejects_bad_mode_and_returns_empty_shape() {
    let c = svc();
    assert!(c.video_feed("bob", "bogus", None, 10).await.is_err());

    let recommend = c
        .video_feed("bob", "recommend", None, 10)
        .await
        .expect("recommend feed");
    assert_eq!(recommend["items"].as_array().unwrap().len(), 0);
    assert_eq!(recommend["has_more"].as_bool(), Some(false));
    assert_eq!(recommend["ranking"].as_str(), Some("rule_time_desc_v1"));

    let follow = c
        .video_feed("bob", "follow", None, 10)
        .await
        .expect("follow feed");
    assert_eq!(follow["items"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn dispatch_routes_known_action_and_rejects_unknown() {
    let c = svc();
    let unknown = dispatch(&c, "no.such.action", &json!({}), "alice")
        .await
        .unwrap_err();
    assert!(unknown.to_string().contains("未注册的内容域动作"));

    // 已知动作进入对应分组：非法状态类型返回 BadInput，而不是“未注册”。
    let bad_status = dispatch(&c, "status.set", &json!({"kind": "bogus"}), "alice")
        .await
        .unwrap_err();
    assert!(matches!(bad_status, ContentError::BadInput(_)));
}
