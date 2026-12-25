//! 内容持久化与投递：归档/信箱镜像、收件人过滤、扇出任务、离线补发与本地写。

use std::sync::Arc;

use wxlike_core::types::MsgBody;
use wxlike_core::Envelope;
use wxlike_core::Store;

use crate::conn::PeerConn;
use crate::delivery::Pending;
use crate::proto::Negotiated;
use crate::wire::WireFrame;

use super::guards::check_replay;
use super::model::{ConnId, DELIVER_ABORT_TIMEOUT_MS, DELIVER_WRITE_TIMEOUT_MS};
use super::routing::{deliver_via_route, RouteOutcome};
use super::state::HubState;
use super::store_offload::offload_store;

/// Parse a parked frame into the ledger key: which conversation, which seq.
///
/// A frame we cannot parse is still tracked (`Pending::opaque`), but it can only
/// be retired by the store lease — a cursor ack must never silently credit it.
fn pending_of(store_id: i64, claim_token: &str, frame: &[u8]) -> Pending {
    let pending = match WireFrame::from_bytes(frame) {
        Ok(WireFrame::Msg(env)) => Pending::sequenced(store_id, env.conv_id, env.seq),
        _ => Pending::opaque(store_id),
    };
    pending.with_claim_token(claim_token)
}
/// Flush what is parked for `user` on this connection.
///
/// **v2**: a frame leaves the offline store when the write succeeded (the old
/// behaviour, kept for peers that cannot ack). **v3 with `StoredAck`**: the row
/// stays until the client sends `Ack{stored_cursor}`; a write only moves it into
/// the connection's bounded in-flight window.
///
/// Frames are claimed in batches and **never drained in one transaction**
/// (issue #10): taking everything out before sending is what lost the tail of a
/// half-finished flush.
pub(super) async fn flush_parked(
    state: &Arc<HubState>,
    conn: &PeerConn,
    conn_id: ConnId,
    user_id: &str,
    device_id: &str,
    negotiated: Negotiated,
) -> usize {
    const CLAIM_BATCH: usize = 64;
    let mut total = 0usize;
    // 没认领设备的旧连接只领 any-device 行；不能把别的设备专项补发偷走。
    let device = (!device_id.is_empty()).then_some(device_id);
    loop {
        let batch = match state.offline.claim(user_id, device, CLAIM_BATCH).await {
            Ok(b) => b,
            Err(err) => {
                eprintln!("[mq-hub] offline claim failed: {err:#}");
                break;
            }
        };
        if batch.is_empty() {
            break;
        }
        tracing::info!(
            hub = %state.hub_id,
            user = %user_id,
            device = %device_id,
            count = batch.len(),
            stored_ack = negotiated.stored_ack,
            "flushing parked messages"
        );
        let (delivered, stop) =
            flush_batch(state, conn, conn_id, user_id, &batch, negotiated).await;
        state.metrics.offline_parked(-(delivered as i64));
        total += delivered;
        if stop || delivered < batch.len() {
            // 连接已断 / inflight 溢出 / 写入失败：剩余行等下一次 Hello 或唤醒，
            // 不在本轮继续认领，避免溢出释放的旧行被立刻重投形成死循环洪泛。
            break;
        }
    }
    total
}
/// Write one claimed batch, retiring or tracking each row as it goes.
///
/// Returns `(rows_resolved, stop_draining)`: `rows_resolved` counts rows that
/// were written **or** deliberately dropped (expired); `stop_draining` is true
/// when the caller must stop claiming further batches this round (socket write
/// failure or inflight overflow). Anything from the first failed write on is
/// released immediately: it stays leased for 30 s otherwise, for nothing.
async fn flush_batch(
    state: &Arc<HubState>,
    conn: &PeerConn,
    conn_id: ConnId,
    user_id: &str,
    batch: &[crate::offline::ClaimedFrame],
    negotiated: Negotiated,
) -> (usize, bool) {
    let mut delivered = 0usize;
    for (idx, claimed) in batch.iter().enumerate() {
        let id = &claimed.id;
        let frame = &claimed.frame;
        // AR-6（#30）：过期的秘密会话帧不再补发，ack 即丢弃（与 HTTP 检索面的
        // TTL 过滤同口径）。QUIC 与 WS 都走这一条补发路径，一处判定即全覆盖。
        if expired_secret_frame(state.policy.as_deref(), frame).await {
            drop_parked(
                state,
                *id,
                &claimed.claim_token,
                user_id,
                "expired secret-chat frame",
            )
            .await;
            // 过期帧已被 ack 移除，算“处理完”，否则 delivered < len 会让排空
            // 循环误判为写失败而提前中断，漏掉后面的有效离线帧。
            delivered += 1;
            continue;
        }
        if conn.send_frame(frame).await.is_err() {
            release_from(state, batch, idx).await;
            eprintln!("[mq-hub] parked deliver to {user_id} failed: socket write");
            return (delivered, true);
        }
        delivered += 1;
        let overflowed =
            track_written(state, conn_id, *id, &claimed.claim_token, frame, negotiated).await;
        if overflowed {
            // 客户端停止 ack、inflight 窗口溢出：立刻停止本轮排空，把尚未写的
            // 尾部放回队列，等下一次唤醒/Hello 再试。否则溢出释放的旧行会被
            // 立即重新认领，形成“释放→重投→再溢出”的死循环洪泛。
            release_from(state, batch, idx + 1).await;
            return (delivered, true);
        }
    }
    (delivered, false)
}
/// Put an unwritten tail back on the queue.
///
/// The rest of the batch is unreachable once one write fails: releasing it now is
/// what keeps a dead socket from holding 64 rows leased for 30 seconds.
async fn release_from(state: &Arc<HubState>, batch: &[crate::offline::ClaimedFrame], from: usize) {
    for claimed in batch.iter().skip(from) {
        let id = claimed.id;
        if let Err(e) = state.offline.release(id, &claimed.claim_token).await {
            eprintln!("[mq-hub] offline release {id} failed: {e:#}");
        }
    }
}
/// A write succeeded: either hand the row to the in-flight window (v3) or retire
/// it on the spot (v2, the pre-stored-ack behaviour).
///
/// Returns `true` when the in-flight window overflowed and the caller should stop
/// draining this round (the overflowed rows were already released to offline).
async fn track_written(
    state: &Arc<HubState>,
    conn_id: ConnId,
    id: i64,
    claim_token: &str,
    frame: &[u8],
    negotiated: Negotiated,
) -> bool {
    if !negotiated.stored_ack {
        // ack 失败不该让已经发出的条目再发一遍；下一轮 claim 会因为 lease 未过期
        // 而跳过它们，最坏是重复一次。
        if let Err(err) = state.offline.ack(id, claim_token).await {
            eprintln!("[mq-hub] offline ack {id} failed: {err:#}");
        }
        return false;
    }
    state.metrics.inflight_unacked(1);
    let overflow = state
        .inflight
        .record(conn_id, pending_of(id, claim_token, frame));
    if overflow.is_empty() {
        return false;
    }
    // the client stopped acking: put the oldest rows back rather than dropping
    state.metrics.inflight_unacked(-(overflow.len() as i64));
    state.metrics.limit_dropped("max_inflight_per_conn");
    for p in &overflow {
        let _ = state.offline.release(p.store_id, &p.claim_token).await;
    }
    tracing::warn!(hub = %state.hub_id, conn = conn_id, count = overflow.len(), "inflight window overflow: oldest requeued");
    true
}
/// Drop a parked row for a reason that is not a client acknowledgement.
async fn drop_parked(state: &Arc<HubState>, id: i64, claim_token: &str, user_id: &str, why: &str) {
    if let Err(err) = state.offline.ack(id, claim_token).await {
        eprintln!("[mq-hub] offline ack {id} ({why}) failed: {err:#}");
    }
    tracing::info!(hub = %state.hub_id, user = %user_id, id, why, "dropped parked frame");
}
/// 归档一帧；`append` 的唯一索引决定并发胜者。
fn archive_content(store: &Store, env: &mut Envelope) -> anyhow::Result<()> {
    // 唯一索引决定并发胜者，冲突帧必须在镜像与投递前退出。
    if store.append(env, false)?.is_none() {
        check_replay(store, env)?;
    }
    Ok(())
}
/// 把内容帧镜像进信箱，并把信箱序号写回 envelope。
///
/// `d-` 前缀 = 直聊，其余按群处理；频道的消息不走这里（由
/// `platform::send_channel_message` 直接写信箱）。镜像失败只打印，不阻断投递。
pub(super) async fn mirror_content(
    mailbox: &dyn wxlike_message::MessageStorePort,
    env: &mut Envelope,
) {
    let Some((type_id, payload)) = wxlike_message::mirror_of(env) else {
        return;
    };
    let owner = if env.conv_id.starts_with("d-") {
        wxlike_message::OwnerType::Direct
    } else {
        wxlike_message::OwnerType::Group
    };
    let msg_id = hex::encode(env.msg_id);
    match mailbox
        .append(
            (owner, &env.conv_id),
            &env.sender,
            &type_id,
            &msg_id,
            &payload,
        )
        .await
    {
        Ok(Some(seq)) => env.seq = seq,
        // 重复 msg_id：信箱已有这一条，沿用原消息的序号；不能用当前
        // conversation head，否则并发 duplicate 会拿到一个更新的 seq。
        Ok(None) => {
            if let Ok(Some(seq)) = mailbox.seq_of((owner, &env.conv_id), &msg_id).await {
                env.seq = seq;
            }
        }
        // 镜像失败不该阻断投递：归档已成功，用户仍能收到消息
        Err(err) => eprintln!("[mq-hub] mailbox mirror failed: {err}"),
    }
}
/// 归档 + 信箱镜像。`append` 的唯一索引决定并发胜者；镜像失败不阻断投递。
pub(super) async fn persist_content(
    state: &Arc<HubState>,
    env: &mut Envelope,
) -> anyhow::Result<()> {
    if let Some(writer) = &state.archive_writer {
        // #684 3B-3a：PG/端口后端——归档正文写走纯 async 端口（M037 表），
        // 不碰节点本地 Store；重复 msg_id 与 legacy archive_content 一样做重放校验。
        if writer.append_archive(env, false).await?.is_none() {
            super::guards::check_replay_port(writer.as_ref(), env).await?;
        }
    } else if let Some(store) = &state.storage {
        // SQLite legacy 路径：同步 Store 归档放到 blocking pool，避免并发发送
        // 占满 Tokio worker、拖垮同运行时的 MqHub 投递定时器。
        let store = store.clone();
        let mut owned = env.clone();
        owned = offload_store(store, move |store| {
            archive_content(store, &mut owned)?;
            Ok(owned)
        })
        .await?;
        *env = owned;
    }
    if let Some(mailbox) = &state.mailbox {
        // `mailbox: &Arc<dyn MessageStorePort>`；显式 `as_ref()` 取 `&dyn`，
        // 避免 `&Arc<dyn>` 到 `&dyn` 的 deref coercion 在 async fn 形参处不生效（E0277）。
        mirror_content(mailbox.as_ref(), env).await;
    }
    Ok(())
}
/// 内容帧的收件人：群按成员表（去掉发送者），直聊按 `to`。
pub(super) fn content_recipients(env: &Envelope, members: Option<&[String]>) -> Vec<String> {
    match members {
        Some(members) => members
            .iter()
            .filter(|m| *m != &env.sender)
            .cloned()
            .collect(),
        None => env.to.clone(),
    }
}
/// 把内容帧交给每个**还没收到**的收件人，成功的当场记进投递任务。
///
/// 并发写（每个 peer 有自己的写锁），但每个收件人的结果单独记账——这正是
/// 旧实现缺的那一半：要么整批成功，要么整批不知道。
/// 过滤重复收件人后的待投递集合；`None` = 全部已投递，整轮可跳过。
async fn pending_recipients(
    state: &Arc<HubState>,
    unique: Vec<String>,
    msg_key: &str,
) -> Option<Vec<String>> {
    if msg_key.is_empty() {
        return Some(unique);
    }
    if let Some(outbox) = &state.delivery_outbox {
        return match outbox.pending_deliveries(msg_key).await {
            Ok(list) if list.is_empty() => None,
            Ok(list) => Some(list),
            Err(err) => {
                eprintln!("[mq-hub] read delivery outbox failed: {err:#}");
                Some(unique)
            }
        };
    }
    let Some(store) = &state.storage else {
        return Some(unique);
    };
    let store = store.clone();
    let key = msg_key.to_owned();
    match offload_store(store, move |store| store.pending_deliveries(&key)).await {
        Ok(list) if list.is_empty() => None,
        Ok(list) => Some(list),
        Err(err) => {
            eprintln!("[mq-hub] read delivery outbox failed: {err:#}");
            Some(unique)
        }
    }
}
/// 为单个收件人起一个投递任务；编码失败也包成同一个任务形状。
fn spawn_delivery(
    state: &Arc<HubState>,
    env: &Envelope,
    rcpt: String,
) -> tokio::task::JoinHandle<(String, anyhow::Result<RouteOutcome>)> {
    let frame = match WireFrame::Msg(mention_variant(env, &rcpt)).to_bytes() {
        Ok(frame) => frame,
        Err(err) => return tokio::spawn(async move { (rcpt, Err(err)) }),
    };
    let state = state.clone();
    tokio::spawn(async move {
        let outcome = deliver_via_route(&state, &rcpt, &frame, true).await;
        (rcpt, outcome)
    })
}
/// 投递成功后记进任务表；失败只进日志，下一轮 patrol 会重领。
pub(super) async fn mark_content_delivered(state: &Arc<HubState>, msg_key: &str, rcpt: &str) {
    if msg_key.is_empty() {
        return;
    }
    if let Some(outbox) = &state.delivery_outbox {
        if let Err(err) = outbox.mark_delivered(msg_key, rcpt).await {
            eprintln!("[mq-hub] mark delivered {msg_key}/{rcpt} failed: {err:#}");
        }
        return;
    }
    let Some(store) = &state.storage else {
        return;
    };
    let store = store.clone();
    let key = msg_key.to_owned();
    let rcpt_owned = rcpt.to_owned();
    if let Err(err) =
        offload_store(store, move |store| store.mark_delivered(&key, &rcpt_owned)).await
    {
        eprintln!("[mq-hub] mark delivered {msg_key}/{rcpt} failed: {err:#}");
    }
}
pub(super) async fn fanout_content(
    state: &Arc<HubState>,
    env: &Envelope,
    recipients: &[String],
    msg_key: &str,
) -> anyhow::Result<()> {
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<String> = recipients
        .iter()
        .filter(|r| seen.insert((*r).clone()))
        .cloned()
        .collect();
    if unique.is_empty() {
        return Ok(());
    }
    // 有归档才有任务表；没有归档（纯路由）就退回"每个人都投一遍"。
    let Some(pending) = pending_recipients(state, unique, msg_key).await else {
        return Ok(());
    };

    let tasks = pending
        .iter()
        .map(|rcpt| spawn_delivery(state, env, rcpt.clone()));

    let mut first_error = None;
    for task in futures_util::future::join_all(tasks).await {
        let (rcpt, outcome) = match task {
            Ok(pair) => pair,
            Err(err) => {
                first_error.get_or_insert(anyhow::anyhow!("fan-out task panicked: {err}"));
                continue;
            }
        };
        match outcome {
            Ok(RouteOutcome::Delivered) => mark_content_delivered(state, msg_key, &rcpt).await,
            // 远端只是入队成功；真正退休要等目标 hub 的 DeliveryReceipt。
            Ok(RouteOutcome::RemoteQueued) => {}
            Err(err) => {
                first_error.get_or_insert(err);
            }
        }
    }
    match first_error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}
/// 落一份 any-device 离线帧：路由完全未知、或没认领设备的旧连接。
pub(super) async fn park(state: &Arc<HubState>, user: &str, frame: &[u8]) -> anyhow::Result<()> {
    park_targets(state, user, &[None], frame).await
}
/// 落进收件人的离线队列（durable inbox，claim/ack + lease）。
///
/// 每个目标最多一行：设备专项行只由该设备 claim，any-device 行任一台可领。
/// 多行入队不是单事务；中途失败时已落的行保留（同 msg_id 重试会被客户端
/// 去重），调用方仍看到 `Err`，outbox 不会提前退休。
pub(super) async fn park_targets(
    state: &Arc<HubState>,
    user: &str,
    targets: &[Option<&str>],
    frame: &[u8],
) -> anyhow::Result<()> {
    let mut parked = 0i64;
    let mut first_error = None;
    for device in targets {
        match state.offline.enqueue(user, *device, frame.to_vec()).await {
            Ok(()) => parked += 1,
            Err(err) if first_error.is_none() => first_error = Some(err),
            Err(_) => {}
        }
    }
    if parked > 0 {
        state.metrics.offline_parked(parked);
        tracing::debug!(
            hub = %state.hub_id,
            user,
            parked,
            "recipient offline, frame parked"
        );
        notify_offline(state, user, frame);
    }
    match first_error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}
/// Push 只按用户通知一次，不按设备重复触发。
fn notify_offline(state: &Arc<HubState>, user: &str, frame: &[u8]) {
    let Some(hook) = state.push_hook.clone() else {
        return;
    };
    let env = WireFrame::from_bytes(frame).ok().and_then(|f| match f {
        WireFrame::Msg(env) => Some(env),
        _ => None,
    });
    if let Some(env) = env {
        // fire-and-forget: push failure must not roll back the park
        let user = user.to_string();
        tokio::spawn(async move { hook.user_offline(&user, &env).await });
    }
}
/// The `@mention` payload carries the plain text plus who was named. Non-named
/// members receive the plain text; named members receive the marked form.
pub(super) fn mention_variant(env: &Envelope, rcpt: &str) -> Envelope {
    let mut out = env.clone();
    out.to = vec![rcpt.to_string()];
    if let MsgBody::Custom { kind, payload } = &env.body {
        if kind == wxlike_core::custom_kind::MENTION {
            let named: Vec<String> = payload
                .get("user_ids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let text = payload
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if !named.iter().any(|n| n == rcpt) {
                // not addressed to this member: strip the mention marker
                out.body = MsgBody::Text(text);
            }
        }
    }
    out
}
/// Write one frame to EVERY live connection of `user` (multi-device fan-out,
/// ADR-4). A user with two phones sees each message on both.
///
/// 一次用户级投递的在线结果。`failed_devices` 是已知设备 ID 的失败连接；
/// `failed_unknown` 是没认领设备的旧连接（只能落 any-device 行）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DeliveryWrite {
    pub(super) written: usize,
    pub(super) failed_devices: Vec<String>,
    pub(super) failed_unknown: usize,
}
impl DeliveryWrite {
    pub(super) fn all_written(&self) -> bool {
        self.written > 0 && self.failed_devices.is_empty() && self.failed_unknown == 0
    }

    pub(super) fn no_live_connections(&self) -> bool {
        self.written == 0 && self.failed_devices.is_empty() && self.failed_unknown == 0
    }
}
/// 写一条连接的一帧，超时/失败时废弃整条连接。返回是否写成功。
pub(super) async fn write_frame_to(conn: &PeerConn, user: &str, frame: &[u8]) -> bool {
    let write = tokio::time::timeout(
        std::time::Duration::from_millis(DELIVER_WRITE_TIMEOUT_MS),
        conn.send_frame(frame),
    )
    .await;
    match write {
        Ok(Ok(())) => true,
        Ok(Err(err)) => {
            eprintln!("[mq-hub] deliver to {user} failed: {err}");
            abort_after_write_failure(conn, user).await;
            false
        }
        Err(_) => {
            eprintln!("[mq-hub] deliver to {user} timed out after {DELIVER_WRITE_TIMEOUT_MS}ms");
            abort_after_write_failure(conn, user).await;
            false
        }
    }
}
/// 向 `user` 的**每条**在线连接写一帧（多设备 fan-out，ADR-4）。
///
/// 返回逐连接结果，而不是只返回成功数：调用方必须能区分"全部成功"与
/// "一台成功一台超时"。超时/写失败后主动 [`PeerConn::abort`]，把半帧流废掉，
/// 避免后续帧接在半帧后造成协议错位。
pub(super) async fn deliver_to(state: &Arc<HubState>, user: &str, frame: &[u8]) -> DeliveryWrite {
    let conns: Vec<(ConnId, PeerConn)> = {
        let map = state.peers.read().await;
        match map.get(user) {
            Some(c) => c.iter().map(|(id, conn)| (*id, conn.clone())).collect(),
            None => return DeliveryWrite::default(),
        }
    };
    let mut out = DeliveryWrite::default();
    for (conn_id, conn) in conns {
        if write_frame_to(&conn, user, frame).await {
            out.written += 1;
            continue;
        }
        // 只按这一条失败连接查设备名，禁止 `conn_devices` 整表 clone：
        // 群扇出 G 人 × 在线 N 连接时旧实现产生 G*N 次整表堆拷贝。
        let device = {
            let devices = state.conn_devices.read().await;
            devices.get(&conn_id).cloned()
        };
        match device {
            Some(device) if !device.is_empty() => out.failed_devices.push(device),
            _ => out.failed_unknown += 1,
        }
    }
    out.failed_devices.sort_unstable();
    out.failed_devices.dedup();
    out
}
/// 写失败后的连接废弃。abort 本身也加超时：载体坏了不能把投递循环卡死。
async fn abort_after_write_failure(conn: &PeerConn, user: &str) {
    if tokio::time::timeout(
        std::time::Duration::from_millis(DELIVER_ABORT_TIMEOUT_MS),
        conn.abort(),
    )
    .await
    .is_err()
    {
        eprintln!("[mq-hub] abort for {user} timed out after {DELIVER_ABORT_TIMEOUT_MS}ms");
    }
}
/// P3 策略裁决：返回 Deliver（可能是收件集收窄后的副本）或 Drop。
///
/// * 群帧：查一次 `muted`（全员禁言对管理员的豁免在实现方内部裁决）；
/// * 直发帧：逐收件人查 `blocked` + `direct_allowed`，收件集只保留通过者；
///   全部被拦 → Drop（不落库、不暂存——被拉黑者的消息无痕迹）。
///
/// AR-6（#30）：这一帧是否已过秘密会话的 TTL（不再补发）。
/// 只有内容帧受约束；回执/撤回/系统帧豁免（撤回要在过期后仍能到达）。
async fn expired_secret_frame(
    policy: Option<&dyn crate::policy::DeliveryPolicy>,
    raw: &[u8],
) -> bool {
    let Some(policy) = policy else {
        return false;
    };
    // 离线库存的是序列化帧；解不开的帧不归 TTL 管（原样补发，由解码侧报错）。
    // 必须走带长度上限的 WireFrame::from_bytes，避免畸形长度前缀在反序列化时 OOM。
    let Ok(WireFrame::Msg(env)) = WireFrame::from_bytes(raw) else {
        return false;
    };
    if env.is_recall() || env.receipt.is_some() {
        return false;
    }
    if matches!(env.body, wxlike_core::MsgBody::Notice(_)) {
        return false;
    }
    let Some(ttl_ms) = policy.secret_ttl_ms(&env.conv_id).await else {
        return false;
    };
    env.sent_at_ms.saturating_add(ttl_ms) < wxlike_core::types::now_ms()
}
