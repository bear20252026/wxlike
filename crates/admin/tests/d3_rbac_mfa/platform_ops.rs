//! platform_ops：由 crates/admin/tests/d3_rbac_mfa.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：MFA 分诊/模式切换/平台拒绝与死链。

use super::*;

#[tokio::test]
async fn mfa_triage_reaches_the_platform_and_is_attributed_to_the_operator() {
    let (_dir, _p, app, _base) = live("d3-triage").await;
    let router = app.router();
    let token = login_mfa(&app, "mod-primary", Role::Moderator).await;

    let (_, queue) = call(&router, req("GET", "/api/reports", None, Some(ADMIN_TOKEN))).await;
    let id = queue["rows"][0]["id"].as_str().unwrap().to_string();

    let (status, resp) = call(
        &router,
        req(
            "POST",
            "/api/op/report.triage",
            Some(json!({"target": id, "note": "先看是不是同一批广告号"})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["op"], json!("report.triage"));
    assert_eq!(resp["capability"], json!("write"));
    assert_eq!(resp["actor"], json!("mod-primary"));
    assert_eq!(resp["logged"], json!(true));
    assert_eq!(resp["result"]["state"], json!("triaged"));

    // 从只读面再看一次：改动确实在平台库里，而处理人是后台账号名
    let (_, one) = call(
        &router,
        req(
            "GET",
            &format!("/api/reports/{id}"),
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(one["ticket"]["state"], json!("triaged"));
    assert_eq!(one["ticket"]["handler"], json!("mod-primary"));
    assert_eq!(
        one["ticket"]["history"][0]["note"],
        json!("先看是不是同一批广告号")
    );

    // 留痕：状态 ok，带上了游路径
    let (_, log) = call(
        &router,
        req(
            "GET",
            "/api/oplog?op=report.triage",
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(log["total"], json!(1));
    let row = &log["rows"][0];
    assert_eq!(row["status"], json!("ok"));
    assert_eq!(row["actor"], json!("mod-primary"));
    assert_eq!(row["capability"], json!("write"));
    assert_eq!(row["target"], json!(id));
    assert_eq!(
        row["upstream"],
        json!(format!("POST ReportDesk::triage_report/{id}"))
    );
    assert_eq!(row["mfa"], json!(true));
    assert!(row["detail"].as_str().unwrap().contains("triaged"), "{row}");
}

#[tokio::test]
async fn mode_switch_reaches_the_running_process_not_just_a_file() {
    let (_dir, p, app, _base) = live("d3-mode").await;
    let router = app.router();

    // 平台的当前模式只能从**活着的进程**问出来（它不在库里）。公网
    // `/api/admin/moderation/*` 已退役，这里直接查询同一个运行中平台实例。
    let before = p.moderation_mode().await;
    assert_eq!(
        format!("{before:?}"),
        "PreReview",
        "平台默认先审后发: {before:?}"
    );

    let superadmin = login_mfa(&app, "s5", Role::Superadmin).await;
    let (status, resp) = call(
        &router,
        req(
            "POST",
            "/api/op/moderation.mode",
            Some(json!({"mode": "post_review"})),
            Some(&superadmin),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");

    // 关键断言：运行中的平台进程确实换了模式。
    // 若 adminx 是"直接写库"，这一步一定是 pre_review（库里根本没有这一列）。
    let after = p.moderation_mode().await;
    assert_eq!(
        format!("{after:?}"),
        "PostReview",
        "写操作必须落到活着的服务上"
    );
    // 平台侧的审计也归因到了后台账号（x-admin-actor 生效）
    let (_, audit) = call(
        &router,
        req(
            "GET",
            "/api/audit?action=moderation.mode",
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(audit["total"], json!(1), "平台落了 mode 审计: {audit}");
    assert_eq!(audit["rows"][0]["actor"], json!("s5"));
    assert_eq!(audit["rows"][0]["detail"], json!("post_review"));
}

#[tokio::test]
async fn platform_refusing_the_token_is_reported_not_swallowed() {
    // 平台令牌配错：必须是清楚的 502 + 指路，不能"操作成功"
    let (_dir, p, app, _base) = live("d3-bad-token").await;
    let mut cfg = app.config().clone();
    cfg.platform_token = "wrong-token".into();
    let read = wxlike_admin::PlatformRead::open(&cfg.platform_db).unwrap();
    let store = wxlike_admin::AccountStore::open(&cfg.accounts_db)
        .await
        .unwrap();
    let broken = wxlike_admin::App::assemble_with_platform(
        read,
        store,
        cfg,
        p,
        std::sync::Arc::new(wxlike_commerce::Commerce::sandbox_in_memory().unwrap()),
    )
    .await
    .unwrap();
    let router = broken.router();
    let superadmin = login_mfa(&broken, "s6", Role::Superadmin).await;
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/op/moderation.mode",
            Some(json!({"mode": "post_review"})),
            Some(&superadmin),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("WXLIKE_ADMIN_PLATFORM_TOKEN"),
        "要告诉运维去查哪个变量: {body}"
    );
    let (_, log) = call(
        &router,
        req(
            "GET",
            "/api/oplog?status=upstream_error",
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(log["total"], json!(1));
    assert!(log["rows"][0]["detail"].as_str().unwrap().contains("403"));
}

#[tokio::test]
async fn dead_platform_is_a_transport_error_with_a_trail() {
    let dir = common::TempDir::create("d3-dead");
    let db = dir.join("wxlike.db");
    let p = common::platform(&db);
    common::seed(&p).await;
    drop(p);
    let read = wxlike_admin::PlatformRead::open(&db).unwrap();
    let store = wxlike_admin::AccountStore::open(&dir.join("adminx.db"))
        .await
        .unwrap();
    let app = wxlike_admin::App::assemble(
        read,
        store,
        common::cfg(
            db.clone(),
            dir.join("adminx.db"),
            "http://127.0.0.1:1".into(), // 一定连不上
        ),
    )
    .await
    .unwrap();
    let router = app.router();
    let superadmin = login_mfa(&app, "s7", Role::Superadmin).await;
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/op/moderation.mode",
            Some(json!({"mode": "post_review"})),
            Some(&superadmin),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    let (_, log) = call(
        &router,
        req(
            "GET",
            "/api/oplog?status=transport_error",
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(log["total"], json!(1), "连不上也要留痕: {log}");
    assert!(log["rows"][0]["detail"]
        .as_str()
        .unwrap()
        .contains("连不上平台"));
}

// ---------------------------------------------------------------------------
// 账号与会话面
// ---------------------------------------------------------------------------
