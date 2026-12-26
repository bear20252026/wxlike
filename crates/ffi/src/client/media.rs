//! 媒体域：分片上传/语音上传、图片/语音发送、blob 读取与进度。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::panic_guard::catch_result;
use super::*;

/// 语音波形采样格数（服务端校验恰好 40 格、每格 0..=100）。
const WAVEFORM_SAMPLES: usize = 40;

#[uniffi::export]
impl WxlikeClient {
    /// `media.upload.begin`：发起一次 v1 分片上传会话（底层走已有的
    /// `media.upload.start` 命令，`crates/client/src/execute/handlers.rs`）。
    ///
    /// 只建会话、不发字节；返回服务端分配的真实 `upload_id`。参数形状与
    /// `media.upload.start` 对齐：`purpose/name/size/mime` 必填，`digest` 可选。
    pub fn media_upload_begin(
        &self,
        purpose: String,
        name: String,
        size: i64,
        mime: String,
        digest: String,
    ) -> Result<FfiMediaUploadSession, WxlikeError> {
        catch_result(|| {
            if size <= 0 {
                return Err(WxlikeError::invalid("size 必须为正整数（声明字节数）"));
            }
            if name.trim().is_empty() || mime.trim().is_empty() {
                return Err(WxlikeError::invalid("name / mime 均不能为空"));
            }
            // 服务端 Purpose 枚举只认 attachment/avatar/sticker/voice/video/file/backup/derived
            // （crates/features/media/src/model.rs）。移动端语义别名（chat-image/photo 等）
            // 在这里归一到合法值，避免把客户端词直接发给服务端被 400 拒绝。
            let purpose = normalize_media_purpose(&purpose);
            let mut params = json!({
                "purpose": purpose,
                "name": name,
                "size": size,
                "mime": mime,
            });
            if !digest.trim().is_empty() {
                params["digest"] = json!(digest.trim());
            }
            let reply = self
                .executor()
                .run("media.upload.start", &params)
                .map_err(|err| classify(&err))?;
            let upload_id = reply["upload_id"]
                .as_str()
                .or_else(|| reply["id"].as_str())
                .unwrap_or_default()
                .to_string();
            if upload_id.is_empty() {
                return Err(WxlikeError::unexpected(format!(
                    "media.upload.start 成功但未返回 upload_id：{reply}"
                )));
            }
            // 服务端 UploadSession 字段是 chunk_size（默认 max_chunk_bytes，通常 8 MiB）；
            // 兼容旧名 part_size / part_size_bytes。
            let part_size = reply["chunk_size"]
                .as_i64()
                .or_else(|| reply["part_size"].as_i64())
                .or_else(|| reply["part_size_bytes"].as_i64())
                .unwrap_or(0);
            Ok(FfiMediaUploadSession {
                upload_id,
                purpose,
                name,
                size,
                mime,
                part_size,
                raw_json: reply.to_string(),
            })
        })
    }

    /// `media.upload.part`：上传一个分片（真实链路）。
    ///
    /// 走 `Http::upload_chunk` → `PUT /api/v1/uploads/{upload_id}/chunks?offset={offset}`，
    /// body 为原始字节，`digest` 非空时带 `x-chunk-sha256` 头。服务端按 offset 顺序落盘，
    /// 重复 offset 且摘要一致时幂等重放；返回服务端确认后的 `offset/declared_size/complete`。
    ///
    /// 服务端现状（`crates/features/media/src/http.rs` + `uploads.rs`，已由媒体挂载代理
    /// merge 进 `/api/v1`）：**分片入口已存在**，路径是 `/chunks`（offset 语义），不是
    /// 早期假设的 `/parts`（part_no/total）。因此这里按真实形状实现，无需服务端再补路由。
    ///
    /// 404（会话不存在/过期）、409（offset 错位/字节冲突）、413（分片超 chunk_size）、
    /// 400（分片摘要不符）都会经 `classify` 上抛为明确错误，移动端网壳进入失败态并可重试，
    /// **绝不返回假分片回执**。`content_type` 不再需要：分片端点固定 `application/octet-stream`，
    /// 会话 MIME 在 `media_upload_begin` 时已声明。
    pub fn media_upload_part(
        &self,
        upload_id: String,
        offset: i64,
        bytes: Vec<u8>,
        digest: String,
    ) -> Result<FfiUploadPartAck, WxlikeError> {
        catch_result(|| {
            if upload_id.trim().is_empty() {
                return Err(WxlikeError::invalid("upload_id 为空"));
            }
            if offset < 0 {
                return Err(WxlikeError::invalid("offset 不能为负"));
            }
            if bytes.is_empty() {
                return Err(WxlikeError::invalid("分片字节为空（服务端拒绝空片）"));
            }
            let reply = self
                .http()
                .upload_chunk(
                    &upload_id,
                    offset as u64,
                    &bytes,
                    if digest.trim().is_empty() {
                        None
                    } else {
                        Some(digest.trim())
                    },
                )
                .map_err(|err| classify(&err))?;
            Ok(FfiUploadPartAck {
                upload_id: reply["upload_id"]
                    .as_str()
                    .unwrap_or(&upload_id)
                    .to_string(),
                offset: reply["offset"].as_i64().unwrap_or(offset),
                declared_size: reply["declared_size"].as_i64().unwrap_or(0),
                complete: reply["complete"].as_bool().unwrap_or(false),
                raw_json: reply.to_string(),
            })
        })
    }

    /// `media.upload.complete`：完成上传会话（底层走 `media.upload.complete`）。
    ///
    /// 成功回包若不带 `media_id`，返回空串——Kotlin/Swift 侧必须据此拒绝发送，
    /// 不能拿 `upload_id` 冒充 `media_id`。
    pub fn media_upload_complete(
        &self,
        upload_id: String,
        digest: String,
    ) -> Result<FfiMediaUploadResult, WxlikeError> {
        catch_result(|| {
            if upload_id.trim().is_empty() {
                return Err(WxlikeError::invalid("upload_id 为空"));
            }
            let mut params = json!({ "upload_id": upload_id });
            if !digest.trim().is_empty() {
                params["digest"] = json!(digest.trim());
            }
            let reply = self
                .executor()
                .run("media.upload.complete", &params)
                .map_err(|err| classify(&err))?;
            let media_id = reply["media_id"]
                .as_str()
                .or_else(|| reply["object_id"].as_str())
                .or_else(|| reply["id"].as_str())
                .unwrap_or_default()
                .to_string();
            Ok(FfiMediaUploadResult {
                upload_id,
                media_id,
                raw_json: reply.to_string(),
            })
        })
    }

    /// 发起**语音**上传会话：强制 `purpose=voice`，并把时长/波形随 start 带给
    /// 服务端 media crate（`validate_voice_upload_meta` 复用既有 40 格/0..100 常量）。
    /// 其余分片/完成链路与 `media_upload_begin` 完全相同，不另造上传栈。
    pub fn media_upload_begin_voice(
        &self,
        name: String,
        size: i64,
        mime: String,
        digest: String,
        duration_ms: i64,
        waveform: Vec<i64>,
    ) -> Result<FfiMediaUploadSession, WxlikeError> {
        catch_result(|| {
            if size <= 0 {
                return Err(WxlikeError::invalid("size 必须为正整数（声明字节数）"));
            }
            if name.trim().is_empty() || mime.trim().is_empty() {
                return Err(WxlikeError::invalid("name / mime 均不能为空"));
            }
            if !(1..=60_000).contains(&duration_ms) {
                return Err(WxlikeError::invalid("duration_ms 必须在 1..=60000"));
            }
            if waveform.len() != WAVEFORM_SAMPLES || waveform.iter().any(|n| !(0..=100).contains(n))
            {
                return Err(WxlikeError::invalid("waveform 必须恰好 40 个 0..=100 整数"));
            }
            let mut params = json!({
                "purpose": "voice",
                "name": name,
                "size": size,
                "mime": mime,
                "duration_ms": duration_ms,
                "waveform": waveform,
            });
            if !digest.trim().is_empty() {
                params["digest"] = json!(digest.trim());
            }
            let reply = self
                .executor()
                .run("media.upload.start", &params)
                .map_err(|err| classify(&err))?;
            let upload_id = reply["upload_id"]
                .as_str()
                .or_else(|| reply["id"].as_str())
                .unwrap_or_default()
                .to_string();
            if upload_id.is_empty() {
                return Err(WxlikeError::unexpected(format!(
                    "media.upload.start(voice) 成功但未返回 upload_id：{reply}"
                )));
            }
            let part_size = reply["chunk_size"]
                .as_i64()
                .or_else(|| reply["part_size"].as_i64())
                .or_else(|| reply["part_size_bytes"].as_i64())
                .unwrap_or(0);
            Ok(FfiMediaUploadSession {
                upload_id,
                purpose: "voice".to_string(),
                name,
                size,
                mime,
                part_size,
                raw_json: reply.to_string(),
            })
        })
    }

    /// 完成**语音**上传：把时长/波形随 complete 一并带给服务端复核；成功回包的
    /// `media_id` 交给 `send_voice`。空 `media_id` 时调用方必须拒绝发送。
    pub fn media_upload_complete_voice(
        &self,
        upload_id: String,
        digest: String,
        duration_ms: i64,
        waveform: Vec<i64>,
    ) -> Result<FfiMediaUploadResult, WxlikeError> {
        catch_result(|| {
            if upload_id.trim().is_empty() {
                return Err(WxlikeError::invalid("upload_id 为空"));
            }
            if !(1..=60_000).contains(&duration_ms) {
                return Err(WxlikeError::invalid("duration_ms 必须在 1..=60000"));
            }
            if waveform.len() != WAVEFORM_SAMPLES || waveform.iter().any(|n| !(0..=100).contains(n))
            {
                return Err(WxlikeError::invalid("waveform 必须恰好 40 个 0..=100 整数"));
            }
            let mut params = json!({
                "upload_id": upload_id,
                "duration_ms": duration_ms,
                "waveform": waveform,
            });
            if !digest.trim().is_empty() {
                params["digest"] = json!(digest.trim());
            }
            let reply = self
                .executor()
                .run("media.upload.complete", &params)
                .map_err(|err| classify(&err))?;
            let media_id = reply["media_id"]
                .as_str()
                .or_else(|| reply["object_id"].as_str())
                .or_else(|| reply["id"].as_str())
                .unwrap_or_default()
                .to_string();
            Ok(FfiMediaUploadResult {
                upload_id,
                media_id,
                raw_json: reply.to_string(),
            })
        })
    }

    /// `media.upload.status`：真查 `GET /api/v1/uploads/{upload_id}`，用于跨次续传。
    ///
    /// 服务端 `UploadSession`（`crates/features/media/src/uploads.rs`）字段：
    /// `upload_id/declared_size/offset/chunk_size/status/object_id`。`complete` 由
    /// `status=="completed"` 或已带 `object_id` 判定；**不伪造进度**——查询失败（404/网络）
    /// 经 `classify` 上抛，由 移动端网壳决定回退重新 begin 还是显式失败。
    pub fn media_upload_status(
        &self,
        upload_id: String,
    ) -> Result<FfiMediaUploadStatus, WxlikeError> {
        catch_result(|| {
            let id = upload_id.trim();
            if id.is_empty() {
                return Err(WxlikeError::invalid("upload_id 为空"));
            }
            if !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err(WxlikeError::invalid(
                    "upload_id 非法（只允许字母数字、`_`、`-`）",
                ));
            }
            let reply = self
                .http()
                .expect_json("GET", &format!("/api/v1/uploads/{id}"), None)
                .map_err(|err| classify(&err))?;
            let status = reply["status"].as_str().unwrap_or_default().to_string();
            let object_id = reply["object_id"].as_str().unwrap_or_default().to_string();
            let complete = status.eq_ignore_ascii_case("completed") || !object_id.is_empty();
            Ok(FfiMediaUploadStatus {
                upload_id: reply["upload_id"].as_str().unwrap_or(id).to_string(),
                offset: reply["offset"].as_i64().unwrap_or(0),
                declared_size: reply["declared_size"].as_i64().unwrap_or(0),
                chunk_size: reply["chunk_size"].as_i64().unwrap_or(0),
                status,
                complete,
                object_id,
                raw_json: reply.to_string(),
            })
        })
    }

    // ---------------------------------------------------------------- 图片消息

    /// `messaging.send`（`kind:"image"`）：把一条带 `media_id` 的图片消息并入
    /// **文本同一条 outbox 持久化队列**（同库表 `outbox`、同状态机，不另建第二套）。
    ///
    /// 入队即持久化 `kind="image"` / `media_id` / `conv_id` / `idempotency_key`
    /// （调用方幂等键同时作为 outbox `task_id`）。随后 `send_now` 立即尝试一次：
    /// - 成功 → `mark_sent` 落终态并写本地消息缓存（`message_of` 带 media_id）；
    /// - 可重试网络错 → `record_failure` 指数退避，pump 线程与重启后 `due` 恢复补发；
    /// - 永久错（4xx 权限/格式，`classify` 判 non-retryable）→ `mark_failed` 终态，
    ///   经 `outbox_status`/`live_info` 通知 UI，不无限重试。
    ///
    /// 重试期间 `task_id`（= 线上 `Idempotency-Key`）始终复用同一个，服务端去重。
    ///
    /// 入队 payload 显式带 `kind:"image"` + `media_id`；`try_send` 统一走
    /// `msg.send` 执行器（`crates/client` 已修复 body 白名单，逐字段透传
    /// `kind/media_id`，缺 media_id 会在执行器本地被 `MEDIA_ID_REQUIRED` 拒绝）。
    /// 服务端图片 ingress 未就绪时如实收到 4xx 并进入失败/终态，**不伪造 msg_id、
    /// 不假装发送成功**。
    pub fn send_image(
        &self,
        conv: String,
        media_id: String,
        text: String,
        idempotency_key: String,
    ) -> Result<SendOutcome, WxlikeError> {
        catch_result(|| {
            if conv.trim().is_empty() {
                return Err(WxlikeError::invalid("conv 为空"));
            }
            if media_id.trim().is_empty() {
                return Err(WxlikeError::invalid(
                    "media_id 为空：媒体未上传成功，不能发送图片消息",
                ));
            }
            if idempotency_key.trim().is_empty() {
                return Err(WxlikeError::invalid("idempotency_key 为空"));
            }
            let params = json!({
                "conv": conv,
                "text": text,
                "kind": "image",
                "media_id": media_id,
                "idempotency_key": idempotency_key,
            });
            self.policy
                .authorize("msg.send", &params)
                .map_err(|deny| classify(&deny.to_string()))?;
            let _session = self.begin_send();
            let flight = self.send_flight(&idempotency_key);
            let _flight = flight.lock().unwrap_or_else(PoisonError::into_inner);
            // 调用方幂等键作为 outbox task_id：入队即持久化，重试（含重启恢复）复用同一 id。
            // ON CONFLICT DO NOTHING：同一幂等键重复入队不会产生第二条队列行。
            self.outbox
                .enqueue_with_id(&idempotency_key, &conv, "image", &params, Self::now_ms())
                .map_err(|e| WxlikeError::unexpected(format!("enqueue image: {e}")))?;
            let task = OutboxTask {
                task_id: idempotency_key.clone(),
                conv_id: conv,
                kind: "image".to_string(),
                payload: params,
                attempts: 0,
                next_retry_at: Self::now_ms(),
                last_error: None,
            };
            Ok(self.send_now(&task))
        })
    }

    /// 发送一条语音消息（录音→`media_upload_begin_voice`/分片/complete 拿到
    /// `media_id` 之后调用）。
    ///
    /// 与 `send_image` 共用**同一条持久 outbox 与幂等状态机**：`idempotency_key`
    /// 同时是 outbox `task_id` 与线上 `Idempotency-Key`，重试（含 pump/重启）复用
    /// 同一键，服务端去重。入队 payload 带 `kind:"voice"` + `media_id` +
    /// `duration_ms` + `waveform`，`try_send` 统一走 `msg.send` 执行器，
    /// `build_send_body` 逐字段透传，服务端 history 落 `msg.voice` 帧并在
    /// history/sync 原样读回。
    ///
    /// 本地先按服务端同一口径校验（时长 1..=60000ms、波形恰好 40 格 0..=100），
    /// 非法直接 `Err`，**不入队、不发 HTTP**；服务端权威校验（非 owner、非
    /// audio/purpose=voice、非成员等）仍在 history handler，失败进入 outbox 终态，
    /// 不伪造 msg_id、不假装发送成功。
    pub fn send_voice(
        &self,
        conv: String,
        media_id: String,
        duration_ms: i64,
        waveform: Vec<i64>,
        idempotency_key: String,
    ) -> Result<SendOutcome, WxlikeError> {
        catch_result(|| {
            if conv.trim().is_empty() {
                return Err(WxlikeError::invalid("conv 为空"));
            }
            if media_id.trim().is_empty() {
                return Err(WxlikeError::invalid(
                    "media_id 为空：语音尚未上传成功，不能发送语音消息",
                ));
            }
            if idempotency_key.trim().is_empty() {
                return Err(WxlikeError::invalid("idempotency_key 为空"));
            }
            if !(1..=60_000).contains(&duration_ms) {
                return Err(WxlikeError::invalid(
                    "duration_ms 必须在 1..=60000（毫秒，最长 60 秒）",
                ));
            }
            if waveform.len() != WAVEFORM_SAMPLES || waveform.iter().any(|n| !(0..=100).contains(n))
            {
                return Err(WxlikeError::invalid(
                    "waveform 必须恰好 40 个 0..=100 的整数（真实振幅采样）",
                ));
            }
            let params = json!({
                "conv": conv,
                "kind": "voice",
                "media_id": media_id,
                "duration_ms": duration_ms,
                "waveform": waveform,
                "idempotency_key": idempotency_key,
            });
            self.policy
                .authorize("msg.send", &params)
                .map_err(|deny| classify(&deny.to_string()))?;
            let _session = self.begin_send();
            let flight = self.send_flight(&idempotency_key);
            let _flight = flight.lock().unwrap_or_else(PoisonError::into_inner);
            // 复用现有 outbox：不新造发送队列。
            self.outbox
                .enqueue_with_id(&idempotency_key, &conv, "voice", &params, Self::now_ms())
                .map_err(|e| WxlikeError::unexpected(format!("enqueue voice: {e}")))?;
            let task = OutboxTask {
                task_id: idempotency_key.clone(),
                conv_id: conv,
                kind: "voice".to_string(),
                payload: params,
                attempts: 0,
                next_retry_at: Self::now_ms(),
                last_error: None,
            };
            Ok(self.send_now(&task))
        })
    }

    /// `media.blob.get`：按 `media_id`（v1 对象 id，sha256 hex）取媒体字节。
    ///
    /// #683 起底层 `Http::download` 统一走 v1 管线：先 `POST /api/v1/objects/{id}/access`
    /// 取短期签名 URL，再 GET 签名地址下载。旧 `GET /api/media/{id}[?thumb=1]` 已删除；
    /// v1 无服务端缩略图，`thumb` 参数仅为兼容旧 FFI 签名保留（当前不生效，客户端可自行缩放）。
    pub fn media_blob_get(
        &self,
        media_id: String,
        thumb: bool,
    ) -> Result<FfiMediaBlob, WxlikeError> {
        catch_result(|| {
            if media_id.trim().is_empty() {
                return Err(WxlikeError::invalid("media_id 为空"));
            }
            let (bytes, mime) = self
                .http()
                .download(&media_id, thumb)
                .map_err(|err| classify(&err))?;
            let size = bytes.len() as i64;
            Ok(FfiMediaBlob {
                media_id,
                mime,
                size,
                bytes,
            })
        })
    }

    /// 分片上传的真实进度：复用 `media_upload_status` 的服务端确认偏移，
    /// 映射成 `FfiUploadProgress{uploaded,total,complete}`。不做本地字节估算，
    /// 进度条只反映服务端已确认的分片状态。
    pub fn media_upload_progress(
        &self,
        upload_id: String,
    ) -> Result<FfiUploadProgress, WxlikeError> {
        catch_result(|| {
            let st = self.media_upload_status(upload_id)?;
            Ok(FfiUploadProgress {
                uploaded: st.offset,
                total: st.declared_size,
                complete: st.complete,
            })
        })
    }
}
