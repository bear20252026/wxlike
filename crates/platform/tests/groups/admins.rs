//! 管理员任免 `PUT /api/groups/{id}/admins/{uid}`：仅 owner。
//!
//! 矩阵：
//! | 操作者        | 目标        | 结果                         |
//! |---------------|-------------|------------------------------|
//! | owner         | 普通成员    | 200 `{role:"admin"}`         |
//! | owner         | 已是 admin  | 200 幂等                     |
//! | owner         | 末位 admin 撤销 | 422 拒绝（保留最后一名管理员） |
//! | owner         | 非末位 admin 撤销 | 200 `{role:"member"}`      |
//! | owner         | owner 行    | 422 拒绝改 owner 角色         |
//! | admin         | 任意成员    | 403（任免仅 owner）          |
//! | 普通成员      | 任意成员    | 403                          |
//! | 非成员        | 任意        | 404（不泄露存在性）          |
//! | owner         | 非成员目标  | 404                          |
//! | 任意          | 非法 role   | 400                          |

use super::*;

async fn role_of(app: &axum::Router, token: &str, gid: &str, uid: &str) -> String {
    let (status, body) = call(
        app,
        req("GET", &format!("/api/groups/{gid}"), None, Some(token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["user_id"] == uid)
        .map(|m| m["role"].as_str().unwrap().to_string())
        .expect("target member row")
}

#[tokio::test]
async fn owner_grants_and_revokes_admin() {
    let (state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let (carol, _) = signup(&app, "carol").await;
    let members = vec![bob.clone(), carol.clone()];
    let id = create(&app, &at, "g", &members).await;

    // 设为 admin
    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{bob}"),
            Some(json!({ "role": "admin" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["user_id"], json!(bob));
    assert_eq!(body["role"], json!("admin"));
    assert_eq!(role_of(&app, &at, &id, &bob).await, "admin");

    // 重复设置幂等
    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{bob}"),
            Some(json!({ "role": "admin" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["role"], json!("admin"));

    // 末位管理员保护：唯一 admin 不可撤销（#669 #10 对称保护）。
    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{bob}"),
            Some(json!({ "role": "member" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body["error"].as_str().unwrap_or("").contains("last admin"));
    assert_eq!(role_of(&app, &at, &id, &bob).await, "admin");

    // 第二名 admin 在位后可撤销 bob。
    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{carol}"),
            Some(json!({ "role": "admin" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["role"], json!("admin"));
    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{bob}"),
            Some(json!({ "role": "member" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["role"], json!("member"));
    assert_eq!(role_of(&app, &at, &id, &bob).await, "member");

    // 重复撤销幂等
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{bob}"),
            Some(json!({ "role": "member" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // state 仅用于保持与其它用例一致的初始化风格
    let _ = state;
}

#[tokio::test]
async fn admin_and_member_cannot_manage_admins() {
    let (state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, ct) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", &[bob.clone(), carol.clone()]).await;
    promote(&state, &id, &bob, "admin").await;

    // admin 不能设管理员
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{carol}"),
            Some(json!({ "role": "admin" })),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 普通成员不能设管理员
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{carol}"),
            Some(json!({ "role": "admin" })),
            Some(&ct),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 未被改动
    assert_eq!(role_of(&app, &at, &id, &carol).await, "member");
    assert_eq!(role_of(&app, &at, &id, &bob).await, "admin");
    let _ = alice;
}

#[tokio::test]
async fn non_member_actor_and_target_are_404() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let (_stranger, st) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    // 非成员操作者 → 404（不泄露群存在）
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{bob}"),
            Some(json!({ "role": "admin" })),
            Some(&st),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // owner 操作非成员目标 → 404
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{_stranger}"),
            Some(json!({ "role": "admin" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cannot_change_owner_role_and_bad_role_is_400() {
    let (_state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    // 不能改 owner 行
    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{alice}"),
            Some(json!({ "role": "member" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(role_of(&app, &at, &id, &alice).await, "owner");

    // 非法 role 枚举 → 400
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/admins/{bob}"),
            Some(json!({ "role": "superadmin" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
