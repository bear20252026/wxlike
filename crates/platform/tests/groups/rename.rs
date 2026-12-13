//! 群改名 `PUT /api/groups/{id}`：权限矩阵、名称校验、同名幂等。
//!
//! 矩阵：
//! | 角色        | 结果                |
//! |-------------|---------------------|
//! | owner       | 200，返回更新后的群  |
//! | admin       | 200                 |
//! | 普通成员    | 403                 |
//! | 非成员      | 404（不泄露存在性） |
//! | 群不存在    | 404                 |
//! | 空/空白名   | 400（请求体级）      |
//! | 超长/非法字符 | 422（validate::name）|

use super::*;

#[tokio::test]
async fn owner_renames_group_and_gets_updated_info() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let id = create(&app, &at, "旧群名", &[bob]).await;

    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}"),
            Some(json!({ "name": "新群名" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["id"], json!(id));
    assert_eq!(body["name"], json!("新群名"));
    assert_eq!(body["my_role"], json!("owner"));

    // GET 回读一致
    let (status, got) = call(
        &app,
        req("GET", &format!("/api/groups/{id}"), None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(got["name"], json!("新群名"));
}

#[tokio::test]
async fn admin_may_rename() {
    let (state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;
    promote(&state, &id, &bob, "admin").await;

    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}"),
            Some(json!({ "name": "管理员改的名" })),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], json!("管理员改的名"));
}

#[tokio::test]
async fn plain_member_rename_forbidden() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let id = create(&app, &at, "原群名", &[bob]).await;

    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}"),
            Some(json!({ "name": "成员越权改名" })),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 名字未被改动
    let (_, got) = call(
        &app,
        req("GET", &format!("/api/groups/{id}"), None, Some(&at)),
    )
    .await;
    assert_eq!(got["name"], json!("原群名"));
}

#[tokio::test]
async fn non_member_rename_returns_404_not_403() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let (_stranger, st) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", &[bob]).await;

    // 非成员：404，不能用 403 泄露群存在
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}"),
            Some(json!({ "name": "陌生人改名" })),
            Some(&st),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 群不存在：同样 404
    let (status, _) = call(
        &app,
        req(
            "PUT",
            "/api/groups/gnope",
            Some(json!({ "name": "x" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn empty_or_blank_name_is_400() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let id = create(&app, &at, "g", &[]).await;

    for bad in ["", "   ", "\t\n"] {
        let (status, body) = call(
            &app,
            req(
                "PUT",
                &format!("/api/groups/{id}"),
                Some(json!({ "name": bad })),
                Some(&at),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "blank name {bad:?} -> {body}"
        );
    }
}

#[tokio::test]
async fn same_name_is_idempotent() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let id = create(&app, &at, "同名群", &[]).await;

    let (status, body) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}"),
            Some(json!({ "name": "同名群" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], json!("同名群"));
}

#[tokio::test]
async fn too_long_name_rejected_by_validation() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let id = create(&app, &at, "g", &[]).await;
    let long = "字".repeat(65); // validate::name 上限 64 字符

    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}"),
            Some(json!({ "name": long })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
