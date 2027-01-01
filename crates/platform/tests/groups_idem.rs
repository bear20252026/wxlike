//! S-04 回归：建群幂等收敛为单事务（`idem_claim` → 建群+成员 → 回执）。
//!
//! 五类用例（独立文件，不塞进 `groups/` 既有大文件）：
//! 1. `cross_user_same_key_creates_two_distinct_groups`：跨用户同键不碰撞；
//! 2. `concurrent_same_key_creates_exactly_one_group`：并发同键恰好 1 个群；
//! 3. `crash_after_claim_rolls_back_and_retry_creates_once`：提交前崩溃整笔回滚，重试不重复；
//! 4. `param_drift_returns_409_and_creates_nothing`：同键异参 409 且不建群；
//! 5. `ttl_expired_record_is_gc_and_key_reclaimable`：过期 done 行被 GC 后可重新占位。
//!
//! 全部走真实 axum router（`tower::oneshot`）+ 内存 SQLite，断言同时覆盖
//! HTTP 响应与库内行数，避免只看状态码。

#[path = "common/mod.rs"]
mod common;

use axum::http::StatusCode;
use common::{app, call, platform, req, signup, PlatformRelExt};
use futures_util::future::join_all;
use serde_json::{json, Value};
use wxlike_platform::storage::params;
use wxlike_platform::PlatformState;

/// 以可选 `Idempotency-Key` POST `/api/groups`。
async fn post_group(
    app: &axum::Router,
    token: &str,
    key: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = req("POST", "/api/groups", Some(body), Some(token));
    if let Some(key) = key {
        request.headers_mut().insert(
            "Idempotency-Key",
            key.parse().expect("valid idempotency header"),
        );
    }
    call(app, request).await
}

/// 该 owner 的群行数（`groups.owner_uid`）。
async fn group_count(state: &PlatformState, owner: &str) -> i64 {
    let conn = state.db().acquire();
    conn.query_row(
        "SELECT COUNT(*) FROM groups WHERE owner_uid = ?1",
        params![owner],
        |r| r.get(0),
    )
    .await
    .expect("count groups")
}

/// 通用幂等表中某 `(user_id, key)` 的行数（含 in_progress/done）。
async fn idem_count(state: &PlatformState, user: &str, key: &str) -> i64 {
    let conn = state.db().acquire();
    conn.query_row(
        "SELECT COUNT(*) FROM idempotency WHERE user_id = ?1 AND key = ?2",
        params![user, key],
        |r| r.get(0),
    )
    .await
    .expect("count idempotency rows")
}

/// 通用幂等表中某 `(user_id, key)` 的 `done` 回执行数。
async fn idem_done_count(state: &PlatformState, user: &str, key: &str) -> i64 {
    let conn = state.db().acquire();
    conn.query_row(
        "SELECT COUNT(*) FROM idempotency WHERE user_id = ?1 AND key = ?2 AND state = 'done'",
        params![user, key],
        |r| r.get(0),
    )
    .await
    .expect("count done idempotency rows")
}

/// `GET /api/groups/mine` 返回的群 id 列表。
async fn my_group_ids(app: &axum::Router, token: &str) -> Vec<String> {
    let (status, body) = call(app, req("GET", "/api/groups/mine", None, Some(token))).await;
    assert_eq!(status, StatusCode::OK, "mine: {body}");
    body.as_array()
        .expect("mine is a JSON array")
        .iter()
        .map(|g| g["id"].as_str().expect("group id").to_string())
        .collect()
}

/// 1. 跨用户同键：A、B 用同一个裸 `Idempotency-Key` 各自建群，
/// 存储键带 actor 前缀且主键是 `(user_id, key)`，必须建出两个不同的群。
#[tokio::test]
async fn cross_user_same_key_creates_two_distinct_groups() {
    let state = platform();
    let router = app(state.clone());
    let (alice, token_a) = signup(&router, "alice_cross").await;
    let (bob, token_b) = signup(&router, "bob_cross").await;
    let body = json!({"name": "team", "member_ids": []});

    let (status_a, body_a) = post_group(&router, &token_a, Some("shared-key"), body.clone()).await;
    assert_eq!(status_a, StatusCode::OK, "alice create: {body_a}");
    let (status_b, body_b) = post_group(&router, &token_b, Some("shared-key"), body).await;
    assert_eq!(status_b, StatusCode::OK, "bob create: {body_b}");

    let group_a = body_a["group_id"].as_str().expect("group_id");
    let group_b = body_b["group_id"].as_str().expect("group_id");
    assert_ne!(group_a, group_b, "跨用户同键必须建出两个不同的群");

    assert_eq!(group_count(&state, &alice).await, 1, "alice 恰好一个群");
    assert_eq!(group_count(&state, &bob).await, 1, "bob 恰好一个群");

    let mine_a = my_group_ids(&router, &token_a).await;
    let mine_b = my_group_ids(&router, &token_b).await;
    assert_eq!(mine_a, vec![group_a.to_string()]);
    assert_eq!(mine_b, vec![group_b.to_string()]);
}

/// 2. 并发同键：同一用户 N 个并发请求用同一个键，恰好建出 1 个群；
/// 其余请求要么 200 回放同一 `group_id`，要么 409 InFlight（租约内），
/// 绝不能出现第二个群。
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_same_key_creates_exactly_one_group() {
    let state = platform();
    let router = app(state.clone());
    let (alice, token) = signup(&router, "alice_concurrent").await;
    let key = format!("group.create:{alice}:conc-key");
    let n = 24;

    let mut tasks = Vec::with_capacity(n);
    for _ in 0..n {
        let app = router.clone();
        let token = token.clone();
        tasks.push(async move {
            post_group(
                &app,
                &token,
                Some("conc-key"),
                json!({"name": "team", "member_ids": []}),
            )
            .await
        });
    }
    let results = join_all(tasks).await;

    let mut ok_group_ids = Vec::new();
    let mut inflight = 0usize;
    for (status, body) in results {
        match status {
            StatusCode::OK => ok_group_ids.push(
                body["group_id"]
                    .as_str()
                    .expect("200 body has group_id")
                    .to_string(),
            ),
            StatusCode::CONFLICT => inflight += 1,
            other => panic!("unexpected status {other}: {body}"),
        }
    }
    assert!(!ok_group_ids.is_empty(), "至少一个请求真正建群");
    assert_eq!(
        ok_group_ids.len() + inflight,
        n,
        "每个并发请求要么 200 要么 409 InFlight"
    );

    let unique: std::collections::HashSet<&String> = ok_group_ids.iter().collect();
    assert_eq!(
        unique.len(),
        1,
        "所有 200 响应必须回放同一个 group_id，实际: {ok_group_ids:?}"
    );
    assert_eq!(group_count(&state, &alice).await, 1, "并发同键恰好 1 个群");
    assert_eq!(
        idem_done_count(&state, &alice, &key).await,
        1,
        "幂等回执恰好一行 done"
    );
}

/// 3. 崩溃/中断重试：占位后、提交前注入故障 → 事务整体回滚（无群、无占位）；
/// 关闭故障后同键重试成功建群，再次重试回放同一群，不产生重复群。
#[tokio::test]
async fn crash_after_claim_rolls_back_and_retry_creates_once() {
    let state = platform();
    let router = app(state.clone());
    let (alice, token) = signup(&router, "alice_crash").await;
    let key = format!("group.create:{alice}:crash-key");
    let body = json!({"name": "team", "member_ids": []});

    // 故障窗口：群行写入后、回执与提交前返回 Err。
    // 注意：响应变量必须叫 fault_*，不能遮蔽外层请求 `body`，否则重试会把
    // 500 错误 JSON 当成请求体发出去（missing field `name`）。
    state.fault_inject_group_create(true);
    let (fault_status, fault_body) =
        post_group(&router, &token, Some("crash-key"), body.clone()).await;
    assert!(
        fault_status.is_server_error(),
        "提交前故障必须让请求失败并回滚: {fault_status} {fault_body}"
    );
    state.fault_inject_group_create(false);

    // 回滚后：群行与幂等占位都不存在（不会留下"建了群但无回执"）。
    assert_eq!(
        group_count(&state, &alice).await,
        0,
        "崩溃事务回滚，不得留下群行"
    );
    assert_eq!(
        idem_count(&state, &alice, &key).await,
        0,
        "崩溃事务回滚，不得留下占位行"
    );

    // 重试：成功建群。
    let (status1, body1) = post_group(&router, &token, Some("crash-key"), body.clone()).await;
    assert_eq!(status1, StatusCode::OK, "retry after crash: {body1}");
    let group_id = body1["group_id"].as_str().expect("group_id").to_string();

    // 再重试：回放首次响应，不重复建群。
    let (status2, body2) = post_group(&router, &token, Some("crash-key"), body).await;
    assert_eq!(status2, StatusCode::OK, "replay: {body2}");
    assert_eq!(body2["group_id"], group_id, "重放必须返回同一个群");

    assert_eq!(group_count(&state, &alice).await, 1, "重试后恰好 1 个群");
    assert_eq!(
        idem_done_count(&state, &alice, &key).await,
        1,
        "恰好一行 done 回执"
    );
}

/// 4. 参数漂移：同键不同群名 / 不同成员 → 409 且不建群；原参数重试仍回放。
#[tokio::test]
async fn param_drift_returns_409_and_creates_nothing() {
    let state = platform();
    let router = app(state.clone());
    let (alice, token_a) = signup(&router, "alice_drift").await;
    let (bob, _token_b) = signup(&router, "bob_drift").await;

    let (status1, body1) = post_group(
        &router,
        &token_a,
        Some("drift-key"),
        json!({"name": "team", "member_ids": []}),
    )
    .await;
    assert_eq!(status1, StatusCode::OK, "first create: {body1}");
    let group_id = body1["group_id"].clone();

    // 群名漂移。
    let (status2, body2) = post_group(
        &router,
        &token_a,
        Some("drift-key"),
        json!({"name": "other-name", "member_ids": []}),
    )
    .await;
    assert_eq!(
        status2,
        StatusCode::CONFLICT,
        "name drift must 409: {body2}"
    );
    assert_eq!(group_count(&state, &alice).await, 1, "漂移请求不得建群");

    // 成员集合漂移。
    let (status3, body3) = post_group(
        &router,
        &token_a,
        Some("drift-key"),
        json!({"name": "team", "member_ids": [bob]}),
    )
    .await;
    assert_eq!(
        status3,
        StatusCode::CONFLICT,
        "member drift must 409: {body3}"
    );
    assert_eq!(group_count(&state, &alice).await, 1, "漂移请求不得建群");

    // 原参数重试：命中首次回执回放。
    let (status4, body4) = post_group(
        &router,
        &token_a,
        Some("drift-key"),
        json!({"name": "team", "member_ids": []}),
    )
    .await;
    assert_eq!(status4, StatusCode::OK, "original params replay: {body4}");
    assert_eq!(body4["group_id"], group_id);
    assert_eq!(group_count(&state, &alice).await, 1);
}

/// 5. TTL：把首次 done 回执的 `created_at` 改到 1970（模拟超过 24h），
/// 另一个新键的 Fresh 占位触发 GC 清掉过期行；原键随后可重新占位建出新群。
#[tokio::test]
async fn ttl_expired_record_is_gc_and_key_reclaimable() {
    let state = platform();
    let router = app(state.clone());
    let (alice, token) = signup(&router, "alice_ttl").await;
    let key = format!("group.create:{alice}:ttl-key");

    let (status1, body1) = post_group(
        &router,
        &token,
        Some("ttl-key"),
        json!({"name": "team", "member_ids": []}),
    )
    .await;
    assert_eq!(status1, StatusCode::OK, "first create: {body1}");
    let group_old = body1["group_id"].as_str().expect("group_id").to_string();

    // 模拟回执已过期：created_at 置 0（1970），远早于 now - 24h。
    {
        let conn = state.db().acquire();
        conn.execute(
            "UPDATE idempotency SET created_at = 0 WHERE user_id = ?1 AND key = ?2",
            params![alice, key],
        )
        .await
        .expect("age idempotency row");
    }

    // 另一个新键的 Fresh 占位在同一事务内触发 TTL GC，清掉过期 done 行。
    let (status2, body2) = post_group(
        &router,
        &token,
        Some("fresh-key"),
        json!({"name": "other-team", "member_ids": []}),
    )
    .await;
    assert_eq!(status2, StatusCode::OK, "fresh key create: {body2}");
    assert_ne!(body2["group_id"].as_str().unwrap(), group_old);

    // 原键过期记录已被 GC：重新占位成功，建出一个新群（不再被判 Replay）。
    let (status3, body3) = post_group(
        &router,
        &token,
        Some("ttl-key"),
        json!({"name": "team", "member_ids": []}),
    )
    .await;
    assert_eq!(status3, StatusCode::OK, "reclaim after TTL: {body3}");
    let group_new = body3["group_id"].as_str().expect("group_id");
    assert_ne!(group_new, group_old, "TTL 清理后同键必须能重新占位");
    assert_eq!(
        group_count(&state, &alice).await,
        3,
        "旧群 + fresh 群 + 重新占位群"
    );
}
