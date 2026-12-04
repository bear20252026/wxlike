//! rbac_matrix：由 crates/admin/tests/d3_rbac_mfa.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：RBAC 角色矩阵/写闸门/目标校验/未知 op。

use super::*;

#[tokio::test]
async fn no_mfa_means_no_write_for_every_role() {
    let (_dir, _p, app, _base) = live("d3-no-mfa").await;
    let router = app.router();
    // 三个角色都试：没验码的会话一律 403，且平台完全没被动过
    for (name, role) in [
        ("v-no-mfa", Role::Viewer),
        ("m-no-mfa", Role::Moderator),
        ("s-no-mfa", Role::Superadmin),
    ] {
        let token = login(&app, name, role);
        for op in OPS {
            let body = op_body(op.id);
            let (status, resp) = call(
                &router,
                req(
                    "POST",
                    &format!("/api/op/{}", op.id),
                    Some(body),
                    Some(&token),
                ),
            )
            .await;
            match role {
                // viewer 先撞角色门（顺序是刻意的：换会话也解决不了权限）
                Role::Viewer => {
                    assert_eq!(status, StatusCode::FORBIDDEN, "{}: {resp}", op.id);
                    assert!(
                        resp["error"].as_str().unwrap().contains("viewer"),
                        "要说清是哪个角色不够: {resp}"
                    );
                    assert!(
                        !resp["error"].as_str().unwrap().contains("TOTP"),
                        "角色不够时不该把原因说成 MFA: {resp}"
                    );
                }
                _ => {
                    assert_eq!(status, StatusCode::FORBIDDEN, "{}: {resp}", op.id);
                    let msg = resp["error"].as_str().unwrap();
                    // 门的顺序是刻意的：moderator 碰 destructive 时先报角色，
                    // 因为"去开 MFA"根本解决不了权限不足。
                    if op.capability == Capability::Destructive && role == Role::Moderator {
                        assert!(
                            msg.contains("destructive") && msg.contains("superadmin"),
                            "{msg}"
                        );
                        assert!(!msg.contains("动态码"), "角色不够时不该提 MFA: {msg}");
                    } else {
                        assert!(msg.contains("动态码"), "{msg}");
                        assert!(
                            msg.contains("/api/login") || msg.contains("enroll"),
                            "要给出修的路: {msg}"
                        );
                    }
                }
            }
        }
    }
    // 证明"没碰到平台"：对账一行都没落，工单状态没动
    let (_, stats) = call(&router, req("GET", "/api/stats", None, Some(ADMIN_TOKEN))).await;
    assert_eq!(
        stats["last_reconcile"],
        serde_json::Value::Null,
        "被拒的对账不该在平台留下运行记录: {stats}"
    );
    let (_, queue) = call(&router, req("GET", "/api/reports", None, Some(ADMIN_TOKEN))).await;
    assert_eq!(queue["rows"][0]["ticket"]["state"], json!("open"));
    // 但被拒的尝试全部留痕
    let (_, log) = call(
        &router,
        req("GET", "/api/oplog?status=denied", None, Some(ADMIN_TOKEN)),
    )
    .await;
    assert_eq!(
        log["total"].as_i64().unwrap() as usize,
        OPS.len() * 3,
        "三个角色 × 目录里每条操作，被拒也要各记一行: {log}"
    );
}

#[tokio::test]
async fn static_token_cannot_write_at_all() {
    let (_dir, _p, app, _base) = live("d3-static").await;
    let router = app.router();
    for op in OPS {
        let (status, body) = call(
            &router,
            req(
                "POST",
                &format!("/api/op/{}", op.id),
                Some(op_body(op.id)),
                Some(ADMIN_TOKEN),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}: {body}", op.id);
        assert!(
            body["error"].as_str().unwrap().contains("静态令牌"),
            "{body}"
        );
    }
    let (_, log) = call(&router, req("GET", "/api/oplog", None, Some(ADMIN_TOKEN))).await;
    assert_eq!(
        log["total"],
        json!(0),
        "匿名（静态令牌）尝试不进留痕，因为无法归因到人"
    );
}

// ---------------------------------------------------------------------------
// 有 MFA 的会话：写真的到平台
// ---------------------------------------------------------------------------

#[tokio::test]
async fn role_matrix_who_can_do_what() {
    let (_dir, _p, app, _base) = live("d3-matrix").await;
    let router = app.router();
    let viewer = login_mfa(&app, "v1", Role::Viewer);
    let moderator = login_mfa(&app, "m1", Role::Moderator);
    let superadmin = login_mfa(&app, "s1", Role::Superadmin);

    let (_, queue) = call(&router, req("GET", "/api/reports", None, Some(ADMIN_TOKEN))).await;
    let id = queue["rows"][0]["id"].as_str().unwrap().to_string();
    let (_, held) = call(
        &router,
        req("GET", "/api/moderation", None, Some(ADMIN_TOKEN)),
    )
    .await;
    let held_id = held["rows"][0]["id"].as_str().unwrap().to_string();

    let post = |token: &str, op: &str, body: serde_json::Value| {
        let router = router.clone();
        let op = op.to_string();
        let token = token.to_string();
        tokio::spawn(async move {
            call(
                &router,
                req("POST", &format!("/api/op/{op}"), Some(body), Some(&token)),
            )
            .await
        })
    };

    // viewer：什么都不能写
    let (status, body) = post(&viewer, "report.triage", json!({"target": id, "note": "n"}))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // moderator：能分诊/结案/驳回/放行/对账，不能处罚、不能丢弃内容、不能切模式
    let (status, _) = post(
        &moderator,
        "report.triage",
        json!({"target": id, "note": "分诊"}),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK);
    let (status, body) = post(&moderator, "moderation.release", json!({"target": held_id}))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "放行是 write: {body}");
    let (status, body) = post(&moderator, "wallet.reconcile", json!({}))
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "对账是 write: {body}");
    assert_eq!(body["result"]["ok"], json!(true), "seed 的账本是守恒的");
    for (op, body) in [
        (
            "report.act",
            json!({"target": id, "note": "警告", "action": "warn"}),
        ),
        ("moderation.reject", json!({"target": held_id})),
        ("moderation.mode", json!({"mode": "post_review"})),
    ] {
        let (status, resp) = post(&moderator, op, body).await.unwrap();
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "moderator 不该能做 {op}: {resp}"
        );
        assert!(
            resp["error"].as_str().unwrap().contains("destructive"),
            "{resp}"
        );
    }

    // superadmin：全量
    let (status, resp) = post(
        &superadmin,
        "report.act",
        json!({"target": id, "note": "确认是广告号", "action": "warn"}),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["result"]["state"], json!("actioned"));
    assert_eq!(resp["result"]["action"], json!({"action": "warn"}));
    let (status, resp) = post(
        &superadmin,
        "moderation.mode",
        json!({"mode": "post_review"}),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::OK, "204 也算成功: {resp}");
    // 现在工单已经 actioned，只有 reject/close 可走；再确认非法流转会 502
    let (status, resp) = post(
        &superadmin,
        "report.triage",
        json!({"target": id, "note": "重复分诊"}),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::BAD_GATEWAY, "非法流转要转述: {resp}");
    assert!(
        resp["error"]
            .as_str()
            .unwrap()
            .contains("illegal state transition"),
        "{resp}"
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
    assert_eq!(log["total"], json!(1), "被平台拒绝也要留痕: {log}");
    assert_eq!(log["rows"][0]["op"], json!("report.triage"));
    assert!(log["rows"][0]["detail"].as_str().unwrap().contains("409"));
}

#[tokio::test]
async fn mute_action_carries_its_duration_and_ban_needs_superadmin() {
    let (_dir, p, app, _base) = live("d3-act").await;
    let router = app.router();
    let moderator = login_mfa(&app, "m2", Role::Moderator);
    let superadmin = login_mfa(&app, "s2", Role::Superadmin);
    let (_, queue) = call(&router, req("GET", "/api/reports", None, Some(ADMIN_TOKEN))).await;
    let id = queue["rows"][0]["id"].as_str().unwrap().to_string();
    call(
        &router,
        req(
            "POST",
            "/api/op/report.triage",
            Some(json!({"target": id, "note": "分诊"})),
            Some(&superadmin),
        ),
    )
    .await;

    // 缺时长的 mute：不许猜
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/op/report.act",
            Some(json!({"target": id, "note": "禁言", "action": "mute"})),
            Some(&superadmin),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("duration"),
        "{body}"
    );

    // 带时长的 mute（时长写在顶层，也接受写在 action 对象里）
    let (status, resp) = call(
        &router,
        req(
            "POST",
            "/api/op/report.act",
            Some(json!({"target": id, "note": "禁言一小时", "action": "mute", "duration_ms": 3_600_000})),
            Some(&superadmin),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(
        resp["result"]["action"],
        json!({"action": "mute", "duration_ms": 3_600_000})
    );

    // ban 是 destructive：另开一张已分诊的工单，用 moderator 试，必须被角色门挡下
    let fresh = p
        .create_report(
            &p.user_id_by_name("carol").unwrap().unwrap(),
            "user",
            &p.user_id_by_name("dave").unwrap().unwrap(),
            wxlike_report::Reason::Fraud,
            "疑似诈骗号",
        )
        .unwrap();
    p.triage_report(&fresh.id, "seed", "先分诊").unwrap();
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/op/report.act",
            Some(json!({"target": fresh.id, "note": "封号", "action": "ban"})),
            Some(&moderator),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "ban 要 superadmin: {body}");
    assert!(
        body["error"].as_str().unwrap().contains("moderator"),
        "{body}"
    );
    // 平台侧这张工单还停在 triaged：处置根本没发生过
    let (_, one) = call(
        &router,
        req(
            "GET",
            &format!("/api/reports/{}", fresh.id),
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(one["ticket"]["state"], json!("triaged"), "{one}");
    assert_eq!(one["ticket"]["action"], serde_json::Value::Null);
    // superadmin 来就成
    let (status, resp) = call(
        &router,
        req(
            "POST",
            "/api/op/report.act",
            Some(json!({"target": fresh.id, "note": "确认诈骗", "action": "ban"})),
            Some(&superadmin),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["result"]["action"], json!({"action": "ban"}));
    // 平台审计里也有这条（report.action 由平台落）
    let (_, audit) = call(
        &router,
        req(
            "GET",
            &format!("/api/audit?action=report.action&target={}", fresh.id),
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(
        audit["total"],
        json!(1),
        "处置必须在平台审计里看得见: {audit}"
    );
    assert_eq!(audit["rows"][0]["actor"], json!("s2"));
}

#[tokio::test]
async fn target_shape_is_checked_before_the_socket_and_logged() {
    let (_dir, _p, app, _base) = live("d3-target").await;
    let router = app.router();
    let superadmin = login_mfa(&app, "s3", Role::Superadmin);
    for nasty in ["/../../etc/passwd", "a/b", "id\nX-Evil: 1", ""] {
        let (status, body) = call(
            &router,
            req(
                "POST",
                "/api/op/report.triage",
                Some(json!({"target": nasty, "note": "越权尝试"})),
                Some(&superadmin),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{nasty:?}: {body}"
        );
    }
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
    assert!(
        log["total"].as_i64().unwrap() >= 3,
        "被形状校验挡下的尝试也要留痕: {log}"
    );
    for row in log["rows"].as_array().unwrap() {
        assert_eq!(row["status"], json!("denied"));
        assert_eq!(
            row["upstream"],
            json!(""),
            "没发出去的请求不该有路径: {row}"
        );
    }
}

#[tokio::test]
async fn unknown_op_is_422_and_recorded_as_unknown_capability() {
    let (_dir, _p, app, _base) = live("d3-unknown").await;
    let router = app.router();
    let superadmin = login_mfa(&app, "s4", Role::Superadmin);
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/op/report.detele",
            Some(json!({"target": "abc", "note": "拼错"})),
            Some(&superadmin),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("/api/ops"),
        "{body}"
    );
    let (_, log) = call(
        &router,
        req(
            "GET",
            "/api/oplog?op=report.detele",
            None,
            Some(ADMIN_TOKEN),
        ),
    )
    .await;
    assert_eq!(log["total"], json!(1));
    assert_eq!(log["rows"][0]["capability"], json!("unknown"));
    assert_eq!(log["rows"][0]["status"], json!("denied"));
}

// ---------------------------------------------------------------------------
// 独立进程的内存态：这条是"为什么不直接写库"的证据
// ---------------------------------------------------------------------------
