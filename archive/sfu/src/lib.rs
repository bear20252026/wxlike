//! 服务端 SFU（Selective Forwarding Unit）：把 N 个人的媒体在服务端汇聚再分发。
//!
//! 为什么必须要有它：mesh 是每人向其他人各发一路，上行 = 码率 × (人数−1)。
//! 8 人音频还行，几十人就是灾难；上百人更不可能。SFU 把"每人 N−1 路上行"
//! 变成"每人 1 路上行 + 1 路下行/订阅"，带宽与 CPU 都与人数线性而非平方相关。
//!
//! 架构参照 `refs/atm0s-media-server`（Rust + str0m，与我们同一套栈）的
//! `transport_webrtc` + `media_core` 分层，但按其思路重写而非翻译：
//! 这里只做单节点的"接入 + 转发"，跨节点级联（他们的 `media_connector`）
//! 留给下一层——单节点的容量先算清楚，级联才有意义。
//!
//! ## 关键设计
//!
//! * **每个参与者一个 UDP socket**。省掉 ICE ufrag 解复用：包从哪个 socket
//!   进来就是谁。代价是每人占一个端口（OS 上限远大于房间人数）。
//! * **SFU 永远是 answerer**（`MediaSession::new(false)`）：客户端发 offer，
//!   服务端回 answer，候选直接写在 answer 里，不需要 trickle。
//! * **转发的是编码后的载荷**，不解码不混流：收到谁的 `MediaData` 就原样写给
//!   其他每个人的 `write_audio`，由各自的会话映射成自己协商到的 payload type。
//!   这是 SFU 与 MCU 的本质区别，也是它能扛几百人的原因。
//! * **入会是服务端裁决的**（#58）：`join` 只收 Bearer token，不接受客户端
//!   自报的 peer id；账号由平台会话解析，房间成员资格走平台既有的
//!   `conv_member_allowed`。非成员与不存在的房间返回同一个 404，避免探测。
//!
//! ## 容量
//!
//! 音频 20ms 一帧、每人 50 包/秒。转发量 = 发布者数 × 订阅者数 × 50。
//! 100 人音频全互联转发约 50 万包/秒——单节点可以，但已经很重；
//! 几百人需要把房间拆到多节点并用级联（每人只在本节点内转发，跨节点各一条
//! 上行）。所以本模块刻意把"一个房间 = 一个节点"作为边界。

pub mod live;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use anyhow::Context as _;
use serde::Serialize;
use wxlike_core::net::primary_ipv4;
use wxlike_platform::{AccountSessions, PlatformError, PlatformState, RealtimeCalls};
use wxlike_rtc::media::{Datagram, MediaSession};

/// 默认房间容量（与通话控制面的产品上限一致）。
pub const DEFAULT_CAPACITY: usize = 50;

/// 单 tick（约 10ms）全局收包数预算：洪泛时保证一轮有界，剩余包留待下一 tick。
pub const MAX_PACKETS_PER_TICK: usize = 512;
/// 单 tick 全局字节预算（与包数双闸，防大包洪泛；约 256KiB）。
pub const MAX_BYTES_PER_TICK: usize = 256 * 1024;
/// 单个 socket 单轮收包上限：公平性，防止一个洪泛 socket 占满整轮饿死其他 socket。
const MAX_PACKETS_PER_SOCKET_PER_TICK: usize = 64;

/// `join` 的拒绝原因。HTTP 状态随错误一起给出，接线时直接映射。
#[derive(Debug, thiserror::Error)]
pub enum SfuJoinError {
    #[error("missing or invalid session token")]
    Unauthorized,
    /// 非成员、房间不存在、conv 格式非法一律 404：不泄露房间是否存在。
    #[error("not found")]
    NotFound,
    #[error("room is full")]
    Full,
    /// 同一个账号已经在房里：不顶替旧会话（旧行为等于"用他人 id 踢人"）。
    #[error("peer already joined")]
    PeerConflict,
    #[error("internal failure: {0}")]
    Internal(String),
    #[error("media negotiation failed: {0}")]
    Media(#[from] anyhow::Error),
}

impl SfuJoinError {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::NotFound => 404,
            Self::Full | Self::PeerConflict => 409,
            Self::Media(_) => 400,
            Self::Internal(_) => 500,
        }
    }
}

/// 加入成功后返回给客户端的东西。
#[derive(Debug, Clone, Serialize)]
pub struct JoinReply {
    /// 服务端的 SDP answer（含候选）。
    pub sdp: serde_json::Value,
    /// 服务端媒体地址，客户端把数据报发到这里。
    pub media_addr: SocketAddr,
}

/// 被转发的媒体轨类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaTrack {
    Audio,
    Video,
}

struct Participant {
    session: MediaSession,
    socket: UdpSocket,
    /// 写进 SDP 的地址（绑 0.0.0.0 时换成对外地址）。
    advertised: SocketAddr,
    /// 是否请求了视频 m-line。
    video: bool,
    /// G09-03：只有 publisher 的媒体会被转发；观众/纯订阅端的上行一律忽略。
    publisher: bool,
    /// G09-03：服务端侧的发布静音（主播/主持人远端静音，不依赖客户端自称）。
    audio_muted: bool,
    video_muted: bool,
}

/// 一个房间（= 一个 SFU 节点上的一个转发域）。
pub struct SfuRoom {
    /// 会话与成员资格的唯一来源（只调用，不修改平台）。
    platform: PlatformState,
    /// 本房间对应的会话 id（直聊 `d-a~b` / 群 `g-…` / 频道）。
    conv: String,
    /// 房间人数上限（含正在协商中的参与者）。
    capacity: usize,
    participants: HashMap<String, Participant>,
    /// 对外宣告的 IP（`WXLIKE_SFU_ADVERTISE` 或自动探测）。
    advertise: IpAddr,
    /// 收到的包数（诊断：0 说明根本没通到 SFU）。
    pub recv_packets: u64,
    /// 发出的包数。
    pub sent_packets: u64,
    /// 会话泵出错次数（诊断）。
    pub step_errors: u64,
    /// 端口分配：0 表示让 OS 选（测试用），否则从 base 递增。
    base_port: u16,
    next_port: u16,
}

impl SfuRoom {
    /// `advertise = None` 时自动探测本机网卡地址。
    pub fn new(
        platform: PlatformState,
        conv: &str,
        advertise: Option<IpAddr>,
        base_port: u16,
    ) -> Self {
        Self::with_capacity(platform, conv, DEFAULT_CAPACITY, advertise, base_port)
    }

    pub fn with_capacity(
        platform: PlatformState,
        conv: &str,
        capacity: usize,
        advertise: Option<IpAddr>,
        base_port: u16,
    ) -> Self {
        let advertise = advertise.unwrap_or_else(|| {
            primary_ipv4()
                .map(IpAddr::V4)
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        });
        Self {
            platform,
            conv: conv.to_string(),
            capacity,
            participants: HashMap::new(),
            recv_packets: 0,
            sent_packets: 0,
            step_errors: 0,
            advertise,
            base_port,
            next_port: base_port,
        }
    }

    /// 从环境变量构造：`WXLIKE_SFU_ADVERTISE` / `WXLIKE_SFU_PORT`。
    pub fn from_env(platform: PlatformState, conv: &str) -> Self {
        let advertise = std::env::var("WXLIKE_SFU_ADVERTISE")
            .ok()
            .and_then(|s| s.parse::<IpAddr>().ok());
        let base = std::env::var("WXLIKE_SFU_PORT")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        Self::new(platform, conv, advertise, base)
    }

    pub fn conv(&self) -> &str {
        &self.conv
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn participants(&self) -> Vec<String> {
        self.participants.keys().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.participants.len()
    }

    pub fn is_empty(&self) -> bool {
        self.participants.is_empty()
    }

    pub fn connected(&self) -> usize {
        self.participants
            .values()
            .filter(|p| p.session.is_connected())
            .count()
    }

    /// 鉴权与准入：token → user_id，并校验房间成员关系。
    ///
    /// 非成员与不存在的房间走同一个错误，外部无法区分"房间存在但我不在"。
    fn authorize_join(&self, token: &str) -> Result<String, SfuJoinError> {
        let user = self
            .platform
            .lookup_token(token)
            .map_err(|e| SfuJoinError::Internal(format!("session lookup failed: {e}")))?
            .ok_or(SfuJoinError::Unauthorized)?;
        match self.platform.conv_member_allowed(&self.conv, &user) {
            Ok(true) => Ok(user),
            Ok(false) | Err(PlatformError::NotFound) | Err(PlatformError::BadInput(_)) => {
                Err(SfuJoinError::NotFound)
            }
            Err(e) => Err(SfuJoinError::Internal(format!(
                "membership lookup failed: {e}"
            ))),
        }
    }

    /// 解析会话 token 对应的账号（不加入房间）。直播/连麦的角色校验要先
    /// 确认"进来的确实是这个人"，而不是客户端自报的 id。
    pub fn resolve_user(&self, token: &str) -> Result<String, SfuJoinError> {
        self.authorize_join(token)
    }

    /// 加入：先鉴权与校验，再收 offer、回 answer。
    ///
    /// 参与者 id 一律取平台会话解析出的 user_id；客户端自报的 id 不进这个函数。
    pub fn join(
        &mut self,
        token: &str,
        offer: serde_json::Value,
        video: bool,
    ) -> Result<JoinReply, SfuJoinError> {
        self.join_mode(token, offer, video, true)
    }

    /// 以观众身份加入（G09-05 直播）：可以订阅，永不转发其上行。
    pub fn join_viewer(
        &mut self,
        token: &str,
        offer: serde_json::Value,
        video: bool,
    ) -> Result<JoinReply, SfuJoinError> {
        self.join_mode(token, offer, video, false)
    }

    /// `publisher = false` 的参与者只能收，不能发；这是直播观众"观看不产生
    /// 上行麦克风"的服务端保证，而不仅是客户端不写。
    pub fn join_mode(
        &mut self,
        token: &str,
        offer: serde_json::Value,
        video: bool,
        publisher: bool,
    ) -> Result<JoinReply, SfuJoinError> {
        let user = self.authorize_join(token)?;

        // 重名 = 拒绝，不再 leave 旧会话：否则知道对方 id 就能把人踢下线。
        if self.participants.contains_key(&user) {
            return Err(SfuJoinError::PeerConflict);
        }
        if self.participants.len() >= self.capacity {
            return Err(SfuJoinError::Full);
        }

        let socket = self.bind_socket()?;
        socket
            .set_nonblocking(true)
            .context("SFU socket 设为非阻塞失败")?;
        let local = socket.local_addr().context("SFU socket 取本地地址失败")?;
        let advertised = SocketAddr::new(self.advertise, local.port());

        // answerer 一侧：候选必须先注入，answer 里才有 candidate 行
        let mut session = MediaSession::new(false);
        session.add_host_candidate(advertised);
        let sdp = session
            .accept_offer(offer)
            .context("SFU 无法接受该 offer（SDP 解析或编解码协商失败）")?;

        self.participants.insert(
            user,
            Participant {
                session,
                socket,
                advertised,
                video,
                publisher,
                audio_muted: false,
                video_muted: false,
            },
        );
        Ok(JoinReply {
            sdp,
            media_addr: advertised,
        })
    }

    /// 切换发布权限（连麦批准/取消、观众转主播）。
    pub fn set_publisher(&mut self, user: &str, publisher: bool) -> bool {
        match self.participants.get_mut(user) {
            Some(p) => {
                p.publisher = publisher;
                true
            }
            None => false,
        }
    }

    pub fn is_publisher(&self, user: &str) -> bool {
        self.participants.get(user).is_some_and(|p| p.publisher)
    }

    /// 服务端侧静音：即使客户端继续发送，SFU 也不再转发该轨。
    pub fn set_published_muted(&mut self, user: &str, track: MediaTrack, muted: bool) -> bool {
        match self.participants.get_mut(user) {
            Some(p) => {
                match track {
                    MediaTrack::Audio => p.audio_muted = muted,
                    MediaTrack::Video => p.video_muted = muted,
                }
                true
            }
            None => false,
        }
    }

    pub fn track_muted(&self, user: &str, track: MediaTrack) -> Option<bool> {
        self.participants.get(user).map(|p| match track {
            MediaTrack::Audio => p.audio_muted,
            MediaTrack::Video => p.video_muted,
        })
    }

    /// 移除参与者。`user` 是服务端绑定的账号 id（与 `join` 的解析结果同一来源）。
    pub fn leave(&mut self, user: &str) {
        self.participants.remove(user);
    }

    /// 一轮：收包 → 喂会话 → 泵 → 把发布者的媒体转发给其他所有人 → 发出去。
    ///
    /// 调用方（服务端循环）应当 10ms 调一次。整轮是**非阻塞**的。
    pub fn poll(&mut self) {
        self.receive_all();
        let pending = self.collect_forwardable();
        self.forward(pending);
    }

    /// 1) 收：从每个参与者的 socket 收包，但单 tick 有包数/字节双预算。
    ///
    /// 旧实现对单个 socket `while let Ok` 收干，远端洪泛可在一个 tick 内卡死
    /// 整个房间（其他 socket/房间得不到调度）。现在：
    /// * 全局 [`MAX_PACKETS_PER_TICK`] / [`MAX_BYTES_PER_TICK`] 耗尽即停，
    ///   剩余数据报留在 OS socket 缓冲，留待下一 tick（不丢包、不饿死后续 tick）；
    /// * 多轮轮转，每个 socket 每轮最多 [`MAX_PACKETS_PER_SOCKET_PER_TICK`] 包，
    ///   一个洪泛 socket 不能在单轮占满全部预算而饿死其他 socket；
    /// * 单 tick 工作量严格有界（最多约全局包数 + 每 socket 一次 WouldBlock 探测）。
    fn receive_all(&mut self) {
        let mut buf = [0u8; 2048];
        let mut packets_left = MAX_PACKETS_PER_TICK;
        let mut bytes_left = MAX_BYTES_PER_TICK;
        let mut progressed = true;
        while progressed && packets_left > 0 && bytes_left > 0 {
            progressed = false;
            for p in self.participants.values_mut() {
                if packets_left == 0 || bytes_left == 0 {
                    break;
                }
                let mut socket_packets = 0usize;
                while socket_packets < MAX_PACKETS_PER_SOCKET_PER_TICK
                    && packets_left > 0
                    && bytes_left > 0
                {
                    match p.socket.recv_from(&mut buf) {
                        Ok((n, from)) => {
                            self.recv_packets += 1;
                            packets_left -= 1;
                            bytes_left = bytes_left.saturating_sub(n);
                            socket_packets += 1;
                            progressed = true;
                            let d = Datagram {
                                data: buf[..n].to_vec(),
                                source: from,
                                destination: p.advertised,
                            };
                            if let Err(err) = p.session.handle_receive(&d) {
                                // 媒体会话解析错误计入诊断，不静默吞掉。
                                self.step_errors += 1;
                                eprintln!("[sfu] handle_receive failed: {err}");
                            }
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(e) => {
                            self.step_errors += 1;
                            eprintln!("[sfu] recv_from failed: {e}");
                            break;
                        }
                    }
                }
            }
        }
    }

    /// 2) 泵 + 收集待转发载荷。只收发布者、只收未静音的轨。
    fn collect_forwardable(&mut self) -> Vec<(String, MediaTrack, Vec<u8>)> {
        let mut pending = Vec::new();
        for (id, p) in self.participants.iter_mut() {
            // 观众也要泵会话：转给他们的包只有在 step() 里才会真正发出。
            let audio_mid = p.session.audio_mid();
            let video_mid = p.session.video_mid();
            let Ok((events, datagrams)) = p.session.step() else {
                self.step_errors += 1;
                continue;
            };
            for d in datagrams {
                if p.socket.send_to(&d.data, d.destination).is_ok() {
                    self.sent_packets += 1;
                }
            }
            if !p.publisher {
                continue;
            }
            if std::env::var("SFU_DEBUG").is_ok() {
                for ev in &events {
                    eprintln!("[sfu {}] {:?}", id, ev);
                }
            }
            Self::collect_publisher_media(id, p, audio_mid, video_mid, events, &mut pending);
        }
        pending
    }

    /// 3) 转发：同一份编码载荷写给其他每个人，各自映射到自己的 PT。
    fn forward(&mut self, pending: Vec<(String, MediaTrack, Vec<u8>)>) {
        for (from, track, payload) in pending {
            for (id, p) in self.participants.iter_mut() {
                if *id == from {
                    continue;
                }
                // 还没协商完/已断开的会话会报错，丢掉即可
                Self::write_track(p, track, &payload);
            }
        }
    }

    /// 一路媒体写给某个参与者的会话；纯音频端不写视频。
    fn write_track(p: &mut Participant, track: MediaTrack, payload: &[u8]) {
        match track {
            MediaTrack::Audio => {
                let _ = p.session.write_audio(payload);
            }
            MediaTrack::Video => {
                if p.video {
                    let _ = p.session.write_video(payload);
                }
            }
        }
    }

    /// 从一位发布者的事件里收媒体：音/视频各自只认协商到的 mid，静音的轨丢弃。
    fn collect_publisher_media(
        id: &str,
        p: &Participant,
        audio_mid: Option<str0m::media::Mid>,
        video_mid: Option<str0m::media::Mid>,
        events: Vec<str0m::Event>,
        pending: &mut Vec<(String, MediaTrack, Vec<u8>)>,
    ) {
        for ev in events {
            let str0m::Event::MediaData(md) = ev else {
                continue;
            };
            if Some(md.mid) == audio_mid && !p.audio_muted {
                pending.push((id.to_string(), MediaTrack::Audio, md.data));
            } else if Some(md.mid) == video_mid && !p.video_muted {
                pending.push((id.to_string(), MediaTrack::Video, md.data));
            }
        }
    }

    fn bind_socket(&mut self) -> anyhow::Result<UdpSocket> {
        if self.base_port == 0 {
            // 测试/单机：让 OS 选端口
            return Ok(UdpSocket::bind("0.0.0.0:0")?);
        }
        // 固定端口段：便于防火墙放行
        let mut last_err = None;
        for _ in 0..64 {
            let port = self.next_port;
            self.next_port = if self.next_port >= 65500 {
                self.base_port
            } else {
                self.next_port + 1
            };
            match UdpSocket::bind(("0.0.0.0", port)) {
                Ok(s) => return Ok(s),
                Err(e) => last_err = Some(e),
            }
        }
        Err(anyhow::anyhow!(
            "端口段 {} 起连续 64 个都绑不上: {:?}",
            self.base_port,
            last_err
        ))
    }
}
