//! create_membership：由 crates/platform/tests/communities.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：社区创建与成员/租户保留列。

use super::*;

use wxlike_platform::storage::params;

#[tokio::test]
async fn community_create_join_and_member_limit() {
    let p = platform();
    let app = app(p.clone());
    let (_, owner_tok) = signup(&app, "o").await;

    // member_limit 下限钳到 2：owner + 1 个名额
    let (st, body) = call(
        &app,
        req(
            "POST",
            "/api/communities",
            Some(json!({"name": "小圈子", "member_limit": 0})),
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let community = body["community_id"].as_str().unwrap().to_string();

    let (u1, t1) = signup(&app, "u1").await;
    let (u2, t2) = signup(&app, "u2").await;

    let (st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/join"),
            None,
            Some(&t1),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["state"], "joined");

    // 重复 join 幂等
    let (st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/join"),
            None,
            Some(&t1),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["state"], "already_member");

    // 第 3 人被 member_limit 挡住
    let (st, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/join"),
            None,
            Some(&t2),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "limit reached");
    let _ = u2;
    let _ = u1;
}

#[tokio::test]
async fn tenant_id_reserved_column_defaults() {
    // 不变式 8：全表 tenant_id 预留（字段存在且默认 'default'，不实现隔离）
    let p = platform();
    let app = app(p.clone());
    let (_owner, owner_tok) = signup(&app, "owner").await;
    let (_st, body) = call(
        &app,
        req(
            "POST",
            "/api/communities",
            Some(json!({"name": "t"})),
            Some(&owner_tok),
        ),
    )
    .await;
    let community = body["community_id"].as_str().unwrap().to_string();

    let c = p.db().acquire();
    let tenant: String = c
        .query_row(
            "SELECT tenant_id FROM communities WHERE id = ?1",
            params![community],
            |r| r.get(0),
        )
        .await
        .unwrap();
    assert_eq!(tenant, "default");
    // users 表的 tenant_id 随 P6 全表迁移补列；新 P3 表已预留
}
