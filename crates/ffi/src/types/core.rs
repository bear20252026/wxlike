//! 绑定层的数据形状（移动端 Kotlin/Swift 壳直接渲染的东西）。
//!
//! 每个结构体都是**Rust 已经算完**的结果：`mine` 已经比过发送者是不是我、
//! `unread` 直接来自服务端信箱、`pending` 是本会话队列里还没发出去条数。
//! Kotlin/Swift 拿不到"需要再判断一次"的原始字段。
//!
//! 数字一律用 `i64`（含时间戳与 seq）：Kotlin `Long` / Swift `Int64` 都精确表示，
//! 避免 `u64` 在绑定层映射成无符号大整数或 `BigInt` 的差异。

/// 一次会话凭据。token 本身不出现在这里——移动端不需要看它；
/// Rust `WxlikeClient` 只在进程内存槽持有 token，持久化由原生壳 OS 安全存储
/// （Android Keystore / iOS Keychain）负责，绝不写入 SQLite，发请求时由 Rust 带上。
#[derive(uniffi::Record, Clone, Debug)]
pub struct SessionInfo {
    pub user_id: String,
    pub server: String,
    pub signed_in: bool,
}

/// 会话列表的一行。`kind` ∈ `direct` / `group`。
#[derive(uniffi::Record, Clone, Debug)]
pub struct ConversationRow {
    pub conv: String,
    pub kind: String,
    pub title: String,
    pub members: i64,
    /// 服务端信箱算出来的未读数；查询失败时为 -1（UI 显示"未读未知"，
    /// 不能显示 0——那是"已读完"的假绿）。
    pub unread: i64,
    /// 本会话队列里待发送/失败的条数。
    pub pending: i64,
}

/// 一页会话列表。
///
/// 包一层记录而不是直接返回数组，有两个原因：一是 `MessagePage` 已经带的
/// `from_cache` 在这里同样需要（列表读的是本地缓存时，界面不能说"这是最新的"）；
/// 二是绑定层的现实——部分第三方绑定后端生成"顶层返回数组"的方法时会留下
/// 一个 `UnsupportedError` 占位（RustCallStatus out-arg 那条路径还没实现），
/// 记录返回则正常。数组装进记录里就没这个问题。
#[derive(uniffi::Record, Clone, Debug)]
pub struct ConversationList {
    pub conversations: Vec<ConversationRow>,
    pub from_cache: bool,
}

/// 一条可渲染的消息。
#[derive(uniffi::Record, Clone, Debug, serde::Serialize)]
pub struct ChatMessage {
    pub conv: String,
    pub seq: i64,
    pub msg_id: String,
    pub sender: String,
    /// 服务端 `kind`：`text` / `image` / `system` / `recall` / 自定义类型。
    pub kind: String,
    /// `kind` 为 `text` / `system` / `recall` 时的正文；其余为空串。
    pub text: String,
    /// `kind` 为 `image` 等带媒体时的 media_id；没有则空串。
    pub media_id: String,
    /// 被引用消息的 msg_id（hex）；非回复消息为空串。服务端历史行 `quote_of`。
    pub quote_of: String,
    pub sent_at_ms: i64,
    /// 作者撤回过（本地库里的占位行）。
    pub withdrawn: bool,
    /// 发送者是不是当前登录用户。判断在 Rust：三端不能各比一次。
    pub mine: bool,
    /// 语音消息时长（毫秒）；非 voice 消息为 0。来自服务端 history/sync 的
    /// `duration_ms`，离线缓存未持久化时为 0（以服务端历史为准）。
    pub duration_ms: i64,
    /// 语音波形：恰好 40 个 0..=100 整数；非 voice 消息为空数组。
    /// 客户端据此画波形条，不得把 voice 当文本渲染。
    pub waveform: Vec<i64>,
}

/// 一页历史。`from_cache` 为真表示这一页来自本地库（当前是离线兜底）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct MessagePage {
    pub messages: Vec<ChatMessage>,
    pub from_cache: bool,
    /// 往前翻的游标；没有更多时为 -1。
    pub next_before_seq: i64,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct UnreadState {
    pub conv: String,
    /// 属主类型：`direct` / `group` / `channel`（`crates/message` 的三类）。
    pub owner: String,
    pub head_seq: i64,
    pub read_seq: i64,
    pub unread: i64,
}

/// 队列里一条消息的状态。
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboxState {
    /// 还没发出去，或在退避重试中
    Pending,
    Sent,
    /// 不再自动重试（服务端明确拒绝，或尝试次数用尽）
    Failed,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct OutboxEntry {
    pub task_id: String,
    pub conv: String,
    pub kind: String,
    pub text: String,
    pub state: OutboxState,
    /// 已经失败过几次
    pub attempts: i64,
    /// 下一次自动重试的毫秒时间戳；`Failed` 时为 0
    pub next_retry_at: i64,
    pub last_error: String,
}

/// `outbox_status()` 的返回：全局计数 + 需要渲染的行。
#[derive(uniffi::Record, Clone, Debug)]
pub struct OutboxSummary {
    pub pending: i64,
    pub failed: i64,
    pub entries: Vec<OutboxEntry>,
}

/// `flush_outbox()` 一轮的结果（对应 `wxlike_client_core::outbox_kernel::FlushReport`）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FlushReport {
    pub sent: i64,
    /// 失败但还会重试
    pub retrying: i64,
    /// 失败且不再重试
    pub failed: i64,
}

/// `send_text()` 的结果。
///
/// 注意它**不一定抛错**：网络发不出去时消息已经进了队列，这才是真相
/// （`state = Pending` + `error` 说明为什么）。会抛的只有两种：
/// 本地库写不进去，或 `Policy` 在入队之前就把这条命令拒了。
#[derive(uniffi::Record, Clone, Debug)]
pub struct SendOutcome {
    pub task_id: String,
    pub state: OutboxState,
    /// 服务端分配的 msg_id；没发出去时为空串。
    pub msg_id: String,
    /// 失败原因；成功时为空串。
    pub error: String,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveState {
    /// 还没有 token
    SignedOut,
    /// 有 token，但连不上服务端
    Offline,
    Online,
}

/// 连接与队列的整体状态，给顶部的"离线/待发送"指示器用。
/// 实时长连接状态（[`crate::WxlikeClient::realtime_status`] 的返回值）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct RealtimeInfo {
    /// 后台实时任务是否在跑（`start_realtime` 之后、`stop_realtime`/重建之前为 true）。
    pub running: bool,
    /// 当前是否已完成 WS 握手并在线。
    pub connected: bool,
    /// 连续重连失败次数（握手成功后清零）。
    pub attempts: i64,
    /// 最近一次失败/拒绝原因；正常在线时为空串。
    pub last_error: String,
}

/// 一次 401 静默续期的结果（字段不含任何令牌，令牌经 `session_token` 等既有访问器读取）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct SessionRefreshResult {
    /// 是否已拿到新凭证并回灌内存槽。
    pub refreshed: bool,
    /// 是否瞬态失败（网络/5xx/轮换响应损坏重试耗尽），凭证保留可稍后重试。
    pub retryable: bool,
    /// 服务端是否明确拒绝（401/`REFRESH_INVALID`），壳侧应清会话降级。
    pub logout_required: bool,
    /// 失败原因（可展示，不含令牌）；成功为空串。
    pub error: String,
}

/// 通话信令会话视图（对齐服务端 `CallSessionView` 与 Android `CallSessionDto`）。
///
/// 字段与服务端 snake_case JSON 一一对应；`kind` 为 `audio`/`video`，
/// `state` 为 `ringing`/`accepted`/`ended`/`declined`/`canceled`/`missed`。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiCallSession {
    /// 通话会话 id（路径段，调用方需原样回传 accept/decline/hangup）。
    pub id: String,
    /// 关联会话 id（单聊 conv）。
    pub conv_id: String,
    /// 主叫 user_id。
    pub caller_id: String,
    /// 被叫 user_id。
    pub callee_id: String,
    /// 通话类型：`audio` / `video`。
    pub kind: String,
    /// 信令状态机当前状态。
    pub state: String,
    /// 创建时间（毫秒时间戳）；缺失为 0。
    pub created_at: i64,
    /// 结束时间（毫秒时间戳）；未结束为 0。
    pub ended_at: i64,
}

/// LiveKit 入房凭证（服务端 `POST /api/call/{conv}/livekit-token` 响应）。
///
/// `token` 是短期 HS256 JWT，只回给已认证客户端用于连接 LiveKit sidecar；
/// 不在本地落盘、不打印到日志。`url` 是部署配置的 `wss://` 地址。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiLiveKitToken {
    pub url: String,
    pub token: String,
    pub room: String,
    pub identity: String,
    pub device: String,
    pub expires_at_ms: i64,
    pub engine: String,
}

/// ICE/TURN 探测结果（对齐 Android `CallIceInfo`）。
///
/// 服务端未配置 TURN 时 `enabled=false` 且带 `reason`（如 `turn_not_configured`）；
/// 移动端只做诚实展示，绝不伪造 turn 地址或媒体通道。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiCallIceInfo {
    /// 是否启用 ICE/TURN。
    pub enabled: bool,
    /// 未启用/降级原因；无则 `None`。
    pub reason: Option<String>,
    /// ICE server URI 列表（`stun:`/`turn:`）。
    pub uris: Vec<String>,
    /// 临时凭证端点（如有）；无则 `None`。
    pub credential_endpoint: Option<String>,
}

/// 收藏读取行（FFI 已按 Android `FavoriteItem` 口径完成字段回退映射）。
///
/// 映射规则（与旧 AndroidHttpFavoritesGateway 一致）：
/// - `title`：`text` 非空否则 `snapshot_label` 否则 `kind` 否则 `"未命名收藏"`；
/// - `source`：`source_conv` 非空否则 `source_kind`；
/// - `date_ms`：`sent_at_ms` 否则 `created_at` 否则 0；
/// - `thumbnail_label`：`kind` 否则 `"收藏"`。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiFavoriteRecord {
    /// 收藏记录 id。
    pub id: String,
    /// 展示标题（已做回退）。
    pub title: String,
    /// 来源会话/类型（已做回退）。
    pub source: String,
    /// 发送者展示名。
    pub sender: String,
    /// 消息时间（毫秒时间戳）；缺失为 0。
    pub date_ms: i64,
    /// 收藏内容类型（text/image/...）。
    pub kind: String,
    /// 媒体 id（图片/语音等）；无则空串。
    pub media_id: String,
    /// 来源会话 id。
    pub source_conv: String,
    /// 来源消息 id。
    pub source_msg_id: String,
    /// 缩略图占位标签（已做回退）。
    pub thumbnail_label: String,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LiveInfo {
    pub state: LiveState,
    pub user_id: String,
    pub server: String,
    pub pending: i64,
    /// 后台补发线程最近一次的错误；空串表示一切正常。
    ///
    /// 为什么要有这个字段：补发线程没有返回值可看，出错时如果什么都不说，
    /// 就是本项目明令禁止的"看着能用、其实什么都没发生"。
    pub pump_error: String,
}

// ---------------------------------------------------------------- 媒体

/// `media.upload.begin`（底层 `media.upload.start`）返回的上传会话。
///
/// `upload_id` 是服务端分配的真实会话 id；`raw_json` 保留服务端原始回包，
/// 供 Kotlin/Swift 壳在字段对齐期读取尚未固化的键（如分片 URL、过期时间），
/// 但壳层不得据此伪造任何 id。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiMediaUploadSession {
    pub upload_id: String,
    pub purpose: String,
    pub name: String,
    pub size: i64,
    pub mime: String,
    /// 服务端建议的分片大小（字节）；未给时为 0。
    pub part_size: i64,
    pub raw_json: String,
}

/// `media.upload.part` 的分片回执（对应服务端 `UploadProgress`）。
///
/// 服务端分片端点是 offset 顺序写入（`PUT /api/v1/uploads/{id}/chunks?offset=N`），
/// 不是 part_no/total；`offset` 是服务端确认后的下一字节偏移（= 入参 offset + 本片长度）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiUploadPartAck {
    pub upload_id: String,
    pub offset: i64,
    pub declared_size: i64,
    pub complete: bool,
    pub raw_json: String,
}

/// `media.upload.complete`（底层 `media.upload.complete`）的结果。
///
/// `media_id` 为空表示服务端完成回包未带对象 id（壳层必须拒绝发送，
/// 不能拿 upload_id 或本地占位冒充 media_id）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiMediaUploadResult {
    pub upload_id: String,
    pub media_id: String,
    pub raw_json: String,
}

/// `media.upload.status`（`GET /api/v1/uploads/{upload_id}`）的会话状态视图。
///
/// 用于跨次上传续传：`complete=true` 且 `object_id` 非空时直接复用该对象，
/// 不重传；否则从 `offset` 继续分片。`status` 原样透传服务端状态串
/// （`uploading`/`completed`/`canceled`/`expired` 等），壳层不据此猜进度。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiMediaUploadStatus {
    pub upload_id: String,
    /// 服务端已确认落盘的字节偏移（下一片从这里开始）。
    pub offset: i64,
    pub declared_size: i64,
    /// 服务端建议分片大小；未给为 0。
    pub chunk_size: i64,
    /// 服务端原始状态串。
    pub status: String,
    /// 服务端判定会话已完成（status=completed 或已带 object_id）。
    pub complete: bool,
    /// 完成后的对象 id（即图片 media_id）；未完成/无对象为空串。
    pub object_id: String,
    pub raw_json: String,
}

/// `media.blob.get` 按 media_id 取回的字节与 MIME。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiMediaBlob {
    pub media_id: String,
    pub mime: String,
    pub size: i64,
    pub bytes: Vec<u8>,
}

/// 分片上传的真实进度（由 `media_upload_status` 的 `offset/declared_size` 映射）。
///
/// `uploaded` = 服务端已确认落盘的字节偏移，`total` = 声明大小；
/// `complete=true` 表示会话已完成（可直接取 object_id 当 media_id）。
/// 不做本地估算，进度条只反映服务端确认过的分片状态。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiUploadProgress {
    pub uploaded: i64,
    pub total: i64,
    pub complete: bool,
}

/// `msg.forward` 成功回执（服务端 `forward_ok`）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiForwardResult {
    pub conv_id: String,
    pub msg_id: String,
}

/// `msg.recall` 成功回执（服务端 `recall_message`）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiRecallResult {
    pub msg_id: String,
}

/// `favorite.message.add` 成功回执。`favorite_id` 是收藏域分配的稳定 id；
/// `raw_json` 保留服务端整条 FavoriteRecord，供壳侧展示快照。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiFavoriteResult {
    pub favorite_id: String,
    pub raw_json: String,
}

/// [`crate::client::WxlikeClient::favorite_message`] 的 UniFFI 入参记录。
///
/// 字段与收藏快照的 HTTP 请求字段一一对应（`sent_at_ms` 为毫秒时间戳，没有则传 0）。
/// 导出签名由 `&self` + 8 个标量收敛为单个 Record，以满足 clippy
/// `too_many_arguments` 阈值；移动端在 Kotlin 层组装本记录，对外的
/// `WxlikeCore.favoriteMessage` 仍保持 8 标量签名不变。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FavoriteMessageArgs {
    pub source_conv: String,
    pub source_msg_id: String,
    pub kind: String,
    pub text: String,
    pub media_id: String,
    pub sender: String,
    pub sent_at_ms: i64,
    pub snapshot_label: String,
}

// ---------------------------------------------------------------- 短信验证码

/// `identity.login.challenge` / `identity.login.resend` 的挑战视图。
///
/// 字段与 `contracts/domains/identity/contract.json` 的 `challenge` 契约对齐；
/// 服务端尚未挂载路由时这些方法会以真实网络错误失败，**不会**返回假挑战。
/// 时间戳统一毫秒；服务端若只给秒级 `expires_at`，壳层按 0/缺省处理，
/// 倒计时以服务端裁定为准。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiSmsChallenge {
    pub challenge_id: String,
    pub masked_phone: String,
    /// `sms` / `unavailable` / `rate_limited`；缺省按 `sms` 透传。
    pub delivery: String,
    pub expires_at_ms: i64,
    pub resend_after_ms: i64,
    pub attempts_left: i64,
}

// ---------------------------------------------------------------- 扫码登录（PKCE 流，docs/plan/identity.md 第 7 节冻结契约）

/// `POST /api/qr/login` 建票响应（公开）。`secret` 仅本次返回，库内只存摘要；
/// `verifier_required=true` 表示客户端须自行生成 PKCE verifier 并在 bind 提交。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiQrTicket {
    pub qr_id: String,
    pub secret: String,
    pub expires_at: i64,
    pub poll_interval_ms: i64,
    pub verifier_required: bool,
    pub bind_endpoint: String,
    pub raw_json: String,
}

/// `POST /api/qr/login/scan` 扫码上报响应（手机批准端）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiQrScanResult {
    pub challenge_id: String,
    pub platform: String,
    pub label: String,
    pub ip_hint: String,
    pub raw_json: String,
}

/// bind / approve / reject 的统一回包。
///
/// - bind 成功回 `{bound:true, already_bound:bool}`：同 secret+verifier 重复 bind 幂等，
///   `already_bound=true` 表示此前已绑定，壳层应直接进入轮询而非报错；
/// - approve/reject 服务端只回 `{ok:true}`，`already_bound` 恒为 false。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiQrDecision {
    pub ok: bool,
    pub already_bound: bool,
    pub raw_json: String,
}

/// `GET /api/qr/login/{id}?verifier=` 轮询状态。
///
/// `state` 原样透传服务端 `pending/scanned/approved/rejected/expired`；
/// 已消费（consumed）在服务端 `PollState::of` 归并为 `expired`，并发重复兑换
/// 则以 409 `QR_ALREADY_CONSUMED` 错误上抛，壳层不臆造 `consumed` 状态。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiQrPoll {
    pub state: String,
    pub raw_json: String,
}

/// `POST /api/qr/login/{id}/exchange` 一次性兑换结果。
///
/// 成功后 Rust 已把 `access_token` 写入与短信 verify 同一条本地凭据存储，
/// `session` 即登录态；`refresh_token` 一并回传（Rust 侧也落本地 meta）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiQrExchangeResult {
    pub session: SessionInfo,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    pub audience: String,
    pub user_id: String,
    pub sid: String,
    pub raw_json: String,
}

// ---------------------------------------------------------------- 好友 / 资料（P0 真实数据）

/// 通讯录一行。
///
/// 移动端真实化（2026-12）：服务端 `GET /api/friends` 已一次性 JOIN 带出
/// `nickname/avatar/signature/gender/region`，客户端一次请求即可渲染通讯录，
/// 不再逐行调 `profile(friend_id)`（消除 N+1）。这些字段对旧服务端缺省为空串，
/// 旧客户端忽略新增字段也不崩。**手机号不在此结构中**——手机号只在本人
/// `FfiProfile.phone` 返回。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiFriend {
    pub friend_id: String,
    pub remark: String,
    pub source: String,
    pub starred: bool,
    pub tags: Vec<String>,
    pub friend_group: String,
    pub created_at: i64,
    /// 对方昵称（服务端 users.name）；旧服务端/账号缺失时为空串。
    pub nickname: String,
    /// 对方头像 media_id 或 URL；为空串表示未设置。
    pub avatar: String,
    /// 对方签名（好友关系作用域内的通讯录展示字段）。
    pub signature: String,
    /// 对方性别展示字段；为空串表示未设置/不可见。
    pub gender: String,
    /// 对方地区展示字段；为空串表示未设置/不可见。
    pub region: String,
}

/// 好友申请一行。`status` 原样透传服务端 `pending/accepted/declined`。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiFriendRequest {
    pub id: String,
    pub from_uid: String,
    pub to_uid: String,
    pub message: String,
    pub status: String,
    pub created_at: i64,
}

/// 加好友目标：三种互斥解析方式，Rust 内部统一解析为 user_id 后再发申请。
///
/// - `UserId`：16 位十六进制 user_id（旧 `to_user_id` 语义）；
/// - `Handle`：WxLike 号（登录名）；
/// - `Phone`：手机号（服务端鉴权 + per-user 限流，防枚举）。
///
/// 解析失败由服务端返回明确错误码（`FRIEND_TARGET_NOT_FOUND` /
/// `FRIEND_TARGET_INVALID` / `FRIEND_LOOKUP_RATE_LIMITED` 等），FFI 透传为
/// `WxlikeError::Unexpected`（detail 含 HTTP 状态码与服务端 code/message）。
#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum FfiFriendTarget {
    UserId(String),
    Handle(String),
    Phone(String),
}

/// 资料投影。
///
/// `signature` 只在本人资料里出现；他人资料由服务端按角色省略。
/// `gender/region` 为展示字段（好友可见、陌生人缺省空串）；`phone` 是敏感
/// 字段，**仅本人 `/api/me` 与本人 profile 返回**，他人 profile 与好友列表
/// 都不投影。旧服务端不返回这些键时统一映射为空串，保证向后兼容。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiProfile {
    pub user_id: String,
    pub name: String,
    pub avatar: String,
    pub signature: String,
    pub gender: String,
    pub region: String,
    /// 仅本人资料有值；他人/旧服务端为空串。
    pub phone: String,
}

// ---------------------------------------------------------------- 资金域（commerce actions）
//
// 所有金额一律是**字符串最小单位（分）**，FFI 不做任何浮点解析：
// 服务端 `POST /api/v1/commerce/actions/{action}` 的金额对象为
// `{"minor":"3000","currency":"CNY"}`；字符串裸值会被服务端按“元”小数解析
// （"3000" → 3000.00 元，差百倍），所以客户端必须走 minor 对象形态。

/// `balance.get` 的钱包余额视图。`*_cents` 均为字符串最小单位。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiWalletBalance {
    pub currency: String,
    /// 账本总额（含冻结）。
    pub total_cents: String,
    /// 可用余额（可发起转账/红包）。
    pub available_cents: String,
    /// 冻结金额（转账创建后待收款人确认）。
    pub locked_cents: String,
}

/// `statement.page` 的一条流水。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiStatementEntry {
    pub entry_id: String,
    pub journal_id: String,
    pub amount_cents: String,
    pub currency: String,
    pub memo: String,
    pub created_at: i64,
}

/// `statement.page` 一页。`next_cursor` 为空串表示没有更多；
/// 服务端回包 cursor 是字符串，请求时 FFI 内部转回 JSON 数字（服务端 as_i64）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiStatementPage {
    pub items: Vec<FfiStatementEntry>,
    pub next_cursor: String,
    pub has_more: bool,
}

/// `transfer.prepare` 返回的转账草稿（无副作用，带一次性确认令牌）。
///
/// `transfer.create` 必须把这份草稿**原样回传**（服务端无草稿存储，
/// 确认令牌 HMAC 绑定 sender/payee/amount/memo/nonce/expires_at），
/// 客户端不得自行改写金额或收款人。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiTransferDraft {
    pub sender_id: String,
    pub payee_id: String,
    pub amount_cents: String,
    pub currency: String,
    pub memo: String,
    pub nonce: String,
    pub expires_at: i64,
    pub confirmation_token: String,
}

/// 转账单视图（prepare/create/accept/reject/get 共用）。
/// `status` 原样透传：`pending` / `accepted` / `rejected` / `expired`。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiTransfer {
    pub transfer_id: String,
    pub sender_id: String,
    pub payee_id: String,
    pub amount_cents: String,
    pub currency: String,
    pub memo: String,
    pub status: String,
    pub expires_at: i64,
}

/// `redpacket.create` 返回的红包单视图。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiRedPacket {
    pub packet_id: String,
    /// 发送方用户 id（服务端 `sender_id` 权威下发）。客户端据此做"我是发送方"
    /// 的 UX 提示（如置灰领取按钮）；**能否领取的权威判定在服务端**
    /// `claim_red_packet`（发送方自领返回 `FORBIDDEN`），客户端提示不能替代服务端拦截。
    pub sender_id: String,
    pub total_cents: String,
    pub currency: String,
    pub count: i64,
    pub status: String,
    pub expires_at: i64,
}

/// `redpacket.claim` 成功回执。**领取金额只取服务端返回**，客户端不预算、不拆分。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiRedPacketClaim {
    pub packet_id: String,
    pub amount_cents: String,
    pub currency: String,
    pub claimed_at: i64,
}

/// 红包领取明细一行（`redpacket.get` 的 claims）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiRedPacketClaimView {
    pub user_id: String,
    pub amount_cents: String,
    pub currency: String,
    pub claimed_at: i64,
}

/// `redpacket.get` 详情：红包单 + 已领取明细。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiRedPacketDetail {
    pub packet: FfiRedPacket,
    pub claims: Vec<FfiRedPacketClaimView>,
}
