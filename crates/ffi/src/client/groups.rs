//! 群管理写/读：建群、群改名、群资料。
//!
//! 走真实服务端 HTTP 路由（`POST /api/groups`、`PUT /api/groups/{id}`、
//! `GET /api/groups/{id}`），与 Web/桌面同一套鉴权、幂等与域校验。
//! 这些动作不在 cmd catalog 的移动端白名单内，而旧 `CoreHandle` 通用通道的
//! 建群能力随第二内核一起退休；这里用类型化方法补齐，避免 Android/iOS
//! 再次分叉成“一边能建群、一边 NOT_IMPLEMENTED”。

use super::panic_guard::catch_result;
use super::*;
use crate::types::{FfiGroupCreated, FfiGroupInfo};

fn group_info_from_json(value: &Value) -> FfiGroupInfo {
    FfiGroupInfo {
        id: value["id"]
            .as_str()
            .or_else(|| value["group_id"].as_str())
            .unwrap_or_default()
            .to_string(),
        name: value["name"].as_str().unwrap_or_default().to_string(),
        owner_uid: value["owner_uid"].as_str().unwrap_or_default().to_string(),
        my_role: value["my_role"].as_str().unwrap_or_default().to_string(),
        visibility: value["visibility"].as_str().unwrap_or_default().to_string(),
        dissolved: value["dissolved"].as_bool().unwrap_or(false),
    }
}

fn unique_idem_key() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("ffi-group-create-{}-{nanos:x}", std::process::id())
}

#[uniffi::export]
impl WxlikeClient {
    /// 建群：`POST /api/groups`，带 `Idempotency-Key` 防重试重复建群。
    ///
    /// `idempotency_key` 传空时由 Rust 生成一次性键；调用方若会自动重试，
    /// 必须在重试间复用同一个 key。
    pub fn group_create(
        &self,
        name: String,
        member_ids: Vec<String>,
        idempotency_key: String,
    ) -> Result<FfiGroupCreated, WxlikeError> {
        catch_result(|| {
            if name.trim().is_empty() {
                return Err(WxlikeError::invalid("群名称不能为空"));
            }
            let key = if idempotency_key.trim().is_empty() {
                unique_idem_key()
            } else {
                idempotency_key
            };
            let body = json!({ "name": name, "member_ids": member_ids });
            let reply = self
                .http()
                .expect_json_with_headers(
                    "POST",
                    "/api/groups",
                    Some(&body),
                    &[("Idempotency-Key", key.as_str())],
                )
                .map_err(|err| classify(&err))?;
            let group_id = reply["group_id"].as_str().unwrap_or_default().to_string();
            if group_id.is_empty() {
                return Err(WxlikeError::unexpected("建群响应缺少 group_id"));
            }
            Ok(FfiGroupCreated {
                group_id,
                members: reply["members"].as_i64().unwrap_or(0),
            })
        })
    }

    /// 群改名：`PUT /api/groups/{id}`（服务端仅 owner/admin 可改，同名幂等）。
    pub fn group_rename(
        &self,
        group_id: String,
        name: String,
    ) -> Result<FfiGroupInfo, WxlikeError> {
        catch_result(|| {
            if group_id.trim().is_empty() {
                return Err(WxlikeError::invalid("group_id 不能为空"));
            }
            if name.trim().is_empty() {
                return Err(WxlikeError::invalid("群名称不能为空"));
            }
            let path = format!("/api/groups/{group_id}");
            let reply = self
                .http()
                .expect_json("PUT", &path, Some(&json!({ "name": name })))
                .map_err(|err| classify(&err))?;
            Ok(group_info_from_json(&reply))
        })
    }

    /// 群资料：`GET /api/groups/{id}`。
    pub fn group_info(&self, group_id: String) -> Result<FfiGroupInfo, WxlikeError> {
        catch_result(|| {
            if group_id.trim().is_empty() {
                return Err(WxlikeError::invalid("group_id 不能为空"));
            }
            let path = format!("/api/groups/{group_id}");
            let reply = self
                .http()
                .expect_json("GET", &path, None)
                .map_err(|err| classify(&err))?;
            Ok(group_info_from_json(&reply))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_info_maps_server_fields() {
        let info = group_info_from_json(&json!({
            "id": "g1", "name": "开发群", "owner_uid": "u1",
            "my_role": "owner", "visibility": "private", "dissolved": false
        }));
        assert_eq!(info.id, "g1");
        assert_eq!(info.name, "开发群");
        assert_eq!(info.my_role, "owner");
        assert!(!info.dissolved);
    }

    #[test]
    fn unique_idem_keys_differ() {
        let first = unique_idem_key();
        std::thread::sleep(std::time::Duration::from_millis(1));
        assert_ne!(first, unique_idem_key());
    }
}
