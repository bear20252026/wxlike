//! M-21 / M-23：应用锁是总入口闸门，换服务端必须丢旧凭据。

use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState};
use wxlike_ui_lib::AppState;

mod support;

use crate::support::stack;

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

fn call(app: &MockHandle, action: &str, params: Value) -> Value {
    let handle = app.clone();
    let req = CoreRequest {
        action_id: action.to_string(),
        request_id: format!("lock-gate-{action}"),
        idempotency_key: None,
        params,
    };
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, req)).unwrap()
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn ok_data<'a>(reply: &'a Value, what: &str) -> &'a Value {
    assert_eq!(reply["ok"], json!(true), "{what} 必须成功：{reply}");
    &reply["data"]
}

fn error_code(reply: &Value) -> &str {
    assert_eq!(reply["ok"], json!(false), "必须失败：{reply}");
    reply["error"]["code"].as_str().unwrap_or_default()
}

async fn signed_in(name: &str) -> (MockApp, MockHandle, String) {
    let (http, _quic, _platform) = stack().await;
    // 每个测试独占一个数据目录：重启测试要在同一个目录上再开一个 AppState。
    let dir = std::env::temp_dir().join(format!(
        "wxlike-lock-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("WXLIKE_DATA_DIR", &dir);
    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    app.manage(AppState::new(&http));
    let handle = app.handle().clone();
    let reply = call(
        &handle,
        "identity.session.register",
        json!({"username": name, "password": "pw123456"}),
    );
    ok_data(&reply, "注册");
    (app, handle, http)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lock_gate_blocks_sensitive_actions_until_unlocked() {
    let name = format!(
        "lock_{}_{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    );
    let (_app, handle, http) = signed_in(&name).await;

    // 注册后未设置口令，先设一个 8 位口令。
    ok_data(
        &call(
            &handle,
            "secrets.migrate",
            json!({"current_password": "", "new_password": "lockpass8"}),
        ),
        "设置应用锁口令",
    );
    ok_data(&call(&handle, "security.lock", json!({})), "锁定");

    let blocked = call(&handle, "messaging.conversations.list", json!({}));
    assert_eq!(
        error_code(&blocked),
        "UNAUTHENTICATED",
        "锁定态必须挡住会话列表"
    );
    assert!(
        blocked["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("锁定"),
        "错误文案要说明是应用锁，不是会话过期：{blocked}"
    );

    // 重启：新进程的 CoreState 是空的，但 restore 必须从本地库读回口令摘要
    // 并重新停在锁定态，不能因为内存丢了就默认解锁。
    let restarted = tauri::test::mock_app();
    restarted.manage(CoreState::new());
    restarted.manage(AppState::new(&http));
    let restarted_handle = restarted.handle().clone();
    ok_data(
        &call(&restarted_handle, "identity.session.restore", json!({})),
        "重启恢复会话",
    );
    let after_restart = call(&restarted_handle, "identity.session.projection", json!({}));
    assert_eq!(
        after_restart["data"]["phase"].as_str(),
        Some("locked"),
        "设置过应用锁的账号重启后必须仍是锁定态：{after_restart}"
    );
    assert_eq!(
        error_code(&call(
            &restarted_handle,
            "messaging.conversations.list",
            json!({})
        )),
        "UNAUTHENTICATED",
        "重启后的锁定态同样要挡住敏感动作"
    );

    // 并发 IPC：锁定态下两条敏感请求同时进来，都必须被同一个总闸门挡住，
    // 不能因为一个在解锁、另一个已经穿过检查而漏放。
    let a = std::thread::spawn({
        let handle = handle.clone();
        move || call(&handle, "messaging.conversations.list", json!({}))
    });
    let b = std::thread::spawn({
        let handle = handle.clone();
        move || call(&handle, "commerce.balance.get", json!({}))
    });
    for reply in [a.join().unwrap(), b.join().unwrap()] {
        assert_eq!(
            error_code(&reply),
            "UNAUTHENTICATED",
            "并发请求必须全部挡住：{reply}"
        );
    }

    assert_eq!(
        error_code(&call(
            &handle,
            "security.unlock",
            json!({"password": "wrong-pass"})
        )),
        "UNAUTHENTICATED",
        "错误口令不能解锁"
    );
    ok_data(
        &call(&handle, "security.unlock", json!({"password": "lockpass8"})),
        "正确口令解锁",
    );
    ok_data(
        &call(&handle, "messaging.conversations.list", json!({})),
        "解锁后会话列表",
    );
}

#[test]
fn server_switch_drops_the_old_bearer() {
    let state = AppState::new("http://127.0.0.1:8099");
    state.set_auth_token("token-from-old-server");
    assert!(state.set_server("http://127.0.0.1:8100"));
    assert!(
        state.auth_token().is_none(),
        "换服务端后旧 bearer 必须消失，不能带到新服务器"
    );
    // 同一个 origin（只差尾斜杠）不算切换，不能误清。
    state.set_auth_token("token-again");
    assert!(!state.set_server("http://127.0.0.1:8100/"));
    assert_eq!(state.auth_token().as_deref(), Some("token-again"));
}
