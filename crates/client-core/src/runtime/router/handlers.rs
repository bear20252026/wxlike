//! 复合命令（多端点/上传通道）的客户端编排实现：conv.list / conv.ack /
//! media.upload.part。由 `router::composite` 按 action 分发。

use super::support::{get_json, percent_encode};
use crate::ports::{Transport, TransportRequest};
use serde_json::{json, Value};
use wxlike_types::{ActionId, Deadline, DomainError};

pub(super) async fn conv_list(
    transport: &dyn Transport,
    command: &ActionId,
    deadline: Option<Deadline>,
) -> Result<Value, DomainError> {
    let me = get_json(transport, command, "/api/me".to_string(), deadline).await?;
    let me_id = me["user_id"].as_str().unwrap_or_default().to_string();

    // 群/好友列表是会话清单的主体：失败必须显式冒泡，不能返回
    // “只有一半会话”的列表让 UI 当成完整结果缓存。
    let groups = get_json(transport, command, "/api/groups/mine".to_string(), deadline).await?;
    let friends = get_json(transport, command, "/api/friends".to_string(), deadline).await?;
    let mut out: Vec<Value> = Vec::new();
    for group in groups.as_array().cloned().unwrap_or_default() {
        let id = group["id"].as_str().unwrap_or_default().to_string();
        out.push(json!({
            "conv": id,
            "kind": "group",
            "title": group["name"],
            "members": group["member_count"],
        }));
    }
    for friend in friends.as_array().cloned().unwrap_or_default() {
        let uid = friend["friend_id"].as_str().unwrap_or_default().to_string();
        if uid.is_empty() {
            continue;
        }
        out.push(json!({
            "conv": wxlike_types::direct_conv_id(&me_id, &uid),
            "kind": "direct",
            "title": uid,
        }));
    }

    // 未读：逐个问信箱。单条失败不炸整个列表（会话还在，未读未知）。
    for item in out.iter_mut() {
        let conv = item["conv"].as_str().unwrap_or_default().to_string();
        let path = format!("/api/conv/{}/unread", percent_encode(&conv));
        match get_json(transport, command, path, deadline).await {
            Ok(unread) => {
                item["unread"] = unread["unread"].clone();
            }
            Err(err) => {
                item["unread"] = Value::Null;
                item["unread_error"] = json!(err.code());
            }
        }
    }
    Ok(Value::Array(out))
}

pub(super) async fn conv_ack(
    transport: &dyn Transport,
    command: &ActionId,
    params: &Value,
    deadline: Option<Deadline>,
) -> Result<Value, DomainError> {
    let conv = params
        .get("conv")
        .and_then(Value::as_str)
        .ok_or_else(|| DomainError::invalid_field("conv", "conv.ack 缺少 conv 参数"))?;
    let seq = params.get("seq").and_then(Value::as_u64);
    let body = match seq {
        Some(seq) => json!({"seq": seq}),
        None => json!({}),
    };
    let mut request = TransportRequest::post_json(
        format!("/api/conv/{}/read", percent_encode(conv)),
        serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec()),
    )
    .with_command(command.clone());
    request.deadline = deadline;
    let response = transport
        .send(request)
        .await
        .map_err(|err| err.into_domain())?;
    response.json()
}

pub(super) async fn upload_part(
    transport: &dyn Transport,
    params: &Value,
    _deadline: Option<Deadline>,
) -> Result<Value, DomainError> {
    let upload_id = params
        .get("upload_id")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            DomainError::invalid_field("upload_id", "media.upload.part 缺少 upload_id")
        })?;
    if upload_id.is_empty()
        || !upload_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(DomainError::invalid_field(
            "upload_id",
            "upload_id 非法（只允许字母数字、`_`、`-`）",
        ));
    }
    let offset = params
        .get("offset")
        .and_then(Value::as_u64)
        .ok_or_else(|| DomainError::invalid_field("offset", "media.upload.part 缺少 offset"))?;
    let sha256 = params
        .get("sha256")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    let bytes = if let Some(b64) = params.get("data_base64").and_then(Value::as_str) {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|err| {
                DomainError::invalid_field("data_base64", format!("base64 解码失败：{err}"))
            })?
    } else if params.get("file").is_some() {
        // 核心（含 wasm）不碰文件系统；移动端壳应先读文件再 base64 传入。
        return Err(DomainError::invalid(
            "media.upload.part 核心路由仅支持 data_base64；file 本地路径由壳/CLI 读取后以 data_base64 传入",
        ));
    } else {
        return Err(DomainError::invalid_field(
            "data_base64",
            "media.upload.part 缺少 data_base64（或 file）",
        ));
    };

    let response = transport
        .upload_chunk(upload_id, offset, &bytes, sha256)
        .await
        .map_err(|err| err.into_domain())?;
    response.json()
}
