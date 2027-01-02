//! Task 3（p3/s1-contract-errors）：HTTP 响应状态码在产生层的确定性分类回归。
//!
//! 背景：桥内 `support_http.inc::status_error` 只读 `response.status()` 把状态码映射成
//! 契约错误码；但历史上 `AppState::user_id()` 走 `expect_json` 的 `Result<_,String>` 出口，
//! 401 被压成 `"invalid or expired token (401)"` 文本后经 `From<String>→Other` 兜底成
//! INTERNAL（PR #497 第三轮红测 `conversations_list_unauthenticated_after_credential_revoked`）。
//!
//! 本文件用一个离线 `std::net` 假服务端（不起真服务端、不依赖 axum）钉住：
//!   1. 429 → `RATE_LIMITED` 且 `retryable=true`，绝不是成功或 INTERNAL（Task3 风控退避）；
//!   2. 凭据失效后 `messaging.conversations.list` 走 `/api/me` 的 401 → `UNAUTHENTICATED`
//!      且 `retryable=false`（离线复现第三轮 CI 红测，不依赖 win_shell_e2e 真服务端）；
//!   3. 关系类 `relations.profile`（GET /api/profile/{id}）的 401/429 同样在产生层分型，
//!      覆盖 relations.inc 从 String 出口迁到 `authed_json` 的回归（第四轮）；
//!   4. 第五轮收口 relations.inc 剩余写/读出口：DELETE 空体写 401→UNAUTHENTICATED、
//!      群公告 GET 429→RATE_LIMITED（call_platform + status_error，保留 404→None）。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState};
use wxlike_ui_lib::AppState;

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

/// 起一个只回固定状态码/JSON 体的离线 HTTP 服务，返回 `http://127.0.0.1:<port>`。
/// 每个连接读掉请求头后回一个 `Connection: close` 响应；测试只发一次请求。
fn spawn_status_server(status: u16, reason: &str, body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑定假服务端端口");
    let port = listener.local_addr().expect("取端口").port();
    // 线程要求 'static：把入参拷贝成 owned String 再 move 进闭包。
    let reason = reason.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
            let mut buf = Vec::with_capacity(1024);
            let mut chunk = [0u8; 1024];
            // GET 无 body：读到头结束符即可；读超时/EOF 也继续尝试回响应。
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\n\
                 Content-Type: application/json\r\n\
                 Content-Length: {len}\r\n\
                 Connection: close\r\n\r\n{body}",
                len = body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn boot(base: &str) -> (MockApp, MockHandle) {
    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    app.manage(AppState::new(base));
    let handle = app.handle().clone();
    (app, handle)
}

fn request(action: &str, params: Value) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("contract-http-{action}"),
        idempotency_key: None,
        params,
    }
}

/// 阻塞派发（与 contract_error_paths.rs 同一口径：桥调用是阻塞 ureq，放独立线程）。
fn call(handle: &MockHandle, action: &str, params: Value) -> Value {
    let handle = handle.clone();
    let req = request(action, params);
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, req)).expect("dispatch 信封可序列化")
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

#[test]
fn http_429_maps_to_rate_limited_retryable_not_internal() {
    let base = spawn_status_server(429, "Too Many Requests", r#"{"error":"rate limited"}"#);
    let (_app, handle) = boot(&base);
    handle.state::<AppState>().set_auth_token("test-token");

    // 教训：状态码映射测试必须选「能真正发出 HTTP 的已实现 action」。早先误用
    // wallet.balance——它未在 cmd catalog 登记，dispatch 直接回 NOT_IMPLEMENTED，
    // 假服务端根本没被请求，测的是 action 注册而非状态码分类。relations.profile 是薄
    // authed_json GET（/api/profile/{id}），CI 已证明能拿到 429。
    let reply = call(&handle, "relations.profile", json!({"user_id": "u-1"}));
    let v = serde_json::to_value(reply).expect("信封序列化");

    assert_eq!(
        v["ok"],
        json!(false),
        "429 必须是失败信封，不许伪装成功：{v}"
    );
    assert_eq!(
        v["error"]["code"],
        json!("RATE_LIMITED"),
        "429 必须映射 RATE_LIMITED：{v}"
    );
    assert_eq!(
        v["error"]["retryable"],
        json!(true),
        "429 必须标记可重试（Task3 退避重试依赖它）：{v}"
    );
    assert_ne!(
        v["error"]["code"],
        json!("INTERNAL"),
        "429 不许落 INTERNAL：{v}"
    );
}

#[test]
fn http_401_on_me_maps_conversations_list_to_unauthenticated() {
    let base = spawn_status_server(
        401,
        "Unauthorized",
        r#"{"error":"invalid or expired token"}"#,
    );
    let (_app, handle) = boot(&base);
    // 桥内存里仍持有凭据（模拟服务端已撤销、本地未清），与 win_shell_e2e 红测同形。
    handle.state::<AppState>().set_auth_token("revoked-token");

    let reply = call(&handle, "messaging.conversations.list", json!({}));
    let v = serde_json::to_value(reply).expect("信封序列化");

    assert_eq!(v["ok"], json!(false), "失效凭据不许出会话列表：{v}");
    assert_eq!(
        v["error"]["code"],
        json!("UNAUTHENTICATED"),
        "凭据失效后 conversations.list 必须映射 UNAUTHENTICATED：{v}"
    );
    assert_eq!(
        v["error"]["retryable"],
        json!(false),
        "UNAUTHENTICATED 不可重试（要引导重新登录，不是退避）：{v}"
    );
}

#[test]
fn relations_profile_401_and_429_are_typed_not_internal() {
    // 关系类动作 relations.profile 走 GET /api/profile/{user_id}：
    // 401 → UNAUTHENTICATED / 不可重试（引导重新登录），不是 INTERNAL；
    // 429 → RATE_LIMITED / 可重试（退避），不是成功或 INTERNAL。
    let base401 = spawn_status_server(
        401,
        "Unauthorized",
        r#"{"error":"invalid or expired token"}"#,
    );
    let (_app401, handle401) = boot(&base401);
    handle401
        .state::<AppState>()
        .set_auth_token("revoked-token");
    let v401 = serde_json::to_value(call(
        &handle401,
        "relations.profile",
        json!({"user_id": "u-1"}),
    ))
    .expect("信封序列化");
    assert_eq!(v401["ok"], json!(false), "401 必须是失败信封：{v401}");
    assert_eq!(
        v401["error"]["code"],
        json!("UNAUTHENTICATED"),
        "relations.profile 401 必须 UNAUTHENTICATED：{v401}"
    );
    assert_eq!(
        v401["error"]["retryable"],
        json!(false),
        "UNAUTHENTICATED 不可重试：{v401}"
    );
    assert_ne!(
        v401["error"]["code"],
        json!("INTERNAL"),
        "401 不许落 INTERNAL：{v401}"
    );

    let base429 = spawn_status_server(429, "Too Many Requests", r#"{"error":"rate limited"}"#);
    let (_app429, handle429) = boot(&base429);
    handle429.state::<AppState>().set_auth_token("test-token");
    let v429 = serde_json::to_value(call(
        &handle429,
        "relations.profile",
        json!({"user_id": "u-1"}),
    ))
    .expect("信封序列化");
    assert_eq!(v429["ok"], json!(false), "429 必须是失败信封：{v429}");
    assert_eq!(
        v429["error"]["code"],
        json!("RATE_LIMITED"),
        "relations.profile 429 必须 RATE_LIMITED：{v429}"
    );
    assert_eq!(
        v429["error"]["retryable"],
        json!(true),
        "429 必须可重试：{v429}"
    );
    assert_ne!(
        v429["error"]["code"],
        json!("INTERNAL"),
        "429 不许落 INTERNAL：{v429}"
    );
}

#[test]
fn relations_block_unblock_delete_401_is_unauthenticated_not_internal() {
    // DELETE 空体写路径（relations.block blocked=false → DELETE /api/blocks/{id}）：
    // 401 必须在产生层映射 UNAUTHENTICATED / 不可重试，而不是被 String 兜底成 INTERNAL。
    let base = spawn_status_server(
        401,
        "Unauthorized",
        r#"{"error":"invalid or expired token"}"#,
    );
    let (_app, handle) = boot(&base);
    handle.state::<AppState>().set_auth_token("revoked-token");

    let v = call(
        &handle,
        "relations.block",
        json!({"user_id": "u-1", "blocked": false}),
    );

    assert_eq!(v["ok"], json!(false), "DELETE 401 必须是失败信封：{v}");
    assert_eq!(
        v["error"]["code"],
        json!("UNAUTHENTICATED"),
        "unblock DELETE 401 必须 UNAUTHENTICATED：{v}"
    );
    assert_eq!(
        v["error"]["retryable"],
        json!(false),
        "UNAUTHENTICATED 不可重试：{v}"
    );
    assert_ne!(
        v["error"]["code"],
        json!("INTERNAL"),
        "DELETE 401 不许落 INTERNAL：{v}"
    );
}

#[test]
fn relations_group_announcement_get_429_is_rate_limited_retryable() {
    // 群公告 GET（relations.group.announcement.get → GET /api/groups/{id}/announcement）：
    // 429 必须经 status_error 映射 RATE_LIMITED / 可重试，而不是成功或 INTERNAL；
    // 404→空公告的既有语义由 call_platform 保留（本测试只覆盖 429）。
    let base = spawn_status_server(429, "Too Many Requests", r#"{"error":"rate limited"}"#);
    let (_app, handle) = boot(&base);
    handle.state::<AppState>().set_auth_token("test-token");

    let v = call(
        &handle,
        "relations.group.announcement.get",
        json!({"group_id": "g-1"}),
    );

    assert_eq!(v["ok"], json!(false), "公告 GET 429 必须是失败信封：{v}");
    assert_eq!(
        v["error"]["code"],
        json!("RATE_LIMITED"),
        "公告 GET 429 必须 RATE_LIMITED：{v}"
    );
    assert_eq!(v["error"]["retryable"], json!(true), "429 必须可重试：{v}");
    assert_ne!(
        v["error"]["code"],
        json!("INTERNAL"),
        "公告 GET 429 不许落 INTERNAL：{v}"
    );
}
