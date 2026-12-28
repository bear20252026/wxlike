//! 单连接会话：入站泵、控制帧分派、断线收尾与客户端帧编排。

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use wxlike_core::types::NO_MSG_ID;
use wxlike_core::Envelope;

use crate::conn::PeerConn;
use crate::proto::Negotiated;
use crate::wire::WireFrame;

use super::delivery::{content_recipients, fanout_content, flush_parked, persist_content};
use super::guards::{
    broadcast_shape_ok, check_replay, direct_members, direct_shape_ok, gate_content,
    resolve_members, sender_allowed,
};
use super::handshake::{
    acquire_preauth, authenticate_hello, confirm_hello, read_hello, register_connection,
};
use super::model::ConnId;
use super::routing::{route_envelope, route_or_fanout};
use super::state::{ConnCloser, HubState, PreauthPermit};
use super::store_offload::offload_store;

pub(super) async fn serve_conn(
    conn: quinn::Connection,
    state: Arc<HubState>,
    preauth: Option<PreauthPermit>,
) -> anyhow::Result<()> {
    let peer_ip = conn.remote_address().ip();
    let (send, recv) = conn.accept_bi().await.context("accept control stream")?;
    serve_transport(
        state,
        PeerConn::quic(send, recv).with_peer_ip(peer_ip),
        Some(ConnCloser::Quic(conn)),
        preauth,
    )
    .await
}
/// 一条已认证连接的身份切片（只借用，不复制字符串）。
pub(super) struct Session<'a> {
    pub(super) user_id: &'a str,
    pub(super) token: &'a str,
    pub(super) device_id: &'a str,
    pub(super) negotiated: Negotiated,
}
/// 订阅只记账，授权判定在 `handle_inbound` 的成员/策略检查里。
async fn handle_subscribe(
    state: &Arc<HubState>,
    conn_id: ConnId,
    user_id: &str,
    scopes: &[String],
) -> anyhow::Result<()> {
    let mut subs = state.subscriptions.write().await;
    let held = subs.entry(conn_id).or_insert(0usize);
    if *held + scopes.len() > state.limits.max_subscriptions_per_conn {
        state.metrics.limit_dropped("max_subscriptions_per_conn");
        anyhow::bail!("subscription ceiling exceeded");
    }
    *held += scopes.len();
    drop(subs);
    tracing::debug!(hub = %state.hub_id, user = %user_id, conn = conn_id, scopes = scopes.len(), "v3 subscribe");
    Ok(())
}
/// 客户端确认落库：退休 inflight、清离线行、推进设备信箱游标，再补发队列。
async fn handle_stored_ack(
    state: &Arc<HubState>,
    conn: &PeerConn,
    session: &Session<'_>,
    conn_id: ConnId,
    conv_id: &str,
    stored_cursor: u64,
) -> anyhow::Result<()> {
    let retired = state.inflight.confirm(conn_id, conv_id, stored_cursor);
    if retired.is_empty() {
        return Ok(());
    }
    state.metrics.inflight_unacked(-(retired.len() as i64));
    for p in &retired {
        if let Err(err) = state.offline.ack(p.store_id, &p.claim_token).await {
            eprintln!("[mq-hub] stored-ack retire {} failed: {err:#}", p.store_id);
        }
    }
    // 信箱侧的设备游标：这条设备的"已落库"进度，与账号已读无关
    if let Some(mailbox) = &state.mailbox {
        if let Err(err) = mailbox
            .stored_ack(session.user_id, session.device_id, conv_id, stored_cursor)
            .await
        {
            eprintln!("[mq-hub] stored_ack {conv_id}@{stored_cursor} failed: {err:#}");
        }
    }
    // 窗口腾出来之后把还在队列里的补上（否则要等下一次重连）
    let flushed = flush_parked(
        state,
        conn,
        conn_id,
        session.user_id,
        session.device_id,
        session.negotiated,
    )
    .await;
    tracing::trace!(hub = %state.hub_id, user = %session.user_id, conv = %conv_id, stored_cursor, retired = retired.len(), flushed, "stored ack");
    Ok(())
}
/// v3 断线续传：先补发离线队列，再按设备游标回一个缺口提示。
pub(super) async fn handle_resume(
    state: &Arc<HubState>,
    conn: &PeerConn,
    session: &Session<'_>,
    conn_id: ConnId,
    conv_id: &str,
    cursor: u64,
) -> anyhow::Result<()> {
    let flushed = flush_parked(
        state,
        conn,
        conn_id,
        session.user_id,
        session.device_id,
        session.negotiated,
    )
    .await;
    // 信箱游标查询失败必须向上传播：旧实现 `.ok().flatten()` 把 PG/SQLite 错误
    // 吞成 None，resume 照样回成功，客户端误以为没有缺口（issue #653 问题 2）。
    let hint = if let Some(mailbox) = state.mailbox.as_ref() {
        mailbox
            .sync_hint(conv_id, session.user_id, session.device_id, cursor)
            .await?
    } else {
        None
    };
    if let Some((from_seq, to_seq, gap)) = hint {
        conn.send_frame(
            &WireFrame::Event {
                conv_id: conv_id.to_string(),
                from_seq,
                to_seq,
                gap,
            }
            .to_bytes()?,
        )
        .await
        .context("send event hint")?;
    }
    tracing::debug!(hub = %state.hub_id, user = %session.user_id, conv = %conv_id, cursor, flushed, "v3 resume");
    Ok(())
}
/// 处理控制帧；`Ok(Some(env))` 才是需要继续路由的内容帧。
async fn dispatch_control(
    state: &Arc<HubState>,
    conn: &PeerConn,
    session: &Session<'_>,
    conn_id: ConnId,
    wire: WireFrame,
) -> anyhow::Result<Option<Envelope>> {
    match wire {
        WireFrame::Msg(env) => Ok(admit_content(state, session.user_id).await.then_some(env)),
        WireFrame::Ping => Ok(None),
        WireFrame::Hello { .. }
        | WireFrame::HelloAck { .. }
        | WireFrame::HelloReject { .. }
        | WireFrame::ClientHello { .. } => {
            // 重复握手帧：忽略。身份只在首帧建立，再声明一次不改变任何事实
            Ok(None)
        }
        WireFrame::Subscribe { scopes } => {
            handle_subscribe(state, conn_id, session.user_id, &scopes).await?;
            Ok(None)
        }
        WireFrame::Ack {
            conv_id,
            stored_cursor,
        } => {
            handle_stored_ack(state, conn, session, conn_id, &conv_id, stored_cursor).await?;
            Ok(None)
        }
        WireFrame::Resume { conv_id, cursor } => {
            handle_resume(state, conn, session, conn_id, &conv_id, cursor).await?;
            Ok(None)
        }
        WireFrame::Event { .. }
        | WireFrame::Auth { .. }
        | WireFrame::RoutedMsg { .. }
        | WireFrame::DeliveryReceipt { .. } => {
            // 服务端下行/ hub 间控制帧：客户端不得冒充
            tracing::warn!(hub = %state.hub_id, user = %session.user_id, "server-only control frame from client; ignored");
            Ok(None)
        }
    }
}
/// 用户级速率上限（G03-04 要求 3）：超了丢帧并计量，不把连接挂起（挂起等于
/// 让攻击者占用任务）。
async fn admit_content(state: &Arc<HubState>, user_id: &str) -> bool {
    let allowed = {
        let mut rates = state.user_rate.write().await;
        match rates.get_mut(user_id) {
            Some(bucket) => bucket.spend(wxlike_core::types::now_ms(), 1),
            None => true,
        }
    };
    if !allowed {
        state.metrics.limit_dropped("max_msgs_per_user_per_min");
        tracing::warn!(hub = %state.hub_id, user = %user_id, "inbound rate ceiling hit");
    }
    allowed
}
pub(super) async fn serve_transport(
    state: Arc<HubState>,
    conn: PeerConn,
    closer: Option<ConnCloser>,
    preauth: Option<PreauthPermit>,
) -> anyhow::Result<()> {
    let conn_id = state
        .next_conn
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // QUIC 路径的许可已在 accept_loop 提前获取（accept_bi 之前）；WS 路径
    // （attach_transport 传 None）在此按连接获取。
    let preauth = match preauth {
        Some(permit) => permit,
        None => acquire_preauth(&state, &conn).await?,
    };
    let hello = read_hello(&state, &conn).await?;
    let identity = authenticate_hello(&state, &conn, &hello).await?;
    let user_id = identity.user_id.clone();
    let generation =
        register_connection(&state, &conn, conn_id, &user_id, &hello.device_id, closer).await?;
    // Handshake is over: this connection no longer consumes the pre-auth
    // budget, even if it later stays connected for hours.
    drop(preauth);
    if let Err(err) = confirm_hello(&state, &conn, &hello, &identity).await {
        release_conn(&state, &user_id, conn_id, generation).await;
        return Err(err);
    }

    let session = Session {
        user_id: &user_id,
        token: &hello.token,
        device_id: &hello.device_id,
        negotiated: hello.negotiated,
    };
    flush_parked(
        &state,
        &conn,
        conn_id,
        session.user_id,
        session.device_id,
        session.negotiated,
    )
    .await;

    let res = pump_frames(&state, &conn, &session, conn_id).await;
    release_conn(&state, session.user_id, conn_id, generation).await;
    res
}
/// 入站读取结果：正常帧、对端正常断开。
enum Incoming {
    Frame(Vec<u8>),
    End,
}
async fn next_incoming(state: &Arc<HubState>, conn: &PeerConn) -> anyhow::Result<Incoming> {
    let frame = match conn.read_frame().await {
        Ok(f) => f,
        Err(err) => {
            if is_disconnect(&err) {
                return Ok(Incoming::End);
            }
            return Err(err);
        }
    };
    if frame.len() > state.limits.max_frame_bytes {
        state.metrics.limit_dropped("max_frame_bytes");
        anyhow::bail!("inbound frame over the configured ceiling");
    }
    Ok(Incoming::Frame(frame))
}
/// 解码；坏帧返回 `None`（静默跳过）。所有连接都是 v3，不再有 v2 世代回退。
fn decode_wire(_session: &Session<'_>, frame: &[u8]) -> anyhow::Result<Option<WireFrame>> {
    Ok(WireFrame::from_bytes(frame).ok())
}
/// 心跳与每条入站帧都复查凭据：HTTP 那边退出登录/远程下线之后，
/// 这条 QUIC/WS 连接最多只能再活一帧的时间（原来是一个心跳周期）。
///
/// 认证器实现通常是同步查库（`lookup_token`）：查询移到 blocking pool，
/// 避免每帧在 Tokio worker 上同步读库（A3）；JoinError 按 fail-closed 断开。
async fn ensure_not_revoked(state: &Arc<HubState>, session: &Session<'_>) -> anyhow::Result<()> {
    let Some(auth) = state.auth.clone() else {
        return Ok(());
    };
    let token = session.token.to_owned();
    let revoked = match tokio::task::spawn_blocking(move || auth.is_revoked(&token)).await {
        Ok(revoked) => revoked,
        Err(err) => {
            tracing::error!(hub = %state.hub_id, user = %session.user_id, "revocation check blocking task failed (fail-closed): {err}");
            true
        }
    };
    if revoked {
        tracing::info!(hub = %state.hub_id, user = %session.user_id, "credential revoked; closing long connection");
        anyhow::bail!("credential revoked");
    }
    Ok(())
}
/// 入站主循环：读帧 → 校验 → 控制帧就地处理 / 内容帧交给 `handle_inbound`。
async fn pump_frames(
    state: &Arc<HubState>,
    conn: &PeerConn,
    session: &Session<'_>,
    conn_id: ConnId,
) -> anyhow::Result<()> {
    loop {
        let incoming = tokio::select! {
            biased;
            _ = state.shutdown.cancelled() => break Ok(()),
            incoming = next_incoming(state, conn) => incoming?,
        };
        let frame = match incoming {
            Incoming::Frame(frame) => frame,
            Incoming::End => break Ok(()),
        };
        let Some(wire) = decode_wire(session, &frame)? else {
            continue;
        };
        ensure_not_revoked(state, session).await?;
        let Some(env) = dispatch_control(state, conn, session, conn_id, wire).await? else {
            continue;
        };
        let started = std::time::Instant::now();
        let outcome = handle_inbound(state, session.user_id, &env).await;
        state.metrics.message_routed();
        state.metrics.delivery_latency(started.elapsed());
        tracing::trace!(
            hub = %state.hub_id,
            from = %session.user_id,
            conv = %env.conv_id,
            elapsed_us = started.elapsed().as_micros() as u64,
            "envelope routed"
        );
        if let Err(err) = outcome {
            eprintln!("[mq-hub] inbound error: {err:#}");
        }
    }
}
/// 一条连接结束时把它从 hub 摘掉（ADR-4 多设备：只摘自己，用户最后一条连接
/// 消失才解绑路由）。**幂等**：主动撤销（[`HubHandle::disconnect_user`]）与
/// 对端自然断开可能各调一次，重复调用必须是 no-op。
pub(super) async fn release_conn(
    state: &Arc<HubState>,
    user_id: &str,
    conn_id: ConnId,
    generation: u64,
) {
    let removal = drop_conn_registrations(state, user_id, conn_id).await;
    // G03-02：这条连接写了但没被确认落库的帧，全部放回离线队列。
    // 不释放就等于"已经交出去但没人收到"，正是本卡要避免的丢失窗口。
    release_inflight(state, user_id, conn_id).await;
    state.metrics.disconnected();
    match removal {
        ConnRemoval::KeepBound => {
            tracing::debug!(hub = %state.hub_id, user = %user_id, conn = %conn_id, "conn unbound (devices remain)");
        }
        ConnRemoval::LastConn => {
            // drop 释放 peers 锁后、本清理拿到 peers 写锁前，新连接可能已
            // 抢先注册；cleanup_last_conn 在锁内复查 conn-id 集合，被冒名时
            // 整体放弃，绝不动新连接的 user_rate / 路由。
            cleanup_last_conn(state, user_id, generation).await;
            tracing::debug!(hub = %state.hub_id, user = %user_id, "user unbound");
        }
    }
}
/// [`drop_conn_registrations`] 的裁决：用户是否还有其他在线连接。
pub(super) enum ConnRemoval {
    /// 仍有其他设备连接：不得清理用户级桶/路由。
    KeepBound,
    /// 本连接移除后 peers 已空：调用方应做带围栏的最后清理。
    LastConn,
}
/// 最后一条连接消失后的用户级清理（issue #653 问题 2 / 残余项 1）。
///
/// 两阶段，**绝不在持有 `peers` 写锁时跨 RouteTable/Redis I/O**（旧实现持锁
/// 跨无超时 `clear_route`，Redis 抖动会卡死整个 hub 的连接注册）：
///
/// 1. **peers 临界区内只做本地、无 I/O 的原子裁决与摘除**：先复查
///    `peers[user]` 仍为空——`drop_conn_registrations` 释放锁之后新连接可能已经
///    抢注（新 conn id、新世代），此时整体放弃，绝不动新连接的 `user_rate` /
///    世代。复查通过后按固定锁顺序 `peers -> route_generations -> user_rate`
///    捕获并移除当前路由世代、清掉本地令牌桶。持 peers 写锁期间新连接的
///    `register_peer` 被阻塞，因此"复查为空 → 捕世代 → 清桶"对注册路径原子。
/// 2. **释放 peers 写锁后**再异步执行 [`unbind_route`]：`clear_route` 带显式
///    超时与捕获世代 CAS；若新连接在锁外抢注了新世代，CAS 被拒，不会误删新路由。
pub(super) async fn cleanup_last_conn(
    state: &Arc<HubState>,
    user_id: &str,
    fallback_generation: u64,
) {
    // 阶段 1：peers 写锁临界区。锁顺序固定 peers -> route_generations ->
    // user_rate；全仓没有反向嵌套（route_generations/user_rate 的持锁路径都不
    // 再取 peers），因此不会 ABBA。临界区内只做内存 HashMap 操作，无网络 I/O。
    let generation = {
        let peers = state.peers.write().await;
        if peers.get(user_id).is_some_and(|conns| !conns.is_empty()) {
            tracing::info!(
                hub = %state.hub_id,
                user = %user_id,
                "release cleanup skipped: a newer connection registered before cleanup"
            );
            return;
        }
        // 持 peers 锁期间原子捕获当前路由世代（可能是后连设备写入的最新值）并清掉
        // 本地世代表；新连接的 bind_route 必须等本临界区结束才能写入新世代。
        let generation = {
            let mut gens = state.route_generations.write().await;
            let captured = gens.get(user_id).copied().unwrap_or(fallback_generation);
            gens.remove(user_id);
            captured
        };
        state.user_rate.write().await.remove(user_id);
        generation
        // peers / route_generations / user_rate 守卫在此块结束时按逆序释放。
    };
    // 阶段 2：peers 写锁已释放，路由解绑走网络 I/O（Redis/RouteTable），绝不跨
    // peers 锁；世代 CAS 负责拦截锁外抢注的新连接（见 [`unbind_route`]）。
    unbind_route(state, user_id, generation).await;
}
/// 摘掉这条连接的各种登记，返回"该用户是否还有别的连接"。
pub(super) async fn drop_conn_registrations(
    state: &Arc<HubState>,
    user_id: &str,
    conn_id: ConnId,
) -> ConnRemoval {
    // 先清主动撤销侧的登记：`ConnCloser::Quic` 持有整个 `quinn::Connection`，
    // 不在这里 drop 掉的话，连接对端永远收不到关闭（自然断开路径同样要走）。
    state.conn_closers.write().await.remove(&conn_id);
    state.conn_devices.write().await.remove(&conn_id);
    let mut keep_bound = false;
    {
        let mut peers = state.peers.write().await;
        if let Some(conns) = peers.get_mut(user_id) {
            conns.remove(&conn_id);
            if conns.is_empty() {
                peers.remove(user_id);
            } else {
                keep_bound = true;
            }
        }
    }
    state.subscriptions.write().await.remove(&conn_id);
    if keep_bound {
        ConnRemoval::KeepBound
    } else {
        ConnRemoval::LastConn
    }
}
/// 未确认落库的帧放回离线队列。
async fn release_inflight(state: &Arc<HubState>, user_id: &str, conn_id: ConnId) {
    let owed = state.inflight.discard(conn_id);
    if owed.is_empty() {
        return;
    }
    state.metrics.inflight_unacked(-(owed.len() as i64));
    for p in &owed {
        if let Err(err) = state.offline.release(p.store_id, &p.claim_token).await {
            eprintln!(
                "[mq-hub] release on disconnect {} failed: {err:#}",
                p.store_id
            );
        }
    }
    tracing::info!(hub = %state.hub_id, user = %user_id, conn = %conn_id, count = owed.len(), "unacked writes requeued");
}
/// `clear_route` 跨 Redis/RouteTable 网络 I/O 的显式超时（issue #653 残余项 1）。
/// 无超时的 Redis 抖动会让断连收尾任务永久挂起（旧实现还占着全局 peers 写锁，
/// 会卡死整个 hub 的连接注册）。2s 覆盖正常 CAS 往返；超时后显式告警并放弃本次
/// 解绑，路由行由下次 bind 覆盖或租约 TTL 回收，绝不 panic / 静默。
pub(super) const CLEAR_ROUTE_TIMEOUT: Duration = Duration::from_secs(2);

/// 用户最后一条连接消失后解绑路由。
async fn unbind_route(state: &Arc<HubState>, user_id: &str, generation: u64) {
    if generation == 0 {
        // 路由表不支持世代 CAS（如 NATS 旧表）：无法证明这条路由仍属于本连接。
        // 旧实现回退到无条件 `unbind_user`（且 `let _ =` 吞掉错误），新连接在同一
        // hub 重连时会被旧连接的收尾误删路由（issue #653 问题 2）。fail-safe：
        // 不解绑，保留路由行由下次 bind 覆盖或租约/TTL 回收；本地 user_rate 已由
        // peers 围栏安全清理。
        tracing::info!(
            hub = %state.hub_id,
            user = %user_id,
            "legacy route table without generations: skip non-CAS unbind (fail-safe)"
        );
        return;
    }
    // compare-and-clear：别的连接已经接手时，clear_route 返回 false，这里什么都不做。
    // 必须带超时：Redis/RouteTable 卡死时不能把断连收尾无限拖住（旧实现还持着
    // peers 写锁，会卡死整个 hub）。超时显式告警，不 panic、不静默吞掉。
    let cleared = tokio::time::timeout(
        CLEAR_ROUTE_TIMEOUT,
        state
            .router
            .routes
            .clear_route(user_id, &state.hub_id, generation),
    )
    .await;
    match cleared {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => {
            tracing::info!(hub = %state.hub_id, user = %user_id, "stale route unlink refused: a newer generation holds it");
        }
        Ok(Err(err)) => {
            // 断连收尾没有可失败的调用方（连接已在关闭），但错误必须显式记录，
            // 不能用 unwrap_or(false) 把 I/O 错误伪装成"CAS 拒绝"。
            eprintln!("[mq-hub] clear route {user_id} failed: {err:#}");
        }
        Err(elapsed) => {
            tracing::warn!(
                hub = %state.hub_id,
                user = %user_id,
                generation,
                timeout_ms = CLEAR_ROUTE_TIMEOUT.as_millis() as u64,
                elapsed = ?elapsed,
                "clear_route timed out; abandoning this stale unlink (route row left for next bind/lease TTL)"
            );
        }
    }
}
/// 主动断开一条连接（G02-09 设备撤销的进程内效果）。先清自己登记的两张表
/// （`conn_devices`/`conn_closers`），再断链：QUIC 用 `Connection::close`（立即
/// 断开、所有流 reset），WS 载体无句柄则走 [`PeerConn::close`]（发 Close 帧）。
/// 最后调 [`release_conn`] 收尾，与对端自然断开走同一套逻辑。
///
/// 返回该连接是否真的存在过（不存在 = 幂等命中 / 已经断开了）。
pub(super) async fn disconnect_conn(state: &Arc<HubState>, user_id: &str, conn_id: ConnId) -> bool {
    let closer = state.conn_closers.write().await.remove(&conn_id);
    state.conn_devices.write().await.remove(&conn_id);
    let peer = {
        let mut peers = state.peers.write().await;
        peers.get_mut(user_id).and_then(|m| m.remove(&conn_id))
    };
    let existed = peer.is_some();
    match closer {
        Some(ConnCloser::Quic(conn)) => {
            conn.close(0u32.into(), b"revoked by administrator");
        }
        None => {
            if let Some(p) = peer.as_ref() {
                p.close().await;
            }
        }
    }
    let generation = state
        .route_generations
        .read()
        .await
        .get(user_id)
        .copied()
        .unwrap_or(0);
    release_conn(state, user_id, conn_id, generation).await;
    existed
}
/// QUIC close surfaces as UnexpectedEof on the stream; WS close as a generic
/// error message. Both mean "the peer is gone", not "the transport is broken".
fn is_disconnect(err: &anyhow::Error) -> bool {
    let text = format!("{err:#}");
    text.contains("EOF") || text.contains("closed") || text.contains("connection lost")
}
pub(super) async fn handle_inbound(
    state: &Arc<HubState>,
    bound_user: &str,
    env: &Envelope,
) -> anyhow::Result<()> {
    if !sender_allowed(bound_user, env) {
        return Ok(());
    }
    let members = resolve_members(state, env).await?;
    if !direct_shape_ok(env) || !broadcast_shape_ok(env, &members) {
        return Ok(());
    }
    // 闸门/策略/成员拒绝以 `Err(InboundRejected)` 传播：WS 泵记录后继续读帧，
    // HTTP `HubHandle::submit` 据此回 429/403，而不是静默 `Ok(())` 假成功。
    let mut env = gate_content(state, env.clone(), &members).await?;

    // Transient high-priority signals (typing / rtc-signal / live.*): routed
    // to whoever is online right now, never persisted, never parked, never
    // assigned a conversation seq — a user who connects later must not see
    // "对方正在输入" or stale call offers from an hour ago (contract §3.5 /
    // ADR-17). rtc-signal previously fell through to handle_content and was
    // archived; keep every transient kind on this single branch.
    if env.is_transient_signal() {
        return route_or_fanout(state, &env, members, false).await;
    }
    // Control frames (receipts, recalls) are never conversation content.
    if env.receipt.is_some() {
        return handle_receipt(state, &env, members.as_deref()).await;
    }
    if env.is_recall() {
        return handle_recall(state, &env, members).await;
    }
    handle_content(state, &mut env, members.as_deref()).await
}
/// 回执：只回原消息作者，且必须绑定原消息的会话与合法接收者。
///
/// 客户端传来的 `env.to` 一律不参与收件人推导：`refers_to` 找到归档行，
/// 用归档行的 `conv_id` 校验 `env.conv_id`，再用直聊对端 / 群成员 / 原
/// 收件人列表判断 `env.sender` 是否有权对这条消息回执。伪造会话 id 或
/// 指定任意 `to` 都不会产生通知。
async fn handle_receipt(
    state: &Arc<HubState>,
    env: &Envelope,
    members: Option<&[String]>,
) -> anyhow::Result<()> {
    if env.msg_id != NO_MSG_ID && state.seen.lock().await.check_and_insert(env.msg_id) {
        return Ok(());
    }
    let Some(target) = env.refers_to() else {
        eprintln!("[mq-hub] receipt without refers_to, dropping");
        return Ok(());
    };
    // 归档归属校验：PG 走归档写端口（与 hub 写同一 M037 池），SQLite 走 legacy Store。
    let Some(original_env) =
        super::archive_dispatch::receipt_original_env(state, env, target).await?
    else {
        return Ok(());
    };
    if original_env.conv_id != env.conv_id {
        eprintln!(
            "[mq-hub] receipt conv {} does not own message {} (conv {}), dropping",
            env.conv_id,
            hex::encode(target),
            original_env.conv_id
        );
        return Ok(());
    }
    if original_env.sender == env.sender {
        eprintln!("[mq-hub] author cannot receipt their own message, dropping");
        return Ok(());
    }
    let allowed = if let Some((a, b)) = direct_members(&env.conv_id) {
        env.sender == a || env.sender == b
    } else if let Some(members) = members {
        members.iter().any(|member| member == &env.sender)
    } else {
        original_env
            .to
            .iter()
            .any(|recipient| recipient == &env.sender)
    };
    if !allowed {
        eprintln!(
            "[mq-hub] {} is not a legal recipient of {}, receipt dropped",
            env.sender,
            hex::encode(target)
        );
        return Ok(());
    }
    // 作者从归档行取，收件人只留作者；`env.to` 被完全忽略。
    let mut directed = env.clone();
    directed.to = vec![original_env.sender];
    if let Err(err) = route_envelope(state, &directed, true).await {
        // 路由失败：撤回 seen 占位，客户端重试时不会被去重吞掉。
        state.seen.lock().await.remove(env.msg_id);
        return Err(err);
    }
    Ok(())
}
/// 撤回：先撤信箱副本，再让归档裁决（非作者/未知 id 直接丢弃）。
pub(super) async fn handle_recall(
    state: &Arc<HubState>,
    env: &Envelope,
    members: Option<Vec<String>>,
) -> anyhow::Result<()> {
    if env.msg_id != NO_MSG_ID && state.seen.lock().await.check_and_insert(env.msg_id) {
        return Ok(());
    }
    // 撤回裁决：PG 走归档写端口（M037，作者绑定 WHERE），SQLite 走 legacy Store；
    // 无权威存储时 fail closed，不转发（历史上曾放行，等于任意成员可撤回他人消息，M-03）。
    let permitted = super::archive_dispatch::recall_permitted(state, env, env.refers_to()).await?;
    // 只有归档裁决通过后才动信箱副本：否则"无 store + 有 mailbox"的部署里，
    // 未授权撤回会先把信箱里的副本删掉，再被拒绝——留下一半副作用。
    if permitted {
        if let (Some(mailbox), Some(target)) = (&state.mailbox, env.refers_to()) {
            let owner = if env.conv_id.starts_with("d-") {
                wxlike_message::OwnerType::Direct
            } else {
                wxlike_message::OwnerType::Group
            };
            // 信箱投影撤回失败必须传播：旧实现 `let _ =` 吞错，PG 投影未撤回却
            // 继续路由并回成功（issue #653 问题 2）。回滚 seen 占位让客户端可重试。
            if let Err(err) = mailbox
                .withdraw((owner, &env.conv_id), &hex::encode(target), &env.sender)
                .await
            {
                state.seen.lock().await.remove(env.msg_id);
                return Err(err.into());
            }
        }
    }
    if !permitted {
        eprintln!("[mq-hub] recall refused (unknown or not the author's own)");
        return Ok(());
    }
    // DM 控制帧：服务端按 direct_members 派生唯一收件人，忽略客户端可控的
    // `env.to`，防止撤回帧被投给会话外的任意用户（guards 对控制帧豁免 to 校验）。
    let mut routed = env.clone();
    if let Some((a, b)) = direct_members(&env.conv_id) {
        let other = if env.sender == a { b } else { a };
        routed.to = vec![other.to_string()];
    }
    if let Err(err) = route_or_fanout(state, &routed, members, true).await {
        state.seen.lock().await.remove(env.msg_id);
        return Err(err);
    }
    Ok(())
}
/// 3. 内容帧：持久化 → 标记 seen → 登记投递 → 只投还没收到的人。
async fn handle_content(
    state: &Arc<HubState>,
    env: &mut Envelope,
    members: Option<&[String]>,
) -> anyhow::Result<()> {
    if env.msg_id != NO_MSG_ID {
        // 原子占位：check_and_insert 在同一把锁内完成 contains+insert，关闭
        // “两个并发同 msg_id 都通过 contains、各自落库并 fanout”的双投竞态。
        let duplicate = state.seen.lock().await.check_and_insert(env.msg_id);
        if duplicate {
            return replay_content(state, env, members).await;
        }
        // 占位先于落库；落库失败必须回滚占位，否则客户端重试会被当成重复吞掉。
        if let Err(err) = persist_content(state, env).await {
            state.seen.lock().await.remove(env.msg_id);
            return Err(err);
        }
    }

    let recipients = content_recipients(env, members);
    // 没有 msg_id 的老帧（v1）没有投递任务可查：空串 = "不走 outbox"。
    let msg_key = if env.msg_id == NO_MSG_ID {
        String::new()
    } else {
        hex::encode(env.msg_id)
    };
    if env.msg_id != NO_MSG_ID {
        if let Some(outbox) = &state.delivery_outbox {
            outbox.ensure_deliveries(&msg_key, &recipients).await?;
        } else if let Some(store) = &state.storage {
            let store = store.clone();
            let key = msg_key.clone();
            let rcpts = recipients.clone();
            offload_store(store, move |store| store.ensure_deliveries(&key, &rcpts)).await?;
        }
    }
    fanout_content(state, env, &recipients, &msg_key).await
}
/// 等待并发首个请求把 message 落进本地 Store（最多约 1 秒）。
async fn wait_store_visible(
    store: &Arc<wxlike_core::Store>,
    msg_id: &[u8; 16],
) -> anyhow::Result<()> {
    for attempt in 0..100u32 {
        let found = {
            let store = store.clone();
            let id = *msg_id;
            offload_store(store, move |store| store.message_by_id(&id))
                .await?
                .is_some()
        };
        if found {
            return Ok(());
        }
        if attempt + 1 < 100 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
    anyhow::bail!("persisted message missing during replay check")
}

/// 等待并发首个请求把 message 归档到 PG 端口（最多约 1 秒）。
async fn wait_archive_visible(
    writer: &dyn super::archive_port::ArchiveWritePort,
    msg_id: &[u8; 16],
) -> anyhow::Result<()> {
    for attempt in 0..100u32 {
        if writer.archive_message_by_id(msg_id).await?.is_some() {
            return Ok(());
        }
        if attempt + 1 < 100 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
    anyhow::bail!("persisted message missing during replay check")
}

/// 已落库的重放：跳过 append/mirror，只补投上次失败的收件人。
async fn replay_content(
    state: &Arc<HubState>,
    env: &Envelope,
    members: Option<&[String]>,
) -> anyhow::Result<()> {
    let msg_key = hex::encode(env.msg_id);
    let recipients = content_recipients(env, members);
    if let Some(writer) = &state.archive_writer {
        // PG 端口后端：重放冲突校验走 M037。并发同 msg_id 的第二个请求可能在
        // 第一个请求还没完成归档时就看到 seen 占位，因此先短暂等待首次落库，
        // 避免把"仍在写"误报成"已落库但内容不一致"。
        wait_archive_visible(writer.as_ref(), &env.msg_id).await?;
        super::guards::check_replay_port(writer.as_ref(), env).await?;
        if let Some(outbox) = &state.delivery_outbox {
            outbox.ensure_deliveries(&msg_key, &recipients).await?;
        }
    } else if let Some(store) = &state.storage {
        // 与 PG 分支同一竞态：seen 占位先于 Store::append 完成；等待首个请求
        // 的持久化结果可见后再做重放冲突比较（正常情况下第一次查询就命中，
        // 不引入额外延迟）。
        wait_store_visible(store, &env.msg_id).await?;
        let store = store.clone();
        let replay_env = env.clone();
        let key = msg_key.clone();
        let rcpts = recipients.clone();
        offload_store(store, move |store| {
            check_replay(store, &replay_env)?;
            store.ensure_deliveries(&key, &rcpts)
        })
        .await?;
    }
    tracing::debug!(
        hub = %state.hub_id,
        msg = %msg_key,
        "duplicate msg_id: persisted already, retrying undelivered recipients"
    );
    fanout_content(state, env, &recipients, &msg_key).await
}
