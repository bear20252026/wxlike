//! `wxlike-platform` — the single business data plane: HTTP/JSON over SQLite.
//!
//! Design rules that shape this crate (see `docs/WORK_BREAKDOWN.md` §0.1):
//! all business logic lives here in Rust; the QUIC hub only routes and pushes.
//! Storage is one SQLite connection behind a mutex with parameterized SQL
//! everywhere; sessions are random 32-byte hex tokens with a TTL; passwords
//! use per-user salted PBKDF2-HMAC-SHA256.
//!
//! Each feature area is a module exposing `routes() -> Router<PlatformState>`,
//! merged by `Platform::router`, so endpoints for accounts, friends, groups,
//! moments, media and wallet stay in separate files with one shared state.
//!
//! ```no_run
//! # fn main() -> anyhow::Result<()> {
//! let platform = wxlike_platform::Platform::in_memory()?.shared();
//! let app = wxlike_platform::Platform::router(platform.clone());
//! # let _ = app; Ok(()) }
//! ```

/// “按 id 删除、成功回 204”的 handler 骨架。
///
/// 这类端点只差一个领域方法名：取当前用户、把阻塞调用搬进 `offload`、
/// 回 `NO_CONTENT`。写成宏后，新增删除端点不再复制一遍提取器与错误映射，
/// 签名与错误码也不会各自漂移。
///
/// 用法：`delete_endpoint!(remove, delete_article);`（在 handler 模块内）。
macro_rules! delete_endpoint {
    ($name:ident, $method:ident) => {
        async fn $name(
            axum::extract::State(platform): axum::extract::State<crate::PlatformState>,
            authed: crate::auth::Authed,
            axum::extract::Path(id): axum::extract::Path<String>,
        ) -> std::result::Result<axum::http::StatusCode, crate::error::ApiError> {
            let user = authed.user_id.clone();
            crate::db::offload(&platform, move |p| p.$method(&user, &id)).await?;
            Ok(axum::http::StatusCode::NO_CONTENT)
        }
    };
}

mod account;
mod articles;
mod audit_mw;
mod auth;
mod call;
mod call_signaling;
mod communities;
mod content_index;
mod conversations;
mod db;
mod devices;
mod domain;
mod error;
pub mod extract;
mod facade;
mod favorites;
mod friends;
mod groups;
mod groups_admin;
mod identity_admin;
mod inbox;
mod keys;
mod live;
mod media;
mod moments;
mod notes;
mod notification;
mod page;
pub mod perms;
mod qr_login;
mod read;
mod reconcile;
mod recovery;
mod relations;
mod report;
mod risk_mw;
mod secret;
mod sessions;
mod status;
mod stickers;
// G00-04 S2 存储端口：profile/方言/连接生命周期。pub 是为了让组合根与后续
// repo 改造能用它；本步 Db 已真正经过 SqliteStorage。
pub mod storage;
mod trust;
mod users;
mod validate;
mod video_feed;
mod video_refs;
mod wallet;

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use wxlike_core::{Envelope, MsgBody, MsgKind};

pub use crate::auth::{
    hash_password, random_hex, token_digest, verify_password, AdminAuth, AdminAuthSession, Authed,
};
pub use crate::db::Db;
pub use crate::domain::account::{spawn_account_job_worker, JobReply};
pub use crate::domain::call::{CallRegistry, CallView};
pub use crate::domain::communities::{ChannelRole, ChannelRoleRow};
pub use crate::domain::devices::{DeviceReg, DeviceRow};
pub use crate::domain::favorites::{Favorite, FavoriteInput, MAX_FAVORITE_PAGE};
pub use crate::domain::friends::RequestRow;
pub use crate::domain::friends::{ChangeRow, FriendRow};
pub use crate::domain::groups::GroupQrJoinability;
pub use crate::domain::groups_admin::GroupInvite;
pub use crate::domain::live::{LiveSession, LiveState};
pub use crate::domain::media::{
    LocalDirStore, MediaStore, StoredObject, MAX_MEDIA_BYTES, THUMB_MAX_EDGE,
};
pub use crate::domain::notification::NotificationRule;
pub use crate::domain::perms::Perm;
pub use crate::domain::read::{SyncView, UnreadView};
pub use crate::domain::reconcile::{spawn_reconciler, Mismatch, ReconcileReport};
pub use crate::domain::relations::{StrangerRequest, StrangerState};
pub use crate::domain::secret::SecretState;
pub use crate::domain::security::{
    hash_argon2id, totp_generate_secret, totp_verify, totp_verify_step,
    verify_and_consume_totp_step, verify_argon2id, TotpConsumeError,
};
pub use crate::domain::status::spawn_status_sweeper;
pub use crate::domain::trust::{QueuedItem, SendVerdict};
pub use crate::domain::users::{Credentials, Profile, ProfilePatch, PublicProfile};
pub use crate::domain::video_refs::VideoRefView;
pub use crate::domain::wallet::RedpacketRow;
pub use crate::domain::wallet::{kind as wallet_kind, WalletIdemOutcome, REDPACKET_TTL_MS};
pub use crate::error::{ApiError, PlatformError, Result};
pub use crate::facade::{
    AccountDevices, AccountRecovery, AccountSecurity, AccountSessions, AdminAccess, AuditTrail,
    CallInspector, CommunityOps, ConversationAccess, Favorites, FriendRequests, GovernanceGate,
    GroupMembership, GroupModeration, LiveOps, MailboxRead, MediaOps, MessagingPrefs,
    ModerationDesk, RealtimeCalls, ReportDesk, SessionDevice, SessionPair, SocialGraph,
    SocialRelations, StatusOps, WalletLedger,
};
pub use wxlike_report::Ticket;

/// Periodic refund of unclaimed red packets (WP-09). Started by `wxlike-server`;
/// tests call `Platform::sweep_expired_redpackets` directly so the expiry path
/// is deterministic instead of sleeping for a day.
pub fn spawn_redpacket_sweeper(
    state: PlatformState,
    every: std::time::Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move { redpacket_sweep_loop(state, every).await })
}

async fn redpacket_sweep_loop(state: PlatformState, every: std::time::Duration) {
    loop {
        tokio::time::sleep(every).await;
        // #636 P2：同步 DB 清扫进阻塞池，不压 Tokio worker。
        let outcome = tokio::task::spawn_blocking({
            let state = state.clone();
            move || state.sweep_expired_redpackets()
        })
        .await;
        match outcome {
            Ok(Ok(0)) => {}
            Ok(Ok(n)) => tracing::info!(refunded = n, "expired red packet(s) refunded"),
            Ok(Err(err)) => tracing::error!(error = %err, "redpacket sweep failed"),
            Err(join_err) => tracing::error!(error = %join_err, "redpacket sweep task panicked"),
        }
    }
}

/// A throwaway media root for an in-memory platform, so tests never touch the
/// caller's working directory.
fn temp_media_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-media-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    std::fs::create_dir_all(&dir).ok();
    dir
}

/// Thirty days, as required by WP-01.
pub const DEFAULT_SESSION_TTL_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// G02-09 设备侧联动端口（断 WS/QUIC 泵）。定义在 `domain::governance`，
/// 在装配面（`server`）注入实现；[`ChannelGovernanceSink`] 是现成的
/// "同步 dispatch → async hub" 通道桥。
pub use crate::domain::governance::{
    ChannelGovernanceSink, GovernanceDeviceSink, GovernanceDisconnect,
};
/// 会话列表投影（`AccountSessions::sessions_of` 的返回元素）。
pub use crate::domain::sessions::SessionRow;

#[derive(Clone, Debug)]
pub struct PlatformOptions {
    pub session_ttl_ms: u64,
    pub pbkdf2_rounds: u32,
    /// Upload cap enforced inside the handler. Defaults to the contract's
    /// 100 MB; tests lower it to exercise the same 413 path without allocating.
    pub max_media_bytes: usize,
    /// 管理端点令牌（`x-admin-token`）。`None` = 管理面关闭：P6 的 adminx
    /// 接手前，对账/审核/举报处置只能由进程内调用，不能从公网打。
    pub admin_token: Option<String>,
    /// 举报工单 SLA（超时进看板）。
    pub report_sla_ms: u64,
    /// 审核模式（合同 §3.14 可配置）：默认先审后发。
    pub moderation_mode: wxlike_moderation::Mode,
    /// 直播推流凭据的 HMAC 密钥。默认值仅供开发；部署必须用
    /// `WXLIKE_LIVE_SECRET` 覆盖（ingest 节点与平台共享同一密钥）。
    pub live_ingest_secret: String,
    /// 视频转码回调的令牌（`x-wxlike-video-token`）。`None` = 回调接口关闭。
    ///
    /// 回调会写"这条视频现在能播了"的引用，敞开等于让人往你的消息里塞任意
    /// 播放地址；所以和 `admin_token` 一样：**没配就是关**，不是"没配就放行"。
    pub video_callback_token: Option<String>,
    /// 部署在**受信反向代理**后面时为 `true`（issue #19）。
    ///
    /// 默认 `false`：限流的"来源"只取连接的对端 IP，不读 `x-forwarded-for`。
    /// 直连部署下那个头是客户端随便填的，信它等于把限流桶的钥匙交出去。
    pub trust_proxy: bool,
    /// 媒体下载签名 URL 的 HMAC 密钥（issue #14）。
    ///
    /// 空 = 每个进程随机生成（单实例部署足够，重启后旧链接失效）。
    /// 多实例/负载均衡部署必须用 `WXLIKE_MEDIA_SECRET` 配成同一个值，
    /// 否则 A 实例签的链接在 B 实例上验不过。
    pub media_signing_key: String,
}

impl Default for PlatformOptions {
    fn default() -> Self {
        Self {
            session_ttl_ms: DEFAULT_SESSION_TTL_MS,
            pbkdf2_rounds: auth::DEFAULT_ROUNDS,
            max_media_bytes: crate::domain::media::MAX_MEDIA_BYTES,
            admin_token: None,
            report_sla_ms: wxlike_report::DEFAULT_SLA_MS,
            moderation_mode: wxlike_moderation::Mode::PreReview,
            // 空 = 未配置。装配层必须填（随机或来自 env），不允许存在"公开默认值"。
            live_ingest_secret: String::new(),
            video_callback_token: None,
            trust_proxy: false,
            media_signing_key: String::new(),
        }
    }
}

pub type PlatformState = Arc<Platform>;

/// Outbound system events (friend/group lifecycle) are pushed through the QUIC
/// hub so online peers see them end-to-end. The server wires a `HubHandle`
/// adapter in; tests wire a recorder. `None` = events are only persisted.
#[async_trait::async_trait]
pub trait EventSink: Send + Sync + 'static {
    async fn publish(&self, env: wxlike_core::Envelope) -> anyhow::Result<()>;
}

/// Deterministic 1:1 conversation id; the one implementation lives in `wxlike_types`.
pub use wxlike_types::direct_conv_id;

/// GET /api/audit/self：本人最近 100 条审计；无记录返回空 entries（不 4xx）。
async fn audit_self(
    State(platform): State<PlatformState>,
    authed: Authed,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let rows = crate::db::offload(&platform, move |p| p.audit_of(&actor, 100))
        .await
        .unwrap_or_default();
    Ok(Json(serde_json::json!({
        "entries": rows.into_iter().map(|(at, action, target, detail)| {
            serde_json::json!({
                "at_ms": at, "action": action,
                "target": target, "detail": detail
            })
        }).collect::<Vec<_>>()
    })))
}

pub(crate) fn system_envelope(
    conv_id: &str,
    sender: &str,
    to: Vec<String>,
    text: &str,
) -> Envelope {
    Envelope {
        version: wxlike_core::PROTOCOL_VERSION,
        conv_id: conv_id.to_string(),
        sender: sender.to_string(),
        to,
        seq: 0,
        kind: MsgKind::System,
        body: MsgBody::Notice(text.to_string()),
        sent_at_ms: wxlike_core::types::now_ms(),
        // its own dedup id, so a retried event cannot double-notify
        msg_id: Envelope::new_msg_id(),
        quote_of: None,
        receipt: None,
    }
}

impl From<wxlike_message::MailError> for PlatformError {
    fn from(e: wxlike_message::MailError) -> Self {
        match e {
            wxlike_message::MailError::Storage(r) => Self::Sqlite(r),
            other => Self::Mail(other.to_string()),
        }
    }
}

/// W1c：端口错误折成平台错误。SQLite 后端的 `Sqlite(MailError)` 复用既有
/// [`From<wxlike_message::MailError>`] 映射（`Storage` → `Sqlite`，其余 → `Mail`）；
/// PG / 阻塞任务等端口层错误统一进 `Mail`（邮箱子系统故障，5xx，不向客户端泄漏细节）。
impl From<wxlike_message::MessageStorePortError> for PlatformError {
    fn from(e: wxlike_message::MessageStorePortError) -> Self {
        match e {
            wxlike_message::MessageStorePortError::Sqlite(mail) => Self::from(mail),
            other => Self::Mail(other.to_string()),
        }
    }
}

pub struct Platform {
    db: Db,
    options: PlatformOptions,
    sink: std::sync::Mutex<Option<Arc<dyn EventSink>>>,
    /// group_id -> 带 DB 版本的成员名单，本地变更即时失效、读时比对 DB 版本
    /// 实现跨节点失效（#636 P2）。Arc 化：G02-09 治理端口共享同一把缓存执行
    /// CacheClear 联动。
    group_cache: Arc<
        std::sync::Mutex<std::collections::HashMap<String, crate::domain::groups::GroupCacheEntry>>,
    >,
    /// G02-09 账户治理联动端口（镜像 users 补列 + 群缓存清理 + 跨域计数）。
    /// 独立第二条连接：域调用在 spawn_blocking 里持有主库锁，端口复用同一
    /// 把锁立即死锁（`domain::governance`）。
    governance: crate::domain::governance::GovernanceLinks,
    /// swappable object store behind `/api/media` (WP-05).
    media: std::sync::Mutex<Arc<dyn crate::domain::media::MediaStore>>,
    /// W1c 方向 2：后端中立信箱端口（async）。平台投影中已端口化的读/写
    /// （未读、已读回执、频道 append/fetch、话题 head_seq）走它。
    ///
    /// 必须是**同一个实例**：`MessageStore::open(None)` 每次都给一份独立的内存库，
    /// 于是"归档/已读/未读"这类写在信箱里的状态，会在 platform 自开的那份里
    /// 找不到投影（`POST /api/conv/{conv}/archive` 直接 404）。起栈时由
    /// [`Platform::with_message_port`]（过渡期也可用 [`Platform::with_message_store`]
    /// shim）把 hub 用的那个信箱包成端口注入进来。
    message_store: Option<std::sync::Arc<dyn wxlike_message::MessageStorePort>>,
    /// W1c 过渡桥：尚未进入 [`wxlike_message::MessageStorePort`] 的 SQLite
    /// 专属操作——`append_ephemeral`（红包卡片）、`reset_member_snapshot`
    /// （频道/群成员快照重置）、`set_conversation_pref`（会话归档偏好写）、
    /// `sync_plan`（五层同步指令）、`sender_of`/`withdraw_as`（管理员撤回）——
    /// 仍需具体 [`wxlike_message::MessageStore`]。
    ///
    /// 仅 SQLite 默认路径存在：由 `in_memory_with`/`open_with` 默认创建，
    /// [`Platform::with_message_store`] shim 注入同一 `Arc`。待 `crates/message`
    /// 补齐上述端口方法后，本字段与 [`Platform::message_store`] 具体访问器一并移除。
    ///
    /// PG 装配走 [`Platform::with_message_port`] 注入后端中立端口时，本字段必须被
    /// 显式置为 `None`：PG 模式不得再保留 platform 私开的 SQLite 句柄，否则桥接方法
    /// 会写进一份与 PG 端口无关的本地 SQLite 造成裂脑。置空后剩余桥接方法经
    /// [`Platform::message_store`] 得到 `None`，返回受控 `Mail` 不可用错误或按控制面
    /// 语义跳过；server 组合根守卫默认对 PG fail-closed（见
    /// `server/src/message_backend.rs`），显式 opt-in 仅允许受控部分 PG 联调。
    sqlite_mailbox: Option<std::sync::Arc<wxlike_message::MessageStore>>,
    /// P4 风控前置层（ADR-20 第一层）：进程内滑动窗口，不落库。
    risk: wxlike_risk::RiskEngine,
    /// P4 审核能力层（ADR-20 第二层）：模式可热切换。
    moderation: std::sync::Mutex<wxlike_moderation::Pipeline>,
    /// P4/P5 通话房间注册表（进程内，重启即散）。
    calls: CallRegistry,
    /// 测试专用故障注入：钱包事务"扣款后、提交前"返回 Err，模拟崩溃回滚。
    /// 默认关闭；生产路径不读取它以外的任何测试开关。
    fault_after_debit: std::sync::atomic::AtomicBool,
    /// 测试专用故障注入：建群事务"群行写入后、提交前"返回 Err（S-04 崩溃重试）。
    fault_after_group_create: std::sync::atomic::AtomicBool,
}

/// 把"未配置"的选项归一化成可安全使用的值。
///
/// 只处理一件事，但它很关键：**推流密钥不能为空**。空串是合法的 HMAC key，
/// 签出来的 ingest token 谁都能伪造——与"公开默认值"是同一类洞，只是更隐蔽。
/// 二进制的"缺 env 就拒绝启动"是第一道闸；这里保证**任何** `Platform` 实例
/// （含测试与嵌入式用法）都不会拿空密钥签名。
/// 媒体签名密钥的字节数（HMAC-SHA256 的密钥长度）。
const MEDIA_SIGNING_KEY_BYTES: usize = 32;

fn normalize_options(mut options: PlatformOptions) -> PlatformOptions {
    if options.live_ingest_secret.trim().is_empty() {
        options.live_ingest_secret = auth::random_hex(32);
    }
    // 空密钥不能留：空 HMAC key 的签名谁都能算出来，等于没有签名。
    // 单实例随机生成够用（重启后旧链接失效）；多实例部署必须显式配置。
    if options.media_signing_key.trim().is_empty() {
        options.media_signing_key = auth::random_hex(MEDIA_SIGNING_KEY_BYTES);
    }
    options
}

impl Platform {
    pub fn in_memory() -> Result<Self> {
        Self::in_memory_with(PlatformOptions::default())
    }

    pub fn in_memory_with(options: PlatformOptions) -> Result<Self> {
        let options = normalize_options(options);
        let moderation_mode = options.moderation_mode;
        let group_cache = Arc::new(std::sync::Mutex::new(std::collections::HashMap::<
            String,
            crate::domain::groups::GroupCacheEntry,
        >::new()));
        let governance =
            crate::domain::governance::GovernanceLinks::open(None, None, Arc::clone(&group_cache))?;
        let sqlite_mailbox = std::sync::Arc::new(wxlike_message::MessageStore::open(None)?);
        Ok(Self {
            db: Db::open(None)?,
            options,
            sink: std::sync::Mutex::new(None),
            group_cache,
            governance,
            // an in-memory platform must not write into the working directory
            media: std::sync::Mutex::new(Arc::new(crate::domain::media::LocalDirStore::new(
                temp_media_dir(),
            ))),
            message_store: Some(
                sqlite_mailbox.clone() as std::sync::Arc<dyn wxlike_message::MessageStorePort>
            ),
            sqlite_mailbox: Some(sqlite_mailbox),
            calls: CallRegistry::default(),
            risk: wxlike_risk::RiskEngine::with_defaults(),
            moderation: std::sync::Mutex::new(wxlike_moderation::Pipeline::new(
                moderation_mode,
                wxlike_moderation::Moderator::with_builtin_rules(),
            )),
            fault_after_debit: std::sync::atomic::AtomicBool::new(false),
            fault_after_group_create: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// `None` path opens in-memory; `Some(file)` persists under `WXLIKE_DB`.
    /// 优雅关闭前把 WAL 落盘并截断。
    ///
    /// 为什么需要显式做：进程被 SIGTERM 直接杀掉时，`-wal` 文件可能留着未
    /// 检查点的页；下次启动要重放，慢且容易在异常掉电时留下半截状态。
    /// 这里在关闭路径上主动 checkpoint，失败只记日志——关闭不该因为磁盘问题卡住。
    pub fn checkpoint_wal(&self) {
        // WAL checkpoint 是 SQLite 专有维护操作；PG 没有 WAL 文件，acquire
        // 命中非 Sqlite 变体时直接跳过（不再依赖 Db::lock 在 PG 下返回 Err）。
        let crate::storage::StorageConnection::Sqlite(conn) = self.db().acquire() else {
            eprintln!("[wxlike] WAL checkpoint 跳过（非 SQLite 后端）");
            return;
        };
        // #654 HIGH 9：停机时 worker 循环内可能仍有 detached `spawn_blocking` 短写段
        // 在途。`wal_checkpoint(TRUNCATE)` 遇写者占用会返回 busy=1；这里有限重试
        // 等待写者释放（等价于等在途写落盘后再截断），避免 checkpoint 与写事务抢锁/
        // 写半截。超时仍忙则记录并继续关闭（WAL 下次启动重放，不阻塞停机）。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match conn.query_row(
                "PRAGMA wal_checkpoint(TRUNCATE)",
                rusqlite::params![],
                |r| r.get::<_, i64>(0),
            ) {
                Ok(0) => return, // busy=0：checkpoint 成功
                Ok(1) => {
                    if std::time::Instant::now() >= deadline {
                        eprintln!(
                            "[wxlike] WAL checkpoint 等待写者超时（继续关闭，WAL 下次启动重放）"
                        );
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Ok(other) => {
                    eprintln!("[wxlike] WAL checkpoint 异常 busy={other}（继续关闭）");
                    return;
                }
                Err(err) => {
                    eprintln!("[wxlike] WAL checkpoint 失败（继续关闭）: {err}");
                    return;
                }
            }
        }
    }

    pub fn open(path: Option<&str>) -> Result<Self> {
        Self::open_with(path, PlatformOptions::default())
    }

    pub fn open_with(path: Option<&str>, options: PlatformOptions) -> Result<Self> {
        let options = normalize_options(options);
        let moderation_mode = options.moderation_mode;
        let group_cache = Arc::new(std::sync::Mutex::new(std::collections::HashMap::<
            String,
            crate::domain::groups::GroupCacheEntry,
        >::new()));
        let db = Db::open(path)?;
        let governance = crate::domain::governance::GovernanceLinks::open(
            path,
            db.postgres_pool(),
            Arc::clone(&group_cache),
        )?;
        let sqlite_mailbox = std::sync::Arc::new(wxlike_message::MessageStore::open(path)?);
        Ok(Self {
            db,
            options,
            sink: std::sync::Mutex::new(None),
            group_cache,
            governance,
            media: std::sync::Mutex::new(Arc::new(crate::domain::media::LocalDirStore::new(
                crate::domain::media::default_media_dir(),
            ))),
            message_store: Some(
                sqlite_mailbox.clone() as std::sync::Arc<dyn wxlike_message::MessageStorePort>
            ),
            sqlite_mailbox: Some(sqlite_mailbox),
            calls: CallRegistry::default(),
            risk: wxlike_risk::RiskEngine::with_defaults(),
            moderation: std::sync::Mutex::new(wxlike_moderation::Pipeline::new(
                moderation_mode,
                wxlike_moderation::Moderator::with_builtin_rules(),
            )),
            fault_after_debit: std::sync::atomic::AtomicBool::new(false),
            fault_after_group_create: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// 注入起栈时**唯一**的信箱实例（hub / history / platform 共用一份）。
    ///
    /// 不注入时 platform 自开一份：文件库模式下两边指向同一文件、行为一致；
    /// 内存模式（`MessageStore::open(None)`）下两份内存库互不可见，
    /// 归档/已读这类写在信箱里的状态会查不到投影。起栈必须注入。
    ///
    /// W1c 兼容 shim（**仅 SQLite 装配使用**）：具体 SQLite 信箱同时包成端口注入
    /// [`Self::message_store`]，并保留具体句柄到 `sqlite_mailbox`，供尚未端口化的
    /// SQLite 专属操作（成员快照 / 会话偏好 / ephemeral / 管理员撤回 / 五层 sync）使用。
    /// 两个字段必须同时设置为同一实例，SQLite 共享实例语义不变。
    ///
    /// 装配选择（勿混用）：PG / 后端中立的新装配使用 [`Self::with_message_port`]
    /// （它会把 `sqlite_mailbox` 清零）；**SQLite 装配必须继续使用本方法**以保留
    /// 共享具体句柄——若 SQLite 改用 `with_message_port`，`sqlite_mailbox` 会被清空，
    /// 桥接方法将拿不到具体 SQLite 句柄。
    pub fn with_message_store(
        mut self,
        store: std::sync::Arc<wxlike_message::MessageStore>,
    ) -> Self {
        self.message_store =
            Some(store.clone() as std::sync::Arc<dyn wxlike_message::MessageStorePort>);
        self.sqlite_mailbox = Some(store);
        self
    }

    /// W1c 方向 2：注入后端中立信箱端口（SQLite 或 PG）。
    ///
    /// 端口用于已 async 化的平台投影（未读 / 已读回执 / 频道 append·fetch /
    /// 话题 head_seq）。**注入端口时必须把 `sqlite_mailbox` 清零**：PG 模式下
    /// platform 不得再持有/写入 `open_with` 私开的 SQLite 句柄，否则桥接方法会
    /// 写进与 PG 端口无关的本地库形成裂脑（#652 CRITICAL 1）。
    ///
    /// 清零后，尚未进入 [`wxlike_message::MessageStorePort`] 的 SQLite 专属桥接方法
    /// （`recall_channel_message` / `conv_sync` / 成员快照同步 / 红包 ephemeral 等）
    /// 经 [`Self::message_store`] 得到 `None`：需要信箱的路径返回受控 `Mail` 不可用
    /// 错误，控制面语义允许跳过的路径安全跳过；server 组合根启动守卫默认对 PG
    /// fail-closed（见 `server/src/message_backend.rs`），显式 opt-in 仅用于受控的
    /// 部分 PG 联调。SQLite 装配请走 [`Self::with_message_store`] 以保留共享具体句柄。
    pub fn with_message_port(
        mut self,
        store: std::sync::Arc<dyn wxlike_message::MessageStorePort>,
    ) -> Self {
        self.message_store = Some(store);
        self.sqlite_mailbox = None;
        self
    }

    pub fn shared(self) -> PlatformState {
        Arc::new(self)
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    /// 测试专用：打开/关闭"扣款后、提交前"故障注入。
    ///
    /// 打开后，带幂等键的转账/红包事务在扣款成功后返回错误并整体回滚，
    /// 用于确定性地复现"进程在 commit 前崩溃"。默认 `false`，生产路径零影响。
    #[doc(hidden)]
    pub fn fault_inject_after_debit(&self, on: bool) {
        self.fault_after_debit
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// 测试专用：打开/关闭建群事务"提交前"故障注入（S-04 崩溃/中断重试回归）。
    ///
    /// 打开后，带幂等键的建群在群行与成员行写入后、幂等回执与提交前返回
    /// 错误并整体回滚，确定性复现"进程在 commit 前崩溃"。默认 `false`。
    #[doc(hidden)]
    pub fn fault_inject_group_create(&self, on: bool) {
        self.fault_after_group_create
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn options(&self) -> &PlatformOptions {
        &self.options
    }

    /// 读扩散信箱的**具体 SQLite** 句柄（频道时间线 / 弹幕不进时间线的断言面，
    /// 以及尚未进入 `MessageStorePort` 的 SQLite 专属操作）。
    ///
    /// 仅 SQLite 装配返回 `Some`：`open_with`/`in_memory_with` 默认创建，或经
    /// [`Self::with_message_store`] 注入共享实例。经 [`Self::with_message_port`]
    /// 注入后端中立端口（PG 装配）后本访问器返回 `None`——此时剩余桥接方法必须把
    /// `None` 当作受控不可用处理（返回 `Mail` 错误或按控制面语义跳过），由 server
    /// 启动守卫默认 fail-closed 兜底，不得在此处重新打开 SQLite。
    ///
    /// W1c 起新的 async 投影请用 [`Self::message_port`]；本访问器保留给
    /// 既有集成测试与 server 测试（`server/tests/mailbox_mirror.rs`）。
    pub fn message_store(&self) -> Option<&wxlike_message::MessageStore> {
        self.sqlite_mailbox.as_deref()
    }

    /// W1c：后端中立信箱端口（async）。平台已端口化的读/写走它。
    pub fn message_port(&self) -> Option<&std::sync::Arc<dyn wxlike_message::MessageStorePort>> {
        self.message_store.as_ref()
    }

    /// P4 风控引擎（server 的投递策略也会读它）。
    pub fn risk(&self) -> &wxlike_risk::RiskEngine {
        &self.risk
    }

    /// 审核管线。调用方拿锁后做一次判定即释放——判定是纯 CPU，不 await。
    pub(crate) fn moderation_pipeline(
        &self,
    ) -> std::sync::MutexGuard<'_, wxlike_moderation::Pipeline> {
        self.moderation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 管理端点令牌校验：未配置时一律拒绝（P6 adminx 之前不暴露管理面）。
    ///
    /// 用恒定时间比较，避免 `==` 短路带来的时序侧信道（#654 HIGH 7）；
    /// 长度不同也由比较函数在恒定时间内返回 false，不提前泄露长度。
    pub(crate) fn admin_ok(&self, presented: Option<&str>) -> bool {
        let Some(expected) = self.options.admin_token.as_deref() else {
            return false;
        };
        if expected.is_empty() {
            return false;
        }
        let Some(presented) = presented else {
            return false;
        };
        wxlike_core::secure::constant_time_eq(presented.as_bytes(), expected.as_bytes())
    }

    pub fn router(state: PlatformState) -> Router {
        Router::new()
            .merge(users::routes())
            .merge(friends::routes())
            .merge(groups::routes())
            .merge(media::routes())
            .merge(moments::routes())
            .merge(wallet::routes())
            .merge(keys::routes())
            .merge(devices::routes())
            .merge(favorites::routes())
            .merge(relations::routes())
            .merge(groups_admin::routes())
            .merge(identity_admin::routes())
            .merge(communities::routes())
            .merge(notification::routes())
            .merge(recovery::routes())
            .merge(sessions::routes())
            .merge(secret::routes())
            .merge(trust::routes())
            .merge(read::routes())
            .merge(conversations::routes())
            .merge(report::routes())
            .merge(reconcile::routes())
            .merge(live::routes())
            .merge(call::routes())
            .merge(call_signaling::routes())
            .merge(perms::routes())
            .merge(video_refs::routes())
            .merge(articles::routes())
            .merge(notes::routes())
            .merge(stickers::routes())
            .merge(video_feed::routes())
            .merge(content_index::routes())
            .merge(inbox::routes())
            .merge(status::routes())
            .merge(qr_login::routes())
            // G02-05（#114）：偏好 / 导出 / 注销
            .merge(account::routes())
            .route("/api/audit/self", get(audit_self))
            .with_state(state.clone())
            // 命令审计：带 `X-Wxlike-Command` 的请求各落一条（见 audit_mw）
            .layer(axum::middleware::from_fn_with_state(
                state.clone(),
                audit_mw::command_audit,
            ))
            // AR-5（#29）：写接口风控的声明式闸门，挂在最外层——
            // handler 不再各自记得调 risk_gate（见 risk_mw）
            .layer(axum::middleware::from_fn_with_state(state, risk_mw::gate))
    }

    /// Wires the hub (or a test recorder) that receives system envelopes.
    pub fn set_event_sink(&self, sink: Arc<dyn EventSink>) {
        let mut guard = self
            .sink
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(sink);
    }

    /// 装配 G02-09 设备侧联动句柄（断 WS/QUIC 泵）。由 `server` 在拿到
    /// hub 句柄后调用；未装配时治理断连事件只留痕。
    ///
    /// 与 [`Self::set_event_sink`] 同一模式：进程启动期一次性注入，之后只读。
    pub fn set_governance_sink(&self, sink: Arc<dyn GovernanceDeviceSink>) {
        self.governance.set_device_sink(Some(sink));
    }

    /// Best-effort push: a peer that cannot be reached must not roll back an
    /// already-committed relationship change, so delivery failures are logged
    /// and the caller's data stays committed.
    pub(crate) async fn emit(&self, env: Envelope) {
        let sink = {
            let guard = self
                .sink
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.clone()
        };
        if let Some(sink) = sink {
            if let Err(err) = sink.publish(env).await {
                eprintln!("[platform] system event publish failed: {err:#}");
            }
        }
    }
}

/// 举报建单的统一 HTTP 形状：201 + `{"report_id": ...}`。
/// 动态与视频两条举报路径只差前置可见性检查，响应不该各写一份。
pub(crate) fn report_created(
    ticket: &wxlike_report::Ticket,
) -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
    (
        axum::http::StatusCode::CREATED,
        axum::Json(serde_json::json!({ "report_id": ticket.id })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_message_port_clears_sqlite_mailbox_and_exposes_injected_port() {
        // #652 CRITICAL 1：注入后端中立端口（PG 装配）时必须清零 platform 私开的
        // sqlite_mailbox，避免桥接方法写进与 PG 端口无关的本地 SQLite 形成裂脑。
        let injected: std::sync::Arc<dyn wxlike_message::MessageStorePort> =
            std::sync::Arc::new(wxlike_message::MessageStore::open(None).expect("open mailbox"));
        let platform = Platform::open(None)
            .expect("open platform")
            .with_message_port(injected.clone());

        assert!(
            platform.message_store().is_none(),
            "with_message_port 后 message_store()（具体 SQLite 句柄）必须为 None"
        );
        let port = platform.message_port().expect("injected message port");
        assert!(
            std::sync::Arc::ptr_eq(port, &injected),
            "message_port() 必须就是注入的端口实例"
        );
    }

    #[test]
    fn with_message_store_keeps_concrete_handle_and_port_as_same_instance() {
        // SQLite 兼容 shim：具体句柄与端口必须同时保留且同源（共享实例语义不变）。
        let store = std::sync::Arc::new(
            wxlike_message::MessageStore::open(None).expect("open shared sqlite mailbox"),
        );
        let platform = Platform::open(None)
            .expect("open platform")
            .with_message_store(store.clone());

        assert!(
            platform.message_store().is_some(),
            "with_message_store shim 必须保留具体 SQLite 句柄"
        );
        let port = platform.message_port().expect("message port");
        let port_as_store = store.clone() as std::sync::Arc<dyn wxlike_message::MessageStorePort>;
        assert!(
            std::sync::Arc::ptr_eq(port, &port_as_store),
            "shim 注入的端口必须与具体 SQLite 句柄同源"
        );
    }

    #[test]
    fn password_hash_roundtrip_and_rejection() {
        let (salt, hash) = hash_password("s3cret", 100_000).unwrap();
        assert_ne!(hash, "s3cret");
        assert!(verify_password("s3cret", &salt, &hash, 100_000).unwrap());
        assert!(!verify_password("s3creu", &salt, &hash, 100_000).unwrap());
        // salt is per-call random, so identical passwords differ on the wire
        let (salt2, hash2) = hash_password("s3cret", 100_000).unwrap();
        assert_ne!(hash, hash2);
        assert_ne!(salt, salt2);
    }

    #[test]
    fn verify_rejects_malformed_stored_digest() {
        assert!(!verify_password("x", "00", "nothex", 1).unwrap());
    }

    #[test]
    fn token_is_unique_per_issue() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            assert!(seen.insert(random_hex(32)));
        }
        assert_eq!(seen.len(), 200);
    }

    #[test]
    fn validation_limits() {
        assert!(validate::name("").is_err());
        assert!(validate::name("   ").is_err());
        assert!(validate::name(&"a".repeat(10_000)).is_err());
        assert!(validate::password("").is_err());
        assert!(validate::name("alice").is_ok());
        // WP-01 A4: injection-shaped input is refused outright
        assert!(validate::name("'; DROP TABLE users;--").is_err());
        assert!(validate::name("ali\nce").is_err());
        assert!(validate::id("deadbeef").is_ok());
        assert!(validate::id("../../etc/passwd").is_err());
    }
}
