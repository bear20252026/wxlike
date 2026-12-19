//! #571 方向 2：server 组合根按 `WXLIKE_STORAGE` 选择消息信箱，并清空 PG 全栈阻塞台账。
//!
//! ## 装配语义
//!
//! * **默认 SQLite 零回归**：`start_stack` 在 SQLite 分支打开同一个 [`MessageStore`]
//!   实例，经 [`build_message_read_port`] 包成 `Arc<dyn MessageStorePort>`，与
//!   platform 会话投影（`Platform::with_message_port`）、`crates/net` hub 写路径、
//!   history 读端口同源；端口的 SQLite 适配器委托同一批同步方法，不另开连接、不改写路径。
//! * **PostgreSQL 原生端口**：`WXLIKE_STORAGE=postgres` + `WXLIKE_PG_URL` 时，
//!   [`open_message_port`] 经 [`PgMessageStore::open`] 原生 async 连接并包成
//!   `Arc<dyn MessageStorePort>`；PG 分支**不打开任何 SQLite [`MessageStore`]**，
//!   hub / platform / history 全部走 PG 端口，避免“读 PG、写 SQLite”的分裂脑。
//!
//! ## 阻塞台账已清空（#571 方向 2 收口）
//!
//! 三项历史阻塞均已落地：W1d hub 写路径端口化（#649，`crates/net` mq_hub 依赖
//! `Arc<dyn MessageStorePort>`）+ 本组合根按 env 切 PG；W1c platform 会话投影经
//! `Platform::with_message_port` 注入；conversations 设备本地状态的 PG 语义随消息
//! 端口会话列表落地。故 [`pg_stack_blockers`] 返回空 slice，
//! [`ensure_stack_message_backend`] 见空列表即对 PG 放行。函数与守卫逻辑保留：
//! 未来若新增未接通的后端阶段，重新登记条目即可让守卫自动恢复 fail-closed。
//!
//! env 约定只读复用 [`wxlike_platform::storage::StorageProfile`]
//! （`WXLIKE_STORAGE` / `WXLIKE_PG_URL` / `WXLIKE_DB`），不另造解析、不新增依赖。

use std::sync::Arc;

use wxlike_message::{MessageStore, MessageStorePort, PgMessageStore};
use wxlike_platform::storage::StorageProfile;

/// 组合根识别出的消息信箱后端。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageBackend {
    /// 默认 SQLite（`opts.db_path = None` 时为内存库）。
    Sqlite,
    /// 显式 PostgreSQL（DSN 已由 [`StorageProfile::parse`] 校验非空）。
    Postgres { url: String },
}

/// 从进程 env 解析消息后端；复用 platform 的 `StorageProfile::from_env` 约定。
pub fn message_backend_from_env() -> anyhow::Result<MessageBackend> {
    let profile = StorageProfile::from_env()
        .map_err(|e| anyhow::anyhow!("parse WXLIKE_STORAGE/WXLIKE_PG_URL: {e}"))?;
    message_backend_from_profile(profile)
}

/// 把 platform 的存储 profile 映射成消息信箱后端（纯函数，便于单测，不碰进程 env）。
pub fn message_backend_from_profile(profile: StorageProfile) -> anyhow::Result<MessageBackend> {
    match profile {
        StorageProfile::Sqlite { .. } => Ok(MessageBackend::Sqlite),
        StorageProfile::Postgres { url } => Ok(MessageBackend::Postgres { url }),
    }
}

/// PG 全栈剩余阻塞阶段台账（静态能力台账）。
///
/// #571 方向 2 收口后，历史三项阻塞均已落地：
///
/// * **W1d hub 写路径端口化**：#649 后 `crates/net` mq_hub 依赖
///   `Arc<dyn MessageStorePort>`（append/withdraw/members/stored_ack/sync_hint 全 async
///   经端口分派），且本组合根 `start_stack` 已按 `WXLIKE_STORAGE` 把 hub 信箱切到 PG 端口；
/// * **W1c platform 会话投影端口化**：`Platform::open_with(...).with_message_port(...)`
///   注入后端中立端口，PG 模式不再硬接 SQLite 信箱；
/// * **conversations 设备本地 PG 语义**：会话列表经 `MessageStorePort::conversations`
///   的 PG 账号级安全子集 + 设备本地状态语义落地。
///
/// 因此返回空 slice；[`ensure_stack_message_backend`] 见空列表即对 PG 放行。
/// 函数与守卫逻辑刻意保留：未来若出现新的未接通后端阶段，重新向本列表登记条目，
/// 守卫会自动恢复 fail-closed（**不得在写侧/投影未接通时清空列表强行启动**，
/// 那会造成“读 PG、写 SQLite”的分裂脑）。
pub fn pg_stack_blockers() -> &'static [&'static str] {
    &[]
}

/// 全栈启动守卫：PG 阻塞台账非空时 fail-closed，不静默分裂；台账清空后放行。
///
/// 放在 `start_stack` 最前面（开库、绑 QUIC/HTTP 端口之前），让错误配置快速失败、
/// 不产生半初始化副作用。SQLite 默认路径始终放行（零回归）；PG 路径在
/// [`pg_stack_blockers`] 为空（#571 方向 2 收口）后同样放行。守卫机制保留，
/// 未来重新登记阻塞条目即自动恢复 fail-closed。
pub fn ensure_stack_message_backend(backend: &MessageBackend) -> anyhow::Result<()> {
    match backend {
        MessageBackend::Sqlite => Ok(()),
        MessageBackend::Postgres { .. } => {
            let blockers = pg_stack_blockers();
            if blockers.is_empty() {
                return Ok(());
            }
            Err(anyhow::anyhow!(
                "WXLIKE_STORAGE=postgres 已选中，但 PG 全栈写侧尚未接通（{}）；\
                 为避免“读 PG、写 SQLite”的分裂脑，启动在开库/绑端口前 fail-closed。\
                 history 读端口与 PgMessageStore 读写原语已就绪；接通上述阶段并清空 \
                 pg_stack_blockers 后本守卫自动放行。默认后端仍为 sqlite。",
                blockers.join("；")
            ))
        }
    }
}

/// SQLite 读端口：把组合根已打开的共享 [`MessageStore`] 包成端口（同源、不复制）。
pub fn sqlite_read_port(sqlite: Arc<MessageStore>) -> Arc<dyn MessageStorePort> {
    sqlite as Arc<dyn MessageStorePort>
}

/// 装配后端中立的消息端口（history 读路径与 hub/platform 写投影共用同一端口类型）。
///
/// * SQLite：复用调用方已打开的共享 [`MessageStore`]（[`sqlite_read_port`]），
///   因此 `sqlite` 必须为 `Some`。
/// * PostgreSQL：原生 async 连接 [`PgMessageStore`] 并包成 `Arc<dyn MessageStorePort>`；
///   PG 分支不触碰 SQLite，`sqlite` 可传 `None`（纯 PG 装配 smoke 据此避免为占位
///   而额外打开一个内存 SQLite）。
///
/// 生产组合根通常经 [`open_message_port`] 调用本函数（SQLite 分支由它负责开库）；
/// pg-integration 的 env-gated 集成测试也直接调用本函数做纯 PG 装配 smoke。
pub async fn build_message_read_port(
    backend: &MessageBackend,
    sqlite: Option<Arc<MessageStore>>,
) -> anyhow::Result<Arc<dyn MessageStorePort>> {
    match backend {
        MessageBackend::Sqlite => {
            let sqlite = sqlite
                .ok_or_else(|| anyhow::anyhow!("sqlite 后端装配需要共享 MessageStore 实例"))?;
            Ok(sqlite_read_port(sqlite))
        }
        MessageBackend::Postgres { url } => {
            let pg = PgMessageStore::open(url)
                .await
                .map_err(|e| anyhow::anyhow!("open postgres message store: {e}"))?;
            Ok(Arc::new(pg) as Arc<dyn MessageStorePort>)
        }
    }
}

/// 组合根信箱装配：按 [`MessageBackend`] 打开/连接并返回后端中立端口。
///
/// * SQLite：在组合根打开共享 [`MessageStore`]（`sqlite_path = None` 时为内存库），
///   再经 [`build_message_read_port`] 包成端口；端口背后与 hub / platform / history
///   同源（同一 `Arc<MessageStore>`）。
/// * PostgreSQL：只经 [`PgMessageStore::open`] 建原生 async 端口，**不打开任何
///   SQLite [`MessageStore`]**（`sqlite_path` 被忽略），避免 PG 模式下额外起一份本地
///   SQLite 信箱而形成“读 PG、写 SQLite”的分裂脑。
///
/// 归档库（`wxlike_core::Store`）、offline / search / platform 自有 DB 仍由
/// `start_stack` 按各自选项装配，不在本 helper 范围。
pub async fn open_message_port(
    backend: &MessageBackend,
    sqlite_path: Option<&str>,
) -> anyhow::Result<Arc<dyn MessageStorePort>> {
    match backend {
        MessageBackend::Sqlite => {
            let mailbox = Arc::new(MessageStore::open(sqlite_path)?);
            build_message_read_port(backend, Some(mailbox)).await
        }
        MessageBackend::Postgres { .. } => build_message_read_port(backend, None).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_profile_maps_to_sqlite() {
        let profile = StorageProfile::parse(None, None, None).expect("default sqlite profile");
        assert_eq!(
            message_backend_from_profile(profile).expect("map"),
            MessageBackend::Sqlite
        );
    }

    #[test]
    fn explicit_sqlite_maps_to_sqlite() {
        let profile = StorageProfile::parse(Some("SQLite"), None, Some("/tmp/x.db")).unwrap();
        assert_eq!(
            message_backend_from_profile(profile).unwrap(),
            MessageBackend::Sqlite
        );
    }

    #[test]
    fn postgres_profile_maps_to_postgres_with_url() {
        let profile =
            StorageProfile::parse(Some("postgres"), Some("postgres://u:p@h/db"), None).unwrap();
        let backend = message_backend_from_profile(profile).unwrap();
        assert_eq!(
            backend,
            MessageBackend::Postgres {
                url: "postgres://u:p@h/db".to_string()
            }
        );
    }

    #[test]
    fn postgres_without_url_is_rejected_by_profile_parse() {
        assert!(StorageProfile::parse(Some("postgres"), None, None).is_err());
    }

    #[test]
    fn unknown_dialect_is_rejected_by_profile_parse() {
        assert!(StorageProfile::parse(Some("sqlte"), None, None).is_err());
    }

    #[test]
    fn guard_allows_sqlite_and_postgres_after_blockers_cleared() {
        // SQLite 默认路径零回归：始终放行。
        assert!(ensure_stack_message_backend(&MessageBackend::Sqlite).is_ok());

        // #571 方向 2 收口：W1d / W1c / conversations 三阶段落地后台账清空，
        // PG 全栈组合根放行（纯函数断言，不依赖任何本地 SQLite 文件或 PG 实例）。
        assert!(pg_stack_blockers().is_empty(), "PG 阻塞台账应已清空");
        ensure_stack_message_backend(&MessageBackend::Postgres {
            url: "postgres://u:p@h/db".into(),
        })
        .expect("blockers 清空后 PG 组合根应放行");
    }

    #[test]
    fn sqlite_read_port_holds_the_same_shared_arc() {
        let store = Arc::new(MessageStore::open(None).expect("open in-memory sqlite mailbox"));
        let port: Arc<dyn MessageStorePort> = sqlite_read_port(store.clone());
        // 原始 `store` 与端口包装各持一份 Arc（同源分配）；drop 端口后回到 1。
        assert_eq!(Arc::strong_count(&store), 2);
        drop(port);
        assert_eq!(Arc::strong_count(&store), 1);
    }
}
