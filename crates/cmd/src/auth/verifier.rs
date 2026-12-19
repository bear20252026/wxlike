//! 令牌校验器：[`Verifier`] 的签名 / 时效 / 会话 / 来源校验，以及资源 scope 判定。
//!
//! 从原 `auth.rs` 按"令牌校验与资源授权"职责原样搬来；audience、会话绑定、
//! scope 只收窄与代理链衰减规则不变。

use super::*;

/// 令牌校验器：一个进程一份，绑定启动时的会话与来源。
#[derive(Clone, Debug)]
pub struct Verifier {
    /// 进程绑定的会话 id（`None` = 不绑定，仅本地 stdio 单用户场景）。
    pub bound_session: Option<String>,
    /// 允许的来源（远程 transport 的 Origin）。空 = 只允许无 Origin 的本地连接。
    pub allowed_origins: Vec<String>,
    /// 策略侧授予的 scope（与令牌取交集，**永不放宽**）。
    pub granted: ScopeSet,
}

impl Default for Verifier {
    fn default() -> Self {
        Self::new(None, Vec::new(), ScopeSet::default())
    }
}

impl Verifier {
    pub fn new(
        bound_session: Option<String>,
        allowed_origins: Vec<String>,
        granted: ScopeSet,
    ) -> Self {
        Self {
            bound_session,
            allowed_origins,
            granted,
        }
    }

    /// 校验声明并产出上下文。
    pub fn verify(
        &self,
        claims: &Claims,
        now: i64,
        origin: Option<&str>,
    ) -> Result<ActorContext, AuthError> {
        self.check_audience(&claims.aud)?;
        self.check_time(claims, now)?;
        if claims.sub.trim().is_empty() {
            return Err(AuthError::MissingSubject("sub"));
        }
        if claims.sid.trim().is_empty() {
            return Err(AuthError::MissingSubject("sid"));
        }
        self.check_session(&claims.sid)?;
        self.check_origin(origin)?;
        let scopes = self.effective_scopes(claims, now)?;
        // 角色**只**来自令牌里显式的 `roles` 声明（与 identity-v1 契约
        // `identity.rs` 的注释一致：`audience=admin` 只是受众枚举，不等于
        // admin 角色）。绝不能因为受众是 admin 就自动注入 `"admin"` 角色——
        // 那会让任何拿到 admin 受众令牌的普通 agent 直接通过
        // `Authorize` 的管理角色第二道锁。管理端签发 admin 角色时必须显式
        // 写进 `roles`，与管理端校验口径一致。
        let roles = claims.roles.clone();
        Ok(ActorContext {
            actor: claims.sub.clone(),
            session_id: claims.sid.clone(),
            scopes,
            roles,
            expires_at: claims.exp,
            on_behalf_of: claims.deleg.as_ref().map(|d| d.actor.clone()),
        })
    }

    /// 受众必须是 identity-v1 里的枚举值；否则就是"拿别人的令牌办自己的事"。
    fn check_audience(&self, actual: &str) -> Result<(), AuthError> {
        if actual == AUDIENCE_USER || actual == AUDIENCE_ADMIN {
            return Ok(());
        }
        Err(AuthError::AudienceMismatch {
            expected: AUDIENCE_USER,
            actual: actual.to_string(),
        })
    }

    fn check_time(&self, claims: &Claims, now: i64) -> Result<(), AuthError> {
        if claims.exp <= now {
            return Err(AuthError::Expired {
                exp: claims.exp,
                now,
            });
        }
        if claims.nbf > now {
            return Err(AuthError::NotYetValid {
                nbf: claims.nbf,
                now,
            });
        }
        Ok(())
    }

    fn check_session(&self, token_sid: &str) -> Result<(), AuthError> {
        match &self.bound_session {
            Some(bound) if bound != token_sid => Err(AuthError::SessionMismatch {
                bound: bound.clone(),
                token: token_sid.to_string(),
            }),
            _ => Ok(()),
        }
    }

    fn check_origin(&self, origin: Option<&str>) -> Result<(), AuthError> {
        let Some(origin) = origin else {
            return Ok(()); // 本地 stdio：没有 Origin
        };
        if self.allowed_origins.iter().any(|o| o == origin) {
            return Ok(());
        }
        Err(AuthError::DelegationRejected("origin not allowed"))
    }

    /// 有效 scope = 令牌 ∩ 策略授予；代理链只衰减。
    fn effective_scopes(&self, claims: &Claims, now: i64) -> Result<ScopeSet, AuthError> {
        let token = ScopeSet::parse(&claims.scope);
        if !token.invalid().is_empty() {
            return Err(AuthError::DelegationRejected("unparsable scope entry"));
        }
        let Some(deleg) = &claims.deleg else {
            return Ok(token.intersect(&self.granted));
        };
        self.check_delegation(deleg, &token, claims, now)?;
        let parent = ScopeSet::parse(&deleg.scope);
        Ok(token.intersect(&parent).intersect(&self.granted))
    }

    /// 代理只能衰减：范围 ⊆ 父范围、过期 ≤ 父过期、没有套娃。
    fn check_delegation(
        &self,
        deleg: &Delegation,
        token: &ScopeSet,
        claims: &Claims,
        now: i64,
    ) -> Result<(), AuthError> {
        if deleg.exp <= now {
            return Err(AuthError::DelegationRejected("delegation expired"));
        }
        if deleg.exp > claims.exp {
            return Err(AuthError::DelegationRejected(
                "delegation outlives the token",
            ));
        }
        if deleg.actor.trim().is_empty() {
            return Err(AuthError::DelegationRejected("delegation has no actor"));
        }
        let parent = ScopeSet::parse(&deleg.scope);
        // 父令牌 scope 里有解析失败的条目时必须 fail-closed：忽略 invalid 会让
        // 父范围被当成"只有合法条目"的宽松集合，代理链可能据此放大权限。
        if !parent.invalid().is_empty() {
            return Err(AuthError::DelegationRejected(
                "unparsable parent scope entry",
            ));
        }
        let widened = token
            .entries()
            .iter()
            .any(|s| !parent.allows(s.class, &s.selector));
        // 代理链只有一层：`Claims` 的 schema 里 `deleg` 不嵌套，
        // 所以"套娃代理"在解析阶段就消失了，不需要额外的深度计数。
        if widened {
            return Err(AuthError::DelegationRejected(
                "delegated scope wider than parent",
            ));
        }
        Ok(())
    }

    /// 每条命令的**资源级**判定：类别对 + 资源逐个匹配 + 管理角色。
    pub fn authorize(
        &self,
        ctx: &ActorContext,
        spec: &CommandSpec,
        params: &Value,
    ) -> Result<(), AuthError> {
        if spec.scope == ScopeClass::Admin && !ctx.is_admin() {
            return Err(AuthError::AdminRoleRequired(spec.id));
        }
        for resource in resources_in(spec, params) {
            if !ctx.scopes.allows(spec.scope, &resource) {
                return Err(AuthError::ScopeRequired {
                    class: spec.scope,
                    resource,
                });
            }
        }
        Ok(())
    }
}

/// 一条命令涉及哪些资源 id。`None` = 资源未知，按"必须显式 `*`"处理。
///
/// 这里刻意与 `policy::convs_in` 分开：那个是"会话白名单"，这个是"scope 资源"，
/// 两者回答的问题不同（一个是"有没有被允许"，一个是"被允许到什么范围"）。
///
/// 字段按命令声明的 scope 类别逐个覆盖（#655 问题 4）：
/// * Conversation：`conv` / `from_conv` / `to_conv`（转发双会话）；
/// * Content：`community`；
/// * Media：`video_id` / `job_id` / `upload_id` / `object_id` / `viewer`
///   （上传会话与对象授权此前漏检，`media.upload.get` 等只靠 `*` 兜底，窄 scope
///   无法逐资源收窄；`viewer` 是上报的观看者标识，同属 Media 类危险字段）；
/// * Account：`user_id` / `to_user_id` / `req_id` / `to_handle` / `to_phone`
///   （好友申请目标与申请 id 此前漏检）；
/// * Payment / Admin：catalog 中无带资源参数的命令（HumanOnly），空列表走下面的
///   `*` 兜底，要求 `payment:*` / `admin:*`。
///
/// 只收集字符串标量；数组型 id（如 `user_ids`）属于会话内成员，由会话边界与
/// 服务端成员鉴权覆盖，不在此按 `conv:` 选择器误判。
fn resources_in(spec: &CommandSpec, params: &Value) -> Vec<String> {
    let keys: &[&str] = match spec.scope {
        ScopeClass::Conversation => &["conv", "from_conv", "to_conv"],
        ScopeClass::Content => &["community"],
        ScopeClass::Media => &[
            "video_id",
            "job_id",
            "upload_id",
            "object_id",
            "viewer",
        ],
        ScopeClass::Account => &[
            "user_id",
            "to_user_id",
            "req_id",
            "to_handle",
            "to_phone",
        ],
        ScopeClass::Payment | ScopeClass::Admin => &[],
    };
    let mut out: Vec<String> = keys
        .iter()
        .filter_map(|k| params.get(*k).and_then(Value::as_str))
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect();
    if out.is_empty() {
        // 命令声明了资源类别却拿不到任何资源 id（缺字段/类型不符/空串）：
        // 要求 `类别:*`，不给"缺字段即默认放行"。
        out.push("*".to_string());
    }
    out
}
