//! 绑定层的数据形状（Dart 侧直接渲染的东西）。
//!
//! 每个结构体都是**Rust 已经算完**的结果：`mine` 已经比过发送者是不是我、
//! `unread` 直接来自服务端信箱、`pending` 是本会话队列里还没发出去条数。
//! Dart 拿不到"需要再判断一次"的原始字段。
//!
//! 数字一律用 `i64`（含时间戳与 seq）：UniFFI 的 `u64` 在 Dart 侧会变成
//! `BigInt`，把 JS 风格的数值问题带进 UI；`i64` 对应 Dart 的 `int`。

/// 一次会话凭据。token 本身不出现在这里——移动端不需要看它，
/// 存它的是 Rust（`crates/ffi/src/cache.rs`），发请求时由 Rust 带上。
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
/// 二是绑定层的现实——`uniffi-bindgen-dart` 生成"顶层返回数组"的方法时会留下
/// 一个 `UnsupportedError` 占位（RustCallStatus out-arg 那条路径还没实现），
/// 记录返回则正常。数组装进记录里就没这个问题。
#[derive(uniffi::Record, Clone, Debug)]
pub struct ConversationList {
    pub conversations: Vec<ConversationRow>,
    pub from_cache: bool,
}

/// 一条可渲染的消息。
#[derive(uniffi::Record, Clone, Debug)]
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
    pub sent_at_ms: i64,
    /// 作者撤回过（本地库里的占位行）。
    pub withdrawn: bool,
    /// 发送者是不是当前登录用户。判断在 Rust：三端不能各比一次。
    pub mine: bool,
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

/// `flush_outbox()` 一轮的结果（对应 `wxlike_core::outbox::FlushReport`）。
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
/// 供 Dart 侧在字段对齐期读取尚未固化的键（如分片 URL、过期时间），
/// 但 Dart 不得据此伪造任何 id。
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
/// `media_id` 为空表示服务端完成回包未带对象 id（Dart 侧必须拒绝发送，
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
/// （`uploading`/`completed`/`canceled`/`expired` 等），Dart 不据此猜进度。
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

// ---------------------------------------------------------------- 短信验证码

/// `identity.login.challenge` / `identity.login.resend` 的挑战视图。
///
/// 字段与 `contracts/domains/identity/contract.json` 的 `challenge` 契约对齐；
/// 服务端尚未挂载路由时这些方法会以真实网络错误失败，**不会**返回假挑战。
/// 时间戳统一毫秒；服务端若只给秒级 `expires_at`，Dart 侧按 0/缺省处理，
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
///   `already_bound=true` 表示此前已绑定，Dart 应直接进入轮询而非报错；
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
/// 则以 409 `QR_ALREADY_CONSUMED` 错误上抛，Dart 不臆造 `consumed` 状态。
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

/// 通讯录一行。服务端 `FriendRow` 只给关系元数据；展示名由 UI 再查
/// `profile(user_id)`，这里不把 `friend_id` 冒充昵称。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiFriend {
    pub friend_id: String,
    pub remark: String,
    pub source: String,
    pub starred: bool,
    pub tags: Vec<String>,
    pub friend_group: String,
    pub created_at: i64,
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

/// 资料投影。`signature` 只在本人资料里出现；他人资料由服务端省略。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiProfile {
    pub user_id: String,
    pub name: String,
    pub avatar: String,
    pub signature: String,
}
