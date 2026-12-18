//! 401 静默续期共享状态机：HTTP 分类、单飞协调与轮换值对象。
//!
//! 对齐移动端 `SessionRefreshCoordinator` / `SessionRefreshResponse` 的语义，
//! 但只保留纯逻辑：壳侧（桌面 tauri / ffi）负责真正发 HTTP、加密落盘与注入核心，
//! 本模块负责"响应怎么分类、并发 401 谁是 leader、结果如何收敛"。
//!
//! 三条不变量（与 Kotlin 协调器一致）：
//!
//! 1. **单飞**：并发多个 401 只有一个 leader 真正刷新，跟随者复用同一份结果；
//!    一轮结束后允许下一轮重新发起。
//! 2. **Invalid 才降级**：服务端明确拒绝（401 `REFRESH_INVALID` / 缺 refresh 字段）
//!    才返回 [`RefreshOutcome::Failed`]，由壳侧清会话三件套（密文/内存/核心 token）。
//! 3. **Transient 保留凭证**：网络/5xx 等瞬时失败返回 [`RefreshOutcome::Unavailable`]，
//!    不清密文、不踢登录；2xx 已到达但响应损坏（旧 refresh 可能已被一次性消费）
//!    先按 `RefreshPolicy.rotated_retry` 在宽限窗口内重试，耗尽后收敛为 Unavailable。

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::Value;

/// 服务端宽限窗口（毫秒）：2xx 已到达但响应体丢失时，旧 refresh 已被消费，
/// 服务端在该窗口内对重复到达补发后继（对齐 Kotlin 120s 宽限语义）。
pub const ROTATED_GRACE_WINDOW_MS: i64 = 120_000;

/// 轮换响应丢失后的重试间隔（毫秒，对齐 Kotlin `ROTATED_RETRY_DELAY_MS = 300`）。
pub const ROTATED_RETRY_DELAY_MS: u64 = 300;

/// refresh 端点响应的纯分类结果（`/api/auth/refresh` 与桌面 `/api/sessions/refresh` 同形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshReply {
    /// 2xx 且令牌对完整：新 access/refresh 与过期时间。
    Success {
        /// 新 access token。
        access_token: String,
        /// 新 refresh token（旧票已被一次性消费）。
        refresh_token: String,
        /// access 过期时间（毫秒时间戳；服务端未回传时为 0）。
        expires_at_ms: i64,
    },
    /// 服务端明确拒绝：refresh 过期/已消费/重放/缺失，调用方应降级清会话。
    Invalid {
        /// 可展示的拒绝原因（不含令牌）。
        reason: String,
    },
    /// 网络/5xx/其它非 2xx：瞬时失败，凭证保留，稍后可重试。
    Transient {
        /// 可展示的失败原因（不含令牌）。
        reason: String,
    },
    /// 2xx 已到达但响应体损坏/缺字段：旧 refresh 大概率已被消费，
    /// 调用方应在 [`ROTATED_GRACE_WINDOW_MS`] 宽限内按策略重试一次。
    Rotated {
        /// 可展示的损坏原因（不含令牌）。
        reason: String,
    },
}

/// 把 refresh 端点的状态码与 JSON 响应体分类为 [`RefreshReply`]。
///
/// 字段兼容 `access_token`/`token`、`expires_at`/`expires_at_ms`；错误码兼容
/// `{"error":"CODE"}` 与 `{"error":{"code":"CODE"}}` 两种形态。
/// 本函数不发网络、不读本地凭证；传输层异常由调用方归为 [`RefreshReply::Transient`]。
#[must_use]
pub fn decide_refresh(status: u16, body: &Value) -> RefreshReply {
    if (200..300).contains(&status) {
        return classify_success(body);
    }
    if status == 401 || error_code(body) == Some("REFRESH_INVALID") {
        return RefreshReply::Invalid {
            reason: invalid_reason(status, body),
        };
    }
    RefreshReply::Transient {
        reason: transient_reason(status, body),
    }
}

/// 分类 2xx 响应：令牌对完整才是 Success，否则视为"已轮换但响应损坏"。
fn classify_success(body: &Value) -> RefreshReply {
    let access_token = token_field(body, &["access_token", "token"]);
    let refresh_token = token_field(body, &["refresh_token"]);
    let expires_at_ms = expires_field(body);
    let (Some(access_token), Some(refresh_token)) = (access_token, refresh_token) else {
        return rotated_corrupt();
    };
    if access_token.is_empty() || refresh_token.is_empty() {
        return rotated_corrupt();
    }
    RefreshReply::Success {
        access_token,
        refresh_token,
        expires_at_ms,
    }
}

/// 2xx 但令牌缺失/为空：旧 refresh 大概率已被消费，交给调用方在宽限内重试。
fn rotated_corrupt() -> RefreshReply {
    RefreshReply::Rotated {
        reason: "刷新成功但回执缺少 access/refresh token，旧 refresh 可能已被消费".to_owned(),
    }
}

/// 按候选字段名取第一个**非空**字符串值。
///
/// 注意：某个候选键存在但值为空串（`"access_token": ""`）时必须继续回退到
/// 下一个别名键，而不是把空串当成命中——否则 `token` 别名永远没机会被读到。
fn token_field(body: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| {
            body.get(*key)
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
        })
}

/// 解析过期时间：兼容 `expires_at`/`expires_at_ms`，缺失或非整数时为 0。
fn expires_field(body: &Value) -> i64 {
    ["expires_at", "expires_at_ms"]
        .iter()
        .find_map(|key| body.get(*key).and_then(Value::as_i64))
        .unwrap_or(0)
}

/// 提取服务端错误码：`error` 为字符串或 `error.code` 对象两种形态。
fn error_code(body: &Value) -> Option<&str> {
    body.get("error").and_then(Value::as_str).or_else(|| {
        body.get("error")
            .and_then(|error| error.get("code"))
            .and_then(Value::as_str)
    })
}

/// 组装明确拒绝的展示原因（只带状态码与错误码，绝不带令牌）。
fn invalid_reason(status: u16, body: &Value) -> String {
    match error_code(body) {
        Some(code) => format!("刷新被服务端拒绝（HTTP {status}：{code}），请重新登录"),
        None => format!("刷新被服务端拒绝（HTTP {status}），请重新登录"),
    }
}

/// 组装瞬时失败的展示原因（只带状态码与错误码，绝不带令牌）。
fn transient_reason(status: u16, body: &Value) -> String {
    match error_code(body) {
        Some(code) => format!("刷新暂时失败（HTTP {status}：{code}），凭证保留，稍后可重试"),
        None => format!("刷新暂时失败（HTTP {status}），凭证保留，稍后可重试"),
    }
}

/// 协调器对外的续期结果（对齐移动端 `SessionRefreshOutcome` 语义）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// 续期成功，新凭证已落盘/回灌并注入核心。
    Refreshed {
        /// 新 access token。
        access_token: String,
        /// 新 refresh token。
        refresh_token: String,
        /// access 过期时间（毫秒时间戳；0 表示未知）。
        expires_at_ms: i64,
    },
    /// 续期成功但加密落盘失败（旧密文已清除）；本次进程可用，不踢登录。
    RefreshedUnpersisted {
        /// 新 access token。
        access_token: String,
        /// 新 refresh token。
        refresh_token: String,
        /// access 过期时间（毫秒时间戳；0 表示未知）。
        expires_at_ms: i64,
        /// 落盘失败原因（可展示，不含令牌）。
        reason: String,
    },
    /// 服务端轮换成功但注入业务核心失败；不踢登录，按临时不可用处理。
    InjectionFailed {
        /// 新 access token（已写入壳侧内存 holder）。
        access_token: String,
        /// 新 refresh token。
        refresh_token: String,
        /// access 过期时间（毫秒时间戳；0 表示未知）。
        expires_at_ms: i64,
        /// 注入失败原因（可展示，不含令牌）。
        reason: String,
    },
    /// 网络/5xx 等瞬时失败，或轮换重试耗尽；凭证保留，不踢登录。
    Unavailable {
        /// 可展示的临时不可用原因。
        reason: String,
    },
    /// 服务端明确拒绝/缺 refresh；调用方必须清会话降级。
    Failed {
        /// 可展示的失败原因；降级（清密文/内存/核心 token）已由壳侧完成。
        reason: String,
    },
}

impl RefreshOutcome {
    /// 是否携带可用于重试原请求的新凭证（`Refreshed` / `RefreshedUnpersisted`）。
    #[must_use]
    pub fn carries_credential(&self) -> bool {
        matches!(
            self,
            Self::Refreshed { .. } | Self::RefreshedUnpersisted { .. }
        )
    }

    /// 是否要求壳侧清会话降级（仅 [`RefreshOutcome::Failed`]）。
    #[must_use]
    pub fn requires_logout(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    /// 是否为可重试的临时不可用（`Unavailable` / `InjectionFailed`）。
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Unavailable { .. } | Self::InjectionFailed { .. }
        )
    }

    /// 纯 HTTP 分类 → 协调器结果的默认映射。
    ///
    /// - [`RefreshReply::Success`] → [`RefreshOutcome::Refreshed`]；壳侧落盘/注入
    ///   失败时再细化为 `RefreshedUnpersisted` / `InjectionFailed`。
    /// - [`RefreshReply::Invalid`] → [`RefreshOutcome::Failed`]，调用方清会话。
    /// - [`RefreshReply::Transient`] / [`RefreshReply::Rotated`] →
    ///   [`RefreshOutcome::Unavailable`]；`Rotated` 应先按策略重试，耗尽后才到这里。
    #[must_use]
    pub fn from_reply(reply: RefreshReply) -> Self {
        match reply {
            RefreshReply::Success {
                access_token,
                refresh_token,
                expires_at_ms,
            } => Self::Refreshed {
                access_token,
                refresh_token,
                expires_at_ms,
            },
            RefreshReply::Invalid { reason } => Self::Failed { reason },
            RefreshReply::Transient { reason } | RefreshReply::Rotated { reason } => {
                Self::Unavailable { reason }
            }
        }
    }
}

/// 续期协调策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshPolicy {
    /// 已轮换但响应丢失时，在服务端宽限窗口内的重试次数（默认 1）。
    pub rotated_retry: u32,
}

impl Default for RefreshPolicy {
    /// 默认策略：轮换响应丢失时重试 1 次。
    fn default() -> Self {
        Self { rotated_retry: 1 }
    }
}

impl RefreshPolicy {
    /// 默认策略：轮换响应丢失时重试 1 次。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// 轮换响应丢失后的重试决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotatedRetry {
    /// 仍在宽限窗口内：等待 [`ROTATED_RETRY_DELAY_MS`] 后重试。
    Retry {
        /// 建议等待毫秒数。
        delay_ms: u64,
    },
    /// 重试额度用尽：收敛为临时不可用（不踢登录、不清凭证）。
    GiveUp,
}

/// 按策略与已尝试次数决定是否重试"已轮换但响应损坏"的请求。
///
/// `attempt` 从 0 开始：首次遇到 Rotated 时 `attempt = 0`，小于 `rotated_retry`
/// 即重试；达到上限后返回 [`RotatedRetry::GiveUp`]。
#[must_use]
pub fn rotated_retry_decision(policy: RefreshPolicy, attempt: u32) -> RotatedRetry {
    if attempt < policy.rotated_retry {
        RotatedRetry::Retry {
            delay_ms: ROTATED_RETRY_DELAY_MS,
        }
    } else {
        RotatedRetry::GiveUp
    }
}

/// 一次续期轮次的入场票。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshTicket {
    /// 领跑者：负责真正发起一次刷新，结束时调 [`RefreshCoordinator::complete`]。
    Leader(u64),
    /// 跟随者：复用领跑者结果，不发起网络调用；用 [`RefreshCoordinator::join`] 取结果。
    Follower(u64),
}

/// 同步单飞续期状态机：并发 401 只有一个 leader 真正刷新。
///
/// 状态机不发网络、不做异步等待：leader 由壳侧执行 HTTP 后调
/// [`RefreshCoordinator::complete`]，跟随者用 [`RefreshCoordinator::join`] 取同一份结果。
/// 壳侧可在 async 层用 oneshot/condvar 把 `join` 包成等待；内核保持同步、可单测、无 unwrap。
#[derive(Debug, Default)]
pub struct RefreshCoordinator {
    policy: RefreshPolicy,
    state: Mutex<CoordinatorState>,
}

/// 协调器内部状态：单调递增的轮次 id、当前轮次阶段与最近入场时间。
#[derive(Debug, Default)]
struct CoordinatorState {
    next_id: u64,
    flight: Option<FlightPhase>,
    /// 最近一次 begin 的入场时间（毫秒时间戳），供壳侧诊断与超时判定。
    last_begin_ms: i64,
    /// 最近若干轮已完成结果，按轮次 id 保留。
    ///
    /// 新一轮 `begin` 会覆盖 `flight` 槽位；若旧一轮的 follower 线程被调度
    /// 延迟、在新一轮开始后才 `join`，仅查 `flight` 会永远得到 `None` 直到
    /// 等待超时。保留最近几轮结果让旧 follower 仍能取到自己那一轮的结局。
    history: VecDeque<(u64, RefreshOutcome)>,
}

/// 历史结果最多保留多少轮（follower 等待上限 25s，远小于多轮间隔，8 轮足够）。
const HISTORY_CAP: usize = 8;

/// 把一轮完成结果压入历史，超出容量时丢弃最旧的一轮。
fn push_history(state: &mut CoordinatorState, id: u64, outcome: RefreshOutcome) {
    state.history.push_back((id, outcome));
    while state.history.len() > HISTORY_CAP {
        state.history.pop_front();
    }
}

/// 一轮续期的阶段：进行中或已完成（完成结果保留到下一轮 begin，供跟随者 join）。
#[derive(Debug, Clone)]
enum FlightPhase {
    /// leader 已入场、刷新尚未 complete。
    Active {
        /// 轮次 id。
        id: u64,
    },
    /// leader 已 complete，结果可被跟随者取走。
    Done {
        /// 轮次 id。
        id: u64,
        /// 本轮最终结果。
        outcome: RefreshOutcome,
    },
}

impl RefreshCoordinator {
    /// 用指定策略创建协调器。
    #[must_use]
    pub fn new(policy: RefreshPolicy) -> Self {
        Self {
            policy,
            state: Mutex::new(CoordinatorState::default()),
        }
    }

    /// 当前策略。
    #[must_use]
    pub fn policy(&self) -> RefreshPolicy {
        self.policy
    }

    /// 进入一轮续期：无进行中轮次时成为 [`RefreshTicket::Leader`]，
    /// 否则成为 [`RefreshTicket::Follower`] 复用同一轮。
    ///
    /// `now_ms` 记录轮次开始时间（经 [`RefreshCoordinator::last_begin_ms`] 可读），
    /// 不参与内核超时判定；超时与宽限重试由壳侧时钟负责。
    pub fn begin(&self, now_ms: i64) -> RefreshTicket {
        let mut state = self.lock_state();
        if let Some(FlightPhase::Active { id }) = state.flight.as_ref() {
            return RefreshTicket::Follower(*id);
        }
        let id = state.next_id + 1;
        state.next_id = id;
        state.last_begin_ms = now_ms;
        state.flight = Some(FlightPhase::Active { id });
        RefreshTicket::Leader(id)
    }

    /// 最近一轮 begin 的入场时间（毫秒时间戳）；从未 begin 时为 0。
    #[must_use]
    pub fn last_begin_ms(&self) -> i64 {
        self.lock_state().last_begin_ms
    }

    /// leader 完成刷新：登记结果并把轮次置为 Done；返回原样 outcome。
    ///
    /// 非 Leader 票、过期或重复完成返回 `None`，不覆盖已有结果。
    pub fn complete(
        &self,
        ticket: RefreshTicket,
        outcome: RefreshOutcome,
    ) -> Option<RefreshOutcome> {
        let RefreshTicket::Leader(id) = ticket else {
            return None;
        };
        let mut state = self.lock_state();
        let is_current = matches!(
            &state.flight,
            Some(FlightPhase::Active { id: current, .. }) if *current == id
        );
        if !is_current {
            return None;
        }
        state.flight = Some(FlightPhase::Done {
            id,
            outcome: outcome.clone(),
        });
        push_history(&mut state, id, outcome.clone());
        Some(outcome)
    }

    /// 强制结束当前 Active 轮次（leader panic / 登出中止 / 租约超时）。
    ///
    /// 与 [`RefreshCoordinator::complete`] 不同，它不要求 leader 票：
    /// 壳侧的 RAII 守卫或 `logout()` 可以在 leader 线程已死、无法再调
    /// `complete` 时释放单飞槽，避免后续所有 `begin` 永远拿到 Follower。
    /// 若当前没有 Active 轮次（已完成或从未开始），返回 `None`。
    pub fn abort_active(&self, outcome: RefreshOutcome) -> Option<RefreshOutcome> {
        let mut state = self.lock_state();
        let Some(FlightPhase::Active { id }) = state.flight.take() else {
            return None;
        };
        state.flight = Some(FlightPhase::Done {
            id,
            outcome: outcome.clone(),
        });
        push_history(&mut state, id, outcome.clone());
        Some(outcome)
    }

    /// follower 等待超时后的租约回收：当前 Active 轮次入场已超过 `lease_ms`
    /// 时，把它收敛为 `Unavailable` 并释放槽位，返回该结果；未超时或无 Active
    /// 轮次时返回 `None`。
    ///
    /// 这是 leader 线程被永久卡住（HTTP 栈异常、线程被杀死）时的兜底：
    /// follower 不再干等 25s 后还让槽位卡死，下一轮 `begin` 能重新成为 Leader。
    pub fn expire_active(&self, now_ms: i64, lease_ms: i64) -> Option<RefreshOutcome> {
        let mut state = self.lock_state();
        let active_id = match state.flight.as_ref() {
            Some(FlightPhase::Active { id }) => Some(*id),
            _ => None,
        };
        let Some(id) = active_id else {
            return None;
        };
        let age = now_ms.saturating_sub(state.last_begin_ms);
        if age < lease_ms {
            return None;
        }
        let outcome = RefreshOutcome::Unavailable {
            reason: "续期 leader 租约超时，已释放单飞槽".to_owned(),
        };
        state.flight = Some(FlightPhase::Done {
            id,
            outcome: outcome.clone(),
        });
        push_history(&mut state, id, outcome.clone());
        Some(outcome)
    }

    /// 跟随者（或 leader 完成后）取本轮结果；未完成、票过期或轮次已切换时返回 `None`。
    ///
    /// 先查当前 `flight`，再查最近完成历史：新一轮覆盖槽位后，旧 follower
    /// 仍能取到自己那一轮的结局，不会被抢占后永久等待。
    #[must_use]
    pub fn join(&self, ticket: &RefreshTicket) -> Option<RefreshOutcome> {
        let id = match ticket {
            RefreshTicket::Leader(id) | RefreshTicket::Follower(id) => *id,
        };
        let state = self.lock_state();
        if let Some(FlightPhase::Done {
            id: current,
            outcome,
        }) = &state.flight
        {
            if *current == id {
                return Some(outcome.clone());
            }
        }
        state
            .history
            .iter()
            .rev()
            .find(|(hist_id, _)| *hist_id == id)
            .map(|(_, outcome)| outcome.clone())
    }

    /// 是否有正在进行（尚未 complete）的刷新轮次。
    #[must_use]
    pub fn in_flight(&self) -> bool {
        let state = self.lock_state();
        matches!(&state.flight, Some(FlightPhase::Active { .. }))
    }

    /// 轮换响应丢失时的重试决策（委托给 [`rotated_retry_decision`]）。
    #[must_use]
    pub fn should_retry_rotated(&self, attempt: u32) -> RotatedRetry {
        rotated_retry_decision(self.policy, attempt)
    }

    /// 取内部状态锁；poison 时取回内部值继续，避免一次 panic 永久卡死续期路径。
    fn lock_state(&self) -> MutexGuard<'_, CoordinatorState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 轮换后的纯值对象：只含令牌与过期时间；身份字段（user_id/server 等）由壳侧持有。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotatedCredential {
    /// 新 access token。
    pub access_token: String,
    /// 新 refresh token。
    pub refresh_token: String,
    /// access 过期时间（毫秒时间戳；0 表示未知）。
    pub expires_at_ms: i64,
}

impl RotatedCredential {
    /// 构造轮换值对象。
    #[must_use]
    pub fn new(
        access_token: impl Into<String>,
        refresh_token: impl Into<String>,
        expires_at_ms: i64,
    ) -> Self {
        Self {
            access_token: access_token.into(),
            refresh_token: refresh_token.into(),
            expires_at_ms,
        }
    }
}

/// 用服务端轮换回执整体替换 access/refresh；`new_expires_at_ms <= 0` 时保留旧过期时间。
///
/// 旧 refresh 已被一次性消费，调用方必须整体覆盖持久化密文，不得残留旧值。
#[must_use]
pub fn rotate_tokens(
    current: &RotatedCredential,
    new_access_token: &str,
    new_refresh_token: &str,
    new_expires_at_ms: i64,
) -> RotatedCredential {
    let expires_at_ms = if new_expires_at_ms > 0 {
        new_expires_at_ms
    } else {
        current.expires_at_ms
    };
    RotatedCredential {
        access_token: new_access_token.to_owned(),
        refresh_token: new_refresh_token.to_owned(),
        expires_at_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decide_success_parses_standard_and_alias_fields() {
        let body = json!({
            "access_token": "a1",
            "refresh_token": "r1",
            "expires_at_ms": 1_700_000_000_000_i64,
        });
        assert!(matches!(
            decide_refresh(200, &body),
            RefreshReply::Success {
                access_token,
                refresh_token,
                expires_at_ms
            } if access_token == "a1"
                && refresh_token == "r1"
                && expires_at_ms == 1_700_000_000_000
        ));

        let alias = json!({"token": "a2", "refresh_token": "r2", "expires_at": 123_i64});
        assert!(matches!(
            decide_refresh(201, &alias),
            RefreshReply::Success {
                access_token,
                expires_at_ms,
                ..
            } if access_token == "a2" && expires_at_ms == 123
        ));
    }

    #[test]
    fn decide_401_is_invalid_with_or_without_error_code() {
        let plain = decide_refresh(401, &json!({}));
        assert!(matches!(plain, RefreshReply::Invalid { .. }));

        let coded = decide_refresh(401, &json!({"error": "REFRESH_INVALID"}));
        match coded {
            RefreshReply::Invalid { reason } => assert!(reason.contains("REFRESH_INVALID")),
            other => panic!("期望 Invalid，实际 {other:?}"),
        }

        let object_error = decide_refresh(401, &json!({"error": {"code": "REFRESH_INVALID"}}));
        assert!(matches!(object_error, RefreshReply::Invalid { .. }));
    }

    #[test]
    fn decide_refresh_invalid_code_even_on_non_401_status() {
        let reply = decide_refresh(400, &json!({"error": "REFRESH_INVALID"}));
        assert!(matches!(reply, RefreshReply::Invalid { .. }));
    }

    #[test]
    fn decide_5xx_and_other_4xx_are_transient() {
        for status in [500_u16, 502, 503, 403, 404] {
            let reply = decide_refresh(status, &json!({"error": "REFRESH_FAILED"}));
            assert!(
                matches!(reply, RefreshReply::Transient { .. }),
                "HTTP {status} 应归为 Transient"
            );
        }
    }

    #[test]
    fn decide_2xx_missing_or_empty_tokens_is_rotated() {
        let missing = decide_refresh(200, &json!({"access_token": "a-only"}));
        assert!(matches!(missing, RefreshReply::Rotated { .. }));

        let empty = decide_refresh(200, &json!({"access_token": "", "refresh_token": "r"}));
        assert!(matches!(empty, RefreshReply::Rotated { .. }));
    }

    #[test]
    fn coordinator_single_flight_one_leader_and_follower_shares_result() {
        let coordinator = RefreshCoordinator::new(RefreshPolicy::default());
        let leader = coordinator.begin(1_000);
        assert!(matches!(leader, RefreshTicket::Leader(1)));
        assert!(coordinator.in_flight());
        assert_eq!(coordinator.last_begin_ms(), 1_000);

        let follower = coordinator.begin(1_001);
        assert!(matches!(follower, RefreshTicket::Follower(1)));

        let outcome = RefreshOutcome::Refreshed {
            access_token: "a-new".to_owned(),
            refresh_token: "r-new".to_owned(),
            expires_at_ms: 2_000,
        };
        let completed = coordinator.complete(leader, outcome.clone());
        assert_eq!(completed, Some(outcome.clone()));
        assert!(!coordinator.in_flight());

        let joined = coordinator.join(&follower);
        assert_eq!(joined, Some(outcome));
    }

    #[test]
    fn coordinator_follower_joins_none_before_complete() {
        let coordinator = RefreshCoordinator::new(RefreshPolicy::default());
        let leader = coordinator.begin(0);
        let follower = coordinator.begin(0);
        assert_eq!(coordinator.join(&follower), None);
        assert_eq!(coordinator.join(&leader), None);
    }

    #[test]
    fn coordinator_allows_next_round_after_complete() {
        let coordinator = RefreshCoordinator::new(RefreshPolicy::default());
        let first = coordinator.begin(0);
        let first_outcome = RefreshOutcome::Unavailable {
            reason: "network".to_owned(),
        };
        assert!(coordinator.complete(first, first_outcome).is_some());

        let second = coordinator.begin(100);
        assert!(matches!(second, RefreshTicket::Leader(2)));
        assert!(coordinator.in_flight());
        assert!(coordinator
            .complete(
                second,
                RefreshOutcome::Failed {
                    reason: "invalid".to_owned(),
                }
            )
            .is_some());
    }

    #[test]
    fn coordinator_rejects_follower_and_stale_completion() {
        let coordinator = RefreshCoordinator::new(RefreshPolicy::default());
        let leader = coordinator.begin(0);
        let follower = coordinator.begin(0);

        let outcome = RefreshOutcome::Unavailable {
            reason: "x".to_owned(),
        };
        assert!(coordinator.complete(follower, outcome.clone()).is_none());
        let stale = RefreshTicket::Leader(999);
        assert!(coordinator.complete(stale, outcome).is_none());
        assert!(coordinator.in_flight(), "被拒的 complete 不应结束轮次");

        assert!(coordinator
            .complete(
                leader,
                RefreshOutcome::Failed {
                    reason: "done".to_owned(),
                }
            )
            .is_some());
    }

    #[test]
    fn invalid_outcome_requires_logout_but_transient_keeps_credentials() {
        let invalid = RefreshOutcome::from_reply(RefreshReply::Invalid {
            reason: "REFRESH_INVALID".to_owned(),
        });
        assert!(invalid.requires_logout());
        assert!(!invalid.carries_credential());
        assert!(!invalid.is_retryable());

        let transient = RefreshOutcome::from_reply(RefreshReply::Transient {
            reason: "503".to_owned(),
        });
        assert!(!transient.requires_logout());
        assert!(!transient.carries_credential());
        assert!(transient.is_retryable());

        let rotated = RefreshOutcome::from_reply(RefreshReply::Rotated {
            reason: "broken body".to_owned(),
        });
        assert!(matches!(rotated, RefreshOutcome::Unavailable { .. }));
        assert!(!rotated.requires_logout());
    }

    #[test]
    fn refreshed_outcome_carries_credential_but_injection_failed_does_not() {
        let refreshed = RefreshOutcome::Refreshed {
            access_token: "a".to_owned(),
            refresh_token: "r".to_owned(),
            expires_at_ms: 1,
        };
        assert!(refreshed.carries_credential());
        assert!(!refreshed.requires_logout());

        let unpersisted = RefreshOutcome::RefreshedUnpersisted {
            access_token: "a".to_owned(),
            refresh_token: "r".to_owned(),
            expires_at_ms: 1,
            reason: "disk".to_owned(),
        };
        assert!(unpersisted.carries_credential());

        let injection = RefreshOutcome::InjectionFailed {
            access_token: "a".to_owned(),
            refresh_token: "r".to_owned(),
            expires_at_ms: 1,
            reason: "core not ready".to_owned(),
        };
        assert!(!injection.carries_credential());
        assert!(injection.is_retryable());
        assert!(!injection.requires_logout());
    }

    #[test]
    fn rotated_retry_decision_follows_policy() {
        let default_policy = RefreshPolicy::default();
        assert_eq!(
            rotated_retry_decision(default_policy, 0),
            RotatedRetry::Retry {
                delay_ms: ROTATED_RETRY_DELAY_MS
            }
        );
        assert_eq!(
            rotated_retry_decision(default_policy, 1),
            RotatedRetry::GiveUp
        );

        let two_retries = RefreshPolicy { rotated_retry: 2 };
        assert_eq!(
            rotated_retry_decision(two_retries, 1),
            RotatedRetry::Retry {
                delay_ms: ROTATED_RETRY_DELAY_MS
            }
        );
        assert_eq!(rotated_retry_decision(two_retries, 2), RotatedRetry::GiveUp);

        let coordinator = RefreshCoordinator::new(two_retries);
        assert_eq!(
            coordinator.should_retry_rotated(0),
            RotatedRetry::Retry { delay_ms: 300 }
        );
        assert_eq!(coordinator.should_retry_rotated(2), RotatedRetry::GiveUp);
    }

    #[test]
    fn rotate_tokens_replaces_pair_and_preserves_expiry_when_missing() {
        let current = RotatedCredential::new("old-a", "old-r", 1_000);
        let rotated = rotate_tokens(&current, "new-a", "new-r", 5_000);
        assert_eq!(rotated.access_token, "new-a");
        assert_eq!(rotated.refresh_token, "new-r");
        assert_eq!(rotated.expires_at_ms, 5_000);

        let kept_expiry = rotate_tokens(&current, "new-a", "new-r", 0);
        assert_eq!(
            kept_expiry.expires_at_ms, 1_000,
            "新回执未回传过期时间时保留旧值"
        );

        let unknown_expiry = RotatedCredential::new("old-a", "old-r", 0);
        let still_unknown = rotate_tokens(&unknown_expiry, "new-a", "new-r", 0);
        assert_eq!(still_unknown.expires_at_ms, 0);
    }

    #[test]
    fn token_field_empty_string_falls_back_to_next_alias() {
        // 首个候选键存在但为空串时必须继续回退，不能把空串当命中。
        let body = json!({"access_token": "", "token": "alias-a"});
        assert_eq!(
            token_field(&body, &["access_token", "token"]).as_deref(),
            Some("alias-a")
        );
        // 全部为空 / 缺失时返回 None。
        let empty = json!({"access_token": "", "token": ""});
        assert_eq!(token_field(&empty, &["access_token", "token"]), None);
    }

    #[test]
    fn coordinator_old_follower_still_joins_after_new_round_overwrites_slot() {
        let coordinator = RefreshCoordinator::new(RefreshPolicy::default());
        let first_leader = coordinator.begin(0);
        let old_follower = coordinator.begin(1);
        let first_outcome = RefreshOutcome::Refreshed {
            access_token: "a1".to_owned(),
            refresh_token: "r1".to_owned(),
            expires_at_ms: 1,
        };
        assert!(coordinator.complete(first_leader, first_outcome.clone()).is_some());

        // 新一轮 begin 覆盖 flight 槽位（旧 follower 尚未被调度 join）。
        let second_leader = coordinator.begin(100);
        assert!(matches!(second_leader, RefreshTicket::Leader(2)));

        // 旧 follower 仍能从历史取到第一轮结果，而不是永久 None。
        assert_eq!(coordinator.join(&old_follower), Some(first_outcome));
    }

    #[test]
    fn coordinator_abort_active_releases_stuck_leader_slot() {
        let coordinator = RefreshCoordinator::new(RefreshPolicy::default());
        let leader = coordinator.begin(0);
        assert!(coordinator.in_flight());
        // leader panic / 登出：无票强制结束。
        let aborted = coordinator.abort_active(RefreshOutcome::Unavailable {
            reason: "panic".to_owned(),
        });
        assert!(aborted.is_some());
        assert!(!coordinator.in_flight());
        // 旧 leader 之后再 complete 不覆盖已收敛结果。
        assert!(coordinator
            .complete(
                leader,
                RefreshOutcome::Failed {
                    reason: "late".to_owned()
                }
            )
            .is_none());
        // 下一轮可以正常成为 Leader。
        assert!(matches!(coordinator.begin(1), RefreshTicket::Leader(2)));
    }

    #[test]
    fn coordinator_expire_active_only_after_lease() {
        let coordinator = RefreshCoordinator::new(RefreshPolicy::default());
        coordinator.begin(1_000);
        // 未到租约：不回收。
        assert!(coordinator.expire_active(1_500, 25_000).is_none());
        assert!(coordinator.in_flight());
        // 超过租约：收敛为 Unavailable 并释放。
        let expired = coordinator.expire_active(26_000, 25_000);
        assert!(matches!(expired, Some(RefreshOutcome::Unavailable { .. })));
        assert!(!coordinator.in_flight());
        // 无 Active 轮次时返回 None。
        assert!(coordinator.expire_active(27_000, 25_000).is_none());
    }
}
