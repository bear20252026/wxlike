//! 路由与投递决策：路由表查询、跨 hub 转发、本地写、广播与租约续租。

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Context as _;
use tokio::sync::RwLock;
use tokio::task::JoinHandle;
use wxlike_core::types::NO_MSG_ID;
use wxlike_core::Envelope;
use wxlike_mq::hub_queue;

use crate::conn::PeerConn;
use crate::wire::WireFrame;

use super::delivery::{
    deliver_to, mark_content_delivered, mention_variant, park, park_targets, write_frame_to,
};
use super::state::{HubState, Peers};

/// 路由租约续租（issue #20）。只有带租约的路由表才需要：内存表
/// `lease_ttl_ms() == 0`，起这个循环纯属空转。
///
/// 没有它，一台崩溃的 hub 会让**所有**曾经连过的用户永远路由到它身上——
/// 消息发进黑洞。有了租约，续租停止 = 路由过期 = 调用方重路由或落离线队列。
pub(super) fn spawn_route_renewal(state: Arc<HubState>) -> Option<JoinHandle<()>> {
    let lease_ms = state.router.routes.lease_ttl_ms();
    if lease_ms == 0 {
        return None;
    }
    let routes = state.router.routes.clone();
    let peers = state.peers.clone();
    let gens = state.route_generations.clone();
    let hub_id = state.hub_id.clone();
    let period = std::time::Duration::from_millis((lease_ms / 3).max(1));
    Some(tokio::spawn(async move {
        loop {
            tokio::time::sleep(period).await;
            renew_routes_once(&routes, &peers, &gens, &hub_id).await;
        }
    }))
}
/// 给本 hub 上还绑着的每个用户续租一次。`peers` 是权威：连接断开的用户
/// 已经不在表里，续租循环不会给他们续命。
async fn renew_routes_once(
    routes: &Arc<dyn wxlike_mq::RouteTable>,
    peers: &Peers,
    gens: &Arc<RwLock<HashMap<String, u64>>>,
    hub_id: &str,
) {
    let users: Vec<String> = peers.read().await.keys().cloned().collect();
    for user in users {
        renew_one_route(routes, gens, hub_id, &user).await;
    }
}
async fn renew_one_route(
    routes: &Arc<dyn wxlike_mq::RouteTable>,
    gens: &Arc<RwLock<HashMap<String, u64>>>,
    hub_id: &str,
    user: &str,
) {
    // With generations the renew is a CAS: a hub that lost the row
    // (its connection was replaced) must not keep it alive.
    let gen = gens.read().await.get(user).copied().unwrap_or(0);
    let renewed = if gen == 0 {
        routes.renew_user(user, hub_id).await.map(|_| true)
    } else {
        routes.renew_route(user, hub_id, gen).await
    };
    match renewed {
        Ok(true) => {}
        Ok(false) => {
            gens.write().await.remove(user);
            tracing::debug!(hub = %hub_id, user, "route lease renew refused: no longer ours");
        }
        Err(err) => eprintln!("[mq-hub] renew route {user} failed: {err:#}"),
    }
}
/// Decode and route one payload taken off the queue.
/// 处理一条从 MQ 取来的帧（别的 hub 投给我们的）。
///
/// `Ok` = **已经交出去了**（写进实时连接，或落进收件人的离线队列），可以 ack；
/// `Err` = 没交出去，**不要 ack**——让 lease 到期后由 patrol 重投（issue #9）。
/// 旧实现在这里无条件返回 `()`，于是"目标 hub 上没人连着"也会被 ack，
/// 消息就只剩源端归档了。
pub(super) async fn deliver_bytes(state: &Arc<HubState>, bytes: &[u8]) -> anyhow::Result<()> {
    match WireFrame::from_bytes(bytes) {
        Ok(WireFrame::Msg(env)) => deliver_envelope(state, &env).await,
        Ok(WireFrame::RoutedMsg {
            source_hub,
            envelope,
        }) => deliver_routed(state, &source_hub, &envelope).await,
        Ok(WireFrame::DeliveryReceipt { msg_key, recipient }) => {
            // 源 hub：目标 hub 已经写成功或落盘，才退休 outbox 里的这个收件人。
            mark_content_delivered(state, &msg_key, &recipient).await;
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(err) => {
            // 坏帧重投一万次也不会变好：吃掉它，别把队列堵死
            eprintln!("[mq-hub] bad frame from mq: {err}");
            Ok(())
        }
    }
}
async fn deliver_routed(
    state: &Arc<HubState>,
    source_hub: &str,
    envelope: &Envelope,
) -> anyhow::Result<()> {
    // 先真正写进实时连接/离线队列，再向源 hub 发回执。回执发布失败
    // 返回 Err，消费循环不 ack，目标 hub 的可靠队列会重投；客户端按
    // msg_id 去重，重投不会变成重复消息。
    deliver_envelope(state, envelope).await?;
    if envelope.msg_id == NO_MSG_ID {
        return Ok(());
    }
    let msg_key = hex::encode(envelope.msg_id);
    for recipient in &envelope.to {
        let receipt = WireFrame::DeliveryReceipt {
            msg_key: msg_key.clone(),
            recipient: recipient.clone(),
        }
        .to_bytes()?;
        state
            .router
            .mq
            .publish(&hub_queue(source_hub), receipt)
            .await
            .context("publish delivery receipt")?;
    }
    Ok(())
}
/// 把一条已解码的信封投到本 hub 的收件人；空 `to` 走尽力广播。
/// 把一条已解码的信封投到本 hub 的收件人；空 `to` 走尽力广播。
async fn deliver_envelope(state: &Arc<HubState>, env: &Envelope) -> anyhow::Result<()> {
    if env.to.is_empty() {
        // 广播帧没有确定的收件人列表，只能尽力而为（#13 会把广播本身收紧）
        deliver_local(state, env).await;
        return Ok(());
    }
    let frame = WireFrame::Msg(env.clone()).to_bytes()?;
    let mut failed = Vec::new();
    for rcpt in &env.to {
        // 到这一步说明**源端**认为收件人在本 hub：只在本 hub 投，
        // 不再按路由转发（否则路由抖动时会来回弹）。
        if deliver_here(state, rcpt, &frame, true).await.is_err() {
            failed.push(rcpt.clone());
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        anyhow::bail!("not delivered to {failed:?}")
    }
}
/// Group conversations fan out by the member table; everything else keeps the
/// directed/broadcast semantics. `park_offline` = also queue for recipients
/// that are away (content frames); transient signals skip the inbox.
pub(super) async fn route_or_fanout(
    state: &Arc<HubState>,
    env: &Envelope,
    members: Option<Vec<String>>,
    park_offline: bool,
) -> anyhow::Result<()> {
    match members {
        Some(members) => {
            let recipients: Vec<String> = members
                .iter()
                .filter(|m| **m != env.sender)
                .cloned()
                .collect();
            fanout(state, env, &recipients, park_offline).await
        }
        None => route_envelope(state, env, park_offline).await,
    }
}
/// Deliver one envelope to each recipient, rebuilding the frame per recipient
/// because an `@mention` is marked only for the people it names.
///
/// Recipients are written concurrently: every peer owns its own `SendStream`
/// mutex, so serializing them just made a single message's fan-out cost grow
/// with group size (200 members ≈ one message's worth of delivery latency,
/// which WP-04 A3's p99 budget cannot absorb).
async fn fanout(
    state: &Arc<HubState>,
    env: &Envelope,
    recipients: &[String],
    park_offline: bool,
) -> anyhow::Result<()> {
    let unique = dedup_recipients(recipients);
    let tasks = unique
        .iter()
        .map(|rcpt| spawn_fanout_delivery(state, env, rcpt, park_offline));
    match first_task_error(futures_util::future::join_all(tasks).await) {
        Some(err) => Err(err),
        None => Ok(()),
    }
}
fn dedup_recipients(recipients: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    recipients
        .iter()
        .filter(|r| seen.insert((*r).clone()))
        .cloned()
        .collect()
}
/// 给单个收件人起一个投递任务；组帧失败也包成任务，让错误走同一条路径。
fn spawn_fanout_delivery(
    state: &Arc<HubState>,
    env: &Envelope,
    rcpt: &str,
    park_offline: bool,
) -> tokio::task::JoinHandle<anyhow::Result<()>> {
    let state = state.clone();
    let rcpt = rcpt.to_string();
    let frame = match WireFrame::Msg(mention_variant(env, &rcpt)).to_bytes() {
        Ok(frame) => frame,
        Err(err) => return tokio::spawn(async move { Err(err) }),
    };
    tokio::spawn(async move {
        deliver_via_route(&state, &rcpt, &frame, park_offline)
            .await
            .map(|_| ())
    })
}
/// 取第一个失败（任务 panic 也算），成功返回 `None`。
fn first_task_error(
    results: Vec<Result<anyhow::Result<()>, tokio::task::JoinError>>,
) -> Option<anyhow::Error> {
    results.into_iter().find_map(|task| match task {
        Ok(Ok(())) => None,
        Ok(Err(err)) => Some(err),
        Err(err) => Some(anyhow::anyhow!("fan-out task panicked: {err}")),
    })
}
/// 按路由把一帧交给一个用户（控制帧与瞬时信号走这里；内容帧走
/// [`fanout_content`]，因为内容帧还要记投递任务）。
///
/// 三条去路：
/// - 在本 hub：写实时连接；写不出去（没连或写失败）且允许离线时落他的离线队列；
/// - 在别的 hub：投给那个 hub 的队列；
/// - 谁都不知道他在哪：落离线队列（`park_offline` 为假时丢弃——typing 这类
///   瞬时信号本来就不该存）。
///
/// 返回 `Err` 表示**没交出去**：调用方据此决定要不要 ack / 记投递失败。
/// 一次投递在**本进程**能确认到哪一步。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RouteOutcome {
    /// 本 hub 写成功或已落 durable inbox，可以由调用方直接退休 outbox。
    Delivered,
    /// 只进了远端 hub 的 MQ；要等目标 hub 的 `DeliveryReceipt` 才能退休。
    RemoteQueued,
}
/// 内容帧多包一层，把源 hub 带给目标；目标写完/落盘后发回执。
/// 没有 msg_id 的瞬时帧不包，避免无意义的回执。
fn routed_payload(source_hub: &str, frame: &[u8]) -> anyhow::Result<Vec<u8>> {
    match WireFrame::from_bytes(frame) {
        Ok(WireFrame::Msg(env)) if env.msg_id != NO_MSG_ID => Ok(WireFrame::RoutedMsg {
            source_hub: source_hub.to_string(),
            envelope: env,
        }
        .to_bytes()?),
        _ => Ok(frame.to_vec()),
    }
}
pub(super) async fn deliver_via_route(
    state: &Arc<HubState>,
    user: &str,
    frame: &[u8],
    park_offline: bool,
) -> anyhow::Result<RouteOutcome> {
    match state.router.routes.route_of(user).await? {
        Some(h) if h == state.hub_id => {
            deliver_here(state, user, frame, park_offline).await?;
            Ok(RouteOutcome::Delivered)
        }
        Some(h) => {
            let payload = routed_payload(&state.hub_id, frame)?;
            state.router.mq.publish(&hub_queue(&h), payload).await?;
            Ok(RouteOutcome::RemoteQueued)
        }
        None if park_offline => {
            park(state, user, frame).await?;
            Ok(RouteOutcome::Delivered)
        }
        // transient signal (typing): a user who is not online simply misses it
        None => Ok(RouteOutcome::Delivered),
    }
}
/// 只在本 hub 投：实时连接优先，写不出去再落离线队列。
pub(super) async fn deliver_here(
    state: &Arc<HubState>,
    user: &str,
    frame: &[u8],
    park_offline: bool,
) -> anyhow::Result<()> {
    let write = deliver_to(state, user, frame).await;
    // 只有**所有**在线设备都写成功才算整个用户已投递。多设备里一台成功、
    // 另一台超时也必须是"未完成"：否则那台设备永远收不到，而 outbox 已退休。
    if write.all_written() {
        return Ok(());
    }
    if !park_offline {
        return Ok(());
    }
    // 失败设备各自留一份专属补发；没认领设备的旧连接只能靠 any-device 行。
    // 客户端按 msg_id 去重，已收到的设备不会重复显示。
    let mut targets: Vec<Option<&str>> = write
        .failed_devices
        .iter()
        .map(|device| Some(device.as_str()))
        .collect();
    if write.failed_unknown > 0 || write.no_live_connections() {
        targets.push(None);
    }
    if targets.is_empty() {
        return Ok(());
    }
    park_targets(state, user, &targets, frame).await
}
/// Deliver locally if recipients are here; publish to their hub otherwise.
/// Empty `to` = broadcast: everyone local except sender, plus every other hub.
/// `park_offline` = queue directed frames whose recipient is away.
pub(super) async fn route_envelope(
    state: &Arc<HubState>,
    env: &Envelope,
    park_offline: bool,
) -> anyhow::Result<()> {
    if env.to.is_empty() {
        return broadcast_envelope(state, env).await;
    }
    // directed traffic uses the same per-recipient path as group fan-out:
    // concurrent writes, parked when the recipient is nowhere online
    fanout(state, env, &env.to, park_offline).await
}
async fn broadcast_envelope(state: &Arc<HubState>, env: &Envelope) -> anyhow::Result<()> {
    // broadcast: everyone local (minus the sender) plus every other hub
    deliver_local(state, env).await;
    let frame = WireFrame::Msg(env.clone()).to_bytes()?;
    // 一个 hub 的 backlog 额度满，不该把后面还在额度内的 hub 一起饿死：
    // 逐个投，记下第一个错误，投完再把错误抛给调用方（发布计数/重试交给
    // 上层，这里不吞错）。
    let mut first_err: Option<anyhow::Error> = None;
    for other in state.router.routes.list_hubs().await? {
        if other == state.hub_id {
            continue;
        }
        if let Err(err) = state
            .router
            .mq
            .publish(&hub_queue(&other), frame.clone())
            .await
        {
            if first_err.is_none() {
                first_err = Some(err);
            }
        }
    }
    if let Some(err) = first_err {
        return Err(err);
    }
    Ok(())
}
/// Write to every local connection except the sender's. Multi-device: each
/// user may hold several conns and all of them get the frame (client-side
/// dedup by msg_id keeps echoes harmless).
async fn deliver_local(state: &Arc<HubState>, env: &Envelope) {
    let frame = match WireFrame::Msg(env.clone()).to_bytes() {
        Ok(f) => f,
        Err(_) => return,
    };
    let targets: Vec<(String, PeerConn)> = {
        let map = state.peers.read().await;
        map.iter()
            .filter(|(user, _)| **user != env.sender)
            .filter(|(user, _)| env.to.is_empty() || env.to.contains(user))
            .flat_map(|(user, conns)| {
                conns
                    .values()
                    .cloned()
                    .map(|conn| (user.clone(), conn))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let tasks: Vec<_> = targets
        .into_iter()
        .map(|(user, conn)| {
            let frame = frame.clone();
            tokio::spawn(async move {
                // 广播同样要 await + 有界：一台慢设备不能拖死整轮广播；
                // 超时后废掉该连接，半帧不会污染后续消息。
                let _ = write_frame_to(&conn, &user, &frame).await;
            })
        })
        .collect();
    futures_util::future::join_all(tasks).await;
}
