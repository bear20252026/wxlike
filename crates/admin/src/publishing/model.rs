use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::{AdminError, Result};

// ---------------------------------------------------------------------------
// 域侧端口
// ---------------------------------------------------------------------------

/// 发布域命令。四个动作各对应一个上游端点。
#[async_trait]
pub trait ContentPort: Send + Sync {
    /// 下架 / 恢复 / 放行。`state` 取 `approved` / `taken_down`。
    async fn set_visibility(
        &self,
        actor: &str,
        subject_kind: &str,
        subject_id: &str,
        state: &str,
        note: &str,
        idempotency_key: &str,
    ) -> Result<String>;
    /// 给小程序包签名，返回签名串（真实实现由 G07 的签名服务产出）。
    async fn sign_package(
        &self,
        actor: &str,
        app_id: &str,
        version: &str,
        idempotency_key: &str,
    ) -> Result<String>;
    /// 发布一个已签名的版本。
    async fn publish_release(
        &self,
        actor: &str,
        app_id: &str,
        version: &str,
        signature: &str,
        idempotency_key: &str,
    ) -> Result<String>;
    /// 撤回已发布的版本。
    async fn revoke_release(
        &self,
        actor: &str,
        app_id: &str,
        version: &str,
        reason: &str,
        idempotency_key: &str,
    ) -> Result<String>;
}

/// 真实发布域端口：四个动作落 `wxlike-publishing` 域台账/状态并同步运行时投影
/// （`runtime_visibility`），`/api/miniapps` 与 `/api/services` 直接读取域内结果。
pub struct DomainContentPort {
    domain: std::sync::Arc<wxlike_publishing::PublishingDomain>,
}

impl DomainContentPort {
    pub fn new(domain: std::sync::Arc<wxlike_publishing::PublishingDomain>) -> Self {
        Self { domain }
    }
}

#[async_trait]
impl ContentPort for DomainContentPort {
    async fn set_visibility(
        &self,
        actor: &str,
        subject_kind: &str,
        subject_id: &str,
        state: &str,
        note: &str,
        idempotency_key: &str,
    ) -> Result<String> {
        self.domain
            .set_visibility(
                actor,
                subject_kind,
                subject_id,
                state,
                note,
                idempotency_key,
                crate::read::now_ms(),
            )
            .await
            .map_err(AdminError::from)
    }
    async fn sign_package(
        &self,
        actor: &str,
        app_id: &str,
        version: &str,
        idempotency_key: &str,
    ) -> Result<String> {
        self.domain
            .release_command(
                "sign",
                actor,
                app_id,
                version,
                idempotency_key,
                crate::read::now_ms(),
            )
            .await
            .map_err(AdminError::from)
    }
    async fn publish_release(
        &self,
        actor: &str,
        app_id: &str,
        version: &str,
        _signature: &str,
        idempotency_key: &str,
    ) -> Result<String> {
        self.domain
            .release_command(
                "publish",
                actor,
                app_id,
                version,
                idempotency_key,
                crate::read::now_ms(),
            )
            .await
            .map_err(AdminError::from)
    }
    async fn revoke_release(
        &self,
        actor: &str,
        app_id: &str,
        version: &str,
        _reason: &str,
        idempotency_key: &str,
    ) -> Result<String> {
        self.domain
            .release_command(
                "revoke",
                actor,
                app_id,
                version,
                idempotency_key,
                crate::read::now_ms(),
            )
            .await
            .map_err(AdminError::from)
    }
}

// ---------------------------------------------------------------------------
// 审核规则版本
// ---------------------------------------------------------------------------

/// 审核规则版本表。规则本身归 G05（内容策略），这里只登记"这一版是按哪份规则判的"，
/// 让事后复核能对上口径。
pub(super) const RULES: &[(&str, &str)] = &[
    ("content", "content-policy-2026.10"),
    ("mini", "mini-review-2026.09"),
    ("service", "service-catalog-2026.10"),
];

pub(super) fn rule_version_for(kind: &str) -> Option<&'static str> {
    RULES.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v)
}

#[derive(Clone, Debug, Serialize)]
pub struct RuleInfo {
    pub kind: &'static str,
    pub version: &'static str,
}

pub fn rules() -> Vec<RuleInfo> {
    RULES
        .iter()
        .map(|(kind, version)| RuleInfo { kind, version })
        .collect()
}

// ---------------------------------------------------------------------------
// 审核队列
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    Pending,
    Approved,
    Rejected,
    TakenDown,
}

impl ItemState {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemState::Pending => "pending",
            ItemState::Approved => "approved",
            ItemState::Rejected => "rejected",
            ItemState::TakenDown => "taken_down",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(ItemState::Pending),
            "approved" => Some(ItemState::Approved),
            "rejected" => Some(ItemState::Rejected),
            "taken_down" => Some(ItemState::TakenDown),
            _ => None,
        }
    }

    /// 状态机：审批只能从 pending 出发；下架只能针对已通过的；恢复回 approved。
    pub fn allows(self, decision: Decision) -> bool {
        matches!(
            (self, decision),
            (ItemState::Pending, Decision::Approve) | (ItemState::Pending, Decision::Reject)
        ) || matches!(
            (self, decision),
            (ItemState::Approved, Decision::TakeDown) | (ItemState::TakenDown, Decision::Restore)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Approve,
    Reject,
    TakeDown,
    Restore,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::Reject => "reject",
            Decision::TakeDown => "take_down",
            Decision::Restore => "restore",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "approve" => Some(Decision::Approve),
            "reject" => Some(Decision::Reject),
            "take_down" => Some(Decision::TakeDown),
            "restore" => Some(Decision::Restore),
            _ => None,
        }
    }

    /// 会改线上状态的两类动作要 step-up（`reject` 只是留在队列里，不动线上）。
    pub fn needs_step_up(self) -> bool {
        matches!(self, Decision::TakeDown | Decision::Restore)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub subject_id: String,
    pub version: String,
    pub rule_version: String,
    pub state: String,
    pub submitted_by: String,
    pub decided_by: Option<String>,
    pub reason: String,
    pub created_at: i64,
    pub decided_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Submission {
    pub kind: String,
    pub subject_id: String,
    pub version: String,
    /// 幂等键。同一个 `idem` 重放不会产生第二条待审项。
    pub idem: String,
}

#[derive(Clone, Debug, Default)]
pub struct QueueFilter {
    pub kind: Option<String>,
    pub state: Option<ItemState>,
    pub limit: Option<usize>,
    pub offset: Option<i64>,
}

// ---------------------------------------------------------------------------
// 小程序发行
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseState {
    Draft,
    /// 已预占、正在调用签名服务。进程中断时由 reconcile 退回 draft。
    Signing,
    Signed,
    /// 已预占、正在调用发布服务。进程中断时由 reconcile 退回 signed。
    Publishing,
    Published,
    /// 已预占、正在调用撤回服务。进程中断时由 reconcile 退回 published。
    Revoking,
    Revoked,
}

impl ReleaseState {
    pub fn as_str(self) -> &'static str {
        match self {
            ReleaseState::Draft => "draft",
            ReleaseState::Signing => "signing",
            ReleaseState::Signed => "signed",
            ReleaseState::Publishing => "publishing",
            ReleaseState::Published => "published",
            ReleaseState::Revoking => "revoking",
            ReleaseState::Revoked => "revoked",
        }
    }

    pub(super) fn parse(s: &str) -> Option<Self> {
        match s {
            "draft" => Some(ReleaseState::Draft),
            "signing" => Some(ReleaseState::Signing),
            "signed" => Some(ReleaseState::Signed),
            "publishing" => Some(ReleaseState::Publishing),
            "published" => Some(ReleaseState::Published),
            "revoking" => Some(ReleaseState::Revoking),
            "revoked" => Some(ReleaseState::Revoked),
            _ => None,
        }
    }
}

/// 管理面登记的真实小程序目录/包元数据；空字段不伪造。
#[derive(Clone, Debug, Default)]
pub struct ReleaseManifest {
    pub name: Option<String>,
    pub icon: Option<String>,
    pub description: Option<String>,
    pub origins: Vec<String>,
    pub manifest_digest: String,
    pub package_url: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Release {
    pub id: String,
    pub app_id: String,
    pub version: String,
    pub state: String,
    pub signed_by: Option<String>,
    pub published_by: Option<String>,
    /// 只回签名摘要，不把整串签名放进列表。
    pub signature_digest: String,
    pub manifest_digest: String,
    pub package_url: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ServiceConfig {
    pub service_id: String,
    pub title: String,
    pub category: String,
    pub regions: Vec<String>,
    pub enabled: bool,
    /// vault 引用。回执里永远只有它，没有密钥本体。
    pub key_ref: String,
    /// 有没有配密钥——只有这一个布尔，足够前台显示"已配置"。
    pub secret_configured: bool,
    pub version: i64,
    pub updated_at: i64,
    pub updated_by: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ServicePatch {
    pub title: String,
    pub category: String,
    #[serde(default)]
    pub regions: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    pub key_ref: String,
}

/// 密钥引用必须是 `vault://` 形式。**拒绝明文**是这一层唯一的防线：
/// 一旦允许贴 `sk_live_...`，它就会进库、进备份、进审计导出。
pub(super) fn check_key_ref(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AdminError::bad_input(
            "key_ref 不能为空：没有密钥就填 vault://… 的占位引用",
        ));
    }
    if !trimmed.starts_with("vault://") {
        return Err(AdminError::bad_input(
            "key_ref 只能是 vault:// 引用：后台不接收密钥明文（明文会进库、进备份、进导出）",
        ));
    }
    if trimmed.chars().count() > 200 {
        return Err(AdminError::bad_input("key_ref 过长（上限 200 字符）"));
    }
    Ok(trimmed.to_string())
}
