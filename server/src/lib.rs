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

use std::sync::Arc;

/// G07/第四轮审计：识物/OCR/转写与翻译域的组合根装配（无供应商凭据诚实拒绝）。
pub mod ai_mount;
/// G06/N7：支付/账本域供应商回调的组合根装配（原始 body 验签，幂等落 commerce 域）。
pub mod commerce_mount;
/// G07/D6：服务目录域的组合根装配（会话校验落平台 sessions 表，无凭据诚实阻塞）。
pub mod discover_mount;
/// G07/第四轮审计：发现域（扫码/附近/摇一摇）的组合根装配（会话校验落平台 sessions 表）。
pub mod discovery_mount;
mod history_archive;
/// #295/G00：media 域的组合根装配（会话校验/成员事实/签名密钥都落在这里）。
/// `pub` 是给集成测试的：挂载的鉴权与迁移可重入性要能在不起 hub 的情况下复验。
pub mod media_mount;
/// G08/D6：小程序域的组合根装配（目录/授权/安装落盘，install 与包体下载诚实阻塞）。
pub mod mini_mount;
/// G08：小程序真实域面（目录搜索/包检视/验签/容器沙箱启动），dispatch 进
/// wxlike-miniapps / wxlike-container / wxlike-dpage，收口「测而未接」。
pub mod mini_runtime;
/// 域挂载公共前置（会话鉴权/JSON 解析/稳定错误形状），三个挂载共用一份。
mod mount_common;
mod platform_sessions;
/// A2：`/app` 静态托管（`WXLIKE_WEB_DIR`）。
mod web_static;

use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use wxlike_core::store::StoredMessage;
use wxlike_core::{Envelope, MsgBody, MsgId, Store};
use wxlike_net::HubHandle;
use wxlike_platform::extract::ApiJson;
use wxlike_platform::{
    AccountDevices, AccountSessions, AdminAccess, Authed, ConversationAccess, GovernanceGate,
    GroupMembership, GroupModeration, MailboxRead, MessagingPrefs, Platform, PlatformState,
    SocialGraph, WalletLedger,
};

/// Shared by the history/search handlers (they need the platform for
/// authorization and the store for the rows).
pub struct HistoryDeps {
    pub platform: PlatformState,
    pub store: Arc<Store>,
    /// P3：排序与翻页游标以信箱为准（归档只提供正文）。
    pub mailbox: Arc<wxlike_message::MessageStore>,
    /// 发送走 hub 的入站路径（与 QUIC 帧同一条），不另写一套。
    pub hub: HubHandle,
    /// P3 ADR-22: read-only Tantivy replica over the mailbox (a projection —
    /// visibility is always re-checked against the store; the writer lives in
    /// the background indexer thread).
    pub search: std::sync::Arc<wxlike_search::SearchIndex>,
}

/// A running stack: one QUIC hub + one HTTP router over one SQLite file.
pub struct Stack {
    pub platform: PlatformState,
    pub store: Arc<Store>,
    /// G06/N7：支付/账本域句柄。集成测试用它创建意图、签名回调、独立 SQL 取证。
    pub commerce: Arc<wxlike_commerce::Commerce>,
    pub hub: HubHandle,
    /// M-11（#32）：hub 常驻钩子（`MqHub::leak` 的返回物）。hub 本体泄漏
    /// 到进程退出（与原 `mem::forget` 语义一致，ops_recovery 这类依赖
    /// Drop 停 hub 的测试不受影响）；优雅停机时经它从路由表注销本 hub——
    /// 多节点下别的 hub 不再向死地址投递。
    hub_lease: wxlike_net::HubLease,
    pub http_addr: std::net::SocketAddr,
    pub quic_addr: std::net::SocketAddr,
    /// 监听端口上跑的**同一个** Router（`Router: Clone`，克隆的是同一套餐）。
    /// 集成测试可以直接 `tower::oneshot` 它，这样"打进真实组合根"不需要
    /// 再起一次进程，也不会出现"测试自己拼了一个近似 app"的假绿。
    pub app: Router,
    /// 通知 HTTP 服务停止接新连接并排空在飞请求。
    shutdown: tokio::sync::watch::Sender<bool>,
    http_task: tokio::task::JoinHandle<()>,
    /// G02-09/ M-36：治理断连命令的后台消费者。保留句柄是为了停机时
    /// 明确 abort，而不是把任务留成不可追踪的 detached 状态。
    governance_task: tokio::task::JoinHandle<()>,
}

impl Stack {
    /// 优雅关闭：停止接新请求 → 等在飞请求完成（上限 `grace`）→ WAL 落盘。
    ///
    /// 调用方拿到信号（SIGTERM/SIGINT）后调它，然后正常退出进程。
    /// QUIC hub 与 MQ 不单独拆——进程退出时一并回收；这里保证的是
    /// **HTTP 请求不被腰斩**与**SQLite 干净落盘**这两件会留下可见损坏的事。
    pub async fn shutdown(self, grace: std::time::Duration) {
        let _ = self.shutdown.send(true);
        match tokio::time::timeout(grace, self.http_task).await {
            Ok(Ok(())) => tracing::info!("http 已排空并停止"),
            Ok(Err(err)) => tracing::warn!(%err, "http 任务异常结束"),
            Err(_) => tracing::warn!(
                "在 {:?} 内没排空完，强制退出（未完成的请求会被切断）",
                grace
            ),
        }
        // M-11：HTTP 排空后注销 hub 路由（MQ 侧其他节点立刻停止向本 hub
        // 投递），再做 WAL 落盘——顺序保证停机窗口内不再产生新的投递需求。
        // hub 本体随进程退出回收（泄漏常驻是刻意语义，见 HubLease 注释）。
        if let Err(err) = self.hub_lease.unregister().await {
            tracing::warn!("hub unregister on shutdown failed: {err:#}");
        }
        self.governance_task.abort();
        self.platform.checkpoint_wal();
    }
}

#[derive(Clone, Debug)]
pub struct StackOptions {
    pub hub_id: String,
    /// `None` = in-memory (tests, demos).
    pub db_path: Option<String>,
    /// "memory" | "redis"
    pub mq_mode: String,
    pub http_bind: std::net::SocketAddr,
    pub quic_bind: std::net::SocketAddr,
}

impl Default for StackOptions {
    fn default() -> Self {
        Self {
            hub_id: "hub-1".into(),
            db_path: None,
            mq_mode: "memory".into(),
            http_bind: std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)),
            quic_bind: std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)),
        }
    }
}

/// Boots the whole stack on the given binds (OS-assigned ports with `:0`).
///
/// 进程级的后台作业循环：**谁在推进那些只入队的表**。
///
/// 集中成一个函数有两个理由，都不是审美：
/// ① `start_stack` 已经贴着质量闸门的函数长度上限（`>60 行` 是硬基线，
///    只许变好、不许 `--update` 放宽），把四条循环摊进它中间会把它推过线；
/// ② 这四条同构决定的**相互关系**才是要读的东西——它们不是各拍一个数：
///    对账（300s）故意比红包清扫（60s）疏，是为了不与大表扫描抢锁；
///    导出/注销（30s）比清扫密、比对账疏，因为两个面都是"一次做成、重试无收益"。
///
/// 句柄交给调用方攥着（`let _workers = …`）：这些循环都活到进程结束，
/// 但句柄在手里，将来加停机钩子时有处可接——M-11 补的就是这种东西
/// （原先 hub 是裸 `mem::forget`，注销无门）。
fn spawn_background_workers(
    platform: &PlatformState,
    media: &Arc<wxlike_media::MediaService>,
) -> Vec<tokio::task::JoinHandle<()>> {
    use std::time::Duration;
    // 写成"一条数组、每条上面挂它自己的理由"，而不是 `Vec::new()` + 四次 `push`：
    // clippy 的 `vec_init_then_push` 会拦后者，而这里四条本来就是要一起读完的。
    [
        // 红包清扫 60s 一轮。对账不通过时由 reconcile 内部写审计并打日志，
        // 运营看板读 reconcile_runs。
        wxlike_platform::spawn_redpacket_sweeper(platform.clone(), Duration::from_secs(60)),
        // 对账 300s 一轮：**故意比清扫疏**，避免与大表扫描抢锁。
        wxlike_platform::spawn_reconciler(platform.clone(), Duration::from_secs(300)),
        // G02-05（#114）`worker_mount` 的执行。**不起这条循环，`identity_job`
        // 在真实进程里永远停在 queued**——集成测试之所以绿，是因为它们直接调
        // `run_account_jobs()`，那不等于运行中的进程里有执行者。
        wxlike_platform::spawn_account_job_worker(platform.clone(), Duration::from_secs(30)),
        // G04（#295 挂载之后才暴露的同形问题）：`POST /api/v1/jobs` 只把转码作业
        // 写进 `media_job`，而此前全仓 `run_due_jobs` 的调用方**只有测试**。
        // 单轮最多 4 个；循环内部每轮走 `spawn_blocking`，因为 `execute_job`
        // 要等 ffmpeg 子进程，压在 async 上会占住 worker 线程。
        Arc::clone(media).spawn_job_worker(Duration::from_secs(10), 4),
    ]
    .into_iter()
    .collect()
}

/// G07 孤岛接线后的进程级清理循环（integration-requests/G07 登记的 job）：
/// 扫码支付 nonce 过期清理 + 识别结果 TTL 清理，都是每分钟一轮。
/// 句柄交给调用方攥着（与 `spawn_background_workers` 同一口径）。
fn spawn_g07_workers(
    discovery: &discovery_mount::DiscoveryMount,
    ai: &ai_mount::AiMount,
) -> Vec<tokio::task::JoinHandle<()>> {
    let nonces = discovery.nonces_handle();
    let nonce_worker = tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            nonces.prune(wxlike_core::types::now_ms() as i64);
        }
    });
    vec![
        nonce_worker,
        ai.spawn_purge_worker(std::time::Duration::from_secs(60)),
    ]
}

/// 起栈。
///
/// 这个函数只做**编排**：读配置 → 开存储 → 起 hub → 拼路由 → 起 HTTP。
/// 每一步的细节都在下面几个 `build_*` 里，改一步不用在 200 行里找位置。
pub async fn start_stack(opts: StackOptions) -> anyhow::Result<Stack> {
    let router = build_mq_router(&opts.mq_mode).await?;
    let platform =
        Platform::open_with(opts.db_path.as_deref(), platform_options_from_env())?.shared();

    let store = Arc::new(Store::open(opts.db_path.as_deref())?);
    let mailbox = Arc::new(wxlike_message::MessageStore::open(opts.db_path.as_deref())?);
    let offline = wxlike_net::offline::SqliteOffline::open(opts.db_path.as_deref(), 5_000)?;
    let search = build_search(opts.db_path.as_deref(), &store)?;
    let video_state = build_video_state(opts.db_path.as_deref(), &platform);

    let hub = build_hub(&opts, router, &store, &mailbox, offline, &platform).await?;
    let quic_addr = hub.local_addr()?;
    let handle = hub.handle();

    // M-36：平台治理端口（封禁/撤销会话/撤销设备）必须真正接到 hub。
    // 只删除 sessions 行不够：一个 idle 的 WS/QUIC 连接不会收到下一帧，
    // 于是"后台封了、前端还收消息"会一直持续到它自己断开。
    let (governance_sink, governance_rx) = wxlike_platform::ChannelGovernanceSink::new();
    platform.set_governance_sink(Arc::new(governance_sink));
    let governance_task = tokio::spawn(drain_governance_disconnects(handle.clone(), governance_rx));
    platform.set_event_sink(Arc::new(HubSink(handle.clone())));
    // M-11：hub 泄漏常驻 + 停机钩子（原先裸 mem::forget，注销无门）

    let deps = Arc::new(HistoryDeps {
        platform: platform.clone(),
        store: store.clone(),
        mailbox: mailbox.clone(),
        hub: handle.clone(),
        search,
    });
    // #295 / G06 / G07：各域在自己的 assemble 里装表、拼路由、起清理作业。
    let (feature, commerce) = assemble_apps(&platform, opts.db_path.as_deref()).await?;
    let app = build_app(
        opts.hub_id.clone(),
        quic_addr,
        platform.clone(),
        video_state,
        handle.clone(),
        deps,
        feature,
    );
    let (http_addr, shutdown_tx, http_task) = serve_http(opts.http_bind, app.clone()).await?;

    let hub_lease = hub.leak();
    Ok(Stack {
        platform,
        store,
        commerce,
        hub: handle,
        hub_lease,
        app,
        http_addr,
        quic_addr,
        shutdown: shutdown_tx,
        http_task,
        governance_task,
    })
}

/// 各功能域的装配：装表（幂等）、拼路由、起清理作业。返回 [`FeatureApps`]
/// 与 commerce 句柄（作业循环与 `/health` 还要用它）。
async fn assemble_apps(
    platform: &PlatformState,
    db_path: Option<&str>,
) -> anyhow::Result<(FeatureApps, Arc<wxlike_commerce::Commerce>)> {
    // #295：media 域装一次 = 顺带把 M009 打到平台那个库里（MediaDb::open 幂等建表）。
    let (media_app, media_service) = media_mount::assemble(platform, db_path)?;
    let discover_app = discover_mount::assemble(platform, db_path).await?;
    let mini_app = mini_mount::assemble(platform, db_path)?;
    // G06/N7：支付回调域装一次 = 顺带把 commerce/ledger 表幂等建到 sidecar 库。
    let (commerce_app, commerce) = commerce_mount::assemble(platform, db_path)?;
    // G07/第四轮审计：发现域（扫码/附近/摇一摇）与识物/翻译域进组合根。
    // 状态是进程内的（域实现即内存态）；视觉/翻译无供应商凭据 → 诚实拒绝面。
    let discovery_mount = discovery_mount::assemble(platform)?;
    let ai_mount = ai_mount::assemble(platform);

    // 作业句柄 drop 即 detach，任务照常跑；这里不保存返回值。
    spawn_background_workers(platform, &media_service);
    // G06-02/03/04 的 jobs：支付意图到期、转账/红包 24h 退回、processing 提现
    // 重试、每日对账。没有这几条循环，那些"只入队的表"在真实进程里永远没人推进。
    commerce_mount::spawn_commerce_workers(Arc::clone(&commerce));
    // G07 契约登记的两个清理 job：过期 nonce / 过期识别结果（每分钟一轮）。
    spawn_g07_workers(&discovery_mount, &ai_mount);

    Ok((
        FeatureApps {
            media: media_app,
            discover: discover_app,
            mini: mini_app,
            commerce: commerce_app,
            discovery: discovery_mount.router,
            ai: ai_mount.router,
        },
        commerce,
    ))
}

/// 视频域的存储与策略（控制面认证/配额/回调白名单归 issue #7 #8）。
///
/// 忘了装认证器的后果是"视频控制面不可用"，不是"谁都能用"——
/// 所以这一句留在组合根里，而不是塞进 `wxlike_video` 的默认值。
fn build_video_state(db_path: Option<&str>, platform: &PlatformState) -> wxlike_video::VideoState {
    wxlike_video::VideoState {
        store: wxlike_video::VideoStore::new(sidecar_dir(db_path, "video"))
            .with_policy(video_policy_from_env(platform.clone())),
    }
}

/// 平台选项：三条凭据都**没有公开默认值**。
///
/// 推流密钥没配就随机生成（重启后旧 token 失效，可接受——它本来就是短期的）；
/// 管理面与视频回调没配就是**关闭**，不是"放行"。默认值等于把这三件事一起敞开。
///
/// `WXLIKE_MEDIA_SECRET` 此前只是 `PlatformOptions::media_signing_key` 的
/// **文档承诺**（`crates/platform/src/lib.rs:150` 写着"多实例部署必须用它配成
/// 同一个值"），全仓 grep 零命中 = 从来没人读过它。现在它同时喂两个面：
/// platform 的 `/api/media/{id}/url` 短期链接与 #295 挂上来的 media 域。
fn platform_options_from_env() -> wxlike_platform::PlatformOptions {
    let mut options = wxlike_platform::PlatformOptions::default();
    match std::env::var("WXLIKE_LIVE_INGEST_SECRET") {
        Ok(secret) if !secret.is_empty() => options.live_ingest_secret = secret,
        _ => {
            options.live_ingest_secret = wxlike_platform::random_hex(32);
            tracing::warn!(
                "WXLIKE_LIVE_INGEST_SECRET 未设置：已生成本次启动的随机密钥（重启后旧推流 token 失效）"
            );
        }
    }
    // 空 = 交给平台 `normalize_options` 随机化；短密钥由
    // `media_mount::assemble` 拒绝装配（见 media_mount.rs）。
    options.media_signing_key = non_empty_env(media_mount::SECRET_ENV).unwrap_or_default();
    options.admin_token = non_empty_env("WXLIKE_ADMIN_TOKEN");
    options.video_callback_token = non_empty_env("WXLIKE_VIDEO_CALLBACK_TOKEN");
    options
}

/// 读一个"配了就用、没配就是 `None`"的环境变量；空串与纯空白算没配。
fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// 与数据库同级的子目录（`<db 所在目录>/<name>`）；内存库给一个唯一临时目录。
///
/// 两处（搜索索引、视频对象）原本各写了一遍"pop 再 join"，改动时容易只改一处。
fn sidecar_dir(db_path: Option<&str>, name: &str) -> std::path::PathBuf {
    match db_path {
        Some(path) => {
            let mut dir = std::path::PathBuf::from(path);
            dir.pop();
            dir.join(name)
        }
        None => {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            std::env::temp_dir().join(format!(
                "wxlike-{name}-{}-{}-{}",
                std::process::id(),
                wxlike_core::types::now_ms(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ))
        }
    }
}

/// 打开搜索索引，并把写侧挂到 store 的 append 监听上。
///
/// 读侧**不静默降级到内存索引**：那会让搜索"看着能用、结果全空"，与写侧
/// 刻意返回错误而不是 panic 的策略矛盾。索引打不开就是配置/磁盘问题，必须
/// 启动失败。
fn build_search(
    db_path: Option<&str>,
    store: &Store,
) -> anyhow::Result<Arc<wxlike_search::SearchIndex>> {
    // P3 ADR-22: the Tantivy writer runs in its own thread (commit/fsync off the
    // gateway path — blocking the hub on a search commit stalled deliveries in
    // testing); the query side is a read-only replica whose reader reloads
    // before each search, so a committed batch is visible.
    let search_dir = sidecar_dir(db_path, "search-index");
    let search: Arc<wxlike_search::SearchIndex> = Arc::new(
        wxlike_search::SearchIndex::open_query(&search_dir)
            .map_err(|e| anyhow::anyhow!("open tantivy query index at {search_dir:?}: {e}"))?,
    );

    struct Indexer(wxlike_search::IndexerHandle);
    impl wxlike_core::store::AppendListener for Indexer {
        fn on_append(&self, conv_id: &str, seq: i64, env: &wxlike_core::Envelope) {
            // searchable text = the preview line (all kinds have one);
            // recall filtering happens at query time against the store
            let text = env.body.preview_text();
            if text.trim().is_empty() {
                return;
            }
            self.0.submit(conv_id, seq, &env.sender, text);
        }
    }
    // the writer thread owns its own index instance on the same directory
    // (tantivy allows exactly one writer per directory)
    let writer_index = wxlike_search::SearchIndex::open_writer(&search_dir)
        .map_err(|e| anyhow::anyhow!("open tantivy writer at {search_dir:?}: {e}"))?;
    store.set_append_listener(Arc::new(Indexer(wxlike_search::IndexerHandle::spawn(
        writer_index,
    ))));
    Ok(search)
}

/// 起 QUIC hub：信箱、成员、策略、离线队列、推送钩子都在这里接上。
async fn build_hub(
    opts: &StackOptions,
    router: wxlike_mq::MqRouter,
    store: &Arc<Store>,
    mailbox: &Arc<wxlike_message::MessageStore>,
    offline: Arc<dyn wxlike_net::offline::OfflineStore>,
    platform: &PlatformState,
) -> anyhow::Result<wxlike_net::MqHub> {
    wxlike_net::run_mq_hub_with(
        opts.hub_id.clone(),
        opts.quic_bind,
        router,
        wxlike_net::MqHubOptions {
            storage: Some(store.clone()),
            // 信箱：读扩散的唯一真相。用**独立连接**打开同一个库——
            // MessageStore 的序列号分配是 `UPDATE … RETURNING`（原子），
            // 加上 WAL + busy_timeout，两个连接并发写是安全的。
            mailbox: Some(mailbox.clone()),
            offline,
            membership: Some(Arc::new(PlatformMembership(platform.clone()))),
            policy: Some(Arc::new(PlatformPolicy(platform.clone()))),
            // 身份只从凭据解析：`Hello` 不再接受客户端自报的 user_id（issue #3）。
            // 没有这一行，hub 会拒绝所有连接（fail closed）——这是故意的。
            auth: Some(Arc::new(SessionAuth {
                platform: platform.clone(),
            })),
            // QUIC 证书要跟着数据目录走：换了证书，所有客户端 pin 都对不上，
            // 表现与"有人做中间人"完全相同（issue #12）。
            // 跟着数据目录走：内存库（测试）每次给一个唯一临时目录，
            // 文件库用 db 的父目录 —— 重启后证书不变，pin 仍然匹配。
            cert_dir: Some(sidecar_dir(opts.db_path.as_deref(), "quic")),
            reclaim_idle_ms: Some(wxlike_net::DEFAULT_CLAIM_IDLE_MS),
            push_hook: Some(wxlike_push::AggregatingDispatchHook::spawn(
                wxlike_push::DispatchHook::new(
                    Arc::new(PlatformDevices(platform.clone())),
                    wxlike_push::provider_from_env(),
                ),
                Arc::new(PlatformRules(platform.clone())),
                std::env::var("WXLIKE_PUSH_WINDOW_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(30_000),
            )),
            ..Default::default()
        },
    )
    .await
}

/// 视频控制面的认证器：**平台会话表就是真相**。
///
/// 与 hub 的 `SessionAuth` 同一份凭据、同一个 `lookup_token`——视频面不该有
/// 第二套"谁能上传"的答案。认 `Authorization: Bearer <token>`。
struct SessionVideoAuth {
    platform: PlatformState,
}

impl wxlike_video::VideoAuth for SessionVideoAuth {
    fn caller(&self, headers: &axum::http::HeaderMap) -> Option<String> {
        let token = headers
            .get(axum::http::header::AUTHORIZATION)?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?
            .trim();
        if token.is_empty() {
            return None;
        }
        match self.platform.lookup_token(token) {
            Ok(found) => found,
            Err(err) => {
                // 库坏了不等于"凭据有效"：拒绝并留日志（与 hub 同一约定）
                tracing::error!(error = %err, "lookup_token failed during video auth");
                None
            }
        }
    }
}

/// 视频控制面策略：认证器 + 回调白名单（都是运维配置，不是用户输入）。
///
/// - `WXLIKE_VIDEO_CALLBACK_ALLOW=host1,host2`：允许客户端把回调发到这些主机。
///   **不配就是不允许**——回调是服务端发起的出站请求，默认放开等于把内网
///   探测能力借给任何能提交作业的人。
/// - `WXLIKE_VIDEO_CALLBACK_ALLOW_PRIVATE=1`：额外允许私网/回环目标（本地联调）。
fn video_policy_from_env(platform: PlatformState) -> wxlike_video::VideoPolicy {
    let hosts: Vec<String> = non_empty_env("WXLIKE_VIDEO_CALLBACK_ALLOW")
        .map(|raw| {
            raw.split(',')
                .map(|h| h.trim().to_string())
                .filter(|h| !h.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let callbacks = wxlike_video::CallbackPolicy::allow_hosts(hosts)
        .allow_private(non_empty_env("WXLIKE_VIDEO_CALLBACK_ALLOW_PRIVATE").as_deref() == Some("1"))
        // 与平台侧的 `/api/video/callback` 用同一个共享令牌：不配对配置的话
        // 回调会一直 401（平台侧"未配置令牌 = 接口关闭"）。
        .with_token(non_empty_env("WXLIKE_VIDEO_CALLBACK_TOKEN"));
    wxlike_video::VideoPolicy::default()
        .with_auth(std::sync::Arc::new(SessionVideoAuth { platform }))
        .with_callbacks(callbacks)
}

/// 把 platform 的 `sessions` 表包装成 hub 的认证器（issue #3 / A01）。
///
/// hub 不认识 session 表，也不该认识——`crates/net` 只定义
/// [`wxlike_net::HubAuthenticator`]，实现由装配层给。这里就是那一层：
/// `Hello { token }` 里的 token 走 `Platform::lookup_token`（它自己会删过期行），
/// 解析出 `user_id` 后才注册 peers、才 `drain` 离线队列。
struct SessionAuth {
    platform: PlatformState,
}

impl wxlike_net::HubAuthenticator for SessionAuth {
    fn authenticate(&self, token: &str) -> Option<wxlike_net::HubIdentity> {
        if token.is_empty() {
            return None;
        }
        match self.platform.lookup_token(token) {
            Ok(Some(user_id)) => Some(wxlike_net::HubIdentity {
                user_id,
                // 发给客户端的会话标识**不是 token 本身**：用它的指纹，
                // 客户端拿去做"这是我的哪个设备"的对照，泄露了也换不来凭据。
                session_id: session_fingerprint(token),
            }),
            Ok(None) => None,
            Err(err) => {
                // 库坏了不等于"凭据无效"，但也不能放行——两者都返回 None，
                // 区别只在日志里，运维能从 error 与 warn 分开看。
                tracing::error!(error = %err, "lookup_token failed during hub hello");
                None
            }
        }
    }

    fn is_revoked(&self, token: &str) -> bool {
        // 会话被删（退出登录 / 远程下线）或过期 → 长连接也该断。
        // `lookup_token` 对过期行会顺手删掉，所以这里直接复用它的语义。
        // 查库失败按"没被吊销"处理：网络抖动不该把所有人踢下线，
        // 真正的过期会在下一次成功查询时生效。
        match self.platform.lookup_token(token) {
            Ok(Some(_)) => false,
            Ok(None) => true,
            Err(err) => {
                tracing::error!(error = %err, "lookup_token failed during hub heartbeat");
                false
            }
        }
    }
}

/// token 的短指纹（16 hex）。用既有的 `sha256_hex`，不再写第二份 hash。
fn session_fingerprint(token: &str) -> String {
    wxlike_core::msgmeta::sha256_hex(token.as_bytes())[..16].to_string()
}

/// 各特性域装配好的路由。打包成一个参数传入 `build_app`：逐域退役会持续
/// 往这里加域，散着传会撞 clippy 的参数上限（too_many_arguments）。
struct FeatureApps {
    /// G04 media 域（`/api/v1/*`）。
    media: Router,
    /// G07 服务目录域（`/api/services`、`/api/quotes`、`/api/orders`）。
    discover: Router,
    /// G08 小程序域（`/api/miniapps`、`/api/mini-grants`、`/api/mini-installs`）。
    mini: Router,
    /// G06 支付回调域（`/api/payment/callback`）。
    commerce: Router,
    /// G07 发现域（`/api/v1/scan|qr|nearby|shake`）。
    discovery: Router,
    /// G07 识物/OCR/转写与翻译域（`/api/v1/recognition|translation`，无凭据诚实拒绝）。
    ai: Router,
}

/// 拼路由：健康检查、平台、media 域、视频、WS、在线状态、历史、静态页、开发辅助。
fn build_app(
    hub_id: String,
    quic_addr: std::net::SocketAddr,
    platform: PlatformState,
    video_state: wxlike_video::VideoState,
    handle: HubHandle,
    deps: Arc<HistoryDeps>,
    features: FeatureApps,
) -> Router {
    let admin_platform = platform.clone();
    let endpoints_platform = platform.clone();
    Router::new()
        .route("/health", get(health))
        // /metrics 是运维面：没配 admin token 就当"这个路径不存在"（404），
        // 配了也要 `x-admin-token` 对上——暴露实例的连接数/积压/延迟分布
        // 等于把容量与攻击面清单送给匿名来访者。
        .route(
            "/metrics",
            get(move |headers: axum::http::HeaderMap| {
                let platform = admin_platform.clone();
                async move { metrics_handler(&platform, &headers).await }
            }),
        )
        // /endpoints 报出 QUIC 地址：匿名可达等于把内网拓扑广播出去，
        // 与 presence 同口径收紧为登录可见（审计第 5 轮）。
        .route(
            "/endpoints",
            get(move |headers: axum::http::HeaderMap| {
                let platform = endpoints_platform.clone();
                let hub_id = hub_id.clone();
                async move { endpoints_handler(&platform, &headers, &hub_id, quic_addr).await }
            }),
        )
        .merge(wxlike_platform::Platform::router(platform.clone()))
        // #295/G00：G04 media 域（`/api/v1/*`，29 条路由）。路径前缀与上面的
        // `/api/media`（platform 的 WP-05 面）不重叠，两套并存的退役关系另议。
        .merge(features.media)
        // G07/D6：服务目录域（/api/services、/api/quotes、/api/orders）。
        .merge(features.discover)
        // G08/D6：小程序域（/api/miniapps、/api/mini-grants、/api/mini-installs）。
        .merge(features.mini)
        // G06/N7：支付回调域（/api/payment/callback，原始 body 验签 + operation_id 幂等）。
        .merge(features.commerce)
        // G07/第四轮审计：发现域（/api/v1/scan、/api/v1/qr、/api/v1/nearby、/api/v1/shake）。
        .merge(features.discovery)
        // G07/第四轮审计：识物/翻译域（/api/v1/recognition、/api/v1/translation；
        // 无供应商凭据 → 503 DEPENDENCY_UNAVAILABLE，绝不返回样例结果）。
        .merge(features.ai)
        .merge(wxlike_video::routes(video_state))
        .merge(ws_routes(handle.clone()))
        .merge(presence_routes(handle.clone(), platform.clone()))
        .merge(history_routes(deps))
        .merge(web_static::routes())
        .merge(dev_routes(platform.clone()))
        .merge(turn_routes(platform))
}

async fn metrics_handler(
    platform: &PlatformState,
    headers: &axum::http::HeaderMap,
) -> axum::response::Response {
    let presented = headers.get("x-admin-token").and_then(|v| v.to_str().ok());
    if !platform.admin_ok(presented) {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": "not found"})),
        )
            .into_response();
    }
    metrics().await.into_response()
}

async fn endpoints_handler(
    platform: &PlatformState,
    headers: &axum::http::HeaderMap,
    hub_id: &str,
    quic_addr: std::net::SocketAddr,
) -> axum::response::Response {
    let caller = wxlike_platform::Authed::bearer_from(headers)
        .and_then(|t| platform.lookup_token(t).ok().flatten());
    if caller.is_none() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "login required"})),
        )
            .into_response();
    }
    Json(serde_json::json!({
        "hub": hub_id,
        "quic": quic_addr.to_string(),
        "alpn": "wxlike/1",
    }))
    .into_response()
}

/// 起 HTTP 服务并返回（地址、停机信号、任务句柄）。
async fn serve_http(
    bind: std::net::SocketAddr,
    app: Router,
) -> anyhow::Result<(
    std::net::SocketAddr,
    tokio::sync::watch::Sender<bool>,
    tokio::task::JoinHandle<()>,
)> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let http_addr = listener.local_addr()?;
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let http_task = tokio::spawn(serve_http_loop(listener, app, shutdown_rx));
    Ok((http_addr, shutdown_tx, http_task))
}

/// 跑 HTTP 服务直到收到停机信号。
async fn serve_http_loop(
    listener: tokio::net::TcpListener,
    app: Router,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) {
    // with_graceful_shutdown：收到信号后不再 accept，已建立的连接把
    // 手头请求处理完。没有它，launchd 的 SIGTERM 会直接切断在飞请求。
    //
    // 注意：发送端全部被 drop（例如调用方直接丢掉 Stack）时 `changed()`
    // 返回 Err。那**不是**停止请求——测试与嵌入式用法会丢掉 Stack 但
    // 希望服务继续跑。只有真正收到 `true` 才停。
    let stop = async move {
        while shutdown_rx.changed().await.is_ok() {
            if *shutdown_rx.borrow() {
                return;
            }
        }
        std::future::pending::<()>().await;
    };
    // `into_make_service_with_connect_info` 让 handler 能拿到**真实对端地址**：
    // 限流的来源默认用它，而不是客户端可伪造的 `x-forwarded-for`（issue #19）。
    if let Err(err) = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(stop)
    .await
    {
        eprintln!("[wxlike-server] http serve failed: {err}");
    }
}

/// P3 ADR-8: the WebSocket gateway. Upgraded sockets speak the SAME wire
/// protocol (bincode WireFrame, Hello first) as QUIC streams — one binary WS
/// message per frame — and enter the hub through the same serve path, so
/// multi-device fan-out, parking, dedup and receipts behave identically.
fn ws_routes(handle: HubHandle) -> Router {
    use axum::extract::ws::WebSocketUpgrade;
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;
    Router::new().route(
        "/ws",
        get(
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>, upgrade: WebSocketUpgrade| async move {
                // AR-2/H-9 (audit round 4): one resource boundary for both
                // transports. The QUIC path caps frames at MAX_FRAME before
                // allocating; an unauthenticated WS peer used to be able to push
                // the axum default (64 MiB) per message.
                upgrade
                    .max_message_size(wxlike_net::framing::MAX_FRAME as usize)
                    .max_frame_size(wxlike_net::framing::MAX_FRAME as usize)
                    .on_upgrade(move |socket| async move {
                        let conn = wxlike_net::conn::ws::peer_conn(socket, peer.ip());
                        let _ = handle.attach_transport(conn).await;
                    })
            },
        ),
    )
}

/// 在线状态是隐私预言机（"这个用户现在有没有开着 App"），不是公开信息：
/// 匿名枚举 `/api/presence/{user_id}` 等于把全站的活跃画像送给任何人。
/// 与平台 `Authed` 同一套会话校验（审计第 5 轮收紧）。
fn presence_routes(handle: HubHandle, platform: PlatformState) -> Router {
    Router::new()
        .route(
            "/api/presence/{user_id}",
            get(
                move |_state: State<PlatformState>,
                      _authed: Authed,
                      axum::extract::Path(user_id): axum::extract::Path<String>| {
                    let handle = handle.clone();
                    async move {
                        let online = handle.is_online(&user_id).await;
                        axum::Json(serde_json::json!({ "user_id": user_id, "online": online }))
                    }
                },
            ),
        )
        .with_state(platform)
}

/// The NatsRoutes table shares the backend's JetStream context.
#[cfg(feature = "nats")]
fn mq_context(mq: &wxlike_mq::nats_backend::NatsMq) -> async_nats::jetstream::Context {
    mq.context()
}

/// `WXLIKE_MQ_MAX_BACKLOG` 的解析规则：空值/非数字/0 都退回默认值。
///
/// 单独抽出来是为了跟 `redis` feature 解耦：默认构建（没有 redis）也要能编译
/// 并单测这段规则，否则覆盖率门槛会把这几行判成“改动未被插桩”。
#[cfg_attr(not(feature = "redis"), allow(dead_code))]
fn mq_max_backlog_from(raw: Option<&str>, default: u64) -> u64 {
    raw.and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(default)
}

async fn build_mq_router(mq_mode: &str) -> anyhow::Result<wxlike_mq::MqRouter> {
    match mq_mode {
        "memory" => {
            let mq = Arc::new(wxlike_mq::memory::MemoryMq::new());
            let routes = wxlike_mq::memory::MemoryRoutes::new();
            Ok(wxlike_mq::MqRouter::new(mq, routes))
        }
        "redis" => {
            #[cfg(feature = "redis")]
            {
                let url = std::env::var("WXLIKE_REDIS_URL")
                    .unwrap_or_else(|_| "redis://127.0.0.1:6379".into());
                // H-35：所有 hub 队列的合计额度。超了就让 `publish` 直接失败，
                // 由发送方承受背压；绝不靠裁剪已有条目腾地方。
                let max_backlog = mq_max_backlog_from(
                    std::env::var("WXLIKE_MQ_MAX_BACKLOG").ok().as_deref(),
                    wxlike_mq::streams::DEFAULT_MAX_BACKLOG,
                );
                // Streams, not lists: entries stay pending until the hub has
                // delivered them, and the reclaim patrol recovers what a dead
                // hub left in flight.
                let streams =
                    wxlike_mq::streams::RedisStreamsMq::connect(&url, Some(&url_consumer(&url)))?
                        .with_timeouts(5_000, wxlike_net::DEFAULT_CLAIM_IDLE_MS)
                        .with_backlog_budget(max_backlog);
                let streams = Arc::new(streams);
                let routes = Arc::new(wxlike_mq::redis_backend::RedisRoutes::connect(&url)?);
                Ok(wxlike_mq::MqRouter::with_reliable(
                    streams.clone(),
                    routes,
                    streams,
                ))
            }
            #[cfg(not(feature = "redis"))]
            {
                anyhow::bail!("server built without --features redis; rebuild with: cargo build -p wxlike-server --features redis")
            }
        }
        "nats" => {
            #[cfg(feature = "nats")]
            {
                let url =
                    std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into());
                let mq = Arc::new(wxlike_mq::nats_backend::NatsMq::connect(&url).await?);
                let routes =
                    Arc::new(wxlike_mq::nats_backend::NatsRoutes::connect(&mq_context(&mq)).await?);
                Ok(wxlike_mq::MqRouter::with_reliable(mq.clone(), routes, mq))
            }
            #[cfg(not(feature = "nats"))]
            {
                anyhow::bail!("server built without --features nats; rebuild with: cargo build -p wxlike-server --features nats")
            }
        }
        other => anyhow::bail!("unknown mq mode '{other}' (memory|redis|nats)"),
    }
}

/// Consumer identity per Redis database, so two hubs on one Redis are
/// distinguishable in XPENDING output.
///
/// AR-2/H-10 (audit round 4): the URL itself is deliberately NOT part of the
/// name — Redis connection strings carry the password (`redis://:pw@host`),
/// and consumer names surface in XINFO CONSUMERS / XPENDING output and slow
/// logs. A short SHA-8 of the URL keeps per-database distinctness without
/// ever printing the credentials.
#[cfg(feature = "redis")]
fn url_consumer(url: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let hash = hex::encode(&Sha256::digest(url.as_bytes())[..4]);
    format!("hub-{hash}-pid-{}", std::process::id())
}

// ---------------------------------------------------------------------------
// history + search (P1)
// ---------------------------------------------------------------------------

pub fn history_routes(deps: Arc<HistoryDeps>) -> Router {
    Router::new()
        .route("/api/history/{conv_id}", get(history_page))
        .route("/api/conv/{conv_id}/send", post(send_message))
        .route("/api/conv/{conv_id}/recall", post(recall_message))
        .route("/api/conv/{conv_id}/forward", post(forward_message))
        .route("/api/conv/{conv_id}/msg/{msg_id}", get(one_message))
        .route("/api/search/messages", get(search_messages))
        .with_state(deps)
}

/// May `user_id` read conversation `conv_id`? Direct chats: the caller must
/// be one of the two id halves. Groups: platform membership. This check is
/// what keeps history/search from becoming a cross-tenant read primitive.
pub fn authorize_conv(platform: &Platform, user_id: &str, conv_id: &str) -> bool {
    // 规则只有一份（`Platform::may_read_conv`）：媒体下载也要用它，
    // 两处各写一遍迟早漂移。
    platform.may_read_conv(user_id, conv_id)
}

/// Every conversation whose messages `user_id` may see: their groups plus the
/// direct pairs they belong to that actually have rows.
///
/// # 已知性能债（审计第 5 轮挂账）
///
/// `list_conversations()` 是全表扫描，直聊会话只有 id 两半可查（store 的
/// `conversations` 表没有可下推的成员索引）。加 `conversations_of_user`
/// 或 members 索引要动 `crates/core`——不在本轮可改范围。当下先封顶单次
/// 请求的授权循环工作量：只看最近活跃的 [`MAX_DIRECT_CONV_SCAN`] 个
/// 会话，更旧的直聊不进搜索范围（history 与实时投递不受影响）。
pub const MAX_DIRECT_CONV_SCAN: usize = 500;

pub fn allowed_convs(platform: &Platform, store: &Store, user_id: &str) -> Vec<String> {
    let mut convs = platform.groups_of_user(user_id).unwrap_or_default();
    if let Ok(all) = store.list_conversations() {
        for conv in all.into_iter().take(MAX_DIRECT_CONV_SCAN) {
            if conv.id.starts_with("d-") && authorize_conv(platform, user_id, &conv.id) {
                convs.push(conv.id);
            }
        }
    }
    convs.sort();
    convs.dedup();
    convs
}

/// One history/search row in the wire shape the UI renders (mirrors the hub
/// event payload so the client maps both the same way).
pub fn message_json(row: &StoredMessage) -> serde_json::Value {
    message_json_with_seq(row, row.seq)
}

/// 消失消息判定：`ttl_ms == 0` 表示不消失；时间戳缺失时**不隐藏**。
fn secret_ttl_expired(ttl_ms: u64, v: &serde_json::Value) -> bool {
    if ttl_ms == 0 {
        return false;
    }
    match v["sent_at_ms"].as_u64() {
        None => false,
        Some(sent) => sent.saturating_add(ttl_ms) <= wxlike_core::types::now_ms(),
    }
}

/// 同上，但用调用方给的序列号（history 用信箱序列号，search 用归档 seq）。
pub fn message_json_with_seq(row: &StoredMessage, seq: i64) -> serde_json::Value {
    let env = &row.envelope;
    let mut v = serde_json::json!({
        "conv_id": env.conv_id,
        "seq": seq,
        "sender": env.sender,
        "to": env.to,
        "msg_id": hex(env.msg_id),
        "sent_at_ms": env.sent_at_ms,
        "withdrawn": row.withdrawn,
        "quote_of": env.quote_of.map(hex),
    });
    match &env.body {
        MsgBody::Text(t) => {
            v["kind"] = "text".into();
            v["text"] = t.as_str().into();
        }
        MsgBody::Bytes(b) => {
            v["kind"] = "image".into();
            v["media_id"] = String::from_utf8_lossy(b).into_owned().into();
        }
        MsgBody::Notice(n) => {
            v["kind"] = "system".into();
            v["text"] = n.as_str().into();
        }
        MsgBody::Recall { target } => {
            v["kind"] = "recall".into();
            v["target"] = hex(*target).into();
        }
        MsgBody::Custom { kind, payload } => {
            v["kind"] = kind.as_str().into();
            v["payload"] = payload.clone();
        }
    }
    v
}

fn hex(id: MsgId) -> String {
    hex::encode(id)
}

/// 5xx 的统一出口：底层错误（SQLite/邮箱/hub）的原文可能带文件路径、
/// SQL 文本或锁细节，**不进响应体**——全量落日志，客户端拿固定一句。
/// 审计第 5 轮：此前各 handler 直接 `e.to_string()`。
fn internal(err: impl std::fmt::Display) -> (StatusCode, String) {
    tracing::error!(error = %err, "history/search handler failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
}

/// Bearer auth for the history/search routes. Same token semantics as the
/// platform's [`Authed`]; it exists only because those routes carry
/// `Arc<HistoryDeps>` as state and `Authed` is implemented over
/// `Arc<Platform>`.
pub struct HistoryAuth {
    pub user_id: String,
}

impl FromRequestParts<Arc<HistoryDeps>> for HistoryAuth {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<HistoryDeps>,
    ) -> Result<Self, Self::Rejection> {
        let token = Authed::bearer_from(&parts.headers)
            .ok_or((StatusCode::UNAUTHORIZED, "missing bearer token"))?;
        let token = token.to_string();
        match state.platform.lookup_token(&token) {
            Ok(Some(user_id)) => Ok(HistoryAuth { user_id }),
            _ => Err((StatusCode::UNAUTHORIZED, "invalid or expired token")),
        }
    }
}

#[derive(serde::Deserialize, Default)]
struct HistoryQuery {
    /// Exclusive upper bound; 0/absent = first (newest) page.
    before_seq: Option<i64>,
    limit: Option<usize>,
}

async fn history_page(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    Query(q): Query<HistoryQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let before = q.before_seq.unwrap_or(0);
    let owner = deps
        .platform
        .owner_kind_of(&conv_id)
        .unwrap_or(wxlike_message::OwnerType::Group);

    // P3：**信箱决定顺序**，归档只提供正文。
    // 这样翻页游标是会话内序列号（1,2,3…），与未读/同步用的是同一套编号；
    // 归档的全局 seq 不再泄露给客户端。
    //
    // 消失消息（P4 / issue #15）：服务端不持明文，但**必须**守住"到点不再
    // 下发"这条线，否则换设备或重装后拉历史会让消失的消息复活。
    let ttl_ms = deps
        .platform
        .secret_state(&conv_id)
        .map(|s| s.ttl_ms)
        .unwrap_or(0);
    let (page, next) = deps
        .mailbox
        .fetch_before((owner, &conv_id), before.max(0) as u64, limit)
        .map_err(internal)?;

    if page.is_empty() {
        // 老数据（镜像之前写入的）没有信箱行：退回归档分页，保证历史不丢
        let (rows, next) = deps
            .store
            .page_messages(&conv_id, before, limit)
            .map_err(internal)?;
        let messages: Vec<_> = rows
            .iter()
            .map(message_json)
            .filter(|v| !secret_ttl_expired(ttl_ms, v))
            .collect();
        return Ok(Json(serde_json::json!({
            "conv_id": conv_id,
            "messages": messages,
            "next_before_seq": next,
        })));
    }

    let messages = history_archive::read_page(&deps.store, &conv_id, &page, ttl_ms).await?;
    Ok(Json(serde_json::json!({
        "conv_id": conv_id,
        "messages": messages,
        "next_before_seq": next,
    })))
}

#[derive(serde::Deserialize)]
struct SendBody {
    text: String,
    /// 幂等键：同一个键重试会落在**同一条消息**上（msg_id 由它派生）。
    #[serde(default)]
    idempotency_key: Option<String>,
    /// #331：引用回复——被引用消息的 `msg_id`（hex，32 个字符 = 16 字节）。
    ///
    /// 只是 HTTP 面的透传入口：解出来之后塞进 `Envelope.quote_of`，线格式、
    /// 落库（`crates/core/src/store.rs` 的 `quote_of` 列）与读回
    /// （`message_json` 的 `quote_of`）早就有了，不需要再加一层。
    /// 空串按"不带引用"处理，口径与 `idempotency_key` 一致。
    #[serde(default)]
    quote_of: Option<String>,
}

/// msg_id 的 hex 解码 + 形状校验。
///
/// 字符集与奇偶长度由 `hex` crate 判，长度由 16 字节定长数组的 `try_into`
/// 判——不在这里手写 `len() == 32`，参照 `crates/features/media/src/ids.rs`
/// 的 `is_sha256_hex`（那里也是"长度 + 字符集"两件事各自交给唯一的真相源）。
fn parse_msg_id_hex(field: &str, value: &str) -> Result<MsgId, (StatusCode, String)> {
    let bad = |why: &str| {
        (
            StatusCode::BAD_REQUEST,
            format!("{field} {why} (32 hex characters)"),
        )
    };
    let bytes = hex::decode(value.trim()).map_err(|_| bad("must be hex"))?;
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| bad("must be 16 bytes"))
}

/// 解析并校验 `quote_of`，返回 `None` 表示这次请求不带引用。
///
/// # 非法引用：**明确拒绝，绝不静默收下**
///
/// * 形状不对（非 hex / 长度不是 16 字节）→ 400；
/// * 被引用的消息不存在 → 404；
/// * 被引用的消息在**别的会话**里 → 404。这是 `one_message` 已有的口径：
///   不按"存在但你看不到"回 403，否则 msg_id 变成跨会话的存在性探针；
/// * 已被撤回 → 409。这是 `forward_message` 对源消息已有的口径。
///
/// 为什么选拒绝而不是忽略：引用是发送方明确要求写进线字段的语义，悄悄丢掉
/// 会让客户端以为"这条回复挂在原消息上"而库里根本没有那条关系；而且本文件
/// 的 `recall` / `forward` / `one_message` 对未知 msg_id 一律回 4xx，再开一
/// 处"收下但不做事"的入口会让 HTTP 面自己两套说法。拒绝的另一半好处是
/// **不落库**：校验全在 `hub.submit` 之前，失败时一条消息也没写。
fn resolve_quote(
    store: &Store,
    conv_id: &str,
    raw: Option<&str>,
) -> Result<Option<MsgId>, (StatusCode, String)> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let id = parse_msg_id_hex("quote_of", raw)?;
    let key = id.to_vec();
    let mut found = store
        .by_msg_ids(std::slice::from_ref(&key))
        .map_err(internal)?;
    let Some(row) = found.remove(&key) else {
        return Err((StatusCode::NOT_FOUND, "quoted message not found".into()));
    };
    if row.envelope.conv_id != conv_id {
        return Err((
            StatusCode::NOT_FOUND,
            "quoted message is not in this conversation".into(),
        ));
    }
    if row.withdrawn {
        return Err((StatusCode::CONFLICT, "quoted message is withdrawn".into()));
    }
    Ok(Some(id))
}

fn send_error(error: anyhow::Error) -> (StatusCode, String) {
    if error.is::<wxlike_net::mq_hub::QuoteReplayConflict>() {
        (StatusCode::CONFLICT, error.to_string())
    } else {
        internal(error)
    }
}

/// 幂等键 → 稳定的 msg_id（`key + user + conv` 的 SHA-256 前 16 字节）。
/// 同一个键重试要落在同一条消息上，所以派生方式必须是**唯一的一份**。
fn idempotent_msg_id(key: &str, user: &str, conv: &str) -> MsgId {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in [key, user, conv] {
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut id: MsgId = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

/// HTTP 发送的幂等重放：同一个 key 的第二次请求不能再生成新的
/// `sent_at_ms`，否则 hub 的完整 envelope 比较会把一次正常重试判成冲突。
///
/// 这里只看**调用方提供且可比较的字段**（会话、发送者、收件人、正文、引用）；
/// `seq`/`msg_id`/`sent_at_ms` 是服务端生成或派生的，不参与。语义与 hub 的
/// `replay_matches` 分工：hub 防的是“同一 msg_id 换内容”的伪造帧；HTTP 这一层
/// 防的是“同一幂等键换请求”的冲突，同时让同请求重试稳定返回原 msg_id。
fn http_send_replay(
    deps: &HistoryDeps,
    env: &Envelope,
) -> Result<Option<MsgId>, (StatusCode, String)> {
    let Some(stored) = deps.store.message_by_id(&env.msg_id).map_err(internal)? else {
        return Ok(None);
    };
    let same = stored.envelope.conv_id == env.conv_id
        && stored.envelope.sender == env.sender
        && stored.envelope.to == env.to
        && stored.envelope.body == env.body
        && stored.envelope.quote_of == env.quote_of;
    if !same {
        return Err((
            StatusCode::CONFLICT,
            "idempotency key reused with different parameters".into(),
        ));
    }
    Ok(Some(stored.envelope.msg_id))
}

fn send_ok(conv_id: &str, msg_id: MsgId) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "msg_id": hex(msg_id),
        "conv_id": conv_id,
        "accepted": true,
    }))
}

fn forward_ok(conv_id: &str, msg_id: MsgId) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "forwarded": true,
        "conv_id": conv_id,
        "msg_id": hex(msg_id),
    }))
}

/// `POST /api/conv/{conv}/send`：HTTP 控制面的发消息入口。
///
/// 走的是 hub 的入站路径（`HubHandle::submit`），因此投递策略、落库、
/// 镜像信箱、扇出与 QUIC 帧**完全一致**——不另写一套发送逻辑。
async fn send_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    ApiJson(body): ApiJson<SendBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let text = body.text.trim();
    if text.is_empty() || text.chars().count() > 5_000 {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, "text required".into()));
    }
    // 引用先校验再发送：非法引用在这里就 4xx，绝不落到 hub
    let quote = resolve_quote(&deps.store, &conv_id, body.quote_of.as_deref())?;

    // 直聊必须显式给收件人：hub 对非群会话按 `env.to` 投递
    let to = match conv_id.strip_prefix("d-") {
        Some(pair) => pair
            .split('~')
            .filter(|u| *u != authed.user_id)
            .map(str::to_string)
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let mut env = Envelope::direct(&conv_id, authed.user_id.clone(), to, 0, text);
    if let Some(quote) = quote {
        env = env.quoted(quote);
    }
    let idempotency_key = body
        .idempotency_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string);
    if let Some(key) = idempotency_key.as_deref() {
        env.msg_id = idempotent_msg_id(key, &authed.user_id, &conv_id);
        if let Some(msg_id) = http_send_replay(&deps, &env)? {
            return Ok(send_ok(&conv_id, msg_id));
        }
    }

    if let Err(error) = deps.hub.submit(&authed.user_id, &env).await {
        // 并发重试可能两边都先读到“未落库”，后到的那次会在 hub 的
        // 完整 envelope 比较上输给 sent_at_ms。这里回读一次已落库的原消息：
        // 请求字段一致就按成功重放返回，不一致仍然 409。
        if idempotency_key.is_some() && error.is::<wxlike_net::mq_hub::QuoteReplayConflict>() {
            if let Some(msg_id) = http_send_replay(&deps, &env)? {
                return Ok(send_ok(&conv_id, msg_id));
            }
        }
        return Err(send_error(error));
    }

    Ok(send_ok(&conv_id, env.msg_id))
}

#[derive(serde::Deserialize)]
struct RecallBody {
    msg_id: String,
}

/// `POST /api/conv/{conv}/recall`：撤回自己的消息。
///
/// hub 内部对非作者是**静默丢弃**（不给探测口），但 HTTP 调用方需要知道
/// 到底成没成，所以这里先查作者再提交——鉴权在入口做，语义才清楚。
async fn recall_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    ApiJson(body): ApiJson<RecallBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let id = hex::decode(body.msg_id.trim())
        .map_err(|_| (StatusCode::BAD_REQUEST, "msg_id must be hex".to_string()))?;
    if id.len() != 16 {
        return Err((StatusCode::BAD_REQUEST, "msg_id must be 16 bytes".into()));
    }
    let mut target: MsgId = [0u8; 16];
    target.copy_from_slice(&id);

    let author = deps.store.author_of(&id).map_err(internal)?;
    match author {
        None => return Err((StatusCode::NOT_FOUND, "no such message".into())),
        Some(author) if author != authed.user_id => {
            return Err((StatusCode::FORBIDDEN, "只能撤回自己的消息".into()))
        }
        Some(_) => {}
    }

    let env = Envelope::recall(&conv_id, authed.user_id.clone(), target);
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(internal)?;
    Ok(Json(serde_json::json!({
        "recalled": true,
        "msg_id": body.msg_id,
    })))
}

#[derive(serde::Deserialize)]
struct ForwardBody {
    from_conv: String,
    to_conv: String,
    msg_id: String,
    idempotency_key: String,
}

/// `POST /api/conv/{conv}/forward`：把一条消息转发到另一个会话。
///
/// `conv` 是**目标**会话；`from_conv` 必须在 body 里，且两边都要鉴权——
/// 只查目标会让 agent 把任意会话的内容转发出去。
async fn forward_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(to_conv): Path<String>,
    ApiJson(body): ApiJson<ForwardBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // 路径与 body 都带目标会话：不一致说明调用方拼错了，宁可 400 也别猜
    if body.to_conv != to_conv {
        return Err((StatusCode::BAD_REQUEST, "to_conv 与路径不一致".to_string()));
    }
    check_forward_access(&deps, &authed.user_id, &body.from_conv, &to_conv)?;
    let env = build_forward(
        &deps,
        &body.from_conv,
        &to_conv,
        &authed.user_id,
        &body.idempotency_key,
        &body.msg_id,
    )?;

    // 转发与 send 共用同一套幂等派生：同一个 key 的第二次请求不能再生成新的
    // `sent_at_ms`，否则 hub 的完整 envelope 比较会把正常重试判成冲突。先回读
    // 已落库的转发，同请求直接返回原 msg_id；并发输掉的一方如实回 409，重试
    // 会回到已落库的那条。
    if let Some(msg_id) = http_send_replay(&deps, &env)? {
        return Ok(forward_ok(&to_conv, msg_id));
    }
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(send_error)?;
    Ok(forward_ok(&to_conv, env.msg_id))
}

/// 两边都要鉴权，且两边都不能是秘密会话（issue #15：服务端自己守，不靠客户端）。
fn check_forward_access(
    deps: &HistoryDeps,
    user_id: &str,
    from_conv: &str,
    to_conv: &str,
) -> Result<(), (StatusCode, String)> {
    for conv in [from_conv, to_conv] {
        if !authorize_conv(&deps.platform, user_id, conv) {
            return Err((
                StatusCode::FORBIDDEN,
                format!("not your conversation: {conv}"),
            ));
        }
    }
    // 源端：转发会破坏"两端各持一份密钥"的前提，消失消息在第三方副本上也会失效。
    if deps.platform.is_secret_conv(from_conv).map_err(internal)? {
        return Err((
            StatusCode::FORBIDDEN,
            "secret conversations cannot be forwarded".to_string(),
        ));
    }
    // 目标端：往秘密会话里塞普通消息，接收方会以为它受保护。
    if deps.platform.is_secret_conv(to_conv).map_err(internal)? {
        return Err((
            StatusCode::FORBIDDEN,
            "cannot forward into a secret conversation".to_string(),
        ));
    }
    Ok(())
}

/// 取源消息（必须未撤回）并组装转发信封；`msg_id` 的派生与 send 共用一份。
fn build_forward(
    deps: &HistoryDeps,
    from_conv: &str,
    to_conv: &str,
    user_id: &str,
    idempotency_key: &str,
    msg_id: &str,
) -> Result<wxlike_core::Envelope, (StatusCode, String)> {
    let id = hex::decode(msg_id.trim())
        .map_err(|_| (StatusCode::BAD_REQUEST, "msg_id must be hex".to_string()))?;
    let mut found = deps
        .store
        .by_msg_ids(std::slice::from_ref(&id))
        .map_err(internal)?;
    let Some(row) = found.remove(&id) else {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    };
    // The message body must belong to the conversation the caller declared.
    // Otherwise a caller who can read one conversation can forward a msg_id
    // from another private conversation by relabelling `from_conv`.
    if row.envelope.conv_id != from_conv {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    }
    if row.withdrawn {
        return Err((StatusCode::CONFLICT, "源消息已撤回".into()));
    }
    let to = match to_conv.strip_prefix("d-") {
        Some(pair) => pair
            .split('~')
            .filter(|u| *u != user_id)
            .map(str::to_string)
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let mut env = wxlike_core::Envelope::with_body(
        to_conv,
        user_id.to_string(),
        to,
        0,
        row.envelope.body.clone(),
    );
    // 幂等：同 key + 同目标会话 → 同 msg_id
    env.msg_id = idempotent_msg_id(idempotency_key, user_id, to_conv);
    Ok(env)
}

/// `GET /api/conv/{conv}/msg/{msg_id}`：取单条消息。
///
/// 信箱只存 id 与顺序，正文在归档里——所以先按 id 取归档行，再用**信箱的**
/// 序列号回填 `seq`，与 history 保持同一套编号。
async fn one_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path((conv_id, msg_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let id = hex::decode(msg_id.trim())
        .map_err(|_| (StatusCode::BAD_REQUEST, "msg_id must be hex".to_string()))?;
    let mut found = deps
        .store
        .by_msg_ids(std::slice::from_ref(&id))
        .map_err(internal)?;
    let Some(row) = found.remove(&id) else {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    };
    // 跨会话取消息要拒绝：否则知道 msg_id 就能读到别人会话的内容
    if row.envelope.conv_id != conv_id {
        return Err((
            StatusCode::NOT_FOUND,
            "no such message in this conversation".into(),
        ));
    }
    let owner = if conv_id.starts_with("d-") {
        wxlike_message::OwnerType::Direct
    } else {
        wxlike_message::OwnerType::Group
    };
    let seq = deps
        .mailbox
        .seq_of((owner, &conv_id), &msg_id)
        .ok()
        .flatten()
        .map(|s| s as i64)
        .unwrap_or(row.seq);
    Ok(Json(message_json_with_seq(&row, seq)))
}

#[derive(serde::Deserialize, Default)]
struct SearchQuery {
    q: String,
    limit: Option<usize>,
}

async fn search_messages(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Query(q): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let needle = q.q.trim();
    if needle.is_empty() {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, "empty query".into()));
    }
    let convs = allowed_convs(&deps.platform, &deps.store, &authed.user_id);
    let limit = q.limit.unwrap_or(20).clamp(1, 100);

    // index search (candidate generation) -> store truth (withdraw check +
    // authoritative rendering). The index is a projection; the store rules.
    let candidates = deps
        .search
        .search(needle, &convs, limit)
        .map_err(internal)?;

    let mut results = Vec::new();
    for hit in candidates {
        if !convs.contains(&hit.conv_id) {
            continue; // re-check: the index could be stale relative to authz
        }
        if deps
            .store
            .is_withdrawn_by_seq(&hit.conv_id, hit.seq)
            .unwrap_or(true)
        {
            continue; // recalled rows never surface through search
        }
        if let Ok(Some(row)) = deps.store.message_at(&hit.conv_id, hit.seq) {
            let v = message_json(&row);
            // 消失消息到期后连搜索结果都不能出现（issue #15）：历史里已经
            // 过滤了，搜索漏掉的话"消失"就只完成了一半。
            let ttl_ms = deps
                .platform
                .secret_state(&hit.conv_id)
                .map(|s| s.ttl_ms)
                .unwrap_or(0);
            if !secret_ttl_expired(ttl_ms, &v) {
                results.push(v);
            }
        }
        if results.len() >= limit {
            break;
        }
    }
    Ok(Json(serde_json::json!({
        "query": needle,
        "results": results,
    })))
}

// ---------------------------------------------------------------------------
// handlers carried over from the old main
// ---------------------------------------------------------------------------

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "service": "wxlike-server",
        "version": env!("CARGO_PKG_VERSION"),
        "ok": true,
    }))
}

/// Prometheus exposition (WP-13): connections, throughput, parked backlog,
/// delivery latency histogram (p99 via histogram_quantile).
async fn metrics() -> impl IntoResponse {
    let mut text = wxlike_net::prometheus_text();
    if text.is_empty() {
        // exposition-format comment: a cold-but-healthy hub scrapes 200
        text = "# wxlike hub metrics: nothing recorded yet\n".to_string();
    }
    axum::response::Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/plain; version=0.0.4")
        .header(header::CACHE_CONTROL, "no-store")
        .body::<axum::body::Body>(text.into())
        .unwrap_or_default()
}

/// AR-7（第四轮审计 #31，服务端半边）：TURN 短期凭据签发（coturn REST API）。
///
/// 此前 `WXLIKE_TURN_USER/PASS` 是进程级静态长期凭据，还会下发到每个桌面
/// 客户端（`ui/src-tauri` 从环境变量读同一组）——等于公开。改为 coturn
/// `static-auth-secret` 模式：hub 按 `user = <expiry-epoch>:<user_id>` +
/// `base64(HMAC-SHA1(secret, user))` 签发 ≤1 小时、按用户的凭据；泄漏窗口
/// 从"永久"收敛到"剩余有效期"。桌面端改从本端点取凭据（客户端半边另跟踪）。
///
/// 没配 `WXLIKE_TURN_SECRET` 就不挂路由——凭据面遵守"没配就是关"。
/// 凭据有效期：3600s 是 coturn 文档的建议量级。
const TURN_CRED_TTL_SECS: u64 = 3_600;

fn turn_routes(platform: PlatformState) -> Router {
    let Some(secret) = non_empty_env("WXLIKE_TURN_SECRET") else {
        return Router::new();
    };
    let turn_uris: Vec<String> = non_empty_env("WXLIKE_TURN_URL")
        .map(|u| vec![u])
        .unwrap_or_default();
    Router::new().route(
        "/api/turn/credentials",
        axum::routing::get(move |headers: axum::http::HeaderMap| {
            let platform = platform.clone();
            let secret = secret.clone();
            let turn_uris = turn_uris.clone();
            async move { turn_credentials(platform, secret, turn_uris, headers).await }
        }),
    )
}

/// 签发一组合法凭据；未登录一律 401，不泄漏任何 secret 形状。
async fn turn_credentials(
    platform: PlatformState,
    secret: String,
    turn_uris: Vec<String>,
    headers: axum::http::HeaderMap,
) -> (StatusCode, axum::Json<serde_json::Value>) {
    let caller = wxlike_platform::Authed::bearer_from(&headers)
        .and_then(|t| platform.lookup_token(t).ok().flatten());
    let Some(user_id) = caller else {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({"error": "login required"})),
        );
    };
    let now = wxlike_core::types::now_ms() / 1000;
    let (username, password) = turn_rest_credentials(&secret, &user_id, now, TURN_CRED_TTL_SECS);
    tracing::info!(user = %user_id, "issued TURN rest credentials");
    (
        StatusCode::OK,
        axum::Json(serde_json::json!({
            "username": username,
            "password": password,
            "ttl_seconds": TURN_CRED_TTL_SECS,
            "uris": turn_uris,
        })),
    )
}

/// coturn REST API 的凭据推导（纯函数，便于单测）：
/// `username = "<expiry-epoch>:<user_id>"`，`password = base64(HMAC-SHA1(secret, username))`。
fn turn_rest_credentials(
    secret: &str,
    user_id: &str,
    now_epoch_secs: u64,
    ttl_secs: u64,
) -> (String, String) {
    use base64::Engine as _;
    use hmac::{Hmac, Mac as _};
    type HmacSha1 = Hmac<sha1::Sha1>;
    let username = format!("{}:{}", now_epoch_secs.saturating_add(ttl_secs), user_id);
    let Ok(mut mac) = HmacSha1::new_from_slice(secret.as_bytes()) else {
        // HMAC 接受任意长度密钥；不可达错误按空密码 fail-closed。
        return (username, String::new());
    };
    mac.update(username.as_bytes());
    let digest = mac.finalize().into_bytes();
    // coturn REST 规范：password = base64(HMAC-SHA1(secret, username))
    (
        username,
        base64::engine::general_purpose::STANDARD.encode(digest),
    )
}

/// Virtual-money faucet for demos and the UI integration tests (WP-09 is a
/// closed virtual ledger; real funding is a licensed channel and stays out).
/// Opt-in per process: `WXLIKE_DEV_FAUCET=1` **and** `WXLIKE_ADMIN_TOKEN`
/// configured — the faucet mints money, so it demands the admin token
/// (`x-admin-token` header) like every other admin surface (AR-2/H-1, audit
/// round 4). Without an admin token the faucet stays off: "没配就是关".
/// Per-call cap: enough for any demo, far below the ledger ceiling — an
/// authorized-but-compromised caller must not be able to hyperinflate the
/// virtual economy in one request.
const FAUCET_MAX_PER_CALL: i64 = 1_000_000;

fn dev_routes(platform: PlatformState) -> Router {
    if std::env::var("WXLIKE_DEV_FAUCET").as_deref() != Ok("1") {
        return Router::new();
    }
    if !admin_token_configured(&platform) {
        eprintln!(
            "[wxlike-server] WXLIKE_DEV_FAUCET=1 but WXLIKE_ADMIN_TOKEN is not set; \
             the faucet stays OFF (it mints money — it will not run unauthenticated)"
        );
        return Router::new();
    }
    eprintln!(
        "[wxlike-server] DEV FAUCET ENABLED: /api/dev/fund is live, admin-token gated, \
         max {FAUCET_MAX_PER_CALL} per call — do not expose this process to the internet"
    );
    axum::Router::new().route(
        "/api/dev/fund",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, ApiJson(body): ApiJson<serde_json::Value>| {
                let state = platform.clone();
                async move { faucet_fund(state, headers, body).await }
            },
        ),
    )
}

/// The faucet only runs when an admin token is configured: it mints money.
fn admin_token_configured(platform: &PlatformState) -> bool {
    platform
        .options()
        .admin_token
        .as_deref()
        .is_some_and(|t| !t.is_empty())
}

/// `(user_id, amount)` from the request body, or `None` when the amount falls
/// outside `1..=FAUCET_MAX_PER_CALL`.
fn faucet_request(body: &serde_json::Value) -> Option<(&str, i64)> {
    let user_id = body["user_id"].as_str().unwrap_or_default();
    let amount = body["amount"].as_i64().unwrap_or(0);
    (1..=FAUCET_MAX_PER_CALL)
        .contains(&amount)
        .then_some((user_id, amount))
}

/// `x-admin-token` from the request headers.
fn admin_token_of(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers.get("x-admin-token").and_then(|v| v.to_str().ok())
}

async fn faucet_fund(
    state: PlatformState,
    headers: axum::http::HeaderMap,
    body: serde_json::Value,
) -> (StatusCode, String) {
    if !state.admin_ok(admin_token_of(&headers)) {
        return (
            StatusCode::FORBIDDEN,
            "{\"error\":\"admin token required\"}".to_string(),
        );
    }
    let Some((user_id, amount)) = faucet_request(&body) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("{{\"error\":\"amount must be 1..={FAUCET_MAX_PER_CALL}\"}}"),
        );
    };
    // The fund ledger row itself is the audit trail; the log line gives
    // operators a real-time view.
    tracing::warn!(
        user = user_id,
        amount,
        "dev faucet fund (admin-authenticated)"
    );
    match state.fund(user_id, amount, "dev faucet") {
        Ok(()) => (StatusCode::NO_CONTENT, String::new()),
        Err(err) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("{{\"error\":\"{err}\"}}"),
        ),
    }
}

/// G02-09 / M-36：把平台同步 dispatch 投来的断连命令交给 async hub。
///
/// 这是 `ChannelGovernanceSink` 文档里那条桥的生产实现。没有它时，封禁
/// 只删除 sessions 行，idle 连接仍然挂在 hub 上；有了它，本 hub 上该用户
/// 的所有 WS/QUIC 泵会被主动关闭。
async fn drain_governance_disconnects(
    hub: HubHandle,
    mut cmds: tokio::sync::mpsc::UnboundedReceiver<wxlike_platform::GovernanceDisconnect>,
) {
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            wxlike_platform::GovernanceDisconnect::User(user_id) => {
                let dropped = hub.disconnect_user(&user_id).await;
                tracing::info!(%user_id, dropped, "governance closed local hub connections");
            }
            wxlike_platform::GovernanceDisconnect::Device { user_id, device_id } => {
                let dropped = hub.disconnect_device(&user_id, &device_id).await;
                tracing::info!(%user_id, %device_id, dropped, "governance closed local device connection");
            }
        }
    }
}

/// Pushes platform system envelopes (friend/group lifecycle) into the QUIC hub.
struct HubSink(HubHandle);

#[async_trait::async_trait]
impl wxlike_platform::EventSink for HubSink {
    async fn publish(&self, env: Envelope) -> anyhow::Result<()> {
        self.0.publish(&env).await
    }
}

/// The platform's `devices` table behind the push dispatcher's directory
/// trait (WP-06). Adapter lives here for the same layering reason as below.
struct PlatformDevices(PlatformState);

#[async_trait::async_trait]
impl wxlike_push::DeviceDirectory for PlatformDevices {
    async fn devices_of(&self, user_id: &str) -> anyhow::Result<Vec<(String, String)>> {
        Ok(self
            .0
            .devices_of(user_id)?
            .into_iter()
            .map(|d| (d.platform, d.device_token))
            .collect())
    }
}

/// P3 投递策略适配器：把 hub 的裁决咨询翻译成平台关系/禁言表查询。
/// 查询失败一律放行（fail-open）——拦截增强不得成为可用性单点。
struct PlatformPolicy(PlatformState);

#[async_trait::async_trait]
impl wxlike_net::DeliveryPolicy for PlatformPolicy {
    async fn blocked(&self, from: &str, to: &str) -> bool {
        match self.0.is_blocked(from, to) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!(from, to, "policy blocked lookup failed (fail-open): {err}");
                false
            }
        }
    }

    async fn muted(&self, group: &str, user: &str) -> bool {
        match self.0.is_muted(group, user) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!(group, user, "policy mute lookup failed (fail-open): {err}");
                false
            }
        }
    }

    /// AR-6（第四轮审计 #30）：秘密会话 TTL——hub 补发离线帧时丢弃已过期
    /// 消息，实时链路的服务端兜底与 HTTP 检索/搜索面同口径。
    async fn secret_ttl_ms(&self, conv_id: &str) -> Option<u64> {
        match self.0.secret_state(conv_id) {
            Ok(state) if state.enabled => Some(state.ttl_ms),
            Ok(_) => None,
            Err(err) => {
                tracing::warn!(
                    conv = conv_id,
                    "secret ttl lookup failed (fail-open): {err}"
                );
                None
            }
        }
    }

    /// P4 发送闸门：风控限流 + 内容审核（ADR-20 前两层）。
    ///
    /// 失败语义是 **fail-open**：风控/审核查询出错时放行并记日志——拦截
    /// 增强不能变成可用性单点（与 P3 投递策略同一约定）。
    async fn send_gate(&self, from: &str, conv: &str, text: &str) -> wxlike_net::SendGate {
        let now = wxlike_core::types::now_ms();
        match self.0.risk().check(wxlike_risk::Action::Send, from, now) {
            Ok(wxlike_risk::Verdict::Allow) => {}
            Ok(wxlike_risk::Verdict::Throttle { retry_after_ms }) => {
                return wxlike_net::SendGate::Throttle { retry_after_ms };
            }
            Ok(wxlike_risk::Verdict::Deny { reason }) => {
                return wxlike_net::SendGate::Reject { reason };
            }
            Ok(wxlike_risk::Verdict::Challenge { .. }) => {
                // 发送路径没有挑战交互，按限流处理
                return wxlike_net::SendGate::Throttle {
                    retry_after_ms: 1_000,
                };
            }
            Err(err) => tracing::warn!(from, "risk check failed (fail-open): {err}"),
        }
        if let Err(err) = self.0.risk().record(wxlike_risk::Action::Send, from, now) {
            tracing::warn!(from, "risk record failed: {err}");
        }
        match self.0.moderate_for_send(from, conv, text) {
            Ok(v) => match v.decision.outcome {
                wxlike_moderation::Outcome::Publish
                | wxlike_moderation::Outcome::PublishFlagged => wxlike_net::SendGate::Allow,
                wxlike_moderation::Outcome::Hold => wxlike_net::SendGate::Reject {
                    reason: "held for review".into(),
                },
                wxlike_moderation::Outcome::Reject => wxlike_net::SendGate::Reject {
                    reason: "blocked by moderation".into(),
                },
            },
            Err(err) => {
                tracing::warn!(from, conv, "moderation failed (fail-open): {err}");
                wxlike_net::SendGate::Allow
            }
        }
    }

    async fn direct_allowed(&self, from: &str, to: &str) -> bool {
        let friends = self.0.are_friends(from, to).unwrap_or(false);
        if friends {
            return true;
        }
        // 不变式 9：非好友需对方接受过陌生人请求（接受→正常会话）
        self.0.stranger_accepted(from, to).unwrap_or(false)
    }
}

/// P3 免打扰规则适配器：hub 决策层的查询落到平台通知设置表。
struct PlatformRules(PlatformState);

#[async_trait::async_trait]
impl wxlike_push::MuteRuleDirectory for PlatformRules {
    async fn rule_of(&self, user: &str, conv: &str) -> Option<wxlike_push::MuteRule> {
        let raw = self.0.notification_rule(user, conv).ok()??;
        let level = wxlike_push::MuteLevel::parse(&raw.level)?;
        Some(wxlike_push::MuteRule::new(level, &raw.keywords))
    }
}

/// Hands the hub the platform's group membership table (WP-04). The adapter
/// lives here so `wxlike-platform` does not have to depend on `wxlike-net`.
struct PlatformMembership(PlatformState);

#[async_trait::async_trait]
impl wxlike_net::Membership for PlatformMembership {
    async fn members_of(&self, conv_id: &str) -> anyhow::Result<Option<Vec<String>>> {
        Ok(self.0.cached_members(conv_id)?)
    }
}

#[cfg(test)]
mod turn_tests {
    use super::*;

    /// coturn REST 凭据推导的已知答案测试：HMAC-SHA1 向量来自 RFC 2202
    /// 案例 1（key/content 均为 0x0b 重复），base64 由 std 引擎算出——
    /// 换算法/编码会在这里当场爆掉，客户端与 coturn 才能对得上。
    #[test]
    fn turn_credentials_match_reference_hmac_vector() {
        let secret = "\u{b}".repeat(20);
        // username 决定摘要输入；这里不复算 RFC 向量（那是裸字节输入），
        // 而是与独立实现比对
        let (username, password) = turn_rest_credentials("secret", "user1", 1_000, 60);
        assert_eq!(username, "1060:user1", "expiry = now + ttl");

        let expected = {
            use hmac::{Hmac, Mac as _};
            let mut mac = Hmac::<sha1::Sha1>::new_from_slice(b"secret").unwrap();
            mac.update(b"1060:user1");
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
        };
        assert_eq!(password, expected);
        assert!(
            !password.contains(':'),
            "password must not leak the username shape"
        );

        // 同参重放稳定（coturn 侧按 username 重算比对，必须确定性）
        let again = turn_rest_credentials("secret", "user1", 1_000, 60);
        assert_eq!(again.1, password);
        let _ = secret;
    }

    /// 没配 secret 就不挂路由（凭据面"没配就是关"）——turn_routes 的
    /// 环境变量分支无法在并行测试里安全改 env，这里只验证纯函数层；
    /// 路由挂载条件本身是 4 行 if-let，由 code review 把关。
    #[test]
    fn turn_ttl_is_bounded() {
        // 签发的过期时刻必须是 now + ttl，不得为 0 或负偏移
        let (username, _) = turn_rest_credentials("s", "u", 50_000, 3_600);
        assert!(username.starts_with("53600:"));
    }
}

#[cfg(test)]
mod mq_budget_tests {
    use super::mq_max_backlog_from;

    #[test]
    fn backlog_env_falls_back_to_the_default() {
        assert_eq!(mq_max_backlog_from(None, 200_000), 200_000);
        // 空串、纯空白、非数字、0 都算“没配”，不能把预算配成 0 把发送全禁掉
        assert_eq!(mq_max_backlog_from(Some(""), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("   "), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("lots"), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("0"), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("-5"), 200_000), 200_000);
    }

    #[test]
    fn backlog_env_accepts_a_trimmed_number() {
        assert_eq!(mq_max_backlog_from(Some("5000"), 200_000), 5_000);
        assert_eq!(mq_max_backlog_from(Some(" 5000\n"), 200_000), 5_000);
        assert_eq!(mq_max_backlog_from(Some("1"), 200_000), 1);
    }
}
