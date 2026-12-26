//! 消息发送与历史：文本/图片/红包/语音/文件/贴纸/视频/密文发送、状态回执、转发/撤回/已读/合并转发/历史/搜索与收藏。

use super::*;

/// 与 `messaging_quic_fallback_msg_id` 同算法的稳定 id：同一条秘密消息的
/// 重试/回退复用同一个 msg_id，服务端按 msg_id 去重，避免重试变两条。
fn secret_quic_msg_id(key: &str, user_id: &str, conv_id: &str) -> [u8; 16] {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in [key, user_id, conv_id] {
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

/// 由 HTTP/QUIC 共用的 JSON body 构造富消息 `MsgBody`（voice/file/sticker），
/// 与 [`AppState::send_*_status`] 使用同一套 `msgmeta` 校验。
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
    pub fn send_text(&self, conv_id: &str, to: Vec<String>, text: &str) -> Result<(), String> {
        self.send_text_status(conv_id, to, text).map(|_| ())
    }

    /// Image message: `MsgBody::Bytes(media_id)` — the reference, never the
    /// bytes (WP-05); the peer downloads by id.
    pub fn send_image(&self, conv_id: &str, to: Vec<String>, media_id: &str) -> Result<(), String> {
        self.send_image_status(conv_id, to, media_id).map(|_| ())
    }

    pub fn send_redpacket(
        &self,
        conv_id: &str,
        to: Vec<String>,
        redpacket_id: &str,
        amount: i64,
        count: i64,
        memo: &str,
    ) -> Result<(), String> {
        self.send_body(
            conv_id,
            to,
            MsgBody::Custom {
                kind: "wallet.redpacket".into(),
                payload: serde_json::json!({
                    "redpacket_id": redpacket_id,
                    "amount": amount,
                    "count": count,
                    "memo": memo,
                }),
            },
        )?;
        Ok(())
    }

    /// Voice note: bars arrive precomputed by the webview (decoded from the
    /// recording), so the Rust side only validates and sends.
    pub fn send_voice(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        duration_ms: u32,
        waveform: Vec<u8>,
    ) -> Result<(), String> {
        self.send_voice_status(conv_id, to, media_id, duration_ms, waveform)
            .map(|_| ())
    }

    pub fn send_file(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        name: &str,
        size: u64,
        sha256: &str,
    ) -> Result<(), String> {
        self.send_file_status(conv_id, to, media_id, name, size, sha256)
            .map(|_| ())
    }

    pub fn send_sticker(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        pack: &str,
        id: &str,
    ) -> Result<(), String> {
        self.send_sticker_status(conv_id, to, media_id, pack, id)
            .map(|_| ())
    }

    pub fn send_video(
        &self,
        conv_id: &str,
        to: Vec<String>,
        payload: &serde_json::Value,
    ) -> Result<(), String> {
        let parsed: wxlike_core::msgmeta::VideoPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("bad video payload: {e}"))?;
        parsed.validate()?;
        self.send_body(
            conv_id,
            to,
            MsgBody::Custom {
                kind: "msg.video".into(),
                payload: payload.clone(),
            },
        )?;
        Ok(())
    }

    /// Sends one secret-chat message. **fail closed**: any crypto-side failure
    /// (no peer bundle, drained pre-keys, no session) cancels the send — a
    /// secret chat must never degrade to cleartext (issue #4).
    pub fn send_secret_text(
        &self,
        conv_id: &str,
        to: Vec<String>,
        text: &str,
    ) -> Result<(), String> {
        let _ = self.send_secret_text_status(conv_id, to, text, None)?;
        Ok(())
    }

    /// Encrypt one secret-chat text into a keyed E2EE_DM custom payload.
    ///
    /// Fail closed: any crypto-side failure (no peer bundle, drained pre-keys,
    /// no local identity, malformed device id) cancels the send — a secret chat
    /// must never degrade to cleartext (issue #4). The ratchet state is persisted
    /// before the payload leaves this function.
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
            // 棘轮已经前进：发出去之前先把新状态落盘，否则进程此刻被杀，
            // 下一条消息会用同一个索引重发，对方直接解不开。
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

    /// Keyed secret-chat send: encrypts at rest in the E2EE_DM envelope, derives
    /// a stable msg_id from the request idempotency key, and uses the shared
    /// outbox retry path when the live connection is unavailable.
    pub fn send_secret_text_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        text: &str,
        key: Option<&str>,
    ) -> Result<bool, String> {
        let me = self.user_id()?;
        let payload = self.seal_secret_payload(&to, text)?;
        let mut env = Envelope::with_body(
            conv_id,
            me.clone(),
            to,
            self.next_seq(),
            MsgBody::Custom {
                kind: custom_kind::E2EE_DM.into(),
                payload,
            },
        );
        if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
            env.msg_id = secret_quic_msg_id(key, &me, conv_id);
        }
        // 本地回显用自己已知的明文：拿自己的密文走接收路径必然失败（对端是自己，没有会话）。
        match wait(self.client()?.send(&env)) {
            Ok(()) => {
                self.append_own_echo(&env, Some(text));
                Ok(true)
            }
            Err(err) => {
                self.queue_for_retry(&env, &err, Some(text))?;
                Ok(false)
            }
        }
    }

    pub(crate) fn send_text_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        text: &str,
    ) -> Result<bool, String> {
        let (_, accepted) = self.send_body_status(conv_id, to, MsgBody::Text(text.to_string()))?;
        Ok(accepted)
    }

    pub(crate) fn send_image_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
    ) -> Result<bool, String> {
        let (_, accepted) =
            self.send_body_status(conv_id, to, MsgBody::Bytes(media_id.as_bytes().to_vec()))?;
        Ok(accepted)
    }

    pub(crate) fn send_voice_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        duration_ms: u32,
        waveform: Vec<u8>,
    ) -> Result<bool, String> {
        let payload = wxlike_core::msgmeta::VoicePayload {
            media_id: media_id.to_string(),
            duration_ms,
            waveform,
            asr: None, // 转文字占位: provider lands at P4
        };
        payload.validate()?;
        let (_, accepted) = self.send_body_status(
            conv_id,
            to,
            MsgBody::Custom {
                kind: "msg.voice".into(),
                payload: serde_json::to_value(&payload).map_err(|e| e.to_string())?,
            },
        )?;
        Ok(accepted)
    }

    pub(crate) fn send_file_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        name: &str,
        size: u64,
        sha256: &str,
    ) -> Result<bool, String> {
        let payload = wxlike_core::msgmeta::FilePayload {
            media_id: media_id.to_string(),
            name: name.to_string(),
            size,
            sha256: sha256.to_string(),
        };
        payload.validate()?;
        let (_, accepted) = self.send_body_status(
            conv_id,
            to,
            MsgBody::Custom {
                kind: "msg.file".into(),
                payload: serde_json::to_value(&payload).map_err(|e| e.to_string())?,
            },
        )?;
        Ok(accepted)
    }

    pub(crate) fn send_sticker_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        pack: &str,
        id: &str,
    ) -> Result<bool, String> {
        let payload = wxlike_core::msgmeta::StickerPayload {
            media_id: media_id.to_string(),
            pack: pack.to_string(),
            id: id.to_string(),
        };
        payload.validate()?;
        let (_, accepted) = self.send_body_status(
            conv_id,
            to,
            MsgBody::Custom {
                kind: "msg.sticker".into(),
                payload: serde_json::to_value(&payload).map_err(|e| e.to_string())?,
            },
        )?;
        Ok(accepted)
    }

    /// Transient "I'm typing" ping. The hub routes it online-only; it is
    /// never stored, so nothing is sent back on reconnect.
    pub fn send_typing(&self, conv_id: &str, to: Vec<String>) -> Result<(), String> {
        self.send_body(
            conv_id,
            to,
            MsgBody::Custom {
                kind: custom_kind::TYPING.into(),
                payload: serde_json::json!({ "conv_id": conv_id }),
            },
        )?;
        Ok(())
    }

    /// Forwards one message into another conversation as a structured
    /// snapshot (the original stays where it is; a recall does not follow).
    ///
    /// **秘密会话的内容禁止转发**：转发会造出第三份副本，而密钥只在两端，
    /// 消失消息也不追到副本上。来源会话必须由调用方显式携带 `from_conv`；
    /// 缺失时拒绝，避免退回“拿目标会话当来源”的旧行为。
    pub fn forward_message(
        &self,
        to_conv: &str,
        to: Vec<String>,
        item: &serde_json::Value,
    ) -> Result<(), String> {
        // 新桥发的条目用 `from_conv`；旧转发快照沿用 `origin_conv`。
        // 两者都缺失才拒绝，绝不退回用目标会话当来源。
        let from = item
            .get("from_conv")
            .or_else(|| item.get("origin_conv"))
            .and_then(|v| v.as_str())
            .filter(|v| !v.is_empty())
            .ok_or("转发缺少源会话")?;
        if self.conv_is_secret(from)? {
            return Err("秘密聊天的消息不能转发".into());
        }
        if self.conv_is_secret(to_conv)? {
            return Err("不能转发到秘密聊天".into());
        }
        self.send_body(
            to_conv,
            to,
            MsgBody::Custom {
                kind: custom_kind::FORWARD.into(),
                payload: item.clone(),
            },
        )?;
        Ok(())
    }

    /// Recalls one of my own messages (hub verifies authorship; a forged
    /// recall is dropped server-side, WP-03 A3).
    pub fn recall_msg(&self, conv_id: &str, target_hex: &str) -> Result<(), String> {
        let target: MsgId = decode_msg_id(target_hex).ok_or("bad msg id")?;
        let me = self.user_id()?;
        let env = Envelope::recall(conv_id, me, target);
        let client = self.client()?;
        wait(client.send(&env)).map_err(|e| format!("send: {e:#}"))?;
        Ok(())
    }

    /// Read receipt for everything up to `up_to_hex` (P1): the hub routes it
    /// back to the original author, whose UI flips ✓ to ✓✓.
    pub fn send_read_receipt(&self, conv_id: &str, up_to_hex: &str) -> Result<(), String> {
        let up_to: MsgId = decode_msg_id(up_to_hex).ok_or("bad msg id")?;
        let me = self.user_id()?;
        let mut env =
            Envelope::with_body(conv_id, me, Vec::new(), 0, MsgBody::Notice(String::new()));
        env.kind = wxlike_core::MsgKind::System;
        env.quote_of = Some(up_to);
        env.receipt = Some(wxlike_core::Receipt::Read {
            up_to_msg_id: up_to,
        });
        let client = self.client()?;
        wait(client.send(&env)).map_err(|e| format!("send: {e:#}"))?;
        Ok(())
    }

    /// Merged forward: several messages bundled into one card.
    pub fn merge_forward(
        &self,
        to_conv: &str,
        to: Vec<String>,
        items: &[serde_json::Value],
    ) -> Result<(), String> {
        if items.is_empty() {
            return Err("没有选中要合并转发的消息".into());
        }
        // 与单条转发同一条规则：任何一条来自秘密会话，整批都不发。
        // 状态查询失败同样 fail-closed（`?` 直接中止整批转发）。
        for item in items {
            if let Some(from) = item.get("conv_id").and_then(|v| v.as_str()) {
                if self.conv_is_secret(from)? {
                    return Err("选中项里有秘密聊天的消息，不能转发".into());
                }
            }
        }
        self.send_body(
            to_conv,
            to,
            MsgBody::Custom {
                kind: custom_kind::MERGE_FORWARD.into(),
                payload: serde_json::json!({
                    "title": format!("{} 条聊天记录", items.len()),
                    "items": items,
                }),
            },
        )?;
        Ok(())
    }

    /// One page of server-side history for a conversation; `before_seq = 0`
    /// means "newest page". Returns the raw reply (`messages` +
    /// `next_before_seq`), already mapped to the event payload shape.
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

    /// 收藏新增：消息快照走 favorites 动作面 `favorite.message.add`
    /// （服务端经 MessageAuthority 权威回查源消息，客户端快照字段不可信）。
    pub fn favorite_add(&self, item: &serde_json::Value) -> Result<serde_json::Value, String> {
        self.http().expect_json(
            "POST",
            "/api/v1/favorites/actions/favorite.message.add",
            Some(item),
        )
    }

    /// 收藏列表：动作面统一回 `{items}`；本 AppState 助手保留旧调用方读取的
    /// `favorites` 键别名（仅响应映射，不改变服务端契约）。
    /// 响应缺少 `items` 数组时 fail-closed 返回 Err，绝不伪造空列表。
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

    /// 收藏删除：`favorite.delete` 回 `{deleted:true}`（非空 JSON），用 expect_json 接收后丢弃。
    pub fn favorite_remove(&self, id: &str) -> Result<(), String> {
        self.http().expect_json(
            "POST",
            "/api/v1/favorites/actions/favorite.delete",
            Some(&serde_json::json!({ "id": id })),
        )?;
        Ok(())
    }
}
