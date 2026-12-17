//! 媒体传输层：直连 UDP socket 或全程走 TURN 中继，负责发包、收包与凭据续期。

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use wxlike_core::net::primary_ipv4;
use wxlike_rtc::host::{CallHost, Effect};

use super::turn::{needs_refresh, turn_config_from, turn_credentials};
use super::RelayCfg;

/// UDP 数据报接收缓冲：媒体包远小于 2048 字节，留足余量；直连与 TURN 两条收包路径共用。
const DATAGRAM_BUF_SIZE: usize = 2048;

/// 媒体传输：要么直连（自带 UDP socket），要么全程走 TURN 中继。
///
/// 服务端下发了 TURN URI 就**只**用中继，并且 SDP 里只放中继地址。理由：
/// host 候选在跨 NAT 时根本到不了对端，同时放两个会让 ICE 先试直连、失败后
/// 再回退，白白多几秒"正在连接"；而"看起来有候选但打不通"是最难解释的故障。
pub(super) struct Transport {
    /// 写进 SDP 的本端地址。
    local: SocketAddr,
    direct: Option<UdpSocket>,
    turn: Option<wxlike_rtc::turn::TurnClient>,
    /// 取凭据与到期刷新用；只留在内存里。
    relay: RelayCfg,
    turn_expires_at: Option<Instant>,
    last_cred_check: Instant,
}

impl Transport {
    pub(super) fn open(cfg: &RelayCfg) -> Result<Self, String> {
        let creds = turn_credentials(cfg)?;
        if let Some(creds) = creds {
            let Some(turn_cfg) = turn_config_from(&creds) else {
                // 服务端配了 secret 但没下发可用 URI：与"没配 TURN"一样走直连。
                return Self::direct(cfg);
            };
            let turn = wxlike_rtc::turn::TurnClient::allocate(&turn_cfg)
                .map_err(|e| format!("TURN 分配失败（检查服务端中继配置与可达性）: {e}"))?;
            turn.set_read_timeout(Duration::from_millis(1));
            let local = turn.relayed_addr();
            eprintln!("[call] TURN 中继就绪：本端 {local} via {}", turn.server());
            return Ok(Self {
                local,
                direct: None,
                turn: Some(turn),
                relay: cfg.clone(),
                turn_expires_at: Some(creds.expires_at),
                last_cred_check: Instant::now(),
            });
        }
        eprintln!("[call] 服务端未配置 TURN，媒体走直连");
        Self::direct(cfg)
    }

    fn direct(cfg: &RelayCfg) -> Result<Self, String> {
        let socket = UdpSocket::bind(bind_addr()).map_err(|e| format!("绑定媒体端口失败: {e}"))?;
        socket
            .set_nonblocking(true)
            .map_err(|e| format!("设置非阻塞失败: {e}"))?;
        let raw = socket.local_addr().map_err(|e| e.to_string())?;
        // 绑 0.0.0.0 时不能把这个地址写进 SDP（对端不可达），换成本机网卡地址
        let local = if raw.ip().is_unspecified() {
            SocketAddr::new(
                IpAddr::V4(primary_ipv4().unwrap_or(Ipv4Addr::LOCALHOST)),
                raw.port(),
            )
        } else {
            raw
        };
        Ok(Self {
            local,
            direct: Some(socket),
            turn: None,
            relay: cfg.clone(),
            turn_expires_at: None,
            last_cred_check: Instant::now(),
        })
    }

    /// 到期前 5 分钟把**下一次分配要用的**凭据换新。
    ///
    /// 已建立的 TURN 分配绑定在旧凭据上（rtc 的公开 API 不提供换凭据），
    /// 所以这里只预热缓存：本次通话继续用原分配，续期由 `TurnClient` 自己做。
    fn refresh_credentials_if_due(&mut self) {
        /// 凭据到期检查的节流间隔：poll 每帧都跑，不能每帧都发一次请求。
        const CRED_CHECK_INTERVAL: Duration = Duration::from_secs(30);
        let Some(expires_at) = self.turn_expires_at else {
            return;
        };
        if self.last_cred_check.elapsed() < CRED_CHECK_INTERVAL {
            return;
        }
        self.last_cred_check = Instant::now();
        if !needs_refresh(expires_at, Instant::now()) {
            return;
        }
        match turn_credentials(&self.relay) {
            Ok(Some(creds)) => self.turn_expires_at = Some(creds.expires_at),
            Ok(None) => self.turn_expires_at = None,
            Err(err) => eprintln!("[call] TURN 凭据刷新失败: {err}"),
        }
    }

    pub(super) fn local(&self) -> SocketAddr {
        self.local
    }

    /// 发一包。中继模式下首次给某对端发之前要绑通道（阻塞一个 RTT，只发生一次）。
    pub(super) fn send(&mut self, to: SocketAddr, bytes: &[u8]) {
        if let Some(turn) = self.turn.as_mut() {
            if !turn.has_channel(to) {
                turn.set_read_timeout(Duration::from_secs(3));
                let bound = turn.bind_channel(to);
                turn.set_read_timeout(Duration::from_millis(1));
                if let Err(err) = bound {
                    eprintln!("[call] TURN 绑通道失败（{to}）: {err}");
                    return;
                }
            }
            let _ = turn.send(to, bytes);
            return;
        }
        if let Some(sock) = &self.direct {
            let _ = sock.send_to(bytes, to);
        }
    }

    /// 收包并喂回宿主。中继模式下顺手续期分配。
    pub(super) fn poll(&mut self, host: &mut CallHost) -> Vec<Effect> {
        self.refresh_credentials_if_due();
        let mut out = Vec::new();
        let local = self.local;
        if let Some(turn) = self.turn.as_mut() {
            turn.maybe_refresh();
            let mut buf = vec![0u8; DATAGRAM_BUF_SIZE];
            while let Some((peer, data)) = turn.recv(&mut buf) {
                out.extend(host.handle_datagram(peer, local, &data));
            }
            return out;
        }
        if let Some(sock) = &self.direct {
            let mut buf = [0u8; DATAGRAM_BUF_SIZE];
            while let Ok((n, from)) = sock.recv_from(&mut buf) {
                out.extend(host.handle_datagram(from, local, &buf[..n]));
            }
        }
        out
    }
}

fn bind_addr() -> String {
    std::env::var("WXLIKE_MEDIA_BIND").unwrap_or_else(|_| "0.0.0.0:0".into())
}
