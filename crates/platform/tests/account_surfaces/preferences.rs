//! preferences：由 account_surfaces.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn preferences_round_trip_is_per_user_and_the_policy_layer_decides() {
    let st = platform();
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;

    let (status, body) = put_prefs(
        &app,
        &at,
        json!({
            "patch": {"notify.dm": "off", "privacy.discover_by_phone": "on"},
            "device_id": "dev-a",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"]["notify.dm"], "off");
    assert_eq!(body["values"]["privacy.discover_by_phone"], "on");
    // 生效判定出自 wxlike-security::privacy，不在平台侧重读一遍键
    assert_eq!(
        body["privacy"]["searchable_by_phone"], true,
        "刚打开的手机号可搜必须反映到判定上: {body}"
    );
    assert_eq!(
        body["privacy"]["searchable_by_id"], true,
        "没动过的键用产品默认值"
    );
    assert_eq!(
        body["notify"]["dm"]["deliver"], false,
        "关掉.dm 就不该再投递"
    );
    assert_eq!(
        body["notify"]["group"]["deliver"], true,
        "dm 的开关不能连累别的类别"
    );
    assert_eq!(
        body["notify"]["call"]["deliver"], true,
        "@我/通话是硬放行的类别"
    );
    assert!(body["head_seq"].as_i64().unwrap() >= 2, "{body}");

    // 写没写进库——响应说写了不算
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = ?1",
            &alice
        )
        .await,
        2
    );

    // 逐用户：bob 一个字节都看不到
    let (status, body) = get_prefs(&app, &bt).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body["values"].as_object().unwrap().is_empty(),
        "偏好跨用户了: {body}"
    );
    assert_eq!(
        body["privacy"]["searchable_by_phone"], false,
        "bob 没开过手机号可搜"
    );

    // 免打扰时段由客户端声明，判定仍在策略层：响铃关掉、投递不变
    let (status, body) = call(
        &app,
        req("GET", "/api/preferences?quiet_hours=true", None, Some(&bt)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["notify"]["group"]["deliver"].as_bool().unwrap());
    assert!(
        !body["notify"]["group"]["sound"].as_bool().unwrap(),
        "免打扰时段不该响: {body}"
    );

    // 没有令牌一律 401
    let (status, _) = call(&app, req("GET", "/api/preferences", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(
        &app,
        req(
            "PUT",
            "/api/preferences",
            Some(json!({"patch": {"notify.dm": "off"}})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn preferences_refuse_unknown_keys_without_writing_anything() {
    let st = platform();
    let app = app(st.clone());
    let (_uid, tok) = signup(&app, "carol").await;

    // `theme` 是本地偏好，走服务端通道必须被拒（白名单是封闭集合）
    let (status, body) = put_prefs(&app, &tok, json!({"patch": {"theme": "dark"}})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, _) = put_prefs(&app, &tok, json!({"patch": {"notify.dm": "o\u{7}ff"}})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "控制字符要拒");
    let (status, _) = put_prefs(&app, &tok, json!({"patch": {}})).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "空补丁是客户端漏字段"
    );

    // 被拒的那一批一行都没落库（不是"写了一半再报错"）
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = ?1",
            &_uid
        )
        .await,
        0
    );

    // 混合补丁也不能部分写入
    let (status, _) = put_prefs(
        &app,
        &tok,
        json!({"patch": {"notify.dm": "off", "theme": "dark"}}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = ?1",
            &_uid
        )
        .await,
        0,
        "一个键非法就不能写任何其他键"
    );
}

#[tokio::test]
async fn preferences_sync_returns_the_increment_not_a_full_snapshot() {
    let st = platform();
    let app = app(st.clone());
    let (uid, tok) = signup(&app, "dave").await;

    let (status, first) = put_prefs(&app, &tok, json!({"patch": {"notify.dm": "off"}})).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let head_after_first = first["head_seq"].as_i64().unwrap();
    put_prefs(
        &app,
        &tok,
        json!({"patch": {"privacy.read_receipts": "off"}, "device_id": "dev-b"}),
    )
    .await;

    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/preferences/sync?since_seq={head_after_first}"),
            None,
            Some(&tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let changes = body["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "增量只有一条: {body}");
    assert_eq!(changes[0]["key"], "privacy.read_receipts");
    assert_eq!(changes[0]["device_id"], "dev-b", "设备归属要真的记下来");
    assert!(body["head_seq"].as_i64().unwrap() > head_after_first);

    // 幂等：同一段补丁再提交一次不产生第二行（值相同、游标仍是最新）
    let (status, again) = put_prefs(
        &app,
        &tok,
        json!({"patch": {"privacy.read_receipts": "off"}, "device_id": "dev-b"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["values"]["privacy.read_receipts"], "off");
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = ?1",
            &uid
        )
        .await,
        2,
        "UPSERT 不该把同一键插成两行"
    );
}
