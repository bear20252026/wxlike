//! #293 台账（G01-293）：四个"报成功但不做那件事"的桥 handler 改成**可判定**的。
//!
//! 每条都配一条能红的断言——mock 服务端不响应 / 装了个成功但其实没做 / 少给字段时，
//! action 必须**报错**，不许交出 `{"cancelled": true}` / `{"revoked": true}` 那种
//! 凭据。写得出成功信封的地方，都必须同时给出"那件事真在服务端发生了"的证据。
//!
//! 四条口径与判据：
//! 1. `identity.qr_login.cancel`：只停本地轮询不算取消。#684 Stage 3B-2 后桌面
//!    统一走 `/api/qr/login`（PKCE）：取消打 `POST /api/qr/login/{id}/reject`，
//!    该面要求**扫码者会话**且票据处于 `scanned`（服务端
//!    `crates/features/identity/src/qr_login/exchange.rs::reject_with`）；有本地
//!    verifier 时再 `GET /api/qr/login/{id}?verifier=` 回查必须是 `rejected`。
//!    做不到（未扫码 / 不是扫码者 / 链路不通）就报错并保留本地轮询，绝不回
//!    `cancelled: true`。桌面创建者在未扫码阶段没有创建者撤票端点，故未扫码
//!    取消稳定报 `NOT_IMPLEMENTED`（需手机侧操作），链路不通报 `OFFLINE`。
//! 2. `identity.session.logout` / `identity.qr_login.switch_account`：必须真的调
//!    `POST /api/logout`，并且**回查**旧凭据再打 `/api/me` 拿到 401 才算撤销；
//!    撤销没生效时本地会话原样保留（抹掉一张还生效的凭据只会让人失去重试机会）。
//! 3. `media.upload.begin/part/complete/cancel` 已改为真实转发到
//!    `/api/v1/uploads`：缺/空/非字符串 `upload_id` 在发 HTTP 前一律 `VALIDATION`；
//!    未知会话的 cancel/part/complete 撞服务端 404 → `VALIDATION`（不是本地成功）；
//!    cancel 走 `POST /api/v1/uploads/{id}/cancel` 并回服务端 `status:"canceled"`，
//!    不再有 `local_only/server_notified:false` 假回执；取消后 complete 撞 410 →
//!    `CONFLICT`，重复 cancel 幂等返回同一 canceled 会话。
//! 4. `AppState::login/register`：响应 2xx 但没有 `token` 时报错，不存 `Some("")`
//!    ——空 bearer 之后的现象是远程 401/超时，栈里查不到"登录其实没拿到凭据"。
//!
//! 真 HTTP 面：正例全部走 `support::stack()` 的真服务端（platform + hub），
//! 只有"服务端说谎"这类形状必须自建小 axum——那正是真服务端不会给的响应形状。

#![allow(dead_code)] // 分次落盘：某一段的夹具在后续段落才用到

use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState};
use wxlike_ui_lib::AppState;

mod support;

use crate::support::stack;

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

/// `WXLIKE_DATA_DIR` 是进程级环境变量：需要本地库的用例整测试体串行化。
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn request(action: &str, params: Value) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("g01-293-cancel-{action}"),
        idempotency_key: None,
        params,
    }
}

fn boot() -> (MockApp, MockHandle) {
    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    let handle = app.handle().clone();
    (app, handle)
}

/// 一条 core_dispatch → JSON 信封（与 webview 同视角）。
///
/// 独立 OS 线程执行：ureq 是阻塞的，不能占住要等服务端应答的 tokio worker
/// （与 `bridge_wallet_auth.rs` 同一口径）。
fn call(app: &MockHandle, action: &str, params: Value) -> Value {
    let handle = app.clone();
    let req = request(action, params);
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, req)).unwrap()
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// 成功信封必须有 `data` 且不是 null——`{"data": null}` 与失败没区别，正是本卡要消灭的。
fn ok_data<'a>(reply: &'a Value, what: &str) -> &'a Value {
    assert_eq!(reply["ok"], json!(true), "{what} 必须成功，实际：{reply}");
    let data = reply
        .get("data")
        .unwrap_or_else(|| panic!("{what} 的成功信封必须带 data：{reply}"));
    assert!(!data.is_null(), "{what} 成功时 data 不许是 null：{reply}");
    data
}

/// 失败信封：`ok:false` + 指定错误码 + 没有 `data` + 消息非空。
fn error<'a>(reply: &'a Value, what: &str, want: &str) -> &'a Value {
    assert_eq!(
        reply["ok"],
        json!(false),
        "{what} 必须失败，不许伪造成功：{reply}"
    );
    assert!(
        reply.get("data").is_none(),
        "{what} 失败时不许带 data 字段：{reply}"
    );
    let err = &reply["error"];
    assert_eq!(err["code"], json!(want), "{what} 的错误码不对：{reply}");
    assert!(
        !err["message"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .is_empty(),
        "{what} 的失败要带原因：{reply}"
    );
    err
}

/// 已注册的 AppState + 桥句柄；返回的 String 是**服务端签发的那张凭据**。
fn signed_in(http: &str, name: &str) -> (MockApp, MockHandle, String) {
    let (app, handle) = boot();
    let state = AppState::new(http);
    let reply = state
        .register(name, "pw")
        .unwrap_or_else(|e| panic!("{name} 注册失败：{e}"));
    let token = reply["token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| panic!("注册响应没有 token：{reply}"))
        .to_string();
    app.manage(state);
    (app, handle, token)
}

/// 这张凭据在服务端还活着吗？活着返回 true。
///
/// 失败时钉住**必须是 401**（"撤销生效"的判据是服务端不再认这张票，不是"请求
/// 出错了"这种含糊现象——服务挂了也会出错）。
fn token_works(http: &str, token: &str) -> bool {
    let probe = AppState::new(http);
    probe.set_auth_token(token);
    match probe.me() {
        Ok(_) => true,
        Err(err) => {
            assert!(
                err.contains("(401)"),
                "被撤销的凭据必须撞上 401，实际是：{err}"
            );
            false
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn login_refuses_to_store_an_empty_credential() {
    let base = lying_login_server();
    let state = AppState::new(&base);

    // 200 + 没有 token：旧写法存下 `Some("")`，之后每个请求都带一个空 bearer，
    // 现象是远程 401/超时，栈里查不到真因。现在必须是错误，且不落任何凭据。
    let err = state
        .login("alice", "pw")
        .expect_err("响应里没有 token 就不能算登录成功");
    assert!(err.contains("token"), "要指名缺哪个字段：{err}");
    assert!(
        state.auth_token().is_none(),
        "不许留下 Some(\"\") 这种看着像凭据的东西：{:?}",
        state.auth_token()
    );

    // 注册同一条规则。
    let err = state
        .register("bob", "pw")
        .expect_err("注册响应没有 token 也不算成功");
    assert!(err.contains("token"), "{err}");
    assert!(state.auth_token().is_none(), "{:?}", state.auth_token());

    // 桥侧视角：UI 拿到的必须是错误信封，不是"登录成功"的投影。
    let (app, handle) = boot();
    app.manage(AppState::new(&base));
    let reply = call(
        &handle,
        "identity.session.login",
        json!({"username": "alice", "password": "pw"}),
    );
    let err = error(&reply, "缺 token 的登录（经桥）", "INTERNAL");
    assert!(
        err["message"]
            .as_str()
            .unwrap_or_default()
            .contains("token"),
        "{reply}"
    );
    assert!(
        !reply.to_string().contains("authenticated"),
        "不许把这次失败投影成已登录：{reply}"
    );
}

// ---------------------------------------------------------------------------
// 自建小服务（"服务端说谎"这类形状，真服务端不会给）
// ---------------------------------------------------------------------------

/// 在**独立 OS 线程**的 current-thread 运行时里起一个小 axum 服务。
///
/// 不用 `tokio::spawn` 挂到测试运行时上：用例里的桥调用是阻塞的（ureq），
/// 服务任务与它抢同一批 worker 时会偶发 `os error 10053`（本机 8 条用例并行
/// 实测到过一次）。服务端自己一条线程，就不看测试运行时的脸色。
fn spawn_server(router: axum::Router) -> String {
    let (tx, rx) = std::sync::mpsc::channel::<std::net::SocketAddr>();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("mock 服务的当前线程运行时");
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .expect("mock 服务绑定端口");
        let addr = listener.local_addr().expect("mock 服务地址");
        tx.send(addr).expect("mock 服务上线通知");
        rt.block_on(async move {
            let _ = axum::serve(listener, router).await;
        });
    });
    let addr = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("mock 服务没起来");
    wait_until_serving(addr);
    format!("http://{addr}")
}

/// 端口在 listen ≠ 已经在应答：先真探一次，拿到响应字节才交给用例
/// （高负载下 accept 会慢，宁可等，也不要让它"约 2% 自己红"）。
fn wait_until_serving(addr: std::net::SocketAddr) {
    use std::io::{Read as _, Write as _};
    for _ in 0..400 {
        if let Ok(mut stream) = std::net::TcpStream::connect(addr) {
            let req = "GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
            if stream.write_all(req.as_bytes()).is_ok() {
                let mut buf = [0u8; 16];
                if stream.read(&mut buf).is_ok() {
                    return;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("mock 服务始终没有开始应答：{addr}");
}

/// 2xx 但不签发凭据的登录/注册端点（真服务端不会这么答，所以自建）。
fn lying_login_server() -> String {
    spawn_server(
        axum::Router::new()
            .route(
                "/api/login",
                axum::routing::post(|| async { r#"{"user_id":"u-alice"}"# }),
            )
            .route(
                "/api/register",
                axum::routing::post(|| async { r#"{"user_id":"u-bob"}"# }),
            ),
    )
}

/// 台账第 4 条的正向对照：真服务端给了凭据就必须存下来（非空、能用）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_real_token_is_stored_and_usable() {
    let (http, _quic, _platform) = stack().await;
    let (_app, _handle, token) = signed_in(&http, "t_ok");
    assert!(!token.is_empty(), "真服务端要签发凭据：{token}");
    assert!(token_works(&http, &token), "刚签发的凭据必须能用");
}

// ---------------------------------------------------------------------------
// 台账第 2 条：logout / switch_account 必须真的把凭据在服务端撤销
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logout_revokes_the_credential_on_the_server() {
    let (http, _quic, _platform) = stack().await;
    let (_app, handle, token) = signed_in(&http, "s_alice");
    assert!(
        token_works(&http, &token),
        "夹具凭据本来必须有效，否则这条测试证不了任何事"
    );

    let reply = call(&handle, "identity.session.logout", json!({}));
    let data = ok_data(&reply, "退出登录");
    assert_eq!(data["revoked"], json!(true), "{reply}");
    assert_eq!(
        data["server_revoked"],
        json!(true),
        "撤销必须带服务端确证这一半：{reply}"
    );
    assert!(
        !reply.to_string().contains(&token),
        "Bearer 不许出现在桥的返回里：{reply}"
    );

    // 判据：拿那张旧凭据再打一次需要鉴权的端点，必须 401。
    assert!(
        !token_works(&http, &token),
        "退出之后旧凭据必须已经不被服务端接受"
    );
    // 本地也不再持有它。
    assert_eq!(
        handle.state::<AppState>().auth_token(),
        None,
        "服务端撤销确认后本地凭据必须清掉"
    );
}

/// 服务端把登出"装成成功"（2xx 但那行会话还在）⇒ 桥不许跟着报 `revoked: true`。
///
/// 这条就是台账本体：`emit(signed_out)` 之后直接回成功，一次服务端调用都没有。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lying_logout_endpoint_must_not_report_revoked() {
    let base = lying_logout_server();
    let (app, handle) = boot();
    let state = AppState::new(&base);
    state.set_auth_token("tk-1");
    app.manage(state);

    let reply = call(&handle, "identity.session.logout", json!({}));
    let err = error(&reply, "服务端假撤销的登出", "DEPENDENCY_UNAVAILABLE");
    let msg = err["message"].as_str().unwrap_or_default();
    assert!(msg.contains("/api/me"), "要说清是怎么发现的：{reply}");
    assert!(
        !reply.to_string().contains("revoked"),
        "不许把这次失败投影成已撤销：{reply}"
    );
    // 撤销没生效时**不清本地**：抹掉一张仍然生效的凭据只会让人失去重试的机会。
    assert_eq!(
        handle.state::<AppState>().auth_token().as_deref(),
        Some("tk-1"),
        "撤销没确认，本地凭据必须还在"
    );
}

/// 服务端压根不响应 ⇒ 报错（OFFLINE，可重试），且不落 signed_out 投影。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreachable_logout_reports_offline_and_keeps_the_session() {
    let (app, handle) = boot();
    let state = AppState::new("http://127.0.0.1:1");
    state.set_auth_token("tk-dead-port");
    app.manage(state);

    let reply = call(&handle, "identity.session.logout", json!({}));
    let err = error(&reply, "登不出去的服务端", "OFFLINE");
    assert!(err["retryable"].as_bool().unwrap_or(false), "{reply}");
    // 传输层拒绝的用户可见信封不许泄漏内网地址/端口、完整 URL 或 OS 原始错误串
    // （分类发生在类型化 ureq::Error 层，message 只给稳定中文原因）。
    let text = reply.to_string();
    for leaked in [
        "127.0.0.1:1",
        "http://",
        "https://",
        "os error",
        "Connection Failed",
        "Connect error",
    ] {
        assert!(
            !text.contains(leaked),
            "OFFLINE 信封不得泄漏 {leaked}：{reply}"
        );
    }
    assert_eq!(
        handle.state::<AppState>().auth_token().as_deref(),
        Some("tk-dead-port"),
        "没撤销成功就不许偷偷清本地"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switch_account_revokes_before_wiping_the_local_session() {
    let (http, _quic, _platform) = stack().await;
    let (_app, handle, token) = signed_in(&http, "s_bob");

    let reply = call(&handle, "identity.qr_login.switch_account", json!({}));
    let data = ok_data(&reply, "切换账号");
    assert_eq!(data["revoked"], json!(true), "{reply}");
    assert_eq!(data["server_revoked"], json!(true), "{reply}");
    assert!(
        !token_works(&http, &token),
        "切换账号后旧凭据必须已经在服务端作废（否则旧账号还能被这台设备接着用）"
    );
}

/// 同一条判据也要钉在 switch_account 上：旧实现这里连一次服务端调用都没有，
/// `emit(signed_out)` 之后直接回 `{"revoked": true}`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn switch_account_refuses_when_the_server_did_not_revoke() {
    let base = lying_logout_server();
    let (app, handle) = boot();
    let state = AppState::new(&base);
    state.set_auth_token("tk-1");
    app.manage(state);

    let reply = call(&handle, "identity.qr_login.switch_account", json!({}));
    error(&reply, "服务端没撤销的切换账号", "DEPENDENCY_UNAVAILABLE");
    assert_eq!(
        handle.state::<AppState>().auth_token().as_deref(),
        Some("tk-1"),
        "撤销没确证 ⇒ 本地会话原样保留"
    );
    assert!(
        !reply.to_string().contains("revoked"),
        "不许把这次失败投影成已撤销：{reply}"
    );
}

/// 没有会话时退出：报错，不许回一个 `revoked: true` 的空成功。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logging_out_without_a_session_is_not_a_success() {
    let (app, handle) = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));
    let reply = call(&handle, "identity.session.logout", json!({}));
    error(&reply, "没有会话就点退出", "UNAUTHENTICATED");
}

/// 收了 `/api/logout` 但从不删会话的服务端（台账第 2 条的形状只能自建）。
fn lying_logout_server() -> String {
    spawn_server(
        axum::Router::new()
            .route(
                "/api/logout",
                axum::routing::post(|| async { r#"{"ok":true}"# }),
            )
            .route(
                "/api/me",
                axum::routing::get(|headers: axum::http::HeaderMap| async move {
                    // 只认 Bearer 在不在，从不校验它是否已被撤销：这就是"报了成功其实没做"。
                    let bearer = headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    if bearer == "Bearer tk-1" {
                        return (
                            axum::http::StatusCode::OK,
                            r#"{"user_id":"u-alice","name":"alice"}"#.to_string(),
                        );
                    }
                    (
                        axum::http::StatusCode::UNAUTHORIZED,
                        r#"{"error":"expired"}"#.to_string(),
                    )
                }),
            ),
    )
}

// ---------------------------------------------------------------------------
// 台账第 1 条：identity.qr_login.cancel 必须真的撤销服务端票据
// ---------------------------------------------------------------------------

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

/// 记路的 QR mock：只用来造"撤销面拒绝 / 路由没挂 / 回查不是 rejected"这几类
/// 真服务端不会给的响应形状，并把桥按顺序打出来的每个请求记下来——
/// "缺 id 时到底有没有发过撤销请求"这种判据只能这么证。
#[derive(Clone)]
struct MockQr {
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    reject_status: u16,
    reject_msg: &'static str,
    ticket_state: &'static str,
}

impl MockQr {
    fn new(reject_status: u16, reject_msg: &'static str, ticket_state: &'static str) -> Self {
        Self {
            seen: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            reject_status,
            reject_msg,
            ticket_state,
        }
    }

    fn note(&self, method: &str, path: String) {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(format!("{method} {path}"));
    }

    /// 桥打过的请求（顺序敏感）。
    fn calls(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

async fn mock_reject(
    State(mock): State<MockQr>,
    Path(ticket): Path<String>,
) -> (StatusCode, Json<Value>) {
    mock.note("POST", format!("/api/qr/login/{ticket}/reject"));
    let status =
        StatusCode::from_u16(mock.reject_status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(json!({ "error": mock.reject_msg })))
}

async fn mock_poll(State(mock): State<MockQr>, Path(ticket): Path<String>) -> Json<Value> {
    mock.note("GET", format!("/api/qr/login/{ticket}"));
    Json(json!({ "state": mock.ticket_state }))
}

async fn mock_anything(State(mock): State<MockQr>, req: axum::extract::Request) -> Response {
    mock.note(req.method().as_str(), req.uri().path().to_string());
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "no such route on this mock" })),
    )
        .into_response()
}

/// 起 QR mock 并返回 `(base_url, 句柄)`；句柄用 `calls()` 读请求流水。
fn qr_mock(mock: MockQr) -> (String, MockQr) {
    let base = spawn_server(
        axum::Router::new()
            // 就绪探针（`wait_until_serving`）打的是 `GET /`：给它一条**不记账**
            // 的路由，否则流水第一条永远是探针，"缺 id 时一条请求都不许发出去"
            // 这种判据就没法写了。
            .route("/", axum::routing::get(|| async { "mock qr is up" }))
            .route(
                "/api/qr/login/{ticket_id}/reject",
                axum::routing::post(mock_reject),
            )
            .route("/api/qr/login/{ticket_id}", axum::routing::get(mock_poll))
            .fallback(mock_anything)
            .with_state(mock.clone()),
    );
    (base, mock)
}

/// 测试用 PKCE verifier（64 字符 unreserved，满足服务端 43..=128 校验）。
const TEST_QR_VERIFIER: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";

/// 服务端那张票的当前状态（独立凭据视角，绕开桥，免得自己查自己）。
/// 新契约轮询必须带本地 verifier。
fn server_qr_state(probe: &AppState, qr_id: &str, verifier: &str) -> String {
    let path = format!("/api/qr/login/{qr_id}?verifier={verifier}");
    probe
        .raw_json("GET", &path, None)
        .unwrap_or_else(|e| panic!("回查票据 {qr_id} 的状态失败：{e}"))["state"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// 直接对服务端建一张票并完成 bind（不经过桥，所以不会起轮询线程）。
/// 返回 `(qr_id, secret, verifier)`；verifier 由测试本地生成并用于后续轮询。
fn raw_create_qr_login(probe: &AppState) -> (String, String, String) {
    let created = probe
        .raw_json(
            "POST",
            "/api/qr/login",
            Some(&json!({ "device_id": "desk-test", "platform": "desktop" })),
        )
        .expect("真服务端建票必须成功（/api/qr/login 未挂载 = 夹具坏了）");
    let qr_id = created["qr_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            created["ticket"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| panic!("建票响应没有 qr_id/ticket：{created}"));
    let secret = created["secret"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| panic!("建票响应没有 secret：{created}"))
        .to_string();
    let verifier = TEST_QR_VERIFIER.to_string();
    probe
        .raw_json(
            "POST",
            &format!("/api/qr/login/{qr_id}/bind"),
            Some(&json!({
                "secret": secret,
                "verifier": verifier,
                "device_id": "desk-test",
                "platform": "desktop",
                "label": "测试桌面",
            })),
        )
        .expect("bind 必须成功（verifier/device_id/platform 合法）");
    (qr_id, secret, verifier)
}

/// ①取消后回查票据状态必须是 rejected（不是 pending/scanned/approved）。
///
/// 新契约 reject 只认扫码者会话且票据处于 scanned，所以要造出"这条会话真有权
/// 撤销"的形状：同一账号既建票（raw create+bind）又扫自己的票，再经桥 cancel。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_qr_login_leaves_the_ticket_rejected_on_the_server() {
    let (http, _quic, _platform) = stack().await;
    let (_app, handle, token) = signed_in(&http, "q_cancel_ok");
    let desk = AppState::new(&http);
    desk.set_auth_token(&token);
    let (ticket, secret, verifier) = raw_create_qr_login(&desk);
    desk.raw_json(
        "POST",
        "/api/qr/login/scan",
        Some(&json!({ "secret": secret })),
    )
    .expect("同一账号扫自己的票：把票据推到唯一可撤销的 scanned 档");
    assert_eq!(
        server_qr_state(&desk, &ticket, &verifier),
        "scanned",
        "夹具先把票推到 scanned，否则这条测试证不了撤销"
    );

    let reply = call(
        &handle,
        "identity.qr_login.cancel",
        json!({ "challenge_id": ticket.clone() }),
    );
    let data = ok_data(&reply, "取消扫码登录（这条会话有权撤销）");
    assert_eq!(data["cancelled"], json!(true), "{reply}");
    assert_eq!(data["server_revoked"], json!(true), "{reply}");
    assert_eq!(data["state"], json!("rejected"), "{reply}");

    // 判据本体：桥说已撤销，服务端那张票就必须真的已是 rejected。
    let now = server_qr_state(&desk, &ticket, &verifier);
    assert_eq!(
        now, "rejected",
        "取消后服务端状态必须已是 rejected，实际 {now}"
    );
    // 撤销真挡住登录：手机侧再也批不了这张票。
    let approve = desk.raw_json(
        "POST",
        &format!("/api/qr/login/{ticket}/approve"),
        Some(&json!({})),
    );
    assert!(
        approve.is_err(),
        "已撤销的票据不能再被批准，实际：{approve:?}"
    );
}

/// ②-无权：桌面自建的票还没人扫 ⇒ reject 面 409（需扫码者会话且票据处于
/// scanned）⇒ 报错并说"未撤销、需手机侧操作"，绝不回 `cancelled: true`
/// （停本地轮询拦不住手机点"同意"）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qr_cancel_without_a_scanner_reports_not_revoked_instead_of_cancelled() {
    let (http, _quic, _platform) = stack().await;
    let (_app, handle, token) = signed_in(&http, "q_cancel_noauth");
    let desk = AppState::new(&http);
    desk.set_auth_token(&token);
    let (ticket, _secret, verifier) = raw_create_qr_login(&desk);

    let reply = call(
        &handle,
        "identity.qr_login.cancel",
        json!({ "challenge_id": ticket.clone() }),
    );
    let err = error(&reply, "无权撤销的扫码取消", "NOT_IMPLEMENTED");
    let msg = err["message"].as_str().unwrap_or_default();
    assert!(msg.contains("未生效"), "要说清取消没生效：{reply}");
    assert!(msg.contains("手机侧"), "要指出只能靠手机侧：{reply}");
    assert!(msg.contains(&ticket), "要点名是哪张票据：{reply}");
    assert!(
        !reply.to_string().contains("cancelled"),
        "不许把没撤销报成已取消：{reply}"
    );
    // 实话要与现实一致：服务端那张票确实还在原处（pending）。
    assert_eq!(
        server_qr_state(&desk, &ticket, &verifier),
        "pending",
        "撤销没生效时服务端状态不许被说成变了"
    );
}

/// ②-非 2xx：撤销面回 403（"你不是扫码那一侧的账号"）⇒ action 报错。
///
/// 形状只能自建：真服务端在这条会话下给的是 409（没人扫过），而 403 对应的
/// "别人扫了但不是你"需要两条凭据同时出现在桥里。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qr_cancel_surfaces_a_refusing_server_as_error_not_cancelled() {
    let (mock, seen) = qr_mock(MockQr::new(403, "not the scanning account", "scanned"));
    let (app, handle) = boot();
    let state = AppState::new(mock.as_str());
    state.set_auth_token("tk-creator");
    app.manage(state);

    let reply = call(
        &handle,
        "identity.qr_login.cancel",
        json!({ "ticket_id": "tk-42", "verifier": TEST_QR_VERIFIER }),
    );
    let err = error(&reply, "服务端拒绝撤销的取消", "NOT_IMPLEMENTED");
    let msg = err["message"].as_str().unwrap_or_default();
    assert!(msg.contains("403"), "要把服务端的拒绝原样带回来：{reply}");
    assert!(msg.contains("scanned"), "要给出回查到的状态：{reply}");
    assert!(
        !reply.to_string().contains("cancelled"),
        "不许把没撤销报成已取消：{reply}"
    );
    // 报错之前确实发了撤销请求，并在拒绝后用 verifier 回查过（不是"没做就说没做"）。
    assert_eq!(
        seen.calls(),
        vec![
            "POST /api/qr/login/tk-42/reject".to_string(),
            "GET /api/qr/login/tk-42".to_string()
        ],
        "撤销 + 回查两次都要真的打出去"
    );
}

/// ②-连不上：撤销请求没送到 ⇒ 报错，且必须是可重试的 OFFLINE，
/// 而不是 `NOT_IMPLEMENTED`（后者读起来像"这条功能永远做不了"）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qr_cancel_against_an_unreachable_server_is_retryable_and_not_cancelled() {
    let (app, handle) = boot();
    let state = AppState::new("http://127.0.0.1:1");
    state.set_auth_token("tk-dead-port");
    app.manage(state);

    let reply = call(
        &handle,
        "identity.qr_login.cancel",
        json!({ "challenge_id": "tk-9" }),
    );
    let err = error(&reply, "服务端连不上的取消", "OFFLINE");
    assert!(err["retryable"].as_bool().unwrap_or(false), "{reply}");
    let msg = err["message"].as_str().unwrap_or_default();
    assert!(msg.contains("没送到"), "要说清是请求没送到：{reply}");
    assert!(
        !reply.to_string().contains("cancelled"),
        "链路断了更不许报成已取消：{reply}"
    );
}

/// ③-缺关键参数：没有票据 id（参数没给/空串/全空白）且桥内也没有进行中的票据
/// ⇒ VALIDATION，而且**一条 HTTP 都不许发**——旧形状是 `unwrap_or_default()`
/// 拿空串当 id 去 `/api/qr/login//reject` 走一圈再回成功。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qr_cancel_without_a_ticket_id_never_touches_the_revoke_endpoint() {
    let (mock, seen) = qr_mock(MockQr::new(403, "not the scanning account", "scanned"));
    let (app, handle) = boot();
    let state = AppState::new(mock.as_str());
    state.set_auth_token("tk-creator");
    app.manage(state);

    let cases = [
        ("参数整个没给", json!({})),
        ("ticket_id 是空串", json!({ "ticket_id": "" })),
        ("challenge_id 是空白", json!({ "challenge_id": "   " })),
        ("两个都空", json!({ "challenge_id": "", "ticket_id": "" })),
    ];
    for (what, params) in cases {
        let reply = call(&handle, "identity.qr_login.cancel", params);
        error(&reply, &format!("缺票据 id 的取消（{what}）"), "VALIDATION");
        assert!(
            !reply.to_string().contains("cancelled"),
            "{what}：不许回 cancelled:true：{reply}"
        );
    }
    assert!(
        seen.calls().is_empty(),
        "缺 id 时一条请求都不许发出去，实际发了：{:?}",
        seen.calls()
    );
}

/// ③-空串不许顶替有效 id：点名参数优先取到的那张票才是撤销目标。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn blank_ticket_id_never_becomes_the_revoke_target() {
    let (mock, seen) = qr_mock(MockQr::new(403, "not the scanning account", "scanned"));
    let (app, handle) = boot();
    let state = AppState::new(mock.as_str());
    state.set_auth_token("tk-creator");
    app.manage(state);

    let reply = call(
        &handle,
        "identity.qr_login.cancel",
        json!({ "challenge_id": "tk-A", "ticket_id": "", "verifier": TEST_QR_VERIFIER }),
    );
    error(&reply, "空 ticket_id 不许顶替有效 id", "NOT_IMPLEMENTED");
    assert_eq!(
        seen.calls(),
        vec![
            "POST /api/qr/login/tk-A/reject".to_string(),
            "GET /api/qr/login/tk-A".to_string()
        ],
        "{reply}"
    );
    for call_log in seen.calls() {
        assert!(
            !call_log.contains("/api/qr/login//") && !call_log.contains("/api/qr/login/%20"),
            "撤销请求打到了空票据 id：{call_log}"
        );
    }
}

// ---------------------------------------------------------------------------
// 台账第 3 条：media.upload.cancel 不许把"没删掉"报成"已取消"
// ---------------------------------------------------------------------------

/// 缺 `upload_id`：VALIDATION。这一步必须发生在任何 HTTP 之前，
/// 所以拿死端口当服务端也能验——真发了 HTTP 才会折成 OFFLINE/INTERNAL。
/// cancel/part/complete 三条上传面共用同一道入参闸（part/complete 也先取 upload_id）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn media_upload_cancel_requires_an_upload_id() {
    let (app, handle) = boot();
    app.manage(AppState::new("http://127.0.0.1:1"));

    let actions = [
        "media.upload.cancel",
        "media.upload.part",
        "media.upload.complete",
    ];
    let cases = [
        ("参数整个没给", json!({})),
        ("空串", json!({ "upload_id": "" })),
        ("全空白", json!({ "upload_id": "   " })),
        ("不是字符串", json!({ "upload_id": 42 })),
    ];
    for action in actions {
        for (what, params) in &cases {
            let reply = call(&handle, action, params.clone());
            error(
                &reply,
                &format!("{action} 缺 upload_id（{what}）"),
                "VALIDATION",
            );
            let text = reply.to_string();
            assert!(
                !text.contains("cancelled") && !text.contains("media_id"),
                "{action}（{what}）：入参校验失败不许带假成功字段：{reply}"
            );
        }
    }
}

/// 服务端根本没有这张会话：cancel/part/complete 都必须撞服务端 404 并映射成
/// VALIDATION，不许在本地"remove 落空照样回成功"，也不许返回假 media_id/分片进度。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_an_unknown_upload_is_an_error_not_a_cancelled_receipt() {
    let (http, _quic, _platform) = stack().await;
    let (_app, handle, _token) = signed_in(&http, "q_unknown_media");

    // (action, params, 说明)：三条上传面在未知 upload_id 上都要走服务端 404。
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "media.upload.cancel",
            json!({ "upload_id": "up-unknown-cancel-0001" }),
            "取消不存在的上传",
        ),
        (
            "media.upload.part",
            json!({
                "upload_id": "up-unknown-part-0002",
                "offset": 0,
                "length": 1,
                "data_base64": "eA=="
            }),
            "给不存在的上传分片",
        ),
        (
            "media.upload.complete",
            json!({ "upload_id": "up-unknown-complete-0003" }),
            "完成不存在的上传",
        ),
    ];
    for (action, params, what) in cases {
        let reply = call(&handle, action, params);
        let err = error(&reply, what, "VALIDATION");
        assert!(
            err["message"].as_str().unwrap_or_default().contains("404"),
            "{what}：应钉住服务端 404 映射，实际：{reply}"
        );
        let text = reply.to_string();
        assert!(
            !text.contains("local_only") && !text.contains("\"media_id\""),
            "{what}：未知会话不许回本地假回执/假 media_id：{reply}"
        );
    }
}

/// 真实取消：begin 拿到服务端 upload_id，cancel 转发到
/// `POST /api/v1/uploads/{id}/cancel`，回执是服务端会话（`status:"canceled"`），
/// 不再有 `local_only/server_notified` 本地假字段。判据有三：
/// 1) cancel 成功且回显同一 upload_id + `canceled` 状态；
/// 2) 取消后 complete 被服务端拒绝（410 → CONFLICT），证明会话在服务端真的关了；
/// 3) 重复 cancel 幂等成功（服务端对已 canceled 会话原样返回，不报错）。
// 环境变量是进程级的：这条用例整测试体持锁串行化，跨 await 持锁是刻意的
// （与 `core_bridge_e2e.rs` 同一口径）。
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn media_upload_cancel_forwards_to_server_and_reports_canceled_session() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (http, _quic, _platform) = stack().await;
    std::env::set_var("WXLIKE_DATA_DIR", fresh_data_dir("upload_cancel"));
    let (_app, handle, _token) = signed_in(&http, "q_upload_cancel");

    // begin 走真实 POST /api/v1/uploads：回服务端签发的 upload_id 与分片大小。
    let begun = call(
        &handle,
        "media.upload.begin",
        json!({ "name": "a.bin", "mime": "application/octet-stream", "size": 4 }),
    );
    let begin = ok_data(&begun, "开始上传");
    let upload_id = begin["upload_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| panic!("begin 没给服务端 upload_id：{begin}"))
        .to_string();
    assert!(
        begin["chunk_size"].as_u64().unwrap_or(0) > 0,
        "begin 应回服务端 chunk_size：{begin}"
    );
    assert_eq!(begin["declared_size"], json!(4), "{begin}");

    // cancel 走真实服务端：回执是 UploadSession，状态 canceled，且不许再有本地假字段。
    let reply = call(
        &handle,
        "media.upload.cancel",
        json!({ "upload_id": upload_id.clone() }),
    );
    let data = ok_data(&reply, "取消上传");
    assert_eq!(data["upload_id"], json!(upload_id), "{reply}");
    assert_eq!(data["status"], json!("canceled"), "{reply}");
    assert!(
        data.get("local_only").is_none()
            && data.get("server_notified").is_none()
            && data.get("local_bookkeeping_dropped").is_none(),
        "真实转发后不该再有本地记账假回执字段：{reply}"
    );

    // 取消在服务端生效：complete 撞 410（会话已关闭）→ 桥映射 CONFLICT，不许成功出 media_id。
    let after_cancel = call(
        &handle,
        "media.upload.complete",
        json!({ "upload_id": upload_id.clone() }),
    );
    let err = error(&after_cancel, "取消之后再 complete", "CONFLICT");
    assert!(
        err["message"].as_str().unwrap_or_default().contains("410"),
        "应钉住服务端 410 Gone 映射：{after_cancel}"
    );
    assert!(
        !after_cancel.to_string().contains("media_id"),
        "取消后 complete 不许伪造 media_id：{after_cancel}"
    );

    // 重复取消：服务端对已 canceled 会话幂等返回 200（不是"又取消一次"的错误）。
    let repeat = call(
        &handle,
        "media.upload.cancel",
        json!({ "upload_id": upload_id }),
    );
    let repeat_data = ok_data(&repeat, "重复取消同一条上传");
    assert_eq!(repeat_data["status"], json!("canceled"), "{repeat}");

    std::env::remove_var("WXLIKE_DATA_DIR");
}

/// 与上一条例子同一形状的 `WXLIKE_DATA_DIR` 目录（见文件头 SERIAL 的说明）。
fn fresh_data_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-293-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
