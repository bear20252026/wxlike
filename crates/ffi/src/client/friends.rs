//! 好友域：好友列表、入站/出站请求与接受/拒绝。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::panic_guard::catch_result;
use super::*;

#[uniffi::export]
impl WxlikeClient {
    /// 真实通讯录。服务端一次请求即带出 nickname/avatar/signature/gender/region
    /// （JOIN users，消除逐行 profile 的 N+1）；旧服务端缺这些字段时为空串。
    pub fn friends(&self) -> Result<Vec<FfiFriend>, WxlikeError> {
        catch_result(|| {
            let rows = self
                .executor()
                .run("friend.list", &json!({}))
                .map_err(|err| classify(&err))?;
            Ok(rows
                .as_array()
                .map(|items| items.iter().map(friend_from_json).collect())
                .unwrap_or_default())
        })
    }

    /// 待处理的好友申请（收件箱）。服务端按当前 token 的 user_id 取数。
    pub fn friend_requests_incoming(&self) -> Result<Vec<FfiFriendRequest>, WxlikeError> {
        catch_result(|| {
            let rows = self
                .executor()
                .run("friend.requests.incoming", &json!({}))
                .map_err(|err| classify(&err))?;
            Ok(rows
                .as_array()
                .map(|items| items.iter().map(request_from_json).collect())
                .unwrap_or_default())
        })
    }

    /// 我发出的申请（服务端保留 accepted/declined，便于看到结果）。
    pub fn friend_requests_outgoing(&self) -> Result<Vec<FfiFriendRequest>, WxlikeError> {
        catch_result(|| {
            let rows = self
                .executor()
                .run("friend.requests.outgoing", &json!({}))
                .map_err(|err| classify(&err))?;
            Ok(rows
                .as_array()
                .map(|items| items.iter().map(request_from_json).collect())
                .unwrap_or_default())
        })
    }

    /// 发起好友申请。`target` 支持三种互斥目标，Rust 按变体构造请求体，
    /// 服务端内部解析为 user_id：
    ///
    /// * [`FfiFriendTarget::UserId`]：16 位十六进制 user_id（旧语义）；
    /// * [`FfiFriendTarget::Handle`]：WxLike 号（登录名）；
    /// * [`FfiFriendTarget::Phone`]：手机号（服务端鉴权 + per-user 限流防枚举）。
    ///
    /// 解析失败时服务端返回明确错误码，FFI 透传为 `WxlikeError::Unexpected`
    /// （detail 含状态码与 code）：`FRIEND_TARGET_REQUIRED` /
    /// `FRIEND_TARGET_INVALID` / `FRIEND_TARGET_NOT_FOUND` /
    /// `FRIEND_LOOKUP_RATE_LIMITED`。不会静默成功或返回空对象。
    pub fn friend_request_create(
        &self,
        target: FfiFriendTarget,
        message: String,
    ) -> Result<FfiFriendRequest, WxlikeError> {
        catch_result(|| {
            let mut body = serde_json::Map::new();
            let (key, value) = match target {
                FfiFriendTarget::UserId(value) => ("to_user_id", value),
                FfiFriendTarget::Handle(value) => ("to_handle", value),
                FfiFriendTarget::Phone(value) => ("to_phone", value),
            };
            body.insert(key.to_string(), Value::String(value));
            if !message.is_empty() {
                body.insert("message".to_string(), Value::String(message));
            }
            let row = self
                .executor()
                .run("friend.request.create", &Value::Object(body))
                .map_err(|err| classify(&err))?;
            Ok(request_from_json(&row))
        })
    }

    /// 接受好友申请。只有申请接收方能成功；失败原样上抛，不伪造“已添加”。
    pub fn friend_request_accept(&self, req_id: String) -> Result<(), WxlikeError> {
        catch_result(|| {
            self.executor()
                .run("friend.request.accept", &json!({ "req_id": req_id }))
                .map(|_| ())
                .map_err(|err| classify(&err))
        })
    }

    /// 拒绝好友申请。失败原样上抛，列表不本地删除。
    pub fn friend_request_decline(&self, req_id: String) -> Result<(), WxlikeError> {
        catch_result(|| {
            self.executor()
                .run("friend.request.decline", &json!({ "req_id": req_id }))
                .map(|_| ())
                .map_err(|err| classify(&err))
        })
    }
}
