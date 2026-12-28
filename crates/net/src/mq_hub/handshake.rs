//! 连接握手：首帧协商、凭据认证、HelloAck/Auth 确认与连接登记绑定。

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;

use crate::conn::PeerConn;
use crate::policy::TokenBucket;
use crate::proto::Negotiated;
use crate::wire::WireFrame;

use super::model::{ConnId, Hello};
use super::session::{cleanup_last_conn, drop_conn_registrations, ConnRemoval};
use super::state::{ConnCloser, HubState, PreauthPermit};

/// One bound connection of any carrier (QUIC stream pair or WS): Hello →
/// register → drain parked → serve until the peer goes away (ADR-4/8).
///
/// Multi-device unbind: a closing connection removes only its own conn id;
/// the route row and the user's other devices stay live until the LAST
/// connection of that user on this hub closes.
/// 拒绝握手：**先把原因发出去再关**。
///
/// 发不出去也不影响拒绝本身（对端可能已经走了），所以忽略发送错误——
/// 但绝不因为发送失败就改成放行。
async fn reject_hello(conn: &PeerConn, reason: &str) {
    let frame = WireFrame::HelloReject {
        reason: reason.to_string(),
    };
    if let Ok(bytes) = frame.to_bytes() {
        let _ = conn.send_frame(&bytes).await;
        // **QUIC 的 close 会丢掉未发出的流数据**：`write_all` 只是把帧交给
        // quinn 的发送缓冲，随后 `conn` 被 drop / 连接 close 时缓冲直接丢弃。
        // 实测表现就是客户端只看到 `closed by peer: 0`，拿不到原因。
        // 这里等一小会儿让帧真正上路——拒绝路径本来就要关连接，多 100ms
        // 没有代价；WS 载体是立即发出的，这段等待对它无影响。
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}
/// 读首帧并协商协议。拒绝路径统一先发原因再断开。
async fn accept_hello(state: &Arc<HubState>, conn: &PeerConn) -> anyhow::Result<Hello> {
    // 首帧必须是 `ClientHello{device_id, protocol:3}`，接着才是凭据 `Hello{token}`——
    // 设备认领自己，身份仍然只从凭据解析。旧 `Hello` 直连（v2）已退役：拒绝并给出原因。
    let first = read_hello_frame(state, conn).await?;
    let (device_id, protocol, caps) = match WireFrame::from_bytes(&first)? {
        WireFrame::ClientHello {
            device_id,
            protocol,
            caps,
        } => (device_id, protocol, caps),
        _ => {
            reject_hello(
                conn,
                "legacy handshake retired; ClientHello with protocol 3 required",
            )
            .await;
            anyhow::bail!("first frame was not ClientHello");
        }
    };
    let negotiated = negotiate_or_reject(conn, protocol, caps).await?;
    let token = read_credential(state, conn).await?;
    Ok(Hello {
        token,
        device_id,
        negotiated,
    })
}
/// 读首帧并挡尺寸上限：握手帧不能撑爆内存。
async fn read_hello_frame(state: &Arc<HubState>, conn: &PeerConn) -> anyhow::Result<Vec<u8>> {
    let first = conn.read_frame().await.context("await hello")?;
    if first.len() > state.limits.max_frame_bytes {
        state.metrics.limit_dropped("max_frame_bytes");
        reject_hello(conn, "handshake frame too large").await;
        anyhow::bail!("hello frame {} bytes over the ceiling", first.len());
    }
    Ok(first)
}
/// 协商协议；失败先给原因再断开，不做"降级放行"。
async fn negotiate_or_reject(
    conn: &PeerConn,
    protocol: u8,
    caps: u32,
) -> anyhow::Result<Negotiated> {
    match Negotiated::negotiate(protocol, caps) {
        Ok(n) => Ok(n),
        Err(declared) => {
            reject_hello(conn, &format!("unsupported protocol {declared}")).await;
            anyhow::bail!("peer declared protocol {declared}, cannot serve");
        }
    }
}
/// `ClientHello` 之后的凭证帧：只接受 `Hello{token}`，并有独立的大小上限。
/// A tiny `ClientHello` must not buy a full `max_frame_bytes` credential read.
async fn read_credential(state: &Arc<HubState>, conn: &PeerConn) -> anyhow::Result<String> {
    let next = conn.read_frame().await.context("await credential")?;
    if next.len() > state.limits.max_credential_bytes {
        state.metrics.limit_dropped("max_credential_bytes");
        reject_hello(conn, "credential frame too large").await;
        anyhow::bail!(
            "credential frame {} bytes over the ceiling {}",
            next.len(),
            state.limits.max_credential_bytes
        );
    }
    match WireFrame::from_bytes(&next)? {
        WireFrame::Hello { token } => Ok(token),
        _ => anyhow::bail!("ClientHello must be followed by a Hello credential"),
    }
}
/// fail closed：没有认证器就拒绝。**不要**在这里"为了兼容"放行——
/// 一个不校验身份的 hub，等于把"知道 user_id 就能冒充"变成协议特性。
pub(super) async fn authenticate_hello(
    state: &Arc<HubState>,
    conn: &PeerConn,
    hello: &Hello,
) -> anyhow::Result<crate::auth::HubIdentity> {
    let Some(auth) = state.auth.as_ref() else {
        tracing::error!(
            hub = %state.hub_id,
            "hub has no authenticator configured; refusing every connection"
        );
        reject_hello(conn, "hub is not accepting connections (no authenticator)").await;
        anyhow::bail!("hub is not accepting connections (no authenticator)");
    };
    // 认证器通常同步查 sessions 表：移到 blocking pool，避免 hub accept/握手
    // 任务在 Tokio worker 上同步读库（A3）。JoinError 按 fail-closed 拒绝。
    let auth_for_lookup = auth.clone();
    let token = hello.token.clone();
    let identity =
        match tokio::task::spawn_blocking(move || auth_for_lookup.authenticate(&token)).await {
            Ok(identity) => identity,
            Err(err) => {
                tracing::error!(hub = %state.hub_id, "authenticator blocking task failed: {err}");
                reject_hello(conn, "authentication unavailable").await;
                anyhow::bail!("authenticator blocking task failed");
            }
        };
    let Some(identity) = identity else {
        tracing::warn!(hub = %state.hub_id, "hello rejected: invalid or expired credential");
        reject_hello(conn, "invalid or expired credential").await;
        anyhow::bail!("invalid credential");
    };
    Ok(identity)
}
/// Tell the client who it is and which device/protocol generation this
/// connection claims. Called only after the peer has been admitted by
/// [`register_connection`], so an over-limit connection never receives an
/// `HelloAck` first.
pub(super) async fn confirm_hello(
    state: &Arc<HubState>,
    conn: &PeerConn,
    hello: &Hello,
    identity: &crate::auth::HubIdentity,
) -> anyhow::Result<()> {
    conn.send_frame(
        &WireFrame::HelloAck {
            user_id: identity.user_id.clone(),
            session_id: identity.session_id.clone(),
        }
        .to_bytes()?,
    )
    .await
    .context("send hello ack")?;
    if hello.negotiated.version >= crate::proto::PROTOCOL_V3 {
        // v3 的第二张回执：这条连接认领的是哪个设备、哪个协议世代。
        conn.send_frame(
            &WireFrame::Auth {
                user_id: identity.user_id.clone(),
                device_id: hello.device_id.clone(),
                session_id: identity.session_id.clone(),
                version: hello.negotiated.version,
            }
            .to_bytes()?,
        )
        .await
        .context("send v3 auth")?;
    }
    state.metrics.protocol_negotiated(hello.negotiated.version);
    Ok(())
}
/// 把连接登记进 peers / 设备表 / closer 表，并绑定带世代的路由。
pub(super) async fn register_connection(
    state: &Arc<HubState>,
    conn: &PeerConn,
    conn_id: ConnId,
    user_id: &str,
    device_id: &str,
    closer: Option<ConnCloser>,
) -> anyhow::Result<u64> {
    if !register_peer(state, conn, conn_id, user_id, device_id, closer).await {
        anyhow::bail!("connection ceiling for {user_id}");
    }
    ensure_user_bucket(state, user_id).await;
    match bind_route(state, user_id).await {
        Ok(generation) => Ok(generation),
        Err(err) => {
            // The peer row was inserted first; a route failure must not leave
            // a ghost connection counting against the per-user ceiling.
            let removal = drop_conn_registrations(state, user_id, conn_id).await;
            if matches!(removal, ConnRemoval::LastConn) {
                // 与正常断连同一套带围栏清理：peers 锁内复查，避免误删并发抢注
                // 的新连接的 user_rate / 路由。
                cleanup_last_conn(state, user_id, 0).await;
            }
            state.metrics.disconnected();
            Err(err)
        }
    }
}
/// peers / 设备表 / closer 表 + 在线计数。The per-user ceiling is checked
/// and the row inserted under one write lock: two simultaneous handshakes can
/// no longer both observe `held = max - 1` and both be admitted.
async fn register_peer(
    state: &Arc<HubState>,
    conn: &PeerConn,
    conn_id: ConnId,
    user_id: &str,
    device_id: &str,
    closer: Option<ConnCloser>,
) -> bool {
    let admitted = {
        let mut peers = state.peers.write().await;
        let entry = peers.entry(user_id.to_string()).or_default();
        if entry.len() >= state.limits.max_conns_per_user {
            false
        } else {
            entry.insert(conn_id, conn.clone());
            true
        }
    };
    if !admitted {
        state.metrics.limit_dropped("max_conns_per_user");
        reject_hello(conn, "too many live connections for this account").await;
        return false;
    }
    if !device_id.is_empty() {
        state
            .conn_devices
            .write()
            .await
            .insert(conn_id, device_id.to_string());
    }
    if let Some(c) = closer {
        state.conn_closers.write().await.insert(conn_id, c);
    }
    state.metrics.connected();
    true
}
/// 每个用户一枚令牌桶；首条连接时按配置初始化。
async fn ensure_user_bucket(state: &Arc<HubState>, user_id: &str) {
    state
        .user_rate
        .write()
        .await
        .entry(user_id.to_string())
        .or_insert_with(|| {
            TokenBucket::new(
                state.limits.max_msgs_per_user_per_min,
                state.limits.max_msgs_per_user_per_min,
                wxlike_core::types::now_ms(),
            )
        });
}
/// 路由带世代绑定（G03-04 要求 1）。不支持世代的表返回 0，走原来的
/// `unbind_user` 路径；支持的表（内存/Redis）在断连时做 compare-and-clear，
/// 一条迟到的旧连接就删不掉新连接刚写下的路由。
async fn bind_route(state: &Arc<HubState>, user_id: &str) -> anyhow::Result<u64> {
    let generation = if state.router.routes.generations() {
        state
            .router
            .routes
            .bind_route(user_id, &state.hub_id)
            .await
            .context("bind user route")?
    } else {
        state
            .router
            .routes
            .bind_user(user_id, &state.hub_id)
            .await
            .context("bind user route")?;
        0
    };
    if generation != 0 {
        state
            .route_generations
            .write()
            .await
            .insert(user_id.to_string(), generation);
    }
    Ok(generation)
}
pub(super) async fn acquire_preauth(
    state: &Arc<HubState>,
    conn: &PeerConn,
) -> anyhow::Result<PreauthPermit> {
    match state.preauth.try_acquire(conn.peer_ip()) {
        Ok(permit) => Ok(permit),
        Err(limit) => {
            state.metrics.limit_dropped(limit);
            reject_hello(conn, "too many unauthenticated connections").await;
            anyhow::bail!("pre-auth connection budget exhausted");
        }
    }
}
pub(super) async fn read_hello(state: &Arc<HubState>, conn: &PeerConn) -> anyhow::Result<Hello> {
    match tokio::time::timeout(
        Duration::from_millis(state.limits.handshake_timeout_ms.max(1)),
        accept_hello(state, conn),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => {
            state.metrics.limit_dropped("handshake_timeout");
            reject_hello(conn, "handshake timed out").await;
            anyhow::bail!("handshake deadline exceeded");
        }
    }
}
