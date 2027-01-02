//! G02-09 live evidence（handover 第 2 条）：adminx 的 `platform_token` 打真平台。
//!
//! 两条鉴权路径的关系，这条用例把它钉住：
//!
//! * 公网平台 `/api/admin/identity/*` 已退役（R1 返工），任何令牌都必须是 404，
//!   治理处置只走嵌入式 admin 的进程内 `AdminOpsDesk` 直调；
//! * adminx `Config::platform_token` 直接传给进程内治理域门面二次鉴权，
//!   值是 identity 域签发的 **Admin audience 会话令牌**——域内
//!   `session::authenticate(.., Audience::Admin)` 做服务端二次鉴权。
//!
//! 所以"platform_token 换 Admin 会话令牌"不是可选优化，而是这条治理链路的准入
//! 条件：静态 `admin_token` 在这里一律 401。下面的负向对照把它证出来。
//!
//! 平台用**文件库**（`tests/common::platform`），因为治理镜像端口的第二条连接
//! 只有文件库才有（`domain::governance`）；adminx 侧复用 `App::assemble`，
//! 它装的 `G14::with_direct` 与生产 `App::open_with_platform` 走同一个进程内门面。

#[path = "common/mod.rs"]
mod common;

use std::path::Path;
use std::sync::Arc;

use serde_json::json;
use wxlike_admin::auth::Role;
use wxlike_admin::{App, PlatformRead};
use wxlike_platform::{AdminOpsDesk, PlatformState};

/// 在平台库里写一条 **Admin audience** 会话行。
///
/// 生产由 `wxlike_identity::session::open(.., Audience::Admin, ..)` 写这行
/// （`crates/platform/tests/governance_admin.rs::admin_session` 即此路径）。
/// 这里不新增 dev-dependency（不动 Cargo.toml / Cargo.lock），改用平台自己
/// 导出的 `random_hex` / `token_digest` 按同一张 `sessions` 表形状写：token 存
/// 摘要、`audience='admin'`、`sid/device_id` 留空。`authenticate` 对空 sid /
/// 空设备显式跳过令牌侧车与设备校验，所以这行在鉴权上与真实 Admin 会话等效。
fn admin_session_token(db: &Path, user_id: &str) -> String {
    let access = wxlike_platform::random_hex(32);
    let digest = wxlike_platform::token_digest(&access);
    let sid = wxlike_platform::random_hex(16);
    let now = wxlike_core::types::now_ms() as i64;
    let conn = rusqlite::Connection::open(db).expect("打开平台库 sidecar 连接");
    conn.execute_batch("PRAGMA busy_timeout = 5000;").unwrap();
    // H-34：有效的访问会话必须同时有 identity_session_meta 侧车行；只写
    // `sessions` 的老 fixture 会被 fail-closed 挡成 401。serial/auth_level
    // 也要对得上：管理面要求 Root，serial 跟当前令牌序列一致。
    let serial: i64 = conn
        .query_row(
            "SELECT COALESCE((SELECT serial FROM identity_token_serial WHERE id = 1), 0)",
            [],
            |row| row.get(0),
        )
        .expect("读取当前令牌序列");
    conn.execute(
        "INSERT INTO sessions(token, user_id, created_at, expires_at, sid, device_id, \
         device_name, ip, last_seen, audience) \
         VALUES(?1, ?2, ?3, ?4, ?5, '', '', '', ?3, 'admin')",
        rusqlite::params![digest, user_id, now, now + 60_000, sid],
    )
    .expect("写入 Admin audience 会话行");
    conn.execute(
        "INSERT INTO identity_session_meta( \
             sid, user_id, auth_level, features, serial, issued_at, expires_at \
         ) VALUES(?1, ?2, 'root', 'VL', ?3, ?4, ?5)",
        rusqlite::params![sid, user_id, serial, now, now + 60_000],
    )
    .expect("写入 Admin 会话侧车行");
    access
}

/// 跑着真迁移 + 真 HTTP 的文件库平台。
struct Live {
    dir: common::TempDir,
    db: std::path::PathBuf,
    platform: PlatformState,
    base: String,
}

async fn live(tag: &str) -> Live {
    let dir = common::TempDir::create(tag);
    let db = dir.join("wxlike.db");
    let platform = common::platform(&db);
    let base = common::serve_platform(platform.clone()).await;
    Live {
        dir,
        db,
        platform,
        base,
    }
}

/// 注册一个用户并真登录一次，返回它的会话令牌（封禁的验收面就是这条会话被撤掉）。
async fn login(base: &str, name: &str) -> String {
    let (status, body) = common::post_platform(
        base,
        "/api/login",
        json!({"name": name, "password": "pw"}),
        None,
        None,
    )
    .await;
    assert_eq!(status, 200, "登录 {name}: {body}");
    body["token"].as_str().unwrap().to_string()
}

/// 建号 → 绑 TOTP → 激活 → 带码登录，返回（后台会话令牌, TOTP 密钥）。
/// 与 `tests/common::login_mfa` 同一流程，额外回传密钥供 step-up 用。
async fn mfa_session(app: &Arc<App>, name: &str, role: Role) -> (String, String) {
    app.accounts().add(name, common::PW, role).await.unwrap();
    let secret = app.accounts().totp_enroll(name).await.unwrap();
    // confirm/login/随后 step-up 三次消费分配 -1/0/+1 步（同窗口 skew 内）。
    let code = common::code_at_offset(&secret, -1);
    app.accounts().totp_confirm(name, &code).await.unwrap();
    let login_code = common::code_at_offset(&secret, 0);
    let (session, token) = app
        .accounts()
        .login(
            name,
            common::PW,
            Some(&login_code),
            app.config().session_ttl_ms,
            "",
        )
        .await
        .unwrap();
    assert!(session.mfa, "{name} 的会话必须 mfa=true");
    (token, secret)
}

/// 平台侧：公网 `/api/admin/identity/users/{id}/suspend` 已退役（带有效 Admin
/// 会话令牌或静态令牌都 404），Admin audience 会话令牌仍可经进程内直调撤销会话。
#[tokio::test]
async fn admin_session_token_authorizes_live_platform_suspend() {
    let env = live("g02-09-platform").await;
    let victim = env.platform.register("live-victim", "pw").await.unwrap();
    let operator = env.platform.register("live-operator", "pw").await.unwrap();
    let victim_token = login(&env.base, "live-victim").await;

    let admin_token = admin_session_token(&env.db, &operator);
    let path = format!("/api/admin/identity/users/{victim}/suspend");

    // 公网路由已退役：即使带有效 Admin 会话令牌也必须是 404，且不得产生副作用。
    let (status, body) = common::http_platform(
        "POST",
        &env.base,
        &path,
        Some(json!({"reason": "spam", "actor": "ops", "trace": "live-1"})),
        None,
        None,
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, 404, "公网治理路由应已退役: {body}");

    // 负向对照：静态 admin_token 同样打不通公网路径。
    let (status, body) = common::http_platform(
        "POST",
        &env.base,
        &path,
        Some(json!({"reason": "spam", "actor": "ops"})),
        None,
        None,
        Some(common::PLATFORM_TOKEN),
    )
    .await;
    assert_eq!(status, 404, "静态令牌也不该打通已退役路由: {body}");

    // 正向：进程内 AdminOpsDesk 直调用 Admin 会话令牌鉴权并撤销会话。
    let receipt = env
        .platform
        .admin_suspend_direct(&admin_token, &victim, "spam", None, "ops", "live-1")
        .await
        .expect("Admin 会话令牌应打通进程内治理域");
    assert_eq!(receipt["after"]["state"], "suspended", "{receipt}");
    let revoked = receipt["sessions_revoked"].as_u64().unwrap();
    assert!(revoked >= 1, "封禁应撤销至少一个会话: {receipt}");
    assert!(
        receipt["reference"].as_str().unwrap().starts_with("gov:"),
        "{receipt}"
    );

    // 旧会话立即失效（域内删 sessions；平台 token 查找走同一张表）。
    let (status, body) = common::http_platform(
        "GET",
        &env.base,
        "/api/me",
        None,
        Some(&victim_token),
        None,
        None,
    )
    .await;
    assert_eq!(status, 401, "封禁后旧令牌应失效: {body}");

    // 负向对照：静态令牌直调治理域仍被拒成 401。
    let err = env
        .platform
        .admin_suspend_direct(
            common::PLATFORM_TOKEN,
            &victim,
            "spam",
            None,
            "ops",
            "live-1",
        )
        .await
        .unwrap_err();
    assert_eq!(err.status.as_u16(), 401, "静态令牌不该打通治理面: {err}");
}

/// adminx 侧：`Config::platform_token` = Admin 会话令牌时，进程内直调 G14 HTTP 面
/// 能把处置落到真平台；静态令牌则被平台域拒成 401/403。
#[tokio::test]
async fn adminx_platform_token_drives_suspend_in_process() {
    let env = live("g02-09-adminx").await;
    let victim = env.platform.register("live-victim-2", "pw").await.unwrap();
    let operator = env
        .platform
        .register("live-operator-2", "pw")
        .await
        .unwrap();
    login(&env.base, "live-victim-2").await;

    let admin_token = admin_session_token(&env.db, &operator);

    // 装配一个"平台进程活着"的 adminx，platform_token 换成 Admin 会话令牌
    // （生产由 WXLIKE_ADMIN_PLATFORM_TOKEN 配；默认值是静态后台令牌，打不通）。
    let accounts_db = env.dir.join("adminx.db");
    let mut cfg = common::cfg(env.db.clone(), accounts_db.clone(), env.base.clone());
    cfg.platform_token = admin_token.clone();
    let read = PlatformRead::open(&env.db).expect("平台在线时应能严格只读打开");
    let accounts = wxlike_admin::AccountStore::open(&accounts_db)
        .await
        .unwrap();
    let app = App::assemble_with_platform(
        read,
        accounts,
        cfg,
        env.platform.clone(),
        std::sync::Arc::new(wxlike_commerce::Commerce::sandbox_in_memory().unwrap()),
    )
    .await
    .unwrap();

    // (a) 平台进程内公开治理门面：Admin 会话令牌能封禁并撤销会话。
    let receipt = env
        .platform
        .admin_suspend_direct(&admin_token, &victim, "spam", None, "ops", "live-2")
        .await
        .expect("Admin 会话令牌应打通治理域");
    assert_eq!(receipt["after"]["state"], "suspended", "{receipt}");
    let revoked = receipt["sessions_revoked"].as_u64().unwrap();
    assert!(revoked >= 1, "adminx 直调应撤掉会话: {receipt}");

    // (b) 负向对照：静态令牌 → 平台域 401，adminx 如实报 Upstream。
    let err = env
        .platform
        .admin_suspend_direct(
            common::PLATFORM_TOKEN,
            &victim,
            "spam",
            None,
            "ops",
            "live-2",
        )
        .await
        .unwrap_err();
    assert_eq!(err.status.as_u16(), 401, "{err}");

    // (c) 完整 adminx HTTP 面：G14 两阶段处置（preview → confirm）也走同一个
    //     platform_token，证明不是只有裸直调能通。
    let victim3 = env.platform.register("live-victim-3", "pw").await.unwrap();
    login(&env.base, "live-victim-3").await;
    let router = app.router();
    let (session, secret) = mfa_session(&app, "ops", Role::Moderator).await;
    // confirm(S-1) + login(S) 已消费；step-up 用 S+1（#669 #3 原子消费）。
    let code = common::code_at_offset(&secret, 1);
    let (status, step) = common::call(
        &router,
        common::req(
            "POST",
            "/api/g14/session/stepup",
            Some(json!({"code": code})),
            Some(&session),
        ),
    )
    .await;
    assert_eq!(status, 200, "step-up: {step}");

    let target = format!("/api/g14/identity/users/{victim3}/suspend");
    let (status, preview) = common::call(
        &router,
        common::req(
            "POST",
            &target,
            Some(json!({"reason": "live evidence"})),
            Some(&session),
        ),
    )
    .await;
    assert_eq!(status, 200, "preview: {preview}");
    let confirm = preview["result"]["confirmation"]["token"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, done) = common::call(
        &router,
        common::req(
            "POST",
            &target,
            Some(json!({"reason": "live evidence", "confirm": confirm})),
            Some(&session),
        ),
    )
    .await;
    assert_eq!(status, 200, "suspend: {done}");
    let revoked = done["result"]["sessions_revoked"].as_u64().unwrap();
    assert!(revoked >= 1, "adminx 面直调应撤掉会话: {done}");
}
