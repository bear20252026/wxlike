//! Wire protocol frames shared by the hub, clients, and hub-to-hub transport.
//!
//! This crate intentionally contains only serialization types and the pure
//! bincode codec. Bincode encodes enum variants by declaration order, so
//! **new variants must be appended**; reordering or inserting one silently
//! breaks every existing peer.
//!
//! The async length-prefixed stream framing lives behind the optional
//! `frame-io` feature ([`framing`]); native envelope constructors live behind
//! the default `rand` feature. Browser/wasm32 clients depend with
//! `default-features = false` so neither tokio nor rand is compiled into the
//! wasm closure.

#[cfg(feature = "frame-io")]
pub mod framing;

use serde::{Deserialize, Serialize};

/// `serde_json::Value` 在 bincode 里以 JSON 文本承载的适配器（叶子实现位于
/// `wxlike_types::json_text`，服务端与浏览器共用同一份）。
pub use wxlike_types::json_text as json_bytes;

/// Current protocol version written by this build.
pub const PROTOCOL_VERSION: u8 = 2;

/// `/ws` 的 protocol v3（G03-04）。2 仍然被服务端接受；浏览器要以 v3 发
/// `ClientHello`，才能拿到 `Auth` 后发 `Subscribe/Resume`。
pub const PROTOCOL_V3: u8 = 3;

/// `proto::Capability::Resume`。
pub const CAP_RESUME: u32 = 2;

/// 16 字节消息 id。
pub type MsgId = [u8; 16];

/// The all-zero id: "no dedup key", i.e. a version-1 message.
pub const NO_MSG_ID: MsgId = [0u8; 16];

/// `MsgBody::Custom` kinds reserved by the task book (WP-04/06/08/09) plus the
/// P1 message-operation set (contract §3.5).
pub mod custom_kind {
    /// Mention payload.
    pub const MENTION: &str = "mention";
    /// RTC signaling payload.
    pub const RTC_SIGNAL: &str = "rtc-signal";
    /// 1v1 通话状态通知（服务端状态机变更后走实时连接直投，不落库）。
    pub const CALL_SIGNAL: &str = "call.signal";
    /// Wallet transfer.
    pub const WALLET_TRANSFER: &str = "wallet.transfer";
    /// Wallet red packet.
    pub const WALLET_REDPACKET: &str = "wallet.redpacket";
    /// Wallet red packet claim.
    pub const WALLET_CLAIM: &str = "wallet.redpacket.claim";
    /// Transient "X is typing…" signal: online-only, never persisted, never
    /// parked (the P3 `high_priority` channel; transitional handling in P1).
    pub const TYPING: &str = "typing";
    /// Single forwarded message; payload carries a snapshot of the original.
    pub const FORWARD: &str = "msg.forward";
    /// Merged forward of several messages in one bundle.
    pub const MERGE_FORWARD: &str = "msg.merge";
    /// Sealed 1:1 secret-chat payload (P1 E2EE wiring, ADR-1 optional mode).
    pub const E2EE_DM: &str = "e2ee.dm";
}

/// Wire envelope, versioned so the protocol can evolve independently of storage.
///
/// Version history:
/// * `1` — `conv_id / sender / to / seq / kind / body / sent_at_ms`
/// * `2` — adds `msg_id` (client-generated dedup key), `quote_of` (reply
///   reference) and `receipt` (delivered/read ack), plus `MsgBody::Recall` and
///   `MsgBody::Custom`.
///
/// bincode encodes positionally, so appending fields is only half of
/// compatibility: [`Envelope::from_bytes`] also decodes the version-1 layout
/// explicitly and upgrades it (`msg_id` stays zero, which every consumer treats
/// as "absent"). New fields carry `#[serde(default)]` for the JSON paths.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Envelope {
    /// 信封版本（本端只发/收 2）。
    pub version: u8,
    /// 会话 id。
    pub conv_id: String,
    /// 发送者 user id。
    pub sender: String,
    /// Recipient user ids. Empty = conversation broadcast (delivery to all
    /// conversation members except the sender, once membership exists).
    #[serde(default)]
    pub to: Vec<String>,
    /// 会话内序号。
    pub seq: u64,
    /// 消息大类。
    pub kind: MsgKind,
    /// 消息体。
    pub body: MsgBody,
    /// millis since epoch, set by sender.
    pub sent_at_ms: u64,
    /// Client-generated id; unique across the system, used for dedup, recall
    /// and receipts. Zero for legacy v1 messages.
    #[serde(default)]
    pub msg_id: MsgId,
    /// Message this envelope quotes (reply/reference).
    #[serde(default)]
    pub quote_of: Option<MsgId>,
    /// Delivery/read acknowledgement for `quote_of` (Delivered) or for the id
    /// carried in the variant (Read).
    #[serde(default)]
    pub receipt: Option<Receipt>,
}

/// `MsgKind`：bincode 写的是声明序号。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsgKind {
    /// 文本。
    Text,
    /// 二进制附件。
    Blob,
    /// 系统消息。
    System,
}

/// `MsgBody`：变体序号 0..=4，字段顺序必须与线上协议一致。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum MsgBody {
    /// 文本。
    Text(String),
    /// 原始字节。
    Bytes(Vec<u8>),
    /// 提示。
    Notice(String),
    /// "Un-send `target`": the peer replaces the message with a placeholder.
    Recall {
        /// 被撤回的消息 id。
        target: MsgId,
    },
    /// Structured feature messages (mentions, call signaling, red packets).
    Custom {
        /// 业务 kind，如 `msg.voice` / `wallet.redpacket`。
        kind: String,
        /// JSON 负载；payload 在 bincode 里是 JSON 文本（`json_bytes`）。
        #[serde(with = "json_bytes")]
        payload: serde_json::Value,
    },
}

/// `Receipt`：Delivered=0 / Read=1。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receipt {
    /// The referenced message reached the recipient's device.
    Delivered,
    /// Everything up to and including `up_to_msg_id` was read.
    Read {
        /// 已读上界。
        up_to_msg_id: MsgId,
    },
}

/// The version-1 layout, kept private and only used to decode old bytes.
#[derive(Serialize, Deserialize)]
struct EnvelopeV1 {
    version: u8,
    conv_id: String,
    sender: String,
    #[serde(default)]
    to: Vec<String>,
    seq: u64,
    kind: MsgKind,
    body: MsgBody,
    sent_at_ms: u64,
}

impl Envelope {
    /// Fresh dedup id from the OS RNG.
    #[cfg(feature = "rand")]
    pub fn new_msg_id() -> MsgId {
        use rand::RngCore as _;
        let mut id = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut id);
        id
    }

    /// Whether this envelope is a recall.
    #[must_use]
    pub fn is_recall(&self) -> bool {
        matches!(self.body, MsgBody::Recall { .. })
    }

    /// Transient typing indicator (`Custom{kind:"typing"}`): delivered to
    /// online recipients only, never persisted or parked.
    #[must_use]
    pub fn is_typing(&self) -> bool {
        matches!(&self.body, MsgBody::Custom { kind, .. } if kind == custom_kind::TYPING)
    }

    /// `high_priority` 通道的瞬态帧（ADR-17：`typing` / `rtc-signal` /
    /// `live.signal` / `live.danmaku`）：网关直投在线端，绝不落库/不占会话
    /// seq/不写离线队列。`rtc-signal` 过去漏在内容分支里被归档，这里统一收口。
    #[must_use]
    pub fn is_transient_signal(&self) -> bool {
        matches!(&self.body, MsgBody::Custom { kind, .. } if matches!(
            kind.as_str(),
            custom_kind::TYPING
                | custom_kind::RTC_SIGNAL
                | custom_kind::CALL_SIGNAL
                | "live.signal"
                | "live.danmaku"
        ))
    }

    /// The message this envelope refers to: recall target, quote, or the
    /// message a receipt acknowledges.
    #[must_use]
    pub fn refers_to(&self) -> Option<MsgId> {
        match &self.body {
            MsgBody::Recall { target } => Some(*target),
            _ => match self.receipt {
                Some(Receipt::Read { up_to_msg_id }) => Some(up_to_msg_id),
                _ => self.quote_of,
            },
        }
    }

    /// Conversation broadcast (no explicit recipients).
    #[cfg(feature = "rand")]
    pub fn text(
        conv_id: impl Into<String>,
        sender: impl Into<String>,
        seq: u64,
        text: impl Into<String>,
    ) -> Self {
        Self::direct(conv_id, sender, Vec::new(), seq, text)
    }

    /// Directed message: `to` lists recipient user ids.
    #[cfg(feature = "rand")]
    pub fn direct(
        conv_id: impl Into<String>,
        sender: impl Into<String>,
        to: Vec<String>,
        seq: u64,
        text: impl Into<String>,
    ) -> Self {
        Self::with_body(conv_id, sender, to, seq, MsgBody::Text(text.into()))
    }

    /// Builder used by every constructor: versioned, with a fresh dedup id.
    #[cfg(feature = "rand")]
    pub fn with_body(
        conv_id: impl Into<String>,
        sender: impl Into<String>,
        to: Vec<String>,
        seq: u64,
        body: MsgBody,
    ) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            conv_id: conv_id.into(),
            sender: sender.into(),
            to,
            seq,
            kind: kind_of(&body),
            body,
            sent_at_ms: now_ms(),
            msg_id: Self::new_msg_id(),
            quote_of: None,
            receipt: None,
        }
    }

    /// `Recall` envelope for a message this sender previously sent.
    #[cfg(feature = "rand")]
    pub fn recall(conv_id: impl Into<String>, sender: impl Into<String>, target: MsgId) -> Self {
        let conv_id = conv_id.into();
        let sender = sender.into();
        Self::with_body(conv_id, sender, Vec::new(), 0, MsgBody::Recall { target })
    }

    /// Acknowledgement of this message, authored by `reader` and addressed back
    /// to the original sender. The reader must be named explicitly: the hub
    /// only accepts frames whose `sender` matches the bound connection, so an
    /// ack written in the author's name would be dropped as a forgery.
    #[cfg(feature = "rand")]
    pub fn receipt_from(&self, reader: impl Into<String>, receipt: Receipt) -> Self {
        let reader = reader.into();
        let mut env = Self::with_body(
            self.conv_id.clone(),
            reader,
            vec![self.sender.clone()],
            0,
            MsgBody::Notice(String::new()),
        );
        env.kind = MsgKind::System;
        env.quote_of = Some(self.msg_id);
        env.receipt = Some(receipt);
        env
    }

    /// Attach a quote reference to this envelope.
    #[must_use]
    pub fn quoted(mut self, msg_id: MsgId) -> Self {
        self.quote_of = Some(msg_id);
        self
    }

    /// bincode 编码。
    ///
    /// # Errors
    /// 序列化失败（字段超过 bincode 限制等）时返回错误。
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        Ok(bincode::serialize(self)?)
    }

    /// Decodes version-2 bytes, falling back to the version-1 layout.
    ///
    /// # Errors
    /// 字节既不是合法 v2 也不是合法 v1 信封时返回错误。
    pub fn from_bytes(b: &[u8]) -> anyhow::Result<Self> {
        if let Ok(env) = bincode::deserialize::<Envelope>(b) {
            return Ok(env);
        }
        let old = bincode::deserialize::<EnvelopeV1>(b)?;
        Ok(Self {
            version: old.version,
            conv_id: old.conv_id,
            sender: old.sender,
            to: old.to,
            seq: old.seq,
            kind: old.kind,
            body: old.body,
            sent_at_ms: old.sent_at_ms,
            msg_id: NO_MSG_ID,
            quote_of: None,
            receipt: None,
        })
    }
}

/// `kind` stays derivable from the body so the two cannot disagree.
#[cfg(feature = "rand")]
fn kind_of(body: &MsgBody) -> MsgKind {
    match body {
        MsgBody::Text(_) => MsgKind::Text,
        MsgBody::Bytes(_) | MsgBody::Recall { .. } => MsgKind::Blob,
        MsgBody::Notice(_) | MsgBody::Custom { .. } => MsgKind::System,
    }
}

/// 当前 unix 毫秒时间戳；时钟不可用时回退 0（仅用于原生构造器）。
#[must_use]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl MsgBody {
    /// Placeholder body stored/returned in place of a recalled message.
    pub const RECALLED_TEXT: &'static str = "消息已撤回";

    /// Build the placeholder body for a recalled message.
    #[must_use]
    pub fn recalled() -> Self {
        MsgBody::Notice(Self::RECALLED_TEXT.to_string())
    }

    /// The text a list/search result shows for this body ("preview line").
    ///
    /// Feature payloads (red packets, forwards…) get a human-readable tag
    /// instead of leaking their JSON; images show as `[图片]` like the
    /// mature clients do.
    #[must_use]
    pub fn preview_text(&self) -> String {
        match self {
            MsgBody::Text(t) => t.clone(),
            MsgBody::Bytes(_) => "[图片/媒体]".to_string(),
            MsgBody::Notice(n) => n.clone(),
            MsgBody::Recall { .. } => Self::RECALLED_TEXT.to_string(),
            MsgBody::Custom { kind, payload } => match kind.as_str() {
                custom_kind::WALLET_REDPACKET => "[红包]".to_string(),
                custom_kind::WALLET_TRANSFER => "[转账]".to_string(),
                custom_kind::WALLET_CLAIM => "[红包领取]".to_string(),
                custom_kind::FORWARD => format!(
                    "[转发] {}",
                    payload.get("text").and_then(|v| v.as_str()).unwrap_or("")
                ),
                custom_kind::MERGE_FORWARD => format!(
                    "[合并转发] {}",
                    payload.get("title").and_then(|v| v.as_str()).unwrap_or("")
                ),
                custom_kind::E2EE_DM => "[加密消息]".to_string(),
                other => format!("[{other}]"),
            },
        }
    }
}

/// `/ws` 控制帧。变体序号 **必须**与线上声明顺序一致（bincode 按序号编码）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum WireFrame {
    /// 首帧：**只带凭据，不带 `user_id`**。
    ///
    /// 以前这里是 `Hello { user_id }`，客户端自报身份，hub 收到就注册。
    /// 知道 16 位 user_id（它出现在每条消息的 `sender` 里）就能冒充收实时消息、
    /// 取走并销毁离线队列——issue #3（P0）。现在身份只由服务端从 `token` 解析。
    Hello {
        /// 用户凭据（HTTP 登录拿到的 Bearer token）。空串一律拒绝。
        token: String,
    },
    /// 服务端对 [`WireFrame::Hello`] 的应答：**告诉客户端它是谁**。
    ///
    /// 客户端从此不需要（也不应该）自己知道 user_id——发消息时用它填
    /// `Envelope::sender`。认证失败时服务端直接关连接，不会发这一帧。
    HelloAck {
        /// 服务端解析出的 user id。
        user_id: String,
        /// 这次连接绑定的会话，便于客户端在"设备列表"里认领自己。
        session_id: String,
    },
    /// 服务端拒绝握手：**先给原因，再关连接**。
    ///
    /// 没有这一帧，客户端只能看到 `connection lost: closed by peer: 0`，
    /// 分不清"凭据过期"和"网络断了"——排障会往完全错误的方向走。
    /// 原因只写"哪一类"（无效凭据 / 服务端未配置认证），不回显 token。
    HelloReject {
        /// 拒绝原因（不含 token）。
        reason: String,
    },
    /// 内容帧。
    Msg(Envelope),
    /// Keepalive; also materializes the QUIC stream (lazy-open semantics).
    Ping,
    // ---------------------------------------------------------------------
    // G03-04 / protocol v3. These are **appended**: bincode encodes an enum by
    // variant index, so every v2 frame keeps its exact bytes and an old client
    // keeps working. The hub only sends a v3 frame to a peer that declared v3
    // in [`WireFrame::ClientHello`] (see `crate::proto::Negotiated`).
    // ---------------------------------------------------------------------
    /// First frame of a v3 handshake. **The device identifies itself, the user
    /// never does** — `user_id` still comes only from the credential in
    /// [`WireFrame::Hello`]/[`WireFrame::Auth`].
    ClientHello {
        /// 设备 id。
        device_id: String,
        /// Highest protocol the peer implements (2..=3).
        protocol: u8,
        /// `proto::caps_bits` of the peer's capabilities.
        caps: u32,
    },
    /// Server-side authentication result for a v3 connection: this is where the
    /// client learns who it is and which route generation it now holds.
    ///
    /// `generation` is the lease token for the route row: an old connection can
    /// only clear the route if it still owns the generation (G03-04 要求 1).
    Auth {
        /// user id。
        user_id: String,
        /// device id。
        device_id: String,
        /// session id。
        session_id: String,
        /// 协商出的版本。
        version: u8,
    },
    /// Narrow the streams this connection wants. Scopes are opaque to the hub
    /// (`conv:<id>`), and the server authorises each one — an unauthorised
    /// scope is a close, not a silent drop.
    Subscribe {
        /// opaque scopes，如 `conv:<id>`。
        scopes: Vec<String>,
    },
    /// Server → client range hint: messages `from_seq..=to_seq` are available
    /// for `conv_id`, and `gap` says "you are further behind than a page".
    Event {
        /// 会话 id。
        conv_id: String,
        /// 起始序号。
        from_seq: u64,
        /// 结束序号。
        to_seq: u64,
        /// 是否缺口过大。
        gap: bool,
    },
    /// Client → server: "I have persisted through `stored_cursor`". This is the
    /// only acknowledgement that retires a parked frame (G03-02).
    Ack {
        /// 会话 id。
        conv_id: String,
        /// 已落库游标。
        stored_cursor: u64,
    },
    /// Client → server after a reconnect: send what is missing after `cursor`.
    Resume {
        /// 会话 id。
        conv_id: String,
        /// 本地游标。
        cursor: u64,
    },
    // ---------------------------------------------------------------------
    // Hub-to-hub control frames. These are **never** sent to clients: they
    // travel only through the MQ queue between hubs, appended after Resume so
    // client-visible variant indices stay unchanged.
    // ---------------------------------------------------------------------
    /// A content frame forwarded to another hub. Carrying `source_hub` lets
    /// the target publish a [`WireFrame::DeliveryReceipt`] back after the
    /// frame is actually written/parked, instead of treating `mq.publish` as
    /// end-to-end delivery.
    RoutedMsg {
        /// 源 hub id。
        source_hub: String,
        /// 原始内容信封。
        envelope: Envelope,
    },
    /// Target hub accepted (or durably parked) a [`WireFrame::RoutedMsg`].
    /// `msg_key` is the same hex `msg_id` key the source outbox uses.
    DeliveryReceipt {
        /// 源 outbox 的消息键。
        msg_key: String,
        /// 收件人。
        recipient: String,
    },
}

/// 单个线协议帧反序列化的字节上限，与 [`framing::MAX_FRAME`] 对齐。
///
/// 所有入站帧都必须经 [`WireFrame::from_bytes`] 解析；bincode 1.x 默认不设
/// 长度上限，恶意 `Vec`/`String` 长度前缀会在分配阶段触发 OOM。这里统一收口。
pub const MAX_WIRE_BYTES: u64 = 8 * 1024 * 1024;

impl WireFrame {
    /// bincode 编码。
    ///
    /// # Errors
    /// 序列化失败（字段超过 bincode 限制等）时返回错误。
    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        Ok(bincode::serialize(self)?)
    }

    /// bincode 解码，并挡掉超大帧。
    ///
    /// # Errors
    /// 超限、截断、尾部多余字节或字段类型不符时返回错误。
    pub fn from_bytes(b: &[u8]) -> anyhow::Result<Self> {
        // 外层硬预检：bincode 的 `with_limit` 主要约束内部长度前缀（Vec/String）
        // 的分配，对切片入口的整体长度不会 fail-closed，且 `allow_trailing_bytes`
        // 允许尾随字节——仅靠它，8MB 常量在切片路径上会被名义化（#653 问题 8）。
        // 因此进入 bincode 前先显式拒绝超长与缺判别式的短帧，不预分配输出结构。
        if (b.len() as u64) > MAX_WIRE_BYTES {
            return Err(anyhow::anyhow!(
                "wire frame {} bytes over cap {MAX_WIRE_BYTES}",
                b.len()
            ));
        }
        if b.len() < 4 {
            return Err(anyhow::anyhow!(
                "wire frame too short: missing bincode discriminant ({} bytes)",
                b.len()
            ));
        }
        // 解码期再挂同一字节上限：内部长度前缀声明超大时在读取/分配阶段失败（纵深防御）。
        // 必须与 `bincode::serialize` 的线格式一致：固定宽度整数 + 允许尾随字节
        // （`bincode::options()` 的默认是 varint + 拒尾随，会解不开既有帧）；
        // `with_limit` 定义在 `bincode::Options` trait 上，必须显式引入。
        use bincode::Options as _;
        let opts = bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .allow_trailing_bytes()
            .with_limit(MAX_WIRE_BYTES);
        Ok(opts.deserialize(b)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_keeps_its_v2_variant_index() {
        // bincode encodes an enum variant as a little-endian u32. Ping is the
        // fifth variant, so its wire image must stay exactly 4.
        assert_eq!(WireFrame::Ping.to_bytes().unwrap(), 4u32.to_le_bytes());
    }

    #[test]
    fn frames_roundtrip() {
        for frame in [
            WireFrame::ClientHello {
                device_id: "web-1".into(),
                protocol: PROTOCOL_V3,
                caps: CAP_RESUME,
            },
            WireFrame::Hello {
                token: "tok".into(),
            },
            WireFrame::Subscribe {
                scopes: vec!["conv:*".into(), "conv:g-1".into()],
            },
            WireFrame::Resume {
                conv_id: "g-1".into(),
                cursor: 41,
            },
        ] {
            let bytes = frame.to_bytes().expect("encode");
            let back = WireFrame::from_bytes(&bytes).expect("decode");
            assert_eq!(back, frame);
        }
    }

    #[test]
    fn oversize_frame_is_rejected_before_deserialization() {
        // 超过协议上限：外层长度预检先 fail-closed，解码期 limit 再兜底（双保险），
        // 不诱导超大分配。
        let huge = vec![0u8; (MAX_WIRE_BYTES + 1) as usize];
        assert!(WireFrame::from_bytes(&huge).is_err());
    }

    #[test]
    fn too_short_frame_is_rejected() {
        assert!(WireFrame::from_bytes(&[]).is_err(), "空帧必须拒收");
        assert!(
            WireFrame::from_bytes(&[0u8; 3]).is_err(),
            "缺判别式头部必须拒收"
        );
    }

    #[test]
    fn inner_length_prefix_cannot_exceed_decode_limit() {
        // 输入整体不超外层上限，但 bincode 内部 String 长度前缀声明了超大长度：
        // 解码期 limit 必须 fail-closed，不能诱导超大分配。
        let mut buf = Vec::with_capacity(12);
        buf.extend_from_slice(&0u32.to_le_bytes()); // WireFrame::Hello 判别式 0
        buf.extend_from_slice(&(MAX_WIRE_BYTES + 1).to_le_bytes()); // token 长度前缀
        assert!(WireFrame::from_bytes(&buf).is_err());
    }

    #[cfg(feature = "rand")]
    #[test]
    fn envelope_text_roundtrips_through_frame() {
        let env = Envelope::text("d-alice~bob", "u-alice", 42, "hello");
        let bytes = WireFrame::Msg(env.clone()).to_bytes().expect("encode");
        match WireFrame::from_bytes(&bytes).expect("decode") {
            WireFrame::Msg(back) => assert_eq!(back, env),
            other => panic!("decoded wrong variant: {other:?}"),
        }
    }
}
