//! query_auth：由 crates/platform/tests/groups.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：群信息/我的群/鉴权/404/无成员移除。

use super::*;

#[tokio::test]
async fn group_info_requires_membership() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (stranger, st) = signup(&app, "stranger").await;
    let id = create(&app, &at, "private", &[]).await;

    let (status, _) = call(
        &app,
        req("GET", &format!("/api/groups/{id}"), None, Some(&st)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{stranger} is not a member");

    let (status, _) = call(
        &app,
        req("GET", "/api/groups/ffffffffffffffff", None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn my_groups_is_scoped_to_the_caller() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_, ct) = signup(&app, "carol").await;
    let id = create(&app, &at, "a+b", &[bob]).await;

    let (_, a_mine) = call(&app, req("GET", "/api/groups/mine", None, Some(&at))).await;
    let (_, b_mine) = call(&app, req("GET", "/api/groups/mine", None, Some(&bt))).await;
    let (_, c_mine) = call(&app, req("GET", "/api/groups/mine", None, Some(&ct))).await;
    assert_eq!(a_mine.as_array().unwrap().len(), 1);
    assert_eq!(b_mine.as_array().unwrap().len(), 1);
    assert_eq!(c_mine.as_array().unwrap().len(), 0, "carol sees nothing");
    assert_eq!(b_mine[0]["id"].as_str().unwrap(), id);
    assert_eq!(b_mine[0]["my_role"].as_str().unwrap(), "member");
    assert_eq!(b_mine[0]["member_count"].as_i64(), Some(2));
}

#[tokio::test]
async fn group_endpoints_require_auth() {
    let (_state, app, _rec) = mk_app().await;
    for (method, path) in [
        ("POST", "/api/groups"),
        ("GET", "/api/groups/mine"),
        ("GET", "/api/groups/ffffffffffffffff"),
        ("POST", "/api/groups/ffffffffffffffff/leave"),
        ("POST", "/api/groups/ffffffffffffffff/members"),
        (
            "DELETE",
            "/api/groups/ffffffffffffffff/members/eeeeeeeeeeeeeeee",
        ),
        ("PUT", "/api/groups/ffffffffffffffff/remark-mine"),
    ] {
        let body = match method {
            "POST" if path.ends_with("groups") => Some(json!({"name": "x"})),
            "POST" if path.ends_with("members") => Some(json!({"user_ids": []})),
            "PUT" => Some(json!({"remark": "x"})),
            _ => None,
        };
        let (status, _) = call(&app, req(method, path, body, None)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn unknown_member_target_is_404() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let id = create(&app, &at, "g", &[]).await;

    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/members"),
            Some(json!({"user_ids": ["ffffffffffffffff"]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": "g2", "member_ids": ["eeeeeeeeeeeeeeee"]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, mine) = call(&app, req("GET", "/api/groups/mine", None, Some(&at))).await;
    assert_eq!(mine.as_array().unwrap().len(), 1, "no half-created group");
}

#[tokio::test]
async fn remove_unknown_member_and_remark_without_membership() {
    let (_state, app, _rec) = mk_app().await;
    let (_, at) = signup(&app, "alice").await;
    let (stranger, _st) = signup(&app, "stranger").await;
    let id = create(&app, &at, "g", &[]).await;

    let (status, _) = call(
        &app,
        req(
            "DELETE",
            &format!("/api/groups/{id}/members/{stranger}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, ct) = signup(&app, "carol").await;
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/remark-mine"),
            Some(json!({"remark": "x"})),
            Some(&ct),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "non-member cannot set a remark"
    );
}
