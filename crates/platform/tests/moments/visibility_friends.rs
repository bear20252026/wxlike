//! visibility_friends：由 crates/platform/tests/moments.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：好友/公开/私密可见性与解除好友。

use super::*;

#[tokio::test]
async fn friends_visibility_is_enforced_at_read_time() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_carol, ct) = signup(&app, "carol").await;

    let (_, body) = publish(&app, &at, json!({"text": "only friends see this"})).await;
    let id = body["moment_id"].as_str().unwrap().to_string();

    // default is friends: a non-friend gets "no such moment"
    let (status, _) = detail(&app, &ct, &id).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "stranger cannot see a friends post"
    );

    // becoming a friend is enough — no re-publish, no snapshot refresh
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
    let (status, d) = detail(&app, &bt, &id).await;
    assert_eq!(status, StatusCode::OK, "a new friend can read history");
    assert_eq!(d["text"].as_str().unwrap(), "only friends see this");

    // the author always sees their own
    let (status, _) = detail(&app, &at, &id).await;
    assert_eq!(status, StatusCode::OK);
    let _ = ct;
}

#[tokio::test]
async fn unfriending_hides_the_history_again() {
    let (_st, app) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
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

    let (_, body) = publish(&app, &at, json!({"text": "friend-only memory"})).await;
    let id = body["moment_id"].as_str().unwrap().to_string();
    assert_eq!(detail(&app, &bt, &id).await.0, StatusCode::OK);

    // A1: the feed must not keep showing an ex-friend's history
    let (status, _) = call(
        &app,
        req("DELETE", &format!("/api/friends/{alice}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        detail(&app, &bt, &id).await.0,
        StatusCode::NOT_FOUND,
        "read-time visibility"
    );

    let b_feed = feed(&app, &bt, "?since=0").await;
    assert!(
        b_feed["moments"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["moment_id"].as_str() != Some(&id)),
        "gone from the feed too"
    );
}

#[tokio::test]
async fn public_moment_is_readable_by_anyone_but_stays_out_of_stranger_feeds() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;

    let (_, body) = publish(
        &app,
        &at,
        json!({"text": "hello world", "visibility": "public"}),
    )
    .await;
    let id = body["moment_id"].as_str().unwrap().to_string();

    // by id: anyone may read a public moment
    assert_eq!(detail(&app, &bt, &id).await.0, StatusCode::OK);
    // feed: contract says self + friends only, so a stranger's post is absent
    let b_feed = feed(&app, &bt, "?since=0").await;
    assert!(
        b_feed["moments"].as_array().unwrap().is_empty(),
        "no strangers in the feed"
    );
}

/// 私密动态：**只有作者自己看得到**，连好友也不行。
///
/// 这条同时盯两个入口：详情（`can_see_moment`）与 feed（SQL 的可见性过滤）。
/// 只挡一个入口的隐私是最难查的——用户在列表里看得见、点进去 404。
#[tokio::test]
async fn a_private_moment_is_invisible_to_friends_but_not_to_its_author() {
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

    let (status, body) = publish(
        &app,
        &at,
        json!({"text": "只有我自己", "visibility": "private"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["moment_id"].as_str().unwrap().to_string();

    // 作者：详情 200
    assert_eq!(detail(&app, &at, &id).await.0, StatusCode::OK);
    // 好友：详情 404（不泄露"存在但你看不到"）
    assert_eq!(detail(&app, &bt, &id).await.0, StatusCode::NOT_FOUND);

    // feed：作者看得到，好友看不到
    let a_feed = feed(&app, &at, "").await;
    let ids: Vec<&str> = a_feed["moments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["moment_id"].as_str())
        .collect();
    assert!(
        ids.contains(&id.as_str()),
        "作者自己的 feed 应当有：{a_feed}"
    );

    let b_feed = feed(&app, &bt, "").await;
    let ids: Vec<&str> = b_feed["moments"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["moment_id"].as_str())
        .collect();
    assert!(
        !ids.contains(&id.as_str()),
        "好友的 feed 不该出现私密动态：{b_feed}"
    );
}
