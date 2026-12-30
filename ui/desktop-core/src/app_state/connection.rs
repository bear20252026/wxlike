//! 服务器地址配置与连接状态：启动引导解析、config.set 持久化/重建、
//! 共享核心会话就绪态与断流记账。
//!
//! 诚实边界：`app.connection.status` 只认这里记录的真实尝试（会话打开、
//! 订阅断流、重连）。从没尝试过连接时一律 `unknown`，绝不报 `online`。

use super::*;

/// 连接状态机的内部记账（对外只暴露 [`AppState::conn_snapshot`] 的 JSON）。
#[derive(Default)]
pub(super) struct ConnStatus {
    /// `unknown` | `connecting` | `online` | `offline`
    state: String,
    /// 真实连接尝试次数（reconnect 动作）。
    attempts: u64,
    last_error: Option<String>,
    last_event_at_ms: u64,
}

impl AppState {
    /// 当前连接状态快照（契约 `app.connection.status` 的 data）。
    ///
    /// `online` 必须同时满足：共享核心 Session 已打开 **且** 连接记账处于在线；
    /// Session 未就绪时一律降为 `offline`/`unknown`，绝不凭空报 `online`。
    pub(crate) fn conn_snapshot(&self) -> serde_json::Value {
        let ready = self.client_core_session().is_some();
        let c = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let state = if ready && c.state == "online" {
            "online"
        } else if c.state == "connecting" {
            "connecting"
        } else if c.attempts > 0 || ready {
            "offline"
        } else {
            "unknown"
        };
        serde_json::json!({
            "state": state,
            "attempts": c.attempts,
            "last_error": c.last_error.clone(),
            "last_event_at_ms": c.last_event_at_ms,
        })
    }

    /// 一次连接尝试开始（reconnect 动作）。
    pub(crate) fn record_connect_attempt(&self) {
        let mut c = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        c.attempts += 1;
        c.state = "connecting".to_string();
        c.last_error = None;
    }

    /// 共享核心会话就绪、事件订阅可跑。
    pub(crate) fn record_hub_connected(&self) {
        let now = wxlike_core::types::now_ms() as u64;
        let mut c = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        c.state = "online".to_string();
        c.last_error = None;
        c.last_event_at_ms = now;
    }

    /// 事件订阅断流 / 连接失败。
    pub(crate) fn record_hub_disconnected(&self, err: &str) {
        let now = wxlike_core::types::now_ms() as u64;
        let mut c = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        c.state = "offline".to_string();
        c.last_error = Some(err.to_string());
        c.last_event_at_ms = now;
    }

    /// 收到一条入站信封（订阅存活证据），刷新最后事件时间。
    pub(crate) fn record_hub_activity(&self) {
        let now = wxlike_core::types::now_ms() as u64;
        let mut c = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        c.last_event_at_ms = now;
    }

    /// 切换服务器时清掉旧连接记账并标记 offline。HTTP 基址重建由
    /// [`AppState::set_server`] 负责；Session 会在新基址上重新打开。
    pub(crate) fn reset_connection_for_switch(&self) {
        let now = wxlike_core::types::now_ms() as u64;
        let mut c = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        c.state = "offline".to_string();
        c.last_error = Some("切换服务器：旧会话连接已主动断开".to_string());
        c.last_event_at_ms = now;
    }

    /// 共享核心会话是否就绪（区别于记账里可能残留的旧连接状态）。
    pub(crate) fn hub_is_alive(&self) -> bool {
        self.client_core_session().is_some()
    }

    pub(crate) fn server_source(&self) -> String {
        self.server_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_server_source(&self, source: &str) {
        *self
            .server_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = source.to_string();
    }

    /// 把 `server.base_url` 持久化到本地 SQLite kv。
    ///
    /// 优先用已打开的本地库槽位；登录前槽位为空时，短开一条连接写同一个
    /// `client.db`（WAL + busy_timeout 允许与后续挂载并存），不替换 AppState 槽位。
    pub(crate) fn persist_server_base_url(
        &self,
        base: &str,
        data_dir: Option<&std::path::Path>,
    ) -> Result<(), String> {
        {
            let slot = self.local_arc();
            let guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(store) = guard.as_ref() {
                return store
                    .kv_put("server.base_url", base)
                    .map_err(|e| format!("kv 写入 server.base_url 失败：{e:#}"));
            }
        }
        let dir = data_dir.ok_or_else(|| {
            "本地库未打开且取不到应用数据目录，无法持久化 server.base_url".to_string()
        })?;
        let store = SqliteStore::open(&dir.join("client.db"))
            .map_err(|e| format!("打开本地库以持久化 server.base_url 失败：{e:#}"))?;
        store
            .kv_put("server.base_url", base)
            .map_err(|e| format!("kv 写入 server.base_url 失败：{e:#}"))
    }
}

impl AppState {
    /// 校验并归一化 base_url：只接受 `http://` / `https://` 前缀，去掉尾部 `/`，
    /// 拒绝空白与空主机。非法值由调用方折成 `VALIDATION`。
    pub(crate) fn normalize_base_url(input: &str) -> Result<String, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("base_url 不能为空".into());
        }
        let lower = trimmed.to_ascii_lowercase();
        let scheme_len = if lower.starts_with("http://") {
            7
        } else if lower.starts_with("https://") {
            8
        } else {
            return Err("base_url 必须以 http:// 或 https:// 开头".into());
        };
        let body = &trimmed[scheme_len..];
        if body.is_empty() {
            return Err("base_url 缺少主机名".into());
        }
        if body.chars().any(char::is_whitespace) {
            return Err("base_url 不能包含空白字符".into());
        }
        Ok(trimmed.trim_end_matches('/').to_string())
    }
}

/// 旧版客户端的本地默认地址。内部验收包把默认值改成公网地址后，这些值若
/// 曾写进本地 kv，不能继续覆盖新默认值；只认精确的旧默认，不碰用户自填地址。
fn is_legacy_loopback_base_url(base: &str) -> bool {
    matches!(
        base.to_ascii_lowercase().as_str(),
        "http://127.0.0.1:8099"
            | "http://localhost:8099"
            | "http://[::1]:8099"
            | "http://10.0.2.2:8099"
    )
}

/// 持久化的 saved 基址只有在「合法归一化且不是旧版本机回环默认值」时才采用。
///
/// 旧版客户端把内部验收默认值（`127.0.0.1:8099` 等）写进过本地 kv；升级后这些
/// 旧默认不能继续覆盖新的公网默认，故在此显式拒绝。用户自填的公网/局域网地址保留。
fn usable_saved_base_url(raw: &str) -> Option<String> {
    let normalized = AppState::normalize_base_url(raw).ok()?;
    (!is_legacy_loopback_base_url(&normalized)).then_some(normalized)
}

/// 启动时解析初始基址：本地 kv `server.base_url` > 环境变量 `WXLIKE_SERVER`
/// > [`AppState::DEFAULT_BASE_URL`]。返回 `(base_url, source)`。
pub(crate) fn resolve_initial_base_url(data_dir: Option<&std::path::Path>) -> (String, String) {
    // 1) 持久化配置（本地 SQLite kv）。仅当 client.db 已存在才打开，避免在无库的
    //    全新数据目录里被 SqliteStore::open 顺手创建一个空库文件。
    let saved = data_dir
        .filter(|dir| dir.join("client.db").exists())
        .and_then(|dir| SqliteStore::open(&dir.join("client.db")).ok())
        .and_then(|store| store.kv_get("server.base_url"))
        .and_then(|raw| usable_saved_base_url(&raw));
    if let Some(base) = saved {
        return (base, "saved".to_string());
    }
    // 2) 环境变量（显式配置，即使是旧回环默认也照用，不做 legacy 拒绝）。
    if let Ok(env) = std::env::var("WXLIKE_SERVER") {
        let env = env.trim();
        if !env.is_empty() {
            if let Ok(normalized) = AppState::normalize_base_url(env) {
                return (normalized, "env".to_string());
            }
        }
    }
    // 3) 代码内默认常量（唯一收敛点）。
    (
        AppState::DEFAULT_BASE_URL.to_string(),
        "default".to_string(),
    )
}

#[cfg(test)]
mod prefill_tests {
    use super::*;

    #[test]
    fn legacy_loopback_defaults_do_not_override_public_default() {
        for base in [
            "http://127.0.0.1:8099",
            "http://localhost:8099",
            "http://[::1]:8099",
            "http://10.0.2.2:8099",
        ] {
            assert!(is_legacy_loopback_base_url(base), "{base} 应视为旧默认");
        }
    }

    #[test]
    fn user_saved_server_is_preserved() {
        assert!(!is_legacy_loopback_base_url("http://192.168.1.10:8099"));
        assert!(!is_legacy_loopback_base_url("https://wxlike.example.com"));
        assert!(!is_legacy_loopback_base_url("http://175.178.227.196:8099"));
    }

    #[test]
    fn saved_public_base_url_is_normalized_and_kept() {
        assert_eq!(
            usable_saved_base_url("https://wxlike.example.com/"),
            Some("https://wxlike.example.com".to_string())
        );
        assert_eq!(
            usable_saved_base_url("http://192.168.1.10:8099"),
            Some("http://192.168.1.10:8099".to_string())
        );
    }

    #[test]
    fn saved_legacy_loopback_defaults_are_rejected() {
        for base in [
            "http://127.0.0.1:8099",
            "http://localhost:8099",
            "http://[::1]:8099",
            "http://10.0.2.2:8099",
        ] {
            assert_eq!(usable_saved_base_url(base), None, "{base} 旧默认不应被采用");
            // 尾斜杠经 normalize 去掉后仍应被识别为旧默认。
            assert_eq!(usable_saved_base_url(&format!("{base}/")), None);
        }
    }

    #[test]
    fn saved_invalid_base_url_is_rejected() {
        assert_eq!(usable_saved_base_url("not-a-url"), None);
        assert_eq!(usable_saved_base_url(""), None);
        assert_eq!(usable_saved_base_url("ftp://example.com"), None);
    }
}
