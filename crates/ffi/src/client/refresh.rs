//! 401 续期：单飞状态机与令牌轮换统一在共享内核，FFI 只做 HTTP 与内存回灌。
//!
//! 语义与 Android `SessionRefreshCoordinator` 对齐：
//! - 并发调用只有一个 leader 真正打 `POST /api/sessions/refresh`，其余跟随者等同一结果；
//! - 轮换响应损坏（`Rotated`）在宽限期内按策略重试，耗尽后按临时不可用处理、不踢登录；
//! - 服务端明确拒绝（401 / `REFRESH_INVALID`）返回 `logout_required` 并清本地内存凭证。

use std::panic::AssertUnwindSafe;
use std::sync::Condvar;
use std::time::{Duration, Instant};

use wxlike_client_core::refresh_kernel::{
    decide_refresh, rotate_tokens, RefreshCoordinator, RefreshOutcome, RefreshPolicy, RefreshReply,
    RefreshTicket, RotatedCredential, RotatedRetry,
};

use super::panic_guard::catch_result;
use super::*;
use crate::types::SessionRefreshResult;

/// 等待 leader 完成续期的上限：两次 10s HTTP 超时 + 重试等待，略留余量。
const REFRESH_WAIT: Duration = Duration::from_secs(25);
/// leader 租约上限（毫秒）：follower 等待超时后据此回收卡死的 Active 槽。
const REFRESH_WAIT_MS: i64 = 25_000;

/// 会话变更动作：所有会改变"当前登录会话"的入口（密码/注册、短信 verify、QR exchange、
/// 壳侧 token 注入/清除、登出）统一收敛到 [`WxlikeClient::commit_session_change`]，
/// 在同一把 `refresh.gate` 临界区内原子完成 epoch 递增、在途 refresh 中止与凭证写入/清理。
///
/// 各变体严格保留既有字段语义（access/refresh/expires/my_id/online）：
/// - [`SessionMutation::Login`]：登录/重登成功，写 access/refresh/expires/my_id 并置在线；
/// - [`SessionMutation::InjectAccess`]：`set_token` 仅覆盖 access，不动 refresh/expires/my_id/online；
/// - [`SessionMutation::ClearAccess`]：`clear_token` 清 access/refresh/expires 并置离线，审慎保留 my_id；
/// - [`SessionMutation::Logout`]：登出，清 access/refresh/expires/my_id 并置离线。
pub(super) enum SessionMutation {
    /// 登录/重登（密码/注册、短信 verify、QR exchange 成功提交后）。
    Login {
        /// 新 access token（已校验非空/无 CR/LF）。
        access: String,
        /// 新 refresh token；服务端未签发时为 `None`。
        refresh: Option<String>,
        /// access 过期时间（毫秒）；未知为 `None`。
        expires_at_ms: Option<i64>,
        /// 用户 id；短信/QR 可能不回传，`None` 表示不动 my_id 内存槽。
        user_id: Option<String>,
    },
    /// 壳侧注入 access token（`set_token`）：只写 access 槽。
    InjectAccess {
        /// 注入的 access token。
        access: String,
    },
    /// 清除 access（`clear_token`）：同时中止在途 refresh、清 refresh/expires/online。
    ClearAccess,
    /// 登出（`logout`）：清 access/refresh/expires/my_id 并置离线。
    Logout,
}

impl SessionMutation {
    /// 中止在途 refresh 时使用的原因文案（供 follower 诊断，不含任何令牌）。
    fn abort_reason(&self) -> &'static str {
        match self {
            SessionMutation::Login { .. } => "新会话登录成功，旧续期中止",
            SessionMutation::InjectAccess { .. } => "access token 被注入/替换，旧续期中止",
            SessionMutation::ClearAccess => "access token 被清除，旧续期中止",
            SessionMutation::Logout => "已登出，续期中止",
        }
    }
}

/// 续期单飞协调器：共享内核状态机 + 本端 Condvar 等待。
pub(crate) struct RefreshFlight {
    coordinator: RefreshCoordinator,
    gate: Mutex<()>,
    done: Condvar,
    /// FFI 层当前持有所有权的 leader 轮次 id。
    ///
    /// 内核 `RefreshCoordinator` 自身按 Active id 围栏 `complete`，但 FFI 层
    /// 写回内存（`apply_refresh_outcome`）发生在 `complete` 之前；这里在同一把
    /// `gate` 下额外登记所有权，使过期/被接管的旧 leader 无法覆写或清空新会话，
    /// 也让 `LeaderFlightGuard::drop` 能按 id 精确释放自己的轮次（issue #653 问题6）。
    active_leader_id: std::sync::atomic::AtomicU64,
}

impl RefreshFlight {
    pub(crate) fn new() -> Self {
        Self {
            coordinator: RefreshCoordinator::new(RefreshPolicy::default()),
            gate: Mutex::new(()),
            done: Condvar::new(),
            active_leader_id: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// 当前 leader 轮次 id；0 为无主。所有调用方都已在 `gate` 临界区内，
    /// 用原子存储仅为在 `&self` 方法（Condvar/guard）中保持可变性。
    fn active_id(&self) -> Option<u64> {
        let id = self
            .active_leader_id
            .load(std::sync::atomic::Ordering::SeqCst);
        (id != 0).then_some(id)
    }

    fn set_active(&self, id: Option<u64>) {
        self.active_leader_id
            .store(id.unwrap_or(0), std::sync::atomic::Ordering::SeqCst);
    }

    /// 入场：内核 `begin` 与 FFI 所有权登记在同一把 `gate` 下原子完成。
    fn begin(&self, now_ms: i64) -> RefreshTicket {
        let _guard = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let ticket = self.coordinator.begin(now_ms);
        if let RefreshTicket::Leader(id) = ticket {
            self.set_active(Some(id));
        }
        ticket
    }

    /// 供 logout 临界区持有同一把 `gate`：epoch 推进 + 续期中止 + 凭据内存清空
    /// 必须与 leader 写回（[`WxlikeClient::apply_refresh_outcome`]）互斥。
    pub(crate) fn gate_lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 调用方必须已持有 `gate`（logout 临界区 / guard drop 已加锁）。
    /// 释放当前 Active 轮次并唤醒所有 follower；无 id 围栏，属权威收敛。
    pub(crate) fn abort_active_locked(&self, reason: &str) {
        self.set_active(None);
        let outcome = RefreshOutcome::Unavailable {
            reason: reason.to_string(),
        };
        // abort_active 返回 None 表示当前无 Active 轮次（已 complete/expire），
        // 属幂等收敛而非 IO/DB/加解密错误；Drop/登出路径无法 `?` 传播，故显式 match。
        match self.coordinator.abort_active(outcome) {
            Some(_) => { /* 已释放卡死轮次，下方统一 notify_all */ }
            None => { /* 无 Active 轮次，幂等无操作 */ }
        }
        self.done.notify_all();
    }

    /// 旧 leader guard 迟到 drop：仅当本 guard 仍持有该 id 所有权时才释放，
    /// 绝不能误中止已接管的 Leader(2)（issue #653 问题6）。
    fn abort_leader(&self, id: u64, reason: &str) {
        let _guard = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        if self.active_id() != Some(id) {
            return;
        }
        self.abort_active_locked(reason);
    }

    /// follower 等待超时后的租约回收；调用方必须已持有 `gate`
    /// （`wait_refresh` 的 condvar guard）。回收成功时清掉 FFI 所有权登记。
    fn expire_active_locked(&self, now_ms: i64, lease_ms: i64) -> Option<RefreshOutcome> {
        let expired = self.coordinator.expire_active(now_ms, lease_ms);
        if expired.is_some() {
            self.set_active(None);
        }
        expired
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
    /// * `logout_required=true`：服务端明确拒绝（401/`REFRESH_INVALID`），本地内存凭证已清空，壳侧应降级登录。
    ///
    /// 前置条件缺失（未登录/无 refresh_token）直接返回 `WxlikeError::unauthorized`。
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
                    // 必须在取得 leader 资格**之后**才读最新 refresh_token：
                    // 若在 begin 前读取，并发线程可能已轮换并覆盖内存槽，本线程拿旧票
                    // 重放会被服务端判定重放并撤销整条刷新链。
                    let Some(current_refresh) = self.read_usable_refresh() else {
                        let outcome = RefreshOutcome::Failed {
                            reason: "本地缺少 refresh_token，无法静默续期".to_string(),
                        };
                        self.publish_leader_outcome(id, outcome.clone());
                        guard.completed = true;
                        return Ok(self.map_outcome(outcome));
                    };
                    // 入场时捕获会话代数；写回内存前在 gate 内复核，登出并发时丢弃结果。
                    let epoch = self.session_epoch.load(Ordering::SeqCst);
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
        // 若 Leader(2) 已接管（active_leader_id != Some(id)），不得误中止新会话。
        self.flight
            .abort_leader(self.id, "leader 续期异常终止，已释放单飞槽");
    }
}

impl WxlikeClient {
    fn wait_refresh(&self, ticket: &RefreshTicket) -> RefreshOutcome {
        let deadline = Instant::now() + REFRESH_WAIT;
        let mut guard = self
            .refresh
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(outcome) = self.refresh.coordinator.join(ticket) {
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

    /// leader 完成本轮：登记结果并唤醒全部 follower（调用方须已写回内存）。
    fn publish_leader_outcome(&self, id: u64, outcome: RefreshOutcome) {
        let _guard = self
            .refresh
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // id 围栏：只有当前仍持有该 leader 所有权的轮次才能 complete；
        // 过期 / 被新 leader 接管 / 已被 logout 中止的旧 leader 不得覆盖新轮次状态。
        if self.refresh.active_id() != Some(id) {
            return;
        }
        if self
            .refresh
            .coordinator
            .complete(RefreshTicket::Leader(id), outcome)
            .is_some()
        {
            self.refresh.set_active(None);
        }
        self.refresh.done.notify_all();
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
                    match self.refresh.coordinator.should_retry_rotated(attempt) {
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
        // 围栏 1（会话代数）：入场后代数已推进说明发生了登录/登出/set_token/clear_token，
        // 旧续期结果不得写回内存（否则旧 access/refresh 复活，下一个账号可能拿到上一个账号的票）。
        if self.session_epoch.load(Ordering::SeqCst) != epoch {
            return SessionRefreshResult {
                refreshed: false,
                retryable: false,
                logout_required: false,
                error: "会话已变更，丢弃过期续期结果".to_string(),
            };
        }
        // 围栏 2（leader 所有权）：过期 / 被新 leader 接管的旧轮次不得覆写或清空
        // Leader(2) 的新会话；只有当前 active id 匹配的 leader 才允许写回。
        if self.refresh.active_id() != Some(id) {
            return SessionRefreshResult {
                refreshed: false,
                retryable: false,
                logout_required: false,
                error: "续期轮次已过期或被新的 leader 接管，丢弃旧结果".to_string(),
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
        }
        if outcome.requires_logout() {
            // 服务端明确拒绝：与 clear_token 同口径清 access/refresh/expires 并置离线。
            self.clear_access_credentials_locked();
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
    /// gate → send_lock（outbox 清理）、gate → cache/outbox 内部连接锁。发送路径持有
    /// send_lock 时不获取 gate，故 gate→send_lock 不会与发送路径形成死锁环。
    fn commit_session_change_locked(&self, change: &SessionMutation) -> Result<(), WxlikeError> {
        // 1) 会话代数 +1：在途 refresh leader 写回前会复核 epoch，旧票不得复活/覆盖。
        self.session_epoch.fetch_add(1, Ordering::SeqCst);
        // 2) 中止在途续期单飞并唤醒 follower（abort_active_locked 内部 notify_all）。
        self.refresh.abort_active_locked(change.abort_reason());
        // 3) 凭证写入/清理 + 关联 DB/队列清理：全部在同一临界区内完成，锁外不先写部分 session 字段。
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
            }
            SessionMutation::InjectAccess { access } => {
                // 既有 set_token 语义：仅覆盖 access；refresh/expires/my_id/online 不动。
                self.set_token_memory(Some(access.clone()));
            }
            SessionMutation::ClearAccess => {
                // 与登出同口径中止在途 refresh；清掉不应残留的 refresh/expires/online，
                // 但审慎保留 my_id（clear_token 既有契约不清身份，session() 仍以 token 判定 signed_in）。
                self.clear_access_credentials_locked();
            }
            SessionMutation::Logout => {
                // 3a) 内存凭证 + my_id 先清（与 leader 写回 apply_refresh_outcome 互斥）。
                self.clear_access_credentials_locked();
                self.set_my_id_memory("");
                // 3b) 本地 DB 与发件箱清理收敛进同一临界区：与 Login 的 set_meta 被 gate 串行，
                // 不会出现"wipe 之后 Login 才提交内存"或"Login 写 meta 后被 wipe 删掉"的交错。
                self.cache.wipe()?;
                // 持发送锁全量清空：与补发/用户发送互斥，避免 clear_all 与发送并发。
                let _sending = self
                    .send_lock
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                self.outbox
                    .clear_all()
                    .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
                // 3c) 保持既有契约：cache.wipe 清空 meta 后显式写回空 user_id
                // （等价原 logout 尾部 set_my_id("") 的落盘部分；此处直接写 cache，
                // 不再调用 set_my_id，避免在已持 my_id 字段锁语义下重复加锁）。
                self.cache.set_meta("user_id", "")?;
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
mod issue653_refresh_fence {
    //! issue #653 问题6：续期 leader 所有权 / guard / epoch 必须按 id 围栏并持同一把锁。
    use super::*;

    fn new_client(tag: &str) -> (tempfile::TempDir, Arc<WxlikeClient>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join(format!("{tag}.db"));
        // 不发真实 HTTP：构造器只做本地清理/打开库与启动补发线程（online=false 不发请求）。
        let client = WxlikeClient::new("http://127.0.0.1:1".to_string(), db.display().to_string())
            .expect("new client");
        (dir, client)
    }

    fn leader_id(flight: &RefreshFlight, now_ms: i64) -> u64 {
        match flight.begin(now_ms) {
            RefreshTicket::Leader(id) => id,
            other => panic!("期望 Leader 票，实际 {other:?}"),
        }
    }

    #[test]
    fn stale_leader_guard_drop_does_not_abort_new_leader() {
        let flight = RefreshFlight::new();
        let id1 = leader_id(&flight, 1_000);
        assert_eq!(id1, 1);

        // Leader(1) 被 follower 租约超时回收（持 gate 调 locked 版本）。
        {
            let _g = flight.gate_lock();
            let expired = flight.expire_active_locked(26_000, REFRESH_WAIT_MS);
            assert!(expired.is_some(), "超过租约应回收 Active 轮次");
        }
        // Leader(2) 接管。
        let id2 = leader_id(&flight, 27_000);
        assert_eq!(id2, 2);
        assert!(flight.coordinator.in_flight());

        // 旧 Leader(1) 的 guard 迟到 drop：不得误中止 Leader(2)。
        let stale_guard = LeaderFlightGuard {
            flight: &flight,
            id: id1,
            completed: false,
        };
        drop(stale_guard);

        assert!(
            flight.coordinator.in_flight(),
            "旧 leader guard 不得中止已接管的 Leader(2)"
        );
        assert_eq!(flight.active_id(), Some(id2));
    }

    #[test]
    fn current_leader_guard_drop_releases_its_own_round() {
        let flight = RefreshFlight::new();
        let id = leader_id(&flight, 1_000);
        assert!(flight.coordinator.in_flight());

        let guard = LeaderFlightGuard {
            flight: &flight,
            id,
            completed: false,
        };
        drop(guard);

        assert!(
            !flight.coordinator.in_flight(),
            "当前 leader guard drop 应释放自己的轮次"
        );
        assert_eq!(flight.active_id(), None);
    }

    #[test]
    fn stale_leader_outcome_cannot_overwrite_or_clear_new_session() {
        let (_dir, client) = new_client("stale");
        // 当前所有权属于 Leader(2)。
        {
            let _g = client.refresh.gate_lock();
            client.refresh.set_active(Some(2));
        }
        client.set_token_memory(Some("new-access-2".to_string()));
        client.set_refresh_token_memory(Some("new-refresh-2".to_string()));
        client.set_expires_at_memory(Some(9_999));
        let epoch = client.session_epoch.load(Ordering::SeqCst);

        // 旧 Leader(1) 带回 Refreshed（试图覆写）。
        let refreshed = RefreshOutcome::Refreshed {
            access_token: "old-access-1".to_string(),
            refresh_token: "old-refresh-1".to_string(),
            expires_at_ms: 1,
        };
        let result = client.apply_refresh_outcome(1, refreshed, epoch);
        assert!(
            !result.refreshed,
            "过期 leader 的 Refreshed 必须被 id 围栏拒绝"
        );
        assert_eq!(client.token().as_deref(), Some("new-access-2"));
        assert_eq!(
            client.session_refresh_token().as_deref(),
            Some("new-refresh-2")
        );
        assert_eq!(client.session_expires_at(), Some(9_999));

        // 旧 Leader(1) 带回 Failed（试图清空新会话）。
        let failed = RefreshOutcome::Failed {
            reason: "invalid".to_string(),
        };
        let result = client.apply_refresh_outcome(1, failed, epoch);
        assert!(
            !result.logout_required,
            "过期 leader 的 Failed 不得触发清会话"
        );
        assert_eq!(client.token().as_deref(), Some("new-access-2"));
        assert_eq!(
            client.session_refresh_token().as_deref(),
            Some("new-refresh-2")
        );
    }

    #[test]
    fn epoch_advance_rejects_late_leader_writeback() {
        let (_dir, client) = new_client("epoch");
        let epoch = client.session_epoch.load(Ordering::SeqCst);
        {
            let _g = client.refresh.gate_lock();
            client.refresh.set_active(Some(1));
        }

        // logout 持同一 gate 推进 epoch、中止续期并清空内存。
        {
            let _g = client.refresh.gate_lock();
            client.session_epoch.fetch_add(1, Ordering::SeqCst);
            client.refresh.abort_active_locked("已登出，续期中止");
            client.set_token_memory(None);
            client.set_refresh_token_memory(None);
            client.set_expires_at_memory(None);
        }

        let late = RefreshOutcome::Refreshed {
            access_token: "late-access".to_string(),
            refresh_token: "late-refresh".to_string(),
            expires_at_ms: 1,
        };
        let result = client.apply_refresh_outcome(1, late, epoch);
        assert!(!result.refreshed, "登出后旧 epoch 的写回必须被拒绝");
        assert_eq!(client.token(), None);
        assert_eq!(client.session_refresh_token(), None);
        assert_eq!(client.session_expires_at(), None);
    }

    #[test]
    fn current_leader_writeback_updates_memory() {
        let (_dir, client) = new_client("happy");
        let epoch = client.session_epoch.load(Ordering::SeqCst);
        {
            let _g = client.refresh.gate_lock();
            client.refresh.set_active(Some(7));
        }
        let outcome = RefreshOutcome::Refreshed {
            access_token: "a7".to_string(),
            refresh_token: "r7".to_string(),
            expires_at_ms: 12_345,
        };
        let result = client.apply_refresh_outcome(7, outcome, epoch);
        assert!(
            result.refreshed,
            "当前 leader + 匹配 epoch 的正常写回应放行"
        );
        assert_eq!(client.token().as_deref(), Some("a7"));
        assert_eq!(client.session_refresh_token().as_deref(), Some("r7"));
        assert_eq!(client.session_expires_at(), Some(12_345));
    }

    // ------------------------------------------------------------
    // issue #653 残余项 3：所有会话变更入口必须走同一状态机，
    // 在 refresh.gate 临界区内 epoch+1 / abort / 凭证原子提交。
    // 以下用例默认 `cargo test` 可跑：不发真实网络（回环夹具或纯内存状态机）。

    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    /// 最小本机回环 HTTP 服务：对任意请求回固定 200 JSON（不访问真实网络）。
    struct LoopbackServer {
        addr: std::net::SocketAddr,
        stop: Arc<std::sync::atomic::AtomicBool>,
    }

    impl LoopbackServer {
        fn start(body: &'static str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let addr = listener.local_addr().expect("local addr");
            listener.set_nonblocking(true).expect("nonblocking");
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stop_thread = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("ffi-653-loopback".to_string())
                .spawn(move || {
                    while !stop_thread.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                                let mut buf = [0u8; 4096];
                                let mut request = Vec::new();
                                loop {
                                    match stream.read(&mut buf) {
                                        Ok(0) => break,
                                        Ok(n) => {
                                            request.extend_from_slice(&buf[..n]);
                                            if request.windows(4).any(|w| w == b"\r\n\r\n") {
                                                break;
                                            }
                                        }
                                        Err(_) => break,
                                    }
                                }
                                let response = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                                     Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                let _ = stream.write_all(response.as_bytes());
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            Err(_) => break,
                        }
                    }
                })
                .expect("spawn loopback server");
            Self { addr, stop }
        }

        fn url(&self) -> String {
            format!("http://{}", self.addr)
        }
    }

    impl Drop for LoopbackServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // 唤醒阻塞在 accept 上的线程（非阻塞模式下保险连一次）。
            let _ = TcpStream::connect(self.addr);
        }
    }

    fn new_loopback_client(
        tag: &str,
        body: &'static str,
    ) -> (LoopbackServer, tempfile::TempDir, Arc<WxlikeClient>) {
        let server = LoopbackServer::start(body);
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join(format!("{tag}.db"));
        let client = WxlikeClient::new(server.url(), db.display().to_string()).expect("new client");
        (server, dir, client)
    }

    /// 播种一个已登录会话（走统一 Login 提交，避免直接写槽绕过状态机）。
    fn seed_session(client: &WxlikeClient, access: &str, refresh: &str, expires: i64, uid: &str) {
        client
            .commit_session_change(SessionMutation::Login {
                access: access.to_string(),
                refresh: Some(refresh.to_string()),
                expires_at_ms: Some(expires),
                user_id: Some(uid.to_string()),
            })
            .expect("seed login commit");
    }

    /// 模拟 leader 已入场、正在发 HTTP：内核 + FFI 所有权置为 Active，返回 (leader id, 入场时 epoch)。
    fn inflight_leader(client: &WxlikeClient, now_ms: i64) -> (u64, u64) {
        let id = leader_id(&client.refresh, now_ms);
        let epoch = client.session_epoch.load(Ordering::SeqCst);
        (id, epoch)
    }

    /// 旧 leader 迟到带回 Refreshed：必须被 epoch/id 围栏拒绝，且不得覆盖新会话。
    fn assert_stale_refresh_rejected(
        client: &WxlikeClient,
        id: u64,
        epoch: u64,
        expected_access: &str,
        expected_refresh: &str,
    ) {
        let late = RefreshOutcome::Refreshed {
            access_token: "late-old-access".to_string(),
            refresh_token: "late-old-refresh".to_string(),
            expires_at_ms: 1,
        };
        let result = client.apply_refresh_outcome(id, late, epoch);
        assert!(!result.refreshed, "旧 epoch/旧轮次的 Refreshed 必须被拒");
        assert_eq!(client.token().as_deref(), Some(expected_access));
        assert_eq!(
            client.session_refresh_token().as_deref(),
            Some(expected_refresh)
        );

        // 旧 leader 带回 Failed 也不得清空新会话（不复活、不踢登出）。
        let failed = RefreshOutcome::Failed {
            reason: "stale-invalid".to_string(),
        };
        let result = client.apply_refresh_outcome(id, failed, epoch);
        assert!(
            !result.logout_required,
            "旧 leader 的 Failed 不得触发清会话"
        );
        assert_eq!(client.token().as_deref(), Some(expected_access));
        assert_eq!(
            client.session_refresh_token().as_deref(),
            Some(expected_refresh)
        );
    }

    #[test]
    fn set_token_invalidates_inflight_refresh_and_keeps_new_access() {
        let (_dir, client) = new_client("set-token-race");
        seed_session(&client, "cur-access", "cur-refresh", 5_000, "u1");
        let (id, epoch) = inflight_leader(&client, 1_000);

        // 壳侧注入新 access（冷启动恢复/换票）：epoch+1、中止在途 refresh。
        client
            .set_token("new-injected-access".to_string())
            .expect("set_token");
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch + 1);

        // 旧 leader 写回被拒；set_token 既有语义：只覆盖 access，不动 refresh/expires/my_id。
        assert_stale_refresh_rejected(&client, id, epoch, "new-injected-access", "cur-refresh");
        assert_eq!(client.session_expires_at(), Some(5_000));
        assert_eq!(client.my_id(), "u1");
    }

    #[test]
    fn clear_token_aborts_refresh_and_clears_residual_session() {
        let (_dir, client) = new_client("clear-token-race");
        seed_session(&client, "cur-access", "cur-refresh", 5_000, "u1");
        assert!(client.online.load(Ordering::SeqCst), "播种后应在线");
        let (id, epoch) = inflight_leader(&client, 1_000);

        client.clear_token().expect("clear_token");
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch + 1);
        assert_eq!(client.token(), None);
        assert_eq!(
            client.session_refresh_token(),
            None,
            "clear_token 必须清掉残留 refresh"
        );
        assert_eq!(
            client.session_expires_at(),
            None,
            "clear_token 必须清掉残留 expires"
        );
        assert!(
            !client.online.load(Ordering::SeqCst),
            "clear_token 必须置离线"
        );
        assert_eq!(
            client.my_id(),
            "u1",
            "审慎保留 my_id（clear_token 既有契约）"
        );

        // 旧 leader 的 Refreshed/Failed 都不得复活已清除会话。
        let late = RefreshOutcome::Refreshed {
            access_token: "late-a".to_string(),
            refresh_token: "late-r".to_string(),
            expires_at_ms: 1,
        };
        let result = client.apply_refresh_outcome(id, late, epoch);
        assert!(!result.refreshed);
        assert_eq!(client.token(), None);
        assert_eq!(client.session_refresh_token(), None);
        assert_eq!(client.session_expires_at(), None);
        assert!(!client.online.load(Ordering::SeqCst));

        let failed = RefreshOutcome::Failed {
            reason: "x".to_string(),
        };
        let result = client.apply_refresh_outcome(id, failed, epoch);
        assert!(!result.logout_required);
        assert_eq!(client.token(), None);
    }

    #[test]
    fn login_commit_rejects_stale_refresh_and_keeps_new_credentials() {
        let (_dir, client) = new_client("login-race");
        seed_session(&client, "old-access", "old-refresh", 1_000, "old-user");
        let (id, epoch) = inflight_leader(&client, 1_000);

        // 短信 verify / QR exchange / 密码登录成功后都走同一个 Login 提交。
        client
            .commit_session_change(SessionMutation::Login {
                access: "new-access".to_string(),
                refresh: Some("new-refresh".to_string()),
                expires_at_ms: Some(9_999),
                user_id: Some("new-user".to_string()),
            })
            .expect("login commit");
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch + 1);

        assert_stale_refresh_rejected(&client, id, epoch, "new-access", "new-refresh");
        assert_eq!(client.session_expires_at(), Some(9_999));
        assert_eq!(client.my_id(), "new-user");
        assert!(client.online.load(Ordering::SeqCst), "登录提交应置在线");
    }

    const SMS_BODY: &str = r#"{"access_token":"sms-access-1","refresh_token":"sms-refresh-1","expires_at":1893456000000,"user_id":"sms-user"}"#;
    const QR_BODY: &str = r#"{"access_token":"qr-access-1","refresh_token":"qr-refresh-1","expires_at":1893456000000,"user_id":"qr-user","audience":"app","sid":"sid-1"}"#;

    #[test]
    fn sms_verify_submit_invalidates_inflight_refresh() {
        let (server, _dir, client) = new_loopback_client("sms-race", SMS_BODY);
        seed_session(&client, "old-access", "old-refresh", 1_000, "old-user");
        let (id, epoch) = inflight_leader(&client, 1_000);

        // 真实 FFI 入口（loopback 回固定 JSON，不发真实网络）：短信校验成功提交。
        let session = client
            .identity_login_verify(
                "challenge-1".to_string(),
                "123456".to_string(),
                String::new(),
                String::new(),
            )
            .expect("sms verify");
        assert!(session.signed_in);
        assert_eq!(client.token().as_deref(), Some("sms-access-1"));
        assert_eq!(
            client.session_refresh_token().as_deref(),
            Some("sms-refresh-1")
        );
        assert_eq!(client.my_id(), "sms-user");

        // 在途旧 refresh leader 迟到写回必须被拒，新短信会话不被覆盖/复活。
        assert_stale_refresh_rejected(&client, id, epoch, "sms-access-1", "sms-refresh-1");
        drop(client);
        drop(server);
    }

    #[test]
    fn qr_exchange_submit_invalidates_inflight_refresh() {
        let (server, _dir, client) = new_loopback_client("qr-race", QR_BODY);
        seed_session(&client, "old-access", "old-refresh", 1_000, "old-user");
        let (id, epoch) = inflight_leader(&client, 1_000);

        // 真实 FFI 入口（loopback）：QR 兑换成功提交。
        let exchanged = client
            .qr_login_exchange(
                "qr-id-1".to_string(),
                "a".repeat(43),
                "device-1234".to_string(),
                "android".to_string(),
                "test-agent".to_string(),
            )
            .expect("qr exchange");
        assert_eq!(exchanged.access_token, "qr-access-1");
        assert_eq!(client.token().as_deref(), Some("qr-access-1"));
        assert_eq!(
            client.session_refresh_token().as_deref(),
            Some("qr-refresh-1")
        );
        assert_eq!(client.my_id(), "qr-user");

        assert_stale_refresh_rejected(&client, id, epoch, "qr-access-1", "qr-refresh-1");
        drop(client);
        drop(server);
    }

    #[test]
    fn logout_then_relogin_keeps_stale_leader_fenced() {
        let (_dir, client) = new_client("relogin-fence");
        seed_session(&client, "a1", "r1", 1_000, "u1");
        let (old_id, old_epoch) = inflight_leader(&client, 1_000);

        // 登出：epoch+1、中止在途 refresh、清空全部凭证与 my_id。
        client.logout().expect("logout");
        let after_logout = client.session_epoch.load(Ordering::SeqCst);
        assert_eq!(after_logout, old_epoch + 1);
        assert_eq!(client.token(), None);
        assert_eq!(client.session_refresh_token(), None);
        assert_eq!(client.session_expires_at(), None);
        assert_eq!(client.my_id(), "");
        assert!(!client.online.load(Ordering::SeqCst));

        // 重登：再 +1，建立全新会话。
        seed_session(&client, "a2", "r2", 2_000, "u2");
        let after_relogin = client.session_epoch.load(Ordering::SeqCst);
        assert_eq!(after_relogin, after_logout + 1);

        // 旧 leader（登出前捕获的 epoch）迟到写回必须被拒，不得复活旧会话。
        let late = RefreshOutcome::Refreshed {
            access_token: "old-a".to_string(),
            refresh_token: "old-r".to_string(),
            expires_at_ms: 1,
        };
        let result = client.apply_refresh_outcome(old_id, late, old_epoch);
        assert!(!result.refreshed);
        assert_eq!(client.token().as_deref(), Some("a2"));
        assert_eq!(client.session_refresh_token().as_deref(), Some("r2"));
        assert_eq!(client.my_id(), "u2");

        // 旧 leader 的 Failed 也不得清空重登后的新会话。
        let failed = RefreshOutcome::Failed {
            reason: "stale".to_string(),
        };
        let result = client.apply_refresh_outcome(old_id, failed, old_epoch);
        assert!(!result.logout_required);
        assert_eq!(client.token().as_deref(), Some("a2"));
    }

    #[test]
    fn all_session_entries_advance_epoch_monotonically() {
        let (_dir, client) = new_client("epoch-mono");
        let mut epoch = client.session_epoch.load(Ordering::SeqCst);

        client.set_token("t1".to_string()).expect("set_token");
        epoch += 1;
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch);

        client
            .commit_session_change(SessionMutation::Login {
                access: "a".to_string(),
                refresh: None,
                expires_at_ms: None,
                user_id: None,
            })
            .expect("login");
        epoch += 1;
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch);

        client.clear_token().expect("clear_token");
        epoch += 1;
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch);

        client.logout().expect("logout");
        epoch += 1;
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch);

        // 登出后再登录，代数继续单调递增。
        client
            .commit_session_change(SessionMutation::Login {
                access: "a2".to_string(),
                refresh: None,
                expires_at_ms: None,
                user_id: None,
            })
            .expect("login2");
        epoch += 1;
        assert_eq!(client.session_epoch.load(Ordering::SeqCst), epoch);
    }

    #[test]
    fn session_change_abort_wakes_waiting_follower() {
        let (_dir, client) = new_client("follower-wake");
        let leader_ticket = client.refresh.begin(1_000);
        assert!(matches!(leader_ticket, RefreshTicket::Leader(1)));
        let follower_ticket = client.refresh.begin(1_001);
        assert!(matches!(follower_ticket, RefreshTicket::Follower(1)));

        let (tx, rx) = std::sync::mpsc::channel::<RefreshOutcome>();
        let follower_client = Arc::clone(&client);
        let ticket = follower_ticket;
        let handle = std::thread::spawn(move || {
            let outcome = follower_client.wait_refresh(&ticket);
            let _ = tx.send(outcome);
        });
        // 等 follower 进入 condvar 等待；即使 abort 先到，join 也会直接返回 Done，断言同样成立。
        std::thread::sleep(Duration::from_millis(50));

        // clear_token 走统一状态机：abort_active_locked + notify_all 唤醒 follower。
        client
            .clear_token()
            .expect("clear_token aborts active leader");
        let outcome = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("follower 必须被 abort 唤醒");
        assert!(
            matches!(outcome, RefreshOutcome::Unavailable { .. }),
            "follower 应收到 abort 的 Unavailable，实际 {outcome:?}"
        );
        handle.join().expect("follower 线程正常结束");
        assert!(
            !client.refresh.coordinator.in_flight(),
            "abort 后单飞槽应释放"
        );
    }

    #[test]
    fn login_commit_persists_user_id_and_memory_together() {
        let (_dir, client) = new_client("login-db");
        client
            .commit_session_change(SessionMutation::Login {
                access: "a1".to_string(),
                refresh: Some("r1".to_string()),
                expires_at_ms: Some(123),
                user_id: Some("u1".to_string()),
            })
            .expect("login commit");

        // 内存与 DB 在同一 gate 临界区内提交，必须同时可见。
        assert_eq!(client.token().as_deref(), Some("a1"));
        assert_eq!(client.session_refresh_token().as_deref(), Some("r1"));
        assert_eq!(client.session_expires_at(), Some(123));
        assert_eq!(client.my_id(), "u1");
        assert!(client.online.load(Ordering::SeqCst));
        assert_eq!(
            client.cache.meta("user_id").expect("read user_id meta"),
            Some("u1".to_string())
        );
    }

    #[test]
    fn logout_clears_memory_and_db_atomically() {
        let (_dir, client) = new_client("logout-db");
        seed_session(&client, "a1", "r1", 123, "u1");
        assert_eq!(
            client.cache.meta("user_id").expect("read meta"),
            Some("u1".to_string())
        );

        client.logout().expect("logout");

        // 内存会话字段全部清空。
        assert_eq!(client.token(), None);
        assert_eq!(client.session_refresh_token(), None);
        assert_eq!(client.session_expires_at(), None);
        assert_eq!(client.my_id(), "");
        assert!(!client.online.load(Ordering::SeqCst));
        // cache.wipe 清空 meta 后，logout 在同一临界区显式写回空串（既有契约）。
        assert_eq!(
            client
                .cache
                .meta("user_id")
                .expect("read meta after logout"),
            Some(String::new()),
            "登出后 DB user_id 必须为空串，不得残留上一账号"
        );
    }

    #[test]
    fn login_logout_concurrent_interleaving_keeps_db_and_memory_consistent() {
        // 复现复审缺口：Login 的 user_id 持久化与 Logout 的 cache.wipe/outbox 清理
        // 曾分处 gate 外，可交错成"DB 已清空但内存已登录"。现在全部在同一 gate 临界区，
        // 多线程并发 login/logout 后，最终内存态与 DB meta 必须一致（无半提交）。
        let (_dir, client) = new_client("login-logout-race");
        let barrier = Arc::new(std::sync::Barrier::new(4));
        let mut handles = Vec::new();
        for t in 0..4u32 {
            let client = Arc::clone(&client);
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                for i in 0..25u32 {
                    if (i + t) % 2 == 0 {
                        client
                            .commit_session_change(SessionMutation::Login {
                                access: format!("a-{t}-{i}"),
                                refresh: Some(format!("r-{t}-{i}")),
                                expires_at_ms: Some(1_000 + i as i64),
                                user_id: Some(format!("u-{t}")),
                            })
                            .expect("concurrent login commit");
                    } else {
                        client.logout().expect("concurrent logout");
                    }
                }
            }));
        }
        for handle in handles {
            handle.join().expect("worker thread 正常结束");
        }

        // 所有线程 join 后无并发变更，最终态必须满足 DB↔内存一致不变量。
        let token = client.token();
        let my_id = client.my_id();
        let meta = client.cache.meta("user_id").expect("read user_id meta");
        let online = client.online.load(Ordering::SeqCst);
        match token {
            Some(access) => {
                assert!(!access.is_empty(), "登录态 access 不得为空");
                assert!(!my_id.is_empty(), "登录态 my_id 必须非空");
                assert_eq!(
                    meta.as_deref(),
                    Some(my_id.as_str()),
                    "登录态 DB user_id 必须与内存 my_id 一致（不得被并发 logout wipe 后残留/错位）"
                );
                assert!(online, "登录态应在线");
                assert!(client.session_refresh_token().is_some());
                assert!(client.session_expires_at().is_some());
            }
            None => {
                assert_eq!(my_id, "", "登出态 my_id 必须清空");
                assert_eq!(
                    meta.as_deref(),
                    Some(""),
                    "登出态 DB user_id 必须为空串（wipe 后写空），不得残留登录态"
                );
                assert!(!online, "登出态应离线");
                assert_eq!(client.session_refresh_token(), None);
                assert_eq!(client.session_expires_at(), None);
            }
        }
    }
}
