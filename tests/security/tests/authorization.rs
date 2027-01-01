//! G17-03 越权回归：跨用户 / 退群 / 撤设备 / 管理 scope / 会话撤销。
//!
//! 每个用例的结构都一样：**造两个真实账号**，用 B 的 token 打 A 的对象，
//! 期望 401/403/404。不 mock 存储、不直接调内部函数——那会绕过路由层的
//! 鉴权/提取器，正好漏掉最该测的那一层。
//!
//! 矩阵内用例的命名与 `security/threat-model/authz-matrix.json` 的 `test` 字段
//! 一一对应；`source-audit authz check` 会双向核对（矩阵→用例、用例→矩阵）。
//! `legacy_admin_surface_is_retired_on_public_router` 是 #683 R1 退役回归，
//! 对应路由已从矩阵移除，不绑定矩阵行。

use std::sync::Arc;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_content::favorites::{
    dispatch as favorite_dispatch, FavError, Favorites, InMemoryMedia, ObjectAuthority,
};

mod common;

use common::{app, assert_denied, call, create_group, platform, req, signup};

/// AUTHZ-001：注册即得到可用会话，但**没有 token 的私有面一律 401**。
#[tokio::test]
async fn unauth_private_surfaces_are_401() {
    let app = app(platform());
    // #682 PR2.4 B4：旧 `/api/favorites` 已随 platform 旧模块删除（收藏迁到
    // `/api/v1/favorites/actions/*`）；其 HTTP 匿名 401 由 server 挂载层
    // `favorites_mount` 的会话提取器测试覆盖，属主隔离见本文件 favorites_are_owner_scoped。
    for path in [
        "/api/me",
        "/api/friends",
        "/api/groups/mine",
        // #684：旧 `/api/wallet/balance` 已随 platform 钱包栈删除；唯一账本
        // commerce 的 `balance.get` 动作由 server 组合根挂载并在
        // server/tests/commerce_actions.rs 覆盖匿名 401 与会话自域读取。
        "/api/sessions",
        "/api/notification-rules",
    ] {
        let (status, body) = call(&app, req("GET", path, None, None)).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{path} 未登录应当 401，实际 {status} {body}"
        );
    }
}

/// AUTHZ-002：他人群的群信息不可读（404 或 403，不能返回内容）。
#[tokio::test]
async fn other_users_group_info_is_denied() {
    let app = app(platform());
    let (_a_id, a_tok) = signup(&app, "alice").await;
    let (_b_id, b_tok) = signup(&app, "bob").await;
    let gid = create_group(&app, &a_tok, "alice-private").await;

    let (status, body) = call(
        &app,
        req("GET", &format!("/api/groups/{gid}"), None, Some(&b_tok)),
    )
    .await;
    assert_denied(status, &body, "非成员读群信息");

    // 成员列表同样不可读（这是"谁在这个群里"的枚举面）
    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{gid}/members"),
            None,
            Some(&b_tok),
        ),
    )
    .await;
    assert_denied(status, &body, "非成员读成员列表");
}

/// AUTHZ-003：普通成员不能替群主拉人（管理 scope 必须真的要求 manager）。
#[tokio::test]
async fn plain_member_cannot_add_members() {
    let app = app(platform());
    let (_a_id, a_tok) = signup(&app, "owner-a").await;
    let (b_id, b_tok) = signup(&app, "member-b").await;
    let (c_id, _c_tok) = signup(&app, "outsider-c").await;

    let gid = create_group(&app, &a_tok, "with-b").await;
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{gid}/members"),
            Some(json!({"user_ids": [b_id]})),
            Some(&a_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "群主拉人应当成功：{body}");

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{gid}/members"),
            Some(json!({"user_ids": [c_id]})),
            Some(&b_tok),
        ),
    )
    .await;
    assert_denied(status, &body, "普通成员拉人");
}

/// AUTHZ-004：退群后立刻失去该群的全部读权限（历史可见性边界）。
#[tokio::test]
async fn left_member_loses_access() {
    let app = app(platform());
    let (_a_id, a_tok) = signup(&app, "owner-x").await;
    let (c_id, c_tok) = signup(&app, "leaver-c").await;
    let gid = create_group(&app, &a_tok, "join-then-leave").await;
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{gid}/members"),
            Some(json!({"user_ids": [c_id]})),
            Some(&a_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "拉人应当成功：{body}");

    // 在群里时能读
    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{gid}/members"),
            None,
            Some(&c_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "成员应当能读成员列表：{body}");

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{gid}/leave"),
            None,
            Some(&c_tok),
        ),
    )
    .await;
    assert!(status.is_success(), "退群应当成功：{status} {body}");

    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{gid}/members"),
            None,
            Some(&c_tok),
        ),
    )
    .await;
    assert_denied(status, &body, "退群后读成员列表");
}

/// AUTHZ-005：登出后旧 token 立即失效（撤设备/撤会话的读面）。
#[tokio::test]
async fn logged_out_token_is_unauthorized() {
    let app = app(platform());
    let (_a_id, a_tok) = signup(&app, "logout-a").await;
    let (status, _) = call(&app, req("GET", "/api/me", None, Some(&a_tok))).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(&app, req("POST", "/api/logout", None, Some(&a_tok))).await;
    // 204 无正文是当前形状；这里只要求"成功"，不锁死 200/204
    assert!(
        status.is_success(),
        "logout 应当成功（2xx），实际 {status} {body}"
    );

    let (status, body) = call(&app, req("GET", "/api/me", None, Some(&a_tok))).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "登出后旧 token 应当 401：{status} {body}"
    );
}

/// AUTHZ-006：B 撤销不了 A 的会话，且 A 的会话必须仍然可用。
///
/// 只断言"返回非 2xx"不够——实现可能是"返回成功但什么都没删"。
/// 所以这里断言**效果**：撤销之后 A 仍然 200。
#[tokio::test]
async fn cross_user_session_revoke_has_no_effect() {
    let app = app(platform());
    let (_a_id, a_tok) = signup(&app, "victim-a").await;
    let (_b_id, b_tok) = signup(&app, "attacker-b").await;

    let (status, body) = call(&app, req("GET", "/api/sessions", None, Some(&a_tok))).await;
    assert_eq!(status, StatusCode::OK, "sessions: {body}");
    // 形状是 `{sessions:[...], push_devices:[...]}`：sid 是唯一对外标识
    let sid = body["sessions"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(|row| row["sid"].as_str())
        .expect("sessions.sessions[0] 里应当有 sid")
        .to_string();

    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/sessions/{sid}/revoke"),
            None,
            Some(&b_tok),
        ),
    )
    .await;
    assert_denied(status, &body, "跨用户撤销他人会话");

    let (status, body) = call(&app, req("GET", "/api/me", None, Some(&a_tok))).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "A 的会话被 B 打了一下就失效了：{body}"
    );
}

/// AUTHZ-007：旧公网 `/api/admin/*` 管理面已全部退役（R1 返工）。
///
/// 无论匿名、普通用户 token、错误/静态管理令牌，甚至任意凭据，公网 router
/// 对所有旧管理路由都必须返回 404；管理处置只存在于嵌入式 admin 的进程内
/// `AdminOpsDesk` / `ReportDesk` / `ModerationDesk` 直调面。用户面
/// `/api/reports` 与 `/api/moderation/check` 仍保留。
#[tokio::test]
async fn legacy_admin_surface_is_retired_on_public_router() {
    let app = app(platform());
    let (_a_id, a_tok) = signup(&app, "normal-user").await;

    let retired: &[(&str, &str)] = &[
        ("POST", "/api/admin/identity/users/u1/suspend"),
        ("POST", "/api/admin/identity/users/u1/unsuspend"),
        ("POST", "/api/admin/identity/devices/d1/revoke"),
        ("POST", "/api/admin/identity/groups/g1/govern"),
        ("POST", "/api/admin/identity/users/u1/privacy/delete"),
        ("GET", "/api/admin/identity/users/u1/privacy/jobs/j1"),
        (
            "GET",
            "/api/admin/identity/users/u1/privacy/jobs/j1/artifact",
        ),
        ("GET", "/api/admin/identity/users/u1"),
        ("GET", "/api/admin/identity/devices/d1"),
        ("GET", "/api/admin/identity/groups/g1"),
        ("GET", "/api/admin/moderation/queue"),
        ("POST", "/api/admin/moderation/m1/release"),
        ("POST", "/api/admin/moderation/m1/reject"),
        ("PUT", "/api/admin/moderation/mode"),
        ("GET", "/api/admin/reports"),
        ("POST", "/api/admin/reports/r1/triage"),
        ("POST", "/api/admin/reports/r1/act"),
        ("POST", "/api/admin/reports/r1/close"),
        ("POST", "/api/admin/reports/r1/reject"),
    ];

    for (method, path) in retired {
        for (label, token, admin) in [
            ("无凭据", None, None),
            ("普通用户 token", Some(a_tok.as_str()), None),
            ("错误管理令牌", Some(a_tok.as_str()), Some("wrong-admin")),
            ("静态管理令牌", None, Some(common::ADMIN_TOKEN)),
            (
                "普通 token + 静态管理令牌",
                Some(a_tok.as_str()),
                Some(common::ADMIN_TOKEN),
            ),
        ] {
            let mut req = req(method, path, Some(json!({})), token);
            if let Some(admin) = admin {
                req.headers_mut()
                    .insert("x-admin-token", admin.parse().expect("header value"));
            }
            let (status, body) = call(&app, req).await;
            assert_eq!(
                status,
                StatusCode::NOT_FOUND,
                "{method} {path}（{label}）应当 404，实际 {status} {body}"
            );
        }
    }

    // 用户路由仍在：举报自查需要登录，登录后 200；审核检查同样需要登录。
    let (status, _) = call(&app, req("GET", "/api/reports", None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "匿名 /api/reports 应 401");
    let (status, body) = call(&app, req("GET", "/api/reports", None, Some(&a_tok))).await;
    assert_eq!(status, StatusCode::OK, "/api/reports 应保留: {body}");
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/moderation/check",
            Some(json!({"text": "hello"})),
            None,
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "匿名 /api/moderation/check 应 401"
    );
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/moderation/check",
            Some(json!({"text": "hello"})),
            Some(&a_tok),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "/api/moderation/check 应保留: {body}"
    );
}

// AUTHZ-008（媒体对象属主隔离）在 #683 收口后不再由本独立 security workspace 覆盖：
// 旧 platform 私有 `POST/GET /api/media` 路由已删除，媒体 HTTP 面统一在 server 组合根
// 挂载的 `/api/v1/*`（`wxlike-media`）。属主可读 / 外人 403 / 匿名 401 / 签名能力
// 例外的权威回归位于 `crates/features/media`（access 授权）与
// `server/tests/media_mount.rs`（匿名、错 token、有效会话、签名 URL 篡改与外人）。
// 本 workspace 的 common::app 仅 merge relations 挂载（不挂 media 栈），故移除该死路由用例（不 ignore）。

/// AUTHZ-009：收藏是属主私有的（跨用户按 id 直取必须 404/403，不能返回内容）。
///
/// #682 PR2.4 B4：旧 platform `POST/GET /api/favorites` 路由已删除（收藏域迁到
/// `/api/v1/favorites/actions/*`，由 server 挂载层 `favorites_mount` 经 `UserSession`
/// 提取器鉴权）。本独立 security workspace 的 HTTP 栈不挂 favorites action 面，故这里直接驱动
/// **真实收藏域 action 栈**（`wxlike_content::favorites::dispatch` + `Favorites` 服务
/// + 属主过滤），保留“属主可读 / 跨用户拒绝”的等价断言；不删测、不 ignore。
/// HTTP 层匿名 401 由 server crate 的 `favorites_mount` 会话测试覆盖。
#[tokio::test]
async fn favorites_are_owner_scoped() {
    let app = app(platform());
    let (a_id, _a_tok) = signup(&app, "fav-owner").await;
    let (b_id, _b_tok) = signup(&app, "fav-peeker").await;

    // 真实收藏服务（独立内存库）+ 允许所有对象的测试权威（本用例聚焦属主隔离）。
    let favorites = Favorites::open(
        None,
        Arc::new(InMemoryMedia::default()),
        Arc::new(AllowAllObjects),
    )
    .expect("open favorites service");

    // 属主经新 action `favorite.object.add` 建一条对象收藏（先授权后落库）。
    let add = favorite_dispatch(
        &favorites,
        "favorite.object.add",
        &json!({"kind": "moment", "id": "m-owner-1", "snapshot_label": "只有我能看"}),
        &a_id,
    )
    .await
    .expect("owner add favorite via action stack");
    let fid = add["id"]
        .as_str()
        .unwrap_or_else(|| panic!("收藏没返回 id: {add}"))
        .to_string();

    // 属主经 `favorite.get` 可读自己的收藏。
    let own = favorite_dispatch(&favorites, "favorite.get", &json!({"id": fid}), &a_id)
        .await
        .expect("属主读自己的收藏");
    assert_eq!(own["id"].as_str(), Some(fid.as_str()));

    // 跨用户：b 用同一 id 直取必须被拒（域内 `WHERE id=? AND user_id=?`，NotFound 防探测）。
    let denied = favorite_dispatch(&favorites, "favorite.get", &json!({"id": fid}), &b_id).await;
    assert!(
        matches!(
            denied,
            Err(FavError::NotFound(_)) | Err(FavError::Forbidden(_))
        ),
        "跨用户读收藏必须被拒（404/403 语义），实际: {denied:?}"
    );
}

/// 测试用对象权威：允许所有对象可见（属主隔离用例不关心对象可见性裁决本身）。
struct AllowAllObjects;

#[async_trait::async_trait]
impl ObjectAuthority for AllowAllObjects {
    async fn visible(
        &self,
        _viewer: &str,
        _kind: &str,
        _source_id: &str,
    ) -> Result<bool, wxlike_content::ContentError> {
        Ok(true)
    }

    async fn snapshot_label(
        &self,
        _kind: &str,
        _source_id: &str,
    ) -> Result<String, wxlike_content::ContentError> {
        Ok(String::new())
    }
}

// AUTHZ-010（余额只属于会话本人、客户端塞 user_id 不能换人）已随旧 platform
// `/api/wallet` 栈删除迁移到唯一账本：`server/tests/commerce_actions.rs::
// balance_and_statement_are_self_scoped_reads` 打真实 Stack 的
// `POST /api/v1/commerce/actions/balance.get`，actor 只来自会话令牌、不信请求体
// 自报（见 commerce_actions.rs 头部不变量与 balance.get 自域断言）。本 security
// common::app 仅 merge relations（不挂载 commerce 动作面），故不在此重复旧路由用例。

/// AUTHZ-011：写命令重复提交必须幂等（同 Idempotency-Key 不产生第二个群）。
#[tokio::test]
async fn duplicate_group_create_is_idempotent() {
    let app = app(platform());
    let (_a_id, a_tok) = signup(&app, "idem-a").await;

    let body = json!({"name": "idempotent-group"});
    let (s1, first) = call(
        &app,
        common::req_with_headers(
            "POST",
            "/api/groups",
            Some(body.clone()),
            Some(&a_tok),
            &[("idempotency-key", "sec-idem-1")],
        ),
    )
    .await;
    let (s2, second) = call(
        &app,
        common::req_with_headers(
            "POST",
            "/api/groups",
            Some(body),
            Some(&a_tok),
            &[("idempotency-key", "sec-idem-1")],
        ),
    )
    .await;
    assert_eq!(s1, StatusCode::OK, "第一次建群：{first}");
    assert_eq!(s2, StatusCode::OK, "重放应当复用结果：{second}");
    assert_eq!(
        first["group_id"], second["group_id"],
        "同一幂等键建出了两个群：{first} vs {second}"
    );

    let (status, mine) = call(&app, req("GET", "/api/groups/mine", None, Some(&a_tok))).await;
    assert_eq!(status, StatusCode::OK);
    let count = mine.as_array().map(|a| a.len()).unwrap_or(0);
    assert_eq!(count, 1, "重放后应当只有一个群，实际 {count}: {mine}");
}

/// AUTHZ-012：#230 修复后的独立回归，非参与者不能读写直聊信箱。
#[tokio::test]
async fn direct_conv_mailbox_requires_participation() {
    let app = app(platform());
    let (a_id, _a_tok) = signup(&app, "dm-alice").await;
    let (b_id, _b_tok) = signup(&app, "dm-bob").await;
    let (_c_id, c_tok) = signup(&app, "dm-eve").await;

    for conv in [format!("d-{a_id}~{b_id}"), format!("d-{b_id}~{a_id}")] {
        for (method, suffix, body) in [
            ("GET", "unread", None),
            ("GET", "sync?version=0", None),
            ("POST", "read", Some(json!({"seq": 1}))),
        ] {
            let path = format!("/api/conv/{conv}/{suffix}");
            let (status, response) = call(&app, req(method, &path, body, Some(&c_tok))).await;
            assert_denied(status, &response, &format!("非参与者 {method} {path}"));
        }
    }
}

/// AUTHZ-013：拉黑后对方发不了陌生人消息；解除后恢复。
///
/// 只断言"被拒绝"不够——如果陌生人消息本来就发不出去（默认关），
/// 这条用例会在没测到拉黑的情况下通过。所以先建立"能发"的基线，
/// 再拉黑，再解除，三段都断言。
#[tokio::test]
async fn blocking_hides_stranger_messages() {
    let app = app(platform());
    let (a_id, a_tok) = signup(&app, "block-owner").await;
    let (b_id, b_tok) = signup(&app, "block-sender").await;

    // 基线：A 允许陌生人消息
    let (status, body) = call(
        &app,
        req(
            "PUT",
            "/api/settings/strangers",
            Some(json!({"allow": true})),
            Some(&a_tok),
        ),
    )
    .await;
    assert!(status.is_success(), "设置陌生人开关：{status} {body}");

    let send = |token: &str, to: &str| {
        req(
            "POST",
            "/api/stranger/messages",
            Some(json!({"to_uid": to, "text": "hello"})),
            Some(token),
        )
    };

    let (status, body) = call(&app, send(&b_tok, &a_id)).await;
    assert_eq!(status, StatusCode::OK, "基线应当能发：{status} {body}");

    let (status, body) = call(
        &app,
        req("PUT", &format!("/api/blocks/{b_id}"), None, Some(&a_tok)),
    )
    .await;
    assert!(status.is_success(), "拉黑：{status} {body}");

    let (status, body) = call(&app, send(&b_tok, &a_id)).await;
    assert_denied(status, &body, "被拉黑后发陌生人消息");

    // 解除后恢复，证明上一条的拒绝来自拉黑而不是别的状态
    let (status, body) = call(
        &app,
        req("DELETE", &format!("/api/blocks/{b_id}"), None, Some(&a_tok)),
    )
    .await;
    assert!(status.is_success(), "解除拉黑：{status} {body}");

    let (status, body) = call(&app, send(&b_tok, &a_id)).await;
    assert_eq!(status, StatusCode::OK, "解除后应当恢复：{status} {body}");
}

/// AUTHZ-014：审计与设备面不得回吐凭证。
///
/// 检查的是**键名**而不是全文搜 "token"：`push_devices[].device_token` 是推送令牌
/// （属主自己的设备标识，产品上必须显示），而会话 token 是可直接冒用的凭证，
/// 两者不能混为一谈。这里禁止的是后者。
#[tokio::test]
async fn audit_surfaces_do_not_leak_secrets() {
    let app = app(platform());
    let (_uid, tok) = signup(&app, "audit-owner").await;
    let (status, me) = call(&app, req("GET", "/api/me", None, Some(&tok))).await;
    assert_eq!(status, StatusCode::OK);

    // `/api/devices` 已随 #684 3B-2 迁至 server `identity_mount`；本独立
    // security workspace 只挂 `Platform::router`，无法挂载 server 栈，故不在此
    // 断言。认证态设备列表不泄 token/密钥字段的检查迁到
    // `server/tests/identity_mount_devices_keys.rs` 的认证用例覆盖。
    for path in ["/api/audit/self", "/api/sessions", "/api/me"] {
        let (status, body) = call(&app, req("GET", path, None, Some(&tok))).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        let keys = json_keys(&body);
        for forbidden in [
            "token",
            "password",
            "password_hash",
            "session_token",
            "secret",
            "private_key",
            "identity_signing",
            "ciphertext",
        ] {
            assert!(
                !keys.contains(forbidden),
                "{path} 回吐了凭证类字段 `{forbidden}`：{body}"
            );
        }
        // 会话 token 本身绝不能出现在任何响应里（即使键名被改了）
        assert!(
            !body.to_string().contains(&tok),
            "{path} 的响应里出现了本次会话的 token 明文"
        );
    }
    assert!(!me.to_string().contains(&tok), "/api/me 回吐了 token");
}

fn json_keys(value: &serde_json::Value) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                out.insert(k.clone());
                out.extend(json_keys(v));
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                out.extend(json_keys(item));
            }
        }
        _ => {}
    }
    out
}
