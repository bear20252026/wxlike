use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use wxlike_sqlstore::Row;

use crate::audit::AuditLog;
use crate::auth::StepUp;
use crate::error::{AdminError, Result};
use crate::read::now_ms;
use crate::store::Store;

// ---------------------------------------------------------------------------
// 域侧端口
// ---------------------------------------------------------------------------

/// 一次域命令。`reason` 会随命令一起送到域侧，域侧也要留痕。
#[derive(Clone, Debug, Serialize)]
pub struct Command {
    pub target: String,
    pub reason: String,
    /// 封禁到期时间（毫秒）。`None` = 永久。
    pub until_ms: Option<i64>,
    pub actor: String,
    pub trace: String,
    /// 群治理的动词（`freeze` / `unfreeze` / `transfer` / `dissolve`）。
    pub verb: Option<String>,
}

/// 域命令的回执。`before`/`after` 是**状态摘要**（不是正文），进审计时还会再脱敏。
#[derive(Clone, Debug, Default, Serialize)]
pub struct Effect {
    pub reference: String,
    pub before: serde_json::Value,
    pub after: serde_json::Value,
    /// 这条命令连带踢掉了多少个会话。封禁的验收面就是它非零。
    pub sessions_revoked: u64,
    /// 域侧说"已经是这个状态了"（幂等命中）。
    pub already: bool,
}

/// 域侧端口。生产实现是 [`DirectPort`]（进程内直调平台治理域）。
///
/// 上游卡（G02-05）未合入时联调可用 [`FixturePort`]；**最终验收必须换成真实域**，
/// 这是任务单明写的约束，代码上靠装配点区分，不靠注释。
#[async_trait]
pub trait PlatformPort: Send + Sync {
    async fn suspend_user(&self, cmd: &Command) -> Result<Effect>;
    async fn unsuspend_user(&self, cmd: &Command) -> Result<Effect>;
    async fn revoke_device(&self, cmd: &Command) -> Result<Effect>;
    async fn govern_group(&self, cmd: &Command) -> Result<Effect>;
    /// 服务端复读目标当前状态。`object_kind` 是 `user` / `device` / `group`。
    /// 危险操作预览与确认都用这条只读路径，客户端不能提供状态。
    async fn current_state(
        &self,
        object_kind: &str,
        target: &str,
        actor: &str,
    ) -> Result<serde_json::Value>;
}

/// 进程内直调平台治理域（#683）：不再经 HTTP `upstream` 往返。
///
/// 目标 id 先过 `crate::target::check_target`；鉴权仍由平台域按
/// `Admin` audience 对 `token` 二次校验，错误分类复用平台 `ApiError`。
pub struct DirectPort {
    platform: wxlike_platform::PlatformState,
    token: String,
}

impl DirectPort {
    pub fn new(platform: wxlike_platform::PlatformState, token: impl Into<String>) -> Self {
        Self {
            platform,
            token: token.into(),
        }
    }

    async fn run<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(
                &wxlike_platform::PlatformState,
                &str,
            ) -> std::result::Result<T, wxlike_platform::ApiError>
            + Send
            + 'static,
    {
        let platform = self.platform.clone();
        let token = self.token.clone();
        tokio::task::spawn_blocking(move || f(&platform, &token))
            .await
            .map_err(|err| AdminError::upstream(0, format!("治理任务被终止: {err}")))?
            .map_err(platform_error)
    }
}

/// 平台 `ApiError` → admin 错误（保留 HTTP 状态与语义文案）。
pub(crate) fn platform_error(err: wxlike_platform::ApiError) -> AdminError {
    AdminError::upstream(err.status.as_u16(), err.message)
}

/// 平台回执（JSON）→ [`Effect`]。
fn effect_from_reply(body: serde_json::Value) -> Effect {
    Effect {
        reference: body
            .get("reference")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        before: body
            .get("before")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        after: body
            .get("after")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        sessions_revoked: body
            .get("sessions_revoked")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        already: body
            .get("already")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    }
}

#[async_trait]
impl PlatformPort for DirectPort {
    async fn suspend_user(&self, cmd: &Command) -> Result<Effect> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(&cmd.target)?;
        let cmd = cmd.clone();
        let body = self
            .run(move |p, token| {
                p.admin_suspend_direct(
                    token,
                    &target,
                    &cmd.reason,
                    cmd.until_ms,
                    &cmd.actor,
                    &cmd.trace,
                )
            })
            .await?;
        Ok(effect_from_reply(body))
    }

    async fn unsuspend_user(&self, cmd: &Command) -> Result<Effect> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(&cmd.target)?;
        let cmd = cmd.clone();
        let body = self
            .run(move |p, token| {
                p.admin_unsuspend_direct(token, &target, &cmd.reason, &cmd.actor, &cmd.trace)
            })
            .await?;
        Ok(effect_from_reply(body))
    }

    async fn revoke_device(&self, cmd: &Command) -> Result<Effect> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(&cmd.target)?;
        let cmd = cmd.clone();
        let body = self
            .run(move |p, token| {
                p.admin_revoke_device_direct(token, &target, &cmd.reason, &cmd.actor, &cmd.trace)
            })
            .await?;
        Ok(effect_from_reply(body))
    }

    async fn govern_group(&self, cmd: &Command) -> Result<Effect> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(&cmd.target)?;
        let cmd = cmd.clone();
        let body = self
            .run(move |p, token| {
                p.admin_govern_group_direct(
                    token,
                    &target,
                    cmd.verb.as_deref().unwrap_or("freeze"),
                    &cmd.reason,
                    &cmd.actor,
                    &cmd.trace,
                    None,
                )
            })
            .await?;
        Ok(effect_from_reply(body))
    }

    async fn current_state(
        &self,
        object_kind: &str,
        target: &str,
        _actor: &str,
    ) -> Result<serde_json::Value> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(target)?;
        let kind = object_kind.to_string();
        self.run(move |p, token| match kind.as_str() {
            "user" => p.admin_user_view_direct(token, &target),
            "device" => p.admin_device_view_direct(token, &target),
            "group" => p.admin_group_view_direct(token, &target),
            other => Err(wxlike_platform::ApiError::unprocessable(format!(
                "未知的危险操作对象类型 {other}"
            ))),
        })
        .await
    }
}

/// 无平台句柄装配（只读测试）时的 fail-closed 端口。
pub struct UnavailableIdentityPort;

#[async_trait]
impl PlatformPort for UnavailableIdentityPort {
    async fn suspend_user(&self, _cmd: &Command) -> Result<Effect> {
        Err(AdminError::upstream(503, "未装配平台句柄，治理命令不可用"))
    }
    async fn unsuspend_user(&self, _cmd: &Command) -> Result<Effect> {
        Err(AdminError::upstream(503, "未装配平台句柄，治理命令不可用"))
    }
    async fn revoke_device(&self, _cmd: &Command) -> Result<Effect> {
        Err(AdminError::upstream(503, "未装配平台句柄，治理命令不可用"))
    }
    async fn govern_group(&self, _cmd: &Command) -> Result<Effect> {
        Err(AdminError::upstream(503, "未装配平台句柄，治理命令不可用"))
    }
    async fn current_state(
        &self,
        _object_kind: &str,
        _target: &str,
        _actor: &str,
    ) -> Result<serde_json::Value> {
        Err(AdminError::upstream(503, "未装配平台句柄，治理命令不可用"))
    }
}

/// **只给上游未合入时的联调/测试用**。生产装配（`App::open`）只装 [`DirectPort`]。
///
/// 它做两件真实的事：记录调用序列（断言"到底发了几条命令"）与可编程的故障
/// （供应商故障注入、慢返回）。
#[derive(Default)]
pub struct FixturePort {
    calls: Mutex<Vec<(String, Command)>>,
    fail_next: Mutex<Option<AdminError>>,
    delay_ms: Mutex<u64>,
    sessions_revoked: Mutex<u64>,
    current: Mutex<HashMap<String, serde_json::Value>>,
}

impl FixturePort {
    pub fn new() -> Self {
        Self::default()
    }

    /// 预置服务端复读的当前状态。键是 `"<kind>:<target>"`。
    pub fn set_current(&self, object_kind: &str, target: &str, value: serde_json::Value) {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(format!("{object_kind}:{target}"), value);
    }

    pub fn fail_next(&self, err: AdminError) {
        *self
            .fail_next
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(err);
    }

    pub fn set_delay_ms(&self, ms: u64) {
        *self.delay_ms.lock().unwrap_or_else(PoisonError::into_inner) = ms;
    }

    pub fn set_sessions_revoked(&self, n: u64) {
        *self
            .sessions_revoked
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = n;
    }

    pub fn calls(&self) -> Vec<(String, Command)> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn record(&self, op: &str, cmd: &Command) -> Result<Effect> {
        let err = self
            .fail_next
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(err) = err {
            return Err(err);
        }
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((op.to_string(), cmd.clone()));
        let n = *self
            .sessions_revoked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Ok(Effect {
            reference: format!("fixture:{op}:{}", cmd.target),
            before: serde_json::json!({"state": "active"}),
            after: serde_json::json!({
                "state": match op {
                    "suspend" => "suspended",
                    "unsuspend" => "active",
                    "revoke_device" => "revoked",
                    _ => "governed",
                }
            }),
            sessions_revoked: n,
            already: false,
        })
    }
}

#[async_trait]
impl PlatformPort for FixturePort {
    async fn suspend_user(&self, cmd: &Command) -> Result<Effect> {
        let ms = *self.delay_ms.lock().unwrap_or_else(PoisonError::into_inner);
        if ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
        self.record("suspend", cmd)
    }

    async fn unsuspend_user(&self, cmd: &Command) -> Result<Effect> {
        self.record("unsuspend", cmd)
    }

    async fn revoke_device(&self, cmd: &Command) -> Result<Effect> {
        self.record("revoke_device", cmd)
    }

    async fn govern_group(&self, cmd: &Command) -> Result<Effect> {
        self.record("govern_group", cmd)
    }

    async fn current_state(
        &self,
        object_kind: &str,
        target: &str,
        _actor: &str,
    ) -> Result<serde_json::Value> {
        let key = format!("{object_kind}:{target}");
        if let Some(value) = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
        {
            return Ok(value);
        }
        // 未预置时给一个稳定的最小状态：FixturePort 是测试/联调替身，不能
        // 让危险操作因为"没有状态"而不可预览。
        Ok(match object_kind {
            "user" => serde_json::json!({"user_id": target, "state": "active"}),
            "device" => serde_json::json!({"device_id": target, "trust": "unverified"}),
            "group" => serde_json::json!({
                "group_id": target,
                "state": "active",
                "owner_uid": "",
            }),
            _ => serde_json::Value::Null,
        })
    }
}

// ---------------------------------------------------------------------------
// 两阶段确认
// ---------------------------------------------------------------------------

/// 确认令牌有效期。5 分钟：够看完预览再点确认，又不至于让人把令牌贴进工单复用。
pub(super) const CONFIRM_TTL_MS: i64 = 5 * 60 * 1000;

#[derive(Clone, Debug, Serialize)]
pub struct Confirmation {
    pub token: String,
    /// 令牌只能用于这一件事（动作 + 对象 + 理由 + 时长 的摘要）。
    pub fingerprint: String,
    pub expires_at_ms: i64,
}

/// 一次危险动作的结局：要么"先给你看预览"，要么"已经执行"。
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Dangerous {
    /// 只预览，等确认令牌。
    Preview(Preview),
    /// 已执行，带回执。
    Done(Effect),
}

#[derive(Clone, Debug, Serialize)]
pub struct Preview {
    pub action: String,
    pub target: String,
    pub reason: String,
    pub until_ms: Option<i64>,
    /// 域侧当前状态的**元数据投影**，让人确认前能看清对象。
    pub current: serde_json::Value,
    pub confirmation: Confirmation,
    pub next: String,
}

/// 批量目标的集合指纹。排序去重后对整个集合做 SHA-256，审计里只出现
/// 这个 hash，既能把"预览的到底是哪一批人"钉死，又不把目标列表散落到
/// 每一条日志里。
pub(crate) fn batch_target_hash(targets: &[String]) -> String {
    crate::audit::digest(&serde_json::json!({"targets": targets}))
}

/// 批量危险动作的两阶段结果。
#[derive(Serialize)]
#[serde(untagged)]
pub enum BatchPrep {
    Preview(BatchPreview),
    Execute {
        targets: Vec<String>,
        target_hash: String,
    },
}

#[derive(Serialize)]
pub struct BatchPreview {
    pub action: String,
    pub reason: String,
    pub targets: Vec<String>,
    pub target_hash: String,
    pub total: usize,
    pub confirmation: Confirmation,
    pub next: String,
}

/// 确认令牌池。放内存里而不是库里：令牌活 5 分钟，进程重启后本来就该重来，
/// 落盘只会多一份"忘了清理"的垃圾。
#[derive(Clone)]
pub struct Confirmer {
    inner: Arc<Mutex<HashMap<String, Confirmation>>>,
    ttl_ms: i64,
}

impl Confirmer {
    pub fn new() -> Self {
        Self::with_ttl(CONFIRM_TTL_MS)
    }

    pub fn with_ttl(ttl_ms: i64) -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            ttl_ms: ttl_ms.max(1),
        }
    }

    /// 发一张新令牌。顺手清掉过期项：池子很小，但别让它无界增长。
    pub fn prepare(
        &self,
        action: &str,
        target: &str,
        reason: &str,
        until_ms: Option<i64>,
    ) -> Confirmation {
        self.prepare_with_state(action, target, reason, until_ms, None)
    }

    /// 带服务端当前状态的令牌。危险操作单目标走这条：预览时拿到的状态摘要
    /// 进指纹，确认时必须复读到同一份状态才放行。
    pub fn prepare_with_state(
        &self,
        action: &str,
        target: &str,
        reason: &str,
        until_ms: Option<i64>,
        current: Option<&serde_json::Value>,
    ) -> Confirmation {
        let now = now_ms();
        let confirmation = Confirmation {
            token: format!("cfm_{}", wxlike_platform::random_hex(16)),
            fingerprint: fingerprint_with_state(action, target, reason, until_ms, current),
            expires_at_ms: now + self.ttl_ms,
        };
        let mut pool = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        pool.retain(|_, c| c.expires_at_ms > now);
        pool.insert(confirmation.token.clone(), confirmation.clone());
        confirmation
    }

    /// 消费令牌。一次性 + 指纹绑定：重放、换对象、过期都会被拒，
    /// 且拒绝消息说清是哪一种。
    pub fn consume(&self, token: &str, fingerprint_want: &str) -> Result<()> {
        let mut pool = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = pool.remove(token) else {
            return Err(AdminError::bad_input(
                "确认令牌无效或已使用：危险操作要重新预览（POST 同一路径带 dry_run=1）",
            ));
        };
        if c.expires_at_ms <= now_ms() {
            return Err(AdminError::bad_input(
                "确认令牌已过期：重新预览（POST 同一路径带 dry_run=1）",
            ));
        }
        if c.fingerprint != fingerprint_want {
            return Err(AdminError::bad_input(
                "确认令牌与本次操作不匹配（对象/理由/时长变了）：重新预览后再确认",
            ));
        }
        Ok(())
    }
}

impl Default for Confirmer {
    fn default() -> Self {
        Self::new()
    }
}

/// 指纹 = 这次操作的可判定要素。理由也进来：改理由就是改处置依据，必须重新确认。
pub(super) fn fingerprint(
    action: &str,
    target: &str,
    reason: &str,
    until_ms: Option<i64>,
) -> String {
    fingerprint_with_state(action, target, reason, until_ms, None)
}

/// 危险操作的完整指纹：目标、动作、参数、理由**与服务端当前状态的摘要**。
/// `current` 只接受服务端复读后的白名单投影；客户端传值不会进入这里。
pub(super) fn fingerprint_with_state(
    action: &str,
    target: &str,
    reason: &str,
    until_ms: Option<i64>,
    current: Option<&serde_json::Value>,
) -> String {
    crate::audit::digest(&serde_json::json!({
        "action": action,
        "target": target,
        "reason": reason,
        "until_ms": until_ms,
        "current_digest": current.map(crate::audit::digest),
    }))
}

// ---------------------------------------------------------------------------
// 只读投影：E2EE 边界
// ---------------------------------------------------------------------------

pub use wxlike_core::privacy::METADATA_FIELDS;

/// 把域侧返回的对象投影成白名单元数据。非白名单字段一律丢弃，
/// 并在结果里标出丢了几个字段——运维要知道自己没看全。
pub(super) fn project(raw: &serde_json::Value) -> serde_json::Value {
    project_fields(raw, METADATA_FIELDS)
}

/// 设备预览只允许这些字段；`identity_key` 永不进入预览或指纹。
const DEVICE_VIEW_FIELDS: &[&str] = &[
    "device_id",
    "user_id",
    "platform",
    "label",
    "os_version",
    "app_version",
    "trust",
    "created_at",
    "last_seen",
    "revoked_at",
];

/// 群预览只允许治理需要的元数据。
const GROUP_VIEW_FIELDS: &[&str] = &[
    "group_id",
    "name",
    "state",
    "owner_uid",
    "visibility",
    "created_at",
];

/// 服务端当前状态的只读投影。域侧返回的视图本身就是白名单，这里再做一遍
/// 字段裁剪：即使上游以后多塞了字段，也不会进预览/指纹/审计。
pub(super) fn current_view(object_kind: &str, raw: &serde_json::Value) -> serde_json::Value {
    match object_kind {
        "user" => project(raw),
        "device" => project_fields(raw, DEVICE_VIEW_FIELDS),
        "group" => project_fields(raw, GROUP_VIEW_FIELDS),
        _ => project_fields(raw, &[]),
    }
}

fn project_fields(raw: &serde_json::Value, fields: &[&str]) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    let mut dropped = 0usize;
    if let Some(map) = raw.as_object() {
        for (k, v) in map {
            if fields.contains(&k.as_str()) {
                out.insert(k.clone(), v.clone());
            } else {
                dropped += 1;
            }
        }
    }
    out.insert("dropped_fields".into(), serde_json::json!(dropped));
    out.insert(
        "content_visible".into(),
        serde_json::json!("none: 后台不持有消息明文，也不请求它"),
    );
    serde_json::Value::Object(out)
}

// ---------------------------------------------------------------------------
// 工单状态机
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseState {
    Open,
    Triaged,
    Actioned,
    Rejected,
    Closed,
}

impl CaseState {
    pub fn as_str(self) -> &'static str {
        match self {
            CaseState::Open => "open",
            CaseState::Triaged => "triaged",
            CaseState::Actioned => "actioned",
            CaseState::Rejected => "rejected",
            CaseState::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(CaseState::Open),
            "triaged" => Some(CaseState::Triaged),
            "actioned" => Some(CaseState::Actioned),
            "rejected" => Some(CaseState::Rejected),
            "closed" => Some(CaseState::Closed),
            _ => None,
        }
    }

    /// 允许的流转。刻意不允许 `Open → Actioned`：处置前必须有人认领并写理由，
    /// 否则"谁判的、凭什么"就追不到。
    pub fn can_transition_to(self, next: CaseState) -> bool {
        matches!(
            (self, next),
            (CaseState::Open, CaseState::Triaged)
                | (CaseState::Open, CaseState::Rejected)
                | (CaseState::Triaged, CaseState::Actioned)
                | (CaseState::Triaged, CaseState::Rejected)
                | (CaseState::Actioned, CaseState::Closed)
                | (CaseState::Rejected, CaseState::Closed)
        )
    }

    pub fn is_terminal(self) -> bool {
        self == CaseState::Closed
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Case {
    pub id: String,
    pub kind: String,
    pub subject_kind: String,
    pub subject_id: String,
    pub state: String,
    pub reporter: String,
    pub assignee: String,
    pub reason: String,
    pub decision_reason: String,
    pub appeal_of: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

pub(super) const CASE_COLS: &str =
    "id, kind, subject_kind, subject_id, state, reporter, assignee, reason, \
     decision_reason, appeal_of, created_at, updated_at";

pub(super) fn row_to_case(row: &Row) -> std::result::Result<Case, wxlike_sqlstore::Error> {
    Ok(Case {
        id: row.get(0)?,
        kind: row.get(1)?,
        subject_kind: row.get(2)?,
        subject_id: row.get(3)?,
        state: row.get(4)?,
        reporter: row.get(5)?,
        assignee: row.get(6)?,
        reason: row.get(7)?,
        decision_reason: row.get(8)?,
        appeal_of: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get("updated_at")?,
    })
}

#[derive(Clone, Debug, Deserialize)]
pub struct NewCase {
    pub kind: String,
    pub subject_kind: String,
    pub subject_id: String,
    #[serde(default)]
    pub reporter: String,
    pub reason: String,
    #[serde(default)]
    pub appeal_of: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CaseFilter {
    pub state: Option<CaseState>,
    pub kind: Option<String>,
    pub subject_id: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<i64>,
}

// ---------------------------------------------------------------------------
// 服务
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct IdentityService {
    pub(super) store: Store,
    pub(super) audit: AuditLog,
    pub(super) port: Arc<dyn PlatformPort>,
    pub(super) stepup: StepUp,
    pub(super) confirmer: Confirmer,
}
