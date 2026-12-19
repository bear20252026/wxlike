//! 个人资料域：查看/更新资料与头像。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::panic_guard::catch_result;
use super::*;

#[uniffi::export]
impl WxlikeClient {
    /// 查资料。`/api/profile/{id}` 是平台 S-01 的唯一可见性入口；
    /// 未登录会 401，陌生用户只返回 user_id/name/avatar，签名不回。
    pub fn profile(&self, user_id: String) -> Result<FfiProfile, WxlikeError> {
        catch_result(|| {
            let reply = self
                .http()
                .expect_json("GET", &format!("/api/profile/{user_id}"), None)
                .map_err(|err| classify(&err))?;
            Ok(profile_from_json(&reply))
        })
    }

    /// 我的资料（`GET /api/me`，含签名）。
    pub fn me(&self) -> Result<FfiProfile, WxlikeError> {
        catch_result(|| {
            let reply = self
                .executor()
                .run("me.info", &json!({}))
                .map_err(|err| classify(&err))?;
            Ok(profile_from_json(&reply))
        })
    }

    /// 更新自己的资料。支持 name/avatar/signature/gender/region/phone；
    /// 全部字段都没给会被服务端 422 拒绝，这里也不制造“空更新成功”。
    ///
    /// 语义：`None` = 本次不修改该字段；`Some("")` = 清空该字段（phone 清空
    /// 同样合法）。phone 非空时服务端做归一化与格式校验，非法格式返回 **422**
    /// （`PUT /api/profile` 的 `BadInput` 默认映射；注意与加好友目标解析的
    /// 400 `FRIEND_TARGET_INVALID` 区分）。
    pub fn update_profile(
        &self,
        name: Option<String>,
        avatar: Option<String>,
        signature: Option<String>,
        gender: Option<String>,
        region: Option<String>,
        phone: Option<String>,
    ) -> Result<FfiProfile, WxlikeError> {
        catch_result(|| {
            let mut body = serde_json::Map::new();
            if let Some(value) = name {
                body.insert("name".into(), Value::String(value));
            }
            if let Some(value) = avatar {
                body.insert("avatar".into(), Value::String(value));
            }
            if let Some(value) = signature {
                body.insert("signature".into(), Value::String(value));
            }
            if let Some(value) = gender {
                body.insert("gender".into(), Value::String(value));
            }
            if let Some(value) = region {
                body.insert("region".into(), Value::String(value));
            }
            if let Some(value) = phone {
                body.insert("phone".into(), Value::String(value));
            }
            if body.is_empty() {
                return Err(WxlikeError::invalid("profile.update 至少需要一个字段"));
            }
            let reply = self
                .http()
                .expect_json("PUT", "/api/profile", Some(&Value::Object(body)))
                .map_err(|err| classify(&err))?;
            Ok(profile_from_json(&reply))
        })
    }

    /// 把本人已上传完成的图片媒体设为头像（`POST /api/profile/avatar`）。
    ///
    /// `media_id` 来自媒体上传完成回执（`media_upload_complete` 的 `media_id`）。
    /// 服务端校验：媒体存在、属主是本人、content-type 为图片类型（`image/` 前缀）；失败分别
    /// 返回 `MEDIA_NOT_FOUND` / `MEDIA_NOT_OWNER` / `MEDIA_TYPE_NOT_ALLOWED`，
    /// FFI 透传为 `WxlikeError::Unexpected`，不会伪造成功。成功返回更新后的资料。
    pub fn set_avatar(&self, media_id: String) -> Result<FfiProfile, WxlikeError> {
        catch_result(|| {
            let reply = self
                .http()
                .expect_json(
                    "POST",
                    "/api/profile/avatar",
                    Some(&json!({ "media_id": media_id })),
                )
                .map_err(|err| classify(&err))?;
            Ok(profile_from_json(&reply))
        })
    }

    // ---------------------------------------------------------------- 连接
}
