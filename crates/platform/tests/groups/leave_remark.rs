//! leave_remark：由 crates/platform/tests/groups.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：退群/转让/成员备注。

use super::*;

#[tokio::test]
async fn leaving_a_group_stops_membership() {
    let (_state, app, rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, _) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", &[bob.clone(), carol.clone()]).await;
    rec.take();

    let (status, _) = call(
        &app,
        req("POST", &format!("/api/groups/{id}/leave"), None, Some(&bt)),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let after = roster(&app, &at, &id).await;
    assert_eq!(after.len(), 2, "bob is gone");
    assert!(after.iter().all(|(u, _)| *u != bob));

    let events = rec.take();
    assert_eq!(events.len(), 1, "the group was told");
    assert!(!events[0].to.contains(&bob), "the leaver is not notified");
    assert!(matches!(
        events[0].body,
        wxlike_core::MsgBody::Notice(ref t) if t.contains("退出")
    ));
}

#[tokio::test]
async fn owner_cannot_leave_without_transferring() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let id = create(&app, &at, "g", &[]).await;
    let (status, _) = call(
        &app,
        req("POST", &format!("/api/groups/{id}/leave"), None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(roster(&app, &at, &id).await.len(), 1);
}

#[tokio::test]
async fn remark_is_per_member() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/remark-mine"),
            Some(json!({"remark": "老同学"})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let remark_of = |v: &serde_json::Value, who: &str| -> String {
        v["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["user_id"].as_str() == Some(who))
            .map(|m| m["my_remark"].as_str().unwrap().to_string())
            .unwrap_or_default()
    };
    let (_, a_view) = call(
        &app,
        req("GET", &format!("/api/groups/{id}"), None, Some(&at)),
    )
    .await;
    let (_, b_view) = call(
        &app,
        req("GET", &format!("/api/groups/{id}"), None, Some(&bt)),
    )
    .await;
    // my_remark belongs to the member's own row (that member's nickname for the
    // group), so both views show the same roster: bob's row carries his remark,
    // alice's row stays empty until she sets her own.
    assert_eq!(remark_of(&b_view, &bob), "老同学", "bob set his own row");
    assert_eq!(remark_of(&a_view, &bob), "老同学", "same row, same value");
    assert_eq!(
        remark_of(&a_view, &alice_id(&a_view)),
        "",
        "alice has set nothing"
    );

    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/remark-mine"),
            Some(json!({"remark": "项目组"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, a2) = call(
        &app,
        req("GET", &format!("/api/groups/{id}"), None, Some(&at)),
    )
    .await;
    assert_eq!(remark_of(&a2, &alice_id(&a2)), "项目组");
    assert_eq!(remark_of(&a2, &bob), "老同学", "bob's row untouched");
}
