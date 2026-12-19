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

/// 续期单飞协调器：共享内核状态机 + 本端 Condvar 等待。
pub(crate) struct RefreshFlight {
    coordinator: RefreshCoordinator,
    gate: Mutex<()>,
    done: Condvar,
}

impl RefreshFlight {
    pub(crate) fn new() -> Self {
        Self {
            coordinator: RefreshCoordinator::new(RefreshPolicy::default()),
            gate: Mutex::new(()),
            done: Condvar::new(),
        }
    }

    /// 登出 / 异常终止：释放可能卡在 `Active` 的续期轮次并唤醒所有 follower。
    ///
    /// leader 线程若已死（panic 被 catch、HTTP 栈异常），不会再调 `complete`，
    /// 这里由 `logout()` 主动收敛单飞槽，避免后续续期永远拿到 Follower 干等。
    pub(crate) fn abort_active(&self, reason: &str) {
        let _guard = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let outcome = RefreshOutcome::Unavailable {
            reason: reason.to_string(),
        };
        let _ = self.coordinator.abort_active(outcome);
        self.done.notify_all();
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
            let ticket = self.refresh.coordinator.begin(Self::now_ms());
            match ticket {
                RefreshTicket::Leader(id) => {
                    // 必须在取得 leader 资格**之后**才读最新 refresh_token：
                    // 若在 begin 前读取，并发线程可能已轮换并覆盖内存槽，本线程拿旧票
                    // 重放会被服务端判定重放并撤销整条刷新链。
                    let Some(current_refresh) = self.read_usable_refresh() else {
                        let outcome = RefreshOutcome::Failed {
                            reason: "本地缺少 refresh_token，无法静默续期".to_string(),
                        };
                        self.publish_leader_outcome(id, outcome.clone());
                        return Ok(self.map_outcome(outcome));
                    };
                    // 入场时捕获会话代数；写回内存前复核，登出并发时丢弃结果。
                    let epoch = self.session_epoch.load(Ordering::SeqCst);
                    // RAII 守卫：panic / 提前 return 时也释放 Active 槽并唤醒 follower，
                    // 避免 leader 异常终止后整轮永久卡在 Active（后续全部等 25s 超时）。
                    let mut guard = LeaderFlightGuard {
                        flight: &self.refresh,
                        completed: false,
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
                    let result = self.apply_refresh_outcome(outcome.clone(), epoch);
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

/// leader 轮次的 RAII 守卫：未显式 `complete` 就 drop 时强制中止本轮。
struct LeaderFlightGuard<'a> {
    flight: &'a RefreshFlight,
    completed: bool,
}

impl Drop for LeaderFlightGuard<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        let _guard = self
            .flight
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let outcome = RefreshOutcome::Unavailable {
            reason: "leader 续期异常终止，已释放单飞槽".to_string(),
        };
        let _ = self.flight.coordinator.abort_active(outcome);
        self.flight.done.notify_all();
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
                // 避免 leader 线程异常后整轮永久占用单飞位。
                let _ = self
                    .refresh
                    .coordinator
                    .expire_active(Self::now_ms(), REFRESH_WAIT_MS);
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
        let _ = self
            .refresh
            .coordinator
            .complete(RefreshTicket::Leader(id), outcome);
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

    fn apply_refresh_outcome(&self, outcome: RefreshOutcome, epoch: u64) -> SessionRefreshResult {
        // 登出并发：入场后会话代数已推进，说明用户已退出，旧续期结果不得写回
        // 内存（否则旧 access/refresh 复活，下一个账号可能拿到上一个账号的票）。
        if self.session_epoch.load(Ordering::SeqCst) != epoch {
            return SessionRefreshResult {
                refreshed: false,
                retryable: false,
                logout_required: false,
                error: "会话已登出，丢弃过期续期结果".to_string(),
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
            self.set_token_memory(None);
            self.set_refresh_token_memory(None);
            self.set_expires_at_memory(None);
            self.set_online(false);
        }
        self.map_outcome(outcome)
    }
}
