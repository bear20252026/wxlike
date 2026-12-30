//! 消息发送与历史：文本/图片/语音/文件/贴纸/视频/密文发送、回执/转发/撤回/搜索/收藏。
//!
//! 明文发送（text/image/voice/file/sticker）统一经 [`AppState::send_message_via_client_core`]
//! 交给共享核心 `Session` 的 `msg.send`；撤回/转发走 `msg.recall`/`msg.forward`。
//! 桌面不再保留 QUIC 连接、桌面 outbox 泵或 HTTP 回退。

use super::*;

/// 由 HTTP/QUIC 共用的 JSON body 构造富消息 `MsgBody`（voice/file/sticker），
/// 与旧 `msgmeta` 校验保持同一套规则。
pub(crate) fn rich_msg_body(kind: &str, body: &serde_json::Value) -> Result<MsgBody, String> {
    let media_id = body
        .get("media_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    match kind {
        "voice" => {
            let duration_ms = body
                .get("duration_ms")
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0);
            let waveform = match body.get("waveform") {
                Some(serde_json::Value::Array(items)) => items
                    .iter()
                    .map(|item| {
                        item.as_u64()
                            .and_then(|n| u8::try_from(n).ok())
                            .ok_or_else(|| "waveform 必须是 0..=255 整数数组".to_string())
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                Some(serde_json::Value::Null) | None => Vec::new(),
                Some(_) => return Err("waveform 必须是 0..=255 整数数组".to_string()),
            };
            let payload = wxlike_core::msgmeta::VoicePayload {
                media_id: media_id.to_string(),
                duration_ms,
                waveform,
                asr: None,
            };
            payload.validate()?;
            Ok(MsgBody::Custom {
                kind: wxlike_core::msgmeta::rich_kind::VOICE.to_string(),
                payload: serde_json::to_value(&payload).map_err(|e| e.to_string())?,
            })
        }
        "file" => {
            let payload = wxlike_core::msgmeta::FilePayload {
                media_id: media_id.to_string(),
                name: body
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                size: body
                    .get("size")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
                sha256: body
                    .get("sha256")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            };
            payload.validate()?;
            Ok(MsgBody::Custom {
                kind: wxlike_core::msgmeta::rich_kind::FILE.to_string(),
                payload: serde_json::to_value(&payload).map_err(|e| e.to_string())?,
            })
        }
        "sticker" => {
            let payload = wxlike_core::msgmeta::StickerPayload {
                media_id: media_id.to_string(),
                pack: body
                    .get("pack")
                    .and_then(serde_json::Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("default")
                    .to_string(),
                id: body
                    .get("sticker")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            };
            payload.validate()?;
            Ok(MsgBody::Custom {
                kind: wxlike_core::msgmeta::rich_kind::STICKER.to_string(),
                payload: serde_json::to_value(&payload).map_err(|e| e.to_string())?,
            })
        }
        other => Err(format!("不支持的富消息类型：{other}")),
    }
}

impl AppState {
    /// 经共享核心执行一条 catalog 命令（内部助手；调用方负责规整 params）。
    fn dispatch_action(&self, action: &str, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let action_id = wxlike_types::ActionId::parse(action)
            .map_err(|err| format!("{action} action id: {err}"))?;
        let trace = wxlike_types::TraceId::derive(
            params
                .get("msg_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("desktop"),
        );
        let request = wxlike_types::ActionRequest::new(action_id, params, trace);
        match self.dispatch_client_core(request)? {
            wxlike_types::ActionOutcome::Empty => Ok(serde_json::json!({})),
            wxlike_types::ActionOutcome::Ok { data } => Ok(data.unwrap_or(serde_json::json!({}))),
            wxlike_types::ActionOutcome::Failed { error } => Err(error.to_string()),
        }
    }

    /// Recalls one of my own messages（hub 校验作者身份；伪造撤回在服务端被丢弃）。
    pub fn recall_msg(&self, conv_id: &str, target_hex: &str) -> Result<(), String> {
        let target: MsgId = decode_msg_id(target_hex).ok_or("bad msg id")?;
        self.dispatch_action(
            "msg.recall",
            serde_json::json!({ "conv": conv_id, "msg_id": hex_str(&target) }),
        )?;
        Ok(())
    }

    /// Forwards one message into another conversation as a structured snapshot。
    ///
    /// 秘密会话的内容禁止转发：来源或目标会话任一为秘密会话即拒绝。
    pub fn forward_message(
        &self,
        to_conv: &str,
        _to: Vec<String>,
        item: &serde_json::Value,
    ) -> Result<(), String> {
        let from = item
            .get("from_conv")
            .or_else(|| item.get("origin_conv"))
            .and_then(serde_json::Value::as_str)
            .filter(|v| !v.is_empty())
            .ok_or("转发缺少源会话")?;
        if self.conv_is_secret(from)? {
            return Err("秘密聊天的消息不能转发".into());
        }
        if self.conv_is_secret(to_conv)? {
            return Err("不能转发到秘密聊天".into());
        }
        let msg_id = item
            .get("msg_id")
            .and_then(serde_json::Value::as_str)
            .filter(|v| !v.is_empty())
            .ok_or("转发缺少消息 id")?;
        self.dispatch_action(
            "msg.forward",
            serde_json::json!({
                "conv": to_conv, "to_conv": to_conv, "from_conv": from, "msg_id": msg_id,
            }),
        )?;
        Ok(())
    }

    /// Sends one secret-chat message。
    ///
    /// E2EE 密文发送命令尚未接入共享核心 router：在补齐 `client-core` 对应命令前
    /// fail-closed，绝不退化成明文或旧 QUIC 发送。
    pub fn send_secret_text_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        text: &str,
        _key: Option<&str>,
    ) -> Result<bool, String> {
        let _ = self.seal_secret_payload(&to, text)?;
        let _ = conv_id;
        Err("秘密聊天加密发送尚未接入共享核心路由（fail-closed）".to_string())
    }

    /// Encrypt one secret-chat text into a keyed E2EE_DM payload（加密策略保留；
    /// 落盘/补发由共享核心承担）。
    fn seal_secret_payload(&self, to: &[String], text: &str) -> Result<serde_json::Value, String> {
        let peer = to
            .first()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| "秘密聊天需要明确的接收方".to_string())?
            .clone();
        let (sealed, my_device) = {
            let mut guard = self.secret.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(store) = guard.as_mut() else {
                return Err("secret chat not enabled".into());
            };
            let my_device = store.crypto.device().identity_fingerprint();
            if let Err(err) = wxlike_core::e2ee::validate_device_id(&my_device) {
                return Err(format!(
                    "本机设备标识非法，已取消发送（fail-closed）：{err}"
                ));
            }
            let sealed = if let Some(session_key) = store.crypto.dm_session_key_for_user(&peer) {
                store
                    .crypto
                    .encrypt_dm_existing_keyed(&session_key, text.as_bytes())
            } else {
                let bundle = self
                    .http()
                    .expect_json("GET", &format!("/api/keys/{peer}"), None)
                    .ok()
                    .and_then(|v| serde_json::from_value::<wxlike_core::e2ee::PreKeyBundle>(v).ok())
                    .filter(|p| !p.identity.is_empty() && !p.one_time_keys.is_empty())
                    .ok_or_else(|| {
                        format!("对方（{peer}）没有可用的预密钥：秘密聊天不能发送明文，已取消发送")
                    })?;
                let peer_device = bundle.identity.clone();
                if let Err(err) = wxlike_core::e2ee::validate_device_id(&peer_device) {
                    return Err(format!(
                        "对方设备标识非法，已取消发送（fail-closed）：{err}"
                    ));
                }
                let session_key = wxlike_core::e2ee::device_session_key(&peer, &peer_device);
                store
                    .crypto
                    .encrypt_dm_keyed(&session_key, &peer, &bundle, text.as_bytes())
            };
            let sealed = sealed
                .map_err(|err| format!("秘密聊天加密失败，已取消发送（不会退化成明文）：{err}"))?;
            store.persist()?;
            (sealed, my_device)
        };
        Ok(serde_json::json!({
            "peer": peer,
            "sender_device": my_device,
            "pre_key": sealed.pre_key,
            "body": sealed.body,
        }))
    }

    /// One page of server-side history for a conversation；`before_seq = 0`
    /// means "newest page". Returns the raw reply already mapped to event shape.
    pub fn load_history(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> Result<serde_json::Value, String> {
        self.http().expect_json(
            "GET",
            &format!("/api/history/{conv_id}?before_seq={before_seq}&limit={limit}"),
            None,
        )
    }

    pub fn search_messages(&self, q: &str, limit: usize) -> Result<serde_json::Value, String> {
        self.http().expect_json(
            "GET",
            &format!("/api/search/messages?q={}&limit={limit}", urlencode(q)),
            None,
        )
    }

    /// 收藏新增：消息快照走 favorites 动作面 `favorite.message.add`。
    pub fn favorite_add(&self, item: &serde_json::Value) -> Result<serde_json::Value, String> {
        self.http().expect_json(
            "POST",
            "/api/v1/favorites/actions/favorite.message.add",
            Some(item),
        )
    }

    /// 收藏列表：动作面统一回 `{items}`；保留旧调用方读取的 `favorites` 键别名。
    pub fn favorites_list(&self, limit: usize) -> Result<serde_json::Value, String> {
        let reply = self.http().expect_json(
            "POST",
            "/api/v1/favorites/actions/favorite.list",
            Some(&serde_json::json!({ "limit": limit })),
        )?;
        let items = reply
            .get("items")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .ok_or_else(|| "favorite.list 响应缺少 items 数组，拒绝伪造空列表".to_string())?;
        let mut out = reply;
        if let Some(obj) = out.as_object_mut() {
            if !obj.contains_key("favorites") {
                obj.insert("favorites".to_string(), serde_json::Value::Array(items));
            }
        }
        Ok(out)
    }

    /// 收藏删除：`favorite.delete` 回 `{deleted:true}`。
    pub fn favorite_remove(&self, id: &str) -> Result<(), String> {
        self.http().expect_json(
            "POST",
            "/api/v1/favorites/actions/favorite.delete",
            Some(&serde_json::json!({ "id": id })),
        )?;
        Ok(())
    }
}
