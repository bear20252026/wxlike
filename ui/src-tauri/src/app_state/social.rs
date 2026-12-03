//! 好友申请与群组：好友列表/申请/接受/拒绝/删除、建群/群列表/群信息。

use super::*;

impl AppState {
    pub fn friends(&self) -> Result<serde_json::Value, String> {
        self.http().expect_json("GET", "/api/friends", None)
    }

    pub fn friend_request(&self, to_user_id: &str, message: &str) -> Result<(), String> {
        self.http().expect_json(
            "POST",
            "/api/friends/requests",
            Some(&serde_json::json!({"to_user_id": to_user_id, "message": message})),
        )?;
        Ok(())
    }

    pub fn friend_requests_incoming(&self) -> Result<serde_json::Value, String> {
        self.http()
            .expect_json("GET", "/api/friends/requests/incoming", None)
    }

    pub fn friend_requests_outgoing(&self) -> Result<serde_json::Value, String> {
        self.http()
            .expect_json("GET", "/api/friends/requests/outgoing", None)
    }

    pub fn friend_accept(&self, req_id: &str) -> Result<(), String> {
        self.http().expect_json(
            "POST",
            &format!("/api/friends/requests/{req_id}/accept"),
            None,
        )?;
        Ok(())
    }

    pub fn friend_decline(&self, req_id: &str) -> Result<(), String> {
        self.http().expect_json(
            "POST",
            &format!("/api/friends/requests/{req_id}/decline"),
            None,
        )?;
        Ok(())
    }

    pub fn friend_delete(&self, user_id: &str) -> Result<(), String> {
        self.http()
            .expect_json("DELETE", &format!("/api/friends/{user_id}"), None)?;
        Ok(())
    }

    pub fn groups_create(&self, name: &str, member_ids: &[String]) -> Result<String, String> {
        let reply = self.http().expect_json(
            "POST",
            "/api/groups",
            Some(&serde_json::json!({"name": name, "member_ids": member_ids})),
        )?;
        Ok(reply["group_id"].as_str().unwrap_or_default().to_string())
    }

    pub fn groups_mine(&self) -> Result<serde_json::Value, String> {
        self.http().expect_json("GET", "/api/groups/mine", None)
    }

    pub fn group_info(&self, group_id: &str) -> Result<serde_json::Value, String> {
        self.http()
            .expect_json("GET", &format!("/api/groups/{group_id}"), None)
    }

}
