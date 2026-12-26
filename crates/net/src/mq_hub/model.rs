//! 纯数据类型与常量：连接号、去重容量、离线推送钩子、Hub 选项与握手产物。

use std::sync::Arc;

use wxlike_core::{Envelope, Store};

use crate::offline::{MemoryOffline, OfflineStore};
use crate::policy::{DeliveryPolicy, Limits};
use crate::proto::Negotiated;

/// One bound connection of one user (ADR-4 multi-device): the peers table is
/// `user -> {conn_id -> PeerConn}`, so N devices stay live at once and a
/// delivery fans to every one of them.
pub type ConnId = u64;
/// Default dedup cache size required by the task book (>= 100k entries).
pub const DEFAULT_DEDUP_CAP: usize = 100_000;
/// WP-06: fired when an envelope is parked for a user with **no online
/// connection anywhere** (the route table knows about no hub for them).
///
/// The hook receives the envelope so the push layer can build its payload —
/// which by design carries only who sent it, never the content (see
/// `wxlike-push`). Best-effort: an error here never fails delivery, because
/// the message itself is already safely parked in the offline store.
#[async_trait::async_trait]
pub trait OfflinePush: Send + Sync + 'static {
    async fn user_offline(&self, user_id: &str, env: &Envelope);
}
/// Hub knobs. Defaults: in-memory offline inbox (cap 500), 100k dedup cache,
/// no message store (routing only), no reclaim patrol.
#[derive(Clone)]
pub struct MqHubOptions {
    pub offline: Arc<dyn OfflineStore>,
    pub storage: Option<Arc<Store>>,
    /// #684 3B-3a 写侧闭环：归档正文写端口（PG 原生实现由 server 组合根注入）。
    ///
    /// `None`（默认）时 hub 归档写/撤回/重放/回执回退到 [`storage`](Self::storage)
    /// 的 legacy 同步 `Store` 路径（SQLite 零回归）；`Some` 时这些归档操作走该端口，
    /// 不再写节点本地 `Store` 归档正文。`storage` 仍承担 SQLite 的 delivery_outbox；
    /// PG 模式 server 注入 [`delivery_outbox`](Self::delivery_outbox) 端口且不注入
    /// `storage`（`None`）。
    pub archive_writer: Option<Arc<dyn crate::mq_hub::ArchiveWritePort>>,
    /// 投递任务端口（PG 原生实现由 server 组合根注入，M040 `hub_delivery_outbox`）。
    ///
    /// `None`（默认/SQLite）时回退 [`storage`](Self::storage) 的 legacy
    /// `delivery_outbox` 同步路径；`Some` 时 `ensure_deliveries`/`pending_deliveries`/
    /// `mark_delivered`/后台清理全部走该端口，PG 模式不再随 `storage=None` 停用 outbox。
    pub delivery_outbox: Option<Arc<dyn crate::mq_hub::DeliveryOutboxPort>>,
    /// P3 读扩散信箱。内容帧落 `Store`（归档/扇出）之后同时镜像进它，
    /// 未读与多端同步才有统一真相。`None` = 不镜像。
    ///
    /// W1d：后端中立端口（SQLite / PG 均可），由 server 组合根按 env 注入；
    /// hub 自身不绑定具体 `MessageStore`。
    pub mailbox: Option<Arc<dyn wxlike_message::MessageStorePort>>,
    pub dedup_cap: usize,
    /// Group membership source (WP-04). Without it a `conv_id` is never treated
    /// as a group, so group messages would fall back to plain broadcast.
    pub membership: Option<Arc<dyn crate::membership::Membership>>,
    /// Reclaim cross-node entries left unacked for this long. Only meaningful
    /// with an ack-capable backend; `None` disables the patrol. The task book
    /// asks for >= 60s, so `wxlike-server` uses [`DEFAULT_CLAIM_IDLE_MS`].
    pub reclaim_idle_ms: Option<u64>,
    /// WP-06: called when a recipient is offline everywhere. `None` = no push.
    pub push_hook: Option<Arc<dyn OfflinePush>>,
    /// P3 投递策略（拉黑/禁言/陌生人闸门）。`None` = 不过滤（既有测试与
    /// 无关系层部署保持零成本）。
    pub policy: Option<Arc<dyn DeliveryPolicy>>,
    /// **长连接的身份来源**（issue #3）。`Hello` 只带 token，身份由它解析。
    ///
    /// `None` 表示**拒绝所有连接**，不是"不校验"：一个没有认证器的 hub
    /// 就是"任何人报个 user_id 就能冒充"的服务，默默放行比拒绝更危险。
    /// 测试与本地开发用 [`crate::auth::StaticAuth`]；生产用装配层基于
    /// session 表的实现。
    pub auth: Option<Arc<dyn crate::auth::HubAuthenticator>>,
    /// QUIC 证书的持久化目录（issue #12）。`None` = 每次启动生成新证书（测试用）。
    ///
    /// 生产必须给：客户端按 TOFU 记住叶证书指纹，服务端一重启指纹就变，
    /// 旧客户端会遭遇与中间人攻击一模一样的拒绝。
    pub cert_dir: Option<std::path::PathBuf>,
    /// G03-04 要求 3：frame/连接/订阅/用户四级上限。默认值与既有行为一致，
    /// 只有显式收紧的部署才改变裁决。
    pub limits: Limits,
}
/// Contract floor for reclaiming in-flight cross-node entries.
pub const DEFAULT_CLAIM_IDLE_MS: u64 = 60_000;
/// 投递任务保留窗口（issue #11）：一周之后不再补投，行也删掉。
pub(super) const DELIVERY_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// 单条连接的写超时（issue #9）。
///
/// 写实时连接现在是 **await** 的（不 await 就不知道有没有人收到），但"等"必须
/// 有上界：对端不读流、缓冲满了的时候，无限等会把发送者的入站循环一起拖死。
/// 超时按"没写成功"处理 → 落收件人的离线队列，比卡住强。
pub(super) const DELIVER_WRITE_TIMEOUT_MS: u64 = 2_000;
/// 写失败后重置连接的等待上限；载体不应阻塞投递循环。
pub(super) const DELIVER_ABORT_TIMEOUT_MS: u64 = 500;
impl Default for MqHubOptions {
    fn default() -> Self {
        Self {
            offline: MemoryOffline::new(500),
            storage: None,
            archive_writer: None,
            delivery_outbox: None,
            mailbox: None,
            dedup_cap: DEFAULT_DEDUP_CAP,
            membership: None,
            reclaim_idle_ms: None,
            push_hook: None,
            policy: None,
            auth: None,
            cert_dir: None,
            limits: Limits::default(),
        }
    }
}
/// 连接握手产物：凭据、设备认领、协议世代。
pub(super) struct Hello {
    pub(super) token: String,
    pub(super) device_id: String,
    pub(super) negotiated: Negotiated,
}
