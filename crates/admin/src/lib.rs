//! `wxlike-admin` — 运营后台 **adminx**（Zone D：D1 只读后台 / D2 审计检索与工单 /
//! D3 RBAC + MFA）。任务卡见 `docs/task-assignment.md` §5 Zone D，边界契约见
//! `docs/parallel-tracks.md` 轨道 A。
//!
//! **当前形态（#683，R1 返工后）**：admin 嵌入 `wxlike-server` 进程，由 server 组合根
//! 在独立回环监听器 `WXLIKE_ADMIN_HTTP`（默认 `127.0.0.1:8090`）上承载；不并入公网
//! `WXLIKE_HTTP` router，也不发布 8090 端口。独立容器/compose 部署已删除；
//! `wxlike-admin` 二进制保留作账号管理 CLI 与本地调试入口。
//!
//! ```text
//! 运维浏览器/隧道 ──HTTP(仅回环)──> wxlike-server 进程内 admin 监听器 (:8090)
//!                                      ├── 共享 PlatformState（同一平台库/连接与内存态）
//!                                      ├── 平台库 ──(只读 / query_only)── 只读
//!                                      └── 写操作 ──> 进程内平台公开领域 API
//!                                                      （AdminOpsDesk / ReportDesk / ModerationDesk / G14 端口）
//! ```
//!
//! 公网 `wxlike-server` router **不挂载任何 `/api/admin/*` 管理路由**；管理处置不再经
//! HTTP 转发，而是从嵌入式 admin 直接调用平台进程内的领域 API。
//!
//! 两条不可动摇的边界：
//!
//! 1. **adminx 不写平台库**。读面全部走只读连接；所有会改数据的动作都在进程内直调
//!    平台公开领域 API（`AdminOpsDesk` / `ReportDesk` / `ModerationDesk` / G14 端口），
//!    不再经公网 `/api/admin/*` 转发。理由不是洁癖：平台进程里有内存态（审核模式、
//!    风控窗口、群成员缓存、通话房间），绕过它直接改库会让"运营在后台改了、服务
//!    其实没改"——本项目明令禁止这类静默降级。
//! 2. **业务规则不在这里**。谁能看什么、工单能不能这么流转，判定都在
//!    `wxlike-platform` / `wxlike-report`；adminx 只做展示、编排与准入。
//!
//! 凭据原语（argon2id、TOTP）直接借用 `wxlike-platform` 的公开函数，不重写一遍：
//! 重写就是两套参数、两套容差，而这类差异只在出事时才暴露。
//!
//! # 上手
//!
//! ```bash
//! # 1. 建第一个管理员（写操作要账号，读面只要令牌）
//! WXLIKE_ADMIN_TOKEN=… wxlike-admin account add --name ops --role superadmin
//! # 2. 起服务
//! WXLIKE_ADMIN_TOKEN=… wxlike-admin
//! # 3. 浏览器打开 http://127.0.0.1:8090
//! ```
//!
//! # 库用法（集成测试与嵌入式）
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! let cfg = wxlike_admin::Config {
//!     platform_db: std::path::PathBuf::from("/var/lib/wxlike/wxlike.db"),
//!     accounts_db: std::path::PathBuf::from("/var/lib/wxlike/admin.db"), // 仅 SQLite 测试夹具；生产 PG 用共享池
//!     token: "从环境来的长随机串".into(),
//!     platform_token: "从环境来的长随机串".into(),
//!     bind: "127.0.0.1:8090".into(),
//!     report_sla_ms: 24 * 60 * 60 * 1000,
//!     session_ttl_ms: 8 * 60 * 60 * 1000,
//!     shutdown_grace: std::time::Duration::from_secs(10),
//!     trust_proxy: false,
//!     audience: "admin".to_string(),
//!     registration_id: None,
//!     platform_admin_user_id: None,
//! };
//! let app = wxlike_admin::App::open(&cfg)?.router();
//! # let _ = app; Ok(()) }
//! ```

/// fixture/内存态锁不承载跨线程不变量；中毒时继续用内部数据，
/// 避免测试替身在一次断言失败后把后续用例全部毒死。
pub(crate) fn lock_or_recover<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 审核台服务共用的构造函数骨架：`store + audit + 上游端口 + step-up`。
///
/// adminx 的每个审核服务都拿这四样东西，字段名与初始化顺序完全一致；
/// 宏只生成构造函数，结构体字段仍由各模块自己声明。
macro_rules! service_new {
    ($name:ident, $port:path) => {
        impl $name {
            pub fn new(
                store: crate::store::Store,
                audit: crate::audit::AuditLog,
                port: std::sync::Arc<dyn $port>,
                stepup: crate::auth::StepUp,
            ) -> Self {
                Self {
                    store,
                    audit,
                    port,
                    stepup,
                }
            }
        }
    };
}

pub mod accounts;
pub mod audit;
pub mod auth;
pub mod commerce;
pub mod config;
pub mod error;
pub mod g14;
pub mod http;
pub mod identity;
pub mod jobs;
pub mod mount;
mod offload;
pub mod platform_sessions;
pub mod privacy_port;
pub mod publishing;
pub mod read;
mod secrets;
pub mod session_resolver;
pub mod store;
mod target;
pub mod throttle;

pub use accounts::{AccountStore, OpRecord, OpStatus, Session};
pub use audit::AuditLog;
pub use auth::{Action, Capability, Resource, Role, StepUp, OPS};
pub use config::{Config, ConfigError};
pub use error::{AdminError, Result};
pub use g14::G14;
pub use http::App;
pub use read::PlatformRead;
pub use store::Store;

#[cfg(test)]
pub(crate) mod tmp;

/// 建库前确保父目录存在；`":memory:"` 或纯文件名没有父目录时跳过。
pub(crate) fn ensure_parent(path: &std::path::Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    Ok(())
}
