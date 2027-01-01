//! 账号会话：注册/登录/登出、资料、token 与用户 id。

use super::*;

impl AppState {
    pub fn register(&self, name: &str, password: &str) -> Result<serde_json::Value, String> {
        let reply = self.http().expect_json(
            "POST",
            "/api/register",
            Some(&serde_json::json!({"name": name, "password": password})),
        )?;
        let token = session_token(&reply, "注册")?;
        self.set_http_token(Some(token));
        Ok(reply)
    }

    pub fn login(&self, name: &str, password: &str) -> Result<serde_json::Value, String> {
        let reply = self.http().expect_json(
            "POST",
            "/api/login",
            Some(&serde_json::json!({"name": name, "password": password})),
        )?;
        let token = session_token(&reply, "登录")?;
        self.set_http_token(Some(token));
        Ok(reply)
    }

    pub fn logout(&self) -> Result<(), String> {
        self.http().expect_json("POST", "/api/logout", None)?;
        self.set_http_token(None);
        Ok(())
    }

    pub fn me(&self) -> Result<serde_json::Value, String> {
        self.http().expect_json("GET", "/api/me", None)
    }

    /// 直接调一条平台 API（e2e/诊断逃生口：业务方法都该有自己的包装，
    /// 新端点没包好之前测试与工具走这里，别绕过 AppState 私开 HTTP）。
    pub fn raw_json(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        self.http().expect_json(method, path, body)
    }

    pub fn update_profile(
        &self,
        name: Option<&str>,
        avatar: Option<&str>,
        signature: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        self.http().expect_json(
            "PUT",
            "/api/profile",
            Some(&serde_json::json!({
                "name": name, "avatar": avatar, "signature": signature
            })),
        )
    }

    /// 当前登录凭据。`None` = 还没登录。
    ///
    /// 连 hub 与网络诊断都要用它：hub 只从凭据解析身份，不接受客户端自报
    /// `user_id`（issue #3）。测试与前端也不该直接拿整个 `Http`。
    pub fn auth_token(&self) -> Option<String> {
        self.http().effective_token()
    }

    /// 恢复一次登录（重启后重新载入保存的凭据；命令层不做持久化）。
    pub fn set_auth_token(&self, token: &str) {
        self.set_http_token(Some(token.to_string()));
    }

    pub fn user_id(&self) -> Result<String, String> {
        Ok(self.me()?["user_id"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    /// 本地库里跟“这台服务器/这个账号”绑定的凭据一起清掉；锁口令摘要也清，
    /// 否则下一次登录会继承上一个账号的锁。
    pub(super) fn clear_persisted_identity(&self) {
        let slot = self.local_arc();
        let guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(store) = guard.as_ref() else {
            return;
        };
        let _ = store.kv_delete("auth_token");
        let _ = store.kv_delete("account");
        let _ = store.kv_delete("lock_passcode_sha");
    }
}

fn session_token(reply: &serde_json::Value, what: &str) -> Result<String, String> {
    let token = reply["token"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            format!(
                "{what}失败：服务端响应里没有 token（响应 2xx 但没有签发凭据，不是网络问题；\
                 已拒绝保存空凭据）"
            )
        })?;
    Ok(token.to_string())
}
