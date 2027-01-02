//! FFI 薄适配层：401 续期的 HTTP 发送、内存/DB 落盘与 Condvar 等待。
//!
//! 单飞协调、leader 所有权、会话代数（epoch）、会话变更状态转换与失败清理全部下沉到
//! 共享内核 [`wxlike_client_core::refresh_kernel`]（纯状态机，与 HTTP/磁盘/时钟解耦）。
//! 本文件只保留：
//! - 发 `POST /api/sessions/refresh`（[`WxlikeClient::perform_refresh`]）；
//! - 把内核结果回灌内存槽 / 清会话（[`WxlikeClient::apply_refresh_outcome`]）；
//! - 用 Condvar 把内核同步 `join` 包成 follower 等待（[`WxlikeClient::wait_refresh`]）；
//! - 会话变更的内存/DB 副作用（[`WxlikeClient::commit_session_change`]）。
//!
//! 语义与 Android `SessionRefreshCoordinator` 对齐：
//! - 并发调用只有一个 leader 真正打 `POST /api/sessions/refresh`，其余跟随者等同一结果；
//! - 轮换响应损坏（`Rotated`）在宽限期内按策略重试，耗尽后按临时不可用处理、不踢登录；
//! - 服务端明确拒绝（401 / `REFRESH_INVALID`）返回 `logout_required` 并清本地内存凭证。

use std::panic::AssertUnwindSafe;
use std::sync::Condvar;
use std::time::{Duration, Instant};

use wxlike_client_core::refresh_kernel::{
    decide_refresh, rotate_tokens, RefreshOutcome, RefreshPolicy, RefreshReply, RefreshTicket,
    RotatedCredential, RotatedRetry, SessionChangeReceipt, SessionKernel, SessionMutation,
};

use super::panic_guard::catch_result;
use super::*;
use crate::types::SessionRefreshResult;

/// 等待 leader 完成续期的上限：两次 10s HTTP 超时 + 重试等待，略留余量。
const REFRESH_WAIT: Duration = Duration::from_secs(25);
/// leader 租约上限（毫秒）：follower 等待超时后据此回收卡死的 Active 槽。
const REFRESH_WAIT_MS: i64 = 25_000;

/// 会话变更动作 [`SessionMutation`] 与中止原因文案统一定义在共享内核
/// `wxlike_client_core::refresh_kernel`（纯状态机）；FFI 只在
/// [`WxlikeClient::commit_session_change`] 中落地内存/DB 副作用。
///
/// 续期单飞的 FFI 薄适配：内核状态机 + 本端 Condvar 等待与串行锁。
pub(crate) struct RefreshFlight {
    /// 纯状态机内核（单飞协调 + 会话代数 + leader 所有权）。
    kernel: SessionKernel,
    /// FFI 侧串行锁：保护内存凭证槽、SQLite/发件箱提交与 Condvar 等待。
    gate: Mutex<()>,
    /// leader 完成/中止时唤醒等待中的 follower。
    done: Condvar,
}

impl RefreshFlight {
    /// 创建薄适配：默认续期策略 + 一把串行锁 + 一个条件变量。
    pub(crate) fn new() -> Self {
        Self {
            kernel: SessionKernel::new(RefreshPolicy::default()),
            gate: Mutex::new(()),
            done: Condvar::new(),
        }
    }

    /// 暴露内核状态机（follower 等待、租约回收、重试决策等）。
    pub(crate) fn kernel(&self) -> &SessionKernel {
        &self.kernel
    }

    /// 入场：内核 `begin_refresh` 原子完成单飞判定与 leader 所有权登记。
    fn begin(&self, now_ms: i64) -> RefreshTicket {
        let _guard = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        self.kernel.begin_refresh(now_ms)
    }

    /// 供 logout / 会话变更临界区持有同一把 `gate`：epoch 推进 + 续期中止 + 凭证写入/清理
    /// 必须与 leader 写回（[`WxlikeClient::apply_refresh_outcome`]）互斥。
    pub(crate) fn gate_lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 测试专用：调用方必须已持有 `gate`，委托内核释放当前 Active 轮次并唤醒所有
    /// follower；无 id 围栏，属权威收敛（生产路径走 `begin_session_change_locked`）。
    #[cfg(test)]
    pub(crate) fn abort_active_locked(&self, reason: &str) {
        let outcome = RefreshOutcome::Unavailable {
            reason: reason.to_string(),
        };
        // abort_active 返回 None 表示当前无 Active 轮次（已 complete/expire），
        // 属幂等收敛而非 IO/DB/加解密错误；Drop/登出路径无法 `?` 传播，故显式 match。
        match self.kernel.abort_active(outcome) {
            Some(_) => { /* 已释放卡死轮次，下方统一 notify_all */ }
            None => { /* 无 Active 轮次，幂等无操作 */ }
        }
        self.done.notify_all();
    }

    /// 旧 leader guard 迟到 drop：内核按 id 围栏判定，仅当本 guard 仍持有所有权时释放，
    /// 绝不能误中止已接管的 Leader(2)（issue #653 问题6）。
    fn abort_leader(&self, id: u64, reason: &str) {
        let _guard = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let outcome = RefreshOutcome::Unavailable {
            reason: reason.to_string(),
        };
        if self.kernel.abort_leader(id, outcome).is_some() {
            self.done.notify_all();
        }
    }

    /// follower 等待超时后的租约回收；调用方必须已持有 `gate`
    /// （`wait_refresh` 的 condvar guard）。回收成功时内核同步清掉 leader 所有权。
    fn expire_active_locked(&self, now_ms: i64, lease_ms: i64) -> Option<RefreshOutcome> {
        let expired = self.kernel.expire_active(now_ms, lease_ms);
        if expired.is_some() {
            self.done.notify_all();
        }
        expired
    }

    /// 会话变更临界区入口：内核完成 epoch+1 与在途续期中止，FFI 随后落地内存/DB 副作用。
    /// 调用方必须已持有 `gate`（见 [`RefreshFlight::gate_lock`]）。
    pub(crate) fn begin_session_change_locked(
        &self,
        change: &SessionMutation,
    ) -> SessionChangeReceipt {
        let receipt = self.kernel.begin_session_change(change);
        self.done.notify_all();
        receipt
    }
}

fn outcome_message(outcome: &RefreshOutcome) -> String {
    match outcome {
        RefreshOutcome::Refreshed { .. } => String::new(),
        RefreshOutcome::RefreshedUnpersisted { reason, .. }
        | RefreshOutcome::InjectionFailed { reason, .. }
        | RefreshOutcome::Unavailable { reason }
        | RefreshOutcome::Failed { reason } => reason.clone(),
    }
}

#[uniffi::export]
impl WxlikeClient {
    /// 用本地 refresh_token 静默续期并回灌内存凭证（单飞 + 轮换状态机）。
    ///
    /// 返回的 `SessionRefreshResult`：
    /// * `refreshed=true`：新 access/refresh 已写入 `WxlikeClient` 内存槽，
    ///   壳侧经既有 `session_token()` / `session_refresh_token()` / `session_expires_at()` 读取并加密落盘；
    /// * `retryable=true`：瞬态失败（网络/5xx/轮换响应损坏重试耗尽），凭证保留，稍后重试；
    /// * `logout_required=true`：服务端明确拒绝（401/`REFRESH_INVALID`），或本地无可用
    ///   refresh_token（冷启动仅恢复 access / 旧密文 v1 无 refresh），本地内存凭证已清空，壳侧应降级登录。
    ///
    /// 本地无可用 refresh_token 时不发 HTTP（无票可换），以 `Ok(SessionRefreshResult{logout_required=true})`
    /// 返回并清空三槽；其余结构化失败同样以 `Ok(SessionRefreshResult)` 返回，不跨 FFI 抛 Err。
    pub fn refresh_session(&self) -> Result<SessionRefreshResult, WxlikeError> {
        catch_result(|| {
            let ticket = self.refresh.begin(Self::now_ms());
            match ticket {
                RefreshTicket::Leader(id) => {
                    // RAII 守卫必须在读取 refresh_token **之前**构造并携带本轮 id：
                    // 任何提前 return / panic 都按 id 精确释放自己的 Active 槽，
                    // 且旧 leader 的迟到 drop 不会误中止已接管的 Leader(2)（issue #653 问题6）。
                    let mut guard = LeaderFlightGuard {
                        flight: &self.refresh,
                        id,
                        completed: false,
                    };
                    // 入场时捕获会话代数；写回内存前在 gate 内复核，登出并发时丢弃结果。
                    let epoch = self.session_epoch();
                    // 必须在取得 leader 资格**之后**才读最新 refresh_token：
                    // 若在 begin 前读取，并发线程可能已轮换并覆盖内存槽，本线程拿旧票
                    // 重放会被服务端判定重放并撤销整条刷新链。
                    let Some(current_refresh) = self.read_usable_refresh() else {
                        // 本地无可用 refresh（冷启动仅恢复 access / 旧密文 v1 无 refresh）：
                        // 无票可换，不发 HTTP；按明确拒绝同口径经 apply 清三槽并返回
                        // logout_required，壳侧据此降级登录，避免过期 access 反复 401 重试。
                        let outcome = RefreshOutcome::Failed {
                            reason: "本地缺少 refresh_token，无法静默续期".to_string(),
                        };
                        let result = self.apply_refresh_outcome(id, outcome.clone(), epoch);
                        guard.completed = true;
                        self.publish_leader_outcome(id, outcome);
                        return Ok(result);
                    };
                    // catch_unwind：perform_refresh 内任何 panic 都转成 Unavailable，
                    // 不允许穿过 FFI 或让单飞槽卡死。
                    let outcome = match std::panic::catch_unwind(AssertUnwindSafe(|| {
                        self.perform_refresh(&current_refresh)
                    })) {
                        Ok(outcome) => outcome,
                        Err(panic) => {
                            let detail = panic
                                .downcast_ref::<&str>()
                                .map(|text| (*text).to_string())
                                .or_else(|| panic.downcast_ref::<String>().cloned())
                                .unwrap_or_else(|| "未知 panic".to_string());
                            RefreshOutcome::Unavailable {
                                reason: format!("续期执行 panic：{detail}"),
                            }
                        }
                    };
                    // 只有 leader 写回内存；先写内存再发布结果，follower 被唤醒时
                    // 读到的就是新凭证，避免 follower 先返回、leader 后写的竞态。
                    let result = self.apply_refresh_outcome(id, outcome.clone(), epoch);
                    guard.completed = true;
                    self.publish_leader_outcome(id, outcome);
                    Ok(result)
                }
                RefreshTicket::Follower(_) => {
                    let outcome = self.wait_refresh(&ticket);
                    // follower 不写内存（多 follower 并发覆盖会用旧派生值回灌），
                    // 只把 leader 的结果映射成返回值；令牌由 leader 统一落槽。
                    Ok(self.map_outcome(outcome))
                }
            }
        })
    }
}

/// leader 轮次的 RAII 守卫：未显式 `complete` 就 drop 时按 id 强制中止本轮。
struct LeaderFlightGuard<'a> {
    flight: &'a RefreshFlight,
    /// 本守卫对应的 leader 轮次 id；drop 时只释放自己的 id。
    id: u64,
    completed: bool,
}

impl Drop for LeaderFlightGuard<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        // 按 id 围栏：旧 leader 的迟到 drop 只能清自己的轮次；
        // 若 Leader(2) 已接管（内核 leader_id != Some(id)），不得误中止新会话。
        self.flight
            .abort_leader(self.id, "leader 续期异常终止，已释放单飞槽");
    }
}

impl WxlikeClient {
    fn wait_refresh(&self, ticket: &RefreshTicket) -> RefreshOutcome {
        let deadline = Instant::now() + REFRESH_WAIT;
        let mut guard = self.refresh.gate_lock();
        loop {
            if let Some(outcome) = self.refresh.kernel().join(ticket) {
                return outcome;
            }
            let now = Instant::now();
            if now >= deadline {
                // 租约超时：回收可能卡死的 Active 槽并唤醒其他 follower，
                // 避免 leader 线程异常后整轮永久占用单飞位。此处 guard 仍持有 gate，
                // 走 expire_active_locked（不再重复加锁），并同步清 FFI 所有权。
                self.refresh
                    .expire_active_locked(Self::now_ms(), REFRESH_WAIT_MS);
                self.refresh.done.notify_all();
                return RefreshOutcome::Unavailable {
                    reason: "等待续期结果超时".to_string(),
                };
            }
            let (next, _) = self
                .refresh
                .done
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(PoisonError::into_inner);
            guard = next;
        }
    }

    /// 读取当前内存中的可用 refresh_token（空串/含 CR/LF 视为缺失）。
    fn read_usable_refresh(&self) -> Option<String> {
        self.refresh_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|token| usable_token(token))
    }

    /// leader 完成本轮：内核按所有权围栏登记结果，FFI 唤醒全部 follower（调用方须已写回内存）。
    fn publish_leader_outcome(&self, id: u64, outcome: RefreshOutcome) {
        let _guard = self.refresh.gate_lock();
        // 内核 id 围栏：只有当前仍持有该 leader 所有权的轮次才能 complete；
        // 过期 / 被新 leader 接管 / 已被 logout 中止的旧 leader 不得覆盖新轮次状态。
        if self.refresh.kernel().complete_leader(id, outcome).is_some() {
            self.refresh.done.notify_all();
        }
    }

    /// 当前会话代数（内核 [`SessionKernel`] 持有）；供 connect 回执围栏与测试读取。
    pub(super) fn session_epoch(&self) -> u64 {
        self.refresh.kernel().epoch()
    }

    /// 把续期结果纯映射成对外返回值（不写内存）；follower 与 leader 共用。
    fn map_outcome(&self, outcome: RefreshOutcome) -> SessionRefreshResult {
        SessionRefreshResult {
            refreshed: outcome.carries_credential(),
            retryable: outcome.is_retryable(),
            logout_required: outcome.requires_logout(),
            error: outcome_message(&outcome),
        }
    }

    fn perform_refresh(&self, refresh_token: &str) -> RefreshOutcome {
        let body = json!({ "refresh_token": refresh_token });
        let mut attempt: u32 = 0;
        loop {
            // 公开端点：不带 Authorization（access 已过期/被拒），只放 refresh_token 在 body。
            let http = Http::new(self.base.clone());
            let reply = match http.json("POST", "/api/sessions/refresh", Some(&body)) {
                Ok((status, value)) => decide_refresh(status, &value),
                Err(err) => {
                    return RefreshOutcome::Unavailable {
                        reason: format!("续期请求失败：{err}"),
                    }
                }
            };
            match reply {
                RefreshReply::Rotated { reason } => {
                    match self.refresh.kernel().should_retry_rotated(attempt) {
                        RotatedRetry::Retry { delay_ms } => {
                            attempt = attempt.saturating_add(1);
                            std::thread::sleep(Duration::from_millis(delay_ms));
                        }
                        RotatedRetry::GiveUp => {
                            return RefreshOutcome::from_reply(RefreshReply::Rotated { reason })
                        }
                    }
                }
                other => return RefreshOutcome::from_reply(other),
            }
        }
    }

    fn apply_refresh_outcome(
        &self,
        id: u64,
        outcome: RefreshOutcome,
        epoch: u64,
    ) -> SessionRefreshResult {
        // 与所有会话变更入口共用同一把 refresh.gate：epoch 复核 + 内存写回在同一临界区，
        // 杜绝"检查 epoch 后、写回前"被登录/登出/set_token/clear_token 插入的竞态。
        let _gate = self.refresh.gate_lock();
        self.apply_refresh_outcome_locked(id, outcome, epoch)
    }

    /// 调用方必须已持有 `refresh.gate`（见 [`RefreshFlight::gate_lock`]）。
    /// epoch/leader 所有权复核与内存写回在同一临界区内完成；本方法不再加 gate，
    /// 避免 std::sync::Mutex 不可重入导致同线程二次 lock 自死锁。
    fn apply_refresh_outcome_locked(
        &self,
        id: u64,
        outcome: RefreshOutcome,
        epoch: u64,
    ) -> SessionRefreshResult {
        // 双围栏统一在内核判定：
        // 1) 会话代数：入场后代数已推进说明发生了登录/登出/set_token/clear_token，
        //    旧续期结果不得写回内存（否则旧 access/refresh 复活，下一个账号可能拿到上一个账号的票）；
        // 2) leader 所有权：过期 / 被新 leader 接管的旧轮次不得覆写或清空 Leader(2) 的新会话。
        if let Err(reject) = self.refresh.kernel().check_writeback(id, epoch) {
            return SessionRefreshResult {
                refreshed: false,
                retryable: false,
                logout_required: false,
                error: reject.reason().to_string(),
            };
        }
        if let RefreshOutcome::Refreshed {
            access_token,
            refresh_token,
            expires_at_ms,
        } = &outcome
        {
            let current = RotatedCredential::new(
                self.token().unwrap_or_default(),
                self.refresh_token
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
                    .unwrap_or_default(),
                self.expires_at_ms
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .unwrap_or(0),
            );
            // 服务端回包缺 expires_at 时保留旧值；新 refresh 是轮换后的唯一有效值，整体覆盖。
            let rotated = rotate_tokens(&current, access_token, refresh_token, *expires_at_ms);
            self.set_token_memory(Some(rotated.access_token));
            self.set_refresh_token_memory(if rotated.refresh_token.is_empty() {
                None
            } else {
                Some(rotated.refresh_token)
            });
            self.set_expires_at_memory(if rotated.expires_at_ms > 0 {
                Some(rotated.expires_at_ms)
            } else {
                None
            });
            // 注入 OS 密钥端口时自动覆盖落盘轮换后的新三元组；失败只记录原因不阻断内存会话。
            self.persist_session_secret_locked();
        }
        if outcome.requires_logout() {
            // 服务端明确拒绝：与 clear_token 同口径清 access/refresh/expires 并置离线。
            self.clear_access_credentials_locked();
            self.delete_session_secret_locked();
        }
        self.map_outcome(outcome)
    }

    /// 所有会话变更入口的唯一状态机：整个变更（含可失败的 SQLite/发件箱 IO）都在同一把
    /// `refresh.gate` 临界区内串行完成，保证 Login/Logout/set_token/clear_token 对
    /// 内存字段与本地 DB 的提交线性化，杜绝"Login 的 meta 写在 gate 外、Logout 的 wipe
    /// 也在 gate 外"导致的交错半提交（DB 已清空但内存已登录，或反之）。
    ///
    /// HTTP 仍在锁外（各 FFI 入口先发请求、拿到回执后再调本方法）。
    /// 本方法**不得**在已持 gate 的路径上调用（会二次 lock 同一把
    /// `std::sync::Mutex` 自死锁）；已持 gate 时走 [`Self::commit_session_change_locked`]。
    pub(super) fn commit_session_change(&self, change: SessionMutation) -> Result<(), WxlikeError> {
        let _gate = self.refresh.gate_lock();
        self.commit_session_change_locked(&change)
    }

    /// 调用方必须已持有 `self.refresh.gate`。本方法不再加 gate，避免
    /// std::sync::Mutex 不可重入导致的同线程二次加锁自死锁。
    ///
    /// 锁序（单向，无反向加锁环）：gate → token/refresh/expires/my_id/wake 字段锁、
    /// gate → send_sessions 写屏障（outbox 清理）、gate → cache/outbox 内部连接锁。
    /// 发送路径先持 send_sessions 读屏障、再拿按任务发送闸，全程不获取 gate；
    /// 故 gate→写屏障不会与发送路径形成死锁环。
    pub(super) fn commit_session_change_locked(
        &self,
        change: &SessionMutation,
    ) -> Result<(), WxlikeError> {
        // 1) 内核状态转换：会话代数 +1，并按变更类型中止在途续期、唤醒 follower
        //    （begin_session_change_locked 内部 notify_all）。旧 leader 写回前会复核 epoch/所有权。
        let _receipt = self.refresh.begin_session_change_locked(change);
        // 2) 凭证写入/清理 + 关联 DB/队列清理：全部在同一临界区内完成，锁外不先写部分 session 字段。
        match change {
            SessionMutation::Login {
                access,
                refresh,
                expires_at_ms,
                user_id,
            } => {
                // 先做可失败的 SQLite 持久化（仍在 gate 内）：失败则不写内存，错误上抛不吞。
                if let Some(uid) = user_id {
                    self.cache.set_meta("user_id", uid)?;
                }
                // 内存凭证四件套 + 在线状态在同一临界区内提交。
                self.write_login_credentials_locked(
                    access,
                    refresh.clone(),
                    *expires_at_ms,
                    user_id.as_deref(),
                );
                self.persist_session_secret_locked();
            }
            SessionMutation::InjectAccess { access } => {
                // 既有 set_token 语义：仅覆盖 access；refresh/expires/my_id/online 不动。
                self.set_token_memory(Some(access.clone()));
            }
            SessionMutation::InjectRestored {
                access,
                refresh,
                expires_at_ms,
            } => {
                // 冷启动从壳侧加密存储恢复完整凭证：写 access/refresh/expires 三槽，
                // 不置在线、不动 my_id（在线由后续 connect/业务请求决定）；
                // epoch+1 与在途 refresh 中止已由 begin_session_change_locked 完成。
                self.set_token_memory(Some(access.clone()));
                self.set_refresh_token_memory(refresh.clone());
                self.set_expires_at_memory(*expires_at_ms);
                self.persist_session_secret_locked();
            }
            SessionMutation::ClearAccess => {
                // 与登出同口径中止在途 refresh；清掉不应残留的 refresh/expires/online，
                // 但审慎保留 my_id（clear_token 既有契约不清身份，session() 仍以 token 判定 signed_in）。
                self.clear_access_credentials_locked();
                self.delete_session_secret_locked();
            }
            SessionMutation::Logout => {
                // 3a) 内存凭证 + my_id 先清（与 leader 写回 apply_refresh_outcome 互斥）。
                self.clear_access_credentials_locked();
                self.set_my_id_memory("");
                // 3b) 本地 DB 与发件箱清理收敛进同一临界区：与 Login 的 set_meta 被 gate 串行，
                // 不会出现"wipe 之后 Login 才提交内存"或"Login 写 meta 后被 wipe 删掉"的交错。
                self.cache.wipe()?;
                // 持会话写屏障全量清空：等待在飞发送/补发结束并挡住新发送，
                // 避免 clear_all 与发送并发；不同会话的正常发送只持读屏障可并发。
                let _sending = self
                    .send_sessions
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                self.outbox
                    .clear_all()
                    .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
                // 3c) 保持既有契约：cache.wipe 清空 meta 后显式写回空 user_id
                // （等价原 logout 尾部 set_my_id("") 的落盘部分；此处直接写 cache，
                // 不再调用 set_my_id，避免在已持 my_id 字段锁语义下重复加锁）。
                self.cache.set_meta("user_id", "")?;
                self.delete_session_secret_locked();
            }
        }
        Ok(())
    }

    /// 调用方必须已持有 `refresh.gate`：原子写登录凭证（access/refresh/expires/my_id）并置在线。
    fn write_login_credentials_locked(
        &self,
        access: &str,
        refresh: Option<String>,
        expires_at_ms: Option<i64>,
        user_id: Option<&str>,
    ) {
        self.set_token_memory(Some(access.to_string()));
        self.set_refresh_token_memory(refresh);
        self.set_expires_at_memory(expires_at_ms);
        if let Some(uid) = user_id {
            self.set_my_id_memory(uid);
        }
        self.set_online(true);
    }

    /// 调用方必须已持有 `refresh.gate`：清 access/refresh/expires 三槽并置离线；
    /// 不动 my_id（clear_token 与 refresh 被拒降级共用此收敛）。
    fn clear_access_credentials_locked(&self) {
        self.set_token_memory(None);
        self.set_refresh_token_memory(None);
        self.set_expires_at_memory(None);
        self.set_online(false);
    }
}

#[cfg(test)]
mod tests;
