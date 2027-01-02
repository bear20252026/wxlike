//! #683：Admin 单部署合并 —— 嵌入式 admin 组合根装配。
//!
//! 硬边界（与 #657 对齐）：
//! 1. **独立回环监听器**：admin 只绑 `127.0.0.1` / `[::1]` 的内部端口
//!    （`WXLIKE_ADMIN_HTTP`，默认 `127.0.0.1:8090`），由本模块单独 `axum::serve`。
//!    它**绝不** merge 进公网 `build_app` router，也不占公网 `WXLIKE_HTTP` 端口。
//! 2. **同一平台句柄**：复用 server 组合根已经打开的 `PlatformState`（同一库/连接
//!    与内存态），不再另起进程/另开一份平台连接；admin 仍只读平台库、只写自己
//!    的账号/审计库。
//! 3. **共享鉴权脊柱**：admin 的 `AdminSession` 提取器走 `wxlike_api::SessionResolver`
//!    （只产出 `Audience::Admin`），叠加上 adminx 自己的 MFA/角色/step-up 闸门。
//! 4. **失败关闭**：地址非回环、缺平台持久库/必要配置、监听失败均让组合根 fail-fast，
//!    不静默降级为"admin 没起"。

use std::net::SocketAddr;
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::JoinHandle;
use wxlike_admin::{App, Config};
use wxlike_platform::PlatformState;

use axum::Router;

/// 回环监听硬校验。`0.0.0.0`、`[::]`、局域网/公网地址一律拒绝。
pub fn validate_loopback(addr: SocketAddr) -> anyhow::Result<()> {
    if !addr.ip().is_loopback() {
        return Err(wxlike_admin::ConfigError::NonLoopbackBind(addr.to_string()).into());
    }
    Ok(())
}

/// 进程内已启动的 admin 内部监听器句柄（由 [`crate::Stack`] 托管生命周期）。
#[derive(Debug)]
pub struct EmbeddedAdmin {
    pub addr: SocketAddr,
    pub(crate) shutdown: watch::Sender<bool>,
    pub(crate) task: JoinHandle<()>,
}

impl EmbeddedAdmin {
    /// 停止接新连接并排空在飞请求；超时后交由调用方 abort。
    pub async fn shutdown(self, grace: Duration) {
        let _ = self.shutdown.send(true);
        match tokio::time::timeout(grace, self.task).await {
            Ok(Ok(())) => tracing::info!("embedded admin 已排空并停止"),
            Ok(Err(err)) => tracing::warn!(%err, "embedded admin 任务异常结束"),
            Err(_) => tracing::warn!("embedded admin 在 {:?} 内没排空完", grace),
        }
    }
}

/// 从环境解析 admin 配置，并把平台库/监听地址对齐到 server 组合根的实际值。
///
/// `platform_db` 必须是 server 当前使用的持久文件库（与 admin 只读连接同一文件）；
/// `addr` 必须已是回环地址。`WXLIKE_ADMIN_TOKEN` 等仍由 [`Config::from_env`] 严格校验。
pub fn config_from_env(addr: SocketAddr, platform_db: &std::path::Path) -> anyhow::Result<Config> {
    validate_loopback(addr)?;
    let mut cfg = Config::from_env()?;
    cfg.bind = addr.to_string();
    cfg.platform_db = platform_db.to_path_buf();
    align_accounts_db_to_platform(&mut cfg);
    Ok(cfg)
}

/// SQLite 回退 profile 下把 admin 夹具库放到平台数据卷（`WXLIKE_DB` 同目录）。
///
/// 只读根文件系统容器没有可写的用户主目录，默认 `dirs::data_dir()` 下建库会
/// 启动失败；`/data` 卷才是唯一可写目录。PG profile 不使用该路径（走共享池）。
pub fn align_accounts_db_to_platform(cfg: &mut Config) {
    if let Some(parent) = cfg.platform_db.parent() {
        if !parent.as_os_str().is_empty() {
            cfg.accounts_db = parent.join("admin.db");
        }
    }
}

/// 用显式配置启动嵌入式 admin（供组合根与测试使用）。
///
/// 只打开独立回环监听器；返回的句柄持有停机信号与任务，调用方必须托管。
pub async fn start_with_config(
    cfg: Config,
    platform: PlatformState,
    commerce: std::sync::Arc<wxlike_commerce::Commerce>,
) -> anyhow::Result<EmbeddedAdmin> {
    let requested = cfg.loopback_socket_addr()?;
    let app = App::open_with_platform(&cfg, platform, commerce).await?;
    let listener = tokio::net::TcpListener::bind(requested).await?;
    let addr = listener.local_addr()?;
    // 绑定 `:0` 时实际端口只有 bind 后才知道；回环属性不因绑定而改变，但再校验一次
    // 以免未来有人换成通配监听。
    validate_loopback(addr)?;
    let (shutdown, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(serve_loop(listener, app.router(), shutdown_rx));
    Ok(EmbeddedAdmin {
        addr,
        shutdown,
        task,
    })
}

async fn serve_loop(
    listener: tokio::net::TcpListener,
    app: Router,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let stop = async move {
        while shutdown_rx.changed().await.is_ok() {
            if *shutdown_rx.borrow() {
                return;
            }
        }
        std::future::pending::<()>().await;
    };
    let service = app.into_make_service_with_connect_info::<SocketAddr>();
    if let Err(err) = axum::serve(listener, service)
        .with_graceful_shutdown(stop)
        .await
    {
        tracing::error!(%err, "embedded admin HTTP 服务结束");
    }
}
