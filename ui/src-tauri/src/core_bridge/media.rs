use super::*;

/// media_id 允许的最大 ASCII 长度（与服务端 validate::id 同口径）。
const MEDIA_ID_MAX_LEN: usize = 128;

pub(crate) fn act_media_upload_begin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = app;
    let params = &req.params;
    // 真实建会话：POST /api/v1/uploads（服务端 UploadStart：purpose/name/size/mime/digest）。
    // 前端 composer 上传不带 purpose，桥按通用文件桶补 "file"；非法枚举本地先拒，
    // 不把畸形值发给服务端换 400。
    let name = required_str(params, "name")?;
    let mime = params
        .get("mime")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("application/octet-stream");
    let size = params.get("size").and_then(Value::as_u64).unwrap_or(0);
    if size == 0 || size > 1024 * 1024 * 1024 {
        return Err(BridgeError::Validation(
            "文件大小超出预算（0 < size ≤ 1GiB）".into(),
        ));
    }
    let purpose_raw = params
        .get("purpose")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let purpose = if purpose_raw.is_empty() {
        "file"
    } else if matches!(
        purpose_raw,
        "attachment" | "avatar" | "sticker" | "voice" | "video" | "file" | "backup" | "derived"
    ) {
        purpose_raw
    } else {
        return Err(BridgeError::Validation(format!(
            "purpose 非法：{purpose_raw}（合法值 attachment/avatar/sticker/voice/video/file/backup/derived）"
        )));
    };
    let mut body = json!({
        "purpose": purpose,
        "name": name,
        "size": size,
        "mime": mime,
    });
    if let Some(digest) = params
        .get("digest")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        body["digest"] = json!(digest);
    }
    // 201 + UploadSession（upload_id/chunk_size/declared_size/status/expires_at/...）原样投影。
    let session = authed_json(
        state,
        "POST",
        "/api/v1/uploads",
        Some(&body),
        req.idempotency_key.as_deref(),
    )?;
    // 记下服务端会话 id，供分片阶段做**常量内存**增量摘要（native complete 强制校验原始
    // 文件 SHA-256；这里只存哈希器，绝不缓存分片字节，旧的 Vec<u8> 内存缓冲已删除）。
    if let Some(upload_id) = session.get("upload_id").and_then(Value::as_str) {
        core.upload_digests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(upload_id.to_string(), UploadDigestState::new());
    }
    Ok(session)
}

/// upload_id 是服务端生成的 `up...` 不透明 id；拼进路径前过字符集，杜绝路径注入
/// （与 `wxlike_client::Http::upload_chunk` 同一口径）。
pub(crate) fn validate_upload_id(upload_id: &str) -> Result<(), BridgeError> {
    if upload_id.is_empty()
        || upload_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Ok(())
    } else {
        Err(BridgeError::Validation(
            "upload_id 非法（只允许字母数字、`_`、`-`）".into(),
        ))
    }
}

/// 分片原始字节出口：`PUT /api/v1/uploads/{id}/chunks?offset=N`，
/// `Content-Type: application/octet-stream` + 可选 `x-chunk-sha256` 头。
/// 与 [`authed_json`] 共用会话闸门、传输失败分类与 [`status_error`] 状态码分流；
/// 非 2xx 一律报错，绝不返回假分片回执。
pub(crate) fn media_upload_chunk_http(
    state: &AppState,
    upload_id: &str,
    offset: u64,
    bytes: &[u8],
    chunk_sha256: Option<&str>,
    idem: Option<&str>,
) -> Result<Value, BridgeError> {
    require_session(state)?;
    let path = format!("/api/v1/uploads/{upload_id}/chunks?offset={offset}");
    let guard = state.http();
    let mut req = guard
        .req_write("PUT", &path)
        .header("Content-Type", "application/octet-stream");
    if let Some(digest) = chunk_sha256.filter(|d| !d.is_empty()) {
        req = req.header("x-chunk-sha256", digest);
    }
    if let Some(key) = idem {
        req = req.header("Idempotency-Key", key);
    }
    let mut resp = req
        .send(bytes)
        .map_err(|err| BridgeError::Offline(format!("PUT {path}: 传输失败：{err}")))?;
    let status = resp.status();
    let value = reply_json(&mut resp);
    if status.is_success() {
        Ok(value)
    } else {
        Err(status_error(status, value, &path))
    }
}

pub(crate) fn act_media_upload_part<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = app;
    let params = &req.params;
    use base64::Engine as _;
    let upload_id = required_str(params, "upload_id")?;
    validate_upload_id(&upload_id)?;
    // native 分片端点按**字节偏移**落盘：PUT /api/v1/uploads/{id}/chunks?offset=N。
    let offset = params
        .get("offset")
        .and_then(Value::as_u64)
        .ok_or_else(|| BridgeError::Validation("缺少分片字节偏移 offset".into()))?;
    // 桥内解码 base64 载荷；解码失败是 400 级稳定错误 MEDIA_PART_PAYLOAD_INVALID，
    // 绝不静默当成空分片继续。
    let data = match params.get("data_base64").and_then(Value::as_str) {
        Some(encoded) if !encoded.is_empty() => base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| {
                BridgeError::Validation(format!(
                    "MEDIA_PART_PAYLOAD_INVALID: 分片 data_base64 不是合法 base64：{e}"
                ))
            })?,
        _ => Vec::new(),
    };
    if let Some(length) = params.get("length").and_then(Value::as_u64) {
        if length > 0 && data.len() as u64 != length {
            return Err(BridgeError::Validation(format!(
                "分片解码长度 {} 与声明 length {length} 不符",
                data.len()
            )));
        }
    }
    // 增量摘要（常量内存，不是字节缓冲）：只对连续新偏移更新哈希器；重放
    // （offset < next_offset，幂等重试）不重复累计，避免同一批字节被哈希两次；
    // 乱序缺口不更新，交给服务端 409（offset 冲突/不齐）拒绝。
    {
        let mut digests = core
            .upload_digests
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let st = digests
            .entry(upload_id.clone())
            .or_insert_with(UploadDigestState::new);
        if offset == st.next_offset {
            st.hasher.update(&data);
            st.next_offset = offset + data.len() as u64;
        }
    }
    // 权威分片摘要：桥按解码后的原始字节计算，作为 x-chunk-sha256 头，与服务端校验一致。
    let chunk_sha = hex::encode(Sha256::digest(&data));
    let progress = media_upload_chunk_http(
        state,
        &upload_id,
        offset,
        &data,
        Some(&chunk_sha),
        req.idempotency_key.as_deref(),
    )?;
    // 兼容旧回执形状：received=服务端已接受字节偏移，size=声明总大小；服务端字段原样保留。
    let mut reply = progress;
    if let Some(obj) = reply.as_object_mut() {
        let accepted = obj.get("offset").cloned().unwrap_or(Value::Null);
        obj.insert("received".into(), accepted);
        if obj.get("size").is_none() {
            if let Some(declared) = obj.get("declared_size").cloned() {
                obj.insert("size".into(), declared);
            }
        }
    }
    Ok(reply)
}

pub(crate) fn act_media_upload_complete<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = app;
    let params = &req.params;
    let upload_id = required_str(params, "upload_id")?;
    validate_upload_id(&upload_id)?;
    // native complete 强制校验**原始文件** SHA-256（服务端流式重算并比对）。前端只给
    // 分片复合摘要，故这里用分片流经时累计的增量哈希器产出真实摘要；没有累加器（如桥
    // 重启后重试）时不编造摘要，发空 body 让服务端按会话状态裁决——已完成则幂等返回，
    // 未完成则如实 400，绝不返回假 media_id。
    let digest = {
        let mut digests = core
            .upload_digests
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        digests
            .get_mut(&upload_id)
            .map(|st| hex::encode(st.hasher.clone().finalize()))
    };
    let body = match digest {
        Some(hex) => json!({ "digest": hex }),
        None => json!({}),
    };
    let mut reply = authed_json(
        state,
        "POST",
        &format!("/api/v1/uploads/{upload_id}/complete"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )?;
    // 成功后清掉增量哈希器；失败保留，便于客户端重试时重新提交同一摘要。
    core.upload_digests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&upload_id);
    // 投影：服务端 CompletedUpload 给 object_id/file_id/size/digest/mime/newly_stored；
    // 前端旧契约读 media_id，这里补一个同义别名（值就是 object_id，不是伪造）。
    if let Some(obj) = reply.as_object_mut() {
        if let Some(object_id) = obj.get("object_id").and_then(Value::as_str) {
            if obj.get("media_id").is_none() {
                obj.insert("media_id".into(), json!(object_id));
            }
        }
    }
    Ok(reply)
}

pub(crate) fn act_media_upload_cancel<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = app;
    // 真实取消：POST /api/v1/uploads/{id}/cancel（服务端把会话置 canceled 并删除暂存文件）。
    // 旧实现只删本地内存记账、回 local_only 假回执；现在服务端有可寻址会话，直接转发，
    // 404/403/409 等由 status_error 如实分类，绝不回含糊的 cancelled:true。
    let upload_id = required_str(&req.params, "upload_id")?;
    validate_upload_id(&upload_id)?;
    let reply = authed_json(
        state,
        "POST",
        &format!("/api/v1/uploads/{upload_id}/cancel"),
        Some(&json!({})),
        req.idempotency_key.as_deref(),
    )?;
    core.upload_digests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&upload_id);
    Ok(reply)
}

/// `media.blob.get`：按 media_id 读媒体字节并分片返回 base64。
///
/// 数据来源复用既有媒体读取路径 [`AppState::download_media`] 背后的
/// `Http::download`（`GET /api/media/{media_id}`，与上传/缩略图同一条读取面），
/// 不另起下载逻辑。单次返回上限 8MiB，客户端用 offset/length 翻页；
/// 服务端没有读取接口（404/无路由）时如实报错，绝不返回空 base64 冒充成功。
pub(crate) fn act_media_blob_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    use base64::Engine as _;
    let _ = (app, core);
    require_session(state)?;
    let media_id = required_str(&req.params, "media_id")?;
    // 与服务端 `validate::id` 同口径：ASCII 字母数字、长度受限，杜绝路径穿越。
    if media_id.len() > MEDIA_ID_MAX_LEN || !media_id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(BridgeError::Validation(
            "media_id 非法（只允许 ASCII 字母数字，长度 ≤128）".into(),
        ));
    }
    let offset = req
        .params
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let length = req
        .params
        .get("length")
        .and_then(Value::as_u64)
        .unwrap_or(MEDIA_BLOB_MAX as u64) as usize;

    // 类型化媒体读取面（GET /api/media/{id}）：传输失败 → OFFLINE；404 →
    // VALIDATION（media 不存在）；其余非 2xx 由 status_error 分流。
    let path = format!("/api/media/{media_id}");
    let guard = state.http();
    let mut resp = match guard.req("GET", &path).call() {
        Ok(resp) => resp,
        Err(err) => return Err(bridge_transport_error(&err, "GET", &path)),
    };
    let status = resp.status();
    if status == http::StatusCode::NOT_FOUND {
        return Err(BridgeError::Validation(format!("媒体不存在：{media_id}")));
    }
    if !status.is_success() {
        let value = reply_json(&mut resp);
        return Err(status_error(status, value, &path));
    }
    let mime = resp
        .headers()
        .get(http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();
    // ureq 3 的 Body 不直接实现 Read：与 `Http::download` 同一读法，
    // `into_reader()` 后再 read_to_end（全限定，避免依赖 trait 导入作用域）。
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_body().into_reader(), &mut bytes)
        .map_err(|e| BridgeError::Io(format!("读取媒体字节失败：{e}")))?;
    let size = bytes.len();
    if offset > size {
        return Err(BridgeError::Validation(
            "offset 超出媒体总大小（媒体不存在或已被删除）".into(),
        ));
    }
    let cap = length.min(MEDIA_BLOB_MAX);
    let end = (offset + cap).min(size);
    let chunk = &bytes[offset..end];
    let eof = end >= size;
    Ok(json!({
        "media_id": media_id,
        "mime": mime,
        "size": size,
        "base64": base64::engine::general_purpose::STANDARD.encode(chunk),
        "eof": eof,
    }))
}

/// media.blob.get 单次分片上限：8 MiB（契约 §media）。
pub(crate) const MEDIA_BLOB_MAX: usize = 8 * 1024 * 1024;
