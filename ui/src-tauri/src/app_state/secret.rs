//! 秘密会话：开关/配置/状态、会话级缓存与 TTL 判定。
//!
//! #685：严格解析、configure 决策与 TTL 过期策略统一委托
//! `wxlike_client_core::e2ee` 共享纯策略内核（`parse_secret_state` /
//! `configure_decision` / `is_message_expired` / `select_purge_ttls`）；
//! 本模块只保留 HTTP 调用、内存/本地库缓存与错误包装等副作用，不再保留
//! 第二份漂移的解析/决策逻辑。

use wxlike_client_core::e2ee::{configure_decision, parse_secret_state};

use super::*;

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
        // 严格解析服务端响应：畸形/缺字段/类型错误直接 Err，绝不回退用请求值
        // 写缓存（旧实现 unwrap_or 会把坏响应静默缓存成请求默认值，issue #653 项4）。
        // 解析成功（含服务端明确的 false/0「关闭/未配置」）才写缓存并按需 purge。
        self.apply_secret_configure_response(conv_id, &state)?;
        Ok(state)
    }

    /// 应用 `secret_configure` 的服务端响应：严格解析成功后才写本地缓存，
    /// 并在开启且 TTL>0 时清理过期本地消息；解析失败直接返回 `Err`，
    /// 不触碰 `secret_convs`/`secret_ttls` 缓存，也不触发 purge（issue #653 项4）。
    fn apply_secret_configure_response(
        &self,
        conv_id: &str,
        state: &serde_json::Value,
    ) -> Result<(), String> {
        // #685：决策（严格解析 + cache/purge）来自共享内核；Err 时不写缓存、不 purge。
        let decision = configure_decision(state, conv_id).map_err(|e| e.to_string())?;
        self.cache_secret_conv(conv_id, decision.enabled, decision.ttl_ms);
        if decision.purge {
            self.purge_expired_local();
        }
        Ok(())
    }

    /// 服务端记着的秘密会话状态（开关 + TTL）。
    pub fn secret_state(&self, conv_id: &str) -> Result<serde_json::Value, String> {
        let state = self
            .http()
            .expect_json("GET", &format!("/api/secret/{conv_id}"), None)?;
        // 严格完整校验字段类型/存在性后才允许写缓存：畸形/缺失/类型错误一律
        // fail-closed（返回 Err，绝不落内存/持久缓存），避免单次坏响应把 #643 的
        // fail-closed 变成持久化 fail-open（静默降级明文）（issue #653 问题3）。
        // #685：解析规则统一走 client-core 共享内核，UI 不再保留第二份实现。
        let parsed = parse_secret_state(&state, conv_id).map_err(|e| e.to_string())?;
        self.cache_secret_conv(conv_id, parsed.enabled, parsed.ttl_ms);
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
            Ok(state) => state["enabled"]
                .as_bool()
                .ok_or_else(|| format!("秘密会话状态响应缺少 enabled 字段：{conv_id}")),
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
            Ok(state) => state["ttl_ms"]
                .as_u64()
                .ok_or_else(|| format!("秘密会话 TTL 响应缺少 ttl_ms 字段：{conv_id}")),
            Err(e) => Err(format!("无法确认会话 {conv_id} 的消失消息 TTL：{e}")),
        }
    }
}

#[cfg(test)]
mod issue653_secret_state_validation {
    // #685：纯解析/决策测试已迁移到 `wxlike-client-core::e2ee::secret_state`
    // （与 UI 共用同一份内核）；这里只保留 AppState 副作用接线的集成测试。
    use super::AppState;
    use serde_json::json;
    use std::sync::PoisonError;

    /// 项4：实际 AppState 应用路径——坏响应返回 Err 且绝不写缓存/purge；
    /// 合法响应（含明确关闭 false/0）才写 secret_convs/secret_ttls。
    #[test]
    fn configure_apply_failure_never_writes_cache() {
        let state = AppState::new("http://127.0.0.1:1");
        let conv = "c-configure-bad";

        // 先放一个旧缓存值：坏响应不得覆盖它。
        state.cache_secret_conv(conv, true, 60_000);
        let bad = json!({"enabled": "yes", "ttl_ms": 1000});
        let err = state
            .apply_secret_configure_response(conv, &bad)
            .unwrap_err();
        assert!(err.contains("enabled"), "got: {err}");
        assert_eq!(
            state
                .secret_convs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(conv),
            Some(&true),
            "failed configure must not overwrite enabled cache"
        );
        assert_eq!(
            state
                .secret_ttls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(conv),
            Some(&60_000),
            "failed configure must not overwrite ttl cache"
        );

        // 全新会话 + 坏响应：缓存里根本不得出现该会话（失败不写缓存）。
        let fresh = AppState::new("http://127.0.0.1:1");
        let fresh_conv = "c-configure-fresh-bad";
        assert!(fresh
            .apply_secret_configure_response(fresh_conv, &json!({"enabled": true, "ttl_ms": "x"}))
            .is_err());
        assert!(!fresh
            .secret_convs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(fresh_conv));
        assert!(!fresh
            .secret_ttls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(fresh_conv));

        // 合法开启 + TTL：写缓存并走 purge 接线（无本地库时 purge 安全返回 0）。
        state
            .apply_secret_configure_response("c-purge", &json!({"enabled": true, "ttl_ms": 30000}))
            .unwrap();
        assert_eq!(
            state
                .secret_convs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get("c-purge"),
            Some(&true)
        );
        assert_eq!(
            state
                .secret_ttls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get("c-purge"),
            Some(&30000)
        );

        // 合法明确关闭 false/0：正常缓存为 false/0（与解析失败区分）。
        state
            .apply_secret_configure_response(conv, &json!({"enabled": false, "ttl_ms": 0}))
            .unwrap();
        assert_eq!(
            state
                .secret_convs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(conv),
            Some(&false)
        );
        assert_eq!(
            state
                .secret_ttls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(conv),
            Some(&0)
        );
    }
}
