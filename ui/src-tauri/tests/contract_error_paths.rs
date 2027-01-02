//! Task 1（p3/s1-contract-errors）：统一错误模型的四条 dispatch 路径回归。
//!
//! 全部离线、不起真实服务端（`AppState::new("http://127.0.0.1:1")` 轻量构造）：
//!   1. 未知 action        → NOT_IMPLEMENTED（显式，不静默成功）；
//!   2. unavailable 能力   → NOT_IMPLEMENTED 且 message 点名 capability + 原因；
//!   3. 参数非法           → VALIDATION（发请求前拦截）；
//!   4. 内部错误          → INTERNAL（显式 Other 变体，不吞错）。
//!
//! 变体→线协议码的完整映射（含 Domain 透传）由 `contract_error_codes.rs` 与
//! `core_bridge/tests.inc` 的 `bridge_error_codes_are_explicit_variants` 覆盖。

use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState, STUBBED_ACTIONS};
use wxlike_ui_lib::AppState;

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

fn boot() -> (MockApp, MockHandle) {
    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    let handle = app.handle().clone();
    (app, handle)
}

fn request(action: &str, params: Value) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("contract-error-paths-{action}"),
        idempotency_key: None,
        params,
    }
}

/// 独立 OS 线程执行阻塞 dispatch（与 bridge_no_fake_success.rs 同一口径）。
fn call(app: &MockHandle, action: &str, params: Value) -> Value {
    let handle = app.clone();
    let req = request(action, params);
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, req))
            .expect("dispatch 信封必须可序列化")
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// 断言失败信封：ok=false、指定错误码、message 非空，返回 error 对象。
fn assert_error_envelope(reply: &Value, want_code: &str) -> Value {
    assert_eq!(reply["ok"], json!(false), "必须失败，不许伪造成功：{reply}");
    assert!(reply.get("data").is_none(), "失败信封不许带 data：{reply}");
    assert_eq!(
        reply["error"]["code"],
        json!(want_code),
        "错误码应为 {want_code}：{reply}"
    );
    let message = reply["error"]["message"].as_str().unwrap_or_default();
    assert!(
        !message.trim().is_empty(),
        "错误必须带用户可见 message：{reply}"
    );
    reply["error"].clone()
}

#[test]
fn unknown_action_is_explicit_not_implemented() {
    let (app, handle) = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));

    let reply = call(&handle, "contract.does.not.exist", json!({}));
    let err = assert_error_envelope(&reply, "NOT_IMPLEMENTED");
    assert!(
        err["message"]
            .as_str()
            .unwrap_or_default()
            .contains("contract.does.not.exist"),
        "未知 action 的错误要点名 action id：{reply}"
    );
}

#[test]
fn unavailable_mini_capability_is_explicit_not_implemented_with_reason() {
    // 活符号层面：10 个历史假能力已由 registry 驱动降级到 STUBBED。
    assert!(
        STUBBED_ACTIONS.contains(&"mini.host.status"),
        "mini.host.status 必须在 STUBBED_ACTIONS（假能力不许继续标 implemented）"
    );

    let (app, handle) = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));

    let reply = call(
        &handle,
        "mini.host.status",
        json!({ "app_id": "wxmini-test-app" }),
    );
    let err = assert_error_envelope(&reply, "NOT_IMPLEMENTED");
    let message = err["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("mini.host.status"),
        "unavailable 错误必须点名 capability：{reply}"
    );
    assert!(
        message.contains("未接入") || message.contains("不可用"),
        "unavailable 错误必须带用户可见原因：{reply}"
    );
    assert_eq!(
        err["retryable"],
        json!(false),
        "未实现能力不应标记可重试：{reply}"
    );
}

#[test]
fn invalid_params_return_validation_before_any_work() {
    let (app, handle) = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));

    // mini.host.status 缺必填 app_id：参数闸在任何业务/网络动作之前拦截。
    let reply = call(&handle, "mini.host.status", json!({}));
    let err = assert_error_envelope(&reply, "VALIDATION");
    assert!(
        err["message"]
            .as_str()
            .unwrap_or_default()
            .contains("app_id"),
        "参数非法要指名缺失字段：{reply}"
    );
}

#[test]
fn internal_error_is_typed_internal_instead_of_silent_success() {
    let (app, handle) = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));

    // messaging.retry 带非空 msg_id 通过参数闸后，AppState::new 未打开共享
    // client-core Session → require_client_core_session fail-closed → INTERNAL。
    let reply = call(&handle, "messaging.retry", json!({ "msg_id": "m-1" }));
    let err = assert_error_envelope(&reply, "INTERNAL");
    let message = err["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("client-core session 尚未就绪") && message.contains("fail-closed"),
        "内部错误要保留根因 message：{reply}"
    );
}
