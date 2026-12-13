//! @提及落库 + 增量拉取（`POST/GET /api/groups/{id}/mentions`）。
//!
//! 验收点：提及必须服务端落库并可在拉取时拿到，而不是前端本地高亮；
//! 非成员不能写/拉；被提及者必须是群成员；重复提交幂等；审计记录操作者。

use super::*;

#[tokio::test]
async fn mention_is_persisted_and_pulled_incrementally() {
    let (state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    // alice 发送消息后落库一条 @bob
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/mentions"),
            Some(json!({ "message_id": "msg-1", "user_ids": [bob] })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["inserted"], json!(1));

    // bob 增量拉取拿到
    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{id}/mentions?since_ms=0&limit=50"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["message_id"], json!("msg-1"));
    assert_eq!(items[0]["sender_id"], json!(alice));
    assert_eq!(items[0]["group_id"], json!(id));

    // alice 拉自己的提及为空（这条是发给 bob 的）
    let (_, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{id}/mentions?since_ms=0"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert!(body["items"].as_array().unwrap().is_empty());

    // 游标：since_ms=MAX 之后无新记录
    let (_, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{id}/mentions?since_ms={}", i64::MAX),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert!(body["items"].as_array().unwrap().is_empty());

    // 审计行：记录操作者 alice 与被操作群，不含消息正文
    let c = state.db().lock().expect("db lock");
    let audit_count: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'group.mention' AND target = ?1",
            rusqlite::params![id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);
}

#[tokio::test]
async fn duplicate_mention_is_idempotent() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    for _ in 0..2 {
        let (status, body) = call(
            &app,
            req(
                "POST",
                &format!("/api/groups/{id}/mentions"),
                Some(json!({ "message_id": "msg-dup", "user_ids": [bob] })),
                Some(&at),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    // 第二次提交主键去重；bob 拉取只有一条
    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{id}/mentions?since_ms=0"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn non_member_and_unknown_target_are_rejected() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let (stranger, st) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    // 非成员写 → 404（不泄露群存在）
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/mentions"),
            Some(json!({ "message_id": "m", "user_ids": [bob] })),
            Some(&st),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 非成员拉 → 403
    let (status, _) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{id}/mentions"),
            None,
            Some(&st),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 被提及者不是群成员 → 422
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/mentions"),
            Some(json!({ "message_id": "m2", "user_ids": [stranger] })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // 空 message_id → 422
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/mentions"),
            Some(json!({ "message_id": "  ", "user_ids": [bob] })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn mention_all_persists_for_every_member() {
    let (_state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/mention-all"),
            Some(json!({ "text": "全体注意" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // bob 能在增量拉取中拿到 @所有人 记录
    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{id}/mentions?since_ms=0"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().unwrap();
    assert!(
        items.iter().any(|i| i["sender_id"] == json!(alice)),
        "mention-all should be persisted for bob: {body}"
    );
}
