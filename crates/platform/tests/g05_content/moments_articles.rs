//! moments_articles：由 g05_content.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

// ---------------------------------------------------------------------------
// G05-01 朋友圈
// ---------------------------------------------------------------------------

#[tokio::test]
async fn moments_group_visibility_block_like_and_delete_index() {
    let (st, app) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, ct) = signup(&app, "carol").await;
    befriend(&app, &at, &bob, &bt).await;
    befriend(&app, &at, &carol, &ct).await;
    st.db()
        .lock()
        .expect("db lock")
        .execute(
            "UPDATE friends SET friend_group = 'close' WHERE user_id = ?1 AND friend_id = ?2",
            params![alice, bob],
        )
        .unwrap();

    // 草稿：先保存、列表可见、发布时删除。
    let draft = ok(
        &app,
        req(
            "POST",
            "/api/moments/drafts",
            Some(json!({"text": "draft body", "visibility": "groups", "audience_group": "close"})),
            Some(&at),
        ),
    )
    .await;
    let draft_id = draft["draft_id"].as_str().unwrap();
    let drafts = ok(&app, req("GET", "/api/moments/drafts", None, Some(&at))).await;
    assert_eq!(drafts["drafts"].as_array().unwrap().len(), 1);

    let body = ok(
        &app,
        req(
            "POST",
            "/api/moments",
            Some(json!({
                "text": "alpha group update",
                "visibility": "groups",
                "audience_group": "close",
                "draft_id": draft_id
            })),
            Some(&at),
        ),
    )
    .await;
    let moment = body["moment_id"].as_str().unwrap().to_string();
    let drafts = ok(&app, req("GET", "/api/moments/drafts", None, Some(&at))).await;
    assert!(drafts["drafts"].as_array().unwrap().is_empty());

    // 分组可见矩阵
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/moments/{moment}"), None, Some(&bt))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/moments/{moment}"), None, Some(&ct))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // 拉黑立即失效
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/moments/{moment}"), None, Some(&bt))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;

    // 重复点赞幂等，计数来自投影
    let first = ok(
        &app,
        req(
            "POST",
            &format!("/api/moments/{moment}/likes"),
            None,
            Some(&bt),
        ),
    )
    .await;
    let second = ok(
        &app,
        req(
            "POST",
            &format!("/api/moments/{moment}/likes"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(first["added"], true);
    assert_eq!(second["added"], false);
    let d = ok(
        &app,
        req("GET", &format!("/api/moments/{moment}"), None, Some(&at)),
    )
    .await;
    assert_eq!(d["like_count"], 1);

    // 评论层级上限：顶层 -> 回复 -> 再回复，第四层拒绝
    let c1 = ok(
        &app,
        req(
            "POST",
            &format!("/api/moments/{moment}/comments"),
            Some(json!({"text": "top"})),
            Some(&bt),
        ),
    )
    .await;
    let c2 = ok(
        &app,
        req(
            "POST",
            &format!("/api/moments/{moment}/comments"),
            Some(json!({"text": "reply", "reply_to_comment_id": c1["comment_id"]})),
            Some(&at),
        ),
    )
    .await;
    let c3 = ok(
        &app,
        req(
            "POST",
            &format!("/api/moments/{moment}/comments"),
            Some(json!({"text": "deep", "reply_to_comment_id": c2["comment_id"]})),
            Some(&bt),
        ),
    )
    .await;
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{moment}/comments"),
            Some(json!({"text": "too deep", "reply_to_comment_id": c3["comment_id"]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // 收藏该朋友圈，然后删帖：索引消失、收藏撤权、附件引用清理
    let fav = ok(
        &app,
        req(
            "POST",
            "/api/favorites/objects",
            Some(json!({"kind": "moment", "id": moment})),
            Some(&at),
        ),
    )
    .await;
    let fav_id = fav["id"].as_str().unwrap();
    let hits = ok(
        &app,
        req(
            "GET",
            "/api/search/content?q=alpha%20group",
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(hits["items"].as_array().unwrap().len(), 1, "{hits}");

    ok(
        &app,
        req("DELETE", &format!("/api/moments/{moment}"), None, Some(&at)),
    )
    .await;
    let hits = ok(
        &app,
        req(
            "GET",
            "/api/search/content?q=alpha%20group",
            None,
            Some(&bt),
        ),
    )
    .await;
    assert!(
        hits["items"].as_array().unwrap().is_empty(),
        "deleted must not resurface"
    );
    let fav = ok(
        &app,
        req("GET", &format!("/api/favorites/{fav_id}"), None, Some(&at)),
    )
    .await;
    assert_eq!(fav["revoked"], true);
    assert_eq!(fav["text"], "");
    let refs: i64 = st
        .db()
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT COUNT(*) FROM content_media_refs WHERE ref_id = ?1",
            params![moment],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(refs, 0);
}

#[tokio::test]
async fn moment_report_lands_in_moderation_queue() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    let body = ok(
        &app,
        req(
            "POST",
            "/api/moments",
            Some(json!({"text": "public post", "visibility": "public"})),
            Some(&at),
        ),
    )
    .await;
    let id = body["moment_id"].as_str().unwrap();
    let report = ok(
        &app,
        req(
            "POST",
            &format!("/api/moments/{id}/report"),
            Some(json!({"reason": "spam"})),
            Some(&bt),
        ),
    )
    .await;
    assert!(!report["report_id"].as_str().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// G05-02 公众号与文章
// ---------------------------------------------------------------------------

#[tokio::test]
async fn articles_subscription_reading_reactions_and_versioning() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    let publisher = ok(
        &app,
        req(
            "POST",
            "/api/publishers",
            Some(json!({"name": "Alice Daily", "bio": "notes"})),
            Some(&at),
        ),
    )
    .await;
    let pid = publisher["id"].as_str().unwrap();

    // 恶意链接/HTML 在渲染层就被拒绝
    let bad = call(
        &app,
        req(
            "POST",
            "/api/articles",
            Some(json!({
                "title": "bad",
                "publish": true,
                "doc": {"blocks": [
                    {"type": "paragraph", "spans": [{"text": "<b>hi</b>"}]},
                    {"type": "link", "text": "x", "href": "javascript:alert(1)"}
                ]}
            })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(bad.0, StatusCode::UNPROCESSABLE_ENTITY);

    // 关注 + 未读游标
    ok(
        &app,
        req(
            "POST",
            &format!("/api/publishers/{pid}/follow"),
            None,
            Some(&bt),
        ),
    )
    .await;
    let article = ok(
        &app,
        req(
            "POST",
            "/api/articles",
            Some(json!({
                "publisher_id": pid,
                "title": "hello readers",
                "publish": true,
                "doc": {"blocks": [
                    {"type": "heading", "level": 1, "spans": [{"text": "Title"}]},
                    {"type": "paragraph", "spans": [
                        {"text": "<script>alert(1)</script>", "bold": true}
                    ]}
                ]}
            })),
            Some(&at),
        ),
    )
    .await;
    let aid = article["id"].as_str().unwrap();
    let html = article["html"].as_str().unwrap();
    assert!(
        html.contains("&lt;script&gt;"),
        "server renders escaped html: {html}"
    );
    assert!(!html.contains("<script>"));

    let pub_view = ok(
        &app,
        req("GET", &format!("/api/publishers/{pid}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(pub_view["unread"], 1);
    let read = ok(
        &app,
        req(
            "POST",
            &format!("/api/articles/{aid}/read"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(read["unread"], 0);

    // 在看是独立动作且可切换
    let r1 = ok(
        &app,
        req(
            "POST",
            &format!("/api/articles/{aid}/react"),
            Some(json!({"kind": "wow"})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(r1["active"], true);
    assert_eq!(r1["counts"]["wow"], 1);
    let r2 = ok(
        &app,
        req(
            "POST",
            &format!("/api/articles/{aid}/react"),
            Some(json!({"kind": "wow"})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(r2["active"], false);

    // 草稿只有作者可见
    let draft = ok(
        &app,
        req(
            "POST",
            "/api/articles",
            Some(json!({
                "title": "draft",
                "publish": false,
                "doc": {"blocks": [{"type": "paragraph", "spans": [{"text": "wip"}]}]}
            })),
            Some(&at),
        ),
    )
    .await;
    let did = draft["id"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/articles/{did}"), None, Some(&bt))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // 版本冲突：旧版本不得静默覆盖
    let updated = ok(
        &app,
        req(
            "PUT",
            &format!("/api/articles/{aid}"),
            Some(json!({
                "title": "hello readers v2",
                "expected_version": 1,
                "doc": {"blocks": [{"type": "paragraph", "spans": [{"text": "v2"}]}]}
            })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(updated["version"], 2);
    let conflict = call(
        &app,
        req(
            "PUT",
            &format!("/api/articles/{aid}"),
            Some(json!({
                "title": "stale",
                "expected_version": 1,
                "doc": {"blocks": [{"type": "paragraph", "spans": [{"text": "stale"}]}]}
            })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(conflict.0, StatusCode::CONFLICT);

    // 删除后检索不回流
    ok(
        &app,
        req("DELETE", &format!("/api/articles/{aid}"), None, Some(&at)),
    )
    .await;
    let hits = ok(
        &app,
        req("GET", "/api/search/content?q=hello", None, Some(&bt)),
    )
    .await;
    assert!(hits["items"].as_array().unwrap().is_empty(), "{hits}");
}
