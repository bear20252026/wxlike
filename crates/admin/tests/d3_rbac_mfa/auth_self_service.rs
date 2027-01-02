//! auth_self_service：由 crates/admin/tests/d3_rbac_mfa.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：登录/TOTP 自助/禁用会话/改密/账号名规则。

use super::*;

#[tokio::test]
async fn login_flow_and_totp_self_service() {
    let (_dir, _p, app, _base) = live("d3-login").await;
    let router = app.router();
    app.accounts()
        .add("ops-flow", PW, Role::Superadmin)
        .await
        .unwrap();

    // 口令错：401，且不区分"账号不存在"
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ops-flow", "password": "wrong-password-here"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ghost-account", "password": PW})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 正常登录 → 会话没有写权限 → 自助绑码 → 激活 → 重新登录才有
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ops-flow", "password": PW})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let token_before_enroll = body["token"].as_str().unwrap().to_string();
    assert_eq!(body["session"]["mfa"], json!(false));
    let (_, id_before) = call(
        &router,
        req("GET", "/api/me", None, Some(&token_before_enroll)),
    )
    .await;

    let (status, enroll) = call(
        &router,
        req(
            "POST",
            "/api/me/totp/enroll",
            Some(json!({})),
            Some(&token_before_enroll),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{enroll}");
    let secret = enroll["secret"].as_str().unwrap().to_string();
    assert!(enroll["otpauth"]
        .as_str()
        .unwrap()
        .contains("otpauth://totp/"));
    // H-14: 换 seed 会撤销全部会话；确认前必须用密码重新登录一次。
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ops-flow", "password": PW})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "enroll 后重新登录失败: {body}");
    let token = body["token"].as_str().unwrap().to_string();
    assert_eq!(body["session"]["mfa"], json!(false));
    // /api/me 不能把密钥再吐一次
    let (_, me) = call(&router, req("GET", "/api/me", None, Some(&token))).await;
    assert!(
        !me.to_string().contains(&secret),
        "/api/me 泄露了密钥: {me}"
    );
    assert_eq!(me["account"]["totp_provisioned"], json!(true));
    assert_eq!(me["account"]["mfa_enabled"], json!(false));

    // 错码不能激活
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/me/totp/confirm",
            Some(json!({"code": "999999"})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let code = current_totp_code(&secret);
    let (status, resp) = call(
        &router,
        req(
            "POST",
            "/api/me/totp/confirm",
            Some(json!({"code": code.clone()})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert!(resp["next"].as_str().unwrap().contains("重新登录"));

    // H-14: 确认 MFA 也是边界变化，enroll 前后两枚会话都必须当场失效。
    for stale in [&token_before_enroll, &token] {
        let (status, _) = call(
            &router,
            req(
                "POST",
                "/api/op/moderation.mode",
                Some(json!({"mode": "post_review"})),
                Some(stale),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "旧会话必须被撤销");
    }

    // 现在登录必须带码
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ops-flow", "password": PW})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "缺码要明说: {body}");
    assert!(body["error"].as_str().unwrap().contains("动态码"), "{body}");
    // confirm 已消费当前步 S；登录用 S+1（#669 #3 登录原子消费防重放）。
    let login_code = code_at_offset(&secret, 1);
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ops-flow", "password": PW, "totp": login_code})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["session"]["mfa"], json!(true));
    let fresh = body["token"].as_str().unwrap().to_string();
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/op/moderation.mode",
            Some(json!({"mode": "post_review"})),
            Some(&fresh),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 退出后会话立刻失效
    let (status, _) = call(&router, req("POST", "/api/logout", None, Some(&fresh))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/op/moderation.mode",
            Some(json!({"mode": "post_review"})),
            Some(&fresh),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "退出后必须重新登录");
    let _ = id_before;
}

#[tokio::test]
async fn disabled_account_kills_its_sessions_and_cannot_log_in() {
    let (_dir, _p, app, _base) = live("d3-disable").await;
    let router = app.router();
    let token = login_mfa(&app, "ops-doomed", Role::Superadmin).await;
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/op/moderation.mode",
            Some(json!({"mode": "post_review"})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    app.accounts()
        .set_disabled("ops-doomed", true)
        .await
        .unwrap();
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/op/moderation.mode",
            Some(json!({"mode": "post_review"})),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "停用必须当场生效: {body}");
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ops-doomed", "password": PW})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "停用账号不能登录: {body}");
    assert!(body["error"].as_str().unwrap().contains("停用"), "{body}");
}

#[tokio::test]
async fn password_rotation_revokes_sessions() {
    let (_dir, _p, app, _base) = live("d3-rotate").await;
    let router = app.router();
    let token = login(&app, "ops-rotate", Role::Moderator).await;
    let (status, _) = call(&router, req("GET", "/api/stats", None, Some(&token))).await;
    assert_eq!(status, StatusCode::OK);
    app.accounts()
        .set_password("ops-rotate", "a-brand-new-long-pass")
        .await
        .unwrap();
    let (status, _) = call(&router, req("GET", "/api/stats", None, Some(&token))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "换口令必须下线全部会话");
    let (status, _) = call(
        &router,
        req(
            "POST",
            "/api/login",
            Some(json!({"username": "ops-rotate", "password": PW})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn account_name_rules_are_enforced_over_http_too() {
    let (_dir, _p, app, _base) = live("d3-names").await;
    // 名字会进 x-admin-actor 头：带换行的名字必须在建号时就挡住
    let read = wxlike_admin::PlatformRead::open(&app.config().platform_db).unwrap();
    assert_eq!(read.open_mode(), "read_only");
    for bad in ["has space", "带中文", "ops\r\nX-Evil: 1"] {
        let err = app.accounts().add(bad, PW, Role::Viewer).await.unwrap_err();
        assert!(
            err.to_string().contains("ASCII") || err.to_string().contains("空白"),
            "{bad:?} 应该被拒: {err}"
        );
    }
    assert!(app
        .accounts()
        .add("legit-name_1", PW, Role::Viewer)
        .await
        .is_ok());
}
