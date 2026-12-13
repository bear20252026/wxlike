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
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use serde_json::{json, Value};
use wxlike_client::execute::Executor;
use wxlike_client::Http;
use wxlike_cmd::policy::Policy;
use wxlike_core::outbox::{Outbox, OutboxTask, SendFailure};

use crate::cache::Cache;
use crate::error::{classify, WxlikeError};
use crate::types::{
    ChatMessage, ConversationList, ConversationRow, FfiFavoriteResult, FfiForwardResult,
    FfiFriend, FfiFriendRequest, FfiFriendTarget, FfiMediaBlob, FfiMediaUploadResult,
    FfiMediaUploadSession, FfiMediaUploadStatus, FfiProfile, FfiQrDecision, FfiQrExchangeResult,
    FfiQrPoll, FfiQrScanResult, FfiQrTicket, FfiRecallResult, FfiSmsChallenge, FfiUploadPartAck,
    FfiUploadProgress, FlushReport, LiveInfo, LiveState, MessagePage, OutboxEntry, OutboxState,
    OutboxSummary, SendOutcome, SessionInfo, UnreadState,
};

mod commerce;
mod internal;
mod mappers;
mod pump;
// 客户端直连混元翻译（第二轮）：薄封装 wxlike-translation，不碰 client/commerce.rs。
// pub(crate) 以便 crate 根 lib.rs 经 `pub use client::translation::*` 再导出给集成测试/Kotlin。
pub(crate) mod translation;

use mappers::*;
use pump::*;

/// 队列里有活干时的补发间隔（与桌面端 `start_outbox_pump` 同口径）。
const BUSY_TICK: Duration = Duration::from_millis(1_000);

/// 没事做时的轮询间隔。移动端不能像桌面端一样 1 秒一跳——待机耗电是真机上
/// 最先被用户发现的毛病（参照 `refs/mars` 的长短连与自适应心跳）。
const IDLE_TICK: Duration = Duration::from_secs(30);

/// 一轮最多发几条。
const FLUSH_BATCH: u32 = 20;

/// `Outbox::due` 只有"到点没有"的语义，没有"列出全部待发送"。给它一个足够大的
/// `now` 就等于"全都到点了"——UI 的待发送计数不能漏掉还在退避窗口里的消息。
const DUE_ALL: i64 = i64::MAX / 2;

/// 扫队列的上限：一屏渲染用不了更多，超出的只计入 `pending` 数字。
const QUEUE_SCAN: u32 = 200;

/// token 要原样进 `Authorization` 头，所以带 CR/LF 的一律当坏数据拒掉——
/// 否则服务端（或本地库被人动过）返回一行 `x\r\nX-Foo: 1` 就是在给请求头
/// 注入内容。CRLF 之外的字符由服务端自己负责。
fn usable_token(token: &str) -> bool {
    !token.is_empty() && !token.contains('\r') && !token.contains('\n')
}

/// 直聊会话 id 的算法在 `crates/client`（它是协议的一部分）。
///
/// 导出来是为了让 Dart 不用照着抄一遍——抄错就是"同一个人两个会话"。
#[uniffi::export]
pub fn direct_conv_id(a: String, b: String) -> String {
    wxlike_client::direct_conv_id(&a, &b)
}

#[derive(uniffi::Object)]
pub struct WxlikeClient {
    pub(super) base: String,
    pub(super) token: Mutex<Option<String>>,
    pub(super) my_id: Mutex<String>,
    /// `connect()` 成功后为 true；网络错误时由 Rust 置回 false。
    pub(super) online: AtomicBool,
    /// 补发线程的停机标志。
    pub(super) stop: Arc<AtomicBool>,
    /// 停机时通过这个把线程从 `recv_timeout` 里叫醒。
    pub(super) wake: Mutex<Sender<()>>,
    pub(super) pump_error: Mutex<String>,
    /// 同一时刻只允许一条发送路径在飞。
    ///
    /// 补发线程与"用户点发送/点重试"会同时看到同一条 pending 任务：不加锁时
    /// 两边各发一次（同一个幂等键，服务端会去重，但请求翻倍，测试里就是
    /// `bodies.len()` 变成 3）。这是真并发 bug，不是测试抖动。
    pub(super) send_lock: Mutex<()>,
    pub(super) policy: Policy,
    pub(super) outbox: Outbox,
    pub(super) cache: Cache,
}

impl Drop for WxlikeClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
    }
}

/// 绑定面。方法名就是 Dart/Kotlin 侧看到的名字（Dart 侧转成 camelCase）。
#[uniffi::export]
impl WxlikeClient {
    /// 建一个客户端：`base` 是服务端 HTTP 地址，`db_path` 是应用私有目录里的一个文件。
    ///
    /// 构造器是**可失败**的：库打不开必须让调用方看见。（用 constructor 而不是
    /// 顶层工厂函数，还有一层现实原因：`uniffi-bindgen-dart` 0.2.0 生成的
    /// "返回对象的顶层函数"少了 handle→对象的提升，Dart 侧编不过。）
    #[uniffi::constructor]
    pub fn new(base: String, db_path: String) -> Result<Arc<Self>, WxlikeError> {
        let path = PathBuf::from(&db_path);
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| {
                    WxlikeError::unexpected(format!("create {}: {e}", dir.display()))
                })?;
            }
        }
        let outbox = Outbox::open(Some(db_path.as_str()))
            .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
        let cache = Cache::open(&path)?;
        let cached_token = cache.meta("token")?;
        let token = match cached_token.as_deref() {
            Some(token) if usable_token(token) => cached_token,
            // 存量的坏 token（空、或带 CR/LF）留在库里只会每次启动都撞同一条拒绝
            // 路径，直接删掉：带着它发请求是风险，留着它是噪声。
            Some(_) => {
                cache.set_meta("token", "")?;
                None
            }
            None => None,
        };
        let my_id = cache.meta("user_id")?.unwrap_or_default();

        let (wake_tx, wake_rx) = std::sync::mpsc::channel();
        let client = Arc::new(WxlikeClient {
            base,
            token: Mutex::new(token),
            my_id: Mutex::new(my_id),
            online: AtomicBool::new(false),
            stop: Arc::new(AtomicBool::new(false)),
            wake: Mutex::new(wake_tx),
            send_lock: Mutex::new(()),
            pump_error: Mutex::new(String::new()),
            // 移动端是"用户自己的客户端"：会话边界由服务端的鉴权与成员判定给，
            // 本地这层只关掉破坏性命令（撤回/踢人留给桌面端与后台）。
            policy: Policy::new(["*"], true, false),
            outbox,
            cache,
        });
        spawn_pump(Arc::downgrade(&client), client.stop.clone(), wake_rx);
        Ok(client)
    }

    // ---------------------------------------------------------------- 凭据

    /// 注册新账号并直接带着 token。
    pub fn register(&self, name: String, password: String) -> Result<SessionInfo, WxlikeError> {
        self.credentials(&name, &password, false)
    }

    /// 登录。token 落本地库，下次 `create_client` 直接恢复。
    pub fn login(&self, name: String, password: String) -> Result<SessionInfo, WxlikeError> {
        self.credentials(&name, &password, true)
    }

    /// 当前凭据状态（不联网）。启动时用 `signed_in` 决定进登录屏还是会话列表。
    pub fn session(&self) -> SessionInfo {
        SessionInfo {
            user_id: self.my_id(),
            server: self.base.clone(),
            signed_in: self.token().is_some(),
        }
    }

    /// 退出登录：清凭据，**也清本地消息与队列**。
    pub fn logout(&self) -> Result<(), WxlikeError> {
        self.set_online(false);
        self.cache.wipe()?;
        // 队列里没发出去的消息属于上一个人，不能留给下一个登录者
        let stuck: Vec<String> = self
            .scan_pending()?
            .into_iter()
            .map(|t| t.task_id)
            .chain(self.failed_tasks()?.into_iter().map(|t| t.task_id))
            .collect();
        for task_id in stuck {
            self.outbox
                .remove(&task_id)
                .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
        }
        self.outbox
            .purge_sent(i64::MAX)
            .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
        self.set_token(None);
        self.set_my_id("")?;
        Ok(())
    }

    // ---------------------------------------------------------------- 好友 / 资料

    /// 和某个 user_id 的直聊会话 id。协议算法在 `wxlike_client`，移动端不要自己拼。
    pub fn direct_conv_id(&self, other_user_id: String) -> String {
        wxlike_client::direct_conv_id(&self.my_id(), &other_user_id)
    }

    /// 真实通讯录。服务端一次请求即带出 nickname/avatar/signature/gender/region
    /// （JOIN users，消除逐行 profile 的 N+1）；旧服务端缺这些字段时为空串。
    pub fn friends(&self) -> Result<Vec<FfiFriend>, WxlikeError> {
        let rows = self
            .executor()
            .run("friend.list", &json!({}))
            .map_err(|err| classify(&err))?;
        Ok(rows
            .as_array()
            .map(|items| items.iter().map(friend_from_json).collect())
            .unwrap_or_default())
    }

    /// 待处理的好友申请（收件箱）。服务端按当前 token 的 user_id 取数。
    pub fn friend_requests_incoming(&self) -> Result<Vec<FfiFriendRequest>, WxlikeError> {
        let rows = self
            .executor()
            .run("friend.requests.incoming", &json!({}))
            .map_err(|err| classify(&err))?;
        Ok(rows
            .as_array()
            .map(|items| items.iter().map(request_from_json).collect())
            .unwrap_or_default())
    }

    /// 我发出的申请（服务端保留 accepted/declined，便于看到结果）。
    pub fn friend_requests_outgoing(&self) -> Result<Vec<FfiFriendRequest>, WxlikeError> {
        let rows = self
            .executor()
            .run("friend.requests.outgoing", &json!({}))
            .map_err(|err| classify(&err))?;
        Ok(rows
            .as_array()
            .map(|items| items.iter().map(request_from_json).collect())
            .unwrap_or_default())
    }

    /// 发起好友申请。`target` 支持三种互斥目标，Rust 按变体构造请求体，
    /// 服务端内部解析为 user_id：
    ///
    /// * [`FfiFriendTarget::UserId`]：16 位十六进制 user_id（旧语义）；
    /// * [`FfiFriendTarget::Handle`]：WxLike 号（登录名）；
    /// * [`FfiFriendTarget::Phone`]：手机号（服务端鉴权 + per-user 限流防枚举）。
    ///
    /// 解析失败时服务端返回明确错误码，FFI 透传为 `WxlikeError::Unexpected`
    /// （detail 含状态码与 code）：`FRIEND_TARGET_REQUIRED` /
    /// `FRIEND_TARGET_INVALID` / `FRIEND_TARGET_NOT_FOUND` /
    /// `FRIEND_LOOKUP_RATE_LIMITED`。不会静默成功或返回空对象。
    pub fn friend_request_create(
        &self,
        target: FfiFriendTarget,
        message: String,
    ) -> Result<FfiFriendRequest, WxlikeError> {
        let mut body = serde_json::Map::new();
        let (key, value) = match target {
            FfiFriendTarget::UserId(value) => ("to_user_id", value),
            FfiFriendTarget::Handle(value) => ("to_handle", value),
            FfiFriendTarget::Phone(value) => ("to_phone", value),
        };
        body.insert(key.to_string(), Value::String(value));
        if !message.is_empty() {
            body.insert("message".to_string(), Value::String(message));
        }
        let row = self
            .executor()
            .run("friend.request.create", &Value::Object(body))
            .map_err(|err| classify(&err))?;
        Ok(request_from_json(&row))
    }

    /// 接受好友申请。只有申请接收方能成功；失败原样上抛，不伪造“已添加”。
    pub fn friend_request_accept(&self, req_id: String) -> Result<(), WxlikeError> {
        self.executor()
            .run("friend.request.accept", &json!({ "req_id": req_id }))
            .map(|_| ())
            .map_err(|err| classify(&err))
    }

    /// 拒绝好友申请。失败原样上抛，列表不本地删除。
    pub fn friend_request_decline(&self, req_id: String) -> Result<(), WxlikeError> {
        self.executor()
            .run("friend.request.decline", &json!({ "req_id": req_id }))
            .map(|_| ())
            .map_err(|err| classify(&err))
    }

    /// 查资料。`/api/profile/{id}` 是平台 S-01 的唯一可见性入口；
    /// 未登录会 401，陌生用户只返回 user_id/name/avatar，签名不回。
    pub fn profile(&self, user_id: String) -> Result<FfiProfile, WxlikeError> {
        let reply = self
            .http()
            .expect_json("GET", &format!("/api/profile/{user_id}"), None)
            .map_err(|err| classify(&err))?;
        Ok(profile_from_json(&reply))
    }

    /// 我的资料（`GET /api/me`，含签名）。
    pub fn me(&self) -> Result<FfiProfile, WxlikeError> {
        let reply = self
            .executor()
            .run("me.info", &json!({}))
            .map_err(|err| classify(&err))?;
        Ok(profile_from_json(&reply))
    }

    /// 更新自己的资料。支持 name/avatar/signature/gender/region/phone；
    /// 全部字段都没给会被服务端 422 拒绝，这里也不制造“空更新成功”。
    ///
    /// 语义：`None` = 本次不修改该字段；`Some("")` = 清空该字段（phone 清空
    /// 同样合法）。phone 非空时服务端做归一化与格式校验，非法格式返回 **422**
    /// （`PUT /api/profile` 的 `BadInput` 默认映射；注意与加好友目标解析的
    /// 400 `FRIEND_TARGET_INVALID` 区分）。
    pub fn update_profile(
        &self,
        name: Option<String>,
        avatar: Option<String>,
        signature: Option<String>,
        gender: Option<String>,
        region: Option<String>,
        phone: Option<String>,
    ) -> Result<FfiProfile, WxlikeError> {
        let mut body = serde_json::Map::new();
        if let Some(value) = name {
            body.insert("name".into(), Value::String(value));
        }
        if let Some(value) = avatar {
            body.insert("avatar".into(), Value::String(value));
        }
        if let Some(value) = signature {
            body.insert("signature".into(), Value::String(value));
        }
        if let Some(value) = gender {
            body.insert("gender".into(), Value::String(value));
        }
        if let Some(value) = region {
            body.insert("region".into(), Value::String(value));
        }
        if let Some(value) = phone {
            body.insert("phone".into(), Value::String(value));
        }
        if body.is_empty() {
            return Err(WxlikeError::invalid("profile.update 至少需要一个字段"));
        }
        let reply = self
            .http()
            .expect_json("PUT", "/api/profile", Some(&Value::Object(body)))
            .map_err(|err| classify(&err))?;
        Ok(profile_from_json(&reply))
    }

    /// 把本人已上传完成的图片媒体设为头像（`POST /api/profile/avatar`）。
    ///
    /// `media_id` 来自媒体上传完成回执（`media_upload_complete` 的 `media_id`）。
    /// 服务端校验：媒体存在、属主是本人、content-type 为图片类型（`image/` 前缀）；失败分别
    /// 返回 `MEDIA_NOT_FOUND` / `MEDIA_NOT_OWNER` / `MEDIA_TYPE_NOT_ALLOWED`，
    /// FFI 透传为 `WxlikeError::Unexpected`，不会伪造成功。成功返回更新后的资料。
    pub fn set_avatar(&self, media_id: String) -> Result<FfiProfile, WxlikeError> {
        let reply = self
            .http()
            .expect_json(
                "POST",
                "/api/profile/avatar",
                Some(&json!({ "media_id": media_id })),
            )
            .map_err(|err| classify(&err))?;
        Ok(profile_from_json(&reply))
    }

    // ---------------------------------------------------------------- 连接

    /// 验证 token、确认"我是谁"、开始补发离线期间攒下的消息。
    ///
    /// 移动端的实时到达由推送（B4）+ 主动拉 `history`/`unread` 承担，不走 QUIC：
    /// `crates/net` 把 hub、axum 和客户端塞在同一个 crate 里，链接它等于把
    /// 一个 web server 装进手机的 .so。
    ///
    /// 连不上时返回 `Err(Network)` **并且**把状态置为离线：调用方既要看到失败原因，
    /// 也要能在顶栏显示"离线"。
    pub fn connect(&self) -> Result<LiveInfo, WxlikeError> {
        if self.token().is_none() {
            return Err(WxlikeError::unauthorized(
                "还没有登录：先 register 或 login",
            ));
        }
        match self.executor().run("me.info", &json!({})) {
            Ok(me) => {
                let user_id = me["user_id"].as_str().unwrap_or_default().to_string();
                if user_id.is_empty() {
                    self.set_online(false);
                    return Err(WxlikeError::unexpected("/api/me 里没有 user_id"));
                }
                self.set_my_id(&user_id)?;
                self.set_online(true);
                // 离线期间攒下的先补一轮，不等 30 秒的空闲节拍
                self.flush_outbox()?;
                self.live_info()
            }
            Err(err) => {
                let classified = classify(&err);
                if classified.retryable() {
                    self.set_online(false);
                }
                Err(classified)
            }
        }
    }

    /// 主动断开：只停"在线"，不清凭据。补发线程转入空闲节拍。
    pub fn disconnect(&self) {
        self.set_online(false);
    }

    pub fn live_info(&self) -> Result<LiveInfo, WxlikeError> {
        let state = if self.token().is_none() {
            LiveState::SignedOut
        } else if self.online.load(Ordering::SeqCst) {
            LiveState::Online
        } else {
            LiveState::Offline
        };
        Ok(LiveInfo {
            state,
            user_id: self.my_id(),
            server: self.base.clone(),
            pending: i64::from(
                self.outbox
                    .pending_count()
                    .map_err(|e| WxlikeError::unexpected(e.to_string()))?,
            ),
            pump_error: self
                .pump_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        })
    }

    // ---------------------------------------------------------------- 读

    /// 会话列表。断网时返回本地缓存的那一份并标 `from_cache`；服务端明确拒绝才抛错。
    pub fn conversations(&self) -> Result<ConversationList, WxlikeError> {
        let pending = self.pending_by_conv()?;
        match self.executor().run("conv.list", &json!({})) {
            Ok(value) => self.conversations_from_remote(&value, &pending),
            Err(err) => self.conversations_from_cache(&pending, &err),
        }
    }

    /// 一页历史。`before_seq = 0` 表示"最新的一页"（与服务端 `conv.history` 同语义）。
    ///
    /// 连不上时退回本地缓存并把 `from_cache` 置真——这是 B3 的验收项（飞行模式下
    /// 打开应用还能看到历史），不是"悄悄返回空列表"。
    pub fn history(
        &self,
        conv: String,
        before_seq: i64,
        limit: i64,
    ) -> Result<MessagePage, WxlikeError> {
        let my_id = self.my_id();
        let params = json!({ "conv": conv, "before_seq": before_seq, "limit": limit });
        match self.executor().run("conv.history", &params) {
            Ok(page) => {
                let messages: Vec<ChatMessage> = page["messages"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|row| row_to_message(row, &my_id, &conv))
                    .collect();
                self.cache.put_messages(&messages);
                Ok(MessagePage {
                    next_before_seq: page["next_before_seq"].as_i64().unwrap_or(-1),
                    messages,
                    from_cache: false,
                })
            }
            Err(err) => {
                let classified = classify(&err);
                if !classified.retryable() {
                    return Err(classified);
                }
                self.set_online(false);
                let cursor = if before_seq <= 0 {
                    i64::MAX
                } else {
                    before_seq
                };
                let messages = self.cache.page_messages(&conv, cursor, limit, &my_id)?;
                Ok(MessagePage {
                    // 缓存页里最旧的一条再往前一格；空页 = 没有更多
                    next_before_seq: messages.first().map(|m| m.seq - 1).unwrap_or(-1),
                    messages,
                    from_cache: true,
                })
            }
        }
    }

    /// 未读快照。真相在服务端信箱（`crates/message`），这里只做搬运。
    pub fn unread(&self, conv: String) -> Result<UnreadState, WxlikeError> {
        let view = self
            .executor()
            .run("conv.unread", &json!({ "conv": conv }))
            .map_err(|err| classify(&err))?;
        Ok(view_to_unread(&view))
    }

    /// 把已读游标推到 `upto_seq`；`upto_seq <= 0` = 推到最新。
    pub fn mark_read(&self, conv: String, upto_seq: i64) -> Result<UnreadState, WxlikeError> {
        let params = if upto_seq > 0 {
            json!({ "conv": conv, "seq": upto_seq })
        } else {
            json!({ "conv": conv })
        };
        let view = self
            .executor()
            .run("conv.ack", &params)
            .map_err(|err| classify(&err))?;
        Ok(view_to_unread(&view))
    }

    /// 注册（或替换）这个设备的推送 token。
    ///
    /// 服务端路由是 `POST /api/devices`（按 `(user, platform)` 唯一，重复注册替换
    /// 旧 token），不在命令 catalog 里——它是设备自己的事，不是一条 agent 能力。
    pub fn register_push_token(&self, platform: String, token: String) -> Result<(), WxlikeError> {
        if token.trim().is_empty() {
            return Err(WxlikeError::unexpected("推送 token 是空的"));
        }
        self.http()
            .expect_empty(
                "POST",
                "/api/devices",
                Some(&json!({ "platform": platform, "device_token": token })),
            )
            .map_err(|err| classify(&err))
    }

    // ---------------------------------------------------------------- 发送

    /// 发一条文本：**先入队再发**，所以进程在半路被系统杀掉，消息还在队列里。
    ///
    /// 返回的 `state` 才是真相：
    /// * `Sent` —— 服务端已接收（`msg_id` 有值）；
    /// * `Pending` —— 没发出去，队列会退避重试（UI 显示"待发送"）；
    /// * `Failed` —— 服务端明确拒绝，不再自动重试（UI 显示原因 + 重试按钮）。
    ///
    /// 只有两种情况抛错：`Policy` 在入队之前就拒了这条命令，或本地库写不进去。
    pub fn send_text(&self, conv: String, text: String) -> Result<SendOutcome, WxlikeError> {
        let params = json!({ "conv": conv, "text": text });
        // 权限先于入队：被拒的命令不该在队列里留一条永远发不出去的僵尸行
        self.policy
            .authorize("msg.send", &params)
            .map_err(|deny| classify(&deny.to_string()))?;
        let _sending = self
            .send_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let task_id = self
            .outbox
            .enqueue(&conv, "text", &params)
            .map_err(|e| WxlikeError::unexpected(format!("enqueue: {e}")))?;
        let task = OutboxTask {
            task_id,
            conv_id: conv,
            kind: "text".to_string(),
            payload: params,
            attempts: 0,
            next_retry_at: Self::now_ms(),
            last_error: None,
        };
        Ok(self.send_now(&task))
    }

    /// 跑一轮补发（到点的任务逐条发；碰到可重试的失败就停，见 `Outbox::flush_with`）。
    pub fn flush_outbox(&self) -> Result<FlushReport, WxlikeError> {
        let _sending = self
            .send_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let report = self
            .outbox
            .flush_with(Self::now_ms(), FLUSH_BATCH, |task| {
                self.try_send(task).map(|_| ())
            })
            .map_err(|e| WxlikeError::unexpected(format!("flush: {e}")))?;
        Ok(FlushReport {
            sent: i64::from(report.sent),
            retrying: i64::from(report.retrying),
            failed: i64::from(report.failed),
        })
    }

    /// 队列现状：待发送/失败的行 + 计数（UI 的"待发送"角标与重试按钮）。
    pub fn outbox_status(&self) -> Result<OutboxSummary, WxlikeError> {
        let mut entries: Vec<OutboxEntry> = Vec::new();
        for task in self.scan_pending()? {
            entries.push(entry_of(task, OutboxState::Pending));
        }
        for task in self.failed_tasks()? {
            entries.push(entry_of(task, OutboxState::Failed));
        }
        Ok(OutboxSummary {
            pending: i64::from(
                self.outbox
                    .pending_count()
                    .map_err(|e| WxlikeError::unexpected(e.to_string()))?,
            ),
            failed: entries
                .iter()
                .filter(|e| e.state == OutboxState::Failed)
                .count() as i64,
            entries,
        })
    }

    /// 用户点"重试"：清零退避计数，立刻再发这一条。
    pub fn retry_outbox(&self, task_id: String) -> Result<OutboxSummary, WxlikeError> {
        // 持锁再 requeue：否则补发线程可能在 requeue 之后、send_now 之前
        // 抢到这条任务，于是同一条消息发两次。
        let _sending = self
            .send_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.outbox
            .requeue(&task_id, Self::now_ms())
            .map_err(|e| WxlikeError::unexpected(format!("requeue: {e}")))?;
        let task = self
            .scan_pending()?
            .into_iter()
            .find(|t| t.task_id == task_id)
            .ok_or_else(|| WxlikeError::unexpected(format!("队列里没有 {task_id}")))?;
        self.send_now(&task);
        self.outbox_status()
    }

    /// 用户放弃这条消息。
    pub fn drop_outbox(&self, task_id: String) -> Result<bool, WxlikeError> {
        self.outbox
            .remove(&task_id)
            .map_err(|e| WxlikeError::unexpected(format!("drop: {e}")))
    }

    // ---------------------------------------------------------------- 媒体上传

    /// `media.upload.begin`：发起一次 v1 分片上传会话（底层走已有的
    /// `media.upload.start` 命令，`crates/client/src/execute/handlers.rs`）。
    ///
    /// 只建会话、不发字节；返回服务端分配的真实 `upload_id`。参数形状与
    /// `media.upload.start` 对齐：`purpose/name/size/mime` 必填，`digest` 可选。
    pub fn media_upload_begin(
        &self,
        purpose: String,
        name: String,
        size: i64,
        mime: String,
        digest: String,
    ) -> Result<FfiMediaUploadSession, WxlikeError> {
        if size <= 0 {
            return Err(WxlikeError::invalid("size 必须为正整数（声明字节数）"));
        }
        if name.trim().is_empty() || mime.trim().is_empty() {
            return Err(WxlikeError::invalid("name / mime 均不能为空"));
        }
        // 服务端 Purpose 枚举只认 attachment/avatar/sticker/voice/video/file/backup/derived
        // （crates/features/media/src/model.rs）。移动端语义别名（chat-image/photo 等）
        // 在这里归一到合法值，避免把客户端词直接发给服务端被 400 拒绝。
        let purpose = normalize_media_purpose(&purpose);
        let mut params = json!({
            "purpose": purpose,
            "name": name,
            "size": size,
            "mime": mime,
        });
        if !digest.trim().is_empty() {
            params["digest"] = json!(digest.trim());
        }
        let reply = self
            .executor()
            .run("media.upload.start", &params)
            .map_err(|err| classify(&err))?;
        let upload_id = reply["upload_id"]
            .as_str()
            .or_else(|| reply["id"].as_str())
            .unwrap_or_default()
            .to_string();
        if upload_id.is_empty() {
            return Err(WxlikeError::unexpected(format!(
                "media.upload.start 成功但未返回 upload_id：{reply}"
            )));
        }
        // 服务端 UploadSession 字段是 chunk_size（默认 max_chunk_bytes，通常 8 MiB）；
        // 兼容旧名 part_size / part_size_bytes。
        let part_size = reply["chunk_size"]
            .as_i64()
            .or_else(|| reply["part_size"].as_i64())
            .or_else(|| reply["part_size_bytes"].as_i64())
            .unwrap_or(0);
        Ok(FfiMediaUploadSession {
            upload_id,
            purpose,
            name,
            size,
            mime,
            part_size,
            raw_json: reply.to_string(),
        })
    }

    /// `media.upload.part`：上传一个分片（真实链路）。
    ///
    /// 走 `Http::upload_chunk` → `PUT /api/v1/uploads/{upload_id}/chunks?offset={offset}`，
    /// body 为原始字节，`digest` 非空时带 `x-chunk-sha256` 头。服务端按 offset 顺序落盘，
    /// 重复 offset 且摘要一致时幂等重放；返回服务端确认后的 `offset/declared_size/complete`。
    ///
    /// 服务端现状（`crates/features/media/src/http.rs` + `uploads.rs`，已由媒体挂载代理
    /// merge 进 `/api/v1`）：**分片入口已存在**，路径是 `/chunks`（offset 语义），不是
    /// 早期假设的 `/parts`（part_no/total）。因此这里按真实形状实现，无需服务端再补路由。
    ///
    /// 404（会话不存在/过期）、409（offset 错位/字节冲突）、413（分片超 chunk_size）、
    /// 400（分片摘要不符）都会经 `classify` 上抛为明确错误，Dart 网关进入失败态并可重试，
    /// **绝不返回假分片回执**。`content_type` 不再需要：分片端点固定 `application/octet-stream`，
    /// 会话 MIME 在 `media_upload_begin` 时已声明。
    pub fn media_upload_part(
        &self,
        upload_id: String,
        offset: i64,
        bytes: Vec<u8>,
        digest: String,
    ) -> Result<FfiUploadPartAck, WxlikeError> {
        if upload_id.trim().is_empty() {
            return Err(WxlikeError::invalid("upload_id 为空"));
        }
        if offset < 0 {
            return Err(WxlikeError::invalid("offset 不能为负"));
        }
        if bytes.is_empty() {
            return Err(WxlikeError::invalid("分片字节为空（服务端拒绝空片）"));
        }
        let reply = self
            .http()
            .upload_chunk(
                &upload_id,
                offset as u64,
                &bytes,
                if digest.trim().is_empty() {
                    None
                } else {
                    Some(digest.trim())
                },
            )
            .map_err(|err| classify(&err))?;
        Ok(FfiUploadPartAck {
            upload_id: reply["upload_id"]
                .as_str()
                .unwrap_or(&upload_id)
                .to_string(),
            offset: reply["offset"].as_i64().unwrap_or(offset),
            declared_size: reply["declared_size"].as_i64().unwrap_or(0),
            complete: reply["complete"].as_bool().unwrap_or(false),
            raw_json: reply.to_string(),
        })
    }

    /// `media.upload.complete`：完成上传会话（底层走 `media.upload.complete`）。
    ///
    /// 成功回包若不带 `media_id`，返回空串——Dart 侧必须据此拒绝发送，
    /// 不能拿 `upload_id` 冒充 `media_id`。
    pub fn media_upload_complete(
        &self,
        upload_id: String,
        digest: String,
    ) -> Result<FfiMediaUploadResult, WxlikeError> {
        if upload_id.trim().is_empty() {
            return Err(WxlikeError::invalid("upload_id 为空"));
        }
        let mut params = json!({ "upload_id": upload_id });
        if !digest.trim().is_empty() {
            params["digest"] = json!(digest.trim());
        }
        let reply = self
            .executor()
            .run("media.upload.complete", &params)
            .map_err(|err| classify(&err))?;
        let media_id = reply["media_id"]
            .as_str()
            .or_else(|| reply["object_id"].as_str())
            .or_else(|| reply["id"].as_str())
            .unwrap_or_default()
            .to_string();
        Ok(FfiMediaUploadResult {
            upload_id,
            media_id,
            raw_json: reply.to_string(),
        })
    }

    /// 发起**语音**上传会话：强制 `purpose=voice`，并把时长/波形随 start 带给
    /// 服务端 media crate（`validate_voice_upload_meta` 复用既有 40 格/0..100 常量）。
    /// 其余分片/完成链路与 `media_upload_begin` 完全相同，不另造上传栈。
    pub fn media_upload_begin_voice(
        &self,
        name: String,
        size: i64,
        mime: String,
        digest: String,
        duration_ms: i64,
        waveform: Vec<i64>,
    ) -> Result<FfiMediaUploadSession, WxlikeError> {
        if size <= 0 {
            return Err(WxlikeError::invalid("size 必须为正整数（声明字节数）"));
        }
        if name.trim().is_empty() || mime.trim().is_empty() {
            return Err(WxlikeError::invalid("name / mime 均不能为空"));
        }
        if !(1..=60_000).contains(&duration_ms) {
            return Err(WxlikeError::invalid("duration_ms 必须在 1..=60000"));
        }
        if waveform.len() != 40 || waveform.iter().any(|n| !(0..=100).contains(n)) {
            return Err(WxlikeError::invalid("waveform 必须恰好 40 个 0..=100 整数"));
        }
        let mut params = json!({
            "purpose": "voice",
            "name": name,
            "size": size,
            "mime": mime,
            "duration_ms": duration_ms,
            "waveform": waveform,
        });
        if !digest.trim().is_empty() {
            params["digest"] = json!(digest.trim());
        }
        let reply = self
            .executor()
            .run("media.upload.start", &params)
            .map_err(|err| classify(&err))?;
        let upload_id = reply["upload_id"]
            .as_str()
            .or_else(|| reply["id"].as_str())
            .unwrap_or_default()
            .to_string();
        if upload_id.is_empty() {
            return Err(WxlikeError::unexpected(format!(
                "media.upload.start(voice) 成功但未返回 upload_id：{reply}"
            )));
        }
        let part_size = reply["chunk_size"]
            .as_i64()
            .or_else(|| reply["part_size"].as_i64())
            .or_else(|| reply["part_size_bytes"].as_i64())
            .unwrap_or(0);
        Ok(FfiMediaUploadSession {
            upload_id,
            purpose: "voice".to_string(),
            name,
            size,
            mime,
            part_size,
            raw_json: reply.to_string(),
        })
    }

    /// 完成**语音**上传：把时长/波形随 complete 一并带给服务端复核；成功回包的
    /// `media_id` 交给 `send_voice`。空 `media_id` 时调用方必须拒绝发送。
    pub fn media_upload_complete_voice(
        &self,
        upload_id: String,
        digest: String,
        duration_ms: i64,
        waveform: Vec<i64>,
    ) -> Result<FfiMediaUploadResult, WxlikeError> {
        if upload_id.trim().is_empty() {
            return Err(WxlikeError::invalid("upload_id 为空"));
        }
        if !(1..=60_000).contains(&duration_ms) {
            return Err(WxlikeError::invalid("duration_ms 必须在 1..=60000"));
        }
        if waveform.len() != 40 || waveform.iter().any(|n| !(0..=100).contains(n)) {
            return Err(WxlikeError::invalid("waveform 必须恰好 40 个 0..=100 整数"));
        }
        let mut params = json!({
            "upload_id": upload_id,
            "duration_ms": duration_ms,
            "waveform": waveform,
        });
        if !digest.trim().is_empty() {
            params["digest"] = json!(digest.trim());
        }
        let reply = self
            .executor()
            .run("media.upload.complete", &params)
            .map_err(|err| classify(&err))?;
        let media_id = reply["media_id"]
            .as_str()
            .or_else(|| reply["object_id"].as_str())
            .or_else(|| reply["id"].as_str())
            .unwrap_or_default()
            .to_string();
        Ok(FfiMediaUploadResult {
            upload_id,
            media_id,
            raw_json: reply.to_string(),
        })
    }

    /// `media.upload.status`：真查 `GET /api/v1/uploads/{upload_id}`，用于跨次续传。
    ///
    /// 服务端 `UploadSession`（`crates/features/media/src/uploads.rs`）字段：
    /// `upload_id/declared_size/offset/chunk_size/status/object_id`。`complete` 由
    /// `status=="completed"` 或已带 `object_id` 判定；**不伪造进度**——查询失败（404/网络）
    /// 经 `classify` 上抛，由 Dart 网关决定回退重新 begin 还是显式失败。
    pub fn media_upload_status(
        &self,
        upload_id: String,
    ) -> Result<FfiMediaUploadStatus, WxlikeError> {
        let id = upload_id.trim();
        if id.is_empty() {
            return Err(WxlikeError::invalid("upload_id 为空"));
        }
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(WxlikeError::invalid(
                "upload_id 非法（只允许字母数字、`_`、`-`）",
            ));
        }
        let reply = self
            .http()
            .expect_json("GET", &format!("/api/v1/uploads/{id}"), None)
            .map_err(|err| classify(&err))?;
        let status = reply["status"].as_str().unwrap_or_default().to_string();
        let object_id = reply["object_id"].as_str().unwrap_or_default().to_string();
        let complete = status.eq_ignore_ascii_case("completed") || !object_id.is_empty();
        Ok(FfiMediaUploadStatus {
            upload_id: reply["upload_id"].as_str().unwrap_or(id).to_string(),
            offset: reply["offset"].as_i64().unwrap_or(0),
            declared_size: reply["declared_size"].as_i64().unwrap_or(0),
            chunk_size: reply["chunk_size"].as_i64().unwrap_or(0),
            status,
            complete,
            object_id,
            raw_json: reply.to_string(),
        })
    }

    // ---------------------------------------------------------------- 图片消息

    /// `messaging.send`（`kind:"image"`）：把一条带 `media_id` 的图片消息并入
    /// **文本同一条 outbox 持久化队列**（同库表 `outbox`、同状态机，不另建第二套）。
    ///
    /// 入队即持久化 `kind="image"` / `media_id` / `conv_id` / `idempotency_key`
    /// （调用方幂等键同时作为 outbox `task_id`）。随后 `send_now` 立即尝试一次：
    /// - 成功 → `mark_sent` 落终态并写本地消息缓存（`message_of` 带 media_id）；
    /// - 可重试网络错 → `record_failure` 指数退避，pump 线程与重启后 `due` 恢复补发；
    /// - 永久错（4xx 权限/格式，`classify` 判 non-retryable）→ `mark_failed` 终态，
    ///   经 `outbox_status`/`live_info` 通知 UI，不无限重试。
    ///
    /// 重试期间 `task_id`（= 线上 `Idempotency-Key`）始终复用同一个，服务端去重。
    ///
    /// 入队 payload 显式带 `kind:"image"` + `media_id`；`try_send` 统一走
    /// `msg.send` 执行器（`crates/client` 已修复 body 白名单，逐字段透传
    /// `kind/media_id`，缺 media_id 会在执行器本地被 `MEDIA_ID_REQUIRED` 拒绝）。
    /// 服务端图片 ingress 未就绪时如实收到 4xx 并进入失败/终态，**不伪造 msg_id、
    /// 不假装发送成功**。
    pub fn send_image(
        &self,
        conv: String,
        media_id: String,
        text: String,
        idempotency_key: String,
    ) -> Result<SendOutcome, WxlikeError> {
        if conv.trim().is_empty() {
            return Err(WxlikeError::invalid("conv 为空"));
        }
        if media_id.trim().is_empty() {
            return Err(WxlikeError::invalid(
                "media_id 为空：媒体未上传成功，不能发送图片消息",
            ));
        }
        if idempotency_key.trim().is_empty() {
            return Err(WxlikeError::invalid("idempotency_key 为空"));
        }
        let params = json!({
            "conv": conv,
            "text": text,
            "kind": "image",
            "media_id": media_id,
            "idempotency_key": idempotency_key,
        });
        self.policy
            .authorize("msg.send", &params)
            .map_err(|deny| classify(&deny.to_string()))?;
        let _sending = self
            .send_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // 调用方幂等键作为 outbox task_id：入队即持久化，重试（含重启恢复）复用同一 id。
        // ON CONFLICT DO NOTHING：同一幂等键重复入队不会产生第二条队列行。
        self.outbox
            .enqueue_with_id(&idempotency_key, &conv, "image", &params, Self::now_ms())
            .map_err(|e| WxlikeError::unexpected(format!("enqueue image: {e}")))?;
        let task = OutboxTask {
            task_id: idempotency_key.clone(),
            conv_id: conv,
            kind: "image".to_string(),
            payload: params,
            attempts: 0,
            next_retry_at: Self::now_ms(),
            last_error: None,
        };
        Ok(self.send_now(&task))
    }

    /// 发送一条语音消息（录音→`media_upload_begin_voice`/分片/complete 拿到
    /// `media_id` 之后调用）。
    ///
    /// 与 `send_image` 共用**同一条持久 outbox 与幂等状态机**：`idempotency_key`
    /// 同时是 outbox `task_id` 与线上 `Idempotency-Key`，重试（含 pump/重启）复用
    /// 同一键，服务端去重。入队 payload 带 `kind:"voice"` + `media_id` +
    /// `duration_ms` + `waveform`，`try_send` 统一走 `msg.send` 执行器，
    /// `build_send_body` 逐字段透传，服务端 history 落 `msg.voice` 帧并在
    /// history/sync 原样读回。
    ///
    /// 本地先按服务端同一口径校验（时长 1..=60000ms、波形恰好 40 格 0..=100），
    /// 非法直接 `Err`，**不入队、不发 HTTP**；服务端权威校验（非 owner、非
    /// audio/purpose=voice、非成员等）仍在 history handler，失败进入 outbox 终态，
    /// 不伪造 msg_id、不假装发送成功。
    pub fn send_voice(
        &self,
        conv: String,
        media_id: String,
        duration_ms: i64,
        waveform: Vec<i64>,
        idempotency_key: String,
    ) -> Result<SendOutcome, WxlikeError> {
        if conv.trim().is_empty() {
            return Err(WxlikeError::invalid("conv 为空"));
        }
        if media_id.trim().is_empty() {
            return Err(WxlikeError::invalid(
                "media_id 为空：语音尚未上传成功，不能发送语音消息",
            ));
        }
        if idempotency_key.trim().is_empty() {
            return Err(WxlikeError::invalid("idempotency_key 为空"));
        }
        if !(1..=60_000).contains(&duration_ms) {
            return Err(WxlikeError::invalid(
                "duration_ms 必须在 1..=60000（毫秒，最长 60 秒）",
            ));
        }
        if waveform.len() != 40 || waveform.iter().any(|n| !(0..=100).contains(n)) {
            return Err(WxlikeError::invalid(
                "waveform 必须恰好 40 个 0..=100 的整数（真实振幅采样）",
            ));
        }
        let params = json!({
            "conv": conv,
            "kind": "voice",
            "media_id": media_id,
            "duration_ms": duration_ms,
            "waveform": waveform,
            "idempotency_key": idempotency_key,
        });
        self.policy
            .authorize("msg.send", &params)
            .map_err(|deny| classify(&deny.to_string()))?;
        let _sending = self
            .send_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // 复用现有 outbox：不新造发送队列。
        self.outbox
            .enqueue_with_id(&idempotency_key, &conv, "voice", &params, Self::now_ms())
            .map_err(|e| WxlikeError::unexpected(format!("enqueue voice: {e}")))?;
        let task = OutboxTask {
            task_id: idempotency_key.clone(),
            conv_id: conv,
            kind: "voice".to_string(),
            payload: params,
            attempts: 0,
            next_retry_at: Self::now_ms(),
            last_error: None,
        };
        Ok(self.send_now(&task))
    }

    /// `media.blob.get`：按 `media_id` 取媒体字节（底层走 `Http::download`，
    /// 即 `GET /api/media/{media_id}[?thumb=1]`）。
    ///
    /// 注意：这是平台媒体挂载的旧路由；v1 对象读 `media.object.access`
    /// （`POST /api/v1/objects/{id}/access` 取签名 URL）是另一条路径，
    /// 后续若服务端只开放签名短链，需要在此切换或新增方法。
    pub fn media_blob_get(
        &self,
        media_id: String,
        thumb: bool,
    ) -> Result<FfiMediaBlob, WxlikeError> {
        if media_id.trim().is_empty() {
            return Err(WxlikeError::invalid("media_id 为空"));
        }
        let (bytes, mime) = self
            .http()
            .download(&media_id, thumb)
            .map_err(|err| classify(&err))?;
        let size = bytes.len() as i64;
        Ok(FfiMediaBlob {
            media_id,
            mime,
            size,
            bytes,
        })
    }

    /// 分片上传的真实进度：复用 `media_upload_status` 的服务端确认偏移，
    /// 映射成 `FfiUploadProgress{uploaded,total,complete}`。不做本地字节估算，
    /// 进度条只反映服务端已确认的分片状态。
    pub fn media_upload_progress(
        &self,
        upload_id: String,
    ) -> Result<FfiUploadProgress, WxlikeError> {
        let st = self.media_upload_status(upload_id)?;
        Ok(FfiUploadProgress {
            uploaded: st.offset,
            total: st.declared_size,
            complete: st.complete,
        })
    }

    /// 回复一条消息（`quote_of` = 被引消息的 hex msg_id）。
    ///
    /// 与 `send_text` 共用持久 outbox 与幂等状态机；调用方传入的
    /// `idempotency_key` 同时作为 outbox `task_id`，失败重试（含 pump/重启）
    /// 复用同一键，服务端去重。`quote_of` 经 `msg.send` 执行器透传到
    /// `SendBody.quote_of`，服务端落库前校验被引消息（不存在/跨会话/已撤回 → 4xx）。
    pub fn send_text_reply(
        &self,
        conv: String,
        text: String,
        quote_of: String,
        idempotency_key: String,
    ) -> Result<SendOutcome, WxlikeError> {
        let conv = conv.trim().to_string();
        let text = text.trim().to_string();
        let quote_of = quote_of.trim().to_string();
        let key = idempotency_key.trim().to_string();
        if conv.is_empty() {
            return Err(WxlikeError::invalid("conv 为空"));
        }
        if text.is_empty() {
            return Err(WxlikeError::invalid("回复文本不能为空"));
        }
        if quote_of.is_empty() {
            return Err(WxlikeError::invalid(
                "quote_of 为空：回复必须携带被引消息 id",
            ));
        }
        if key.is_empty() {
            return Err(WxlikeError::invalid("idempotency_key 为空"));
        }
        let params = json!({
            "conv": conv,
            "text": text,
            "quote_of": quote_of,
            "idempotency_key": key,
        });
        self.policy
            .authorize("msg.send", &params)
            .map_err(|deny| classify(&deny.to_string()))?;
        let _sending = self
            .send_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.outbox
            .enqueue_with_id(&key, &conv, "text", &params, Self::now_ms())
            .map_err(|e| WxlikeError::unexpected(format!("enqueue reply: {e}")))?;
        let task = OutboxTask {
            task_id: key,
            conv_id: conv,
            kind: "text".to_string(),
            payload: params,
            attempts: 0,
            next_retry_at: Self::now_ms(),
            last_error: None,
        };
        Ok(self.send_now(&task))
    }

    /// 转发一条消息到目标会话（`msg.forward`，服务端在目标会话落一条转发消息）。
    ///
    /// 走执行器（Write 能力，移动端策略放行）；`idempotency_key` 由调用方生成，
    /// 重试复用同一键。返回服务端 `{conv_id,msg_id}`。
    pub fn forward_message(
        &self,
        from_conv: String,
        to_conv: String,
        msg_id: String,
        idempotency_key: String,
    ) -> Result<FfiForwardResult, WxlikeError> {
        let from_conv = from_conv.trim().to_string();
        let to_conv = to_conv.trim().to_string();
        let msg_id = msg_id.trim().to_string();
        let key = idempotency_key.trim().to_string();
        if from_conv.is_empty() || to_conv.is_empty() {
            return Err(WxlikeError::invalid("来源/目标会话不能为空"));
        }
        if msg_id.is_empty() {
            return Err(WxlikeError::invalid("msg_id 为空"));
        }
        if key.is_empty() {
            return Err(WxlikeError::invalid("idempotency_key 为空"));
        }
        let reply = self
            .executor()
            .run(
                "msg.forward",
                &json!({
                    "from_conv": from_conv,
                    "to_conv": to_conv,
                    "msg_id": msg_id,
                    "idempotency_key": key,
                }),
            )
            .map_err(|err| classify(&err))?;
        Ok(FfiForwardResult {
            conv_id: reply["conv_id"].as_str().unwrap_or(&to_conv).to_string(),
            msg_id: reply["msg_id"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// 撤回一条**本人**消息（`POST /api/conv/{conv}/recall`）。
    ///
    /// 注意：移动端通用执行器策略刻意关闭破坏性命令（`Policy::new(["*"], true, false)`，
    /// 见 `new()`），`msg.recall` 走 executor 会被策略拒；因此这里提供**专用类型化
    /// 方法**直接发 HTTP，由 Android UI 在调用前弹确认框（服务端仍强制作者鉴权与
    /// 时间窗，非本人/超时返回真实 4xx）。它**不**翻转全局 destructive 策略，
    /// `group.kick` 等其它破坏性命令在移动端依旧不可达。
    pub fn recall_message(
        &self,
        conv: String,
        msg_id: String,
    ) -> Result<FfiRecallResult, WxlikeError> {
        let conv = conv.trim().to_string();
        let msg_id = msg_id.trim().to_string();
        if conv.is_empty() || msg_id.is_empty() {
            return Err(WxlikeError::invalid("conv / msg_id 不能为空"));
        }
        let reply = self
            .http()
            .expect_json(
                "POST",
                &format!("/api/conv/{conv}/recall"),
                Some(&json!({ "msg_id": msg_id })),
            )
            .map_err(|err| classify(&err))?;
        Ok(FfiRecallResult {
            msg_id: reply["msg_id"].as_str().unwrap_or(&msg_id).to_string(),
        })
    }

    /// 收藏一条聊天消息（`POST /api/v1/favorites/actions/favorite.message.add`）。
    ///
    /// 收藏域是独立挂载的 `/api/v1/favorites`（与 history 不同路由），入参为消息快照
    /// （服务端不回查源消息）。`sent_at_ms` 传消息时间戳（毫秒），没有则传 0。
    /// 重复收藏同一 `(source_conv,source_msg_id)` 服务端幂等返回同一行。
    pub fn favorite_message(
        &self,
        source_conv: String,
        source_msg_id: String,
        kind: String,
        text: String,
        media_id: String,
        sender: String,
        sent_at_ms: i64,
        snapshot_label: String,
    ) -> Result<FfiFavoriteResult, WxlikeError> {
        let source_conv = source_conv.trim().to_string();
        let source_msg_id = source_msg_id.trim().to_string();
        if source_conv.is_empty() || source_msg_id.is_empty() {
            return Err(WxlikeError::invalid(
                "source_conv / source_msg_id 不能为空",
            ));
        }
        let body = json!({
            "source_conv": source_conv,
            "source_msg_id": source_msg_id,
            "kind": kind,
            "text": text,
            "media_id": media_id,
            "sender": sender,
            "sent_at_ms": sent_at_ms,
            "snapshot_label": snapshot_label,
        });
        let reply = self
            .http()
            .expect_json(
                "POST",
                "/api/v1/favorites/actions/favorite.message.add",
                Some(&body),
            )
            .map_err(|err| classify(&err))?;
        let favorite_id = reply["id"].as_str().unwrap_or_default().to_string();
        if favorite_id.is_empty() {
            return Err(WxlikeError::unexpected(
                "收藏接口未返回 favorite id（响应缺少 id 字段）",
            ));
        }
        Ok(FfiFavoriteResult {
            favorite_id,
            raw_json: reply.to_string(),
        })
    }

    /// 全局消息搜索（`msg.search` → `GET /api/search/messages?q=&limit=`）。
    ///
    /// 服务端在**当前用户可见的全部会话**里检索，不接受 conv 范围参数；
    /// Android「会话内搜索」在拿到结果后按 `ChatMessage.conv_id` 客户端过滤。
    /// 服务端对空 q 返回 422，这里本地先拒。
    pub fn search_messages(
        &self,
        q: String,
        limit: i64,
    ) -> Result<Vec<ChatMessage>, WxlikeError> {
        let q = q.trim().to_string();
        if q.is_empty() {
            return Err(WxlikeError::invalid("搜索关键词不能为空"));
        }
        let limit = limit.clamp(1, 100);
        let reply = self
            .executor()
            .run("msg.search", &json!({ "q": q, "limit": limit }))
            .map_err(|err| classify(&err))?;
        let my_id = self.my_id();
        Ok(reply
            .get("results")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(|row| row_to_message(row, "", &my_id))
                    .collect()
            })
            .unwrap_or_default())
    }

    // ---------------------------------------------------------------- 短信验证码

    /// `identity.login.challenge`：请求短信登录挑战。
    ///
    /// 入参形状按 `contracts/domains/identity/contract.json` 的 `challenge`
    /// （`phone`/`purpose` 必填，`default_cc`/`device_id` 可选）。
    ///
    /// **路由待服务端对齐**：identity 服务端路由由另一代理挂载，当前 client
    /// catalog 无 identity 动作；这里按契约在 ffi 层用 `Http::expect_json` 发
    /// 真实 POST 到暂定路径 `/api/v1/identity/login/challenge`。路由/信封/回包
    /// 字段以服务端挂载结果为准（见 README 与汇报"待服务端对齐"）；未挂载时
    /// 运行时得到真实 404/405/网络错误，绝不返回假 challenge_id。
    pub fn identity_login_challenge(
        &self,
        phone: String,
        purpose: String,
        device_id: String,
        default_cc: String,
    ) -> Result<FfiSmsChallenge, WxlikeError> {
        let phone = phone.trim().to_string();
        if phone.is_empty() {
            return Err(WxlikeError::invalid("phone 为空"));
        }
        let purpose = if purpose.trim().is_empty() {
            "login".to_string()
        } else {
            purpose.trim().to_string()
        };
        if !matches!(purpose.as_str(), "login" | "bind_phone" | "reset") {
            return Err(WxlikeError::invalid(
                "purpose 必须是 login / bind_phone / reset",
            ));
        }
        let mut body = json!({ "phone": phone, "purpose": purpose });
        if !device_id.trim().is_empty() {
            body["device_id"] = json!(device_id.trim());
        }
        if !default_cc.trim().is_empty() {
            body["default_cc"] = json!(default_cc.trim());
        }
        let reply = self
            .http()
            .expect_json("POST", IDENTITY_CHALLENGE_PATH, Some(&body))
            .map_err(|err| classify(&err))?;
        let data = identity_data(&reply)?;
        map_sms_challenge(&data, "")
    }

    /// `identity.login.verify`：校验短信验证码并建立会话。
    ///
    /// 契约入参 `challenge_id` + 6 位数字 `code`；`consents_json` 为移动端收集的
    /// 协议同意记录数组（可选，序列化为 `consents` 字段）。成功回包按契约
    /// `$defs.grant` 取 `access_token/refresh_token/expires_at/audience`，
    /// 拿到 token 后由 Rust 写入本地凭据（与 `login()` 同口径），Dart 全程不碰 token。
    /// 成功但缺 `access_token` 时明确报错，不伪造登录态。
    pub fn identity_login_verify(
        &self,
        challenge_id: String,
        code: String,
        consents_json: String,
        idempotency_key: String,
    ) -> Result<SessionInfo, WxlikeError> {
        if challenge_id.trim().is_empty() {
            return Err(WxlikeError::invalid("challenge_id 为空"));
        }
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(WxlikeError::invalid("code 必须是 6 位数字"));
        }
        let mut body = json!({ "challenge_id": challenge_id, "code": code });
        if !consents_json.trim().is_empty() {
            let consents: Value = serde_json::from_str(consents_json.trim())
                .map_err(|e| WxlikeError::invalid(format!("consents_json 不是合法 JSON: {e}")))?;
            body["consents"] = consents;
        }
        if !idempotency_key.trim().is_empty() {
            body["idempotency_key"] = json!(idempotency_key.trim());
        }
        let reply = self
            .http()
            .expect_json("POST", IDENTITY_VERIFY_PATH, Some(&body))
            .map_err(|err| classify(&err))?;
        let data = identity_data(&reply)?;
        let token = data["access_token"]
            .as_str()
            .or_else(|| data["token"].as_str())
            .unwrap_or_default();
        if token.is_empty() {
            return Err(WxlikeError::unexpected(
                "identity.login.verify 成功但未返回 access_token；不伪造登录态",
            ));
        }
        let user_id = data["user_id"]
            .as_str()
            .or_else(|| data["uid"].as_str())
            .unwrap_or_default()
            .to_string();
        self.set_token(Some(token.to_string()));
        if !user_id.is_empty() {
            self.set_my_id(&user_id)?;
        }
        self.cache.set_meta("token", token)?;
        self.set_online(true);
        Ok(SessionInfo {
            user_id,
            server: self.base.clone(),
            signed_in: true,
        })
    }

    /// `identity.login.resend`：重发短信验证码。
    ///
    /// 契约 `identity-v1` **没有独立 resend 命令**（只有 challenge/verify）。
    /// 这里按"用同一 purpose 重新发起 challenge，并带上原 `challenge_id` 关联"
    /// 实现，路径暂定 `/api/v1/identity/login/resend`；若服务端选择复用
    /// `identity.login.challenge`，挂载时把本方法的路径/body 对齐即可。
    pub fn identity_login_resend(
        &self,
        challenge_id: String,
        phone: String,
        purpose: String,
        device_id: String,
        default_cc: String,
    ) -> Result<FfiSmsChallenge, WxlikeError> {
        if challenge_id.trim().is_empty() {
            return Err(WxlikeError::invalid("challenge_id 为空"));
        }
        let purpose = if purpose.trim().is_empty() {
            "login".to_string()
        } else {
            purpose.trim().to_string()
        };
        let mut body = json!({ "challenge_id": challenge_id, "purpose": purpose });
        if !phone.trim().is_empty() {
            body["phone"] = json!(phone.trim());
        }
        if !device_id.trim().is_empty() {
            body["device_id"] = json!(device_id.trim());
        }
        if !default_cc.trim().is_empty() {
            body["default_cc"] = json!(default_cc.trim());
        }
        let reply = self
            .http()
            .expect_json("POST", IDENTITY_RESEND_PATH, Some(&body))
            .map_err(|err| classify(&err))?;
        let data = identity_data(&reply)?;
        map_sms_challenge(&data, &challenge_id)
    }

    // ---------------------------------------------------------------- 扫码登录（PKCE 流）
    //
    // 冻结契约：docs/plan/identity.md 第 7 节。手机端既可作为"出码发起端"
    // （create→bind→poll→exchange），也可作为"扫码批准端"（scan→approve/reject）。
    // 所有方法都真发 HTTP；服务端未挂载/返回 QR_* 错误时经 classify 上抛，
    // 绝不返回假票、假 token 或假登录态。

    /// `POST /api/qr/login`（公开）：建票，回 `qr_id/secret/expires_at/poll_interval_ms/
    /// `verifier_required/bind_endpoint`。429 `QR_RATE_LIMITED` 经 classify 上抛。
    pub fn qr_login_create(
        &self,
        device_id: String,
        platform: String,
        label: String,
    ) -> Result<FfiQrTicket, WxlikeError> {
        let mut body = json!({});
        let device_id = device_id.trim();
        let platform = platform.trim();
        let label = label.trim();
        if !device_id.is_empty() {
            body["device_id"] = json!(device_id);
        }
        if !platform.is_empty() {
            body["platform"] = json!(platform);
        }
        if !label.is_empty() {
            body["label"] = json!(label);
        }
        let reply = self
            .http()
            .expect_json("POST", QR_LOGIN_CREATE_PATH, Some(&body))
            .map_err(|err| classify(&err))?;
        let qr_id = reply["qr_id"].as_str().unwrap_or_default().to_string();
        let secret = reply["secret"].as_str().unwrap_or_default().to_string();
        if qr_id.is_empty() || secret.is_empty() {
            return Err(WxlikeError::unexpected(
                "qr_login_create 响应缺少 qr_id/secret；不伪造票",
            ));
        }
        Ok(FfiQrTicket {
            qr_id,
            secret,
            expires_at: reply["expires_at"].as_i64().unwrap_or(0),
            poll_interval_ms: reply["poll_interval_ms"].as_i64().unwrap_or(2000).max(200),
            verifier_required: reply["verifier_required"].as_bool().unwrap_or(true),
            bind_endpoint: reply["bind_endpoint"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            raw_json: reply.to_string(),
        })
    }

    /// `POST /api/qr/login/{id}/bind`（公开，发起端未登录）：凭建票返回的一次性 `secret`
    /// 与本地生成的 PKCE `verifier` 一起做持有证明，并提交设备信息。
    ///
    /// 契约（identity.md §7 鉴权总表 + 7.7）：
    /// - 成功 `{bound:true, already_bound:bool}`；同 secret+verifier 重复 bind 幂等返回
    ///   `already_bound=true`（不重复写、不报错），Dart 据此直接进入轮询；
    /// - 错误：401 `QR_SECRET_INVALID`（secret 不匹配）、401 `QR_VERIFIER_INVALID`、
    ///   404 `QR_NOT_FOUND`、409 `QR_ALREADY_CONSUMED`、409 `QR_BIND_CONFLICT`（异 verifier）、
    ///   410 `QR_EXPIRED`，均经 `classify` 上抛，不伪造绑定成功。
    /// - `secret` 缺失时在本地直接报 `QR_SECRET_REQUIRED`，不发必然 401 的请求。
    pub fn qr_login_bind(
        &self,
        qr_id: String,
        secret: String,
        verifier: String,
        device_id: String,
        platform: String,
        label: String,
    ) -> Result<FfiQrDecision, WxlikeError> {
        let id = qr_id.trim();
        if !valid_qr_id(id) {
            return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
        }
        let secret = secret.trim();
        if secret.is_empty() {
            return Err(WxlikeError::invalid(
                "QR_SECRET_REQUIRED: bind 缺少建票返回的一次性 secret，不发请求",
            ));
        }
        if !valid_pkce_verifier(&verifier) {
            return Err(WxlikeError::invalid(
                "PKCE verifier 非法（43–128 位 [A-Za-z0-9-._~]）",
            ));
        }
        if !valid_device_id(&device_id) {
            return Err(WxlikeError::invalid(
                "device_id 非法（8–64 位 [A-Za-z0-9-_]）",
            ));
        }
        if !valid_qr_platform(&platform) {
            return Err(WxlikeError::invalid(
                "platform 必须是 ios/android/desktop/web",
            ));
        }
        let mut body = json!({
            "secret": secret,
            "verifier": verifier.trim(),
            "device_id": device_id.trim(),
            "platform": platform.trim(),
        });
        let label = label.trim();
        if !label.is_empty() {
            body["label"] = json!(label);
        }
        let path = format!("{QR_LOGIN_PREFIX}/{id}/bind");
        let reply = self
            .http()
            .expect_json("POST", &path, Some(&body))
            .map_err(|err| classify(&err))?;
        Ok(FfiQrDecision {
            ok: reply["bound"]
                .as_bool()
                .or_else(|| reply["ok"].as_bool())
                .unwrap_or(true),
            already_bound: reply["already_bound"].as_bool().unwrap_or(false),
            raw_json: reply.to_string(),
        })
    }

    /// `POST /api/qr/login/scan`（公开，secret 即能力凭据）：手机扫码上报。
    pub fn qr_login_scan(&self, secret: String) -> Result<FfiQrScanResult, WxlikeError> {
        let secret = secret.trim();
        if secret.is_empty() {
            return Err(WxlikeError::invalid("secret 为空"));
        }
        let body = json!({ "secret": secret });
        let reply = self
            .http()
            .expect_json("POST", QR_LOGIN_SCAN_PATH, Some(&body))
            .map_err(|err| classify(&err))?;
        Ok(FfiQrScanResult {
            challenge_id: reply["challenge_id"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            platform: reply["platform"].as_str().unwrap_or_default().to_string(),
            label: reply["label"].as_str().unwrap_or_default().to_string(),
            ip_hint: reply["ip_hint"].as_str().unwrap_or_default().to_string(),
            raw_json: reply.to_string(),
        })
    }

    /// `POST /api/qr/login/{id}/approve`（手机端会话鉴权）：本机确认登录。
    pub fn qr_login_approve(&self, qr_id: String) -> Result<FfiQrDecision, WxlikeError> {
        self.qr_login_decide(qr_id, true)
    }

    /// `POST /api/qr/login/{id}/reject`（手机端会话鉴权）：本机拒绝登录。
    pub fn qr_login_reject(&self, qr_id: String) -> Result<FfiQrDecision, WxlikeError> {
        self.qr_login_decide(qr_id, false)
    }

    fn qr_login_decide(&self, qr_id: String, approve: bool) -> Result<FfiQrDecision, WxlikeError> {
        let id = qr_id.trim();
        if !valid_qr_id(id) {
            return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
        }
        let action = if approve { "approve" } else { "reject" };
        let path = format!("{QR_LOGIN_PREFIX}/{id}/{action}");
        let reply = self
            .http()
            .expect_json("POST", &path, Some(&json!({})))
            .map_err(|err| classify(&err))?;
        Ok(FfiQrDecision {
            ok: reply["ok"].as_bool().unwrap_or(true),
            already_bound: false,
            raw_json: reply.to_string(),
        })
    }

    /// `GET /api/qr/login/{id}?verifier=`（公开，PKCE 校验在域内）：轮询状态。
    ///
    /// 状态串原样透传；409 `QR_ALREADY_CONSUMED`/`QR_NOT_CONFIRMED`、410 `QR_EXPIRED`、
    /// 401 `QR_VERIFIER_INVALID`、404 `QR_NOT_FOUND` 经 classify 上抛，Dart 按码分支。
    pub fn qr_login_poll(&self, qr_id: String, verifier: String) -> Result<FfiQrPoll, WxlikeError> {
        let id = qr_id.trim();
        if !valid_qr_id(id) {
            return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
        }
        if !valid_pkce_verifier(&verifier) {
            return Err(WxlikeError::invalid(
                "PKCE verifier 非法（43–128 位 [A-Za-z0-9-._~]）",
            ));
        }
        // verifier 字符集全是 URL 非保留字符，可直接拼 query。
        let path = format!("{QR_LOGIN_PREFIX}/{id}?verifier={}", verifier.trim());
        let reply = self
            .http()
            .expect_json("GET", &path, None)
            .map_err(|err| classify(&err))?;
        let state = reply["state"].as_str().unwrap_or_default().to_string();
        if state.is_empty() {
            return Err(WxlikeError::unexpected(
                "qr_login_poll 响应缺少 state；不臆造轮询状态",
            ));
        }
        Ok(FfiQrPoll {
            state,
            raw_json: reply.to_string(),
        })
    }

    /// `POST /api/qr/login/{id}/exchange`（公开，PKCE verifier 即能力凭据）：
    /// 一次性兑换平台 session pair。成功后由 Rust 写入与短信 verify 同一条凭据存储。
    pub fn qr_login_exchange(
        &self,
        qr_id: String,
        verifier: String,
        device_id: String,
        platform: String,
        user_agent: String,
    ) -> Result<FfiQrExchangeResult, WxlikeError> {
        let id = qr_id.trim();
        if !valid_qr_id(id) {
            return Err(WxlikeError::invalid("qr_id 非法（1–128 位字母数字/_/-）"));
        }
        if !valid_pkce_verifier(&verifier) {
            return Err(WxlikeError::invalid(
                "PKCE verifier 非法（43–128 位 [A-Za-z0-9-._~]）",
            ));
        }
        let mut body = json!({ "verifier": verifier.trim() });
        let device_id = device_id.trim();
        let platform = platform.trim();
        let user_agent = user_agent.trim();
        if !device_id.is_empty() {
            body["device_id"] = json!(device_id);
        }
        if !platform.is_empty() {
            body["platform"] = json!(platform);
        }
        if !user_agent.is_empty() {
            body["user_agent"] = json!(user_agent);
        }
        let path = format!("{QR_LOGIN_PREFIX}/{id}/exchange");
        let reply = self
            .http()
            .expect_json("POST", &path, Some(&body))
            .map_err(|err| classify(&err))?;

        let access_token = reply["access_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if access_token.is_empty() {
            return Err(WxlikeError::unexpected(
                "qr_login_exchange 成功但未返回 access_token；不伪造登录态",
            ));
        }
        let refresh_token = reply["refresh_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let user_id = reply["user_id"].as_str().unwrap_or_default().to_string();
        let session = SessionInfo {
            user_id: user_id.clone(),
            server: self.base.clone(),
            signed_in: true,
        };
        // 与 identity_login_verify 完全同一条本地凭据存储：内存 token + cache meta。
        self.set_token(Some(access_token.clone()));
        if !user_id.is_empty() {
            self.set_my_id(&user_id)?;
        }
        self.cache.set_meta("token", &access_token)?;
        if !refresh_token.is_empty() {
            self.cache.set_meta("refresh_token", &refresh_token)?;
        }
        self.set_online(true);

        Ok(FfiQrExchangeResult {
            session,
            access_token,
            refresh_token,
            expires_at: reply["expires_at"].as_i64().unwrap_or(0),
            audience: reply["audience"].as_str().unwrap_or_default().to_string(),
            user_id,
            sid: reply["sid"].as_str().unwrap_or_default().to_string(),
            raw_json: reply.to_string(),
        })
    }
}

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
