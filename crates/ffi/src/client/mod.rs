//! `WxlikeClient`：移动端能调用的全部能力。
//!
//! 这里没有协议细节，只有三件事：**权限判定 → 发请求 → 把结果变成可渲染的行**。
//! 每条命令都从 `wxlike_client::execute::Executor` 走，所以移动端和 CLI/MCP/桌面端
//! 共用同一份 catalog 与同一个 `Policy`（`crates/cmd`）。想加能力就先去 catalog 加一条，
//! 而不是在这里多开一个 URL。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::Duration;

use wxlike_client_core::avalanche::{Avalanche, AvalancheConfig};
use wxlike_client_core::outbox_kernel::{
    new_task_id, prepare_send_payload, Outbox, OutboxTask, PumpPolicy, SendFailure, FLUSH_BATCH,
};

use serde_json::{json, Value};
use wxlike_client::execute::Executor;
use wxlike_client::Http;
use wxlike_cmd::policy::Policy;

use crate::error::{classify, WxlikeError};
use crate::types::{
    ChatMessage, ConversationList, ConversationRow, FavoriteMessageArgs, FfiFavoriteResult,
    FfiForwardResult, FfiFriend, FfiFriendRequest, FfiFriendTarget, FfiMediaBlob,
    FfiMediaUploadResult, FfiMediaUploadSession, FfiMediaUploadStatus, FfiProfile, FfiQrDecision,
    FfiQrExchangeResult, FfiQrPoll, FfiQrScanResult, FfiQrTicket, FfiRecallResult, FfiSmsChallenge,
    FfiUploadPartAck, FfiUploadProgress, FlushReport, LiveInfo, LiveState, MessagePage,
    OutboxEntry, OutboxState, OutboxSummary, SendOutcome, SessionInfo, UnreadState,
};
use crate::Cache;

mod call_signaling;
mod commerce;
mod favorites;
mod groups;
mod internal;
mod mappers;
mod panic_guard;
mod pump;
mod session_refresh;
mod session_secrets;
// 客户端直连混元翻译（第二轮）：薄封装 wxlike-translation，不碰 client/commerce.rs。
// pub(crate) 以便 crate 根 lib.rs 经 `pub use client::translation::*` 再导出给集成测试/Kotlin。
pub(crate) mod translation;

pub use lifecycle::new_wxlike_client_with_secrets;
use mappers::*;
use panic_guard::catch_or;
use pump::*;

// 补发节拍与单轮批量（BUSY_TICK/IDLE_TICK/FLUSH_BATCH）统一定义在
// `wxlike_client_core::outbox_kernel`，与桌面端共用同一套不变量。

/// `Outbox::due` 只有"到点没有"的语义，没有"列出全部待发送"。给它一个足够大的
/// `now` 就等于"全都到点了"——UI 的待发送计数不能漏掉还在退避窗口里的消息。
const DUE_ALL: i64 = i64::MAX / 2;

/// 扫队列的上限：一屏渲染用不了更多，超出的只计入 `pending` 数字。
const QUEUE_SCAN: u32 = 200;

/// token 要原样进 `Authorization` 头，所以空串/纯空白/带 CR/LF 的一律当坏数据拒掉——
/// 否则服务端（或本地库被人动过）返回一行 `x\r\nX-Foo: 1` 就是在给请求头
/// 注入内容；纯空白（`"   "`）也不是可用 Bearer，trim 后为空即拒。
/// CRLF 之外的字符由服务端自己负责。
fn usable_token(token: &str) -> bool {
    !token.trim().is_empty() && !token.contains('\r') && !token.contains('\n')
}

/// 直聊会话 id 的算法在 `crates/client`（它是协议的一部分）。
///
/// 导出来是为了让 Kotlin/Swift 不用照着抄一遍——抄错就是"同一个人两个会话"。
#[uniffi::export]
pub fn direct_conv_id(a: String, b: String) -> String {
    // 自由函数同样是 FFI 导出面：panic 不得穿过边界，降级为空串（不伪造会话 id）。
    catch_or(|| wxlike_client::direct_conv_id(&a, &b), String::new())
}

#[derive(uniffi::Object)]
pub struct WxlikeClient {
    pub(super) base: String,
    pub(super) token: Mutex<Option<String>>,
    /// 登录首跳 refresh_token 的**纯内存**副本（issue #514 P0-2：绝不写 SQLite）。
    /// 壳侧登录成功后经 `session_refresh_token` 取走，加密落 AndroidKeyStore；
    /// 运行期轮换由壳侧 SessionRefreshCoordinator 持有，不回写本字段。
    pub(super) refresh_token: Mutex<Option<String>>,
    /// 登录首跳 access 过期时间（毫秒时间戳，纯内存；P0-2 不落盘）。
    pub(super) expires_at_ms: Mutex<Option<i64>>,
    pub(super) my_id: Mutex<String>,
    /// `connect()` 成功后为 true；网络错误时由 Rust 置回 false。
    pub(super) online: AtomicBool,
    /// 补发线程的停机标志。
    pub(super) stop: Arc<AtomicBool>,
    /// 停机时通过这个把线程从 `recv_timeout` 里叫醒。
    pub(super) wake: Mutex<Sender<()>>,
    pub(super) pump_error: Mutex<String>,
    /// 发送路径的会话屏障：发送/补发持读锁（可并发），登出清队列持写锁。
    ///
    /// 旧实现用一把 `Mutex<()>` 把整轮 HTTP 发送串行化：一条慢网络请求会挡住
    /// 所有会话的发送与补发。现在会话级只保留读/写屏障防止"发送跨登出清空"，
    /// 同一任务内的互斥下沉到 [`Self::send_flight`] 的按任务闸。
    pub(super) send_sessions: RwLock<()>,
    /// 按 outbox `task_id` 惰性建立的发送闸（Weak 表，最后一个使用者退出即回收）。
    ///
    /// 补发线程与"用户点发送/点重试"可能同时命中同一条 pending 任务；只对
    /// **同一个 task_id** 互斥，不再阻塞其它会话。补发侧用 `try_lock` 跳过
    /// 正在飞的同任务，避免拿着过期 `due()` 快照重复发送。
    pub(super) send_flights: Mutex<HashMap<String, Weak<Mutex<()>>>>,
    pub(super) policy: Policy,
    pub(super) outbox: Outbox,
    /// 补发防雪崩漏斗（与桌面端共用 `client-core::avalanche` 口径）。
    pub(super) avalanche: Avalanche,
    pub(super) cache: Arc<Cache>,
    /// 实时事件回调（[`EventSink`] + 每 sink 专用分发线程）。
    pub(super) sinks: Arc<crate::events::Sinks>,
    /// 实时长连接会话（`start_realtime` 之后存在；Drop/`stop_realtime` 停止）。
    pub(super) realtime: Mutex<Option<realtime::RealtimeSession>>,
    /// 401 续期薄适配：内核状态机 `wxlike_client_core::refresh_kernel::SessionKernel`
    /// （单飞/leader 所有权/会话代数）+ FFI 侧 gate/Condvar；会话代数经
    /// [`WxlikeClient::session_epoch`] 读取，不再在客户端结构上单独持有 AtomicU64。
    pub(crate) refresh: session_refresh::RefreshFlight,
    /// 原生壳注入的 OS 密钥端口（Android Keystore / iOS Keychain）。注入后由
    /// [`WxlikeClient::restore_session`] 与登录/续期/登出状态机自动读写，壳不再
    /// 手工拼 token 三元组落盘。
    pub(super) session_secrets: Option<Arc<dyn wxlike_client_core::ports::Secrets>>,
    /// 最近一次 OS 密钥读写失败原因（成功后清空）；不包含密钥明文。
    pub(super) session_persistence_error: Mutex<Option<String>>,
}

impl WxlikeClient {
    /// 会话级发送读屏障：发送与登出互斥，但多条发送可以并发。
    pub(super) fn begin_send(&self) -> std::sync::RwLockReadGuard<'_, ()> {
        self.send_sessions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// 取某条 outbox 任务专属的发送闸（Weak 表自动回收已无使用者的条目）。
    pub(super) fn send_flight(&self, task_id: &str) -> Arc<Mutex<()>> {
        let mut table = self
            .send_flights
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = table.get(task_id).and_then(Weak::upgrade) {
            return existing;
        }
        table.retain(|_, weak| weak.strong_count() > 0);
        let gate = Arc::new(Mutex::new(()));
        table.insert(task_id.to_string(), Arc::downgrade(&gate));
        gate
    }
}

impl Drop for WxlikeClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(mut session) = self
            .realtime
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            session.stop();
        }
        self.sinks.wake_all();
        let _ = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
    }
}

/// 绑定面。方法名就是 Kotlin/Swift 侧看到的名字。
// 按职责拆分到 client/<domain>.rs；导出面与方法签名保持不变
// （UniFFI 仍由各子模块的 `#[uniffi::export] impl WxlikeClient` 导出）。
mod conversations;
mod friends;
mod identity;
mod lifecycle;
mod media;
mod messages;
mod outbox;
mod profile;
mod realtime;

/// QR 路径前缀与公开端点（契约 7.7）。
const QR_LOGIN_PREFIX: &str = "/api/qr/login";
const QR_LOGIN_CREATE_PATH: &str = "/api/qr/login";
const QR_LOGIN_SCAN_PATH: &str = "/api/qr/login/scan";

/// qr_id：服务端 identity_qr.id 为 hex，这里放宽到 1–128 位 URL 安全字符。
fn valid_qr_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// PKCE verifier：RFC 7636 字符集 `[A-Za-z0-9-._~]`，长度 43–128。
fn valid_pkce_verifier(v: &str) -> bool {
    (43..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// 设备标识：8–64 位 `[A-Za-z0-9-_]`（与服务端 identity_device 规则一致）。
fn valid_device_id(d: &str) -> bool {
    (8..=64).contains(&d.len())
        && d.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 平台封闭集合（服务端 bind_with 的 PLATFORMS）。
fn valid_qr_platform(p: &str) -> bool {
    matches!(p, "ios" | "android" | "desktop" | "web")
}

/// identity 暂定 REST 路径（服务端路由由另一代理挂载，对齐见 README）。
const IDENTITY_CHALLENGE_PATH: &str = "/api/v1/identity/login/challenge";
const IDENTITY_VERIFY_PATH: &str = "/api/v1/identity/login/verify";
const IDENTITY_RESEND_PATH: &str = "/api/v1/identity/login/resend";

/// 兼容两种回包：契约信封 `{ok, data, error}` 或直接返回 data 对象。
/// `ok == false` 时把服务端 `error.code/message` 透传为 `Unexpected`。
fn identity_data(reply: &Value) -> Result<Value, WxlikeError> {
    if reply.get("ok").and_then(Value::as_bool) == Some(false) {
        let code = reply["error"]["code"].as_str().unwrap_or("IDENTITY_ERROR");
        let message = reply["error"]["message"]
            .as_str()
            .unwrap_or("identity 请求失败");
        return Err(WxlikeError::unexpected(format!("{code}: {message}")));
    }
    Ok(reply
        .get("data")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| reply.clone()))
}

/// 把 challenge/verify 回包映射成 `FfiSmsChallenge`；缺 `challenge_id` 直接报错，
/// 绝不返回空 id 或假验证码。时间戳字段做 `_ms` 优先、裸字段兜底。
fn map_sms_challenge(data: &Value, fallback_id: &str) -> Result<FfiSmsChallenge, WxlikeError> {
    let challenge_id = data["challenge_id"]
        .as_str()
        .or_else(|| data["id"].as_str())
        .unwrap_or(fallback_id)
        .to_string();
    if challenge_id.is_empty() {
        return Err(WxlikeError::unexpected(
            "identity challenge 响应缺少 challenge_id；不伪造挑战",
        ));
    }
    let masked_phone = data["masked_phone"]
        .as_str()
        .or_else(|| data["phone_masked"].as_str())
        .unwrap_or_default()
        .to_string();
    let delivery = data["delivery"].as_str().unwrap_or("sms").to_string();
    let expires_at_ms = data["expires_at_ms"]
        .as_i64()
        .or_else(|| data["expires_at"].as_i64())
        .unwrap_or(0);
    let resend_after_ms = data["resend_after_ms"]
        .as_i64()
        .or_else(|| data["resend_in_ms"].as_i64())
        .or_else(|| data["retry_after_ms"].as_i64())
        .unwrap_or(0);
    let attempts_left = data["attempts_left"].as_i64().unwrap_or(3);
    Ok(FfiSmsChallenge {
        challenge_id,
        masked_phone,
        delivery,
        expires_at_ms,
        resend_after_ms,
        attempts_left,
    })
}

/// 把移动端/调用方的媒体用途词归一到服务端 `Purpose` 枚举的合法字符串。
///
/// 服务端（`crates/features/media/src/model.rs` 的 `Purpose::parse`）只接受：
/// `attachment / avatar / sticker / voice / video / file / backup / derived`。
/// 聊天图片在服务端用途上归为 `attachment`（`category_for` 再按 `image/` MIME 前缀分 image 类）。
/// 未知值不臆造：原样返回，让服务端 400 明确拒绝，避免客户端静默改写语义。
fn normalize_media_purpose(raw: &str) -> String {
    let p = raw.trim().to_ascii_lowercase();
    match p.as_str() {
        // 移动端常见别名 → 服务端合法值
        "image" | "img" | "photo" | "picture" | "chat-image" | "chat_image" => {
            "attachment".to_string()
        }
        "audio" | "voice-message" | "voice_message" => "voice".to_string(),
        "video-message" | "video_message" => "video".to_string(),
        // 已是合法枚举值：原样返回
        "attachment" | "avatar" | "sticker" | "voice" | "video" | "file" | "backup" | "derived" => {
            p
        }
        // 未知：不伪造，交给服务端校验并返回明确错误
        other => other.to_string(),
    }
}

fn friend_from_json(row: &Value) -> FfiFriend {
    FfiFriend {
        friend_id: row["friend_id"].as_str().unwrap_or_default().to_string(),
        remark: row["remark"].as_str().unwrap_or_default().to_string(),
        source: row["source"].as_str().unwrap_or_default().to_string(),
        starred: row["starred"].as_bool().unwrap_or(false),
        tags: row["tags"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        friend_group: row["friend_group"].as_str().unwrap_or_default().to_string(),
        created_at: row["created_at"].as_i64().unwrap_or_default(),
        // 服务端好友列表一次性 JOIN 带出的展示字段；旧服务端缺键时为空串，
        // 不报错、不伪造。手机号刻意不在此映射（服务端不返回）。
        nickname: row["nickname"].as_str().unwrap_or_default().to_string(),
        avatar: row["avatar"].as_str().unwrap_or_default().to_string(),
        signature: row["signature"].as_str().unwrap_or_default().to_string(),
        gender: row["gender"].as_str().unwrap_or_default().to_string(),
        region: row["region"].as_str().unwrap_or_default().to_string(),
    }
}

fn request_from_json(row: &Value) -> FfiFriendRequest {
    FfiFriendRequest {
        id: row["id"].as_str().unwrap_or_default().to_string(),
        from_uid: row["from_uid"].as_str().unwrap_or_default().to_string(),
        to_uid: row["to_uid"].as_str().unwrap_or_default().to_string(),
        message: row["message"].as_str().unwrap_or_default().to_string(),
        status: row["status"].as_str().unwrap_or_default().to_string(),
        created_at: row["created_at"].as_i64().unwrap_or_default(),
    }
}

fn profile_from_json(row: &Value) -> FfiProfile {
    FfiProfile {
        user_id: row["user_id"].as_str().unwrap_or_default().to_string(),
        name: row["name"].as_str().unwrap_or_default().to_string(),
        avatar: row["avatar"].as_str().unwrap_or_default().to_string(),
        signature: row["signature"].as_str().unwrap_or_default().to_string(),
        // 旧服务端不返回这三个键时统一为空串：旧客户端/旧服务端组合不崩。
        gender: row["gender"].as_str().unwrap_or_default().to_string(),
        region: row["region"].as_str().unwrap_or_default().to_string(),
        // phone 仅本人 /api/me 与本人 profile 会有值；他人 profile 与好友列表
        // 服务端不投影，这里自然落到空串。
        phone: row["phone"].as_str().unwrap_or_default().to_string(),
    }
}

#[cfg(test)]
mod send_gate_tests {
    use super::*;

    fn client() -> Arc<WxlikeClient> {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "wxlike-ffi-send-gate-{}-{}.db",
            std::process::id(),
            wxlike_core::types::now_ms()
        ));
        WxlikeClient::new(
            "http://127.0.0.1:9".to_string(),
            path.to_string_lossy().to_string(),
        )
        .expect("client")
    }

    #[test]
    fn distinct_tasks_do_not_share_a_send_gate() {
        let c = client();
        let a = c.send_flight("task-a");
        let b = c.send_flight("task-b");
        assert!(!Arc::ptr_eq(&a, &b), "不同任务不得共用粗粒度发送锁");
    }

    #[test]
    fn same_task_reuses_gate_while_in_flight_and_recycles_after_release() {
        let c = client();
        let first = c.send_flight("task-same");
        let second = c.send_flight("task-same");
        assert!(Arc::ptr_eq(&first, &second), "同 task_id 必须命中同一把闸");
        let held = second.clone();
        drop(first);
        drop(second);
        assert!(Arc::ptr_eq(&held, &c.send_flight("task-same")));
        drop(held);
        let fresh = c.send_flight("task-same");
        assert_eq!(Arc::strong_count(&fresh), 1, "无人持有后旧闸应被回收");
    }
}
