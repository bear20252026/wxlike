//! #571 方向 2 W1b：server 组合根的消息后端选择与 history 读端口装配。
//!
//! ## 本步边界（小步可回滚）
//!
//! * **默认 SQLite 零回归**：`start_stack` 仍打开同一个 [`MessageStore`] 实例，
//!   同时喂给 platform 会话投影、`crates/net` hub 写路径与 history 读端口；
//!   端口的 SQLite 适配器委托同一批同步方法，不另开连接、不改写路径。
//! * **PG 读端口可装配、可真实测试**：`WXLIKE_STORAGE=postgres` + `WXLIKE_PG_URL`
//!   时，[`build_message_read_port`] 经 [`PgMessageStore::open`] 原生 async 连接并
//!   包成 `Arc<dyn MessageStorePort>`；pg-integration 的 server 段用 env-gated
//!   `postgres_` 测试覆盖真实 PG 读分派。
//! * **PG 全栈启动当前 fail-fast**：hub 写路径（`crates/net`，W1d）、platform 会话
//!   投影（W1c）与 `conversations` 列表（PG 仓储尚无该方法）仍只接 SQLite 具体
//!   类型；若在 PG 模式静默启动，会变成“读 PG、写 SQLite”的分裂脑。故
//!   [`ensure_stack_message_backend`] 在开库/绑端口前显式报错，待 W1c/W1d 端口化
//!   后放开。这是如实登记的跨方向阻塞，不在本 PR 内扩大改动。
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

/// 全栈启动守卫：W1b 阶段 PG 写路径未端口化，显式 fail-fast，不静默分裂。
///
/// 放在 `start_stack` 最前面（开 SQLite 库、绑 QUIC/HTTP 端口之前），
/// 让错误配置快速失败、不产生半初始化副作用。
pub fn ensure_stack_message_backend(backend: &MessageBackend) -> anyhow::Result<()> {
    match backend {
        MessageBackend::Sqlite => Ok(()),
        MessageBackend::Postgres { .. } => Err(anyhow::anyhow!(
            "WXLIKE_STORAGE=postgres 已选中消息后端，但 W1b 仅接通 history 读端口；\
             hub 写路径（crates/net，#571 W1d）、platform 会话投影（W1c）与 conversations \
             列表尚未 PG 端口化，PG 全栈启动暂不支持。请使用默认 sqlite，或等待 W1c/W1d 合并。"
        )),
    }
}

/// SQLite 读端口：把组合根已打开的共享 [`MessageStore`] 包成端口（同源、不复制）。
pub fn sqlite_read_port(sqlite: Arc<MessageStore>) -> Arc<dyn MessageStorePort> {
    sqlite as Arc<dyn MessageStorePort>
}

/// 装配 history 读路径使用的后端中立端口。
///
/// * SQLite：复用调用方已打开的共享 [`MessageStore`]（[`sqlite_read_port`]），
///   因此 `sqlite` 必须为 `Some`。
/// * PostgreSQL：原生 async 连接 [`PgMessageStore`] 并包成 `Arc<dyn MessageStorePort>`；
///   PG 分支不触碰 SQLite，`sqlite` 可传 `None`（纯 PG 装配 smoke 据此避免为占位
///   而额外打开一个内存 SQLite）。
///
/// 注意：PG 分支在 W1b 全栈启动时被 [`ensure_stack_message_backend`] 提前拦截，
/// 目前主要由 pg-integration 的 env-gated 集成测试直接调用验证；W1c/W1d 放开
/// 全栈 PG 后即成为生产装配路径。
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
    fn guard_allows_sqlite_and_blocks_postgres_with_w1d_pointer() {
        assert!(ensure_stack_message_backend(&MessageBackend::Sqlite).is_ok());
        let err = ensure_stack_message_backend(&MessageBackend::Postgres {
            url: "postgres://u:p@h/db".into(),
        })
        .expect_err("PG full-stack boot must fail-fast in W1b");
        let msg = err.to_string();
        assert!(
            msg.contains("W1d"),
            "fail-fast 文案必须指向 W1d 跨方向阻塞: {msg}"
        );
        assert!(
            msg.contains("W1c"),
            "fail-fast 文案必须指向 W1c 投影缺口: {msg}"
        );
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
