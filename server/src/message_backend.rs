//! #571 方向 2：server 组合根按 `WXLIKE_STORAGE` 选择消息信箱，并诚实维护 PG 全栈阻塞台账。
//!
//! ## 装配语义
//!
//! * **默认 SQLite 零回归**：`start_stack` 在 SQLite 分支打开同一个 [`MessageStore`]
//!   实例，经 [`build_message_read_port`] 包成 `Arc<dyn MessageStorePort>`，与
//!   platform 会话投影（`Platform::with_message_port` 注入同一端口）、`crates/net` hub 写路径、
//!   history 读端口同源；端口的 SQLite 适配器委托同一批同步方法，不另开连接、不改写路径。
//! * **PostgreSQL 原生端口（部分可用，非全栈就绪）**：`WXLIKE_STORAGE=postgres` +
//!   `WXLIKE_PG_URL` 时，[`open_message_port`] 经 [`PgMessageStore::open`] 原生 async
//!   连接并包成 `Arc<dyn MessageStorePort>`；PG 分支**不打开任何 SQLite [`MessageStore`]**，
//!   hub / platform / history 的已端口化读写走 PG 端口。
//!
//! ## fail-closed 边界（#652 CRITICAL 1 恢复）
//!
//! PG 目前**只是部分可用**：消息信箱端口已覆盖 platform 所需操作，platform 不再持有
//! 具体 SQLite 信箱句柄；剩余缺口是节点本地 sidecar 与设备本地会话语义。#684 3B-3
//! 整合后，history 归档读写（M037 + `PgHistoryArchive` +
//! `HistoryArchivePort`/`ArchiveWritePort`）、全局消息搜索（M039 `search_text` 投影 +
//! `PgArchiveMessageSearch` 原生 ILIKE）、离线队列 M033、video M034、mini M035、catalog M036、
//! discovery M038 已各自走 PG 原生仓储；media 元数据走基线 #716 from_pool 口径，对象字节经
//! 根部 0009 迁移的 `media.media_object_blob` + `PgObjectStore` 入库共享，上传暂存/转码
//! 工作目录仅节点级 scratch；`GovernanceLinks` 治理镜像/计数已走共享 PostgresPool，hub
//! `delivery_outbox` 已按 M040 迁入 PG。剩余唯一 blocker 是真实多实例部署/故障切换/回滚
//! 演练签收，因此 [`pg_stack_blockers`] **不得返回空 slice**；[`ensure_stack_message_backend`] 默认对
//! Postgres fail-closed，在开库/绑端口之前拒绝启动，避免“读 PG、写 SQLite/本地 sidecar”的分裂脑。
//!
//! 仅当操作者显式设置 `WXLIKE_PG_PARTIAL_OPT_IN=1`（常量 [`PG_PARTIAL_OPT_IN_ENV`]，
//! 或调用 [`ensure_stack_message_backend_with_opt_in`] 传 `true`）时，才允许以**部分
//! PG 栈**启动并打印醒目警告：该模式不代表全栈就绪，多实例历史/成员同步等路径
//! 仍可能不一致，禁止用于生产多实例。SQLite 始终放行且零回归。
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

/// 显式允许“部分 PG 栈”启动的 opt-in 环境变量。
///
/// 默认关闭：未设置 / `0` / `false` / `no` 均视为拒绝；只有显式真值
/// （`1` / `true` / `yes`，大小写与首尾空白不敏感）才放行。该开关只解除启动守卫，
/// **不改变** PG 仍为部分栈的事实，启动时会打印警告。
pub const PG_PARTIAL_OPT_IN_ENV: &str = "WXLIKE_PG_PARTIAL_OPT_IN";

/// 纯函数：解析 opt-in 原始值（不读进程 env，便于单测）。
///
/// `None`、空串、`0`/`false`/`no` → `false`；`1` 或 `true`/`yes`（trim 后
/// ASCII 大小写不敏感，如 `True`/`Yes`/` true `）→ `true`；其余无法识别的值一律
/// 按关闭处理（fail-closed，不把拼写错误的开关当成显式同意）。
pub fn pg_partial_opt_in_value(raw: Option<&str>) -> bool {
    let Some(value) = raw.map(str::trim) else {
        return false;
    };
    value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
}

/// 从进程 env 读取 opt-in 开关；默认关闭。
///
/// 显式 match `std::env::var`：`NotPresent` 视为未设置（关闭）；`NotUnicode`
/// 属于配置无效，打印明确警告并按 fail-closed 关闭，**不静默吞错**（#657 红线 1）。
pub fn pg_partial_opt_in_from_env() -> bool {
    match std::env::var(PG_PARTIAL_OPT_IN_ENV) {
        Ok(raw) => pg_partial_opt_in_value(Some(&raw)),
        Err(std::env::VarError::NotPresent) => false,
        Err(std::env::VarError::NotUnicode(raw)) => {
            eprintln!(
                "[wxlike] 警告：{PG_PARTIAL_OPT_IN_ENV} 含非 Unicode 配置（{raw:?}），\
                 无法解析为显式 opt-in，按 fail-closed 视为关闭；如需受控部分 PG 联调，\
                 请将其设置为 1 / true / yes。"
            );
            false
        }
    }
}

/// PG 全栈剩余阻塞阶段台账（静态能力台账，#652 CRITICAL 1 恢复为非空）。
///
/// 以下条目是**真实剩余缺口**，不是历史记录：在对应阶段全部端口化并经真实 PG
/// 集成测试验证前，本列表必须保持非空，[`ensure_stack_message_backend`] 默认
/// fail-closed。**禁止通过清空本列表宣称 PG 全栈就绪**（#657 反作弊红线 3）。
///
/// 已收口（不再列为阻塞）：`recall_channel_message`（`sender_of`/`withdraw_as`）、
/// 群/频道成员快照（`reset_member_snapshot`）、`conv_sync`（`sync_plan`）、
/// `conversation_prefs` 全部进入 [`MessageStorePort`] 并有 PG 实现；platform 已删除
/// `sqlite_mailbox` 过渡桥与 `with_message_store`，消息信箱只有一个端口实例。
///
/// 1. **节点本地 sidecar 闭环台账**：hub `delivery_outbox` 已在 PG 闭环——M040
///    `hub_delivery_outbox` + `PgDeliveryOutbox` + `DeliveryOutboxPort`（PG 模式由
///    组合根注入，`ensure_deliveries`/`pending_deliveries`/`mark_delivered`/清理均走
///    共享池）；media 对象字节经根部 0009 迁移的 `media.media_object_blob` +
///    `PgObjectStore` 入库共享，上传暂存/转码工作目录仅为节点级 scratch。
///    `GovernanceLinks` 治理镜像/计数已走共享 PostgresPool（`crates/platform/src/domain/governance.rs`）。
/// 2. **多实例 PG 部署验证**：设备本地手动未读/本机删除墓碑不在
///    [`MessageStorePort`] 与服务端会话列表读写路径中（没有可双写的写接口），不构成
///    双写缺口；尚未完成的是真实多实例 PG 全栈部署、故障切换与回滚演练验证。
pub fn pg_stack_blockers() -> &'static [&'static str] {
    &[
        "节点本地 sidecar 残留与已 PG 闭环域（#684 3B-3 整合）：\
         history 归档正文读写已在 PG 闭环——M037 history_archive_conversations/messages 表 + \
         PgHistoryArchive + HistoryArchivePort 读端口，hub 内容帧写/撤回/重放/回执归属经 \
         crates/net ArchiveWritePort（PG 模式注入与读共用的 PgHistoryArchive 池）写入 M037，\
         多实例共享，PG 模式不返回 503 history archive pending，也不再以节点本地 \
         wxlike_core::Store 作为归档正文真相；全局消息搜索经 M039 search_text 投影 + \
         PgArchiveMessageSearch + MessageSearchPort 原生 ILIKE 跨实例查询；离线队列经 M033 \
         PgOfflineStore 原生 PG 化（SQLite 模式保留 SqliteOffline 零回归）；video 三表经 M034 \
         由 PgVideo async 仓储接管，请求面与 worker 均切到 PG；mini/catalog/discovery 元数据分别经 M035/M036/M038 的 \
         PG 仓储闭环；hub 投递任务 outbox 经 M040 hub_delivery_outbox 表 + PgDeliveryOutbox + \
         DeliveryOutboxPort 原生 PG 化（ensure_deliveries/pending_deliveries/mark_delivered/清理 \
         均走共享池，SQLite 模式保留本地 delivery_outbox 零回归）；media 元数据走基线 #716 \
         from_pool 口径，对象字节经根迁移 0009 media.media_object_blob + PgObjectStore 入库，\
         多实例共享同一份 content-addressed 对象；上传暂存与转码工作目录仍为节点级 scratch（非对象真相）；\
         GovernanceLinks 治理镜像/计数已走共享 PostgresPool，不再列为节点本地缺口。\
         代码闭环清单见 server/src/stack/mod.rs、server/src/stack/hub.rs、\
         server/src/stack/hub_outbox_pg.rs、server/src/history/archive_port.rs、\
         server/src/history/search_port.rs、crates/features/media/src/store_pg.rs、\
         crates/net/src/mq_hub/{archive_port,delivery,session,state,tasks}.rs",
        "多实例 PG 生产签收与同步桥收口：设备本地手动未读/本机删除墓碑不在 \
         MessageStorePort 与服务端会话列表读写路径（无对应写接口，不是双写缺口）；\
         消息信箱端口已补齐 MessageStorePort::{sender_of, reset_member_snapshot, sync_plan, \
         conversation_prefs}，platform 不再保留具体 SQLite 句柄或过渡注入接口；\
         2026-12-26 本机真实 PostgreSQL 14 已完成物理恢复、PITR、流复制主备切换、\
         逻辑回滚与停写窗口演练，但生产拓扑/生产备份窗口尚未签收；platform/server \
         请求路径已迁到原生 async 存储端口（旧同步 .block_on/spawn_blocking 桥已删除，\
         仅保留组合根启动/schema 守卫的 startup_block_on 与 MCP stdio 同步入口等显式边界），\
         故 PG 仍不能作为生产唯一库",
    ]
}

/// 全栈启动守卫：默认对 PG fail-closed；SQLite 始终放行。
///
/// 等价于 [`ensure_stack_message_backend_with_opt_in`] 传入
/// [`pg_partial_opt_in_from_env`]（默认 `false`）。放在 `start_stack` 最前面
/// （开库、绑 QUIC/HTTP 端口之前），让错误配置快速失败、不产生半初始化副作用。
pub fn ensure_stack_message_backend(backend: &MessageBackend) -> anyhow::Result<()> {
    ensure_stack_message_backend_with_opt_in(backend, pg_partial_opt_in_from_env())
}

/// 纯函数守卫：显式 opt-in 参数版（不读进程 env，便于单测与组合根注入）。
///
/// * SQLite：始终 `Ok`（零回归）。
/// * Postgres 且 [`pg_stack_blockers`] 非空、`allow_partial = false`（默认）：
///   返回错误，列出剩余阻塞并提示显式 opt-in 开关；不静默分裂。
/// * Postgres 且 `allow_partial = true`：允许**部分 PG 栈**启动，打印醒目警告
///   （仍是部分栈、禁止生产多实例），返回 `Ok`。
/// * Postgres 且台账为空（未来全部接通后）：无论 opt-in 与否均放行。
pub fn ensure_stack_message_backend_with_opt_in(
    backend: &MessageBackend,
    allow_partial: bool,
) -> anyhow::Result<()> {
    match backend {
        MessageBackend::Sqlite => Ok(()),
        MessageBackend::Postgres { .. } => {
            let blockers = pg_stack_blockers();
            if blockers.is_empty() {
                return Ok(());
            }
            if !allow_partial {
                return Err(anyhow::anyhow!(
                    "WXLIKE_STORAGE=postgres 已选中，但 PG 全栈仍为部分可用（{}）；\
                     为避免“读 PG、写 SQLite/节点本地 sidecar”的分裂脑，启动在开库/绑端口前 \
                     fail-closed。若仅用于受控的部分 PG 联调，可显式设置 {PG_PARTIAL_OPT_IN_ENV}=1 \
                     放行（启动后仍带警告，不代表全栈就绪，禁止用于生产多实例）；默认后端仍为 sqlite。",
                    blockers.join("；")
                ));
            }
            eprintln!(
                "[wxlike] 警告：{PG_PARTIAL_OPT_IN_ENV}=1 显式允许部分 PG 启动；当前 PG 仅部分可用，\
                 剩余阻塞：{}。本进程不是全栈 PG 部署，多实例历史/成员同步等路径可能不一致，\
                 禁止用于生产多实例。",
                blockers.join("；")
            );
            Ok(())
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
    let shared = match backend {
        MessageBackend::Postgres { url } => Some(
            wxlike_pg_runtime::SharedPg::connect(url)
                .await
                .map_err(|e| anyhow::anyhow!("connect postgres shared pool: {e}"))?,
        ),
        MessageBackend::Sqlite => None,
    };
    build_message_read_port_shared(backend, sqlite, shared.as_ref()).await
}

/// 从组合根显式注入的共享 PG 句柄装配消息读端口（不按 DSN 另建池）。
pub async fn build_message_read_port_shared(
    backend: &MessageBackend,
    sqlite: Option<Arc<MessageStore>>,
    pg: Option<&wxlike_pg_runtime::SharedPg>,
) -> anyhow::Result<Arc<dyn MessageStorePort>> {
    match backend {
        MessageBackend::Sqlite => {
            let sqlite = sqlite
                .ok_or_else(|| anyhow::anyhow!("sqlite 后端装配需要共享 MessageStore 实例"))?;
            Ok(sqlite_read_port(sqlite))
        }
        MessageBackend::Postgres { .. } => {
            let shared = pg.ok_or_else(|| anyhow::anyhow!("PG 消息端口缺少组合根共享池"))?;
            let pg = PgMessageStore::from_shared(shared.clone());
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
/// 归档库（`wxlike_core::Store`）、offline / video / platform 自有 DB 仍由
/// `start_stack` 按各自选项装配，不在本 helper 范围；离线队列由
/// `crate::stack::open_offline_store` 按后端分派（SQLite / PG），全局消息搜索按后端显式选择
/// （SQLite=Tantivy 本地索引，PG=M039 归档表 `search_text` 投影）。
pub async fn open_message_port(
    backend: &MessageBackend,
    sqlite_path: Option<&str>,
) -> anyhow::Result<Arc<dyn MessageStorePort>> {
    let shared = match backend {
        MessageBackend::Postgres { url } => Some(
            wxlike_pg_runtime::SharedPg::connect(url)
                .await
                .map_err(|e| anyhow::anyhow!("connect postgres shared pool: {e}"))?,
        ),
        MessageBackend::Sqlite => None,
    };
    open_message_port_shared(backend, sqlite_path, shared.as_ref()).await
}

/// 组合根显式注入共享 PG 句柄的邮箱装配（SQLite 分支忽略 `pg`）。
pub async fn open_message_port_shared(
    backend: &MessageBackend,
    sqlite_path: Option<&str>,
    pg: Option<&wxlike_pg_runtime::SharedPg>,
) -> anyhow::Result<Arc<dyn MessageStorePort>> {
    match backend {
        MessageBackend::Sqlite => {
            let mailbox = Arc::new(MessageStore::open(sqlite_path)?);
            build_message_read_port_shared(backend, Some(mailbox), None).await
        }
        MessageBackend::Postgres { .. } => build_message_read_port_shared(backend, None, pg).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn default_profile_maps_to_sqlite() {
        let profile = StorageProfile::parse(None, None, None).expect("default sqlite profile");
        assert_eq!(
            message_backend_from_profile(profile).expect("map"),
            MessageBackend::Sqlite
        );
    }

    #[tokio::test]
    async fn explicit_sqlite_maps_to_sqlite() {
        let profile = StorageProfile::parse(Some("SQLite"), None, Some("/tmp/x.db")).unwrap();
        assert_eq!(
            message_backend_from_profile(profile).unwrap(),
            MessageBackend::Sqlite
        );
    }

    #[tokio::test]
    async fn postgres_profile_maps_to_postgres_with_url() {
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

    #[tokio::test]
    async fn postgres_without_url_is_rejected_by_profile_parse() {
        assert!(StorageProfile::parse(Some("postgres"), None, None).is_err());
    }

    #[tokio::test]
    async fn unknown_dialect_is_rejected_by_profile_parse() {
        assert!(StorageProfile::parse(Some("sqlte"), None, None).is_err());
    }

    #[tokio::test]
    async fn pg_stack_blockers_are_honest_and_non_empty() {
        // #652 CRITICAL 1：禁止通过空列表宣称 PG 全栈就绪。台账必须覆盖剩余真实缺口。
        let blockers = pg_stack_blockers();
        assert!(
            !blockers.is_empty(),
            "PG 阻塞台账必须保持非空（PG 仍为部分可用）"
        );
        let joined = blockers.join("\n");
        assert!(
            !joined.contains("sqlite_mailbox") && !joined.contains("append_ephemeral"),
            "已收口的 SQLite 过渡桥不得继续列为阻塞项"
        );
        for keyword in [
            "Store",
            "reset_member_snapshot",
            "sync_plan",
            "sender_of",
            "conversation_prefs",
            "MessageStorePort",
            "墓碑",
            "history archive pending",
            // #684 3B-3a：history 归档读 + hub 写侧均已 PG 闭环，台账必须如实记录
            // ArchiveWritePort/M037/PgHistoryArchive/HistoryArchivePort；delivery_outbox
            // 经 M040 闭环（PgDeliveryOutbox/DeliveryOutboxPort），media 本地字节仍残留。
            "M037",
            "PgHistoryArchive",
            "HistoryArchivePort",
            "ArchiveWritePort",
            "M040",
            "PgDeliveryOutbox",
            "DeliveryOutboxPort",
            // #684 3B-3g：全局消息搜索已经 M039 search_text 投影 + PgArchiveMessageSearch
            // 原生 ILIKE 闭环，台账必须如实记录该闭环（不得再把消息搜索列为节点本地残留）。
            "M039",
            "search_text",
            "PgArchiveMessageSearch",
            "MessageSearchPort",
            "delivery_outbox",
            "ensure_deliveries",
            "SqliteOffline",
            "search",
            "media",
            "video",
            "GovernanceLinks",
        ] {
            assert!(
                joined.contains(keyword),
                "阻塞台账必须诚实覆盖 {keyword}（实际：{joined}）"
            );
        }
        assert!(
            !joined.contains("仍为节点本地残留：hub core::Store 的 delivery_outbox"),
            "delivery_outbox 已经 M040 闭环，不得继续列为未收口阻塞"
        );
        // #684 3B-3c：video 三表从“剩余本地 sidecar”移除必须有真实接线依据——
        // 台账要写明请求面与 worker 都切到 PgVideo async 仓储，且不得再把 video.db
        // 列为节点本地阻塞（对象二进制仍本地是有意保留，不算三表未迁）。
        assert!(
            joined.contains("PgVideo") && joined.contains("请求面") && joined.contains("worker"),
            "video 从 blocker 移除必须记录请求面/worker 已切 PgVideo 的真实依据（实际：{joined}）"
        );
        assert!(
            !joined.contains("video.db"),
            "video.db 三表已迁 PG，台账不得再把它列为节点本地阻塞"
        );
    }

    #[tokio::test]
    async fn guard_default_denies_postgres_but_always_allows_sqlite() {
        let pg = MessageBackend::Postgres {
            url: "postgres://u:p@h/db".into(),
        };
        // SQLite 默认路径零回归：无论 opt-in 与否都放行。
        assert!(ensure_stack_message_backend_with_opt_in(&MessageBackend::Sqlite, false).is_ok());
        assert!(ensure_stack_message_backend_with_opt_in(&MessageBackend::Sqlite, true).is_ok());

        // 默认（allow_partial=false）：PG 台账非空 → fail-closed，错误信息带 opt-in 提示。
        let err = ensure_stack_message_backend_with_opt_in(&pg, false)
            .expect_err("默认必须对部分 PG 栈 fail-closed");
        let msg = err.to_string();
        assert!(
            msg.contains(PG_PARTIAL_OPT_IN_ENV),
            "错误必须提示显式 opt-in 开关: {msg}"
        );
        assert!(
            msg.contains("fail-closed"),
            "错误必须说明 fail-closed 语义: {msg}"
        );
    }

    #[tokio::test]
    async fn guard_explicit_opt_in_allows_partial_postgres_with_warning() {
        let pg = MessageBackend::Postgres {
            url: "postgres://u:p@h/db".into(),
        };
        // 显式 opt-in（纯函数参数 true）：允许部分 PG 启动；警告走 eprintln，不影响 Ok。
        ensure_stack_message_backend_with_opt_in(&pg, true)
            .expect("显式 opt-in 后允许受控部分 PG 启动");
    }

    #[tokio::test]
    async fn pg_partial_opt_in_value_parses_explicit_values() {
        assert!(!pg_partial_opt_in_value(None));
        assert!(!pg_partial_opt_in_value(Some("")));
        assert!(!pg_partial_opt_in_value(Some("0")));
        assert!(!pg_partial_opt_in_value(Some("false")));
        assert!(!pg_partial_opt_in_value(Some("no")));
        // 无法识别的值 fail-closed，不把拼写错误当成同意。
        assert!(!pg_partial_opt_in_value(Some("yesplease")));
        assert!(pg_partial_opt_in_value(Some("1")));
        assert!(pg_partial_opt_in_value(Some("true")));
        assert!(pg_partial_opt_in_value(Some("TRUE")));
        assert!(pg_partial_opt_in_value(Some("True")));
        assert!(pg_partial_opt_in_value(Some("yes")));
        assert!(pg_partial_opt_in_value(Some("YES")));
        assert!(pg_partial_opt_in_value(Some("Yes")));
        assert!(pg_partial_opt_in_value(Some(" 1 ")));
        assert!(pg_partial_opt_in_value(Some(" true ")));
        assert!(pg_partial_opt_in_value(Some(" Yes ")));
    }

    #[tokio::test]
    async fn sqlite_read_port_holds_the_same_shared_arc() {
        let store = Arc::new(MessageStore::open(None).expect("open in-memory sqlite mailbox"));
        let port: Arc<dyn MessageStorePort> = sqlite_read_port(store.clone());
        // 原始 `store` 与端口包装各持一份 Arc（同源分配）；drop 端口后回到 1。
        assert_eq!(Arc::strong_count(&store), 2);
        drop(port);
        assert_eq!(Arc::strong_count(&store), 1);
    }
}
