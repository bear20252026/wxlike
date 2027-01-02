//! roles_permissions：由 crates/platform/tests/groups.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：邀请/移除权限与领域层权限。

use super::super::*;

#[tokio::test]
async fn plain_member_may_not_invite() {
    let (_state, app, rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, _) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", &[bob]).await;
    rec.take();

    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/members"),
            Some(json!({"user_ids": [carol]})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(roster(&app, &at, &id).await.len(), 2);
    assert_eq!(rec.count(), 0, "a refused invite announces nothing");
}

#[tokio::test]
async fn admin_may_invite() {
    let (state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, _) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;
    promote(&state, &id, &bob, "admin").await;

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/members"),
            Some(json!({"user_ids": [carol]})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin invites: {body}");
    assert_eq!(body["added"].as_i64(), Some(1));
    assert_eq!(roster(&app, &at, &id).await.len(), 3);
}

#[tokio::test]
async fn admin_may_remove_plain_members_but_not_admins() {
    // 新契约（P0 群聊端到端）：owner/admin 可移除普通成员；admin 不能移除
    // 另一个 admin（任免仅 owner）；owner 不能移除最后一名 admin。
    let (state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, _) = signup(&app, "carol").await;
    let (dave, _) = signup(&app, "dave").await;
    let id = create(&app, &at, "g", &[bob.clone(), carol.clone(), dave.clone()]).await;
    promote(&state, &id, &bob, "admin").await;
    promote(&state, &id, &dave, "admin").await;

    // admin 可以移除普通成员 carol
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{carol}"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(roster(&app, &at, &id).await.len(), 3);

    // admin 不能移除另一个 admin（dave）
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{dave}"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(roster(&app, &at, &id).await.len(), 3);

    // owner 可以移除 admin dave（此时还有 bob 这名 admin，不是最后一名）
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{dave}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(roster(&app, &at, &id).await.len(), 2);

    // owner 不能移除最后一名 admin bob
    let (status, body) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{bob}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(roster(&app, &at, &id).await.len(), 2);

    // admin 不能移除 owner（owner 行受保护）
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{alice}"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn self_remove_uses_leave_semantics() {
    // 移除自己 = 退群：非 owner 走 leave，204 且名单消失；owner 仍被拒绝。
    let (_state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{bob}"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let after = roster(&app, &at, &id).await;
    assert_eq!(after.len(), 1);
    assert!(!after.iter().any(|(u, _)| u == &bob));

    // owner 移除自己 → 422（须先转让），与 POST /leave 同语义
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{alice}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_owner_row_cannot_be_removed() {
    let (_state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", &[bob]).await;

    // a member cannot remove the owner
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{alice}"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // the owner cannot delete her own membership row either
    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{alice}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "group keeps an owner"
    );
    assert_eq!(roster(&app, &at, &id).await.len(), 2);
}

#[tokio::test]
async fn domain_layer_permissions() {
    let (state, _app, _rec) = mk_app().await;
    let alice = state.register("alice", "pw").await.unwrap();
    let bob = state.register("bob", "pw").await.unwrap();
    let carol = state.register("carol", "pw").await.unwrap();
    let id = state
        .create_group(&alice, "g", &[bob.clone(), carol.clone()])
        .await
        .unwrap();

    assert!(
        state.remove_member(&id, &bob, &carol).await.is_err(),
        "member cannot kick"
    );
    assert!(
        state.is_member(&id, &carol).await.unwrap(),
        "target still in"
    );
    assert!(
        state
            .add_members(&id, &bob, std::slice::from_ref(&carol))
            .await
            .is_err(),
        "member cannot invite"
    );
    state.remove_member(&id, &alice, &carol).await.unwrap();
    assert!(!state.is_member(&id, &carol).await.unwrap());
    assert_eq!(state.role_of(&id, &alice).await.unwrap(), "owner");
    assert!(
        state.role_of(&id, &carol).await.is_err(),
        "removed has no role"
    );
    assert_eq!(state.group_header(&id).await.unwrap().unwrap().1, "g");
    assert!(state.group_header("nosuchgroup").await.unwrap().is_none());
}

/// 群成员列表只对成员开放：非成员拿 403，而不是空数组。
/// 空数组会泄露"这个群存在但你没在里面"，403 连存在性都不确认。
#[tokio::test]
async fn members_list_is_for_members_only() {
    let router = app(common::platform());
    let (alice, ta) = signup(&router, "alice").await;
    let (_bob, tb) = signup(&router, "bob").await;

    let r = req(
        "POST",
        "/api/groups",
        Some(json!({"name": "team", "member_ids": []})),
        Some(&ta),
    );
    let (_, body) = common::call(&router, r).await;
    let gid = body["group_id"].as_str().expect("group_id").to_string();

    let r = req(
        "GET",
        &format!("/api/groups/{gid}/members"),
        None,
        Some(&ta),
    );
    let (status, body) = common::call(&router, r).await;
    assert_eq!(status, 200, "{body}");
    let rows = body.as_array().expect("array");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["user_id"], json!(alice));

    let r = req(
        "GET",
        &format!("/api/groups/{gid}/members"),
        None,
        Some(&tb),
    );
    let (status, _) = common::call(&router, r).await;
    assert_eq!(status, 403, "非成员不该看到成员列表");
}
