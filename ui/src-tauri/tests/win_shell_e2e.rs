//! 新桌面壳（win shell）真服务端 E2E：**全链路无 mock**。
//!
//! 所有业务动作都经 `wxlike_ui_lib::core_bridge::dispatch`（与 webview 里
//! `tauri-core.ts` 同一契约信封），服务端是 `support::stack()` 起的真 axum +
//! QUIC 全栈，对端是另一个真 `AppState`（直连 hub）。覆盖任务书七组：
//!
//! 1. 登录 → 会话列表 → 发消息 → 对端收到 → 消息页读回；
//! 2. 同一 `WXLIKE_DATA_DIR` 换新 `CoreState` 重启，restore 不重新登录即恢复；
//! 3. 断线期间对方发消息 → 旧游标重订补发不漏；同一游标重复订阅不二次投递；
//! 4. 通讯录：已互加联系人 → 第三人申请 → 对端 incoming → accept 后双方各多一人；
//! 5. 偏好读写往返 + 服务器配置 get/set 往返（结束复原）；
//! 6. 收藏二级页真实数据链：add → list 命中 → remove → list 不再命中；
//! 7. 禁止假成功契约级断言：mini.install / 文章域 NOT_IMPLEMENTED、
//!    幂等重发不产生第二条、凭据失效后 conversations.list = UNAUTHENTICATED。
//!
//! 与 `core_bridge_e2e.rs` 同一套姿势：dispatch 在独立 OS 线程调用（tokio 上下文
//! 里 `wait()` 会 panic）；`WXLIKE_DATA_DIR` 是进程级环境变量，整测试体用 `SERIAL`
//! 串行化；所有等待走 `tokio::time::timeout`（15s 级）。
//!
//! 注：游标订阅没有对应的 dispatch action（`core_subscribe` 是独立命令/函数），
//! 第 3 组按 `core_events_resume.rs` 的既有姿势直接调 `core_bridge::subscribe`
//! + 监听 `core://event`；其余业务动作全部经 dispatch。

#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{Listener as _, Manager as _};
use wxlike_ui_lib::core_bridge::{dispatch, subscribe, CoreRequest, CoreState};
use wxlike_ui_lib::AppState;

mod support;

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

/// `WXLIKE_DATA_DIR` 是进程级环境变量：整测试体串行化（锁粒度 = 整个测试）。
static SERIAL: Mutex<()> = Mutex::new(());

fn request(action: &str, params: Value) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("win-e2e-{action}"),
        idempotency_key: None,
        params,
    }
}

fn request_with_key(action: &str, params: Value, key: &str) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("win-e2e-{action}-{key}"),
        idempotency_key: Some(key.to_string()),
        params,
    }
}

fn boot() -> MockApp {
    tauri::test::mock_app()
}

/// 一条 core_dispatch 调用 → JSON 信封（测试只断言信封，与 webview 同视角）。
///
/// 独立 OS 线程执行：与 Tauri 命令线程一致（无 tokio 上下文，`wait()` 走纯
/// block_on 路径），避免测试运行时里 sync-in-async 的 `block_in_place` 嵌套
/// （QUIC 连接在该嵌套下会挂起，见 core_bridge_e2e.rs 注释）。
fn call(app: &MockHandle, action: &str, params: Value) -> Value {
    call_with(app, action, params, None)
}

fn call_with(app: &MockHandle, action: &str, params: Value, key: Option<&str>) -> Value {
    let handle = app.clone();
    let request = match key {
        Some(k) => request_with_key(action, params, k),
        None => request(action, params),
    };
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, request)).unwrap()
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn data_ok(reply: &Value) -> &Value {
    reply
        .get("data")
        .unwrap_or_else(|| panic!("回复不是 ok 信封: {reply}"))
}

fn error_code(reply: &Value) -> &str {
    reply["error"]["code"].as_str().unwrap_or("<no error code>")
}

fn assert_ok<'a>(reply: &'a Value, what: &str) -> &'a Value {
    assert_eq!(
        reply["ok"],
        json!(true),
        "{what} 必须成功，实际信封：{reply}"
    );
    data_ok(reply)
}

/// 每个测试各自的数据目录：重启语义要“同一目录、不同实例”，测试之间隔离。
fn fresh_data_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-win-e2e-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 轮询等待条件成立（15s 级超时，失败打印诊断）。
async fn wait_until<F>(mut f: F, what: &str)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if f() {
            return;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("等待超时：{what}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 一个已登录的桥侧 Alice（真服务端 + 桥 AppState/CoreState + 独立数据目录）。
struct Alice {
    _app: MockApp,
    handle: MockHandle,
    http: String,
    quic: std::net::SocketAddr,
    alice_id: String,
    data_dir: std::path::PathBuf,
    _platform: Arc<wxlike_platform::Platform>,
}

async fn setup_alice(tag: &str) -> Alice {
    let (http, quic, platform) = support::stack().await;
    let data_dir = fresh_data_dir(tag);
    std::env::set_var("WXLIKE_DATA_DIR", &data_dir);

    let app = boot();
    app.manage(AppState::new(&http));
    app.manage(CoreState::new());
    let handle = app.handle().clone();

    let username = format!("alice_{tag}");
    handle
        .state::<AppState>()
        .register(&username, "pw")
        .unwrap_or_else(|e| panic!("{username} 注册失败：{e}"));
    let login = call(
        &handle,
        "identity.session.login",
        json!({"username": username, "password": "pw"}),
    );
    let login_v = serde_json::to_value(login).unwrap();
    assert_eq!(
        data_ok(&login_v)["phase"],
        "authenticated",
        "桥登录必须成功：{login_v}"
    );
    let alice_id = data_ok(&login_v)["account"]["user_id"]
        .as_str()
        .unwrap()
        .to_string();

    Alice {
        _app: app,
        handle,
        http,
        quic,
        alice_id,
        data_dir,
        _platform: platform,
    }
}

/// 一个直连 hub 的真对端 Bob（不经桥，证明桥发出的消息对任意真实客户端可见），
/// 并与 Alice 互加好友、确保直聊会话。
struct Bob {
    state: AppState,
    id: String,
    conv_id: String,
}

async fn attach_bob(a: &Alice, tag: &str) -> Bob {
    let bob = AppState::new(&a.http);
    let bob_id = bob.register(&format!("bob_{tag}"), "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    bob.connect_hub(
        &a.quic.to_string(),
        &bob.auth_token().unwrap(),
        &support::pins(),
    )
    .unwrap();

    // 复用 support 夹具：Alice（桥 AppState）发起申请，Bob（真客户端）审批，
    // 并排空双方系统通知，别抢下一条 next_event。
    let alice_state = a.handle.state::<AppState>();
    support::befriend(alice_state.inner(), &bob_id, &bob).await;
    drop(alice_state);

    let ensure = call(
        &a.handle,
        "messaging.conversation.ensure",
        json!({"user_id": bob_id}),
    );
    let ensure_v = serde_json::to_value(ensure).unwrap();
    let conv_id = data_ok(&ensure_v)["conv_id"].as_str().unwrap().to_string();
    assert_eq!(
        conv_id,
        wxlike_ui_lib::direct_conv_id(&a.alice_id, &bob_id),
        "直聊 conv_id 必须是 d-<alice>~<bob>"
    );

    Bob {
        state: bob,
        id: bob_id,
        conv_id,
    }
}

/// 监听 `core://event` 的测试捕获器（与 core_events_resume.rs 同一姿势）。
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Value>>>);

impl Capture {
    fn attach(&self, handle: &MockHandle) -> tauri::EventId {
        let sink = self.0.clone();
        handle.listen("core://event", move |event| {
            if let Ok(envelope) = serde_json::from_str::<Value>(event.payload()) {
                sink.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(envelope);
            }
        })
    }

    fn events(&self) -> Vec<Value> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn len(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    fn event_ids(&self) -> Vec<String> {
        self.events()
            .iter()
            .map(|e| e["event_id"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn has_message_text(&self, text: &str) -> bool {
        self.events().iter().any(|e| {
            e["payload"]["body"]["text"].as_str() == Some(text)
                || e["payload"]["last_preview"].as_str() == Some(text)
        })
    }
}

// ===========================================================================
// 1. 登录 → 会话列表 → 发消息 → 对端收到 → 消息页读回
// ===========================================================================
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn login_list_send_peer_receives_and_page_reads() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t1").await;
    let bob = attach_bob(&a, "t1").await;

    // 会话列表命中目标会话（发送后本地镜像才有该行）。
    let send = call(
        &a.handle,
        "messaging.send",
        json!({
            "conv_id": bob.conv_id,
            "body": { "kind": "text", "text": "win-e2e 链路验收：新桌面壳 → 真服务端" },
            "client_msg_id": "win-t1-c1",
        }),
    );
    let send_v = serde_json::to_value(send).unwrap();
    let send_data = assert_ok(&send_v, "messaging.send");
    assert!(
        send_data["msg_id"].as_str().is_some_and(|m| !m.is_empty()),
        "发送必须回 msg_id：{send_v}"
    );

    // 对端（真客户端）经 QUIC 收到同一条：conv_id / text / sender 全对。
    let got = support::next_event(&bob.state, "Bob 收到 Alice 的消息").await;
    assert_eq!(got["conv_id"].as_str().unwrap(), bob.conv_id);
    assert_eq!(
        got["text"].as_str().unwrap(),
        "win-e2e 链路验收：新桌面壳 → 真服务端"
    );
    assert_eq!(
        got["sender"].as_str().unwrap(),
        a.alice_id,
        "sender 必须是 Alice"
    );

    // 会话列表命中。
    let convs = call(
        &a.handle,
        "messaging.conversations.list",
        json!({ "filter": "all", "limit": 50 }),
    );
    let convs_v = serde_json::to_value(convs).unwrap();
    let items = data_ok(&convs_v)["items"].as_array().unwrap().clone();
    assert!(
        items.iter().any(|c| c["conv_id"] == json!(bob.conv_id)),
        "会话列表必须含目标会话：{convs_v}"
    );

    // 消息页能读到该条（方向 out、发送者是自己）。
    let page = call(
        &a.handle,
        "messaging.messages.page",
        json!({ "conv_id": bob.conv_id, "limit": 20 }),
    );
    let page_v = serde_json::to_value(page).unwrap();
    let messages = data_ok(&page_v)["items"].as_array().unwrap().clone();
    let mine = messages
        .iter()
        .find(|m| {
            m["body"]["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("win-e2e 链路验收"))
        })
        .unwrap_or_else(|| panic!("消息页必须读到刚发的那条：{page_v}"));
    assert_eq!(mine["direction"], "out");
    assert_eq!(mine["sender"]["user_id"], json!(a.alice_id));

    std::env::remove_var("WXLIKE_DATA_DIR");
}

// ===========================================================================
// 2. 重启 / 重连恢复：同一数据目录换新 CoreState，restore 不重新登录即恢复
// ===========================================================================
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_restore_recovers_conversations_and_messages() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t2").await;
    let bob = attach_bob(&a, "t2").await;

    let text_before = "重启前的消息 win-t2";
    let send = call(
        &a.handle,
        "messaging.send",
        json!({
            "conv_id": bob.conv_id,
            "body": { "kind": "text", "text": text_before },
            "client_msg_id": "win-t2-c1",
        }),
    );
    let send_v = serde_json::to_value(send).unwrap();
    let msg_id_before = assert_ok(&send_v, "重启前发送")["msg_id"]
        .as_str()
        .unwrap()
        .to_string();
    let got = support::next_event(&bob.state, "Bob 收到重启前消息").await;
    assert_eq!(got["text"].as_str().unwrap(), text_before);

    // ---- 重启：旧 app 退出，同一 WXLIKE_DATA_DIR 起新 CoreState ----
    a._app.cleanup_before_exit();
    let token_before = {
        let probe = AppState::new(&a.http);
        probe.local_open(&a.data_dir.join("messages.db")).unwrap();
        let token = wxlike_ui_lib::local_kv(&a.data_dir.join("messages.db"), "auth_token");
        drop(probe);
        token
    };
    assert!(
        token_before.is_some(),
        "登录凭据必须已落盘，否则重启无法恢复"
    );

    let app2 = boot();
    let alice2 = AppState::new(&a.http);
    alice2.set_auth_token(token_before.unwrap().as_str());
    app2.manage(alice2);
    app2.manage(CoreState::new());
    let handle2 = app2.handle().clone();

    // restore：从 kv 凭据恢复（不经登录表单）+ 重连 hub。
    let restore = call(&handle2, "identity.session.restore", json!({}));
    let restore_v = serde_json::to_value(restore).unwrap();
    assert_eq!(
        data_ok(&restore_v)["phase"],
        "authenticated",
        "重启后 restore 必须恢复会话：{restore_v}"
    );
    assert_eq!(
        data_ok(&restore_v)["account"]["user_id"],
        json!(a.alice_id),
        "恢复的必须是同一账号"
    );

    // 会话列表与重启前一致。
    let convs = call(&handle2, "messaging.conversations.list", json!({}));
    let convs_v = serde_json::to_value(convs).unwrap();
    assert!(
        data_ok(&convs_v)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["conv_id"] == json!(bob.conv_id)),
        "重启后会话列表仍含该会话：{convs_v}"
    );

    // 消息与重启前一致（同 msg_id、同方向、同内容）。
    let page = call(
        &handle2,
        "messaging.messages.page",
        json!({ "conv_id": bob.conv_id, "limit": 20 }),
    );
    let page_v = serde_json::to_value(page).unwrap();
    let messages = data_ok(&page_v)["items"].as_array().unwrap().clone();
    let mine = messages
        .iter()
        .find(|m| m["body"]["text"].as_str() == Some(text_before))
        .unwrap_or_else(|| panic!("重启后消息还在：{page_v}"));
    assert_eq!(
        mine["msg_id"],
        json!(msg_id_before),
        "重启前后同一条消息 msg_id 不变"
    );
    assert_eq!(mine["direction"], "out");

    // 重启后继续可用：再发一条，对端继续收。
    let text_after = "重启后的消息 win-t2";
    let send2 = call(
        &handle2,
        "messaging.send",
        json!({
            "conv_id": bob.conv_id,
            "body": { "kind": "text", "text": text_after },
            "client_msg_id": "win-t2-c2",
        }),
    );
    assert!(
        serde_json::to_value(send2).unwrap()["data"]["msg_id"]
            .as_str()
            .is_some(),
        "重启后发送失败"
    );
    let got2 = support::next_event(&bob.state, "Bob 收到重启后消息").await;
    assert_eq!(got2["text"].as_str().unwrap(), text_after);

    std::env::remove_var("WXLIKE_DATA_DIR");
}

// ===========================================================================
// 3. 游标补发 + 去重（在“发消息 → 重连/重订”业务链上断言，非孤立单测）
// ===========================================================================
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cursor_replay_misses_nothing_and_dedupes_on_resubscribe() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t3").await;
    let bob = attach_bob(&a, "t3").await;
    let core = a.handle.state::<CoreState>();

    // 探针监听器：等真实入站事件（收包泵 → forward_inbound → journal）。
    let probe = Capture::default();
    let _probe_id = probe.attach(&a.handle);

    // 冷订阅拿基线游标（与 webview 首次订阅同一回执）。
    let baseline = subscribe(&a.handle, &core, None);
    assert_eq!(
        baseline["subscribed"],
        json!(true),
        "冷订阅回执：{baseline}"
    );
    let old_cursor = baseline["cursor"]["cursor"].as_str().unwrap().to_string();
    assert!(!old_cursor.is_empty(), "冷订阅必须给出可续订游标");

    // “断线期间”：对端 Bob 真发一条到 Alice（Alice 的收包泵仍在进程内收包并记 journal，
    // 等价于 webview 卸载订阅期间桥侧事件日志继续累积）。
    let missed_text = "断线期间对方发来的消息 win-t3";
    bob.state
        .send_text(&bob.conv_id, vec![a.alice_id.clone()], missed_text)
        .expect("Bob 发送成功");

    // 等真实收包泵把这条入站消息推进桥事件日志（15s 级超时）。
    wait_until(
        || probe.has_message_text(missed_text),
        "Alice 收包泵收到 Bob 断线期间的消息",
    )
    .await;

    // 用旧游标重新订阅：补发不漏。
    let replay_cap = Capture::default();
    let _replay_id = replay_cap.attach(&a.handle);
    let replay = subscribe(
        &a.handle,
        &core,
        Some(json!({ "stream_id": "core", "cursor": old_cursor })),
    );
    assert_eq!(replay["subscribed"], json!(true), "重订回执：{replay}");
    assert_eq!(
        replay["gap"],
        json!(false),
        "同进程内补发不该有洞：{replay}"
    );
    assert!(
        replay["replayed"].as_u64().unwrap_or(0) >= 2,
        "一条入站文本 = message.created + conversation.upsert，至少补 2 条：{replay}"
    );
    assert!(
        replay_cap.has_message_text(missed_text),
        "旧游标补发必须包含断线期间漏掉的消息，实际事件：{:?}",
        replay_cap.events()
    );
    // 补发的消息事件 sender/conv 正确。
    let replayed_msg = replay_cap
        .events()
        .into_iter()
        .find(|e| e["payload"]["body"]["text"].as_str() == Some(missed_text))
        .expect("补发事件里要有那条消息");
    assert_eq!(
        replayed_msg["payload"]["conv_id"].as_str().unwrap(),
        bob.conv_id
    );
    assert_eq!(
        replayed_msg["payload"]["sender"]["user_id"]
            .as_str()
            .unwrap(),
        bob.id,
        "补发消息的 sender 必须是 Bob"
    );

    // 同一 event_id 不重复：补发事件 id 唯一。
    let ids = replay_cap.event_ids();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        ids.len(),
        "补发事件 event_id 不得重复：{ids:?}"
    );

    // 同一旧游标再次订阅：去重表命中，replayed=0，不再二次投递。
    let before = replay_cap.len();
    let again = subscribe(
        &a.handle,
        &core,
        Some(json!({ "stream_id": "core", "cursor": old_cursor })),
    );
    assert_eq!(
        again["replayed"],
        json!(0),
        "同一游标重复订阅不得二次补发：{again}"
    );
    assert_eq!(replay_cap.len(), before, "重复订阅不得多投递事件");

    std::env::remove_var("WXLIKE_DATA_DIR");
}

// ===========================================================================
// 4. 通讯录：已互加 → 第三人申请 → 对端 incoming → accept 后双方各多一人
// ===========================================================================
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn contacts_request_accept_both_sides_gain_one() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t4").await;
    let bob = attach_bob(&a, "t4").await;

    // 前置：Alice 的 relations.list 已能读到互加的 Bob。
    let list_a0 = call(&a.handle, "relations.list", json!({}));
    let list_a0_v = serde_json::to_value(list_a0).unwrap();
    let items_a0 = data_ok(&list_a0_v)["items"].as_array().unwrap();
    assert!(
        items_a0.iter().any(|c| c["user_id"] == json!(bob.id)),
        "已互加联系人必须出现在 relations.list：{list_a0_v}"
    );

    // 第三人 Carol：第二个桥 App（独立数据目录，避免与 Alice 的 kv/库互踩）。
    let dir_c = fresh_data_dir("t4-carol");
    std::env::set_var("WXLIKE_DATA_DIR", &dir_c);
    let app_c = boot();
    app_c.manage(AppState::new(&a.http));
    app_c.manage(CoreState::new());
    let handle_c = app_c.handle().clone();
    let carol_name = "carol_t4";
    handle_c
        .state::<AppState>()
        .register(carol_name, "pw")
        .unwrap();
    let login_c = call(
        &handle_c,
        "identity.session.login",
        json!({"username": carol_name, "password": "pw"}),
    );
    let login_c_v = serde_json::to_value(login_c).unwrap();
    let carol_id = data_ok(&login_c_v)["account"]["user_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Alice 向 Carol 发好友申请（经桥 dispatch）。
    let send_req = call(
        &a.handle,
        "relations.request.send",
        json!({"user_id": carol_id, "message": "你好，我是 Alice"}),
    );
    let send_req_v = serde_json::to_value(send_req).unwrap();
    assert_ok(&send_req_v, "relations.request.send");

    // Carol 侧 incoming 可见（经桥 dispatch，data 是数组）。
    let incoming = call(&handle_c, "relations.requests.incoming", json!({}));
    let incoming_v = serde_json::to_value(incoming).unwrap();
    let rows = data_ok(&incoming_v).as_array().unwrap();
    let req_id = rows
        .iter()
        .find(|r| r["from"]["user_id"] == json!(a.alice_id))
        .map(|r| r["request_id"].as_str().unwrap().to_string())
        .unwrap_or_else(|| panic!("Carol 的 incoming 必须看到 Alice 的申请：{incoming_v}"));

    // Carol 接受。
    let accept = call(
        &handle_c,
        "relations.request.accept",
        json!({"request_id": req_id}),
    );
    let accept_v = serde_json::to_value(accept).unwrap();
    assert_eq!(
        assert_ok(&accept_v, "relations.request.accept")["status"],
        json!("ACCEPTED"),
        "{accept_v}"
    );

    // 双方 relations.list 各多一人。
    let list_a1 = call(&a.handle, "relations.list", json!({}));
    let list_a1_v = serde_json::to_value(list_a1).unwrap();
    assert!(
        data_ok(&list_a1_v)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["user_id"] == json!(carol_id)),
        "Alice 接受后 relations.list 必须含 Carol：{list_a1_v}"
    );

    let list_c1 = call(&handle_c, "relations.list", json!({}));
    let list_c1_v = serde_json::to_value(list_c1).unwrap();
    assert!(
        data_ok(&list_c1_v)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["user_id"] == json!(a.alice_id)),
        "Carol 接受后 relations.list 必须含 Alice：{list_c1_v}"
    );

    std::env::remove_var("WXLIKE_DATA_DIR");
}

// ===========================================================================
// 5. 设置读写：preferences 往返 + app.server.config 往返（结束复原）
// ===========================================================================
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn preferences_and_server_config_roundtrip() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t5").await;

    // ---- preferences：读 → 改无害字段 compact → 再读一致 → 复原 ----
    let get0 = call(&a.handle, "preferences.get", json!({}));
    let get0_v = serde_json::to_value(get0).unwrap();
    let prefs0 = assert_ok(&get0_v, "preferences.get");
    let compact_before = prefs0["compact"].as_bool().unwrap_or(false);

    let set1 = call(
        &a.handle,
        "preferences.set",
        json!({"patch": {"compact": !compact_before}}),
    );
    let set1_v = serde_json::to_value(set1).unwrap();
    let prefs1 = assert_ok(&set1_v, "preferences.set");
    assert_eq!(
        prefs1["compact"],
        json!(!compact_before),
        "set 回执应回显合并后的偏好：{set1_v}"
    );

    let get1 = call(&a.handle, "preferences.get", json!({}));
    let get1_v = serde_json::to_value(get1).unwrap();
    assert_eq!(
        data_ok(&get1_v)["compact"],
        json!(!compact_before),
        "再 get 必须读回刚写入的值：{get1_v}"
    );

    // 复原，避免污染同进程后续（虽然每测试独立目录，仍显式复原）。
    let restore_prefs = call(
        &a.handle,
        "preferences.set",
        json!({"patch": {"compact": compact_before}}),
    );
    assert_ok(
        &serde_json::to_value(restore_prefs).unwrap(),
        "preferences 复原",
    );

    // ---- app.server.config：get → set 同一基址 → get 一致 → 复原 ----
    let cfg0 = call(&a.handle, "app.server.config.get", json!({}));
    let cfg0_v = serde_json::to_value(cfg0).unwrap();
    let base_before = assert_ok(&cfg0_v, "app.server.config.get")["base_url"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(base_before, a.http, "初始基址应是本测试真服务端：{cfg0_v}");

    let set_cfg = call(
        &a.handle,
        "app.server.config.set",
        json!({"base_url": a.http}),
    );
    let set_cfg_v = serde_json::to_value(set_cfg).unwrap();
    let cfg_set = assert_ok(&set_cfg_v, "app.server.config.set");
    assert_eq!(cfg_set["base_url"], json!(a.http), "{set_cfg_v}");
    assert_eq!(cfg_set["applied"], json!(true), "{set_cfg_v}");

    let cfg1 = call(&a.handle, "app.server.config.get", json!({}));
    let cfg1_v = serde_json::to_value(cfg1).unwrap();
    assert_eq!(
        data_ok(&cfg1_v)["base_url"],
        json!(a.http),
        "set 后再 get 必须一致：{cfg1_v}"
    );

    // 结束复原（写回原始基址；本测试结束后 app 即丢弃）。
    let restore_cfg = call(
        &a.handle,
        "app.server.config.set",
        json!({"base_url": base_before}),
    );
    assert_ok(
        &serde_json::to_value(restore_cfg).unwrap(),
        "app.server.config 复原",
    );

    std::env::remove_var("WXLIKE_DATA_DIR");
}

// ===========================================================================
// 6. 二级页真实数据链：favorite.add → list 命中 → remove → list 不再命中
// ===========================================================================
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn favorite_add_list_remove_chain() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t6").await;

    let conv = wxlike_ui_lib::direct_conv_id(&a.alice_id, "fav-peer");
    let source_msg_id = format!(
        "win-fav-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );

    let add = call(
        &a.handle,
        "favorite.add",
        json!({
            "body": {
                "source_conv": conv,
                "source_msg_id": source_msg_id,
                "kind": "text",
                "text": "收藏快照正文 win-t6",
                "sender": a.alice_id,
            }
        }),
    );
    let add_v = serde_json::to_value(add).unwrap();
    let fav_id = assert_ok(&add_v, "favorite.add")["id"]
        .as_str()
        .unwrap_or_else(|| panic!("favorite.add 必须回服务端收藏 id：{add_v}"))
        .to_string();
    assert!(!fav_id.is_empty());

    let list1 = call(&a.handle, "favorite.list", json!({}));
    let list1_v = serde_json::to_value(list1).unwrap();
    let favs1 = data_ok(&list1_v)["favorites"]
        .as_array()
        .unwrap_or_else(|| panic!("favorite.list 应回 {{favorites:[...]}}：{list1_v}"));
    assert!(
        favs1.iter().any(|f| f["id"] == json!(fav_id)),
        "add 后 list 必须命中该收藏：{list1_v}"
    );

    let remove = call(&a.handle, "favorite.remove", json!({"id": fav_id.clone()}));
    let remove_v = serde_json::to_value(remove).unwrap();
    assert_ok(&remove_v, "favorite.remove");

    let list2 = call(&a.handle, "favorite.list", json!({}));
    let list2_v = serde_json::to_value(list2).unwrap();
    let favs2 = data_ok(&list2_v)["favorites"]
        .as_array()
        .unwrap_or_else(|| panic!("favorite.list：{list2_v}"));
    assert!(
        !favs2.iter().any(|f| f["id"] == json!(fav_id)),
        "remove 后 list 不得再命中该收藏：{list2_v}"
    );

    std::env::remove_var("WXLIKE_DATA_DIR");
}

// ===========================================================================
// 7. 禁止假成功（契约级断言）
// ===========================================================================

/// 7① mini.install 桥无分支 → 必须 NOT_IMPLEMENTED，绝不假成功。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mini_install_is_honestly_not_implemented() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let app = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));
    app.manage(CoreState::new());
    let handle = app.handle().clone();

    let reply = call(&handle, "mini.install", json!({"app_id": "demo-miniapp"}));
    let reply_v = serde_json::to_value(reply).unwrap();
    assert_eq!(
        reply_v["ok"],
        json!(false),
        "mini.install 不许成功：{reply_v}"
    );
    assert_eq!(
        error_code(&reply_v),
        "NOT_IMPLEMENTED",
        "mini.install 必须如实报 NOT_IMPLEMENTED：{reply_v}"
    );
}

/// 7② 文章域（articles / publishers）桥无分支 → NOT_IMPLEMENTED。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn articles_domain_is_honestly_not_implemented() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let app = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));
    app.manage(CoreState::new());
    let handle = app.handle().clone();

    for action in ["articles.list", "articles.publishers.list"] {
        let reply = call(&handle, action, json!({}));
        let reply_v = serde_json::to_value(reply).unwrap();
        assert_eq!(reply_v["ok"], json!(false), "{action} 不许成功：{reply_v}");
        assert_eq!(
            error_code(&reply_v),
            "NOT_IMPLEMENTED",
            "{action} 必须报 NOT_IMPLEMENTED：{reply_v}"
        );
    }
}

/// 7③ 同一 idempotency_key 重发 messaging.send：不得产生第二条消息且返回 ok。
///
/// 期望（契约 §4.2）：`messaging.send:${convId}:${clientMsgId}` 重复提交时，
/// 桥/服务端去重，第二次返回 ok 且对端只收到一条、消息页只有一条。
///
/// 现状（2026-12 核查）：`act_messaging_send` → `message_send` 既没有读
/// `req.idempotency_key`，也没把 `client_msg_id` 透传给发送层；`send_body_status`
/// 每次 `Envelope::with_body` 都新生成 msg_id，桥 dispatch 层也没有按 key 去重的
/// 缓存。因此同一 key 重发会真的发出第二条。**按任务约束不自行补实现**，先以
/// `#[ignore]` 钉住期望，待桥补幂等去重后去掉 ignore 跑绿。
#[ignore = "桥 messaging.send 尚未按 idempotency_key/client_msg_id 去重（见函数注释），需补实现后启用"]
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idempotent_resend_of_send_produces_exactly_one_message() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t7c").await;
    let bob = attach_bob(&a, "t7c").await;

    let client_msg_id = "win-t7c-idem-1";
    let key = format!("messaging.send:{}:{client_msg_id}", bob.conv_id);
    let params = json!({
        "conv_id": bob.conv_id,
        "body": { "kind": "text", "text": "幂等重发 win-t7c" },
        "client_msg_id": client_msg_id,
    });

    let first = call_with(&a.handle, "messaging.send", params.clone(), Some(&key));
    let first_v = serde_json::to_value(first).unwrap();
    assert_ok(&first_v, "首次发送");
    let first_msg_id = data_ok(&first_v)["msg_id"].as_str().unwrap().to_string();

    // 对端收到第一条。
    let got = support::next_event(&bob.state, "Bob 收到首次发送").await;
    assert_eq!(got["text"].as_str().unwrap(), "幂等重发 win-t7c");

    // 同一 key + 同一参数重发：必须 ok，且不产生第二条。
    let second = call_with(&a.handle, "messaging.send", params, Some(&key));
    let second_v = serde_json::to_value(second).unwrap();
    assert_ok(&second_v, "幂等重发必须返回 ok");

    // 给重复投递一点窗口：若产生第二条，Bob 会再收到一条同文本。
    let mut duplicate = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), bob.state.next_event()).await {
            Ok(Ok(Some(ev))) if ev["text"].as_str() == Some("幂等重发 win-t7c") => {
                duplicate = true;
                break;
            }
            _ => break,
        }
    }
    assert!(!duplicate, "同一幂等键重发不得让对端收到第二条");

    // 消息页里同 client 文本只有一条，且 msg_id 与首次一致（或服务端去重返回同一 id）。
    let page = call(
        &a.handle,
        "messaging.messages.page",
        json!({ "conv_id": bob.conv_id, "limit": 50 }),
    );
    let page_v = serde_json::to_value(page).unwrap();
    let count = data_ok(&page_v)["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["body"]["text"].as_str() == Some("幂等重发 win-t7c"))
        .count();
    assert_eq!(count, 1, "消息页只能有一条：{page_v}");
    let only = data_ok(&page_v)["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["body"]["text"].as_str() == Some("幂等重发 win-t7c"))
        .unwrap();
    assert_eq!(
        only["msg_id"],
        json!(first_msg_id),
        "去重后应回同一条 msg_id"
    );

    std::env::remove_var("WXLIKE_DATA_DIR");
}

/// 7④ 凭据在服务端失效后调 messaging.conversations.list → UNAUTHENTICATED。
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conversations_list_unauthenticated_after_credential_revoked() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let a = setup_alice("t7d").await;

    // 用独立探针把桥当前那张凭据在服务端撤销（桥内存里仍持有它，模拟“凭据失效”）。
    let token = a
        .handle
        .state::<AppState>()
        .auth_token()
        .expect("登录后应有凭据");
    let probe = AppState::new(&a.http);
    probe.set_auth_token(&token);
    probe
        .raw_json("POST", "/api/logout", None)
        .expect("探针撤销凭据应成功");

    let reply = call(&a.handle, "messaging.conversations.list", json!({}));
    let reply_v = serde_json::to_value(reply).unwrap();
    assert_eq!(
        reply_v["ok"],
        json!(false),
        "失效凭据不许出会话列表：{reply_v}"
    );
    assert_eq!(
        error_code(&reply_v),
        "UNAUTHENTICATED",
        "凭据失效后 conversations.list 必须映射 UNAUTHENTICATED：{reply_v}"
    );

    std::env::remove_var("WXLIKE_DATA_DIR");
}
