//! G17-03 的"全覆盖"底座：把授权矩阵里的**每一条私有端点**都打一遍未认证请求。
//!
//! 为什么需要它：单点用例写得再好，也只覆盖写用例的人想到的地方。矩阵是从源码
//! 扫出来的（`python -m sourceaudit authz sync`），所以这里的覆盖随源码增长，
//! 新加一个 `/api/...` 而忘了鉴权，这条测试会红。
//!
//! 期望的形状很窄：**401**（用户态）/ **401 或 403**（管理面，缺 `x-admin-token`）。
//! 200 是漏鉴权，404 是路由没挂或参数先行，500 是校验抛错而不是拒绝——都不是"拒绝"。
//!
//! 已知缺口（`security/release-reviews/blockers.json` 的 SEC-AUTHZ-012）不在本 sweep
//! 的断言范围内：那三个信箱端点**有**鉴权（401 通过），缺的是"参与者归属"校验，
//! 由 `authorization.rs` 的 AUTHZ-012 独立验证参与者归属（#230 已修复）。

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};

const MATRIX: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../security/threat-model/authz-matrix.json"
));

/// 路径参数占位。用固定值而不是随机值，失败信息才可复现。
fn concretize(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 16);
    let mut rest = path;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let close = rest[open..].find('}').expect("路径参数必须闭合") + open;
        let param = &rest[open + 1..close];
        // `conv` 的形状决定 owner 类型（d- 前缀是直聊），给个合法直聊 id
        out.push_str(if param == "conv" {
            "d-alice~bob"
        } else {
            "id0"
        });
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

fn is_bodyless(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "DELETE")
}

#[tokio::test]
async fn unauth_sweep_rejects_every_private_route() {
    let app = common::app(common::platform());
    let matrix: Value = serde_json::from_str(MATRIX).expect("authz-matrix.json 必须可解析");
    let rows = matrix["routes"].as_array().expect("routes 必须是数组");

    let mut checked = 0usize;
    let mut failures = Vec::new();
    for row in rows {
        let auth = row["auth"].as_str().unwrap_or_default();
        if auth == "public" {
            continue;
        }
        let method = row["method"].as_str().expect("method");
        let path = concretize(row["path"].as_str().expect("path"));
        let body = if is_bodyless(method) {
            None
        } else {
            Some(json!({}))
        };
        let (status, resp) = common::call(&app, common::req(method, &path, body, None)).await;

        // 已登记偏差（matrix 里的 `exempt`，必须有 issue）：只要求"未认证拿不到数据"，
        // 允许 422 这类"鉴权顺序不对"的形状。条目本身由 `sourceaudit authz check`
        // 强制带 reason + issue，不能用来悄悄放水。
        if row.get("exempt").is_some() {
            if status.is_success() {
                failures.push(format!("{method} {path}（exempt）→ 200：未认证居然成功了"));
            }
            checked += 1;
            continue;
        }

        let denied = match auth {
            // 管理面缺令牌：401（先被要求登录）或 403（登录不适用于管理面）都算正确拒绝
            "admin" => matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            _ => status == StatusCode::UNAUTHORIZED,
        };
        if !denied {
            failures.push(format!("{method} {path}（{auth}）→ {status} {resp}"));
        }
        checked += 1;
    }

    assert!(
        failures.is_empty(),
        "以下私有端点在未认证时没有拒绝（应为 401/403）：\n{}",
        failures.join("\n")
    );
    assert!(
        checked >= 100,
        "只扫到 {checked} 条私有端点：矩阵可能没生成，或路径前缀变了"
    );
}

/// 反面对照：真正的公开端点不要求 `Authorization` 头。
///
/// `POST /api/login` 用错密码当然返回 401——那是**凭据错误**，不是"缺少会话"。
/// 所以分开断言：登录只看错误语义，其余公开面看"不是 401"。
///
/// 注意：`GET /api/profile/{user_id}` 自 S-01/IR-071 起**不再是公开端点**
/// （`OptionalAuthed` + 域层 `profile_view` 强制会话），其匿名契约由
/// [`anonymous_profile_is_uniformly_rejected_and_others_see_minimal_fields`] 锁定，
/// 通用 sweep 也会对矩阵里的 `optional` 行打匿名 401。
#[tokio::test]
async fn public_routes_do_not_demand_a_session() {
    let app = common::app(common::platform());

    for (method, path, body) in [("POST", "/api/captcha", Some(json!({"purpose": "login"})))] {
        let (status, resp) = common::call(&app, common::req(method, path, body, None)).await;
        assert_ne!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {path} 被矩阵标为公开却要求登录：{status} {resp}"
        );
    }

    let (status, resp) = common::call(
        &app,
        common::req(
            "POST",
            "/api/login",
            Some(json!({"name": "nobody", "password": "pw-123456"})),
            None,
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "未知账号应当是凭据错误：{resp}"
    );
    let text = resp.to_string();
    assert!(
        text.contains("credentials") || text.contains("密码") || text.contains("账号"),
        "登录失败的错误语义应当指向凭据而不是「未登录」：{resp}"
    );
}

/// S-01/IR-071 契约：匿名访问 profile 必须 401，且"存在的 id / 不存在的 id /
/// 伪造 token"三者响应逐字一致（不可区分，不泄露存在性）；已登录访问他人 profile
/// 只能拿到 `{user_id,name,avatar}`、拿不到 `signature`；本人则含 `signature`。
#[tokio::test]
async fn anonymous_profile_is_uniformly_rejected_and_others_see_minimal_fields() {
    let app = common::app(common::platform());

    let (alice_id, _alice_token) = common::signup(&app, "alice").await;
    let (bob_id, bob_token) = common::signup(&app, "bob").await;
    let existing = format!("/api/profile/{alice_id}");
    let missing = "/api/profile/ffffffffffffffff";

    // 匿名：存在 / 不存在 / 伪造 token 必须都是 401 且响应体逐字一致。
    let (s1, b1) = common::call(&app, common::req("GET", &existing, None, None)).await;
    let (s2, b2) = common::call(&app, common::req("GET", missing, None, None)).await;
    let (s3, b3) = common::call(&app, common::req("GET", &existing, None, Some("deadbeef"))).await;
    assert_eq!(s1, StatusCode::UNAUTHORIZED, "匿名访问存在的 profile 必须 401：{b1}");
    assert_eq!(s2, StatusCode::UNAUTHORIZED, "匿名访问不存在的 profile 必须 401：{b2}");
    assert_eq!(s3, StatusCode::UNAUTHORIZED, "伪造 token 必须按匿名处理：{b3}");
    assert_eq!(b1, b2, "匿名对存在/不存在 id 的响应必须不可区分");
    assert_eq!(b1, b3, "伪造 token 必须与匿名拿到同一响应");
    assert_eq!(b1["code"].as_str(), Some("unauthorized"));
    assert!(b1.get("name").is_none() && b1.get("avatar").is_none(), "匿名响应不得携带资料字段：{b1}");

    // 已登录的他人（bob 与 alice 无好友/同群关系）：仅最小公开集，无 signature。
    let (status, body) = common::call(
        &app,
        common::req("GET", &existing, None, Some(&bob_token)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "登录用户应能读到最小资料：{body}");
    assert_eq!(body["user_id"].as_str(), Some(alice_id.as_str()));
    assert!(body["name"].as_str().is_some(), "name 应在最小公开集内：{body}");
    assert!(body["avatar"].as_str().is_some(), "avatar 应在最小公开集内：{body}");
    assert!(body.get("signature").is_none(), "他人 profile 不得返回 signature：{body}");
    let keys: std::collections::BTreeSet<&str> = body
        .as_object()
        .expect("profile 响应必须是 JSON 对象")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["avatar", "name", "user_id"]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        "他人 profile 只能有 user_id/name/avatar 三个字段：{body}"
    );

    // 本人：signature 字段存在（仅本人可见），作为"他人无 signature"的正向对照。
    let (self_status, self_body) = common::call(
        &app,
        common::req("GET", &format!("/api/profile/{bob_id}"), None, Some(&bob_token)),
    )
    .await;
    assert_eq!(self_status, StatusCode::OK, "本人读自己 profile 应 200：{self_body}");
    assert!(
        self_body.get("signature").is_some(),
        "本人 profile 应包含 signature 字段：{self_body}"
    );
}
