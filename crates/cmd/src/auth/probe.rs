//! 自查探针与便捷构造：[`probe_params`] / [`probe_value`]、[`required_scope`]
//! 与 [`context_from_parts`]。
//!
//! 从原 `auth.rs` 按"自查与便捷构造"职责原样搬来；探针取值与测试辅助构造不变。

use super::*;

/// 自查与列表用的探针参数：取 scope 里的第一个具体值，没有就给一个必然不匹配的。
///
/// 公开是因为 [`crate::availability`] 与 `wxlike policy` 必须用**同一组**值，
/// 否则"列表里能做、表里说不能"这种矛盾又会变成两份真相。
#[must_use]
pub fn probe_params(spec: &CommandSpec) -> Value {
    let mut map = serde_json::Map::new();
    for key in [
        "conv",
        "from_conv",
        "to_conv",
        "community",
        "video_id",
        "job_id",
        "user_id",
    ] {
        if key == "user_id" && spec.scope != ScopeClass::Account {
            continue;
        }
        map.insert(key.to_string(), Value::String("probe".into()));
    }
    for p in spec.args {
        if p.required && !map.contains_key(p.name) {
            map.insert(p.name.to_string(), probe_value(p.ty));
        }
    }
    Value::Object(map)
}

/// 探针值：只看类型，不看语义——自查表要的是"能不能过闸"，不是"跑得对不对"。
fn probe_value(ty: crate::catalog::ParamType) -> Value {
    use crate::catalog::ParamType;
    match ty {
        ParamType::Str => Value::String("probe".into()),
        ParamType::Int | ParamType::NonNegativeInt => Value::from(1),
        ParamType::Bool => Value::Bool(true),
        ParamType::StrList => Value::Array(Vec::new()),
    }
}

/// 由 catalog 反查"这条命令需要哪个 scope"，用于启动时自检与错误提示。
pub fn required_scope(spec: &CommandSpec) -> String {
    format!("{}:*", spec.scope)
}

/// 便捷函数：从 `"conv:g-1 media:*"` 这样的字符串构造上下文（测试与本地启动用）。
pub fn context_from_parts(actor: &str, session: &str, scope: &str) -> ActorContext {
    ActorContext {
        actor: actor.to_string(),
        session_id: session.to_string(),
        scopes: ScopeSet::parse(scope),
        roles: Vec::new(),
        expires_at: i64::MAX,
        on_behalf_of: None,
    }
}
