//! LiveKit claims 与 grant 结构：[`VideoGrant`] / [`SipGrant`]、
//! [`WxlikeClaims`] / [`AccessClaims`] / [`AccessRequest`] / [`IssuedAccess`]、
//! [`ParticipantKind`]，以及 `MediaScope` → `VideoGrant` 的翻译 [`grant_for`]。
//!
//! 从原 `livekit.rs` 按"claims 与 grant 结构"职责原样搬来；JWT claim 字段名、
//! `video` grant 三态语义与线格式（缺省即不序列化）一字未改。

use super::*;


/// 上游 `is_default`（`access_token.rs:98`）：配合 `skip_serializing_if` 使用，
/// 让"没有声明的能力"在 JSON 里**缺席**而不是写成 `false`。这两件事在 LiveKit
/// 语义里不等价 —— 缺省由读取侧按 `unwrap_or(true)` 等规则补齐。
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// `video` grant：sidecar 看得懂的那部分能力声明。字段名与字段集合照抄上游
/// `VideoGrants`（`access_token.rs:45-96`），线格式是 LiveKit 的 camelCase
/// （`roomJoin` / `canPublish` / `canPublishData` / `canPublishSources` …）。
///
/// **三态是重点**：`canPublish` / `canSubscribe` / `canPublishData` /
/// `canUpdateOwnMetadata` 是 `Option<bool>`，缺省含义由 [`VideoGrant`] 的
/// 取值方法决定（上游 `access_token.rs:102-118`）：
///
/// * `canPublish` 缺席 = **允许**（`unwrap_or(true)`）；
/// * `canSubscribe` 缺席 = **允许**；
/// * `canPublishData` 缺席 = 跟随 `canPublish`；
/// * `canUpdateOwnMetadata` 缺席 = **不允许**。
///
/// 用 `bool` 会把"没声明"读成"禁止"，与 LiveKit 服务端不一致：同一枚由
/// LiveKit SDK 签出的令牌，两边会得出相反的结论。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VideoGrant {
    // actions on rooms
    #[serde(skip_serializing_if = "is_default")]
    pub room_create: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub room_list: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub room_record: bool,

    // actions on a particular room
    #[serde(skip_serializing_if = "is_default")]
    pub room_admin: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub room_join: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub room: String,
    #[serde(skip_serializing_if = "is_default")]
    pub destination_room: String,

    // permissions within a room
    #[serde(skip_serializing_if = "is_default")]
    pub can_publish: Option<bool>,
    #[serde(skip_serializing_if = "is_default")]
    pub can_subscribe: Option<bool>,
    #[serde(skip_serializing_if = "is_default")]
    pub can_publish_data: Option<bool>,

    /// TrackSource 类型白名单。上游注释（`access_token.rs:72-74`）写明"一旦
    /// 设定即取代 `canPublish`"，但**判定发生在 sidecar 侧**（`livekit/protocol`
    /// 的 auth 包，本 checkout 未含），所以这里只保留字段本身，不提供
    /// 推断式访问器 —— 本仓库不假装自己实现了那份判定。
    #[serde(skip_serializing_if = "is_default")]
    pub can_publish_sources: Vec<String>,

    /// 默认不允许参与者改自己的 metadata（上游 `access_token.rs:77-79`）。
    #[serde(skip_serializing_if = "is_default")]
    pub can_update_own_metadata: Option<bool>,

    // actions on ingresses
    #[serde(skip_serializing_if = "is_default")]
    pub ingress_admin: bool,

    // participant is not visible to other participants (useful when making bots)
    #[serde(skip_serializing_if = "is_default")]
    pub hidden: bool,

    // indicates to the room that current participant is a recorder
    #[serde(skip_serializing_if = "is_default")]
    pub recorder: bool,

    // indicates to the room that current participant is an agent
    #[serde(skip_serializing_if = "is_default")]
    pub agent: bool,
}

impl VideoGrant {
    /// 上游 `access_token.rs:103-105`：缺省即允许。
    pub fn can_publish(&self) -> bool {
        self.can_publish.unwrap_or(true)
    }

    /// 上游 `access_token.rs:107-109`：缺省即允许。
    pub fn can_subscribe(&self) -> bool {
        self.can_subscribe.unwrap_or(true)
    }

    /// 上游 `access_token.rs:111-113`：缺省跟随 `canPublish`。
    pub fn can_publish_data(&self) -> bool {
        self.can_publish_data.unwrap_or_else(|| self.can_publish())
    }

    /// 上游 `access_token.rs:115-117`：缺省即不允许。
    pub fn can_update_own_metadata(&self) -> bool {
        self.can_update_own_metadata.unwrap_or(false)
    }
}

/// 上游 `SIPGrants`（`access_token.rs:120-135`）。wxlike 目前没有 SIP 接入，
/// 但字段集合照抄有两个理由：与 sidecar 的 claims 结构可比对；`ensure_sip_*`
/// 两个判定函数能原样落地（见 `pkg/service/auth.go:232-246`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SipGrant {
    /// manage sip resources
    #[serde(skip_serializing_if = "is_default")]
    pub admin: bool,
    /// make outbound calls
    #[serde(skip_serializing_if = "is_default")]
    pub call: bool,
}

/// wxlike 私有 claim 命名空间：LiveKit 会原样忽略未知 claim，但我们的信令面
/// 用它来绑定 call/device/scope/代次/引擎——房间名之外的细粒度撤销靠它。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WxlikeClaims {
    #[serde(default)]
    pub call: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub scope: MediaScope,
    #[serde(default)]
    pub generation: u64,
    /// 令牌是为哪个引擎签的（`livekit` / `str0m`）。
    #[serde(default)]
    pub engine: String,
}

/// sidecar 侧的参与者种类。取值与上游 proto
/// `livekit-protocol/src/livekit.rs` 的 `participant_info::Kind`
/// （`STANDARD=0 / INGRESS=1 / EGRESS=2 / SIP=3 / AGENT=4 / CONNECTOR=7 / BRIDGE=8`）
/// 一一对应；`Connector`/`Bridge` 是 LiveKit Cloud 专用，本项目用不到，
/// 但保留 tag 数值以免和 sidecar 的数字对不上号。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ParticipantKind {
    Standard,
    Ingress,
    Egress,
    Sip,
    Agent,
    Connector,
    Bridge,
}

impl ParticipantKind {
    /// proto 里的数值（给 sidecar/遥测对齐用，不是我们自己的排序）。
    pub fn tag(self) -> i32 {
        match self {
            Self::Standard => 0,
            Self::Ingress => 1,
            Self::Egress => 2,
            Self::Sip => 3,
            Self::Agent => 4,
            Self::Connector => 7,
            Self::Bridge => 8,
        }
    }

    /// 上游 proto 的 `Kind::as_str_name()`（同一份字符串，稳定、可反解）。
    pub fn as_str_name(self) -> &'static str {
        match self {
            Self::Standard => "STANDARD",
            Self::Ingress => "INGRESS",
            Self::Egress => "EGRESS",
            Self::Sip => "SIP",
            Self::Agent => "AGENT",
            Self::Connector => "CONNECTOR",
            Self::Bridge => "BRIDGE",
        }
    }

    /// claims 的 `kind` 是自由字符串（上游 `Claims::kind: String`，
    /// `access_token.rs:280`；测试里用的是小写 `"agent"`）。这里同时接受
    /// 小写与 proto 的 `SCREAMING_SNAKE` 两种写法，认不出来即 `None`——
    /// 认不出来当 Standard（权限面最小的一侧），不猜。
    pub fn from_claim(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_uppercase().replace('-', "_");
        match norm.as_str() {
            "" | "STANDARD" | "SDK" => Some(Self::Standard),
            "INGRESS" => Some(Self::Ingress),
            "EGRESS" => Some(Self::Egress),
            "SIP" => Some(Self::Sip),
            "AGENT" => Some(Self::Agent),
            "CONNECTOR" => Some(Self::Connector),
            "BRIDGE" => Some(Self::Bridge),
            _ => None,
        }
    }
}

/// 解码后的 LiveKit 访问令牌声明。时间字段是 **Unix 秒**（JWT 规范，
/// 与 LiveKit 一致），不要和内部媒体令牌的毫秒混用。
///
/// 字段集合照抄上游 `Claims`（`access_token.rs:267-303`）：`exp`/`iss`/`nbf`/
/// `sub`/`name`/`kind`/`video`/`sip`/`sha256`/`metadata`/`attributes`。
/// 其中 `jti`/`iat`/`wxlike` 是 **LiveKit 里没有、我们自研** 的三枚：
/// `jti` 给信令面做一次性防重放，`iat` 给审计看签发时刻，`wxlike` 绑定
/// call/device/scope/代次/引擎（LiveKit 只认房间名，粒度不够）。
/// 上游的 `room_config`（`Option<livekit_protocol::RoomConfiguration>`）
/// **没有移植**：它依赖 `livekit-protocol` 的 protobuf 类型，新增依赖必须走
/// integration-request，见 `integration-requests/G09/`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccessClaims {
    pub iss: String,
    #[serde(skip_serializing_if = "is_default")]
    pub sub: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jti: Option<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub iat: u64,
    pub nbf: u64,
    pub exp: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub name: String,
    #[serde(skip_serializing_if = "is_default")]
    pub kind: String,
    #[serde(skip_serializing_if = "is_default")]
    pub video: VideoGrant,
    #[serde(skip_serializing_if = "is_default")]
    pub sip: SipGrant,
    /// 上游用它校验 HTTP 报文完整性（`access_token.rs:296`）。
    #[serde(skip_serializing_if = "is_default")]
    pub sha256: String,
    #[serde(skip_serializing_if = "is_default")]
    pub metadata: String,
    #[serde(skip_serializing_if = "is_default")]
    pub attributes: std::collections::HashMap<String, String>,
    #[serde(skip_serializing_if = "is_default")]
    pub wxlike: WxlikeClaims,
}

impl AccessClaims {
    /// 上游 `ParticipantImpl.IsRecorder`（`pkg/rtc/participant.go:605-608`）：
    /// `kind == EGRESS || video.Recorder`。ADR-25 下这类令牌**一律不签**，
    /// 见 [`assert_sidecar_grant_allowed`]。
    pub fn is_recorder(&self) -> bool {
        matches!(
            ParticipantKind::from_claim(&self.kind),
            Some(ParticipantKind::Egress)
        ) || self.video.recorder
    }

    /// 上游 `ParticipantImpl.IsAgent`（`pkg/rtc/participant.go:610-613`）：
    /// `kind == AGENT || video.Agent`。
    pub fn is_agent(&self) -> bool {
        matches!(
            ParticipantKind::from_claim(&self.kind),
            Some(ParticipantKind::Agent)
        ) || self.video.agent
    }

    /// 上游 `ParticipantImpl.IsDependent`（`pkg/rtc/participant.go:615-622`）：
    /// agent/egress 这类"依附参与者"不决定房间生死——房间空不空只看独立成员。
    /// [`crate::room::Room::close_if_empty`] 用同一条规则。
    pub fn is_dependent(&self) -> bool {
        match ParticipantKind::from_claim(&self.kind) {
            Some(ParticipantKind::Agent) | Some(ParticipantKind::Egress) => true,
            _ => self.video.agent || self.video.recorder,
        }
    }

    /// claims 的 `kind` 解析出的参与者种类；认不出来当 `Standard`（最小权限侧）。
    pub fn participant_kind(&self) -> ParticipantKind {
        ParticipantKind::from_claim(&self.kind).unwrap_or(ParticipantKind::Standard)
    }
}

/// 一次入房凭证的请求。`identity` 是 LiveKit 侧的用户身份（= user id），
/// 设备靠 `device` 区分：同一用户的两台设备是两个 LiveKit participant。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessRequest {
    pub room: String,
    pub identity: String,
    pub device: String,
    pub call: String,
    pub scope: MediaScope,
    pub generation: u64,
    pub engine: String,
    /// 上游 claim `name`（`access_token.rs:278`）：sidecar 名册上的显示名。
    /// 空即不写进 JSON（缺省不序列化，与上游同）。
    pub name: String,
    /// 上游 claim `kind`（`access_token.rs:280`）：参与者种类。正常客户端留空
    /// （等价 `STANDARD`）；`egress`/`ingress`/`agent` 等一律拒签，见
    /// [`assert_participant_kind_allowed`]。
    pub kind: String,
    /// 上游 claim `metadata`（`access_token.rs:298`）：不透明字符串，sidecar
    /// 只透传给名册，不参与判定。
    pub metadata: String,
    /// 上游 claim `attributes`（`access_token.rs:300`，`HashMap<String,String>`）：
    /// 键值属性，进 sidecar 名册也进我们的审计快照。
    pub attributes: std::collections::HashMap<String, String>,
    /// 媒体密钥指纹（`MediaKeyRing::fingerprint`），sidecar 只拿摘要校验，
    /// 拿不到密钥本身。落到 claim `sha256`（上游用它做报文完整性校验）。
    pub key_fingerprint: Option<String>,
    /// 自定义寿命；`None` 用 [`DEFAULT_ACCESS_TTL_MS`]。
    pub ttl_ms: Option<u64>,
    /// 服务端静音（合同 §3.7）：为真时上行能力被降级为无——客户端继续发包
    /// 也不会被 sidecar 转发。只能**降**不能**升**（见
    /// [`crate::token::LiveKitIssuer::verify_for`]）。
    pub muted: bool,
}

impl AccessRequest {
    /// 便捷构造：通话房间入房。
    pub fn call(
        room: impl Into<String>,
        identity: impl Into<String>,
        device: impl Into<String>,
        call: impl Into<String>,
        generation: u64,
        engine: impl Into<String>,
    ) -> Self {
        Self {
            room: room.into(),
            identity: identity.into(),
            device: device.into(),
            call: call.into(),
            scope: MediaScope::Call,
            generation,
            engine: engine.into(),
            name: String::new(),
            kind: String::new(),
            metadata: String::new(),
            attributes: std::collections::HashMap::new(),
            key_fingerprint: None,
            ttl_ms: None,
            muted: false,
        }
    }
}

/// 签发结果：令牌 + 房间/身份/到期（毫秒），给信令面直接回给客户端。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuedAccess {
    pub token: String,
    pub room: String,
    pub identity: String,
    pub device: String,
    pub expires_at_ms: u64,
}

/// scope → grant 的唯一映射表。新增 scope 时必须在这里补一行，
/// 不允许在调用点手搓 grant。
///
/// 三个能力位都写成显式的 `Some(..)`：上游缺省含义是"允许"（见
/// [`VideoGrant`]），而我们**故意**不留缺省——我们的令牌必须自证权限面，
/// 不能靠读侧的默认来补。
///
/// `canPublishData` 一律显式关掉：通话/直播的信令只走 wxlike 自己的 QUIC 面，
/// 给客户端留 LiveKit 数据通道等于再开一条没审计的旁路。这比上游缺省
/// （跟随 `canPublish`）更严，是 ADR-25 下刻意的收紧。
pub fn grant_for(scope: MediaScope) -> VideoGrant {
    let mut grant = VideoGrant {
        room_join: true,
        can_subscribe: Some(true),
        can_publish_data: Some(false),
        ..Default::default()
    };
    match scope {
        // 通话：双向，语音+视频轨由房间状态裁决。
        MediaScope::Call => grant.can_publish = Some(true),
        // 推流：只有主播。
        MediaScope::LivePublish => {
            grant.can_publish = Some(true);
            grant.can_subscribe = Some(false);
        }
        // 观众：只下行，麦克风与数据通道永远关。
        MediaScope::LiveWatch => grant.can_publish = Some(false),
        // 连麦：主播审批后才签发，可上行。
        MediaScope::LiveCohost => grant.can_publish = Some(true),
    }
    grant
}
