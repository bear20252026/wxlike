//! S-01/IR-071 profile 可见性契约（独立测试目标，避免 `sweep.rs` 膨胀）。
//!
//! 匿名访问 profile 必须 401，且"存在的 id / 不存在的 id / 伪造 token"三者响应
//! 逐字一致（不可区分，不泄露存在性）；已登录访问他人 profile 只能拿到
//! `{user_id,name,avatar}`、拿不到 `signature`；本人则含 `signature`。

mod common;

use axum::http::StatusCode;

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
    assert_eq!(
        s1,
        StatusCode::UNAUTHORIZED,
        "匿名访问存在的 profile 必须 401：{b1}"
    );
    assert_eq!(
        s2,
        StatusCode::UNAUTHORIZED,
        "匿名访问不存在的 profile 必须 401：{b2}"
    );
    assert_eq!(
        s3,
        StatusCode::UNAUTHORIZED,
        "伪造 token 必须按匿名处理：{b3}"
    );
    assert_eq!(b1, b2, "匿名对存在/不存在 id 的响应必须不可区分");
    assert_eq!(b1, b3, "伪造 token 必须与匿名拿到同一响应");
    assert_eq!(b1["code"].as_str(), Some("unauthorized"));
    assert!(
        b1.get("name").is_none() && b1.get("avatar").is_none(),
        "匿名响应不得携带资料字段：{b1}"
    );

    // 已登录的他人（bob 与 alice 无好友/同群关系）：仅最小公开集，无 signature。
    let (status, body) =
        common::call(&app, common::req("GET", &existing, None, Some(&bob_token))).await;
    assert_eq!(status, StatusCode::OK, "登录用户应能读到最小资料：{body}");
    assert_eq!(body["user_id"].as_str(), Some(alice_id.as_str()));
    assert!(
        body["name"].as_str().is_some(),
        "name 应在最小公开集内：{body}"
    );
    assert!(
        body["avatar"].as_str().is_some(),
        "avatar 应在最小公开集内：{body}"
    );
    assert!(
        body.get("signature").is_none(),
        "他人 profile 不得返回 signature：{body}"
    );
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
        common::req(
            "GET",
            &format!("/api/profile/{bob_id}"),
            None,
            Some(&bob_token),
        ),
    )
    .await;
    assert_eq!(
        self_status,
        StatusCode::OK,
        "本人读自己 profile 应 200：{self_body}"
    );
    assert!(
        self_body.get("signature").is_some(),
        "本人 profile 应包含 signature 字段：{self_body}"
    );
}
