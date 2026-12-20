//! channels_threads：由 crates/platform/tests/communities.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：频道类型/时间线/话题回复与订阅。

use super::*;

#[tokio::test]
async fn channels_are_manager_created_with_validated_kinds() {
    let (community, owner_tok, member_tok, _member, _p, app) = community_with_member().await;

    // 成员建频道 → 403
    let (st, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "成员频道", "kind": "text"})),
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 非法类型 → 422
    let (st, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "坏类型", "kind": "video"})),
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // 四类型全部可建
    for kind in ["text", "announce", "voice", "live"] {
        let (st, _) = call(
            &app,
            req(
                "POST",
                &format!("/api/communities/{community}/channels"),
                Some(json!({"name": format!("ch-{kind}"), "kind": kind})),
                Some(&owner_tok),
            ),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "kind={kind}");
    }

    // 成员可读列表（4 个）
    let (st, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/communities/{community}/channels"),
            None,
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["channels"].as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn channel_timeline_via_mailbox_and_announce_gate() {
    let (community, owner_tok, member_tok, _member, _p, app) = community_with_member().await;

    let (_st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "一般频道", "kind": "text"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let text_ch = body["channel_id"].as_str().unwrap().to_string();
    let (_st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "公告频道", "kind": "announce"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let announce_ch = body["channel_id"].as_str().unwrap().to_string();

    // text 频道：成员可发，seq 单调；读取升序带游标
    let (st, b1) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{text_ch}/messages"),
            Some(json!({"text": "第一条"})),
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b1}");
    let (st, b2) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{text_ch}/messages"),
            Some(json!({"text": "第二条"})),
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b2}");
    assert!(b2["seq"].as_u64().unwrap() > b1["seq"].as_u64().unwrap());

    let (st, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/channels/{text_ch}/messages?limit=10"),
            None,
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let msgs = body["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0]["text"], "第一条");
    assert!(body["next_after_seq"].is_null(), "2 < limit => 到头");

    // announce 频道：成员发送 403，owner 可发
    let (st, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{announce_ch}/messages"),
            Some(json!({"text": "成员伪装公告"})),
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{announce_ch}/messages"),
            Some(json!({"text": "真公告"})),
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 陌生人读频道 → 403
    let (_, stranger_tok) = signup(&app, "stranger").await;
    let (st, _) = call(
        &app,
        req(
            "GET",
            &format!("/api/channels/{text_ch}/messages"),
            None,
            Some(&stranger_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let _ = community;
}

#[tokio::test]
async fn thread_replies_never_touch_the_channel_timeline() {
    let (community, owner_tok, member_tok, _member, _p, app) = community_with_member().await;

    let (_st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "讨论", "kind": "text"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let ch = body["channel_id"].as_str().unwrap().to_string();

    // 频道里发两条，第二条作为话题根
    call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{ch}/messages"),
            Some(json!({"text": "根消息"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let (_st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{ch}/messages"),
            Some(json!({"text": "要被讨论的消息"})),
            Some(&member_tok),
        ),
    )
    .await;
    let root = body["seq"].as_u64().unwrap() as i64;

    // 话题挂根 + 两条回复
    let (st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{ch}/threads"),
            Some(json!({"root_seq": root, "title": "展开讨论"})),
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let thread = body["thread_id"].as_str().unwrap().to_string();

    for who in [&member_tok, &owner_tok] {
        let (st, _) = call(
            &app,
            req(
                "POST",
                &format!("/api/threads/{thread}/messages"),
                Some(json!({"text": "话题内回复"})),
                Some(who),
            ),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }

    // **不变式**：话题回复后，频道时间线 head 不变（回复不占主序列）
    let (st, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/channels/{ch}/messages?limit=50"),
            None,
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        body["messages"].as_array().unwrap().len(),
        2,
        "频道仍是 2 条"
    );

    // 话题内自有序列 + 成员可读
    let (st, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/threads/{thread}/messages"),
            None,
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["messages"].as_array().unwrap().len(), 2);

    // root_seq 越界（时间线外）→ 422
    let (st, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{ch}/threads"),
            Some(json!({"root_seq": 9999, "title": "越界"})),
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn thread_subscribe_unsubscribe_roundtrip() {
    let (community, owner_tok, member_tok, _member, _p, app) = community_with_member().await;

    let (_st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "ch", "kind": "text"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let ch = body["channel_id"].as_str().unwrap().to_string();
    call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{ch}/messages"),
            Some(json!({"text": "root"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let (_st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/channels/{ch}/threads"),
            Some(json!({"root_seq": 1, "title": "讨论"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let thread = body["thread_id"].as_str().unwrap().to_string();

    // 发起者自动订阅
    let (st, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/threads/{thread}/subscribers"),
            None,
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["subscribers"].as_array().unwrap().len(), 1);

    // member 订阅 → 2 人；退订 → 回到 1
    let (st, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/threads/{thread}/subscribe"),
            None,
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_st, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/threads/{thread}/subscribers"),
            None,
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(body["subscribers"].as_array().unwrap().len(), 2);
    let (st, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/threads/{thread}/subscribe"),
            None,
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_st, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/threads/{thread}/subscribers"),
            None,
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(body["subscribers"].as_array().unwrap().len(), 1);
}
