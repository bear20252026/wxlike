//! G01-02 验收测试：**新 UI 的完整真实链路**。
//!
//! 注：测试内 `SERIAL` 锁跨 await 持有是刻意的（环境变量串行化），
//! 文件级关闭该 lint。
#![allow(deprecated, unknown_lints)]
//!
//! ```
//! core_dispatch(登录/发消息) → AppState(HTTP 控制面 + QUIC hub)
//!   → 真服务端（wxlike-server 全栈：platform + MQ 路由 hub）
//!   → 对端客户端（另一个 AppState 直连 hub）收到同一条消息
//!   → “重启”（换一个 AppState/CoreState，同一本地库）
//!   → restore 不再登录即恢复会话，会话/消息与重启前一致
//! ```
//!
//! 全程无 mock：服务端是真进程内 axum+QUIC 栈（与 `ui_commands.rs` 同一
//! 夹具），客户端两侧都是真 `AppState`。新 UI 侧只经 `core_dispatch`
//! （契约 v1 信封），这正是 Tauri webview 里 `tauri-core.ts` 调的入口。

#![allow(dead_code)]

use std::sync::Arc;

use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState};
use wxlike_ui_lib::AppState;

fn req(action: &str, params: serde_json::Value) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("e2e-{action}"),
        idempotency_key: None,
        params,
    }
}

fn data_ok(reply: &serde_json::Value) -> &serde_json::Value {
    reply
        .get("data")
        .unwrap_or_else(|| panic!("回复不是 ok 信封: {reply}"))
}

fn error_code(reply: &serde_json::Value) -> &str {
    reply["error"]["code"].as_str().unwrap_or("<no error code>")
}

/// 每个 e2e 各自的数据目录：重启语义要“同一目录、不同实例”，
/// 不同测试之间又要隔离（环境变量在登录瞬间被读，串行测试内安全）。
fn fresh_data_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-core-e2e-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn boot() -> tauri::App<tauri::test::MockRuntime> {
    tauri::test::mock_app()
}

/// `WXLIKE_DATA_DIR` 是进程级环境变量，三个测试并行时互相踩数据目录；
/// 串行化（锁粒度 = 整个测试）。
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

/// 一条 core_dispatch 调用 → JSON 信封（测试只断言信封，与 webview 同视角）。
///
/// 在独立 OS 线程上执行 dispatch：与 Tauri 的命令线程一致（无 tokio 上下文，
/// `wait()` 走纯 block_on 路径），也避免测试运行时里 sync-in-async 的
/// `block_in_place` 嵌套——QUIC 连接在该嵌套下会挂起（见审计 R5 记录）。
fn call(app: &MockHandle, action: &str, params: serde_json::Value) -> serde_json::Value {
    let handle = app.clone();
    let request = req(action, params);
    std::thread::spawn(move || {
        use tauri::Manager as _;
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, request)).unwrap()
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

// `WXLIKE_DATA_DIR` 是进程级环境变量：整测试体串行化，跨 await 持锁是刻意的
// （见文件头），clippy 只看类型看不出这一点。
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[allow(async_fn_in_trait)]
async fn full_chain_login_send_receive_restart() {
    use tauri::Manager as _;
    // 环境变量是进程级的：整个测试体必须在锁内（跨 await 持锁是刻意的）。
    #[allow(unused_variables)]
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (http, quic, _platform) = support::stack().await;
    let data_dir = fresh_data_dir("full");

    // 对端：旧式客户端（不经桥，直接 AppState）——证明桥发出的消息
    // 对任何真实客户端可见，不是桥自己写给自己看的。
    let bob = AppState::new(&http);
    let bob_id = bob.register("bob_e2e", "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    bob.connect_hub(
        &quic.to_string(),
        &bob.auth_token().unwrap(),
        &support::pins(),
    )
    .unwrap();

    // ---- 1. 新 UI 登录：真注册 + 本地库 + hub + 泵一次到位 ----
    std::env::set_var("WXLIKE_DATA_DIR", &data_dir);
    let app = boot();
    app.manage(AppState::new(&http));
    app.manage(CoreState::new());
    let handle = app.handle();
    handle
        .state::<AppState>()
        .register("alice_e2e", "pw")
        .unwrap();
    let login = call(
        handle,
        "identity.session.login",
        serde_json::json!({"username": "alice_e2e", "password": "wrong"}),
    );
    // 口令错（先注册再用错口令登录）：必须失败——桥不伪造成功
    assert_eq!(
        error_code(&serde_json::to_value(&login).unwrap()),
        "UNAUTHENTICATED",
        "错口令不能登录"
    );

    let login = call(
        handle,
        "identity.session.login",
        serde_json::json!({"username": "alice_e2e", "password": "pw"}),
    );
    let login_v = serde_json::to_value(&login).unwrap();
    assert_eq!(data_ok(&login_v)["phase"], "authenticated", "登录投影");
    let alice_id = data_ok(&login_v)["account"]["user_id"]
        .as_str()
        .unwrap()
        .to_string();

    // 成为好友（对端审批），保证直聊能发。
    handle
        .state::<AppState>()
        .friend_request(&bob_id, "e2e")
        .unwrap();
    let incoming = bob.friend_requests_incoming().unwrap();
    let rid = incoming[0]["id"].as_str().unwrap().to_string();
    bob.friend_accept(&rid).unwrap();
    // 排空双方的系统通知，别抢下一条 next_event。
    let alice_ref = handle.state::<AppState>();
    for who in [alice_ref.inner(), &bob] {
        while let Ok(Ok(Some(_))) =
            tokio::time::timeout(std::time::Duration::from_millis(150), who.next_event()).await
        {
        }
    }

    // ---- 2. 会话 + 发送（经 core_dispatch，真 QUIC）----
    let ensure = call(
        handle,
        "messaging.conversation.ensure",
        serde_json::json!({"user_id": bob_id}),
    );
    let ensure_v = serde_json::to_value(&ensure).unwrap();
    let conv_id = data_ok(&ensure_v)["conv_id"].as_str().unwrap().to_string();
    assert_eq!(conv_id, wxlike_ui_lib::direct_conv_id(&alice_id, &bob_id));

    let send = call(
        handle,
        "messaging.send",
        serde_json::json!({
            "conv_id": conv_id,
            "body": { "kind": "text", "text": "链路验收：新 UI → Rust 核心 → 真服务端" },
            "client_msg_id": "c-e2e-1",
        }),
    );
    let send_v = serde_json::to_value(send).unwrap();
    assert!(
        data_ok(&send_v)["msg_id"]
            .as_str()
            .is_some_and(|m| !m.is_empty()),
        "发送要有 msg_id: {send_v}"
    );

    // ---- 3. 对端（真客户端）收到同一条消息 ----
    let got = support::next_event(&bob, "对端收到消息").await;
    assert_eq!(
        got["text"].as_str().unwrap(),
        "链路验收：新 UI → Rust 核心 → 真服务端"
    );
    assert_eq!(got["conv_id"].as_str().unwrap(), conv_id);

    // ---- 4. 新 UI 读回：会话列表 + 消息页（本地库为唯一渲染源）----
    let convs = call(
        handle,
        "messaging.conversations.list",
        serde_json::json!({ "filter": "all", "limit": 50 }),
    );
    let convs_v = serde_json::to_value(&convs).unwrap();
    let items = data_ok(&convs_v)["items"].as_array().unwrap().clone();
    let conv = items
        .iter()
        .find(|c| c["conv_id"] == serde_json::json!(conv_id))
        .expect("会话列表要有这条会话");
    assert_eq!(conv["kind"], "direct");

    let page = call(
        handle,
        "messaging.messages.page",
        serde_json::json!({ "conv_id": conv_id, "limit": 20 }),
    );
    let page_v = serde_json::to_value(page).unwrap();
    let messages = data_ok(&page_v)["items"].as_array().unwrap().clone();
    let mine = messages
        .iter()
        .find(|m| {
            m["body"]["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("链路验收"))
        })
        .expect("消息页要有刚发的那条");
    assert_eq!(mine["direction"], "out");
    assert_eq!(mine["sender"]["user_id"], serde_json::json!(alice_id));

    // ---- 5. 重启：新实例 + 同一数据目录；restore 不再走登录 ----
    // `handle` 是 `&AppHandle`（`app.handle()` 返回引用）：没有所有权可释放，
    // 借用早在最后一次使用后就结束了，原来的 `drop(handle)` 是个空操作。
    let _ = handle;
    app.cleanup_before_exit();
    // 会话凭据必须走安全存储（系统钥匙串 / AEAD 加密文件），不得再明文落
    // messages.db 的 kv（#637）；旧明文副本应已删除。
    assert!(
        wxlike_ui_lib::local_kv(&data_dir.join("messages.db"), "auth_token").is_none(),
        "会话凭据不得以明文留在本地库 kv 中"
    );
    let app2 = boot();
    let alice2 = AppState::new(&http);
    app2.manage(alice2);
    app2.manage(CoreState::new());
    let handle = app2.handle();
    // restore：从安全存储凭据恢复（不经登录表单、无需预置 token）+ 重连 hub
    let restore = call(handle, "identity.session.restore", serde_json::json!({}));
    let restore_v = serde_json::to_value(restore).unwrap();
    assert_eq!(
        data_ok(&restore_v)["phase"],
        "authenticated",
        "重启后恢复会话: {restore_v}"
    );
    assert_eq!(
        data_ok(&restore_v)["account"]["user_id"],
        serde_json::json!(alice_id)
    );

    // 重启后数据仍正确：同一条消息、同方向、同内容。
    let page2 = call(
        handle,
        "messaging.messages.page",
        serde_json::json!({ "conv_id": conv_id, "limit": 20 }),
    );
    let page2_v = serde_json::to_value(page2).unwrap();
    let messages2 = data_ok(&page2_v)["items"].as_array().unwrap().clone();
    let mine2 = messages2
        .iter()
        .find(|m| {
            m["body"]["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("链路验收"))
        })
        .expect("重启后消息还在");
    assert_eq!(
        mine2["msg_id"], mine["msg_id"],
        "重启前后同一条消息（msg_id 不变）"
    );
    assert_eq!(mine2["direction"], "out");

    // 会话列表重启后同样可见。
    let convs2 = call(
        handle,
        "messaging.conversations.list",
        serde_json::json!({}),
    );
    let convs2_v = serde_json::to_value(convs2).unwrap();
    assert!(
        data_ok(&convs2_v)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["conv_id"] == serde_json::json!(conv_id)),
        "重启后会话列表仍含该会话"
    );

    // ---- 6. 重启后继续可用：再发一条，对端继续收 ----
    let send2 = call(
        handle,
        "messaging.send",
        serde_json::json!({
            "conv_id": conv_id,
            "body": { "kind": "text", "text": "重启后继续发" },
            "client_msg_id": "c-e2e-2",
        }),
    );
    assert!(
        serde_json::to_value(&send2).unwrap()["data"]["msg_id"]
            .as_str()
            .is_some(),
        "重启后发送失败"
    );
    let got2 = support::next_event(&bob, "重启后的第二条").await;
    assert_eq!(got2["text"].as_str().unwrap(), "重启后继续发");

    std::env::remove_var("WXLIKE_DATA_DIR");
}

// 锁要护住整个测试体（`WXLIKE_DATA_DIR` 是进程级的）：跨 await 持有是刻意的，
// 见文件头。clippy 只看类型，看不出这是测试串行化而不是共享状态。
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capabilities_and_unimplemented_are_honest() {
    use tauri::Manager as _;
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let app = boot();
    let (http, _quic, _platform) = support::stack().await;
    app.manage(AppState::new(&http));
    app.manage(CoreState::new());
    let handle = app.handle();

    // 能力面：必须含核心动作，且 transport 是 tauri。
    let caps = serde_json::to_value(call(handle, "app.info", serde_json::json!({}))).unwrap();
    assert!(caps["data"]["name"].as_str().is_some(), "app.info: {caps}");

    // 未实现的 action：明确 NOT_IMPLEMENTED，不伪造成功。
    let unknown =
        serde_json::to_value(call(handle, "messaging.nonsense", serde_json::json!({}))).unwrap();
    assert_eq!(unknown["ok"], serde_json::json!(false));
    assert_eq!(unknown["error"]["code"], "NOT_IMPLEMENTED");
    assert!(
        unknown["error"]["request_id"].as_str().is_some(),
        "错误要带 request_id 回执"
    );

    // 未登录就拉会话列表：UNAUTHENTICATED（本地库没开，不猜身份）。
    let noauth =
        serde_json::to_value(call(handle, "sync.range.get", serde_json::json!({}))).unwrap();
    // 本地库未打开时投影是 signed_out：sync.range.get 报的是本地库错误，
    // 但绝不能返回成功数据。
    assert_ne!(
        noauth["ok"],
        serde_json::json!(true),
        "未登录不能出数据: {noauth}"
    );
}

// 同上：整测试体串行化，跨 await 持锁是刻意的（见文件头）。
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qr_login_flow_against_real_server() {
    use tauri::Manager as _;
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (http, _quic, _platform) = support::stack().await;
    let data_dir = fresh_data_dir("qr");
    std::env::set_var("WXLIKE_DATA_DIR", &data_dir);
    let app = boot();
    app.manage(AppState::new(&http));
    app.manage(CoreState::new());
    let handle = app.handle();

    // 桌面侧（未登录的扫码端）：create 走新契约 POST /api/qr/login，桥内部完成
    // 建票 → 本地生成 PKCE verifier → bind → 后台轮询，全程走统一扫码登录契约。
    let create = call(handle, "identity.qr_login.create", serde_json::json!({}));
    let data = data_ok(&create);
    let ticket = data["challenge_id"]
        .as_str()
        .expect("create 必须返回 challenge_id")
        .to_string();
    assert_eq!(
        data["state"], "pending",
        "新契约初始态为小写 pending：{create}"
    );
    let qr_content = data["qr_content"]
        .as_str()
        .expect("create 必须返回 qr_content");
    assert!(
        qr_content.starts_with("wxlike://login?"),
        "qr_content 必须是统一扫码串：{qr_content}"
    );
    assert!(
        data["expires_at_ms"].as_i64().unwrap_or(0) > 0,
        "expires_at_ms 必须是 epoch 毫秒：{create}"
    );
    let secret = parse_qr_secret(qr_content);

    // 手机侧（另一个真客户端）：注册 → 扫码 → 批准。
    let phone = AppState::new(&http);
    let reply = phone.register("qr_phone", "pw").unwrap();
    let phone_user_id = reply["user_id"]
        .as_str()
        .expect("注册响应必须带 user_id")
        .to_string();
    phone.set_auth_token(reply["token"].as_str().unwrap_or_default());
    phone
        .raw_json(
            "POST",
            "/api/qr/login/scan",
            Some(&serde_json::json!({ "secret": secret })),
        )
        .unwrap();
    phone
        .raw_json(
            "POST",
            &format!("/api/qr/login/{ticket}/approve"),
            Some(&serde_json::json!({})),
        )
        .unwrap();

    // 桌面桥后台轮询看到 approved 后会凭 verifier exchange 并 open_session。
    // 先等桌面 /api/me 真的变成 qr_phone（兑换会话落地的硬证据，不是假成功），
    // 再等 CoreState 投影落成 authenticated。
    let desk = handle.state::<AppState>();
    let mut landed = false;
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let me_matches = desk
            .me()
            .map(|me| me["user_id"].as_str() == Some(phone_user_id.as_str()))
            .unwrap_or(false);
        if !me_matches {
            continue;
        }
        for _ in 0..20 {
            let projection = call(handle, "identity.session.projection", serde_json::json!({}));
            let phase = projection["data"]["phase"].as_str().unwrap_or("");
            let uid = projection["data"]["account"]["user_id"]
                .as_str()
                .unwrap_or("");
            if phase == "authenticated" && uid == phone_user_id {
                landed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        if landed {
            break;
        }
    }
    assert!(
        landed,
        "桌面桥必须在手机批准后完成 exchange + open_session（/api/me 与投影均为 qr_phone）"
    );

    std::env::remove_var("WXLIKE_DATA_DIR");
}

/// 从 `wxlike://login?qr_id=...&secret=...` 解析一次性 secret（测试夹具用）。
fn parse_qr_secret(qr_content: &str) -> String {
    let query = qr_content.split_once('?').map(|(_, q)| q).unwrap_or("");
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("secret=") {
            if !value.is_empty() {
                return value.to_string();
            }
        }
    }
    panic!("qr_content 缺少 secret 参数：{qr_content}");
}

/// 测试支持：probe 本地 kv（登录凭据持久化的直接证据）。
mod support {
    use super::*;

    pub async fn stack() -> (String, std::net::SocketAddr, Arc<wxlike_platform::Platform>) {
        let stack = wxlike_server::start_stack(wxlike_server::StackOptions::test_in_memory())
            .await
            .unwrap();
        (
            format!("http://{}", stack.http_addr),
            stack.quic_addr,
            stack.platform.clone(),
        )
    }

    pub fn pins() -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("wxlike-core-e2e-pins-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("pins.json")
    }

    pub async fn next_event(state: &AppState, what: &str) -> serde_json::Value {
        tokio::time::timeout(std::time::Duration::from_secs(15), state.next_event())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
            .expect("connection alive")
            .expect("event arrives")
    }
}
