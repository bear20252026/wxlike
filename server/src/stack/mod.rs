//! 组合根：`Stack`/`StackOptions`、`start_stack` 编排、后台 worker 与 HTTP 服务生命周期。
//!
//! 从原 `server/src/lib.rs` 按职责拆出；hub 装配与平台适配器在 [`hub`]。

use std::sync::Arc;

use axum::Router;
use std::net::SocketAddr;
use wxlike_api::AppSecrets;
use wxlike_core::Store;
use wxlike_net::HubHandle;
use wxlike_platform::{Platform, PlatformState};

use crate::env::{build_mq_router, build_search, build_video_state, platform_options_from_env};
use crate::feature_apps::{build_app, FeatureApps};
use crate::history::HistoryDeps;
use crate::{
    ai_mount, commerce_mount, content_mount, discover_mount, favorites_mount, identity_mount,
    media_mount, mini_mount, search_mount, withdrawal_mount,
};

mod hub;
use hub::{build_hub, drain_governance_disconnects, HubSink};

/// A running stack: one QUIC hub + one HTTP router over one SQLite file.
pub struct Stack {
    pub platform: PlatformState,
    /// #684 3B-2f：关系域服务层（好友/群/群管理/陌生人）。集成测试经它调用
    /// 建群/禁言等同步 seam；生产 HTTP 走 `relations_mount` 路由。
    pub relations: Arc<crate::relations_mount::RelationsService>,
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
    /// #683：/admin 的独立回环内部监听地址（未启用 admin 时为 `None`）。
    /// 它**不在** `app` 这个公网 Router 里，测试可据此确认端口分离。
    pub admin_addr: Option<std::net::SocketAddr>,
    pub quic_addr: std::net::SocketAddr,
    /// 监听端口上跑的**同一个** Router（`Router: Clone`，克隆的是同一套餐）。
    /// 集成测试可以直接 `tower::oneshot` 它，这样"打进真实组合根"不需要
    /// 再起一次进程，也不会出现"测试自己拼了一个近似 app"的假绿。
    pub app: Router,
    /// 通知 HTTP 服务停止接新连接并排空在飞请求。
    shutdown: tokio::sync::watch::Sender<bool>,
    http_task: tokio::task::JoinHandle<()>,
    /// #683：嵌入式 admin 内部监听器的停机信号与任务句柄。
    admin_shutdown: Option<tokio::sync::watch::Sender<bool>>,
    admin_task: Option<tokio::task::JoinHandle<()>>,
    /// G02-09/ M-36：治理断连命令的后台消费者。保留句柄是为了停机时
    /// 明确 abort，而不是把任务留成不可追踪的 detached 状态。
    governance_task: tokio::task::JoinHandle<()>,
    /// #636 P2：后台 DB 写入 worker（红包/对账/账号作业/媒体转码/支付/G07 清理）。
    /// 由 `start_stack` 统一托管；`shutdown` 在 WAL checkpoint 前 abort 并给短
    /// 收尾窗口，不再 drop 句柄任其 detached 写库。
    workers: Vec<tokio::task::JoinHandle<()>>,
}

impl Stack {
    /// 优雅关闭：停止接新请求 → 等在飞请求完成（上限 `grace`）→ WAL 落盘。
    ///
    /// 调用方拿到信号（SIGTERM/SIGINT）后调它，然后正常退出进程。
    /// QUIC hub 与 MQ 不单独拆——进程退出时一并回收；这里保证的是
    /// **HTTP 请求不被腰斩**与**SQLite 干净落盘**这两件会留下可见损坏的事。
    pub async fn shutdown(self, grace: std::time::Duration) {
        let started = std::time::Instant::now();
        let _ = self.shutdown.send(true);
        if let Some(admin_shutdown) = &self.admin_shutdown {
            let _ = admin_shutdown.send(true);
        }
        match tokio::time::timeout(grace, self.http_task).await {
            Ok(Ok(())) => tracing::info!("http 已排空并停止"),
            Ok(Err(err)) => tracing::warn!(%err, "http 任务异常结束"),
            Err(_) => tracing::warn!(
                "在 {:?} 内没排空完，强制退出（未完成的请求会被切断）",
                grace
            ),
        }
        // #683：admin 内部监听器同一停机路径排空；剩余预算内等它停止，不 detached 留孤儿。
        if let Some(admin_task) = self.admin_task {
            let remaining = grace.saturating_sub(started.elapsed());
            let wait = if remaining.is_zero() {
                std::time::Duration::from_millis(1)
            } else {
                remaining
            };
            match tokio::time::timeout(wait, admin_task).await {
                Ok(Ok(())) => tracing::info!("embedded admin 已停止"),
                Ok(Err(err)) => tracing::warn!(%err, "embedded admin 任务异常结束"),
                Err(_) => tracing::warn!("embedded admin 未在剩余停机预算内停止"),
            }
        }
        // M-11：HTTP 排空后注销 hub 路由（MQ 侧其他节点立刻停止向本 hub
        // 投递），再做 WAL 落盘——顺序保证停机窗口内不再产生新的投递需求。
        // hub 本体随进程退出回收（泄漏常驻是刻意语义，见 HubLease 注释）。
        if let Err(err) = self.hub_lease.unregister().await {
            tracing::warn!("hub unregister on shutdown failed: {err:#}");
        }
        // #636 P2：先停后台 DB 写入 worker 并给一个短收尾窗口，再做 WAL
        // checkpoint，避免 checkpoint 与在途写事务抢锁/写半截。abort 在 sleep/
        // await 取消点立即生效；个别正在 spawn_blocking 的短写段由 SQLite
        // busy_timeout 与 checkpoint 等待兜底。
        for handle in &self.workers {
            handle.abort();
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            for handle in self.workers {
                let _ = handle.await;
            }
        })
        .await;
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
    /// #683：嵌入式 admin 配置（`WXLIKE_ADMIN_HTTP` 回环内部监听）。
    /// `None`（测试/纯平台画像）= 不启用管理面；生产 bin 默认 `Some(127.0.0.1:8090)`。
    /// 无论谁来装配，`start_with_config` 都会拒绝非回环 bind。
    pub admin: Option<wxlike_admin::Config>,
    /// #682 PR2.4 B1：显式放行 content/favorites 的**非持久化内存装配**。
    ///
    /// 原生 PG action 分发（46+25 动作的业务编排/JSON 形状）尚未接线（见
    /// `docs/plan/issue682-pr2-parity-matrix.md` §9.3），当前 content/favorites
    /// 默认走显式内存 SQLite（重启不保留）。生产二进制必须 fail-closed：
    /// 只有显式 `WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1` 或本字段为 `true`
    /// （测试/本地 dev 画像）才允许启动；`db_path=None` 的纯内存测试画像同样放行。
    /// 生产默认 `db_path=Some(<data_dir>/wxlike.db)` 且本字段为 `false`，故默认拒启动。
    pub allow_nonpersistent_content: bool,
}

impl Default for StackOptions {
    fn default() -> Self {
        Self {
            hub_id: "hub-1".into(),
            db_path: None,
            mq_mode: "memory".into(),
            http_bind: std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)),
            quic_bind: std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)),
            admin: None,
            // 生产安全默认：不放行非持久化 content；测试经 [`StackOptions::test_in_memory`]
            // 或显式字段 opt-in。
            allow_nonpersistent_content: false,
        }
    }
}

impl StackOptions {
    /// 测试 / 本地开发画像：显式允许 content/favorites 内存装配（非持久化）。
    ///
    /// 集成测试链接的是**非 test** 的 `wxlike_server` lib，不能用 `#[cfg(test)]`
    /// 自动放行；测试 harness 必须显式调用本构造器（或把
    /// `allow_nonpersistent_content` 置 `true`），而不是放宽组合根门控。
    pub fn test_in_memory() -> Self {
        Self {
            allow_nonpersistent_content: true,
            db_path: None,
            ..Self::default()
        }
    }
}

/// Boots the whole stack on the given binds (OS-assigned ports with `:0`).
///
/// 进程级的**非资金**后台作业循环：账户作业与媒体转码。
///
/// 资金域的 sweeper/reconciler（红包到期退回、转账/提现重试、每日对账）已在
/// #684 3B-1「三账本合一」中统一由 `commerce_mount::spawn_commerce_workers`
/// 拥有；旧 platform 钱包的 `spawn_redpacket_sweeper` / `spawn_reconciler` 不再
/// 在进程内启动，避免两套重复循环抢同一批资金表（旧 platform 钱包模块的物理
/// 删除在后续 3B-1b 切片完成）。
///
/// 句柄交给调用方攥着（`let _workers = …`）：这些循环都活到进程结束，
/// 但句柄在手里，将来加停机钩子时有处可接——M-11 补的就是这种东西
/// （原先 hub 是裸 `mem::forget`，注销无门）。
fn spawn_background_workers(
    platform: &PlatformState,
    media: &Arc<wxlike_media::MediaService>,
) -> Vec<tokio::task::JoinHandle<()>> {
    use std::time::Duration;
    // 写成"一条数组、每条上面挂它自己的理由"，而不是 `Vec::new()` + 多次 `push`：
    // clippy 的 `vec_init_then_push` 会拦后者，而这里每条本来就是要一起读完的。
    [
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
    discovery: &discover_mount::DiscoveryMount,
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

/// 组合根信箱 + platform 装配：SQLite 共享同一 `MessageStore` 实例（端口与
/// platform 归档/已读投影同源，避免各开一份内存库导致 404）；PG 只连
/// `PgMessageStore` 端口并经 `with_message_port` 注入——该注入会清零 platform
/// 私开的 `sqlite_mailbox`，PG 模式不再保留/写入本地 SQLite 信箱（剩余桥接方法
/// 受控不可用，由启动守卫默认 fail-closed 兜底）。
async fn open_message_wiring(
    message_backend: &crate::message_backend::MessageBackend,
    db_path: Option<&str>,
    secrets: &AppSecrets,
) -> anyhow::Result<(Arc<dyn wxlike_message::MessageStorePort>, Arc<Platform>)> {
    match message_backend {
        crate::message_backend::MessageBackend::Sqlite => {
            let mailbox = Arc::new(wxlike_message::MessageStore::open(db_path)?);
            let port: Arc<dyn wxlike_message::MessageStorePort> = mailbox.clone();
            let platform = Platform::open_with(db_path, platform_options_from_env(secrets))?
                .with_message_store(mailbox)
                .shared();
            Ok((port, platform))
        }
        _ => {
            let port = crate::message_backend::open_message_port(message_backend, db_path).await?;
            let platform = Platform::open_with(db_path, platform_options_from_env(secrets))?
                .with_message_port(port.clone())
                .shared();
            Ok((port, platform))
        }
    }
}

/// 起栈。
///
/// 这个函数只做**编排**：读配置 → 开存储 → 起 hub → 拼路由 → 起 HTTP。
/// 每一步的细节都在下面几个 `build_*` 里，改一步不用在 200 行里找位置。
pub async fn start_stack(opts: StackOptions) -> anyhow::Result<Stack> {
    start_stack_with_secrets(opts, None).await
}

/// #682 PR2.5 §9.3④：content/favorites 原生 PG action 分发已接线（`PgContentDispatcher`/
/// `PgFavoritesDispatcher` 真实读写 `PgContentStore`/`PgFavoritesStore`，共享同一 `PgPool`）。
/// 因此：
/// * **PG 配置存在即放行**：`WXLIKE_STORAGE=postgres` + `WXLIKE_PG_URL`（经
///   [`wxlike_platform::storage::StorageProfile::from_env`] 解析）时，content/favorites
///   走原生 PG 后端，生产可启动；
/// * **无 PG 时仍 fail-closed**：生产默认 `db_path=Some(<data_dir>/wxlike.db)`、
///   `allow_nonpersistent_content=false` 且无 PG env，必须拒启动，杜绝“生产静默用内存库
///   接收写入”。放行仅限显式 dev/test 画像：
/// 1. `StackOptions.allow_nonpersistent_content=true`（测试/本地 dev 显式 opt-in）；
/// 2. `WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1`（bin/运维显式放行）；
/// 3. `db_path=None` 的纯内存测试/演示路径（集成测试链接非 test lib，不能用 `#[cfg(test)]`）。
///
/// 注意：无 PG 且无显式 opt-in 的内存启动仍被拒绝；内存 SQLite 绝不被伪装成 PG 成功回退。
fn ensure_content_backend_allowed(opts: &StackOptions) -> anyhow::Result<()> {
    let pg_configured = matches!(
        wxlike_platform::storage::StorageProfile::from_env(),
        Ok(wxlike_platform::storage::StorageProfile::Postgres { .. })
    );
    if pg_configured {
        return Ok(());
    }
    let allow_nonpersistent_content = opts.allow_nonpersistent_content
        || std::env::var("WXLIKE_ALLOW_NONPERSISTENT_CONTENT").as_deref() == Ok("1")
        || opts.db_path.is_none();
    if !allow_nonpersistent_content {
        return Err(anyhow::anyhow!(
            "content/favorites 未配置原生 PostgreSQL（WXLIKE_STORAGE=postgres + WXLIKE_PG_URL），\
             且默认内存 SQLite 不持久化；生产启动被 fail-closed 拒绝。请配置 PG 后端，\
             或仅在本地开发/测试显式设置 WXLIKE_ALLOW_NONPERSISTENT_CONTENT=1 / \
             StackOptions::test_in_memory()"
        ));
    }
    Ok(())
}

/// 按已解析的消息后端打开 content/favorites 共享 PG 池（#682 PR2.5 §9.3④）。
///
/// 复用 `message_backend` 的 `WXLIKE_STORAGE`/`WXLIKE_PG_URL` 发现结果，不另造解析；
/// PG 模式下 [`wxlike_content::pg_dispatch::open_content_pg`] 建一个 `PgContentStore`，
/// 再由其 `PgPool` 派生 `PgFavoritesStore`，二者共享同一连接池。SQLite 后端返回 `None`，
/// content/favorites mount 走显式内存 SQLite（B1 门控已在启动前守门）。
async fn open_content_pg_backend(
    message_backend: &crate::message_backend::MessageBackend,
) -> anyhow::Result<
    Option<(
        wxlike_content::PgContentStore,
        wxlike_content::PgFavoritesStore,
    )>,
> {
    match message_backend {
        crate::message_backend::MessageBackend::Postgres { url } => {
            let (content_store, favorites_store) =
                wxlike_content::pg_dispatch::open_content_pg(url)
                    .await
                    .map_err(|e| anyhow::anyhow!("content/favorites PG 连接失败: {e}"))?;
            Ok(Some((content_store, favorites_store)))
        }
        crate::message_backend::MessageBackend::Sqlite => Ok(None),
    }
}

/// 把平台治理断连通道与 hub 事件 sink 接到运行中的 hub（M-36/M-11），返回后台任务句柄。
///
/// 治理断连消费者在后台跑 `drain_governance_disconnects`；停机时由 `Stack` abort。
fn wire_governance_sink(
    platform: &PlatformState,
    handle: &HubHandle,
) -> tokio::task::JoinHandle<()> {
    let (governance_sink, governance_rx) = wxlike_platform::ChannelGovernanceSink::new();
    platform.set_governance_sink(Arc::new(governance_sink));
    let governance_task = tokio::spawn(drain_governance_disconnects(handle.clone(), governance_rx));
    platform.set_event_sink(Arc::new(HubSink(handle.clone())));
    governance_task
}

/// 与 [`start_stack`] 相同，但允许 binary 注入**已严格加载/校验**的
/// [`AppSecrets`]（生产路径 `AppSecrets::from_env()` → 此处一次注入，下游 mount
/// 不再各自 `std::env::var` 密钥）。`None` 仅测试/开发兼容路径，走
/// `from_env_dev_allow_missing`。
pub async fn start_stack_with_secrets(
    opts: StackOptions,
    supplied_secrets: Option<Arc<AppSecrets>>,
) -> anyhow::Result<Stack> {
    let (secrets, message_port, platform, content_pg, commerce_pg) =
        prepare_stack_runtime(&opts, supplied_secrets).await?;
    let router = build_mq_router(&opts.mq_mode).await?;

    let store = Arc::new(Store::open(opts.db_path.as_deref())?);
    let offline = wxlike_net::offline::SqliteOffline::open(opts.db_path.as_deref(), 5_000)?;
    let search = build_search(opts.db_path.as_deref(), &store)?;
    let video_state = build_video_state(opts.db_path.as_deref(), &platform, &secrets);

    // W1d：把后端中立消息端口克隆给 hub 写路径（SQLite 下端口背后是组合根共享
    // MessageStore，PG 下为 PgMessageStore 原生端口）；`message_port` 本体随后
    // move 进 HistoryDeps，故这里先 clone。
    let hub = build_hub(
        &opts,
        router,
        &store,
        message_port.clone(),
        offline,
        &platform,
    )
    .await?;
    let quic_addr = hub.local_addr()?;
    let handle = hub.handle();

    // M-36/M-11：治理断连消费者 + hub 事件 sink 接到平台（helper 内 spawn，随栈 abort）。
    let governance_task = wire_governance_sink(&platform, &handle);

    // media 域先装配：HistoryDeps 的图片发送归属校验与 FeatureApps 共用同一个
    // MediaService 句柄（只装配一次，避免双份迁移/后台作业/路由）。
    let (media_app, media_service) = media_mount::assemble(&platform, opts.db_path.as_deref())?;

    let deps = Arc::new(HistoryDeps {
        platform: platform.clone(),
        store: store.clone(),
        message_port,
        hub: handle.clone(),
        search,
        media: Some(media_service.clone()),
    });
    // #680 PR-B：受信代理配置在组合根解析一次（默认关闭；非法 CIDR 启动失败），
    // 经 build_app 顶层 Extension 层注入全部路由供 TrustedClientIp 提取器读取。
    let trusted_proxy = crate::env::trusted_proxy_config_from_env()?;
    // #295 / G06 / G07：各域在自己的 assemble 里装表、拼路由、起清理作业。
    let (feature, commerce, workers, relations) = assemble_apps(
        &platform,
        opts.db_path.as_deref(),
        &secrets,
        media_app,
        media_service,
        store.clone(),
        content_pg,
        commerce_pg.as_deref(),
    )
    .await?;
    let app = build_app(
        opts.hub_id.clone(),
        quic_addr,
        platform.clone(),
        video_state,
        handle.clone(),
        deps,
        feature,
        trusted_proxy,
    );
    let (http_addr, shutdown_tx, http_task, admin_addr, admin_shutdown, admin_task) =
        start_stack_listeners(&opts, app.clone(), &platform, commerce.clone()).await?;

    let hub_lease = hub.leak();
    Ok(Stack {
        platform,
        relations,
        store,
        commerce,
        hub: handle,
        hub_lease,
        app,
        http_addr,
        admin_addr,
        quic_addr,
        shutdown: shutdown_tx,
        http_task,
        admin_shutdown,
        admin_task,
        governance_task,
        workers,
    })
}

/// 解析 stack 启动前置状态：secrets、消息后端守卫与消息存储/平台句柄。
/// #682 PR2.4 B1 / #652 CRITICAL 1 的 fail-fast 守卫都保留在这里。
async fn prepare_stack_runtime(
    opts: &StackOptions,
    supplied_secrets: Option<Arc<AppSecrets>>,
) -> anyhow::Result<(
    Arc<AppSecrets>,
    Arc<dyn wxlike_message::MessageStorePort>,
    Arc<wxlike_platform::Platform>,
    Option<(
        wxlike_content::PgContentStore,
        wxlike_content::PgFavoritesStore,
    )>,
    Option<String>,
)> {
    let secrets = crate::env::resolve_stack_secrets(supplied_secrets)?;
    // #682 PR2.4 B1：content/favorites 无原生 PG action 分发，生产默认 fail-closed（见 helper）。
    ensure_content_backend_allowed(opts)?;
    // #652 CRITICAL 1：先解析消息后端并过启动守卫。PG 当前仅部分可用（阻塞台账非空），
    // 默认在开库/绑端口之前 fail-fast，避免“读 PG、写 SQLite/节点本地 sidecar”的分裂脑；
    // 仅显式 WXLIKE_PG_PARTIAL_OPT_IN=1 才允许受控部分 PG 启动（守卫内打印警告）。
    let message_backend = crate::message_backend::message_backend_from_env()?;
    crate::message_backend::ensure_stack_message_backend(&message_backend)?;
    // #682 PR2.5 §9.3④：content/favorites 原生 PG 共享池（复用 message_backend 解析）。
    let content_pg = open_content_pg_backend(&message_backend).await?;
    let commerce_pg = match &message_backend {
        crate::message_backend::MessageBackend::Postgres { url } => Some(url.clone()),
        crate::message_backend::MessageBackend::Sqlite => None,
    };
    let (message_port, platform) =
        open_message_wiring(&message_backend, opts.db_path.as_deref(), &secrets).await?;
    Ok((secrets, message_port, platform, content_pg, commerce_pg))
}

/// #683：启动公网 HTTP 与（可选的）嵌入式回环 admin 两个独立监听器。
/// admin 绝不 merge 进公网 `app`；需要 server 当前持久平台库文件（admin 只读
/// 连接同一文件），内存库配置直接 fail-fast。
async fn start_stack_listeners(
    opts: &StackOptions,
    app: Router,
    platform: &PlatformState,
    commerce: std::sync::Arc<wxlike_commerce::Commerce>,
) -> anyhow::Result<(
    SocketAddr,
    tokio::sync::watch::Sender<bool>,
    tokio::task::JoinHandle<()>,
    Option<SocketAddr>,
    Option<tokio::sync::watch::Sender<bool>>,
    Option<tokio::task::JoinHandle<()>>,
)> {
    let (http_addr, shutdown_tx, http_task) = serve_http(opts.http_bind, app).await?;
    let (admin_addr, admin_shutdown, admin_task) = match opts.admin.clone() {
        Some(mut admin_cfg) => {
            let db = opts.db_path.as_deref().ok_or_else(|| {
                anyhow::anyhow!(
                    "嵌入式 admin 需要持久化平台库文件（WXLIKE_DB 不能是内存库）；\
                     请配置 WXLIKE_DB 或显式设置 WXLIKE_ADMIN_HTTP=off（仅本地开发）"
                )
            })?;
            admin_cfg.platform_db = std::path::PathBuf::from(db);
            crate::admin_mount::align_accounts_db_to_platform(&mut admin_cfg);
            let embedded =
                crate::admin_mount::start_with_config(admin_cfg, platform.clone(), commerce)
                    .await?;
            (
                Some(embedded.addr),
                Some(embedded.shutdown),
                Some(embedded.task),
            )
        }
        None => (None, None, None),
    };
    Ok((
        http_addr,
        shutdown_tx,
        http_task,
        admin_addr,
        admin_shutdown,
        admin_task,
    ))
}

/// 生成 Content/Favorites 共享的**命名内存 SQLite URI**（#682 PR2.4 B2）。
///
/// `mode=memory&cache=shared` 让同一进程内多个连接按名字共享同一份内存库；
/// 名字含 pid + 纳秒 + 进程内单调序号，避免并行测试/多栈串库。该 URI 不落盘，
/// 不重新引入 g05.db 文件；最后一个连接关闭后库自动销毁。
fn content_shared_memory_uri() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "file:wxlike_content_{}_{}_{}?mode=memory&cache=shared",
        std::process::id(),
        nanos,
        n
    )
}

/// content/favorites/search 三域装配产物（#682 PR2.5 §9.3④）。
struct ContentFavoritesAssembly {
    content_router: Router,
    favorites_router: Router,
    search_router: Router,
    /// 状态到期 sweep 后台 worker（PG 或 SQLite 实现，按装配后端选择）。
    sweep_worker: tokio::task::JoinHandle<()>,
}

/// 装配 content/favorites/search：无 PG 时走共享命名内存 SQLite URI；`content_pg=Some`
/// 时两 mount 共享同一 `PgPool` 走原生 PG 分发。sweep worker 按后端选择（§9.3①）。
async fn assemble_content_favorites(
    platform: &PlatformState,
    media_service: Arc<wxlike_media::MediaService>,
    message_store: Arc<Store>,
    content_pg: Option<(
        wxlike_content::PgContentStore,
        wxlike_content::PgFavoritesStore,
    )>,
) -> anyhow::Result<ContentFavoritesAssembly> {
    let content_db_uri = content_shared_memory_uri();
    let (pg_content, pg_favorites) = match content_pg {
        Some((c, f)) => (Some(c), Some(f)),
        None => (None, None),
    };
    // content 先建：平台关系图/媒体闸/收藏撤权/举报端口真实注入；PG 模式额外挂 dispatcher。
    let content_asm = content_mount::assemble(
        platform,
        media_service.clone(),
        &content_db_uri,
        pg_content.clone(),
    )?;
    let (favorites_router, _favorites) = favorites_mount::assemble(
        platform,
        content_asm.content.clone(),
        media_service.clone(),
        message_store,
        &content_db_uri,
        pg_content.clone(),
        pg_favorites,
    )?;
    let search_router = search_mount::assemble(platform, content_asm.content.clone());
    // §9.3①：PG 走批量事务原语；SQLite 走 Content 同事务实现。
    let sweep_worker = if let Some(pg_content) = pg_content {
        content_mount::spawn_status_sweep_worker_pg(pg_content)
    } else {
        content_mount::spawn_status_sweep_worker(content_asm.content.clone())
    };
    Ok(ContentFavoritesAssembly {
        content_router: content_asm.router,
        favorites_router,
        search_router,
        sweep_worker,
    })
}

/// 各功能域的装配：装表（幂等）、拼路由、起清理作业。返回 [`FeatureApps`]
/// 与 commerce 句柄（作业循环与 `/health` 还要用它）。
async fn assemble_apps(
    platform: &PlatformState,
    db_path: Option<&str>,
    secrets: &AppSecrets,
    media_app: Router,
    media_service: Arc<wxlike_media::MediaService>,
    message_store: Arc<Store>,
    content_pg: Option<(
        wxlike_content::PgContentStore,
        wxlike_content::PgFavoritesStore,
    )>,
    commerce_pg: Option<&str>,
) -> anyhow::Result<(
    FeatureApps,
    Arc<wxlike_commerce::Commerce>,
    Vec<tokio::task::JoinHandle<()>>,
    Arc<crate::relations_mount::RelationsService>,
)> {
    // media 已在 start_stack 装配（HistoryDeps 与 FeatureApps 共用同一句柄）。
    // #571 方向 3：服务目录 + 发现域经 discover_mount 单一入口一次装配。
    let discover_bundle = discover_mount::assemble(platform, db_path, secrets).await?;
    let mini_app = mini_mount::assemble(platform, db_path)?;
    // G06/N7：支付回调域装一次 = 顺带把 commerce/ledger 表幂等建到 sidecar 库。
    let (commerce_app, commerce) =
        commerce_mount::assemble_with_secrets_and_pg(platform, db_path, commerce_pg, secrets)?;
    // #684 三账本合一：把唯一 commerce/ledger 账本注入 platform 注销资金闸。
    // 未注入时 platform 注销作业 fail-closed 拒绝；此处装配后即真实注入。
    platform.set_account_funds_gate(std::sync::Arc::new(
        crate::account_funds_gate::CommerceFundsGate::new(commerce.clone()),
    ));
    // G02：身份域（登录/扫码/密钥/隐私）。启动时幂等迁移 identity 表到平台库。
    let identity_app = identity_mount::assemble_with_secrets(platform, secrets)?;
    // #684 3B-2f：关系域（好友/群/群管理/陌生人与可见性）。装配时把关系事实
    // 端口与群缓存清理钩子注入 platform，供存活域与治理联动复用；服务句柄透出
    // 给 Stack 供集成测试调用建群/禁言 seam。
    let (relations_app, relations_service) = crate::relations_mount::assemble(platform);
    // G05：content/favorites/search 装配 + status sweep worker 抽至 helper（控制函数体量）。
    let content_fav = assemble_content_favorites(
        platform,
        media_service.clone(),
        message_store.clone(),
        content_pg,
    )
    .await?;
    // G06：提现只读投影（只读查 commerce 库，必须在 commerce 建表之后装配）。
    let withdrawal_app = withdrawal_mount::assemble(platform, commerce.clone());
    // G07/第四轮审计：识物/翻译域进组合根（无供应商凭据 → 诚实拒绝面）。
    // 发现域（扫码/附近/摇一摇）已随 discover_mount 单一入口在上方装配，
    // 句柄在 discover_bundle.discovery。
    let ai_mount = ai_mount::assemble(platform);

    // 作业句柄统一收集到 Stack 托管：shutdown 时在 WAL checkpoint 前 abort/收尾
    // （#636 P2），不再 drop 句柄让 worker detached 写库。
    let mut workers = Vec::new();
    workers.extend(spawn_background_workers(platform, &media_service));
    // #682 PR2.5 §9.3①：状态到期 sweep worker 已在 helper 内按 PG/SQLite 选好，随栈 abort。
    workers.push(content_fav.sweep_worker);
    // G06-02/03/04 的 jobs：支付意图到期、转账/红包 24h 退回、processing 提现
    // 重试、每日对账。没有这几条循环，那些"只入队的表"在真实进程里永远没人推进。
    workers.extend(commerce_mount::spawn_commerce_workers(Arc::clone(
        &commerce,
    )));
    // G07 契约登记的两个清理 job：过期 nonce / 过期识别结果（每分钟一轮）。
    workers.extend(spawn_g07_workers(&discover_bundle.discovery, &ai_mount));

    Ok((
        FeatureApps {
            media: media_app,
            discover: discover_bundle.catalog,
            mini: mini_app,
            commerce: commerce_app,
            discovery: discover_bundle.discovery.router,
            ai: ai_mount.router,
            identity: identity_app,
            relations: relations_app,
            content: content_fav.content_router,
            favorites: content_fav.favorites_router,
            search: content_fav.search_router,
            withdrawal: withdrawal_app,
            commerce_handle: Arc::clone(&commerce),
        },
        commerce,
        workers,
        relations_service,
    ))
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
        tracing::error!(%err, "http serve failed");
    }
}
