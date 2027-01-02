//! #683：Admin 单部署合并的安全回归。
//!
//! 钉住四条硬边界：
//! 1. admin 只允许独立**回环**监听，`0.0.0.0`/`[::]` 直接拒绝；
//! 2. admin 的 `/health` 在独立内部端口可达，且不并入公网 `build_app` router；
//! 3. admin 写/会话面消费 #680 `AdminSession`（本地 admin 会话可过；`wxu_` 用户令牌与
//!    伪造 token 永远过不了门）；
//! 4. 运维静态令牌仍只能读（`/api/me` 403），不会因为接入共享提取器被放宽。

use std::path::{Path, PathBuf};
use std::time::Duration;

use wxlike_admin::{AccountStore, Config, Role};
use wxlike_server::admin_mount::{start_with_config, validate_loopback};
use wxlike_server::{start_stack, StackOptions};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-admin-embed-{}-{}-{}",
        std::process::id(),
        name,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn cfg_for(dir: &Path, accounts_db: &Path, bind: &str) -> Config {
    Config {
        platform_db: dir.join("wxlike.db"),
        accounts_db: accounts_db.to_path_buf(),
        token: "embed-admin-readonly-token-0123456789".into(),
        platform_token: "embed-platform-token-0123456789".into(),
        bind: bind.into(),
        report_sla_ms: 60_000,
        session_ttl_ms: 60_000,
        shutdown_grace: Duration::from_secs(1),
        trust_proxy: false,
        audience: "admin".into(),
        registration_id: None,
        platform_admin_user_id: None,
    }
}

fn status_of(res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> u16 {
    match res {
        Ok(r) => r.status().as_u16(),
        Err(ureq::Error::StatusCode(code)) => code,
        Err(other) => panic!("unexpected transport error: {other}"),
    }
}

/// PG 测试 DSN（`WXLIKE_TEST_PG_URL`）。full-stack 启动已 PG-only：缺 DSN 时由
/// ubuntu-only PG 作业真实执行，其余 runner 显式 early-return 跳过（不 panic、不静默删覆盖）。
fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

#[tokio::test]
async fn non_loopback_admin_bind_is_rejected() {
    for bad in ["0.0.0.0:8090", "[::]:8090", "192.168.1.10:8090"] {
        let addr: std::net::SocketAddr = bad.parse().unwrap();
        let err = validate_loopback(addr).expect_err("非回环 admin 监听必须拒绝");
        assert!(err.to_string().contains("回环"), "{err}");
    }
    for ok in ["127.0.0.1:8090", "[::1]:8090"] {
        let addr: std::net::SocketAddr = ok.parse().unwrap();
        validate_loopback(addr).expect("回环 admin 监听应允许");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn embedded_admin_uses_admin_audience_and_never_relaxes_write_gate() {
    let dir = temp_dir("audience");
    let platform = wxlike_platform::Platform::open(Some(dir.join("wxlike.db").to_str().unwrap()))
        .unwrap()
        .shared();
    let accounts_db = dir.join("adminx.db");
    // 在 admin 打开库之前先建好账号并拿一枚真实本地会话 token（不经 /api/login，
    // 避免本测试依赖平台 admin 归属用户配置）。
    let accounts = AccountStore::open(&accounts_db).await.unwrap();
    accounts
        .add("embed-ops", "correct-horse-battery", Role::Superadmin)
        .await
        .unwrap();
    let (_, session_token) = accounts
        .login(
            "embed-ops",
            "correct-horse-battery",
            None,
            60_000,
            "127.0.0.1",
        )
        .await
        .unwrap();

    let cfg = cfg_for(&dir, &accounts_db, "127.0.0.1:0");
    let embedded = start_with_config(
        cfg.clone(),
        platform.clone(),
        std::sync::Arc::new(wxlike_commerce::Commerce::sandbox_in_memory().unwrap()),
    )
    .await
    .expect("嵌入式 admin 应能在回环 :0 启动");
    assert!(embedded.addr.ip().is_loopback(), "实际监听必须回环");
    let base = format!("http://{}", embedded.addr);

    assert_eq!(status_of(ureq::get(&format!("{base}/health")).call()), 200);
    // 用户侧前缀 token 永远不是 admin 会话。
    assert_eq!(
        status_of(
            ureq::get(&format!("{base}/api/me"))
                .header("Authorization", "Bearer wxu_forged-user-token")
                .call()
        ),
        401
    );
    // 运维静态令牌：可读面凭据，但 /api/me 需要可追责的登录会话 → 仍 403。
    assert_eq!(
        status_of(
            ureq::get(&format!("{base}/api/me"))
                .header("Authorization", &format!("Bearer {}", cfg.token))
                .call()
        ),
        403
    );
    // 真实 admin 会话经 `wxlike_api::AdminSession` 提取器 + 本地 MFA/会话闸门 → 200。
    let ok = ureq::get(&format!("{base}/api/me"))
        .header("Authorization", &format!("Bearer {session_token}"))
        .call();
    assert_eq!(
        status_of(ok),
        200,
        "AdminSession 提取器应接受 Audience::Admin 会话"
    );
    embedded.shutdown(Duration::from_secs(2)).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn embedded_admin_listener_is_separate_from_public_router_and_loopback_only() {
    let dir = temp_dir("stack");
    let accounts_db = dir.join("adminx.db");
    let cfg = cfg_for(&dir, &accounts_db, "127.0.0.1:0");

    // 非回环配置在真正启动前就失败（不能悄悄绑公网，也不能静默降级为没启 admin）。
    let bad = cfg_for(&dir, &accounts_db, "0.0.0.0:0");
    let err = start_with_config(
        bad,
        {
            let db = dir.join("wxlike.db");
            let _ = wxlike_platform::Platform::open(Some(db.to_str().unwrap())).unwrap();
            wxlike_platform::Platform::open(Some(db.to_str().unwrap()))
                .unwrap()
                .shared()
        },
        std::sync::Arc::new(wxlike_commerce::Commerce::sandbox_in_memory().unwrap()),
    )
    .await
    .expect_err("0.0.0.0 绑定必须拒绝");
    assert!(err.to_string().contains("回环"), "{err}");

    // 下面 full-stack 启动需要 PostgreSQL 连接池；无 DSN 的 runner 显式跳过，
    // 由 ubuntu-only PG 作业真实执行（断言不删除、不降级）。
    if pg_url().is_none() {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 admin full-stack 隔离测试（PG 作业执行）");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }

    let opts = StackOptions {
        db_path: Some(dir.join("wxlike.db").to_string_lossy().to_string()),
        admin: Some(cfg),
        ..StackOptions::test_in_memory()
    };
    let stack = start_stack(opts).await.expect("栈应启动");
    let admin_addr = stack.admin_addr.expect("已配置 admin，应返回独立监听地址");
    assert!(admin_addr.ip().is_loopback(), "admin 地址必须回环");
    assert_ne!(
        (admin_addr.ip(), admin_addr.port()),
        (stack.http_addr.ip(), stack.http_addr.port()),
        "admin 必须是独立端口，不能复用公网 HTTP 端口"
    );

    // 独立 admin 端口：健康探针可达。
    assert_eq!(
        status_of(ureq::get(&format!("http://{admin_addr}/health")).call()),
        200
    );
    // 公网 router：admin 专属路径不存在（404 JSON），且没有 admin 控制台页面/重定向。
    let public = format!("http://{}", stack.http_addr);
    assert_eq!(
        status_of(ureq::get(&format!("{public}/api/stats")).call()),
        404,
        "admin /api/stats 不得并入公网 router"
    );
    // 公网 `/api/me` 是用户面既有路由：无用户会话必须 401，而不是 admin 处理器的
    // 成功响应；admin 专属的 `/api/oplog` 在公网 router 里则必须是 404。
    assert_eq!(
        status_of(ureq::get(&format!("{public}/api/me")).call()),
        401,
        "公网 /api/me 仍是用户面鉴权路由，不得放行 admin 会话"
    );
    assert_eq!(
        status_of(ureq::get(&format!("{public}/api/oplog")).call()),
        404,
        "admin /api/oplog 不得并入公网 router"
    );
    let root = ureq::get(&format!("{public}/")).call();
    let status = status_of(root);
    assert_ne!(status, 503, "公网 / 不应由 admin 控制器接管");
    stack.shutdown(Duration::from_secs(2)).await;
    let _ = std::fs::remove_dir_all(&dir);
}
