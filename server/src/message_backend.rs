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
//! * **PG 全栈写侧尚未接通，启动 fail-closed**：history 读端口与 `PgMessageStore`
//!   读写原语已就绪，但 hub 写路径（`crates/net`，W1d）、platform 会话投影（W1c）
//!   与 `conversations` 列表 PG 仓储仍只接 SQLite 具体类型 / 缺设备本地表迁移；若在
//!   PG 模式静默启动，会变成“读 PG、写 SQLite”的分裂脑。故
//!   [`ensure_stack_message_backend`] 经 [`pg_stack_blockers`] 在开库/绑端口前显式
//!   fail-closed；每接通一个阶段就从 [`pg_stack_blockers`] 移除对应项，列表清空后
//!   守卫自动放行（这是“去掉 fail-fast”的安全落点）。这是如实登记的跨方向阻塞，
//!   不在本 PR 内扩大改动。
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

/// PG 全栈写侧 / 投影的剩余阻塞阶段（静态能力台账）。
///
/// 读侧（[`build_message_read_port`] → `PgMessageStore` 的 fetch/ack/append 等原语）
/// 已就绪；下列三项在 W1c/W1d 完成前保持阻塞。每接通一项，就从本列表移除对应条目；
/// 列表清空时 [`ensure_stack_message_backend`] 对 PG 放行——这是“去掉 fail-fast”的
/// 安全落点：**不得在写侧未接通时清空列表来强行启动**（那会造成读 PG、写 SQLite 的
/// 分裂脑）。
pub fn pg_stack_blockers() -> &'static [&'static str] {
    &[
        "W1d hub 写路径端口化已落地：crates/net mq_hub 已依赖 Arc<dyn MessageStorePort>，\
         append/withdraw/members/stored_ack/sync_hint 全部 async 并经端口分派 \
         （crates/net/src/mq_hub/model.rs、state.rs、delivery.rs、guards.rs、session.rs）；\
         但 server 组合根尚未按 WXLIKE_STORAGE 把 hub 信箱切到 PG 端口（start_stack 仍固定 \
         打开 SQLite MessageStore，PG 模式在本守卫 fail-closed），且 W1c platform 会话投影未接通，\
         PG 全栈写路径仍阻塞",
        "W1c platform 会话投影：Platform::open_with/with_message_store 仍硬接 SQLite 信箱 \
         （crates/platform/src/lib.rs:412,450；server/src/stack/mod.rs:181），需 PG 投影装配",
        "conversations 列表 PG 仓储：list_page_query 依赖 session_unread_flag/session_local_delete \
         等设备本地表（crates/message/src/conversations.rs:458），PG 侧仅有 \
         conversation_projection/conversation_clear/read_cursor，需先定设备本地状态的 PG 语义与迁移",
    ]
}

/// 全栈启动守卫：PG 写侧 / 投影未接通时 fail-closed，不静默分裂。
///
/// 放在 `start_stack` 最前面（开 SQLite 库、绑 QUIC/HTTP 端口之前），
/// 让错误配置快速失败、不产生半初始化副作用。SQLite 默认路径始终放行（零回归）。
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
    fn guard_allows_sqlite_and_fail_closed_postgres_with_staged_blockers() {
        // SQLite 默认路径零回归：始终放行。
        assert!(ensure_stack_message_backend(&MessageBackend::Sqlite).is_ok());

        // PG 在写侧 / 投影未接通前必须 fail-closed，且文案精确点名剩余阶段。
        let err = ensure_stack_message_backend(&MessageBackend::Postgres {
            url: "postgres://u:p@h/db".into(),
        })
        .expect_err("PG full-stack boot must fail-closed until W1c/W1d land");
        let msg = err.to_string();
        assert!(msg.contains("W1d"), "必须点名 W1d hub 写路径阻塞: {msg}");
        assert!(msg.contains("W1c"), "必须点名 W1c platform 投影阻塞: {msg}");
        assert!(
            msg.contains("conversations"),
            "必须点名 conversations 列表 PG 仓储阻塞: {msg}"
        );
        assert!(
            msg.contains("分裂脑"),
            "必须说明 fail-closed 是为避免读 PG 写 SQLite 分裂脑: {msg}"
        );

        // 台账与守卫一致：W1d / W1c / conversations 三项均在列；读侧端口不在阻塞清单。
        let blockers = pg_stack_blockers();
        assert_eq!(blockers.len(), 3, "W1d/W1c/conversations 三项阶段台账");
        assert!(
            blockers
                .iter()
                .all(|b| b.contains("W1") || b.contains("conversations")),
            "台账条目应可定位到具体阶段: {blockers:?}"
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
