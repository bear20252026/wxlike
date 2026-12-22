//! adminx 集成测试的共享脚手架。
//!
//! 每个 `tests/*.rs` 各编译一份本模块、用其中不同的子集，所以"没用到"是
//! 预期而不是 dead code（与 `crates/platform/tests/common` 同一做法）。
//!
//! 没有 mock：平台库是真的（跑平台自己的迁移）、HTTP 是真的（`tower::oneshot`
//! 驱 adminx 的路由；转发面驱真 socket），留痕是真的落库。合同 §0.3 禁止
//! 以 mock 交差，而后台最容易出问题的恰恰是"看起来通了、其实没到平台"。

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_admin::rbac::Role;
use wxlike_admin::{App, Config, PlatformRead};
use wxlike_platform::{
    AuditTrail, GovernanceGate, Platform, PlatformOptions, PlatformState, ReportDesk,
};
// #684 3B-2f：admin 测试经 dev-dep 复用 server 关系挂载；建群走公开服务桥接 trait。
use wxlike_server::relations_mount::RelationsServiceApi;

static SEQ: AtomicU64 = AtomicU64::new(0);

pub const ADMIN_TOKEN: &str = "read-token-0123456789abcdef";
pub const PLATFORM_TOKEN: &str = "platform-admin-token-xyz";
pub const PW: &str = "a-sufficiently-long-pass";

pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    pub fn create(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("wxlike-admin-it-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// 一个跑着真实迁移的平台库。`None` 路径 = 平台用内存库（只服务 HTTP 面）。
pub fn platform(path: &Path) -> PlatformState {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        admin_token: Some(PLATFORM_TOKEN.to_string()),
        ..Default::default()
    };
    Platform::open_with(Some(path.to_str().unwrap()), opts)
        .unwrap()
        .shared()
}

pub struct Seed {
    pub alice: String,
    pub bob: String,
    pub group: String,
    pub report_id: String,
    pub held_id: String,
}

/// 造一组运营真的会看的数据：用户、群、命令审计、待办工单、挂起内容、钱包。
pub fn seed(p: &PlatformState) -> Seed {
    let alice = p.register("alice", "pw").unwrap();
    let bob = p.register("bob", "pw").unwrap();
    let carol = p.register("carol", "pw").unwrap();
    let dave = p.register("dave", "pw").unwrap();
    // #684 3B-2f：建群编排迁到 server relations_mount；admin 测试经 dev-dep
    // 复用真实 RelationsService（dev 边不参与 dep_graph 生产分层守卫），保留建群
    // 副作用（成员信箱快照 / 审计 / owner_kind），不另写 SQL 占位。
    let group = wxlike_server::relations_mount::RelationsService::new(p.clone())
        .create_group(&alice, "研发大群", &[bob.clone(), carol])
        .unwrap();
    // 命令审计的形状（`audit_mw.rs`）：action = "cmd.<id>"
    p.audit(
        &alice,
        "cmd.group.create",
        "/api/groups",
        "status=200 method=POST",
    );
    p.audit(
        &bob,
        "cmd.msg.send",
        "/api/conv/g-1/send",
        "status=200 method=POST",
    );
    p.audit(
        &bob,
        "cmd.msg.send",
        "/api/conv/g-1/send",
        "status=200 method=POST",
    );
    p.audit(&alice, "user.login", &alice, "ok");
    // #684：旧 platform 钱包 fund/transfer 已删除，资金归 commerce/ledger；
    // 本夹具只构造举报/审核/审计数据，不再播种旧钱包余额。
    // 举报人用 dave：不自举报，形状更接近真实工单
    let ticket = p
        .create_report(&dave, "user", &bob, wxlike_report::Reason::Spam, "广告轰炸")
        .unwrap();
    // 先审后发：这条会进 moderation_queue（平台的默认模式就是 PreReview）
    let verdict = p
        .moderate_for_send(&bob, &format!("d-{alice}~{bob}"), "加我微信领红包")
        .unwrap();
    let held_id = verdict
        .queued_id
        .clone()
        .expect("软违规必须先审后发，进挂起队列");
    Seed {
        alice,
        bob,
        group,
        report_id: ticket.id,
        held_id,
    }
}

pub fn cfg(platform_db: PathBuf, accounts_db: PathBuf, platform_url: String) -> Config {
    Config {
        platform_db,
        accounts_db,
        token: ADMIN_TOKEN.to_string(),
        platform_token: PLATFORM_TOKEN.to_string(),
        platform_url,
        bind: "127.0.0.1:0".to_string(),
        report_sla_ms: 60_000,
        session_ttl_ms: 60_000,
        shutdown_grace: std::time::Duration::from_secs(1),
        trust_proxy: false,
        // 既有集成测试默认不挂 SPA：`/` 走 D1 旧内联页，d1_read_only 的断言保持有效。
        // 静态托管专项用例（g14_web_static.rs）会在 cfg 上覆盖成临时 dist 目录。
        web_dir: None,
        audience: "admin".to_string(),
        registration_id: None,
        platform_admin_user_id: None,
    }
}

/// 只用**只读面**的装配（不需要平台进程）。
pub fn readonly_app(platform_db: PathBuf, accounts_db: PathBuf) -> std::sync::Arc<App> {
    let read = PlatformRead::open(&platform_db).expect("只读打开平台库");
    let accounts = wxlike_admin::AccountStore::open(&accounts_db).unwrap();
    App::assemble(
        read,
        accounts,
        cfg(platform_db, accounts_db, "http://127.0.0.1:1".into()),
    )
    .unwrap()
}

/// 起一个真的平台 HTTP 服务，返回 base URL。
///
/// #684 3B-2f：关系域路由（/api/groups*、/api/friends*、blocks 等）已迁到
/// server `relations_mount`；这里把真实挂载 merge 进平台路由，admin 审计/只读
/// 用例打到的就是线上同一套关系 HTTP 面。
pub async fn serve_platform(p: PlatformState) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (relations, _relations_service) = wxlike_server::relations_mount::assemble(&p);
    let app = Platform::router(p.clone()).merge(relations);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    // 等监听真正可用（第一次 connect 成功即可，别用固定 sleep）
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    format!("http://{addr}")
}

pub fn req(method: &str, path: &str, body: Option<Value>, token: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    b.body(match body {
        Some(v) => Body::from(v.to_string()),
        None => Body::empty(),
    })
    .unwrap()
}

pub async fn call(app: &Router, r: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, body)
}

/// 建一个管理员并登录，返回会话令牌。`mfa=false` 时账号不绑 TOTP，
/// 令牌自然没有写权限。
pub fn login(app: &App, name: &str, role: Role) -> String {
    app.accounts().add(name, PW, role).unwrap();
    let (session, token) = app
        .accounts()
        .login(name, PW, None, app.config().session_ttl_ms, "")
        .unwrap();
    assert_eq!(session.role, role);
    token
}

/// 当前动态码。参数必须与平台 `totp_verify` 逐字一致（SHA1 / 6 位 / skew 1 / 30s），
/// 否则"验码通过"是假通过。
pub fn current_totp_code(secret_b32: &str) -> String {
    let totp = totp_rs::TOTP::new(
        totp_rs::Algorithm::SHA1,
        6,
        1,
        30,
        totp_rs::Secret::Encoded(secret_b32.to_string())
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    totp.generate_current().unwrap()
}

/// 相对当前 30 秒步偏移 `offset` 的动态码（0=当前步，1=下一步，…）。
/// 用于在 confirm → login → step-up 之间分配严格递增的步码（#669 #3 登录
/// 也开始原子消费 `totp_last_step`，同码跨阶段复用会被重放防护拒绝）。
pub fn code_at_offset(secret_b32: &str, offset: i64) -> String {
    let totp = totp_rs::TOTP::new(
        totp_rs::Algorithm::SHA1,
        6,
        1,
        30,
        totp_rs::Secret::Encoded(secret_b32.to_string())
            .to_bytes()
            .unwrap(),
    )
    .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let step = (now / 30) as i64 + offset;
    totp.generate(step.saturating_mul(30) as u64)
}

/// 下一 30 秒步的动态码：用于同一会话里已被 confirm/login 消费过当前步后的
/// step-up（#654 HIGH 7 防同码重放）。
pub fn next_totp_code(secret_b32: &str) -> String {
    code_at_offset(secret_b32, 1)
}

/// 建号 → 绑 TOTP → 激活 → 带码登录，返回**有写权限**的会话令牌。
/// 走完真实流程，不是给测试开后门。
pub fn login_mfa(app: &App, name: &str, role: Role) -> String {
    app.accounts().add(name, PW, role).unwrap();
    let secret = app.accounts().totp_enroll(name).unwrap();
    let code = current_totp_code(&secret);
    app.accounts().totp_confirm(name, &code).unwrap();
    // confirm 已消费当前步 S；登录必须用下一歩码 S+1（#669 #3 登录防重放）。
    let login_code = code_at_offset(&secret, 1);
    let (session, token) = app
        .accounts()
        .login(name, PW, Some(&login_code), app.config().session_ttl_ms, "")
        .unwrap();
    assert!(session.mfa, "带对了码，会话必须是 mfa=true");
    assert_eq!(session.role, role);
    token
}

/// 装配一个"平台进程活着"的 adminx：返回临时目录、平台状态、adminx、平台 base。
pub async fn live(tag: &str) -> (TempDir, PlatformState, Arc<App>, String) {
    let dir = TempDir::create(tag);
    let db = dir.join("wxlike.db");
    let p = platform(&db);
    seed(&p);
    let base = serve_platform(p.clone()).await;
    let read = PlatformRead::open(&db).expect("平台在线时应能严格只读打开");
    assert_eq!(read.open_mode(), "read_only");
    let accounts = wxlike_admin::AccountStore::open(&dir.join("adminx.db")).unwrap();
    let app = wxlike_admin::App::assemble(
        read,
        accounts,
        cfg(db.clone(), dir.join("adminx.db"), base.clone()),
    )
    .unwrap();
    (dir, p, app, base)
}

pub fn json_body(fields: Value) -> Value {
    json!(fields)
}

/// 目录里取一条（测试用它按目录声明造请求体，而不是硬编码字段）。
pub fn rbac_get(id: &str) -> &'static wxlike_admin::rbac::Op {
    wxlike_admin::rbac::get(id).unwrap_or_else(|| panic!("目录里没有 {id}"))
}

/// 在**当前 tokio 运行时**里做一次阻塞的 HTTP（平台端点）。
/// 用 `spawn_blocking` 而不是直接调 ureq：`#[tokio::test]` 默认是单线程运行时，
/// 测试任务一阻塞，平台服务就没人应答 —— 表现为一条永远跑不完的用例（假死，不是假绿）。
/// 返回 `(状态码, JSON 正文)`；非 2xx 也读正文，平台的结论就写在那里。
pub async fn http_platform(
    method: &str,
    base: &str,
    path: &str,
    body: Option<Value>,
    bearer_token: Option<&str>,
    command: Option<&str>,
    admin_token: Option<&str>,
) -> (u16, Value) {
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let method = method.to_string();
    let bearer_token = bearer_token.map(|s| s.to_string());
    let command = command.map(|s| s.to_string());
    let admin_token = admin_token.map(|s| s.to_string());
    tokio::task::spawn_blocking(move || {
        // ureq 3：typestate 把"带 body"与"不带 body"分成两个类型，所以按方法
        // 分别构造；4xx/5xx 不再是错误，状态码直接从响应上取。
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(15)))
            .http_status_as_error(false)
            .build()
            .into();
        // 公共头：GET 也要带（管理面的读接口同样要鉴权）。
        //
        // 必须是**泛型函数**而不是闭包：闭包的参数类型会被第一个调用点定死
        // （推断成 WithoutBody），POST 那条就过不去了。
        fn with_headers<B>(
            req: ureq::RequestBuilder<B>,
            bearer_token: &Option<String>,
            command: &Option<String>,
            admin_token: &Option<String>,
        ) -> ureq::RequestBuilder<B> {
            let req = match bearer_token {
                Some(t) => req.header("authorization", format!("Bearer {t}")),
                None => req,
            };
            let req = match command {
                Some(c) => req.header("x-wxlike-command", c),
                None => req,
            };
            match admin_token {
                Some(a) => req.header("x-admin-token", a),
                None => req,
            }
        }
        let sent = match (method.as_str(), body) {
            ("GET", _) => {
                with_headers(agent.get(&url), &bearer_token, &command, &admin_token).call()
            }
            ("DELETE", _) => {
                with_headers(agent.delete(&url), &bearer_token, &command, &admin_token).call()
            }
            ("POST", Some(v)) => {
                with_headers(agent.post(&url), &bearer_token, &command, &admin_token).send_json(v)
            }
            ("POST", None) => {
                with_headers(agent.post(&url), &bearer_token, &command, &admin_token).send_empty()
            }
            ("PUT", Some(v)) => {
                with_headers(agent.put(&url), &bearer_token, &command, &admin_token).send_json(v)
            }
            ("PUT", None) => {
                with_headers(agent.put(&url), &bearer_token, &command, &admin_token).send_empty()
            }
            (other, _) => panic!("测试脚手架不支持 {other}"),
        };
        match sent {
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                (
                    status,
                    resp.body_mut().read_json::<Value>().unwrap_or(Value::Null),
                )
            }
            Err(err) => (0, json!({"error": err.to_string()})),
        }
    })
    .await
    .expect("阻塞任务不该 panic")
}

pub async fn post_platform(
    base: &str,
    path: &str,
    body: Value,
    bearer_token: Option<&str>,
    command: Option<&str>,
) -> (u16, Value) {
    http_platform("POST", base, path, Some(body), bearer_token, command, None).await
}

pub async fn ask_platform(base: &str, path: &str, token: &str) -> Value {
    http_platform("GET", base, path, None, None, None, Some(token))
        .await
        .1
}
