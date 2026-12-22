//! 纯策略：秘密聊天开关/TTL 服务端状态的严格解析、configure 决策与过期判定。
//!
//! 不依赖 HTTP、本地库或系统时钟：调用方传入 JSON 与当前毫秒时间戳，
//! 副作用（写内存/持久缓存、purge 本地消息库）由 UI/core 调用方执行。
//!
//! fail-closed 语义（issue #653 问题 3 / 项 4）：
//! * `enabled` 必须存在且为 bool，`ttl_ms` 必须存在且为非负整数（u64）；
//!   缺失、类型错误、负数/浮点/字符串/布尔一律 `Err`，绝不回退请求值或默认 0/false；
//! * 合法的 `enabled=false, ttl_ms=0` 是服务端明确的「关闭/未配置」，与解析失败
//!   严格区分：前者正常缓存，后者调用方不得写缓存或触发 purge；
//! * TTL 过期判定只做纯计算，删除/隐藏等副作用由调用方执行。

use serde::{Deserialize, Serialize};

/// 严格解析后的秘密会话状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretState {
    /// 服务端确认的开关。
    pub enabled: bool,
    /// 消失消息 TTL（毫秒，`0` = 明确关闭/不消失）。
    pub ttl_ms: u64,
}

/// `secret_configure` 响应的纯应用决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretConfigureDecision {
    /// 解析出的开关。
    pub enabled: bool,
    /// 解析出的 TTL（毫秒）。
    pub ttl_ms: u64,
    /// 成功解析后是否应写本地缓存（成功时恒为 `true`；失败时调用方不得写）。
    pub cache: bool,
    /// 是否触发本地过期清理：开启且 `ttl_ms > 0`。
    pub purge: bool,
}

/// 秘密状态解析错误：畸形/缺失/类型错误一律 fail-closed。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("秘密会话状态响应非法（conv={conv_id}）：{reason}")]
pub struct SecretStateError {
    /// 会话 id（用于错误定位）。
    pub conv_id: String,
    /// 具体原因（字段缺失/类型错误等）。
    pub reason: String,
}

impl SecretStateError {
    /// 构造一个带会话 id 与原因的解析错误。
    fn new(conv_id: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            conv_id: conv_id.into(),
            reason: reason.into(),
        }
    }
}

/// 严格解析服务端秘密会话状态 JSON。
///
/// `enabled` 必须存在且为 JSON bool；`ttl_ms` 必须存在且为非负整数
/// （`as_u64` 同时拒绝负数、浮点、字符串、布尔与 `null`）。
///
/// # Errors
/// 任一字段缺失或类型不符时返回 [`SecretStateError`]；调用方不得据此写缓存，
/// 也不得把「未知」当成「非秘密」放行明文。
pub fn parse_secret_state(
    value: &serde_json::Value,
    conv_id: &str,
) -> Result<SecretState, SecretStateError> {
    let enabled = value
        .get("enabled")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| SecretStateError::new(conv_id, "enabled 必须存在且为 bool（true/false）"))?;
    let ttl_ms = value
        .get("ttl_ms")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            SecretStateError::new(
                conv_id,
                "ttl_ms 必须存在且为非负整数 u64（负数/浮点/字符串/布尔均拒绝）",
            )
        })?;
    Ok(SecretState { enabled, ttl_ms })
}

/// 解析 `secret_configure` 响应并给出缓存/purge 决策。
///
/// 解析失败返回 `Err`：调用方在 `Err` 时绝不能写缓存或 purge。合法
/// `enabled=false, ttl_ms=0` 视为明确关闭：`cache=true`、`purge=false`。
///
/// # Errors
/// 同 [`parse_secret_state`]。
pub fn configure_decision(
    value: &serde_json::Value,
    conv_id: &str,
) -> Result<SecretConfigureDecision, SecretStateError> {
    let state = parse_secret_state(value, conv_id)?;
    Ok(SecretConfigureDecision {
        enabled: state.enabled,
        ttl_ms: state.ttl_ms,
        cache: true,
        purge: state.enabled && state.ttl_ms > 0,
    })
}

/// 单条消息是否已过 TTL（纯判定，不做任何删除）。
///
/// * `ttl_ms == 0` 表示不消失，恒为 `false`；
/// * 缺少 `sent_at_ms` 时间戳时**不隐藏**（`false`）：宁可多显示一条，也不凭空
///   吞掉历史；
/// * 否则 `sent_at_ms + ttl_ms <= now_ms` 即到期（饱和加法防溢出）。
#[must_use]
pub fn is_message_expired(now_ms: u64, sent_at_ms: Option<u64>, ttl_ms: u64) -> bool {
    if ttl_ms == 0 {
        return false;
    }
    let Some(sent_at_ms) = sent_at_ms else {
        return false;
    };
    sent_at_ms.saturating_add(ttl_ms) <= now_ms
}

/// 从会话 TTL 缓存中选出需要执行本地清理的会话：仅 `ttl_ms > 0`
/// （`0` = 明确不消失，不进 purge）。返回的是纯数据，删除副作用由调用方执行。
#[must_use]
pub fn select_purge_ttls(ttls: &[(String, u64)]) -> Vec<(String, u64)> {
    ttls.iter()
        .filter(|(_, ttl_ms)| *ttl_ms > 0)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn valid_states_including_explicit_off_parse() {
        let on =
            parse_secret_state(&json!({"enabled": true, "ttl_ms": 30000}), "c1").expect("开启");
        assert_eq!(
            on,
            SecretState {
                enabled: true,
                ttl_ms: 30000
            }
        );

        // 明确关闭/未配置：false + 0 是合法响应，不是解析失败。
        let off = parse_secret_state(&json!({"enabled": false, "ttl_ms": 0}), "c2").expect("关闭");
        assert_eq!(
            off,
            SecretState {
                enabled: false,
                ttl_ms: 0
            }
        );
    }

    #[test]
    fn malformed_states_are_rejected_without_silent_defaults() {
        let bad = [
            json!({"ttl_ms": 1000}),
            json!({"enabled": "true", "ttl_ms": 1000}),
            json!({"enabled": true}),
            json!({"enabled": true, "ttl_ms": -1}),
            json!({"enabled": true, "ttl_ms": 1.5}),
            json!({"enabled": true, "ttl_ms": "1000"}),
            json!({"enabled": true, "ttl_ms": true}),
            json!({}),
            json!(null),
        ];
        for value in &bad {
            assert!(
                parse_secret_state(value, "c-bad").is_err(),
                "畸形响应必须拒绝：{value}"
            );
        }
    }

    #[test]
    fn configure_decision_drives_cache_and_purge() {
        let on =
            configure_decision(&json!({"enabled": true, "ttl_ms": 30000}), "c1").expect("开启");
        assert!(on.cache);
        assert!(on.purge, "enabled + ttl>0 应触发 purge");

        let off = configure_decision(&json!({"enabled": false, "ttl_ms": 0}), "c2").expect("关闭");
        assert!(off.cache);
        assert!(!off.purge, "明确关闭不触发 purge");

        // 开启但 TTL=0：缓存但不 purge（没有可清理的消失期限）。
        let zero_ttl =
            configure_decision(&json!({"enabled": true, "ttl_ms": 0}), "c3").expect("零 TTL");
        assert!(zero_ttl.cache);
        assert!(!zero_ttl.purge);

        assert!(configure_decision(&json!({"enabled": true, "ttl_ms": "x"}), "c-bad").is_err());
    }

    #[test]
    fn message_expiry_boundaries_and_missing_timestamp() {
        // ttl=0 永不消失。
        assert!(!is_message_expired(10_000, Some(0), 0));
        // 缺时间戳不隐藏。
        assert!(!is_message_expired(10_000, None, 1000));
        // 未到点 / 恰好到点（<=）。
        assert!(!is_message_expired(10_000, Some(9_500), 1_000));
        assert!(is_message_expired(10_500, Some(9_500), 1_000));
        assert!(is_message_expired(10_000, Some(9_000), 1_000));
        // 饱和加法不溢出（u64 极值）。
        assert!(is_message_expired(u64::MAX, Some(u64::MAX), 1));
    }

    #[test]
    fn select_purge_ttls_filters_zero_and_keeps_order() {
        let input = vec![
            ("c1".to_string(), 60_000u64),
            ("c-off".to_string(), 0),
            ("c2".to_string(), 1_000),
        ];
        let selected = select_purge_ttls(&input);
        assert_eq!(
            selected,
            vec![("c1".to_string(), 60_000), ("c2".to_string(), 1_000)]
        );
        assert!(select_purge_ttls(&[("c".to_string(), 0)]).is_empty());
    }
}
