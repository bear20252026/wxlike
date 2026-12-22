//! wxlike server: platform HTTP API (axum) + MQ-routed QUIC hub.
//!
//! Everything real lives in [`wxlike_server::start_stack`]; this binary is the
//! **service shell**: 解析配置、按平台惯例定路径、前台运行、接信号、优雅退出。
//! 业务逻辑一行都不在这里，也不为任何操作系统做特殊适配。
//!
//! 为什么前台运行：launchd 与 systemd 都要求进程在前台，由它们监控生命周期。
//! 自己 fork 到后台反而会让 supervisor 以为服务已退出（反复拉起或直接放弃）。
//! 同理不需要 PID 文件——supervisor 自己知道 PID。
//!
//! 配置（全部走环境变量，容器/systemd/launchd 三处给法一致）：
//!   WXLIKE_HUB_ID        hub 标识，默认 "hub-1"
//!   WXLIKE_MQ            "memory"（默认）| "redis"（需 --features redis）
//!   WXLIKE_REDIS_URL     默认 redis://127.0.0.1:6379
//!   WXLIKE_DB            SQLite 路径；默认 <平台数据目录>/wxlike/wxlike.db（":memory:" 允许）
//!   WXLIKE_MEDIA_DIR     媒体目录；默认 <平台数据目录>/wxlike/media
//!   WXLIKE_MEDIA_SECRET  对象下载短期链接的 HMAC 密钥（#295 media 域）。
//!                        **必填**：没配 = 拒绝启动，除非显式 WXLIKE_DEV_INSECURE=1。
//!                        多实例部署必须是同一个值，否则 A 实例签的链接在 B 实例验不过。
//!   WXLIKE_HTTP          HTTP 绑定，默认 0.0.0.0:8099
//!   WXLIKE_QUIC          QUIC 绑定，默认 0.0.0.0:9443
//!   WXLIKE_ADMIN_HTTP    #683 嵌入式 admin 独立**回环**监听，默认 127.0.0.1:8090；
//!                        非回环地址拒绝启动；本地开发可显式设 `off` 关闭管理面
//!   WXLIKE_SHUTDOWN_GRACE 排空在飞请求的上限秒数，默认 10
//!
//! 数据目录按平台惯例（`dirs` crate）：
//!   macOS   ~/Library/Application Support/wxlike
//!   Linux   ~/.local/share/wxlike
//!   Windows %APPDATA%\wxlike
//!
//! 自检：`wxlike-server --check` 打印解析后的全部配置后退出，不绑定端口。

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

/// 解析后的运行配置。`--check` 打印的就是它。
struct Config {
    hub_id: String,
    mq_mode: String,
    db_env: String,
    db_path: Option<String>,
    media_dir: PathBuf,
    http: String,
    quic: String,
    /// #683：嵌入式 admin 独立回环监听地址（`"off"` = 本进程不启用管理面）。
    admin_http: String,
    grace: Duration,
}

/// 平台数据目录下的 wxlike 目录。
fn data_dir() -> PathBuf {
    dirs::data_dir()
        .map(|d| d.join("wxlike"))
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// 默认对象根解析（#683 收口）：与 `media_mount::object_root` 同口径。
///
/// `db_path = Some("/data/wxlike.db")` → `/data/media`；无父目录的相对库名 →
/// `data/media`；内存库（`None`）→ `<base>/media`。
fn default_media_dir(db_path: Option<&str>, base: &Path) -> PathBuf {
    match db_path {
        Some(path) => {
            let mut dir = PathBuf::from(path);
            dir.pop();
            if dir.as_os_str().is_empty() {
                PathBuf::from("data")
            } else {
                dir
            }
            .join("media")
        }
        None => base.join("media"),
    }
}

fn resolve() -> Config {
    let base = data_dir();
    let db_env = std::env::var("WXLIKE_DB")
        .unwrap_or_else(|_| base.join("wxlike.db").to_string_lossy().to_string());
    let db_path = if db_env == ":memory:" {
        None
    } else {
        Some(db_env.clone())
    };
    // WXLIKE_MEDIA_DIR 优先；否则与库文件同级 `media/`（内存库回退数据目录）。
    // 这里只用于启动自检展示与预建目录；真正的对象存储根由 media_mount 解析。
    let media_dir = std::env::var("WXLIKE_MEDIA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_media_dir(db_path.as_deref(), &base));
    let grace = std::env::var("WXLIKE_SHUTDOWN_GRACE")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(10));
    Config {
        hub_id: std::env::var("WXLIKE_HUB_ID").unwrap_or_else(|_| "hub-1".into()),
        mq_mode: std::env::var("WXLIKE_MQ").unwrap_or_else(|_| "memory".into()),
        db_env,
        db_path,
        media_dir,
        http: std::env::var("WXLIKE_HTTP").unwrap_or_else(|_| "0.0.0.0:8099".into()),
        quic: std::env::var("WXLIKE_QUIC").unwrap_or_else(|_| "0.0.0.0:9443".into()),
        admin_http: std::env::var("WXLIKE_ADMIN_HTTP")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| wxlike_admin::config::DEFAULT_BIND.into()),
        grace,
    }
}

/// 开发放行的唯一开关：`WXLIKE_DEV_INSECURE=1`。
/// B1 启动门控：显式 `WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1` 放行（仅 dev/测试）并告警；
/// 否则 `WXLIKE_DB=:memory:`（非持久 content 后端）在生产入口 fail-closed。
fn check_content_backend_policy(
    db_path_is_memory: bool,
    allow_nonpersistent: bool,
) -> anyhow::Result<bool> {
    if allow_nonpersistent {
        eprintln!(
            "[wxlike-server][WARN] WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1：content/favorites \
             使用非持久化内存 SQLite，仅限本地开发/测试，禁止用于生产部署。"
        );
    }
    if db_path_is_memory && !allow_nonpersistent {
        return Err(anyhow::anyhow!(
            "WXLIKE_DB=:memory: 为非持久化内存 content 库；生产启动拒绝。请配置持久化文件库，\
             或仅在本地开发/测试显式设置 WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1"
        ));
    }
    Ok(allow_nonpersistent)
}

fn dev_insecure() -> bool {
    matches!(std::env::var("WXLIKE_DEV_INSECURE").as_deref(), Ok("1"))
}

fn print_check(cfg: &Config) {
    println!("wxlike-server 配置自检（不绑定端口、不写库）");
    println!("  hub            {}", cfg.hub_id);
    println!("  MQ             {}", cfg.mq_mode);
    println!("  数据库         {}", cfg.db_env);
    println!("  媒体目录       {}", cfg.media_dir.display());
    println!("  HTTP 绑定      {}", cfg.http);
    println!("  QUIC 绑定      {}", cfg.quic);
    println!("  Admin 内部监听 {}", cfg.admin_http);
    println!("  关闭排空上限   {}s", cfg.grace.as_secs());
    println!(
        "  TURN           {}",
        std::env::var("WXLIKE_TURN_URL").unwrap_or_else(|_| "（未配置）".into())
    );
    println!(
        "  STUN           {}",
        std::env::var("WXLIKE_STUN_URL").unwrap_or_else(|_| "（默认公共 STUN）".into())
    );
    println!(
        "  SFU 广告地址   {}",
        std::env::var("WXLIKE_SFU_ADVERTISE").unwrap_or_else(|_| "（自动探测）".into())
    );
    println!(
        "  直播推流密钥   {}",
        secret_status("WXLIKE_LIVE_INGEST_SECRET")
    );
    println!("  媒体签名密钥   {}", secret_status("WXLIKE_MEDIA_SECRET"));
}

/// `--check` 的密钥行：只报"配了没有 + 长度"，绝不回显密钥本身。
fn secret_status(key: &str) -> String {
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => format!("已设置（{} 字符）", v.len()),
        _ => "⚠️ 未设置——启动会被拒绝（开发用 WXLIKE_DEV_INSECURE=1）".to_string(),
    }
}

/// 信号监听器：**尽早安装**，之后才去启动服务。
///
/// 为什么必须先装再启动：注册之前到达的 SIGTERM 走默认动作，进程直接被杀
/// （退出码 None），看起来像"优雅关闭没生效"。CI 的 Linux 任务就是这么红的——
/// 测试看到 "HTTP on" 那行才发信号，而那行是在 `start_stack` 之后、注册之前
/// 打印的，中间有个窗口。macOS 上侥幸没踩到，Linux 上必踩。
///
/// macOS/Linux 下 **SIGTERM 才是主角**：`launchctl bootout`、`systemctl stop`、
/// `docker stop` 发的都是它。只接 SIGINT（Ctrl-C）等于"用 supervisor 停服务
/// 时必然硬杀"。
#[cfg(unix)]
struct Signals {
    term: Option<tokio::signal::unix::Signal>,
    int: Option<tokio::signal::unix::Signal>,
}

#[cfg(not(unix))]
struct Signals;

#[cfg(unix)]
impl Signals {
    fn install() -> Self {
        use tokio::signal::unix::{signal, SignalKind};
        let term = signal(SignalKind::terminate()).ok();
        let int = signal(SignalKind::interrupt()).ok();
        if term.is_none() && int.is_none() {
            tracing::warn!("SIGTERM/SIGINT 都注册失败，只能靠 ctrl_c");
        }
        Self { term, int }
    }

    async fn wait(&mut self) {
        match (self.term.as_mut(), self.int.as_mut()) {
            (Some(term), Some(int)) => {
                tokio::select! {
                    _ = term.recv() => tracing::info!("收到 SIGTERM"),
                    _ = int.recv() => tracing::info!("收到 SIGINT"),
                }
            }
            (Some(term), None) => {
                term.recv().await;
                tracing::info!("收到 SIGTERM");
            }
            (None, Some(int)) => {
                int.recv().await;
                tracing::info!("收到 SIGINT");
            }
            (None, None) => {
                let _ = tokio::signal::ctrl_c().await;
                tracing::info!("收到 Ctrl-C");
            }
        }
    }
}

#[cfg(not(unix))]
impl Signals {
    fn install() -> Self {
        Self
    }

    async fn wait(&mut self) {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("收到 Ctrl-C");
    }
}

/// 嵌入式 admin 监听地址解析：`off` 关闭；其余必须是合法回环地址。
/// 非回环在启动任何监听之前就拒绝，避免管理面意外暴露到公网。
fn embedded_admin_addr(raw: &str) -> anyhow::Result<Option<std::net::SocketAddr>> {
    if matches!(raw, "off" | "disabled" | "0") {
        return Ok(None);
    }
    let addr: std::net::SocketAddr = raw
        .parse()
        .map_err(|err| anyhow::anyhow!("WXLIKE_ADMIN_HTTP={raw:?} 非法: {err}"))?;
    wxlike_server::admin_mount::validate_loopback(addr)?;
    Ok(Some(addr))
}

/// 嵌入式默认把 adminx.db 放在平台库同目录（容器里是 /data，而不是只读 HOME）；
/// 显式 WXLIKE_ADMIN_DB 优先，不被覆盖。
fn align_admin_db_to_parent(db: &str, admin: &mut wxlike_admin::Config) {
    if let Some(parent) = std::path::Path::new(db).parent() {
        if !parent.as_os_str().is_empty() {
            admin.accounts_db = parent.join("adminx.db");
        }
    }
}

fn align_embedded_admin_accounts_db(cfg: &Config, admin: &mut wxlike_admin::Config) {
    if std::env::var_os("WXLIKE_ADMIN_DB").is_some() {
        return;
    }
    if let Some(db) = cfg.db_path.as_deref() {
        align_admin_db_to_parent(db, admin);
    }
}

/// 构造嵌入式 admin 配置（`None` = 显式关闭）。抽成纯函数便于单测覆盖启动闸门。
fn embedded_admin_config(cfg: &Config) -> anyhow::Result<Option<wxlike_admin::Config>> {
    let Some(addr) = embedded_admin_addr(&cfg.admin_http)? else {
        eprintln!(
            "[wxlike-server][WARN] WXLIKE_ADMIN_HTTP={}：嵌入式管理面未启用（仅限本地开发/测试）",
            cfg.admin_http
        );
        return Ok(None);
    };
    let mut admin_cfg = wxlike_admin::Config::from_env()
        .map_err(|err| anyhow::anyhow!("嵌入式 admin 配置无效: {err}"))?;
    admin_cfg.bind = addr.to_string();
    align_embedded_admin_accounts_db(cfg, &mut admin_cfg);
    Ok(Some(admin_cfg))
}

async fn run(cfg: Config) -> anyhow::Result<()> {
    // 先装信号，再启动：注册前收到的 SIGTERM 会直接杀进程
    let mut signals = Signals::install();

    // #680 PR-B：密钥集中加载/校验收口到 wxlike-api::AppSecrets。
    // 生产严格 fail-closed（缺失/过短即 Err，错误只列变量名与原因、不回显值）；
    // 显式 WXLIKE_DEV_INSECURE=1 走开发放行分支，mount 层保留随机/内置开发兜底。
    let secrets = if dev_insecure() {
        wxlike_api::AppSecrets::from_env_dev_allow_missing()?
    } else {
        wxlike_api::AppSecrets::from_env()?
    };
    std::fs::create_dir_all(&cfg.media_dir)?;
    if let Some(path) = cfg.db_path.as_deref() {
        if let Some(dir) = std::path::Path::new(path).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
    }

    // #682 PR2.4 B1：content/favorites 原生 PG action 分发尚未接线（parity-matrix §9.3），
    // 内存 SQLite 非持久化。bin 入口对“无原生 PG content backend”的生产启动 fail-closed：
    // 仅显式 WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1（本地 dev/测试）放行；组合根另有
    // StackOptions 字段 / db_path=None 测试画像两道放行（集成测试链接非 test lib）。
    let allow_nonpersistent_content =
        std::env::var("WXLIKE_ALLOW_NONPERSISTENT_CONTENT").as_deref() == Ok("1");
    let allow_nonpersistent_content =
        check_content_backend_policy(cfg.db_path.is_none(), allow_nonpersistent_content)?;

    // #683：嵌入式 admin —— 独立回环内部监听（不进公网 router）。`off` 仅用于本地开发；
    // 默认 127.0.0.1:8090，非回环地址在解析阶段就拒绝启动。
    let admin = embedded_admin_config(&cfg)?;

    println!("[wxlike-server] hub '{}' mq={}", cfg.hub_id, cfg.mq_mode);
    let stack = wxlike_server::start_stack_with_secrets(
        wxlike_server::StackOptions {
            hub_id: cfg.hub_id.clone(),
            db_path: cfg.db_path.clone(),
            mq_mode: cfg.mq_mode.clone(),
            http_bind: cfg.http.parse()?,
            quic_bind: cfg.quic.parse()?,
            admin,
            allow_nonpersistent_content,
        },
        Some(std::sync::Arc::new(secrets)),
    )
    .await?;

    println!("[wxlike-server] QUIC hub on {}", stack.quic_addr);
    println!("[wxlike-server] platform db = {}", cfg.db_env);
    println!(
        "[wxlike-server] HTTP  on {}  (GET /health /endpoints /metrics, /api/*)",
        stack.http_addr
    );
    println!("[wxlike-server] 前台运行中，等待 SIGTERM/SIGINT");

    signals.wait().await;
    println!(
        "[wxlike-server] graceful shutdown 开始（排空上限 {}s）",
        cfg.grace.as_secs()
    );
    stack.shutdown(cfg.grace).await;
    println!("[wxlike-server] graceful shutdown 完成");
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let filter = std::env::var("WXLIKE_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_new(&filter).unwrap_or_else(|_| {
                eprintln!("[wxlike-server] bad log filter '{filter}', falling back to info");
                tracing_subscriber::EnvFilter::new("info")
            }),
        )
        .init();

    let cfg = resolve();
    if std::env::args().any(|a| a == "--check") {
        print_check(&cfg);
        return ExitCode::SUCCESS;
    }

    match run(cfg).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[wxlike-server] 启动失败: {err:#}");
            // 非零退出：launchd 的 KeepAlive.SuccessfulExit=false 与 systemd 的
            // Restart=always 都靠退出码区分"正常停止"与"崩了"。
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        align_admin_db_to_parent, check_content_backend_policy, default_media_dir,
        embedded_admin_addr, embedded_admin_config, print_check, resolve, Config,
    };

    /// 本模块测试会读写进程环境变量；同一测试二进制内串行化，避免相互污染。
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn memory_db_without_explicit_opt_in_is_rejected() {
        let err = check_content_backend_policy(true, false)
            .expect_err("生产入口不得无显式 opt-in 接受 :memory: 非持久 content 库");
        assert!(err
            .to_string()
            .contains("WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1"));
    }

    #[test]
    fn explicit_opt_in_or_persistent_db_is_allowed() {
        assert!(check_content_backend_policy(true, true).expect("显式 opt-in 放行"));
        assert!(!check_content_backend_policy(false, false).expect("持久化文件库放行"));
        assert!(check_content_backend_policy(false, true).expect("持久化+opt-in 放行"));
    }

    fn admin_cfg() -> wxlike_admin::Config {
        wxlike_admin::Config::from_env().expect("测试需已设置 admin env")
    }

    fn sample_config(admin_http: &str) -> Config {
        Config {
            hub_id: "hub-test".into(),
            mq_mode: "memory".into(),
            db_env: "/data/wxlike.db".into(),
            db_path: Some("/data/wxlike.db".into()),
            media_dir: std::path::PathBuf::from("/data/media"),
            http: "127.0.0.1:0".into(),
            quic: "127.0.0.1:0".into(),
            admin_http: admin_http.into(),
            grace: std::time::Duration::from_secs(1),
        }
    }

    #[test]
    fn admin_addr_off_disables_embedded_admin() {
        for raw in ["off", "disabled", "0"] {
            assert!(embedded_admin_addr(raw).expect("关闭不是错误").is_none());
        }
    }

    #[test]
    fn admin_addr_accepts_loopback_and_rejects_bad_or_public() {
        assert_eq!(
            embedded_admin_addr("127.0.0.1:8090")
                .expect("回环地址合法")
                .expect("应启用")
                .to_string(),
            "127.0.0.1:8090"
        );
        assert_eq!(
            embedded_admin_addr("[::1]:8090")
                .expect("IPv6 回环合法")
                .expect("应启用")
                .to_string(),
            "[::1]:8090"
        );
        assert!(embedded_admin_addr("not-an-addr").is_err());
        assert!(embedded_admin_addr("0.0.0.0:8090").is_err());
        assert!(embedded_admin_addr("[::]:8090").is_err());
    }

    #[test]
    fn align_admin_db_moves_to_platform_db_parent_unless_explicit() {
        let mut cfg = sample_config("127.0.0.1:8090");
        cfg.db_path = Some("/data/sub/wxlike.db".into());
        let gate = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("WXLIKE_ADMIN_TOKEN", "test-admin-token");
        std::env::set_var("WXLIKE_DB", "/data/wxlike.db");
        std::env::remove_var("WXLIKE_ADMIN_DB");
        let mut admin = admin_cfg();
        super::align_embedded_admin_accounts_db(&cfg, &mut admin);
        assert_eq!(
            admin.accounts_db,
            std::path::PathBuf::from("/data/sub/adminx.db")
        );

        // 显式 WXLIKE_ADMIN_DB 优先，不被默认搬迁覆盖。
        std::env::set_var("WXLIKE_ADMIN_DB", "/srv/adminx.db");
        let mut explicit = admin_cfg();
        super::align_embedded_admin_accounts_db(&cfg, &mut explicit);
        assert_eq!(
            explicit.accounts_db,
            std::path::PathBuf::from("/srv/adminx.db")
        );
        std::env::remove_var("WXLIKE_ADMIN_DB");

        // 无父目录 / 内存库：保持原值。
        let mut bare = admin_cfg();
        let before = bare.accounts_db.clone();
        align_admin_db_to_parent("wxlike.db", &mut bare);
        assert_eq!(bare.accounts_db, before);
        std::env::remove_var("WXLIKE_ADMIN_TOKEN");
        std::env::remove_var("WXLIKE_DB");
        drop(gate);
    }

    #[test]
    fn embedded_admin_config_none_on_off_and_error_on_bad_config() {
        let gate = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = sample_config("off");
        assert!(embedded_admin_config(&cfg).expect("off 合法").is_none());

        std::env::remove_var("WXLIKE_ADMIN_TOKEN");
        let cfg = sample_config("127.0.0.1:8090");
        let err = embedded_admin_config(&cfg).expect_err("无 token 必须启动失败");
        assert!(err.to_string().contains("嵌入式 admin 配置无效"));
        drop(gate);
    }

    #[test]
    fn embedded_admin_config_builds_loopback_config_from_env() {
        let gate = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("WXLIKE_ADMIN_TOKEN", "test-admin-token");
        std::env::set_var("WXLIKE_DB", "/data/wxlike.db");
        std::env::remove_var("WXLIKE_ADMIN_DB");
        std::env::remove_var("WXLIKE_ADMIN_HTTP");
        std::env::remove_var("WXLIKE_ADMIN_BIND");
        let cfg = sample_config("127.0.0.1:8090");
        let admin = embedded_admin_config(&cfg)
            .expect("合法回环配置应可装配")
            .expect("应启用 admin");
        assert_eq!(admin.bind, "127.0.0.1:8090");
        assert_eq!(
            admin.accounts_db,
            std::path::PathBuf::from("/data/adminx.db")
        );
        assert_eq!(
            admin.platform_db,
            std::path::PathBuf::from("/data/wxlike.db")
        );
        for var in ["WXLIKE_ADMIN_TOKEN", "WXLIKE_DB"] {
            std::env::remove_var(var);
        }
        drop(gate);
    }

    #[test]
    fn default_media_dir_follows_db_parent_and_falls_back_to_data_base() {
        let base = std::path::PathBuf::from("/var/lib/wxlike");
        assert_eq!(
            default_media_dir(Some("/data/sub/wxlike.db"), &base),
            std::path::PathBuf::from("/data/sub/media")
        );
        assert_eq!(
            default_media_dir(Some("wxlike.db"), &base),
            std::path::PathBuf::from("data/media")
        );
        assert_eq!(
            default_media_dir(None, &base),
            std::path::PathBuf::from("/var/lib/wxlike/media")
        );
    }

    #[test]
    fn resolve_media_dir_prefers_env_then_db_parent() {
        let gate = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("WXLIKE_MEDIA_DIR");
        std::env::set_var("WXLIKE_DB", "/data/wxlike.db");
        let cfg = resolve();
        assert_eq!(cfg.media_dir, std::path::PathBuf::from("/data/media"));

        std::env::set_var("WXLIKE_MEDIA_DIR", "/custom/media");
        let cfg = resolve();
        assert_eq!(cfg.media_dir, std::path::PathBuf::from("/custom/media"));

        std::env::remove_var("WXLIKE_MEDIA_DIR");
        std::env::set_var("WXLIKE_DB", ":memory:");
        let cfg = resolve();
        assert_eq!(cfg.media_dir, super::data_dir().join("media"));

        std::env::remove_var("WXLIKE_DB");
        std::env::remove_var("WXLIKE_MEDIA_DIR");
        drop(gate);
    }

    #[test]
    fn resolve_admin_http_env_trim_and_default() {
        let gate = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("WXLIKE_ADMIN_HTTP");
        let cfg = resolve();
        assert_eq!(cfg.admin_http, wxlike_admin::config::DEFAULT_BIND);
        std::env::set_var("WXLIKE_ADMIN_HTTP", "  127.0.0.1:18090  ");
        let cfg = resolve();
        assert_eq!(cfg.admin_http, "127.0.0.1:18090");
        std::env::set_var("WXLIKE_ADMIN_HTTP", "   ");
        let cfg = resolve();
        assert_eq!(cfg.admin_http, wxlike_admin::config::DEFAULT_BIND);
        print_check(&cfg);
        std::env::remove_var("WXLIKE_ADMIN_HTTP");
        drop(gate);
    }
}
