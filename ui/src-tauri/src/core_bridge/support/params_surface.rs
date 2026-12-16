//! 跨域动作面参数组装助手（Batch B2 去重抽取）。
//!
//! 从 identity/messaging/relations/storage/content/commerce 各域历史复制的
//! `str_param` 闭包与布尔/动作面组装逻辑收口到此处；经 `support/mod.rs`
//! 的 glob 再导出，各域调用点路径不变。

use super::*;

/// 宽松可选字符串参数：缺失 / `null` / 非字符串都回退为空串，**不报错**。
///
/// 用于查询/展示类参数（与 [`opt_str`] 的区别：[`opt_str`] 对非字符串报 VALIDATION，
/// 本助手刻意宽松，等价于各域 handler 里历史复制的 `str_param` 闭包）。
pub fn param_str_or_empty(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// 可选布尔参数：缺省 / `null` 返回 `None`（不替调用方编默认值）；给了非布尔值报 VALIDATION。
pub fn opt_bool_param(params: &Value, field: &str) -> Result<Option<bool>, BridgeError> {
    match params.get(field) {
        Some(v) if !v.is_null() => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| BridgeError::Validation(format!("{field} 必须是布尔值"))),
        _ => Ok(None),
    }
}

/// 动作面请求体组装：params 原样作为 JSON body；写动作的幂等键同时补进 body
/// （仅当 body 是对象且尚未带 `idempotency_key` 时）。content(G05) 与 commerce 共用。
pub fn action_surface_params(req: &CoreRequest) -> Value {
    let mut body = req.params.clone();
    if let Some(key) = req
        .idempotency_key
        .as_deref()
        .filter(|k| !k.trim().is_empty())
    {
        if let Some(obj) = body.as_object_mut() {
            if !obj.contains_key("idempotency_key") {
                obj.insert(
                    "idempotency_key".to_string(),
                    Value::String(key.to_string()),
                );
            }
        }
    }
    body
}
