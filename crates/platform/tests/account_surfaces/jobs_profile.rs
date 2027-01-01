//! jobs_profile：由 account_surfaces.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn jobs_are_listed_for_the_owner_only() {
    let st = platform();
    let app = app(st.clone());
    let (alice, at, _) = login(&app, "mia", "dev-m").await;
    let (_bob, bt, _) = login(&app, "noah", "dev-n").await;

    request_export(&app, &at).await;
    let (status, body) = call(&app, req("GET", "/api/account/jobs", None, Some(&at))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["jobs"].as_array().unwrap().len(), 1);
    assert_eq!(body["jobs"][0]["kind"], "export");
    assert_eq!(
        body["purge_domains"].as_array().unwrap().len(),
        wxlike_identity::preferences::PURGE_DOMAINS.len()
    );

    // 别人的列表里没有这条作业
    let (_, other) = call(&app, req("GET", "/api/account/jobs", None, Some(&bt))).await;
    assert!(other["jobs"].as_array().unwrap().is_empty(), "{other}");
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1",
            &alice
        )
        .await,
        1,
        "作业确实挂在 alice 名下"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1",
            &_bob
        )
        .await,
        0
    );

    // 畸形/不存在的路径参数一律 404，不做存在性探测
    assert_eq!(
        call(
            &app,
            req("GET", "/api/account/export/../users", None, Some(&at))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            req("GET", "/api/account/export/deadbeef", None, Some(&at))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

// ---------------------------------------------------------------------------
// 下面是 #114 验收要求的其余用例类别：profile.update、空结果、参数错误、
// 未授权（step-up 单次）、超时/断网、取消。每类都另查一次可观察状态。
// ---------------------------------------------------------------------------

/// `PUT /api/profile`（profile.update）。路由在 users.rs（G02 自有文件），
/// 本卡补的是它的 G02-05 语义：审计、原子写、已注销拒写。
#[tokio::test]
async fn profile_update_is_audited_atomic_and_refuses_a_dead_account() {
    let st = platform();
    // #684：本用例验证注销作业的匿名化，显式注入零余额闸表示钱包已结清。
    inject_zero_funds_gate(&st);
    let app = app(st.clone());
    let (uid, at, _) = login(&app, "rosa", "dev-r").await;

    // 成功：改了哪两个字段，库里就得真的变成那两个
    let (status, body) = call(
        &app,
        req(
            "PUT",
            "/api/profile",
            Some(json!({"name": "Rosa2", "signature": "登机口 B12"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], "Rosa2");
    assert_eq!(
        text(&st, "SELECT name FROM users WHERE id = ?1", &uid).await,
        "Rosa2"
    );
    assert_eq!(
        text(&st, "SELECT signature FROM users WHERE id = ?1", &uid).await,
        "登机口 B12"
    );

    // 审计：字段名在，字段值不在（昵称/签名是个人数据）
    let audit = st.audit_of(&uid, 50).await.unwrap();
    let row = audit
        .iter()
        .find(|(_, action, _, _)| action == "profile.update")
        .expect("profile.update 必须留审计");
    assert_eq!(row.3, "name,signature", "审计记改了哪些字段");
    let rendered = format!("{audit:?}");
    assert!(
        !rendered.contains("登机口"),
        "审计里出现了签名的**内容**: {rendered}"
    );

    // 未授权：没令牌一律 401
    let (status, _) = call(
        &app,
        req("PUT", "/api/profile", Some(json!({"name": "Hacker"})), None),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 参数错误 + 原子性：合法 name 配畸形 signature，**一个字段都不许落库**
    let (status, _) = call(
        &app,
        req(
            "PUT",
            "/api/profile",
            Some(json!({"name": "NotMe", "signature": "x\u{7}y"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        text(&st, "SELECT name FROM users WHERE id = ?1", &uid).await,
        "Rosa2",
        "失败的补丁不该留下半套资料"
    );

    // 空补丁：漏字段比"故意什么都不改"更可能，必须报错而不是回 200
    let (status, _) = call(&app, req("PUT", "/api/profile", Some(json!({})), Some(&at))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // 重复提交：同一补丁再来一次，状态不变（幂等），库里仍是一行
    let (status, _) = call(
        &app,
        req(
            "PUT",
            "/api/profile",
            Some(json!({"name": "Rosa2", "signature": "登机口 B12"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        count(&st, "SELECT COUNT(*) FROM users WHERE id = ?1", &uid).await,
        1
    );

    // 已注销账号：行只是外键锚点，绝不再接受写入
    st.schedule_deletion(&uid).await.unwrap();
    let patch = wxlike_platform::ProfilePatch {
        name: Some("Back".into()),
        ..Default::default()
    };
    let err = match st.update_profile(&uid, &patch).await {
        Ok(_) => panic!("注销后的 profile.update 必须失败，不能回 200"),
        Err(err) => err,
    };
    assert!(
        matches!(err, wxlike_platform::PlatformError::NotFound),
        "已注销账号按不存在处理：{err:?}"
    );
    assert_eq!(
        text(&st, "SELECT name FROM users WHERE id = ?1", &uid).await,
        "Rosa2",
        "被拒绝的写一行都不该动"
    );
    // 清理作业跑完之后：行被匿名化，profile.update 仍然进不来
    st.run_account_jobs().await.unwrap();
    assert_eq!(
        text(&st, "SELECT name FROM users WHERE id = ?1", &uid).await,
        format!("deleted-{uid}")
    );
    assert!(matches!(
        st.update_profile(&uid, &patch).await,
        Err(wxlike_platform::PlatformError::NotFound)
    ));
}

/// 空结果必须报成空，不能被折成"有一个默认值的样子"。
///
/// 假绿的老形状是：查不到就 `unwrap_or_default()`，于是"这个账号还没写过偏好"
/// 和"库里读不动"在响应里同形；客户端会把游标重置、把默认当成对方的设置。
#[tokio::test]
async fn empty_results_are_reported_as_empty_not_fabricated() {
    let st = platform();
    let app = app(st.clone());
    let (uid, at, _) = login(&app, "tina", "dev-t").await;

    let (status, body) = get_prefs(&app, &at).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["values"].as_object().unwrap().is_empty());
    assert_eq!(
        body["head_seq"].as_i64().unwrap(),
        0,
        "没写过偏好的游标就是 0，不是编的"
    );
    // quiet_hours 没给 ≠ 免打扰时段=false：服务端必须自报"这一格我没拿到输入"
    assert_eq!(
        body["quiet_hours_known"], false,
        "客户端没说时服务端不得假装知道: {body}"
    );
    // 但策略判定仍然是可用的：默认值是产品行为，不是"读不到"
    assert_eq!(body["privacy"]["searchable_by_id"], true);

    // 空增量：200 + 空数组，不是错误、也不是整份快照
    let (status, sync) = call(
        &app,
        req("GET", "/api/preferences/sync?since_seq=0", None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sync}");
    assert!(sync["changes"].as_array().unwrap().is_empty());
    assert_eq!(sync["head_seq"].as_i64().unwrap(), 0);

    // 空作业列表
    let (_, jobs) = call(&app, req("GET", "/api/account/jobs", None, Some(&at))).await;
    assert!(jobs["jobs"].as_array().unwrap().is_empty());

    // 空结果不留痕：一次读也不该在库里造行
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = ?1",
            &uid
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1",
            &uid
        )
        .await,
        0
    );
}
