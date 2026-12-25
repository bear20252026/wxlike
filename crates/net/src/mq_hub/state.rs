//! 共享运行状态：`HubState`、`HubHandle`、预认证预算、连接登记与去重 LRU。

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};
use wxlike_core::types::MsgId;
use wxlike_core::{Envelope, Store};
use wxlike_mq::MqRouter;

use crate::conn::PeerConn;
use crate::delivery::InflightLedger;
use crate::offline::OfflineStore;
use crate::policy::{DeliveryPolicy, Limits, TokenBucket};

use super::routing::route_envelope;
use super::session::{disconnect_conn, handle_inbound, serve_transport};
use super::*;

pub(super) type Peers = Arc<RwLock<HashMap<String, HashMap<ConnId, PeerConn>>>>;
/// Pre-authentication connection budget. A connection consumes one global
/// slot and, when the carrier exposes a peer address, one per-IP slot until it
/// has authenticated and registered. Slots are RAII so every early return
/// (bad frame, timeout, auth failure) releases them.
pub(super) struct PreauthBudget {
    global: Arc<tokio::sync::Semaphore>,
    per_ip: std::sync::Mutex<HashMap<IpAddr, usize>>,
    max_per_ip: usize,
}
pub(super) struct PreauthPermit {
    budget: Arc<PreauthBudget>,
    ip: Option<IpAddr>,
    _global: tokio::sync::OwnedSemaphorePermit,
}
impl PreauthBudget {
    fn new(max_global: usize, max_per_ip: usize) -> Arc<Self> {
        Arc::new(Self {
            global: Arc::new(tokio::sync::Semaphore::new(max_global)),
            per_ip: std::sync::Mutex::new(HashMap::new()),
            max_per_ip,
        })
    }

    /// The error is the metric label of the budget that refused: the global
    /// one or this peer IP's. The global permit is dropped automatically on
    /// the per-IP path.
    pub(super) fn try_acquire(
        self: &Arc<Self>,
        ip: Option<IpAddr>,
    ) -> Result<PreauthPermit, &'static str> {
        let global = self
            .global
            .clone()
            .try_acquire_owned()
            .map_err(|_| "max_preauth_conns")?;
        if let Some(addr) = ip {
            let mut counts = self
                .per_ip
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let held = counts.get(&addr).copied().unwrap_or(0);
            if held >= self.max_per_ip {
                return Err("max_preauth_conns_per_ip");
            }
            counts.insert(addr, held + 1);
        }
        Ok(PreauthPermit {
            budget: self.clone(),
            ip,
            _global: global,
        })
    }
}
impl Drop for PreauthPermit {
    fn drop(&mut self) {
        let Some(addr) = self.ip else { return };
        let Ok(mut counts) = self.budget.per_ip.lock() else {
            return;
        };
        let Some(held) = counts.get_mut(&addr) else {
            return;
        };
        *held = held.saturating_sub(1);
        if *held == 0 {
            counts.remove(&addr);
        }
    }
}
/// 主动断开连接的句柄。QUIC 用整个连接（`close` 立即断开，所有流 reset）；
/// WS 载体没有等价的单句柄，走 [`PeerConn::close`]。
pub(crate) enum ConnCloser {
    Quic(quinn::Connection),
}
/// Everything the routing tasks share.
pub(super) struct HubState {
    pub(super) hub_id: String,
    pub(super) peers: Peers,
    /// Connection id allocator (multi-device: several conns share one user).
    pub(super) next_conn: std::sync::atomic::AtomicU64,
    pub(super) router: MqRouter,
    pub(super) offline: Arc<dyn OfflineStore>,
    pub(super) storage: Option<Arc<Store>>,
    /// #684 3B-3a：归档正文写端口（PG 模式由 server 注入）。`Some` 时归档
    /// append/撤回/重放/回执走端口，`storage` 仅保留给 delivery_outbox。
    pub(super) archive_writer: Option<Arc<dyn crate::mq_hub::ArchiveWritePort>>,
    /// 投递任务端口（PG 模式注入；`Some` 时优先于 `storage` 的 legacy outbox）。
    pub(super) delivery_outbox: Option<Arc<dyn crate::mq_hub::DeliveryOutboxPort>>,
    /// P3 读扩散信箱：内容帧除了落 `Store`（归档/扇出），也镜像进信箱，
    /// 未读与多端同步才有统一真相。`None` = 不镜像（老部署/纯路由测试）。
    ///
    /// W1d：后端中立端口 `Arc<dyn MessageStorePort>`，SQLite / PG 由组合根
    /// 注入；hub 写路径只依赖端口，不再具体依赖 `wxlike_message::MessageStore`。
    pub(super) mailbox: Option<Arc<dyn wxlike_message::MessageStorePort>>,
    pub(super) seen: Arc<tokio::sync::Mutex<MsgIdLru>>,
    pub(super) reclaim_idle_ms: Option<u64>,
    pub(super) membership: Option<Arc<dyn crate::membership::Membership>>,
    pub(super) push_hook: Option<Arc<dyn OfflinePush>>,
    pub(super) policy: Option<Arc<dyn DeliveryPolicy>>,
    /// 身份来源。**`None` = 拒绝所有连接**（fail closed，见 `crate::auth`）。
    pub(super) auth: Option<Arc<dyn crate::auth::HubAuthenticator>>,
    /// G03-04：四级速率上限的生效值。
    pub(super) limits: Limits,
    /// H-36：未认证连接预算（全局 + 每 IP），握手完成即释放。
    pub(super) preauth: Arc<PreauthBudget>,
    /// G03-02：写了但还没被客户端确认落库的帧（按连接、有上界）。
    pub(super) inflight: Arc<InflightLedger>,
    /// 每用户发送令牌桶（`limits.max_msgs_per_user_per_min`）。
    pub(super) user_rate: Arc<RwLock<HashMap<String, TokenBucket>>>,
    /// 每连接订阅数（`limits.max_subscriptions_per_conn`）。
    pub(super) subscriptions: Arc<RwLock<HashMap<ConnId, usize>>>,
    /// 续租循环需要的世代号：`user -> generation`（G03-04 要求 1）。
    pub(super) route_generations: Arc<RwLock<HashMap<String, u64>>>,
    /// conn_id -> 设备认领（v3 `ClientHello`），供按设备撤销（G02-09）。
    pub(super) conn_devices: Arc<RwLock<HashMap<ConnId, String>>>,
    /// conn_id -> 主动断开句柄。QUIC 立即 `Connection::close`；WS 无句柄，
    /// 走 `PeerConn::close`（发 Close 帧）。
    pub(super) conn_closers: Arc<RwLock<HashMap<ConnId, ConnCloser>>>,
    /// WP-13: connections / throughput / parked / latency, per hub.
    pub(super) metrics: crate::metrics::HubMetrics,
    /// 连接任务集合：优雅停机时先发取消信号，再在宽限期内等待这些任务
    /// 释放登记并退出，而不是把任务留在进程里随 exit 一起硬杀。
    pub(super) conn_tasks: tokio_util::task::TaskTracker,
    /// 停机取消令牌：接受循环与每条连接的入站泵都会在 select 中监听它。
    pub(super) shutdown: tokio_util::sync::CancellationToken,
}
/// Cloneable handle for routing envelopes into a running hub.
#[derive(Clone)]
pub struct HubHandle {
    pub(super) state: Arc<HubState>,
}
impl HubHandle {
    pub fn hub_id(&self) -> &str {
        &self.state.hub_id
    }

    /// `/ready` 探针：hub 是否仍在接受连接（优雅关停开始后返回 false）。
    pub fn is_ready(&self) -> bool {
        !self.state.shutdown.is_cancelled()
    }

    /// Number of users currently bound to this hub (tests + metrics).
    pub async fn online_users(&self) -> usize {
        self.state.peers.read().await.len()
    }

    /// How many live connections `user` holds **on this hub** (multi-device
    /// view; the route table only knows the hub, this knows the devices).
    pub async fn conn_count(&self, user: &str) -> usize {
        self.state
            .peers
            .read()
            .await
            .get(user)
            .map(|c| c.len())
            .unwrap_or(0)
    }

    /// 断开某用户在本 hub 上的**全部**连接（多设备，ADR-4），返回断开的连接数。
    /// G02-09 封禁/撤销会话的进程内效果：会话行已被域删掉，这里把还连着的
    /// WS/QUIC 泵一并拔掉，否则"后台封了、前端还收消息"。
    pub async fn disconnect_user(&self, user: &str) -> usize {
        let conns: Vec<ConnId> = {
            let peers = self.state.peers.read().await;
            peers
                .get(user)
                .map(|m| m.keys().copied().collect())
                .unwrap_or_default()
        };
        for conn_id in conns.iter().copied() {
            disconnect_conn(&self.state, user, conn_id).await;
        }
        conns.len()
    }

    /// 只断开该用户绑在某设备上的连接（设备撤销精确打击）。
    /// `device_id` 来自 `ClientHello`（记在 `conn_devices` 表），
    /// 未认领设备的连接（空 device_id）不会被误伤。返回是否真的断开了连接。
    ///
    /// `conn_devices` 只存 `ConnId -> device_id`，没有归属信息；而 `device_id`
    /// 是客户端自称的，两个用户完全可能撞名。所以这里必须再按 `peers[user]`
    /// 过滤：否则 A 用户的撤销请求会把 B 用户同 device_id 的连接关掉。
    pub async fn disconnect_device(&self, user: &str, device_id: &str) -> bool {
        // 先收集同名的候选连接（可能 0..n 个，跨用户），再挑出确实属于 `user` 的。
        let candidates: Vec<ConnId> = {
            let devices = self.state.conn_devices.read().await;
            devices
                .iter()
                .filter(|(_, d)| d.as_str() == device_id)
                .map(|(c, _)| *c)
                .collect()
        };
        if candidates.is_empty() {
            return false;
        }
        let owned = {
            let peers = self.state.peers.read().await;
            peers.get(user).and_then(|conns| {
                candidates
                    .into_iter()
                    .find(|conn_id| conns.contains_key(conn_id))
            })
        };
        match owned {
            Some(c) => {
                disconnect_conn(&self.state, user, c).await;
                true
            }
            None => false,
        }
    }

    /// Attaches an already-established transport (WS route path, ADR-8):
    /// identical lifecycle to a QUIC connection — Hello, bind, drain, serve.
    pub fn attach_transport(&self, conn: PeerConn) -> tokio::task::JoinHandle<()> {
        let state = self.state.clone();
        self.state.conn_tasks.spawn(async move {
            // WS 载体无 ConnCloser：主动撤销走 `PeerConn::close`（发 Close 帧）。
            if let Err(err) = serve_transport(state, conn, None, None).await {
                eprintln!("[mq-hub] attached conn error: {err:#}");
            }
        })
    }

    /// Whether `user` has a live connection bound on any hub in the mesh
    /// (route table, so it is true across nodes). WP-06/WP-08 presence.
    pub async fn is_online(&self, user: &str) -> bool {
        self.state
            .router
            .routes
            .route_of(user)
            .await
            .map(|r| r.is_some())
            .unwrap_or(false)
    }

    /// 以某个用户身份提交一条消息，走**与 QUIC 帧完全相同**的路径：
    /// 发送者校验 → 投递策略 → 落库 → 镜像信箱 → 扇出。
    ///
    /// 给 HTTP 控制面（`POST /api/conv/{c}/send`）用。刻意不新写一条发送路径：
    /// 两套发送逻辑迟早会在"镜像了没""撤回了没"上分叉。
    pub async fn submit(&self, sender: &str, env: &Envelope) -> anyhow::Result<()> {
        handle_inbound(&self.state, sender, env).await
    }

    pub async fn publish(&self, env: &Envelope) -> anyhow::Result<()> {
        route_envelope(&self.state, env, true).await
    }

    /// Messages stored for a conversation, when this hub has a store attached.
    pub fn messages_of(
        &self,
        conv_id: &str,
    ) -> anyhow::Result<Vec<wxlike_core::store::StoredMessage>> {
        match &self.state.storage {
            Some(store) => store.list_messages(conv_id),
            None => anyhow::bail!("hub has no message store configured"),
        }
    }
}
/// Fixed-capacity FIFO of seen msg_ids: evicts the oldest once full.
pub(super) struct MsgIdLru {
    cap: usize,
    order: VecDeque<MsgId>,
    seen: HashSet<MsgId>,
}
impl MsgIdLru {
    fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            order: VecDeque::new(),
            seen: HashSet::new(),
        }
    }

    /// True when `id` had already been seen (i.e. this frame is a duplicate).
    pub(super) fn check_and_insert(&mut self, id: MsgId) -> bool {
        if !self.seen.insert(id) {
            return true;
        }
        self.order.push_back(id);
        while self.order.len() > self.cap {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        false
    }

    /// 回滚一次原子占位：可失败操作（落库/路由/撤回）失败后调用，让客户端
    /// 重试不会被去重表吞掉。幂等：未占位时是 no-op。
    pub(super) fn remove(&mut self, id: MsgId) {
        if self.seen.remove(&id) {
            self.order.retain(|seen| *seen != id);
        }
    }

    fn len(&self) -> usize {
        self.seen.len()
    }
}
/// 把 `MqHubOptions` 的每个字段搬进共享状态；`cert_dir` 只用于建 endpoint。
pub(super) fn build_hub_state(
    hub_id: String,
    router: MqRouter,
    options: MqHubOptions,
) -> Arc<HubState> {
    let MqHubOptions {
        offline,
        storage,
        archive_writer,
        delivery_outbox,
        mailbox,
        dedup_cap,
        membership,
        reclaim_idle_ms,
        push_hook,
        policy,
        auth,
        cert_dir: _,
        limits,
    } = options;
    Arc::new(HubState {
        peers: Arc::new(RwLock::new(HashMap::new())),
        next_conn: std::sync::atomic::AtomicU64::new(1),
        router,
        offline,
        storage,
        archive_writer,
        delivery_outbox,
        mailbox,
        seen: Arc::new(Mutex::new(MsgIdLru::new(dedup_cap))),
        reclaim_idle_ms,
        membership,
        push_hook,
        policy,
        auth,
        inflight: Arc::new(InflightLedger::with_cap(limits.max_inflight_per_conn)),
        preauth: PreauthBudget::new(limits.max_preauth_conns, limits.max_preauth_conns_per_ip),
        limits,
        user_rate: Arc::new(RwLock::new(HashMap::new())),
        subscriptions: Arc::new(RwLock::new(HashMap::new())),
        route_generations: Arc::new(RwLock::new(HashMap::new())),
        conn_devices: Arc::new(RwLock::new(HashMap::new())),
        conn_closers: Arc::new(RwLock::new(HashMap::new())),
        metrics: crate::metrics::HubMetrics::new(hub_id.clone()),
        conn_tasks: tokio_util::task::TaskTracker::new(),
        shutdown: tokio_util::sync::CancellationToken::new(),
        hub_id,
    })
}
/// Dedup cache occupancy, exposed for tests and metrics.
pub async fn dedup_len(handle: &HubHandle) -> usize {
    handle.state.seen.lock().await.len()
}
