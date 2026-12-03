//! G14 运行时装配、共享模型与 HTTP 请求 DTO。
//!
//! [`G14`] 是五个域服务（身份 / 发布 / 商务 / 作业 / 隐私）的运行时容器；
//! 各 `*Body` 是路由请求体，[`Traced`] 是统一响应外壳，[`ACCESS_MODEL`] 与
//! [`audiences`] 是准入模型的文档化常量。handler 与准入逻辑在 `helpers` 与
//! 各域子模块中。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::accounts::Session;
use crate::audit::AuditLog;
use crate::auth::{Audience, StepUp};
use crate::commerce::{CommerceService, HttpMoneyPort, JournalLine, MoneyPort};
use crate::identity::{Confirmer, HttpPort, IdentityService, PlatformPort};
use crate::jobs::{JobService, PrivacyService, RateLimiter};
use crate::privacy_port::{HttpPrivacyPort, SharedPrivacyPort};
use crate::publishing::{ContentPort, HttpContentPort, PublishingService};
use crate::store::Store;
use crate::upstream::Upstream;

/// G14 的全部运行时依赖。装配一次，路由之间共享。
#[derive(Clone)]
pub struct G14 {
    pub audit: AuditLog,
    pub stepup: StepUp,
    pub identity: IdentityService,
    pub publishing: PublishingService,
    pub commerce: CommerceService,
    pub jobs: JobService,
    pub privacy: PrivacyService,
    pub limiter: Arc<RateLimiter>,
}

impl G14 {
    /// 生产装配：三个端口全部走 HTTP 转发（域侧在平台进程里）。
    pub fn with_http(store: Store, upstream: Upstream) -> Self {
        Self {
            audit: AuditLog::new(store.clone()),
            stepup: StepUp::new(store.clone()),
            identity: IdentityService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpPort::new(upstream.clone())),
                StepUp::new(store.clone()),
            ),
            publishing: PublishingService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpContentPort::new(upstream.clone())),
                StepUp::new(store.clone()),
            ),
            commerce: CommerceService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpMoneyPort::new(upstream.clone())),
                StepUp::new(store.clone()),
            ),
            jobs: JobService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpPort::new(upstream.clone())),
            ),
            privacy: PrivacyService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                StepUp::new(store),
                Arc::new(HttpPrivacyPort::new(upstream)),
            ),
            limiter: Arc::new(RateLimiter::new(60, 2.0)),
        }
    }

    /// 测试/联调装配：端口由调用方给（[`crate::identity::FixturePort`] 等）。
    pub fn with_ports(
        store: Store,
        identity: Arc<dyn PlatformPort>,
        content: Arc<dyn ContentPort>,
        money: Arc<dyn MoneyPort>,
        privacy: SharedPrivacyPort,
    ) -> Self {
        Self {
            audit: AuditLog::new(store.clone()),
            stepup: StepUp::new(store.clone()),
            identity: IdentityService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                identity.clone(),
                StepUp::new(store.clone()),
            )
            .with_confirmer(Confirmer::new()),
            publishing: PublishingService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                content,
                StepUp::new(store.clone()),
            ),
            commerce: CommerceService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                money,
                StepUp::new(store.clone()),
            ),
            jobs: JobService::new(store.clone(), AuditLog::new(store.clone()), identity),
            privacy: PrivacyService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                StepUp::new(store),
                privacy,
            ),
            limiter: Arc::new(RateLimiter::new(ADMIN_RATE_CAPACITY, ADMIN_RATE_PER_SECOND)),
        }
    }

    pub fn store_audit(&self) -> &AuditLog {
        &self.audit
    }
}
const ADMIN_RATE_CAPACITY: u32 = 600;
const ADMIN_RATE_PER_SECOND: f64 = 600.0;
/// 一个请求的凭据解析结果。
pub(super) struct Caller {
    pub(super) session: Session,
}
#[derive(Deserialize)]
pub(super) struct StepUpBody {
    pub(super) code: String,
}
#[derive(Deserialize)]
pub(super) struct NewCaseBody {
    pub(super) kind: String,
    pub(super) subject_kind: String,
    pub(super) subject_id: String,
    #[serde(default)]
    pub(super) reporter: String,
    pub(super) reason: String,
    #[serde(default)]
    pub(super) appeal_of: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct TransitionBody {
    pub(super) state: String,
    pub(super) reason: String,
    #[serde(default)]
    pub(super) assignee: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct DangerBody {
    pub(super) reason: String,
    #[serde(default)]
    pub(super) until_ms: Option<i64>,
    #[serde(default)]
    pub(super) confirm: Option<String>,
    #[serde(default)]
    pub(super) action: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct BatchBody {
    pub(super) reason: String,
    pub(super) targets: Vec<String>,
    #[serde(default)]
    pub(super) confirm: Option<String>,
}
#[derive(Deserialize)]
pub(super) struct SubmissionBody {
    pub(super) kind: String,
    pub(super) subject_id: String,
    pub(super) version: String,
    /// 无 `submitted_by`：归因只取会话里的 actor。客户端多塞这个字段会被
    /// serde 忽略，不能借此改写"谁提交的"（M-11）。
    pub(super) idem: String,
}
#[derive(Deserialize)]
pub(super) struct DecideBody {
    pub(super) decision: String,
    pub(super) reason: String,
}
#[derive(Deserialize)]
pub(super) struct ReleaseBody {
    pub(super) version: String,
    pub(super) idem: String,
}
#[derive(Deserialize)]
pub(super) struct ReasonBody {
    #[serde(default)]
    pub(super) reason: String,
}
#[derive(Deserialize)]
pub(super) struct RefundBody {
    pub(super) amount_cents: i64,
    pub(super) reason: String,
    pub(super) idem: String,
}
#[derive(Deserialize)]
pub(super) struct ApproveBody {
    pub(super) note: String,
}
#[derive(Deserialize)]
pub(super) struct ResolveBody {
    pub(super) decision: String,
    pub(super) note: String,
}
#[derive(Deserialize)]
pub(super) struct JournalBody {
    pub(super) entry_no: String,
    pub(super) memo: String,
    pub(super) source: String,
    pub(super) lines: Vec<JournalLine>,
}
#[derive(Deserialize)]
pub(super) struct PrivacyBody {
    pub(super) user_id: String,
    pub(super) kind: String,
    pub(super) reason: String,
}
/// 响应里带 trace 的统一形状（供文档与前端约定）。
#[derive(Serialize)]
pub struct Traced<T: Serialize> {
    pub trace: String,
    pub data: T,
}

/// 供测试与文档引用的一句话说明：这套路由的准入模型是什么。
pub const ACCESS_MODEL: &str = concat!(
    "读：运营静态令牌或后台会话；写：后台会话 + 资源矩阵 + 限流；",
    "敏感动作：额外步进验证（TOTP，窗口 15 分钟）",
);

/// 仅用于编译期检查 `Audience` 与准入说明一致（防止有人删掉 audience 判定却留着文档）。
pub fn audiences() -> [Audience; 4] {
    [
        Audience::Operator,
        Audience::AdminSession,
        Audience::EndUser,
        Audience::Unknown,
    ]
}
