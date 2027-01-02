//! 动作参数 / 响应字段校验助手（纯函数，不依赖壳状态或 HTTP）。

use serde_json::Value;

use super::envelope::CoreRequest;
use super::error::BridgeError;

/// 进 URL 路径的 id 允许的最长长度（服务端生成的 id 远小于此，超限即畸形请求）。
pub const PATH_ID_MAX: usize = 128;

/// 服务端响应缺字段 = 契约破了，如实报错；不把缺失字段兜成 0/空串。
pub fn malformed(field: &str) -> BridgeError {
    BridgeError::Other(format!(
        "服务端响应缺少字段 {field}（拒绝把它兜成 0/空串再上报）"
    ))
}

/// 调用方少给了必填参数 = 校验错（不是 INTERNAL）。
pub fn missing_param(field: &str) -> BridgeError {
    BridgeError::Validation(format!("缺少参数 {field}"))
}

/// 读 JSON 整数字段；非整数或缺省返回 `None`（不兜底 0）。
pub fn field_i64(value: &Value, field: &str) -> Option<i64> {
    value.get(field).and_then(Value::as_i64)
}

/// 读 JSON 字符串字段；非字符串或缺省返回 `None`（不兜底空串）。
pub fn field_str(value: &Value, field: &str) -> Option<String> {
    value.get(field).and_then(Value::as_str).map(str::to_string)
}

/// 读服务端响应整数字段；缺字段一律 [`malformed`]。
pub fn need_i64(value: &Value, field: &str) -> Result<i64, BridgeError> {
    field_i64(value, field).ok_or_else(|| malformed(field))
}

/// 读服务端响应字符串字段；缺字段一律 [`malformed`]。
pub fn need_str(value: &Value, field: &str) -> Result<String, BridgeError> {
    field_str(value, field).ok_or_else(|| malformed(field))
}

/// 读服务端响应布尔字段；缺字段一律 [`malformed`]。
pub fn need_bool(value: &Value, field: &str) -> Result<bool, BridgeError> {
    value
        .get(field)
        .and_then(Value::as_bool)
        .ok_or_else(|| malformed(field))
}

/// 读服务端响应数组字段；缺字段一律 [`malformed`]。
pub fn need_array(value: &Value, field: &str) -> Result<Vec<Value>, BridgeError> {
    value
        .get(field)
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| malformed(field))
}

/// `cursor` 允许是 `null`（服务端还没有账本头），但字段必须存在。
pub fn need_opt_i64(value: &Value, field: &str) -> Result<Option<i64>, BridgeError> {
    let raw = value.get(field).ok_or_else(|| malformed(field))?;
    if raw.is_null() {
        return Ok(None);
    }
    raw.as_i64().map(Some).ok_or_else(|| malformed(field))
}

/// 读调用方请求整数字段；缺/错一律 VALIDATION，发请求之前拦截。
pub fn param_i64(value: &Value, field: &str) -> Result<i64, BridgeError> {
    field_i64(value, field).ok_or_else(|| missing_param(field))
}

/// 读调用方请求字符串字段；缺失或空白一律报错。
pub fn param_str(value: &Value, field: &str) -> Result<String, BridgeError> {
    let raw = field_str(value, field).ok_or_else(|| missing_param(field))?;
    if raw.trim().is_empty() {
        return Err(missing_param(field));
    }
    Ok(raw)
}

/// 必填的正整数金额/个数（单位：分、条）。缺、非整数、≤0 一律先拦掉再发请求。
pub fn param_amount(value: &Value, field: &str) -> Result<i64, BridgeError> {
    let amount = param_i64(value, field)?;
    if amount > 0 {
        return Ok(amount);
    }
    Err(BridgeError::Validation(format!(
        "{field} 必须是正整数（单位：分/条）"
    )))
}

/// 可选字符串参数：没给或 `null` → 空串；给了但不是字符串 → 校验错。
pub fn opt_str(value: &Value, field: &str) -> Result<String, BridgeError> {
    match value.get(field).filter(|v| !v.is_null()) {
        Some(v) => v
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| BridgeError::Validation(format!("{field} 必须是字符串"))),
        None => Ok(String::new()),
    }
}

/// 进 URL 路径的 id：只允许安全字符。空串、`/`、`?`、`#`、空格、`..` 都会拼出
/// 畸形路径或改写请求目标，一律先拒。
pub fn param_path_id(value: &Value, field: &str) -> Result<String, BridgeError> {
    let id = param_str(value, field)?;
    let safe = id.len() <= PATH_ID_MAX
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'));
    if safe {
        return Ok(id);
    }
    Err(BridgeError::Validation(format!(
        "{field} 不是合法的 id（长度 ≤{PATH_ID_MAX}，只允许字母数字与 -_.~）"
    )))
}

/// 调用方请求里的字符串数组参数：缺/不是数组/含非字符串或空白元素一律 VALIDATION。
/// 空数组本身合法（由调用方按业务决定是否拒绝）。
pub fn string_array_param(value: &Value, field: &str) -> Result<Vec<String>, BridgeError> {
    let raw = value.get(field).ok_or_else(|| missing_param(field))?;
    let arr = raw
        .as_array()
        .ok_or_else(|| BridgeError::Validation(format!("{field} 必须是字符串数组")))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| BridgeError::Validation(format!("{field} 每个元素都必须是字符串")))?;
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(BridgeError::Validation(format!("{field} 不能包含空 id")));
        }
        out.push(trimmed.to_string());
    }
    Ok(out)
}

/// 宽松可选字符串参数：缺失 / `null` / 非字符串都回退为空串，**不报错**。
/// 用于查询/展示类参数（与 [`opt_str`] 的区别：[`opt_str`] 对非字符串报 VALIDATION）。
pub fn param_str_or_empty(value: &Value, field: &str) -> String {
    value
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// 可选布尔参数：缺省 / `null` 返回 `None`（不替调用方编默认值）；非布尔报 VALIDATION。
pub fn opt_bool_param(params: &Value, field: &str) -> Result<Option<bool>, BridgeError> {
    match params.get(field) {
        Some(v) if !v.is_null() => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| BridgeError::Validation(format!("{field} 必须是布尔值"))),
        _ => Ok(None),
    }
}

/// 动作面请求体组装：params 原样作为 JSON body；写动作幂等键同时补进 body
/// （仅当 body 是对象且尚未带 `idempotency_key` 时）。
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
