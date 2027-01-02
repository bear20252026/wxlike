//! 不进 uniffi 绑定的内部动作：HTTP、凭据、队列状态、发送与缓存读取。

use super::*;
use wxlike_client_core::refresh_kernel::SessionMutation;

/// 不进绑定的内部动作：拼 HTTP、读凭据、写队列状态。
impl WxlikeClient {
    pub(super) fn now_ms() -> i64 {
        wxlike_core::types::now_ms() as i64
    }

    pub(super) fn http(&self) -> Http {
        let mut http = Http::new(self.base.clone());
        http.token = self
            .token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        http
    }

    pub(super) fn executor(&self) -> Executor {
        Executor::new(self.http(), self.policy.clone())
    }

    pub(super) fn my_id(&self) -> String {
        self.my_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 稳定设备 id：首次启动生成并写入本地 meta，跨重启复用；仅用于 v3 连接认领，
    /// 不是身份凭据（身份仍只由 token 解析）。
    pub(super) fn device_id(&self) -> String {
        if let Ok(Some(existing)) = self.cache.meta("device_id") {
            if !existing.trim().is_empty() {
                return existing;
            }
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let generated = format!("ffi-{}-{nanos:x}", std::process::id());
        let _ = self.cache.set_meta("device_id", &generated);
        generated
    }

    /// 仅更新进程内 access token 槽（**不写盘**）。导出面的 `set_token`/`clear_token`
    /// 与登录/登出流程都走这里；issue #514 P0-1/P0-2：token 只留内存。
    pub(super) fn set_token_memory(&self, token: Option<String>) {
        *self.token.lock().unwrap_or_else(PoisonError::into_inner) = token;
    }

    /// 仅更新进程内 refresh_token 槽（**不写盘**，P0-2）。
    pub(super) fn set_refresh_token_memory(&self, token: Option<String>) {
        *self
            .refresh_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = token;
    }

    /// 仅更新进程内 access 过期时间槽（**不写盘**，P0-2）。
    pub(super) fn set_expires_at_memory(&self, expires_at_ms: Option<i64>) {
        *self
            .expires_at_ms
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = expires_at_ms;
    }

    pub(super) fn token(&self) -> Option<String> {
        self.token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 仅更新进程内 my_id 内存槽（**不写盘**）。登录/登出提交在 `refresh.gate` 临界区内
    /// 统一写内存；SQLite meta 由 [`WxlikeClient::commit_session_change`] 在同一临界区内
    /// 持久化，避免跨入口交错导致 DB 与内存不一致。
    pub(super) fn set_my_id_memory(&self, user_id: &str) {
        *self.my_id.lock().unwrap_or_else(PoisonError::into_inner) = user_id.to_string();
    }

    /// 持久化并提交 my_id：**先写 SQLite meta，成功后再写内存槽**，避免落盘失败时
    /// 内存已半写（部分失败）。调用方须已在 `refresh.gate` 临界区内（connect 身份复核），
    /// 或本身就是会话变更状态机的一部分；本方法不重复加 gate。
    pub(super) fn set_my_id(&self, user_id: &str) -> Result<(), WxlikeError> {
        self.cache.set_meta("user_id", user_id)?;
        self.set_my_id_memory(user_id);
        Ok(())
    }

    pub(super) fn set_online(&self, online: bool) {
        self.online.store(online, Ordering::SeqCst);
        // 状态一变就跳一拍：断网要立刻降到空闲节拍，恢复要立刻开始补发
        let _ = self
            .wake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
    }

    pub(super) fn note_pump_error(&self, message: &str) {
        *self
            .pump_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = message.to_string();
    }

    pub(super) fn clear_pump_error(&self) {
        self.pump_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// `register` / `login` 的同一条路。它们不在命令 catalog 里：那是 agent 能力表，
    /// 而建立凭据是客户端自己的动作。仍然由 Rust 发——Kotlin/Swift 壳全程碰不到 token。
    pub(super) fn credentials(
        &self,
        name: &str,
        password: &str,
        login: bool,
    ) -> Result<SessionInfo, WxlikeError> {
        let path = if login { "/api/login" } else { "/api/register" };
        let reply = self
            .http()
            .expect_json(
                "POST",
                path,
                Some(&json!({ "name": name, "password": password })),
            )
            .map_err(|err| classify(&err))?;
        let user_id = reply["user_id"].as_str().unwrap_or_default();
        let token = reply["token"].as_str().unwrap_or_default();
        // 密码登录 / 注册走平台 /api/login、/api/register，auth_reply 会签发 refresh_token
        // （Option，签发失败时缺省）；这里与 QR/短信同范式捕获进进程内存字段（P0-2 不落盘），
        // 壳侧经 session_refresh_token() 取走并加密落 AndroidKeyStore。
        let refresh_token = reply["refresh_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if user_id.is_empty() || !usable_token(token) {
            return Err(WxlikeError::unexpected(format!(
                "{path} 回来的凭据不完整或不可用（user_id / token 缺一个）"
            )));
        }
        // 密码/注册 auth_reply 当前不回 expires_at；best-effort 捕获进内存，缺失时壳侧按未知过期处理。
        let expires_at = reply["expires_at"].as_i64().unwrap_or(0);
        // 统一状态机：refresh.gate 临界区内 epoch+1、中止在途 refresh、原子完成
        // user_id SQLite 持久化 + access/refresh/expires/my_id 内存写并置在线；
        // 整个提交与登出/清除互斥，杜绝交错半提交。issue #514 P0-2：凭证只留内存，不写 SQLite。
        self.commit_session_change(SessionMutation::Login {
            access: token.to_string(),
            refresh: if refresh_token.is_empty() {
                None
            } else {
                Some(refresh_token)
            },
            expires_at_ms: if expires_at > 0 {
                Some(expires_at)
            } else {
                None
            },
            user_id: Some(user_id.to_string()),
        })?;
        Ok(SessionInfo {
            user_id: user_id.to_string(),
            server: self.base.clone(),
            signed_in: true,
        })
    }

    /// 每个会话还有几条没发出去。
    pub(super) fn pending_by_conv(&self) -> Result<HashMap<String, i64>, WxlikeError> {
        let mut map: HashMap<String, i64> = HashMap::new();
        for task in self.scan_pending()? {
            *map.entry(task.conv_id).or_insert(0) += 1;
        }
        Ok(map)
    }

    pub(super) fn scan_pending(&self) -> Result<Vec<OutboxTask>, WxlikeError> {
        self.outbox
            .due(DUE_ALL, QUEUE_SCAN)
            .map_err(|e| WxlikeError::unexpected(e.to_string()))
    }

    pub(super) fn failed_tasks(&self) -> Result<Vec<OutboxTask>, WxlikeError> {
        self.outbox
            .failed(QUEUE_SCAN)
            .map_err(|e| WxlikeError::unexpected(e.to_string()))
    }

    /// 只负责"发一次"，不碰队列状态——这样 `Outbox::flush_with` 能直接把它当 sender 用。
    ///
    /// 幂等键就是 `task_id`：服务端用它派生 `msg_id`，所以重试同一个任务
    /// 不会产生第二条消息。
    pub(super) fn try_send(&self, task: &OutboxTask) -> Result<String, SendFailure> {
        // 文本/图片/回复统一走 `msg.send` 执行器：`crates/client` 修复后的
        // `build_send_body` 严格按服务端 `SendBody` 白名单构造 body
        // （text/kind/media_id/quote_of/idempotency_key），缺 media_id 的图片
        // 会在执行器本地被 `MEDIA_ID_REQUIRED` 判永久失败，不会静默降级成文本。
        //
        // 幂等 payload 准备（补 conv / 补 idempotency_key=task_id）由共享端侧内核
        // `outbox_kernel::prepare_send_payload` 统一实现，与桌面端共用同一条语义：
        // 重试（含 pump 补发与重启恢复）始终复用同一个 key，服务端据此派生
        // msg_id 去重，不产生第二条消息。
        let params = prepare_send_payload(&task.payload, &task.task_id, &task.conv_id)
            .map_err(|err| SendFailure::permanent(err.to_string()))?;
        match self.executor().run("msg.send", &params) {
            Ok(reply) => Ok(reply["msg_id"].as_str().unwrap_or_default().to_string()),
            // 用构造器而不是字面量：`SendFailure` 以后再加字段（比如 `throttled`），
            // 这里不会再因为少一个字段而编译不过。
            Err(err) => Err(if classify(&err).retryable() {
                SendFailure::retryable(err)
            } else {
                SendFailure::permanent(err)
            }),
        }
    }

    /// 成功路径：队列状态与本地缓存各自记账，失败只进 notes。
    pub(super) fn complete_sent(&self, task: &OutboxTask, msg_id: String) -> SendOutcome {
        let mut notes: Vec<String> = Vec::new();
        if let Err(err) = self.outbox.mark_sent(&task.task_id) {
            // 下一轮会用同一个幂等键重发，服务端返回第一次的结果，
            // 所以"重复发"在这里是安全的，"看不见失败"才危险。
            notes.push(format!("已发送但队列状态没写成 sent（会幂等重发）: {err}"));
        }
        let mut row = message_of(task, &self.my_id());
        row.msg_id = msg_id.clone();
        if let Err(err) = self.cache.put_sent(&row) {
            notes.push(format!("已发送但本地缓存没写上: {err}"));
        }
        SendOutcome {
            task_id: task.task_id.clone(),
            state: OutboxState::Sent,
            msg_id,
            error: notes.join("; "),
        }
    }

    /// 失败路径：可重试的写退避，不可重试的直接判死；写不进去也进 notes。
    pub(super) fn complete_failure(&self, task: &OutboxTask, failure: SendFailure) -> SendOutcome {
        let mut notes: Vec<String> = Vec::new();
        let state = if failure.retryable {
            match self
                .outbox
                .record_failure(&task.task_id, &failure.message, Self::now_ms())
            {
                // None = 退避次数用尽，队列自己已经标成 failed
                Ok(None) => OutboxState::Failed,
                Ok(Some(_)) => OutboxState::Pending,
                Err(err) => {
                    notes.push(format!("退避状态没写上: {err}"));
                    OutboxState::Pending
                }
            }
        } else {
            if let Err(err) = self.outbox.mark_failed(&task.task_id, &failure.message) {
                notes.push(format!("失败状态没写上: {err}"));
            }
            OutboxState::Failed
        };
        notes.insert(0, failure.message);
        SendOutcome {
            task_id: task.task_id.clone(),
            state,
            msg_id: String::new(),
            error: notes.join("; "),
        }
    }

    /// 发一条并落地：成功 → `sent` + 本地占位行；失败 → 按错误语义决定重试还是判死。
    ///
    /// 队列状态写不进去时不咽下去，把它拼进 `error`：那条消息**已经**在服务端了，
    /// UI 必须同时知道"发出去了"和"本地状态没落上"。
    /// 跑一轮补发：整轮持会话读锁（防止跨登出清空），每条任务只拿自己的
    /// 发送闸。任务正被用户发送/另一轮补发占用时按本地限流返回，结束本轮
    /// 且不记失败次数——下一轮再试，绝不基于过期 `due()` 快照重复发送。
    pub(super) fn flush_session(
        &self,
    ) -> anyhow::Result<wxlike_client_core::outbox_kernel::FlushReport> {
        let _session = self.begin_send();
        self.outbox
            .flush_with_limiter(Self::now_ms(), FLUSH_BATCH, &self.avalanche, |task| {
                let flight = self.send_flight(&task.task_id);
                let Ok(_flight) = flight.try_lock() else {
                    return Err(SendFailure::throttled("task already in flight"));
                };
                match self.try_send(task) {
                    Ok(msg_id) => {
                        // flush_with 在 Ok 后会自行 mark_sent；这里必须补本地渲染
                        // 缓存占位行（complete_sent 内 mark_sent 幂等），否则补发
                        // 成功的消息只改了队列状态、缓存里没有，UI 看不到已发送。
                        self.complete_sent(task, msg_id);
                        Ok(())
                    }
                    Err(failure) => Err(failure),
                }
            })
    }

    pub(super) fn send_now(&self, task: &OutboxTask) -> SendOutcome {
        match self.try_send(task) {
            Ok(msg_id) => self.complete_sent(task, msg_id),
            Err(failure) => self.complete_failure(task, failure),
        }
    }

    /// `conversations` 的内部辅助，放在普通 impl 里避免被 uniffi 导出。
    pub(super) fn conversations_from_remote(
        &self,
        value: &Value,
        pending: &HashMap<String, i64>,
    ) -> Result<ConversationList, WxlikeError> {
        let conversations: Vec<ConversationRow> = value
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|item| conversation_row(item, pending))
            .collect();
        self.cache.put_conversations(&conversations)?;
        Ok(ConversationList {
            conversations,
            from_cache: false,
        })
    }

    pub(super) fn conversations_from_cache(
        &self,
        pending: &HashMap<String, i64>,
        err: &str,
    ) -> Result<ConversationList, WxlikeError> {
        let classified = classify(err);
        if !classified.retryable() {
            return Err(classified);
        }
        self.set_online(false);
        let mut conversations = self.cache.conversations(&self.my_id())?;
        for row in &mut conversations {
            row.pending = *pending.get(&row.conv).unwrap_or(&0);
        }
        Ok(ConversationList {
            conversations,
            from_cache: true,
        })
    }
}
