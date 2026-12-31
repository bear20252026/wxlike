//! G14 跨切面辅助：凭据准入（读 / 写 / 步进验证）、越权留痕、query 宽容解析、
//! 商户视野 [`scope_of`]，以及 base 组路由 handler（授权矩阵 / 步进验证 /
//! 审计查询 / 审计校验 / 健康看板）。
//!
//! 准入实现只有一处：[`read_via`] / [`write_via`] / [`session_via`]，
//! 各域 handler 经 [`read_role`] / [`write_caller`] 薄壳调用。

use std::sync::Arc;

use axum::extract::{Query, State};
use axum::Json;

use crate::audit::Filter as AuditFilter;
use crate::auth::Role;
use crate::auth::{self, Action, Audience, Resource};
use crate::commerce::MerchantScope;
use crate::error::{AdminError, Result};
use crate::jobs::health_summary;
use crate::offload::offload;
use wxlike_platform::extract::ApiJson;

use super::model::{Caller, StepUpBody};
use super::Shared;

/// 追踪 id 用 `Arc<str>`：handler 把准入/域调用整段搬进 blocking 池（ADR-28）时，
/// 闭包要拿走一份 trace，响应里还要回显同一份——clone 的是指针，不是字符串。
pub(super) fn new_trace() -> Arc<str> {
    Arc::from(format!("g14_{}", wxlike_platform::random_hex(8)))
}

// ---------------------------------------------------------------------------
// 认证（一处实现，一种接法）
// ---------------------------------------------------------------------------
//
// [`auth::from_parts`] 是唯一的凭据→身份判定，两条路共用：
//
// * 路由层的 `auth::gate`：跑在**任何 body 解析之前**（#245 的顺序契约由它保证）；
// * handler 参数上的 `auth::AdminAuth`：本卡全部路由都用这种。结论由门那里
//   复用（见 `from_parts` 开头的 extensions 检查），不重复查会话表。
//
// 以前还有一条"老接法"：handler 收 `HeaderMap`、自己调 `admit()`。整条删掉，
// 因为它有三个问题：
//
// 1. `auth::authenticate` 是**同步**的，会碰 SQLite——它跑在 async 上下文里，
//    违反 ADR-28（会碰库的那一段必须整段进阻塞池）；
// 2. 门已经查过一次会话表，它再查一次，纯多一次锁竞争；
// 3. "凭据先于请求体"在它那里靠 handler 自己把准入写在体第一行——而 axum
//    的参数提取发生在 handler 体之前，那一行其实跑在 `ApiJson` 之后，
//    等于没有（#245 就是这么被发现的）。
//
// 提取器按参数顺序执行，所以 `incoming: auth::AdminAuth` 必须写在任何
// `ApiJson` 之前——本卡所有 handler 都已经是这个顺序。

/// 读面的角色：静态令牌按 `viewer` 的读面处理——能看运营面板，
/// 但看不到隐私请求这类逐人数据。
pub(super) fn read_via(incoming: &auth::AdminAuth, resource: Resource) -> Result<Role> {
    match &incoming.session {
        None => Ok(Role::Viewer),
        Some(session) => {
            auth::require(session.role, resource, Action::Read)?;
            Ok(session.role)
        }
    }
}

/// 留痕用的 `(actor, role)`。静态令牌给 [`auth::OPERATOR_ACTOR`]，不留空串。
pub(super) fn actor_role(incoming: &auth::AdminAuth) -> (String, Role) {
    (incoming.actor().to_string(), incoming.role())
}

/// 写：必须是后台会话 + 角色矩阵 + 限流。`incoming` 已经认证过。
pub(super) fn write_via(
    app: &Shared,
    incoming: &auth::AdminAuth,
    resource: Resource,
    action: Action,
    trace: &str,
) -> Result<Caller> {
    let session = match incoming.writer() {
        Ok(session) => session.clone(),
        Err(err) => {
            // 静态令牌试着写也是越权尝试：同样要留痕，否则"运维令牌被人捡到
            // 后试过哪些动作"这条线索根本不存在。
            let actor = incoming.actor();
            let role = incoming.audience.as_str();
            return Err(denial(app, actor, role, resource, action, trace, err));
        }
    };
    let caller = Caller { session };
    app.g14().limiter.check(&caller.session.actor)?;
    // H-08：G14 的所有写入口统一要求本次登录真的验过动态码。旧 /api/op
    // 路径早已把 session.mfa 传进 rbac，新路径以前漏了这一步。
    if !caller.session.mfa {
        let err = AdminError::MfaRequired(
            "G14 写操作需要 MFA 会话：请重新登录并完成动态码验证（POST /api/login）".into(),
        );
        return Err(denial(
            app,
            &caller.session.actor,
            caller.session.role.as_str(),
            resource,
            action,
            trace,
            err,
        ));
    }
    if let Err(err) = auth::require(caller.session.role, resource, action) {
        return Err(denial(
            app,
            &caller.session.actor,
            caller.session.role.as_str(),
            resource,
            action,
            trace,
            err,
        ));
    }
    // #654 HIGH 7：敏感动作的 step-up 窗口必须绑定**当前会话**，不能只按账号继承。
    // 域服务内的 `stepup.require(actor, …)` 是纵深防御，HTTP 写闸门在此做会话归属
    // 校验，挡住"同账号另一会话复用窗口"。生产平台会话用平台 `sid` 作键；本地回退
    // 会话（无平台 sid，仅 dev/未装配平台句柄）由 [`session_step_key`] 退化为稳定的
    // `local:<account_id>` 键——与 `/api/g14/session/stepup` 开窗时调用的是同一函数，
    // 因此本地回退同样过本闸，不再因空 sid 跳过 HTTP 会话闸（#654 返工 MEDIUM：
    // 旧实现对空 sid 直接跳过，只剩域内账号级校验）。
    if action.needs_step_up() {
        let key = session_step_key(&caller.session);
        app.g14()
            .stepup
            .require_session(&caller.session.actor, &key, action)?;
    }
    // H-08：角色够 ≠ 可以写。上面已经确认 mfa，无需要求第二次。
    Ok(caller)
}

/// 步进窗口绑定的会话键：平台会话用 `sid`；本地回退会话（`sid=None`，仅 dev/
/// 未装配平台句柄）退化为 `local:<account_id>`。生产平台会话一定有 sid。
pub(super) fn session_step_key(session: &crate::accounts::Session) -> String {
    session
        .sid
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("local:{}", session.account_id))
}

/// 记录越权尝试并原样返回错误，避免每个分支重复展开。
pub(super) fn denial(
    app: &Shared,
    actor: &str,
    role: &str,
    resource: Resource,
    action: Action,
    trace: &str,
    err: AdminError,
) -> AdminError {
    record_denial(app, actor, role, resource, action, trace, &err);
    err
}

/// 越权尝试落一条 `Denied` 审计。
///
/// 写失败**不改变准入结论**（该 403 还是 403），但绝不静默：
/// [`crate::audit::AuditLog::append_denied`] 会计数，
/// `/api/g14/audit/verify` 的 `append_failures` 能看到掉了几条。
pub(super) fn record_denial(
    app: &Shared,
    actor: &str,
    role: &str,
    resource: Resource,
    action: Action,
    trace: &str,
    err: &AdminError,
) {
    app.g14().audit.append_denied(
        crate::audit::Draft::new(actor, role, "g14.denied", resource.as_str(), "")
            .reason("权限不足")
            .trace(trace)
            .outcome(crate::audit::Outcome::Denied)
            .detail(serde_json::json!({
                "action": action.as_str(),
                "error": err.to_string(),
            })),
    );
}

/// 只校验"是后台会话"：步进验证管的是会话本身，不针对某个资源。
/// 用资源矩阵去卡它会让"publisher 想签包先要 audit 读权限"这种荒唐事发生。
pub(super) fn session_via(app: &Shared, incoming: &auth::AdminAuth) -> Result<Caller> {
    if incoming.audience == Audience::Operator {
        return Err(AdminError::Forbidden(
            "静态令牌不能开步进验证窗口：用登录后的会话".into(),
        ));
    }
    let session = incoming.session.clone().ok_or(AdminError::SessionExpired)?;
    app.g14().limiter.check(&session.actor)?;
    Ok(Caller { session })
}

// --- 判定薄壳：身份结论由提取器给，这里只做"角色够不够" ---
//
// `trace` 只用于越权留痕（`record_denial`），不是认证参数。

pub(super) fn write_caller(
    app: &Shared,
    incoming: &auth::AdminAuth,
    resource: Resource,
    action: Action,
    trace: &str,
) -> Result<Caller> {
    write_via(app, incoming, resource, action, trace)
}

/// 读也要角色够（`viewer` 能看的面里没有 `privacy`）。
///
/// **被拒的读同样留痕**：写路径早就调 [`record_denial`]，读路径以前只
/// `let _ = trace;` 把追踪 id 丢掉——于是"谁试过看哪些面"这条线索根本不存在，
/// 而越权探测恰恰多半是读。这里 actor / role / trace 全都拿得到，没有借口。
pub(super) fn read_role(
    app: &Shared,
    incoming: &auth::AdminAuth,
    resource: Resource,
    trace: &str,
) -> Result<Role> {
    read_via(incoming, resource).inspect_err(|err| {
        let (actor, role) = actor_role(incoming);
        record_denial(
            app,
            &actor,
            role.as_str(),
            resource,
            Action::Read,
            trace,
            err,
        );
    })
}

// ---------------------------------------------------------------------------
// 身份与审计（本卡的路由：凭据由提取器给，handler 不再自己刨 header）
// ---------------------------------------------------------------------------

pub(super) async fn matrix(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let ttl = offload(move || {
        read_via(&incoming, Resource::Audit)?;
        Ok(app.g14().stepup.ttl_ms())
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "grants": auth::grants(),
        "roles": Role::NAMES,
        "step_up_ttl_ms": ttl,
    })))
}
/// 步进验证。这条路由的 body 里有**动态码**，所以顺序尤其重要：
/// 提取器先跑，未认证的请求只会拿到 401/403，不会拿到
/// `missing field \`code\``（那等于告诉外人"这里的字段叫 code"）。
pub(super) async fn stepup_verify(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<StepUpBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let state = offload(move || {
        let caller = session_via(&app, &incoming)?;
        let key = session_step_key(&caller.session);
        app.g14()
            .stepup
            .verify(app.accounts(), &caller.session.actor, &key, &body.code)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "stepup": state}),
    ))
}

pub(super) async fn stepup_state(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let state = offload(move || {
        let caller = session_via(&app, &incoming)?;
        let key = session_step_key(&caller.session);
        app.g14()
            .stepup
            .state_for_session(&caller.session.actor, &key)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "stepup": state}),
    ))
}

pub(super) async fn audit_query(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let page = offload(move || {
        read_via(&incoming, Resource::Audit)?;
        let filter = AuditFilter {
            actor: qstr(&q, "actor"),
            action: qstr(&q, "action"),
            object_kind: qstr(&q, "object_kind"),
            object_id: qstr(&q, "object_id"),
            outcome: qstr(&q, "outcome").and_then(|v| match v.as_str() {
                "ok" => Some(crate::audit::Outcome::Ok),
                "denied" => Some(crate::audit::Outcome::Denied),
                "failed" => Some(crate::audit::Outcome::Failed),
                _ => None,
            }),
            from: qint(&q, "from"),
            to: qint(&q, "to"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().audit.query(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

pub(super) async fn audit_verify(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let report = offload(move || {
        read_via(&incoming, Resource::Audit)?;
        app.g14().audit.verify()
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "chain": report}),
    ))
}

pub(super) async fn health(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let review_items = app.g14().publishing.health_count().await?;
    let summary = offload(move || {
        read_role(&app, &incoming, Resource::Health, &t)?;
        let mut summary = health_summary(app.store(), app.g14().store_audit(), app.uptime_ms())?;
        let (refunds, recon_diffs) = app.g14().commerce.health_counts()?;
        summary.counts.insert("refunds", refunds);
        summary.counts.insert("recon_diffs", recon_diffs);
        summary.counts.insert("review_items", review_items);
        Ok(summary)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "health": summary}),
    ))
}
/// 商户视野。默认全量；`?as_merchant=<id>` 只有超管能用，用来复现"商户只看自己"。
pub(super) fn scope_of(
    q: &std::collections::HashMap<String, String>,
    role: Role,
) -> Result<MerchantScope> {
    let Some(id) = qstr(q, "as_merchant") else {
        return Ok(MerchantScope::All);
    };
    if role != Role::Superadmin {
        return Err(AdminError::Forbidden(
            "as_merchant 只有 superadmin 能用（商户自助账号走独立的 scope 绑定）".into(),
        ));
    }
    crate::target::check_target(&id)?;
    Ok(MerchantScope::Only(id))
}
// ---------------------------------------------------------------------------
// 查询参数（与 http.rs 同一套宽容度）
// ---------------------------------------------------------------------------

pub(super) fn qstr(q: &std::collections::HashMap<String, String>, key: &str) -> Option<String> {
    q.get(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(super) fn qint(q: &std::collections::HashMap<String, String>, key: &str) -> Option<i64> {
    qstr(q, key).and_then(|v| v.parse().ok())
}

pub(super) fn qusize(q: &std::collections::HashMap<String, String>, key: &str) -> Option<usize> {
    qstr(q, key).and_then(|v| v.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(sid: Option<&str>) -> crate::accounts::Session {
        crate::accounts::Session {
            account_id: "acct-1".to_string(),
            actor: "ops".to_string(),
            role: Role::Superadmin,
            mfa: true,
            expires_at: 0,
            sid: sid.map(str::to_string),
            platform_user_id: None,
            platform: false,
        }
    }

    #[tokio::test]
    async fn session_step_key_prefers_platform_sid() {
        assert_eq!(
            session_step_key(&session(Some("sid-xyz"))),
            "sid-xyz",
            "生产平台会话必须用平台 sid 绑定步进窗口"
        );
    }

    #[tokio::test]
    async fn session_step_key_falls_back_to_stable_local_key() {
        // 无 sid（本地回退）与空串 sid 都退化为同一稳定键，保证开窗/校验一致，
        // 且不会因为空 sid 而让 HTTP 会话闸被跳过。
        assert_eq!(session_step_key(&session(None)), "local:acct-1");
        assert_eq!(session_step_key(&session(Some(""))), "local:acct-1");
    }
}
