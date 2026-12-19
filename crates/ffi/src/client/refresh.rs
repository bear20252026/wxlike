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
        // 与 logout() 共用同一把 refresh.gate：epoch 复核 + 内存写回在同一临界区，
        // 杜绝"检查 epoch 后、写回前"被 logout 插入的竞态（issue #653 问题6）。
        let _gate = self
            .refresh
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // 围栏 1（会话代数）：入场后代数已推进说明用户已退出，旧续期结果不得写回
        // 内存（否则旧 access/refresh 复活，下一个账号可能拿到上一个账号的票）。
        if self.session_epoch.load(Ordering::SeqCst) != epoch {
            return SessionRefreshResult {
                refreshed: false,
                retryable: false,
                logout_required: false,
                error: "会话已登出，丢弃过期续期结果".to_string(),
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
            self.set_token_memory(None);
            self.set_refresh_token_memory(None);
            self.set_expires_at_memory(None);
            self.set_online(false);
        }
        self.map_outcome(outcome)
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
}
