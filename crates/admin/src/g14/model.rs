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
use crate::commerce::CommerceService;
use crate::identity::{Confirmer, DirectPort, IdentityService, PlatformPort};
use crate::jobs::{JobService, PrivacyService, RateLimiter};
use crate::privacy_port::{DirectPrivacyPort, SharedPrivacyPort};
use crate::publishing::{ContentPort, DomainContentPort, PublishingService};
use crate::store::Store;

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
    /// 生产装配（#683 R2）：身份治理/隐私进程内直调平台域；commerce 走调用方
    /// 组合根已装配的真实 `wxlike-commerce`；发布持久化走 `wxlike-publishing`
    /// 域（PG 复用平台池的 `publishing` schema，非 PG 环境使用内存 SQLite 域）。
    pub fn with_direct(
        store: Store,
        platform: wxlike_platform::PlatformState,
        token: impl Into<String>,
        commerce: Arc<wxlike_commerce::Commerce>,
    ) -> crate::error::Result<Self> {
        let token = token.into();
        let identity: Arc<dyn PlatformPort> =
            Arc::new(DirectPort::new(platform.clone(), token.clone()));
        let domain = match platform.postgres_pool() {
            Some(pool) => Arc::new(wxlike_publishing::PublishingDomain::open_pg(
                pool.pool().clone(),
            )),
            None => Arc::new(wxlike_publishing::PublishingDomain::in_memory()?),
        };
        let content: Arc<dyn ContentPort> = Arc::new(DomainContentPort::new(domain.clone()));
        let privacy: SharedPrivacyPort = Arc::new(DirectPrivacyPort::new(platform, token));
        Ok(Self::assemble_services(
            store, identity, content, domain, commerce, privacy,
        ))
    }

    /// 测试/本地装配：身份端口由调用方给；发布与商业都使用真实域实现
    /// （发布用内存 SQLite 域，商业由组合根/测试传入真实 Commerce）。
    pub fn with_ports(
        store: Store,
        identity: Arc<dyn PlatformPort>,
        commerce: Arc<wxlike_commerce::Commerce>,
        privacy: SharedPrivacyPort,
    ) -> crate::error::Result<Self> {
        let domain = Arc::new(wxlike_publishing::PublishingDomain::in_memory()?);
        let content: Arc<dyn ContentPort> = Arc::new(DomainContentPort::new(domain.clone()));
        Ok(Self::assemble_services(
            store, identity, content, domain, commerce, privacy,
        ))
    }

    fn assemble_services(
        store: Store,
        identity: Arc<dyn PlatformPort>,
        content: Arc<dyn ContentPort>,
        publishing_domain: Arc<wxlike_publishing::PublishingDomain>,
        commerce: Arc<wxlike_commerce::Commerce>,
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
                publishing_domain,
                AuditLog::new(store.clone()),
                content,
                StepUp::new(store.clone()),
            ),
            commerce: CommerceService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                commerce,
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
    #[serde(default)]
    pub(super) name: Option<String>,
    #[serde(default)]
    pub(super) icon: Option<String>,
    #[serde(default)]
    pub(super) description: Option<String>,
    #[serde(default)]
    pub(super) origins: Vec<String>,
    #[serde(default)]
    pub(super) manifest_digest: String,
    #[serde(default)]
    pub(super) package_url: String,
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
