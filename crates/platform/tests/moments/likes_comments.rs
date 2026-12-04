//! likes_comments：由 crates/platform/tests/moments.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：点赞幂等/评论树/校验/删除规则。

use super::*;

#[tokio::test]
async fn likes_are_idempotent_and_reversible() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let req_id = befriend(&app, &at, &bob).await;
    call(
        &app,
        req(
            "POST",
            &format!("/api/friends/requests/{req_id}/accept"),
            None,
            Some(&bt),
        ),
    )
    .await;

    let (_, body) = publish(&app, &at, json!({"text": "like me"})).await;
    let id = body["moment_id"].as_str().unwrap().to_string();

    let (status, first) = call(
        &app,
        req("POST", &format!("/api/moments/{id}/likes"), None, Some(&bt)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["added"].as_bool(), Some(true));

    // A1: a second like is still a 200 but adds nothing
    let (status, second) = call(
        &app,
        req("POST", &format!("/api/moments/{id}/likes"), None, Some(&bt)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "idempotent");
    assert_eq!(second["added"].as_bool(), Some(false));

    let (_, d) = detail(&app, &at, &id).await;
    assert_eq!(d["like_count"].as_i64(), Some(1), "still one like");
    assert_eq!(d["likes"].as_array().unwrap().as_slice(), &[json!(bob)]);

    let (_, removed) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/moments/{id}/likes"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(removed["removed"].as_bool(), Some(true));
    let (_, d) = detail(&app, &at, &id).await;
    assert_eq!(d["like_count"].as_i64(), Some(0));
    // unliking when not liked is a no-op, not an error
    let (_, again) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/moments/{id}/likes"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(again["removed"].as_bool(), Some(false));
}

#[tokio::test]
async fn comment_tree_links_replies_to_their_parent() {
    let (_st, app) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_carol, _ct) = signup(&app, "carol").await;
    let req_id = befriend(&app, &at, &bob).await;
    call(
        &app,
        req(
            "POST",
            &format!("/api/friends/requests/{req_id}/accept"),
            None,
            Some(&bt),
        ),
    )
    .await;

    let (_, body) = publish(&app, &at, json!({"text": "questions?"})).await;
    let id = body["moment_id"].as_str().unwrap().to_string();

    let (_, top) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{id}/comments"),
            Some(json!({"text": "first"})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(
        top["comment_id"].as_str().map(|s| !s.is_empty()),
        Some(true)
    );
    let top_id = top["comment_id"].as_str().unwrap().to_string();

    let (_, reply) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{id}/comments"),
            Some(json!({"text": "in reply", "reply_to_comment_id": top_id})),
            Some(&at),
        ),
    )
    .await;
    let reply_id = reply["comment_id"].as_str().unwrap().to_string();

    let (_, d) = detail(&app, &bt, &id).await;
    let comments = d["comments"].as_array().unwrap();
    assert_eq!(comments.len(), 2);
    assert_eq!(d["comment_count"].as_i64(), Some(2));
    // adjacency list: the tree is the reply_to links
    assert_eq!(comments[0]["reply_to"].as_str().unwrap(), "");
    assert_eq!(comments[1]["comment_id"].as_str().unwrap(), reply_id);
    assert_eq!(comments[1]["reply_to"].as_str().unwrap(), top_id);
    assert_eq!(
        comments[1]["reply_to_name"].as_str().unwrap(),
        "bob",
        "parent author for display"
    );
    assert_eq!(comments[1]["author"].as_str().unwrap(), alice);
}

#[tokio::test]
async fn comment_validation() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    let (_, body) = publish(&app, &at, json!({"text": "hi", "visibility": "public"})).await;
    let id = body["moment_id"].as_str().unwrap().to_string();

    // empty and over-long
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{id}/comments"),
            Some(json!({"text": "  "})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{id}/comments"),
            Some(json!({"text": "z".repeat(1_001)})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // A2: a reply must point at a comment on the same moment, not somewhere else
    let (_, other) = publish(&app, &at, json!({"text": "second", "visibility": "public"})).await;
    let other_id = other["moment_id"].as_str().unwrap().to_string();
    let (_, c1) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{other_id}/comments"),
            Some(json!({"text": "parent"})),
            Some(&bt),
        ),
    )
    .await;
    let foreign = c1["comment_id"].as_str().unwrap().to_string();
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{id}/comments"),
            Some(json!({"text": "cross-post reply", "reply_to_comment_id": foreign})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "reply must stay in its moment"
    );

    // a stranger cannot comment on a friends-only moment at all
    let (_, hidden) = publish(&app, &at, json!({"text": "friends only"})).await;
    let hidden_id = hidden["moment_id"].as_str().unwrap().to_string();
    let (_carol, ct) = signup(&app, "carol2").await;
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{hidden_id}/comments"),
            Some(json!({"text": "hi"})),
            Some(&ct),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "invisible moment has no comment thread"
    );
}

#[tokio::test]
async fn only_the_author_may_delete() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    let (_, body) = publish(&app, &at, json!({"text": "mine", "visibility": "public"})).await;
    let id = body["moment_id"].as_str().unwrap().to_string();

    // A2: forging a delete against someone else's moment id.
    // 越权删除必须与"不存在"**同形**（404，不是 403）：403 等于告诉探测者
    // "这个 id 确实是一条别人的动态"，动态 id 就成了可枚举资源。
    let (status, body) = call(
        &app,
        req("DELETE", &format!("/api/moments/{id}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(
        body["error"].as_str(),
        Some("no such moment"),
        "越权与不存在返回同一形状"
    );
    assert_eq!(
        detail(&app, &at, &id).await.0,
        StatusCode::OK,
        "still there"
    );

    let (status, _) = call(
        &app,
        req("DELETE", &format!("/api/moments/{id}"), None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        detail(&app, &at, &id).await.0,
        StatusCode::NOT_FOUND,
        "gone for the author"
    );
    assert_eq!(
        detail(&app, &bt, &id).await.0,
        StatusCode::NOT_FOUND,
        "and for everyone"
    );
    // a second delete is not a surprise error
    let (status, _) = call(
        &app,
        req("DELETE", &format!("/api/moments/{id}"), None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let my_feed = feed(&app, &at, "?since=0").await;
    assert!(
        my_feed["moments"].as_array().unwrap().is_empty(),
        "deleted rows leave the feed"
    );
}

/// 删评论：评论作者可删自己的，动态作者可删任何人的，第三人不行。
#[tokio::test]
async fn comment_deletion_follows_the_wechat_rule() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, ct) = signup(&app, "carol").await;
    for (uid, tok) in [(&bob, &bt), (&carol, &ct)] {
        let req_id = befriend(&app, &at, uid).await;
        call(
            &app,
            req(
                "POST",
                &format!("/api/friends/requests/{req_id}/accept"),
                None,
                Some(tok),
            ),
        )
        .await;
    }

    let (_, body) = publish(&app, &at, json!({"text": "动态"})).await;
    let moment_id = body["moment_id"].as_str().unwrap().to_string();

    let mut comment_ids = Vec::new();
    for text in ["bob 的评论", "又一条", "第三条"] {
        let (status, body) = call(
            &app,
            req(
                "POST",
                &format!("/api/moments/{moment_id}/comments"),
                Some(json!({"text": text})),
                Some(&bt),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        comment_ids.push(body["comment_id"].as_str().unwrap().to_string());
    }

    // 1) 评论作者删自己的
    let status = call(
        &app,
        req(
            "DELETE",
            &format!("/api/moments/{moment_id}/comments/{}", comment_ids[0]),
            None,
            Some(&bt),
        ),
    )
    .await
    .0;
    assert_eq!(status, StatusCode::NO_CONTENT, "评论作者应当能删自己的");

    // 2) 动态作者删别人的
    let status = call(
        &app,
        req(
            "DELETE",
            &format!("/api/moments/{moment_id}/comments/{}", comment_ids[1]),
            None,
            Some(&at),
        ),
    )
    .await
    .0;
    assert_eq!(status, StatusCode::NO_CONTENT, "动态作者应当能删别人的");

    // 3) 第三人不行（carol 既不是评论作者也不是动态作者）
    let status = call(
        &app,
        req(
            "DELETE",
            &format!("/api/moments/{moment_id}/comments/{}", comment_ids[2]),
            None,
            Some(&ct),
        ),
    )
    .await
    .0;
    assert_eq!(status, StatusCode::NOT_FOUND, "第三人删不了");

    // 删掉的从详情里消失，剩下的还在
    let (status, body) = detail(&app, &at, &moment_id).await;
    assert_eq!(status, StatusCode::OK);
    let texts: Vec<&str> = body["comments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str())
        .collect();
    assert_eq!(texts, vec!["第三条"], "只该剩下没被删的那条：{body}");
}

/// 删评论后 feed 的评论计数要跟着降——计数是 `deleted = 0` 的子查询，
/// 所以这条同时验证了"软删除"没有留下幽灵计数。
#[tokio::test]
async fn deleting_a_comment_lowers_the_feed_count() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;

    let (_, body) = publish(&app, &at, json!({"text": "计数"})).await;
    let moment_id = body["moment_id"].as_str().unwrap().to_string();

    let mut ids = Vec::new();
    for i in 0..3 {
        let (_, body) = call(
            &app,
            req(
                "POST",
                &format!("/api/moments/{moment_id}/comments"),
                Some(json!({"text": format!("c{i}")})),
                Some(&at),
            ),
        )
        .await;
        ids.push(body["comment_id"].as_str().unwrap().to_string());
    }

    let count = |feed_body: &serde_json::Value| -> i64 {
        feed_body["moments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["moment_id"].as_str() == Some(moment_id.as_str()))
            .expect("moment in feed")["comment_count"]
            .as_i64()
            .unwrap()
    };
    assert_eq!(count(&feed(&app, &at, "").await), 3);

    let status = call(
        &app,
        req(
            "DELETE",
            &format!("/api/moments/{moment_id}/comments/{}", ids[0]),
            None,
            Some(&at),
        ),
    )
    .await
    .0;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(count(&feed(&app, &at, "").await), 2);
}
