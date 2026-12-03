//! 登录会话管理：列表、吊销单条与吊销其余会话。

use super::*;

impl AppState {
    /// 设备列表：登录会话 + 推送令牌（页面合成一页展示）。
    pub fn sessions_list(&self) -> Result<serde_json::Value, String> {
        self.http().expect_json("GET", "/api/sessions", None)
    }

    /// 远程下线一台设备（按 sid；服务端立即删除会话行）。
    pub fn session_revoke(&self, sid: &str) -> Result<(), String> {
        self.http()
            .expect_empty("POST", &format!("/api/sessions/{sid}/revoke"), None)
    }

    /// 一键退出其他设备（保留当前 token）。
    pub fn sessions_revoke_others(&self) -> Result<serde_json::Value, String> {
        self.http()
            .expect_json("POST", "/api/sessions/revoke-others", None)
    }

}
