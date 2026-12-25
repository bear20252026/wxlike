//! #653 子线 B 回归测试（issue #653 问题 2）：
//!
//! * `release_conn` / `cleanup_last_conn` 的 peers 锁围栏：新连接抢注后旧连接
//!   不得误删新连接的 `user_rate` 与路由；
//! * `generation == 0` 的旧路由表 fail-safe：绝不做无条件非 CAS `unbind_user`；
//! * `handle_resume` / `handle_recall` / `resolve_members` 不得吞掉
//!   `MessageStorePort` 错误，必须向上传播。
//!
//! 这些测试只在 `#[cfg(test)]` 下编译，不进入生产路径。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use wxlike_core::{Envelope, Store};
use wxlike_message::{MessageStorePort, MessageStorePortError, MessageStorePortFuture, OwnerType};
use wxlike_mq::memory::{MemoryMq, MemoryRoutes};
use wxlike_mq::{MqRouter, RouteTable};

use crate::conn::{FrameRx, FrameTx, PeerConn};
use crate::offline::MemoryOffline;
use crate::policy::TokenBucket;

use super::guards::resolve_members;
use super::model::MqHubOptions;
use super::session::{
    cleanup_last_conn, handle_recall, handle_resume, release_conn, Session, CLEAR_ROUTE_TIMEOUT,
};
use super::state::{build_hub_state, HubState};

// ---------------------------------------------------------------------------
// 测试夹具
// ---------------------------------------------------------------------------

struct NoopTx;

#[async_trait::async_trait]
impl FrameTx for NoopTx {
    async fn send_frame(&mut self, _frame: &[u8]) -> anyhow::Result<()> {
        Ok(())
    }
    async fn abort(&mut self) {}
}

struct NoopRx;

#[async_trait::async_trait]
impl FrameRx for NoopRx {
    async fn read_frame(&mut self) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("unused in this test")
    }
}

fn test_conn() -> PeerConn {
    PeerConn::new(Box::new(NoopTx), Box::new(NoopRx))
}

fn test_state(
    routes: Arc<dyn RouteTable>,
    mailbox: Option<Arc<dyn MessageStorePort>>,
    storage: Option<Arc<Store>>,
) -> Arc<HubState> {
    let router = MqRouter::new(Arc::new(MemoryMq::new()), routes);
    let options = MqHubOptions {
        offline: MemoryOffline::new(10),
        mailbox,
        storage,
        ..Default::default()
    };
    build_hub_state("h".into(), router, options)
}

/// 只让被点名的端口方法返回注入错误，其余方法在本测试中不应被调用。
struct FailingMailbox {
    fail: FailKind,
}

#[derive(Clone, Copy)]
enum FailKind {
    Withdraw,
    SyncHint,
    Members,
}

impl FailingMailbox {
    fn new(fail: FailKind) -> Arc<Self> {
        Arc::new(Self { fail })
    }
}

/// 未被本测试覆盖的端口方法统一返回注入错误；若测试意外调用它们会立刻失败，
/// 而不是静默返回假默认值。
macro_rules! stub_port {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        $(
            fn $name<'a>(
                &'a self,
                $($arg: $ty),*
            ) -> MessageStorePortFuture<'a, $ret> {
                let _ = ($($arg,)*);
                Box::pin(async move {
                    Err(MessageStorePortError::BlockingTask(
                        "unexpected MessageStorePort call in fix653 test".into(),
                    ))
                })
            }
        )*
    };
}

impl MessageStorePort for FailingMailbox {
    fn withdraw<'a>(
        &'a self,
        _owner: (OwnerType, &str),
        _msg_id: &str,
        _actor: &str,
    ) -> MessageStorePortFuture<'a, ()> {
        Box::pin(async move {
            if matches!(self.fail, FailKind::Withdraw) {
                return Err(MessageStorePortError::BlockingTask(
                    "injected withdraw failure".into(),
                ));
            }
            Ok(())
        })
    }

    fn sync_hint<'a>(
        &'a self,
        _conv_id: &str,
        _user: &str,
        _device_id: &str,
        _cursor: u64,
    ) -> MessageStorePortFuture<'a, Option<(u64, u64, bool)>> {
        Box::pin(async move {
            if matches!(self.fail, FailKind::SyncHint) {
                return Err(MessageStorePortError::BlockingTask(
                    "injected sync_hint failure".into(),
                ));
            }
            Ok(None)
        })
    }

    fn members<'a>(&'a self, _owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, Vec<String>> {
        Box::pin(async move {
            if matches!(self.fail, FailKind::Members) {
                return Err(MessageStorePortError::BlockingTask(
                    "injected members failure".into(),
                ));
            }
            Ok(Vec::new())
        })
    }

    stub_port! {
        fetch(owner: (OwnerType, &str), after_seq: u64, limit: usize) -> (Vec<wxlike_message::MailMessage>, Option<u64>);
        fetch_before(owner: (OwnerType, &str), before_seq: u64, limit: usize) -> (Vec<wxlike_message::MailMessage>, Option<u64>);
        head_seq(owner: (OwnerType, &str)) -> u64;
        seq_of(owner: (OwnerType, &str), msg_id: &str) -> Option<u64>;
        ack(owner: (OwnerType, &str), user: &str, seq: u64) -> bool;
        unread(owner: (OwnerType, &str), user: &str) -> u64;
        conversations(user: &str, scope: wxlike_message::ConversationScope<'a>, filter: wxlike_message::ConversationFilter, after: Option<&'a wxlike_message::ConversationCursor>, limit: usize) -> wxlike_message::ConversationPage;
        set_conversation_archived(user: &str, conv_id: &str, archived: bool) -> wxlike_message::ConvPrefs;
        append(owner: (OwnerType, &str), sender: &str, type_id: &str, msg_id: &str, payload: &str) -> Option<u64>;
        stored_ack(user: &str, device_id: &str, conv_id: &str, seq: u64) -> bool;
        changes(owner: (OwnerType, &str), since_version: u64, limit: usize) -> (Vec<wxlike_message::MailChange>, Option<u64>);
        withdraw_as(owner: (OwnerType, &str), msg_id: &str, actor: &str) -> ();
        withdraw_within(owner: (OwnerType, &str), msg_id: &str, actor: &str, window_ms: Option<u64>) -> ();
        append_member_change(owner: (OwnerType, &str), user_id: &str, kind: &str, payload: &str) -> u64;
        member_head_version(owner: (OwnerType, &str)) -> u64;
        member_changes_since(owner: (OwnerType, &str), since_version: u64, limit: usize) -> Vec<wxlike_message::MemberChange>;
        clear_local_history(user: &str, conv_id: &str, before_seq: u64) -> u64;
        conversation_prefs(user: &str, conv_id: &str) -> wxlike_message::ConvPrefs;
        sender_of(owner: (OwnerType, &str), msg_id: &str) -> Option<String>;
        reset_member_snapshot(owner: (OwnerType, &str), members: &[String]) -> ();
        sync_plan(owner: (OwnerType, &str), client_version: u64) -> wxlike_message::SyncDirective;
    }
}

/// 不支持世代 CAS 的旧路由表（`generations()` 保持默认 false），
/// 记录 `unbind_user` 调用次数用于锁定 fail-safe 行为。
struct LegacyRoutes {
    inner: Arc<MemoryRoutes>,
    unbind_calls: AtomicUsize,
}

impl LegacyRoutes {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: MemoryRoutes::new(),
            unbind_calls: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl RouteTable for LegacyRoutes {
    async fn bind_user(&self, user: &str, hub_id: &str) -> anyhow::Result<()> {
        self.inner.bind_user(user, hub_id).await
    }
    async fn unbind_user(&self, user: &str, hub_id: &str) -> anyhow::Result<()> {
        self.unbind_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.unbind_user(user, hub_id).await
    }
    async fn route_of(&self, user: &str) -> anyhow::Result<Option<String>> {
        self.inner.route_of(user).await
    }
    async fn register_hub(&self, hub_id: &str) -> anyhow::Result<()> {
        self.inner.register_hub(hub_id).await
    }
    async fn unregister_hub(&self, hub_id: &str) -> anyhow::Result<()> {
        self.inner.unregister_hub(hub_id).await
    }
    async fn list_hubs(&self) -> anyhow::Result<Vec<String>> {
        self.inner.list_hubs().await
    }
}

/// 模拟卡死/永不完成的 Redis `clear_route`（issue #653 残余项 1）。
///
/// 进入 `clear_route` 时先通过 `entered` 精确通知测试（避免 sleep 猜时序），
/// 随后阻塞在 `release` 上，直到测试显式放行或被 `tokio::time::timeout` 取消；
/// 放行后委托给真实 [`MemoryRoutes`] 执行 CAS，因此同一个 mock 可同时覆盖：
/// * 阻塞在 `clear_route` 期间 `state.peers` 写锁未被持有；
/// * 超时后 cleanup 有界返回且不 panic；
/// * 旧世代 CAS 在新世代抢注后被拒、新路由不被删除。
struct BlockingClearRoutes {
    inner: Arc<MemoryRoutes>,
    entered: Arc<Notify>,
    release: Arc<Notify>,
    clear_calls: AtomicUsize,
    clear_generation: AtomicU64,
}

/// 测试侧断言式解包：失败时带上上下文直接 panic，避免在源内测试文件新增 `expect/unwrap`。
fn require_ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("{what}: {err:?}"),
    }
}

impl BlockingClearRoutes {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: MemoryRoutes::new(),
            entered: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
            clear_calls: AtomicUsize::new(0),
            clear_generation: AtomicU64::new(0),
        })
    }

    /// 测试侧等待 `clear_route` 已进入（精确同步，超时即失败而非静默跳过）。
    async fn wait_entered(&self) {
        require_ok(
            tokio::time::timeout(Duration::from_secs(5), self.entered.notified()).await,
            "clear_route 必须被调用",
        );
    }

    /// 放行阻塞中的 `clear_route`，让它继续走真实 CAS。
    fn release_blocked(&self) {
        self.release.notify_one();
    }
}

#[async_trait::async_trait]
impl RouteTable for BlockingClearRoutes {
    async fn bind_user(&self, user: &str, hub_id: &str) -> anyhow::Result<()> {
        self.inner.bind_user(user, hub_id).await
    }
    async fn unbind_user(&self, user: &str, hub_id: &str) -> anyhow::Result<()> {
        self.inner.unbind_user(user, hub_id).await
    }
    async fn route_of(&self, user: &str) -> anyhow::Result<Option<String>> {
        self.inner.route_of(user).await
    }
    async fn register_hub(&self, hub_id: &str) -> anyhow::Result<()> {
        self.inner.register_hub(hub_id).await
    }
    async fn unregister_hub(&self, hub_id: &str) -> anyhow::Result<()> {
        self.inner.unregister_hub(hub_id).await
    }
    async fn list_hubs(&self) -> anyhow::Result<Vec<String>> {
        self.inner.list_hubs().await
    }
    async fn bind_route(&self, user: &str, hub_id: &str) -> anyhow::Result<u64> {
        self.inner.bind_route(user, hub_id).await
    }
    async fn clear_route(&self, user: &str, hub_id: &str, generation: u64) -> anyhow::Result<bool> {
        self.clear_calls.fetch_add(1, Ordering::SeqCst);
        self.clear_generation.store(generation, Ordering::SeqCst);
        self.entered.notify_one();
        // 永不主动完成：测试放行或外层 timeout 取消本 future。
        self.release.notified().await;
        self.inner.clear_route(user, hub_id, generation).await
    }
    fn generations(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------
// release_conn / cleanup_last_conn 围栏
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cleanup_skips_when_a_newer_connection_registered() -> anyhow::Result<()> {
    let routes = MemoryRoutes::new();
    let state = test_state(routes.clone(), None, None);

    // 旧连接 1 及其世代路由。
    state
        .peers
        .write()
        .await
        .insert("u".into(), HashMap::from([(1u64, test_conn())]));
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));
    let gen1 = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen1);

    // 旧连接释放锁后、清理前，新连接 2 抢注（新世代 gen2 + 新桶）。
    state.peers.write().await.insert(
        "u".into(),
        HashMap::from([(1u64, test_conn()), (2u64, test_conn())]),
    );
    let gen2 = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen2);
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));

    // 旧连接的收尾清理必须被 peers 锁内复查拦下。
    cleanup_last_conn(&state, "u", gen1).await;

    assert!(
        state
            .peers
            .read()
            .await
            .get("u")
            .is_some_and(|c| c.contains_key(&2)),
        "新连接必须保留"
    );
    assert!(
        state.user_rate.read().await.contains_key("u"),
        "新连接的 user_rate 桶不得被旧连接误删"
    );
    assert_eq!(
        routes.route_of("u").await?,
        Some("h".to_string()),
        "新连接的路由不得被旧连接 CAS 踢掉"
    );
    assert_eq!(
        state.route_generations.read().await.get("u").copied(),
        Some(gen2),
        "新世代号不得被旧连接清掉"
    );
    Ok(())
}

#[tokio::test]
async fn cleanup_last_conn_clears_when_no_new_registration() -> anyhow::Result<()> {
    let routes = MemoryRoutes::new();
    let state = test_state(routes.clone(), None, None);

    state
        .peers
        .write()
        .await
        .insert("u".into(), HashMap::from([(1u64, test_conn())]));
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));
    let gen = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen);
    // drop 已把旧连接从 peers 摘除。
    state.peers.write().await.remove("u");

    cleanup_last_conn(&state, "u", gen).await;

    assert!(
        !state.user_rate.read().await.contains_key("u"),
        "最后一条连接消失后本地桶应清理"
    );
    assert!(state.route_generations.read().await.is_empty());
    assert_eq!(routes.route_of("u").await?, None);
    Ok(())
}

#[tokio::test]
async fn release_conn_last_device_clears_route_and_bucket() -> anyhow::Result<()> {
    let routes = MemoryRoutes::new();
    let state = test_state(routes.clone(), None, None);

    state
        .peers
        .write()
        .await
        .insert("u".into(), HashMap::from([(1u64, test_conn())]));
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));
    let gen = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen);

    release_conn(&state, "u", 1, gen).await;

    assert!(state.peers.read().await.get("u").is_none());
    assert!(!state.user_rate.read().await.contains_key("u"));
    assert_eq!(routes.route_of("u").await?, None);
    Ok(())
}

#[tokio::test]
async fn release_conn_with_other_devices_keeps_everything() -> anyhow::Result<()> {
    let routes = MemoryRoutes::new();
    let state = test_state(routes.clone(), None, None);

    state.peers.write().await.insert(
        "u".into(),
        HashMap::from([(1u64, test_conn()), (2u64, test_conn())]),
    );
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));
    let gen = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen);

    release_conn(&state, "u", 1, gen).await;

    let peers = state.peers.read().await;
    assert!(peers.get("u").is_some_and(|c| c.contains_key(&2)));
    assert!(state.user_rate.read().await.contains_key("u"));
    assert_eq!(routes.route_of("u").await?, Some("h".to_string()));
    Ok(())
}

#[tokio::test]
async fn legacy_gen0_table_never_unbinds_non_cas() -> anyhow::Result<()> {
    let routes = LegacyRoutes::new();
    let state = test_state(routes.clone(), None, None);

    state
        .peers
        .write()
        .await
        .insert("u".into(), HashMap::from([(1u64, test_conn())]));
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));
    routes.bind_user("u", "h").await?;
    state.peers.write().await.remove("u");

    cleanup_last_conn(&state, "u", 0).await;

    assert_eq!(
        routes.unbind_calls.load(Ordering::SeqCst),
        0,
        "generation==0 无法证明归属时绝不能回退到无条件 unbind_user"
    );
    assert_eq!(
        routes.route_of("u").await?,
        Some("h".to_string()),
        "fail-safe 保留路由行，由下次 bind 覆盖或 TTL 回收"
    );
    assert!(
        !state.user_rate.read().await.contains_key("u"),
        "本地 user_rate 仍由 peers 空集围栏安全清理"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// 残余项 1：cleanup 不得持 peers 写锁跨 clear_route I/O；clear_route 必须有超时
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cleanup_does_not_hold_peers_lock_while_blocked_in_clear_route() -> anyhow::Result<()> {
    let routes = BlockingClearRoutes::new();
    let state = test_state(routes.clone(), None, None);

    // 旧连接的世代路由 + 本地桶；peers 已空（模拟 drop_conn_registrations 摘除）。
    let gen = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen);
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));

    let state2 = state.clone();
    let cleanup = tokio::spawn(async move { cleanup_last_conn(&state2, "u", gen).await });
    routes.wait_entered().await;

    // clear_route 阻塞期间，peers 写锁必须已释放：新连接注册的锁临界区
    // （register_peer 内的 peers.write）必须能立即推进，而不是被卡死的 Redis 拖住。
    let mut peers_guard = require_ok(
        tokio::time::timeout(Duration::from_millis(500), state.peers.write()).await,
        "clear_route 阻塞期间 peers 写锁不得被持有",
    );
    peers_guard.insert("u".into(), HashMap::from([(2u64, test_conn())]));
    drop(peers_guard);
    // 释放后再次获取，确认写锁可反复推进（而非仅第一次超时后碰巧可用）；
    // 守卫在语句结束时立即释放，不跨后续 cleanup 等待。
    let peers_guard_again = require_ok(
        tokio::time::timeout(Duration::from_millis(500), state.peers.write()).await,
        "peers 写锁在插入后必须可再次获取",
    );
    drop(peers_guard_again);

    // 放行阻塞的 clear_route（CAS 命中旧世代），收尾正常结束、不 panic。
    routes.release_blocked();
    let joined = require_ok(
        tokio::time::timeout(Duration::from_secs(5), cleanup).await,
        "cleanup 放行后必须返回",
    );
    require_ok(joined, "cleanup 任务不得 panic");
    Ok(())
}

#[tokio::test]
async fn cleanup_returns_bounded_when_clear_route_times_out() -> anyhow::Result<()> {
    let routes = BlockingClearRoutes::new();
    let state = test_state(routes.clone(), None, None);

    let gen = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen);
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));

    let state2 = state.clone();
    let cleanup = tokio::spawn(async move { cleanup_last_conn(&state2, "u", gen).await });
    routes.wait_entered().await;

    let started = Instant::now();
    let joined = require_ok(
        tokio::time::timeout(CLEAR_ROUTE_TIMEOUT + Duration::from_secs(3), cleanup).await,
        "clear_route 超时后 cleanup 必须有界返回，不能永久挂起",
    );
    require_ok(joined, "cleanup 任务不得 panic");
    let elapsed = started.elapsed();

    // 确实等到了生产超时（而非提前返回），且没有超过外层宽限。
    assert!(
        elapsed >= CLEAR_ROUTE_TIMEOUT - Duration::from_millis(200),
        "cleanup 应在 clear_route 超时后返回，实际仅 {elapsed:?}"
    );
    assert!(
        elapsed < CLEAR_ROUTE_TIMEOUT + Duration::from_secs(3),
        "cleanup 返回超出预期宽限: {elapsed:?}"
    );
    assert_eq!(
        routes.clear_calls.load(Ordering::SeqCst),
        1,
        "clear_route 不得重试/循环调用"
    );
    // 超时取消了卡死的 CAS：mock 在阻塞点之后才调真实 clear_route，故路由行仍在。
    assert_eq!(routes.route_of("u").await?, Some("h".to_string()));
    // 本地裁决在进入网络 I/O 前已完成：桶与世代已摘除。
    assert!(!state.user_rate.read().await.contains_key("u"));
    assert!(state.route_generations.read().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn stale_generation_cas_clear_is_rejected_after_new_binding() -> anyhow::Result<()> {
    let routes = BlockingClearRoutes::new();
    let state = test_state(routes.clone(), None, None);

    // 旧连接世代 gen_old；peers 已空，等待 cleanup 裁决进入 clear_route。
    let gen_old = routes.bind_route("u", "h").await?;
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen_old);
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));

    let state2 = state.clone();
    let cleanup = tokio::spawn(async move { cleanup_last_conn(&state2, "u", gen_old).await });
    routes.wait_entered().await;

    // 旧 cleanup 阻塞在 clear_route 期间，新连接抢注：新世代路由 + 新桶 + peers。
    let gen_new = routes.bind_route("u", "h").await?;
    assert_ne!(gen_old, gen_new);
    state
        .route_generations
        .write()
        .await
        .insert("u".into(), gen_new);
    state
        .user_rate
        .write()
        .await
        .insert("u".into(), TokenBucket::new(10, 10, 0));
    state
        .peers
        .write()
        .await
        .insert("u".into(), HashMap::from([(2u64, test_conn())]));

    // 放行旧世代 CAS clear：表内已是 gen_new，必须被拒（clear_route 返回 false）。
    routes.release_blocked();
    let joined = require_ok(
        tokio::time::timeout(Duration::from_secs(5), cleanup).await,
        "cleanup 必须返回",
    );
    require_ok(joined, "cleanup 任务不得 panic");

    assert_eq!(
        routes.clear_generation.load(Ordering::SeqCst),
        gen_old,
        "clear_route 必须携带捕获的旧世代做 CAS"
    );
    assert_eq!(
        routes.route_of("u").await?,
        Some("h".to_string()),
        "旧世代 CAS 被拒后新连接路由必须保留"
    );
    assert_eq!(
        state.route_generations.read().await.get("u").copied(),
        Some(gen_new),
        "新世代号不得被旧连接收尾清掉"
    );
    assert!(
        state
            .peers
            .read()
            .await
            .get("u")
            .is_some_and(|c| c.contains_key(&2)),
        "新连接必须保留"
    );
    assert!(
        state.user_rate.read().await.contains_key("u"),
        "新连接的 user_rate 桶不得被旧连接误删"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// MessageStorePort 错误传播
// ---------------------------------------------------------------------------

#[tokio::test]
async fn resolve_members_propagates_mailbox_error() {
    let mailbox = FailingMailbox::new(FailKind::Members);
    let state = test_state(MemoryRoutes::new(), Some(mailbox), None);
    let env = Envelope::direct("g1", "alice", vec!["bob".into()], 1, "hi");

    let err = resolve_members(&state, &env)
        .await
        .expect_err("members 查询失败必须向上传播，不能 unwrap_or_default 吞成空名单");
    assert!(
        err.to_string().contains("injected members failure"),
        "实际错误: {err:#}"
    );
}

#[tokio::test]
async fn handle_resume_propagates_sync_hint_error() {
    let mailbox = FailingMailbox::new(FailKind::SyncHint);
    let state = test_state(MemoryRoutes::new(), Some(mailbox), None);
    let conn = test_conn();
    let session = Session {
        user_id: "alice",
        token: "t",
        device_id: "d",
        negotiated: crate::proto::Negotiated::negotiate(3, 0).expect("v3"),
    };

    let err = handle_resume(&state, &conn, &session, 1, "d-alice~bob", 0)
        .await
        .expect_err("sync_hint 失败必须传播，不能 .ok() 吞成无缺口提示");
    assert!(
        err.to_string().contains("injected sync_hint failure"),
        "实际错误: {err:#}"
    );
}

#[tokio::test]
async fn handle_recall_propagates_mailbox_withdraw_error() -> anyhow::Result<()> {
    let store = Arc::new(Store::open(None)?);
    let original = Envelope::direct("d-alice~bob", "alice", vec!["bob".into()], 1, "hello");
    store.append(&original, false)?;
    let recall = Envelope::recall("d-alice~bob", "alice", original.msg_id);
    let mailbox = FailingMailbox::new(FailKind::Withdraw);
    let state = test_state(MemoryRoutes::new(), Some(mailbox), Some(store));

    let err = handle_recall(&state, &recall, None)
        .await
        .expect_err("信箱撤回失败必须传播，不能 let _ = 吞掉后回成功");
    assert!(
        err.to_string().contains("injected withdraw failure"),
        "实际错误: {err:#}"
    );
    Ok(())
}
