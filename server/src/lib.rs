//! wxlike server stack, split from `main.rs` so integration tests can boot
//! the **real** platform + QUIC hub + HTTP routes in-process (the task book
//! bans mocks at this boundary).
//!
//! What lives here beyond the wiring:
//! * `GET /api/history/{conv_id}` — paged conversation history (P1: UI cloud
//!   sync). Authorization is enforced here, not in the client: a direct conv
//!   requires being one of its two halves, a group conv requires membership.
//! * `GET /api/search/messages?q=` — the P1 search protocol over the hub's
//!   store, restricted to the conversations the caller may see.
//!
//! Both read the same `Arc<Store>` the hub persists into, so what you search
//! is exactly what was routed.
//!
//! 本文件是**门面**：只保留模块声明与显式 `pub use`。按职责拆分后的实现位于
//! `stack`（组合根）、[`env`]（环境/基础设施构建）、`feature_apps`（路由总装）、
//! `routes`（WS/在线状态/开发辅助路由）与 `history`（历史与搜索面）。

/// #683：Admin 单部署合并 —— 嵌入式 admin 独立回环监听器装配。
mod account_funds_gate;
pub mod admin_mount;
/// G07/第四轮审计：识物/OCR/转写与翻译域的组合根装配（无供应商凭据诚实拒绝）。
pub mod ai_mount;
/// G06/N7：支付/账本域供应商回调的组合根装配（原始 body 验签，幂等落 commerce 域）。
pub mod commerce_mount;
/// G05：内容域组合根装配（转发 `wxlike_content::http::dispatch`，域内可见性过滤）。
pub mod content_mount;
/// G07/D6 + 第四轮审计：发现/服务目录单一入口（服务目录 catalog + 扫码/附近/摇一摇 discovery）。
pub mod discover_mount;
/// G05：收藏域组合根装配（转发 `wxlike_content::favorites::http::dispatch`，按 actor 过滤）。
pub mod favorites_mount;
mod history_archive;
/// G02：身份域组合根装配（登录挑战/校验/重发、登录方式、密钥轮换、扫码登录、隐私评估）。
pub mod identity_mount;
/// #295/G00：media 域的组合根装配（会话校验/成员事实/签名密钥都落在这里）。
/// `pub` 是给集成测试的：挂载的鉴权与迁移可重入性要能在不起 hub 的情况下复验。
pub mod media_mount;
// #571 方向 2 W1b：组合根消息后端选择 + history 读端口装配（env-gated PG 读）。
pub mod message_backend;

pub use stack::PgDeliveryOutbox;
/// 域挂载公共前置（会话鉴权/JSON 解析/稳定错误形状），三个挂载共用一份。
mod legacy_sync;
/// G08/D6：小程序域的组合根装配（目录/授权/安装落盘，install 与包体下载诚实阻塞）。
pub mod mini_mount;
/// #684 3B-3d：小程序控制面（apps/grants/installs）原生 PostgreSQL 仓储（M035）。
pub mod mini_pg;
/// G08：小程序真实域面（目录搜索/包检视/验签/容器沙箱启动），dispatch 进
/// wxlike-miniapps / wxlike-container / wxlike-dpage，收口「测而未接」。
pub mod mini_runtime;
mod mount_common;
mod platform_sessions;
/// Q-27/IR-090：服务端日志脱敏唯一实现点（手机号/邮箱/token/session 掩码）。
mod redact;
/// #684 3B-2f：关系域挂载（friends/groups/groups_admin/relations），承接原
/// platform 18 个文件的 HTTP 编排与同步领域/仓储适配，以 `wxlike-relations`
/// 域 + `StorageSqlExec` 双后端路径提供服务。
pub mod relations_mount;
/// G05：搜索域组合根装配（`SearchService` + `TrendsSource`，热搜无源 `available:false`）。
pub mod search_mount;
/// A2：`/app` 静态托管（`WXLIKE_WEB_DIR`）。
mod web_static;
/// G06：提现只读投影（只读查 commerce 库，按用户过滤，不改账本分录）。
pub mod withdrawal_mount;

// 按职责拆分的内部子模块（模块本身私有；公开面由下方显式 `pub use` 维持）。
mod env;
mod feature_apps;
mod history;
mod routes;
mod stack;

// 公开面：与拆分前逐项一致，`wxlike_server::` 下的路径保持可用。
pub use history::{
    allowed_convs, authorize_conv, history_routes, message_json, message_json_with_seq,
    HistoryAuth, HistoryDeps, MAX_DIRECT_CONV_SCAN,
};
pub use history::{
    HistoryArchivePort, MessageSearchCandidate, MessageSearchPort, PgArchiveMessageSearch,
    PgHistoryArchiveAdapter, TantivyMessageSearch,
};
pub use stack::{start_stack, start_stack_with_secrets, Stack, StackOptions};

// 既有 `*_mount.rs` 经 `crate::non_empty_env` / `crate::sidecar_dir` 引用这两个根级函数；
// `history_archive.rs`（#684 3B-3a 起经 `HistoryArchivePort` 读归档正文）仍经
// `super::message_json_with_seq` / `super::secret_ttl_expired` 引用根级名字。
// `pub(crate)` 不新增对外导出。
pub(crate) use env::{non_empty_env, sidecar_dir};
pub(crate) use history::secret_ttl_expired;
