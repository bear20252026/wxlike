//! 401 续期：单飞状态机与令牌轮换统一在共享内核，FFI 只做 HTTP 与内存回灌。
//!
//! 语义与 Android `SessionRefreshCoordinator` 对齐：
//! - 并发调用只有一个 leader 真正打 `POST /api/sessions/refresh`，其余跟随者等同一结果；
//! - 轮换响应损坏（`Rotated`）在宽限期内按策略重试，耗尽后按临时不可用处理、不踢登录；
//! - 服务端明确拒绝（401 / `REFRESH_INVALID`）返回 `logout_required` 并清本地内存凭证。

use std::sync::Condvar;
use std::time::{Duration, Instant};

use wxlike_client_core::refresh_kernel::{
    decide_refresh, rotate_tokens, RefreshCoordinator, RefreshOutcome, RefreshPolicy, RefreshReply,
    RefreshTicket, RotatedCredential, RotatedRetry,
};

use super::*;
use crate::types::SessionRefreshResult;

/// 等待 leader 完成续期的上限：两次 10s HTTP 超时 + 重试等待，略留余量。
const REFRESH_WAIT: Duration = Duration::from_secs(25);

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
        let current_refresh = self
            .refresh_token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|token| usable_token(token))
            .ok_or_else(|| WxlikeError::unauthorized("本地缺少 refresh_token，无法静默续期"))?;
        let ticket = self.refresh.coordinator.begin(Self::now_ms());
        let outcome = match ticket {
            RefreshTicket::Leader(_) => {
                let outcome = self.perform_refresh(&current_refresh);
                {
                    let _guard = self
                        .refresh
                        .gate
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    let _ = self.refresh.coordinator.complete(ticket, outcome.clone());
                    self.refresh.done.notify_all();
                }
                outcome
            }
            RefreshTicket::Follower(_) => self.wait_refresh(&ticket),
        };
        Ok(self.apply_refresh_outcome(outcome))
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

    fn apply_refresh_outcome(&self, outcome: RefreshOutcome) -> SessionRefreshResult {
        let refreshed = outcome.carries_credential();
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
        let logout_required = outcome.requires_logout();
        if logout_required {
            self.set_token_memory(None);
            self.set_refresh_token_memory(None);
            self.set_expires_at_memory(None);
            self.set_online(false);
        }
        SessionRefreshResult {
            refreshed,
            retryable: outcome.is_retryable(),
            logout_required,
            error: outcome_message(&outcome),
        }
    }
}
