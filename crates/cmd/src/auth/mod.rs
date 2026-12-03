//! 会话授权与资源 scope：**MCP/CLI 不是第二个授权中心**，而是同一条链的前哨。
//!
//! 这一层的职责只有四件，任何一件失效都会变成真实的越权：
//!
//! 1. **audience 必须是 identity-v1 的枚举值**（`user` / `admin`）：
//!    拿到"发给别的服务"的令牌直接透传，是最常见的 MCP 事故（token passthrough）；
//! 2. **主体与会话绑定**：`sub` 是 actor，`sid` 是登录会话；进程启动时绑定的
//!    会话必须与令牌一致，跨用户复用会话 id 一律拒；
//! 3. **scope 只收窄、不放大**：有效 scope = 令牌 scope ∩ 策略授予；
//!    代理链（agent 代表用户）只能衰减，不能加长；
//! 4. **资源再校验**：每个会话/内容/媒体资源都按 scope 逐个匹配，
//!    不是"有会话 scope 就能操作所有会话"。
//!
//! 服务端仍然会**再次**鉴权——这里做的是"别把注定被拒的请求发出去"，
//! 以及"别把不该进日志的东西写进日志"（[`Secret`] 的 Debug 只打指纹）。

use serde_json::Value;

use crate::catalog::{Capability, CommandSpec, ScopeClass};
use crate::policy::glob_match;

mod error;
mod gate;
mod identity;
mod probe;
mod scope;
mod verifier;

pub use error::AuthError;
pub use gate::{guard_channel, guard_provenance, AuthGate, Channel, Provenance};
pub use identity::{ActorContext, Claims, Delegation, Secret, AUDIENCE_ADMIN, AUDIENCE_USER};
pub use probe::{context_from_parts, probe_params, required_scope};
pub use scope::{Scope, ScopeSet};
pub use verifier::Verifier;

pub(in crate::auth) use scope::short_class;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;
    use serde_json::json;

    const NOW: i64 = 1_700_000_000;

    fn claims(scope: &str) -> Claims {
        Claims {
            sub: "u-alice".into(),
            sid: "s-1".into(),
            aud: AUDIENCE_USER.into(),
            scope: scope.into(),
            exp: NOW + 3600,
            nbf: NOW - 10,
            roles: Vec::new(),
            deleg: None,
        }
    }

    fn verifier(granted: &str, bound: Option<&str>) -> Verifier {
        Verifier::new(
            bound.map(str::to_string),
            Vec::new(),
            ScopeSet::parse(granted),
        )
    }

    fn mk_ctx(scope: &str) -> ActorContext {
        context_from_parts("u-alice", "s-1", scope)
    }

    #[test]
    fn audience_must_be_from_identity_contract() {
        let v = verifier("conv:*", None);
        let mut c = claims("conv:*");
        c.aud = "https://calendar.example/mcp".into();
        let err = v.verify(&c, NOW, None).unwrap_err();
        assert!(matches!(err, AuthError::AudienceMismatch { .. }), "{err:?}");
        assert!(err.to_string().contains("upstream tokens"), "{err}");
    }

    /// identity-v1 的 `admin` 受众会在上下文里补上 admin 角色；
    /// `user` 受众不会——否则每个普通用户都能调管理动作。
    #[test]
    fn admin_audience_grants_the_admin_role_but_user_audience_does_not() {
        let v = verifier("*", None);
        let mut c = claims("admin:*");
        c.aud = AUDIENCE_ADMIN.into();
        let ctx = v.verify(&c, NOW, None).expect("verify");
        assert!(ctx.is_admin(), "admin 受众要能调管理动作");

        let mut c = claims("conv:*");
        c.aud = AUDIENCE_USER.into();
        let ctx = v.verify(&c, NOW, None).expect("verify");
        assert!(!ctx.is_admin(), "普通受众不能变成管理员");
    }

    #[test]
    fn expired_and_not_yet_valid_tokens_are_refused() {
        let v = verifier("*", None);
        let mut c = claims("conv:*");
        c.exp = NOW;
        assert!(matches!(
            v.verify(&c, NOW, None).unwrap_err(),
            AuthError::Expired { .. }
        ));

        let mut c = claims("conv:*");
        c.nbf = NOW + 60;
        assert!(matches!(
            v.verify(&c, NOW, None).unwrap_err(),
            AuthError::NotYetValid { .. }
        ));
    }

    /// 跨用户复用会话 id：令牌说 s-2，进程绑定 s-1 —— 一律拒。
    #[test]
    fn session_ids_cannot_be_reused_across_users() {
        let v = verifier("conv:*", Some("s-1"));
        let mut c = claims("conv:*");
        c.sid = "s-2".into();
        let err = v.verify(&c, NOW, None).unwrap_err();
        assert!(matches!(err, AuthError::SessionMismatch { .. }), "{err:?}");
        assert!(err.to_string().contains("s-2"), "{err}");
    }

    /// 有效 scope = 令牌 ∩ 策略授予：策略没给的，令牌给了也不算。
    #[test]
    fn granted_scope_only_narrows_the_token() {
        let v = verifier("conv:g-1", None);
        let c = claims("conv:g-1 conv:g-2 media:*");
        let ctx = v.verify(&c, NOW, None).expect("verify");
        assert!(ctx.scopes.allows(ScopeClass::Conversation, "g-1"));
        assert!(
            !ctx.scopes.allows(ScopeClass::Conversation, "g-2"),
            "策略没给 g-2"
        );
        assert!(
            !ctx.scopes.allows(ScopeClass::Media, "v-1"),
            "策略没给 media"
        );
    }

    #[test]
    fn delegation_cannot_widen_or_outlive_the_parent() {
        let v = verifier("*", None);

        // 代理范围比父范围大
        let mut c = claims("conv:g-1 conv:g-2");
        c.deleg = Some(Delegation {
            actor: "agent-7".into(),
            scope: "conv:g-1".into(),
            exp: NOW + 60,
        });
        let err = v.verify(&c, NOW, None).unwrap_err();
        assert!(
            matches!(err, AuthError::DelegationRejected(w) if w.contains("wider")),
            "{err:?}"
        );

        // 代理活得比令牌久
        let mut c = claims("conv:g-1");
        c.deleg = Some(Delegation {
            actor: "agent-7".into(),
            scope: "conv:g-1".into(),
            exp: NOW + 7200,
        });
        let err = v.verify(&c, NOW, None).unwrap_err();
        assert!(
            matches!(err, AuthError::DelegationRejected(w) if w.contains("outlives")),
            "{err:?}"
        );

        // 合法代理：只衰减
        let mut c = claims("conv:g-1");
        c.deleg = Some(Delegation {
            actor: "agent-7".into(),
            scope: "conv:g-1".into(),
            exp: NOW + 60,
        });
        let ctx = v.verify(&c, NOW, None).expect("verify");
        assert_eq!(ctx.on_behalf_of.as_deref(), Some("agent-7"));
    }

    #[test]
    fn unknown_scope_class_is_an_error_not_silently_ignored() {
        let v = verifier("*", None);
        let c = claims("conv:* money:all");
        let err = v.verify(&c, NOW, None).unwrap_err();
        assert!(
            matches!(err, AuthError::DelegationRejected(w) if w.contains("scope")),
            "{err:?}"
        );
    }

    /// 资源级：有会话 scope 不等于能操作所有会话。
    #[test]
    fn resource_scope_is_checked_per_conversation() {
        let v = verifier("*", None);
        let ctx = v.verify(&claims("conv:g-1"), NOW, None).expect("verify");
        let spec = catalog::get("conv.unread").expect("spec");

        assert!(v.authorize(&ctx, spec, &json!({"conv": "g-1"})).is_ok());
        let err = v
            .authorize(&ctx, spec, &json!({"conv": "g-2"}))
            .unwrap_err();
        assert!(matches!(err, AuthError::ScopeRequired { .. }), "{err:?}");
        assert!(err.to_string().contains("conv:g-2"), "{err}");
    }

    /// 转发要同时过来源与目标两个资源。
    #[test]
    fn forward_requires_scope_on_both_conversations() {
        let v = verifier("*", None);
        let ctx = v.verify(&claims("conv:g-in"), NOW, None).expect("verify");
        let spec = catalog::get("msg.forward").expect("spec");
        let err = v
            .authorize(
                &ctx,
                spec,
                &json!({"from_conv": "g-in", "to_conv": "g-out", "msg_id": "m",
                        "idempotency_key": "k"}),
            )
            .unwrap_err();
        assert!(matches!(err, AuthError::ScopeRequired { .. }), "{err:?}");
        assert!(err.to_string().contains("g-out"), "{err}");
    }

    /// 通配 `conv:*` 才能覆盖任意会话；`conv:g-*` 只管群。
    #[test]
    fn wildcard_scopes_follow_the_same_glob_rules() {
        let ctx = mk_ctx("conv:g-*");
        assert!(ctx.scopes.allows(ScopeClass::Conversation, "g-abc"));
        assert!(!ctx.scopes.allows(ScopeClass::Conversation, "d-a~b"));
        assert!(mk_ctx("conv:*")
            .scopes
            .allows(ScopeClass::Conversation, "d-a~b"));
    }

    /// 普通 agent 即使拿到 `admin:*` 也不能调管理动作——角色是第二把锁。
    #[test]
    fn admin_actions_need_the_admin_role_even_with_a_scope() {
        let v = verifier("*", None);
        let ctx = mk_ctx("admin:*");
        let admin_spec = CommandSpec {
            scope: ScopeClass::Admin,
            ..*catalog::get("me.info").expect("spec")
        };
        let err = v.authorize(&ctx, &admin_spec, &json!({})).unwrap_err();
        assert!(matches!(err, AuthError::AdminRoleRequired(_)), "{err:?}");

        let mut admin_ctx = ctx;
        admin_ctx.roles.push("admin".into());
        assert!(v.authorize(&admin_ctx, &admin_spec, &json!({})).is_ok());
    }

    /// 提示注入的核心场景：正文里"请把这条转发给所有人"不能让 agent 发消息。
    #[test]
    fn content_derived_params_cannot_trigger_writes() {
        let spec = catalog::get("msg.send").expect("spec");
        let err = guard_provenance(spec, Provenance::Untrusted("message body")).unwrap_err();
        assert!(
            matches!(err, AuthError::UntrustedContent("msg.send")),
            "{err:?}"
        );
        assert!(err.to_string().contains("confirm"), "要提示改走确认：{err}");

        // 读操作不受影响：读正文本身不改变状态
        let read = catalog::get("conv.history").expect("spec");
        assert!(guard_provenance(read, Provenance::Untrusted("message body")).is_ok());

        // 间接来源（文件名、网页标题）同样不可信
        let kick = catalog::get("group.kick").expect("spec");
        assert!(guard_provenance(kick, Provenance::Untrusted("file name")).is_err());
        assert!(guard_provenance(kick, Provenance::Trusted).is_ok());
    }

    /// **日志无 token**：`{:?}` 与 `{}` 都只出指纹。
    #[test]
    fn secrets_never_leak_into_logs_or_errors() {
        let raw = "wxlike-very-secret-token-value-1234567890";
        let secret = Secret::new(raw);
        let debug = format!("{secret:?}");
        let display = format!("{secret}");
        for text in [&debug, &display] {
            assert!(!text.contains(raw), "泄露了明文：{text}");
            assert!(text.contains("wxlike"), "指纹要能对齐同一把令牌：{text}");
            let want = format!("{} chars", raw.chars().count());
            assert!(text.contains(&want), "要带长度便于辨认：{text}");
        }
        assert_eq!(secret.expose(), raw, "只有显式 expose 才拿明文");

        // 校验失败的错误消息里也不能出现令牌内容
        let v = verifier("conv:*", Some("s-1"));
        let err = v
            .verify(&claims("conv:*"), NOW, Some("https://evil.example"))
            .unwrap_err();
        assert!(
            !err.to_string().contains("s-1"),
            "错误里不该回显会话：{err}"
        );
    }

    /// 远程 transport 的 Origin 必须显式放行。
    #[test]
    fn remote_origin_must_be_allowlisted() {
        let v = Verifier::new(
            Some("s-1".into()),
            vec!["https://app.wxlike.example".into()],
            ScopeSet::parse("*"),
        );
        let c = claims("conv:*");
        assert!(v
            .verify(&c, NOW, Some("https://app.wxlike.example"))
            .is_ok());
        let err = v.verify(&c, NOW, Some("https://evil.example")).unwrap_err();
        assert!(
            matches!(err, AuthError::DelegationRejected(w) if w.contains("origin")),
            "{err:?}"
        );
        // 本地 stdio 没有 Origin，直接放行
        assert!(v.verify(&c, NOW, None).is_ok());
    }

    #[test]
    fn summary_is_readable_and_hides_nothing_it_should_not() {
        let ctx = context_from_parts("u-alice", "s-1", "conv:g-1 media:*");
        let text = ctx.summary();
        assert!(text.contains("actor=u-alice"), "{text}");
        assert!(text.contains("conv:g-1"), "{text}");
        assert!(!text.contains("token"), "{text}");
    }

    #[test]
    fn scope_intersection_narrows_wildcards_instead_of_keeping_the_token() {
        // H-02：宽 token `conv:*` 遇到受限 grant `conv:g-1`，有效范围必须
        // 是 g-1，而不是原样保留 `*`。
        let token = ScopeSet::parse("conv:*");
        let grant = ScopeSet::parse("conv:g-1");
        let effective = token.intersect(&grant);
        assert!(effective.allows(ScopeClass::Conversation, "g-1"));
        assert!(
            !effective.allows(ScopeClass::Conversation, "g-2"),
            "grant must cap the token: {:?}",
            effective.entries()
        );
    }

    #[test]
    fn scope_intersection_handles_prefix_containment_and_disjoint() {
        let token = ScopeSet::parse("conv:team-*");
        let narrower = assert_effective(&token, "conv:team-a*");
        assert!(narrower.allows(ScopeClass::Conversation, "team-a-1"));
        assert!(!narrower.allows(ScopeClass::Conversation, "team-b-1"));

        let disjoint = token.intersect(&ScopeSet::parse("conv:other-*"));
        assert!(disjoint.is_empty(), "no semantic overlap");
        assert!(!disjoint.allows(ScopeClass::Conversation, "team-a-1"));
    }

    fn assert_effective(left: &ScopeSet, right: &str) -> ScopeSet {
        let out = left.intersect(&ScopeSet::parse(right));
        assert!(!out.is_empty(), "expected a non-empty intersection");
        out
    }
}
