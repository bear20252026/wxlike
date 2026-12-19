//! 秘密会话：开关/配置/状态、会话级缓存与 TTL 判定。

use super::*;

/// 严格解析服务端秘密会话状态响应：`enabled` 必须存在且为 bool，
/// `ttl_ms` 必须存在且为非负整数（u64；负数/浮点/字符串/布尔一律拒绝）。
///
/// 任一缺失或类型不符都返回 `Err`：调用方不得据此写内存/持久缓存，
/// 也不得把"未知"当成"非秘密"放行明文（issue #653 问题3）。
fn parse_secret_state_fields(
    state: &serde_json::Value,
    conv_id: &str,
) -> Result<(bool, u64), String> {
    let enabled = state
        .get("enabled")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| {
            format!("秘密会话状态响应缺少合法 enabled(bool) 字段：{conv_id}")
        })?;
    let ttl_ms = state
        .get("ttl_ms")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            format!("秘密会话状态响应缺少合法 ttl_ms(u64) 字段：{conv_id}")
        })?;
    Ok((enabled, ttl_ms))
}

impl AppState {
    /// Enables the local Olm account and publishes its pre-key bundle to the
    /// platform directory. Idempotent: enabling twice keeps the same keys.
    pub fn secret_enable(&self) -> Result<String, String> {
        {
            let guard = self.secret.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(store) = guard.as_ref() {
                return Ok(store.crypto.device().identity_fingerprint());
            }
        }
        let dir = self.data_dir()?;
        let me = self.user_id()?;
        // 先看磁盘：重启后必须还是**同一个身份**，否则对方的安全码会变、
        // 老会话全部解不开（issue #15）。
        let mut store = match SecretStore::open(&dir)? {
            Some(store) => store,
            None => SecretStore::create(&dir)?,
        };
        // 无论新旧都重发一次 bundle：一次性密钥可能已经用掉，服务端也可能
        // 换过库。重发是幂等的（`publish_keys` 是 upsert）。
        let bundle = store.crypto.bundle_refilled(&me);
        self.http().expect_empty(
            "POST",
            "/api/keys",
            Some(&serde_json::to_value(&bundle).map_err(|e| e.to_string())?),
        )?;
        store.persist()?;
        let fingerprint = store.crypto.device().identity_fingerprint();
        *self.secret.lock().unwrap_or_else(PoisonError::into_inner) = Some(store);
        Ok(fingerprint)
    }

    pub fn secret_enabled(&self) -> bool {
        self.secret
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// 打开/关闭某个会话的秘密聊天，并设置消失消息 TTL。
    ///
    /// 这是"开关接入发送链"的那一步：以前前端的 `secretConvs` 只是一个
    /// 进程内 `Set`，服务端根本不知道这个会话是秘密的，于是发送、转发、
    /// 历史过滤全都看不到它（issue #15）。
    pub fn secret_configure(
        &self,
        conv_id: &str,
        enabled: bool,
        ttl_ms: u64,
    ) -> Result<serde_json::Value, String> {
        if enabled {
            // 开会话之前先把本机账户准备好（身份 + bundle 发布）
            self.secret_enable()?;
        }
        let state = self.http().expect_json(
            "PUT",
            &format!("/api/secret/{conv_id}"),
            Some(&serde_json::json!({ "enabled": enabled, "ttl_ms": ttl_ms })),
        )?;
        let enabled = state["enabled"].as_bool().unwrap_or(enabled);
        let ttl_ms = state["ttl_ms"].as_u64().unwrap_or(ttl_ms);
        self.cache_secret_conv(conv_id, enabled, ttl_ms);
        if enabled && ttl_ms > 0 {
            self.purge_expired_local();
        }
        Ok(state)
    }

    /// 服务端记着的秘密会话状态（开关 + TTL）。
    pub fn secret_state(&self, conv_id: &str) -> Result<serde_json::Value, String> {
        let state = self
            .http()
            .expect_json("GET", &format!("/api/secret/{conv_id}"), None)?;
        // 严格完整校验字段类型/存在性后才允许写缓存：畸形/缺失/类型错误一律
        // fail-closed（返回 Err，绝不落内存/持久缓存），避免单次坏响应把 #643 的
        // fail-closed 变成持久化 fail-open（静默降级明文）（issue #653 问题3）。
        let (enabled, ttl_ms) = parse_secret_state_fields(&state, conv_id)?;
        self.cache_secret_conv(conv_id, enabled, ttl_ms);
        Ok(state)
    }

    pub(crate) fn cache_secret_conv(&self, conv_id: &str, enabled: bool, ttl_ms: u64) {
        let ttl_ms = if enabled { ttl_ms } else { 0 };
        self.secret_convs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(conv_id.to_string(), enabled);
        self.secret_ttls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(conv_id.to_string(), ttl_ms);
        if let Some(store) = self
            .local
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let _ = store.set_secret_ttl(conv_id, enabled, ttl_ms);
        }
    }

    /// 这个会话是不是秘密聊天（发送/转发闸门用）。
    ///
    /// 命中缓存就返回；否则问一次服务端。**缓存未命中且查询失败/响应畸形时
    /// 返回 `Err`（fail-closed）**：调用方必须拒绝明文发送，绝不能把"未知"
    /// 当成"非秘密"静默放行（issue #634 P0-2）。本地缓存由 `local_open` 从
    /// 本地库恢复，离线时已配置过的会话仍有确定答案。
    pub(crate) fn conv_is_secret(&self, conv_id: &str) -> Result<bool, String> {
        if let Some(v) = self
            .secret_convs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(conv_id)
        {
            return Ok(*v);
        }
        match self.secret_state(conv_id) {
            Ok(state) => state["enabled"].as_bool().ok_or_else(|| {
                format!("秘密会话状态响应缺少 enabled 字段：{conv_id}")
            }),
            Err(e) => Err(format!(
                "无法确认会话 {conv_id} 的秘密聊天状态，已拒绝明文发送：{e}"
            )),
        }
    }

    /// 会话的消失消息 TTL（毫秒，0 = 关）。先看本地缓存，查不到再问服务端。
    /// **两边都不可知时返回 `Err` 而不是静默按 0 处理**（issue #634 P0-2）：
    /// 调用方（本地历史过滤）必须显式失败，不能让"未知 TTL"退化成"永不消失"。
    pub(crate) fn conv_ttl_ms(&self, conv_id: &str) -> Result<u64, String> {
        if let Some(ttl) = self
            .secret_ttls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(conv_id)
        {
            return Ok(*ttl);
        }
        match self.secret_state(conv_id) {
            Ok(state) => state["ttl_ms"].as_u64().ok_or_else(|| {
                format!("秘密会话 TTL 响应缺少 ttl_ms 字段：{conv_id}")
            }),
            Err(e) => Err(format!("无法确认会话 {conv_id} 的消失消息 TTL：{e}")),
        }
    }
}

#[cfg(test)]
mod issue653_secret_state_validation {
    use super::parse_secret_state_fields;
    use serde_json::json;

    #[test]
    fn valid_response_parses_both_fields() {
        let (enabled, ttl) =
            parse_secret_state_fields(&json!({"enabled": true, "ttl_ms": 30000}), "c1").unwrap();
        assert!(enabled);
        assert_eq!(ttl, 30000);

        let (enabled, ttl) =
            parse_secret_state_fields(&json!({"enabled": false, "ttl_ms": 0}), "c2").unwrap();
        assert!(!enabled);
        assert_eq!(ttl, 0);
    }

    #[test]
    fn malformed_response_is_rejected_without_silent_defaults() {
        // 缺 enabled
        assert!(parse_secret_state_fields(&json!({"ttl_ms": 1000}), "c").is_err());
        // enabled 类型错误（字符串）
        assert!(parse_secret_state_fields(
            &json!({"enabled": "true", "ttl_ms": 1000}),
            "c"
        )
        .is_err());
        // 缺 ttl_ms
        assert!(parse_secret_state_fields(&json!({"enabled": true}), "c").is_err());
        // ttl_ms 负数 / 浮点 / 字符串 / 布尔都不是合法 u64
        assert!(parse_secret_state_fields(
            &json!({"enabled": true, "ttl_ms": -1}),
            "c"
        )
        .is_err());
        assert!(parse_secret_state_fields(
            &json!({"enabled": true, "ttl_ms": 1.5}),
            "c"
        )
        .is_err());
        assert!(parse_secret_state_fields(
            &json!({"enabled": true, "ttl_ms": "1000"}),
            "c"
        )
        .is_err());
        assert!(parse_secret_state_fields(
            &json!({"enabled": true, "ttl_ms": true}),
            "c"
        )
        .is_err());
        // 空对象 / null 同样拒绝，绝不落缓存。
        assert!(parse_secret_state_fields(&json!({}), "c").is_err());
        assert!(parse_secret_state_fields(&json!(null), "c").is_err());
    }
}
