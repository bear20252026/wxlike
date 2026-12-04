//! create_membership：由 crates/platform/tests/groups.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：建群/成员上限/去重/幂等加入。

use super::*;

#[tokio::test]
async fn creator_is_the_owner_and_a_member() {
    let (_state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let id = create(&app, &at, "rust fans", &[]).await;

    let members = roster(&app, &at, &id).await;
    assert_eq!(members.len(), 1, "creator is included by default");
    assert_eq!(members[0], (alice.clone(), "owner".to_string()));

    let (_, info) = call(
        &app,
        req("GET", &format!("/api/groups/{id}"), None, Some(&at)),
    )
    .await;
    assert_eq!(info["name"].as_str().unwrap(), "rust fans");
    assert_eq!(info["my_role"].as_str().unwrap(), "owner");
    assert_eq!(info["owner_uid"].as_str().unwrap(), alice);
}

#[tokio::test]
async fn creation_with_members_is_visible_to_all() {
    let (_state, app, rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, ct) = signup(&app, "carol").await;

    let id = create(&app, &at, "trio", &[bob.clone(), carol.clone()]).await;
    for token in [&at, &bt, &ct] {
        assert_eq!(roster(&app, token, &id).await.len(), 3, "same roster");
    }

    // announced inside the group, and not to the creator
    let events = rec.take();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, MsgKind::System);
    assert_eq!(events[0].conv_id, id, "conv_id is the group id");
    let mut to = events[0].to.clone();
    to.sort();
    let mut expected = vec![bob.clone(), carol.clone()];
    expected.sort();
    assert_eq!(to, expected);
}

#[tokio::test]
async fn adding_an_existing_member_is_idempotent() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/members"),
            Some(json!({"user_ids": [bob]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["added"].as_i64(), Some(0), "duplicate add adds nobody");
    assert_eq!(roster(&app, &at, &id).await.len(), 2);
}

#[tokio::test]
async fn listing_yourself_at_creation_does_not_duplicate() {
    let (_state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let id = create(&app, &at, "g", &[alice.clone(), alice.clone()]).await;
    let members = roster(&app, &at, &id).await;
    assert_eq!(members.len(), 1);
    assert_eq!(members[0], (alice, "owner".to_string()));
}

#[tokio::test]
async fn member_cap_is_enforced_on_add() {
    let (state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let ids = seed_users(&state, "u", 1_001).await;
    let id = create(&app, &at, "massive", &[ids[0].clone()]).await;

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/members"),
            Some(json!({"user_ids": ids[1..]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "cap: {body}");
    assert_eq!(
        roster(&app, &at, &id).await.len(),
        2,
        "the oversized batch was rejected whole, not half-applied"
    );
}

#[tokio::test]
async fn creating_over_the_cap_is_refused() {
    let (state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let ids = seed_users(&state, "c", 1_000).await;
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": "full", "member_ids": ids})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "1000 + creator > cap"
    );
    let (_, mine) = call(&app, req("GET", "/api/groups/mine", None, Some(&at))).await;
    assert_eq!(mine.as_array().unwrap().len(), 0, "nothing was written");
}
