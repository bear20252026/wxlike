//! Executor 的命令分派表（G00-02 自 execute.rs 纯移动：
//! 一条命令一个条目，id → handler；执行语义零改动）。

use serde_json::{json, Value};

use super::{Executor, Http};

mod send_body;

type Handler = fn(&Executor, &Http, &Value) -> Result<Value, String>;

pub(super) const HANDLERS: &[(&str, Handler)] = &[
    // ---- 读：会话 ----
    ("conv.list", |ex, http, _p| ex.conv_list(http)),
    ("conv.unread", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        http.conv_unread(conv)
    }),
    ("conv.history", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let before = p["before_seq"].as_i64().unwrap_or(0);
        let limit = p["limit"]
            .as_u64()
            .unwrap_or(wxlike_limits::DEFAULT_PAGE_LIMIT);
        http.expect_json(
            "GET",
            &format!("/api/history/{conv}?before_seq={before}&limit={limit}"),
            None,
        )
    }),
    ("conv.sync", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        http.conv_sync(conv, p["version"].as_u64().unwrap_or(0))
    }),
    // ---- 读：消息 ----
    ("msg.list", |_ex, http, p| {
        // history 是 before_seq 语义；这里按区间取：先翻到 to_seq 之前，
        // 再按 from_seq 过滤。命令语义是"给我这一段"，不该让调用方懂翻页。
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let from = p["from_seq"].as_u64().unwrap_or(1);
        let to = p["to_seq"].as_u64().unwrap_or(u64::MAX);
        let limit = (to.saturating_sub(from) + 1).min(200);
        let before = if to == u64::MAX { 0 } else { to + 1 };
        let page = http.expect_json(
            "GET",
            &format!("/api/history/{conv}?before_seq={before}&limit={limit}"),
            None,
        )?;
        let rows: Vec<Value> = page["messages"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|m| {
                let seq = m["seq"].as_u64().unwrap_or(0);
                seq >= from && seq <= to
            })
            .collect();
        Ok(json!({ "conv": conv, "count": rows.len(), "messages": rows }))
    }),
    ("msg.search", |_ex, http, p| {
        let q = str_param(p, "q")?;
        let limit = p["limit"]
            .as_u64()
            .unwrap_or(wxlike_limits::DEFAULT_SEARCH_LIMIT);
        http.expect_json(
            "GET",
            &format!("/api/search/messages?q={}&limit={limit}", urlencode(q)),
            None,
        )
    }),
    ("msg.get", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let msg_id = path_id(str_param(p, "msg_id")?, "msg_id")?;
        http.expect_json("GET", &format!("/api/conv/{conv}/msg/{msg_id}"), None)
    }),
    // ---- 读：成员与自查 ----
    ("group.members", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        // #331 第 3 条：游标已下推到服务端 SQL
        // （`crates/platform/src/groups.rs` 的 `group_members_page`），
        // 执行器只透传 `after_user` / `limit`，不再整份拉回来本地切。
        // 服务端语义与旧切片逐条一致（死游标 = 空页、`limit=0` = 空页、
        // 缺省 = 从游标之后全给），所以 catalog 的参数声明一个字不用改。
        let after_user = p
            .get("after_user")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut url = format!("/api/groups/{conv}/members");
        let mut sep = '?';
        if !after_user.is_empty() {
            url.push_str(&format!("{sep}after_user={}", urlencode(after_user)));
            sep = '&';
        }
        if let Some(limit) = p.get("limit").and_then(Value::as_u64) {
            url.push_str(&format!("{sep}limit={limit}"));
        }
        http.expect_json("GET", &url, None)
    }),
    ("group.info", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        http.expect_json("GET", &format!("/api/groups/{conv}"), None)
    }),
    // ---- 群管理（#318）----
    ("group.announcement.get", |_ex, http, p| {
        // 服务端成员校验（非成员 403、无公告 404）如实透传。
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        http.expect_json("GET", &format!("/api/groups/{conv}/announcement"), None)
    }),
    ("group.mute_all.get", |_ex, http, p| {
        // #318 遗留缺口收口：服务端成员校验（非成员 403）如实透传，
        // 返回 {all_muted}。
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        http.expect_json("GET", &format!("/api/groups/{conv}/mute-all"), None)
    }),
    ("group.announcement.set", |_ex, http, p| {
        // 写权限在服务端二次授权（assert_manager），这里只管分派；
        // media_id 不给就不发这个键（服务端默认空串，与显式给空等价
        // 与否由服务端 DTO 决定，命令面不替它猜）。
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let mut body = json!({ "text": str_param(p, "text")? });
        if let Some(m) = p.get("media_id").and_then(Value::as_str) {
            body["media_id"] = json!(m);
        }
        http.expect_empty(
            "PUT",
            &format!("/api/groups/{conv}/announcement"),
            Some(&body),
        )
        .map(|()| json!({ "announcement_set": conv }))
    }),
    ("group.mute_all.set", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let on = p["on"]
            .as_bool()
            .ok_or_else(|| "缺少参数 on（是否开启全员禁言）".to_string())?;
        http.expect_empty(
            "PUT",
            &format!("/api/groups/{conv}/mute-all"),
            Some(&json!({ "on": on })),
        )
        .map(|()| json!({ "all_muted": on }))
    }),
    ("community.threads", |_ex, http, p| {
        let community = path_id(str_param(p, "community")?, "community")?;
        let limit = p["limit"]
            .as_u64()
            .unwrap_or(wxlike_limits::DEFAULT_PAGE_LIMIT);
        http.expect_json(
            "GET",
            &format!("/api/community/{community}/threads?limit={limit}"),
            None,
        )
    }),
    ("channel.roles", |_ex, http, p| {
        // 路径里是频道 id：`Policy` 的会话白名单按 conv 参数管住它
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        http.expect_json("GET", &format!("/api/channel/{conv}/roles"), None)
    }),
    ("me.info", |_ex, http, _p| {
        http.expect_json("GET", "/api/me", None)
    }),
    ("me.sessions", |_ex, http, _p| {
        http.expect_json("GET", "/api/sessions", None)
    }),
    // ---- 读：好友与申请（#316）----
    // 三条读命令都不带任何参数：服务端按 `authed.user_id` 取数
    // （`crates/platform/src/friends.rs:299-318` 的 SQL 是 `WHERE user_id = ?1`），
    // 命令面没有"看谁的名单"这个入口，所以调用方拿不到别人的通讯录。
    ("friend.list", |_ex, http, _p| {
        http.expect_json("GET", "/api/friends", None)
    }),
    ("friend.requests.incoming", |_ex, http, _p| {
        http.expect_json("GET", "/api/friends/requests/incoming", None)
    }),
    ("friend.requests.outgoing", |_ex, http, _p| {
        http.expect_json("GET", "/api/friends/requests/outgoing", None)
    }),
    // ---- 读：视频 / 点播 ----
    ("video.select", |_ex, http, p| {
        let id = path_id(str_param(p, "video_id")?, "video_id")?;
        let kbps = p["kbps"]
            .as_u64()
            .ok_or_else(|| "缺少参数 kbps（客户端上一段的实测可用带宽，千比特/秒）".to_string())?;
        http.expect_json("GET", &format!("/api/video/{id}/select?kbps={kbps}"), None)
    }),
    ("video.stats", |_ex, http, p| {
        let id = path_id(str_param(p, "video_id")?, "video_id")?;
        http.expect_json("GET", &format!("/api/video/{id}/stats"), None)
    }),
    ("video.job.get", |_ex, http, p| {
        let id = path_id(str_param(p, "job_id")?, "job_id")?;
        http.expect_json("GET", &format!("/api/video/jobs/{id}"), None)
    }),
    // ---- 媒体对象读（#319）：服务端在 features/media（/api/v1），
    // 鉴权与 platform 共用会话令牌（media_mount 明文约束）。
    ("media.files.list", |_ex, http, p| {
        // 可见范围由服务端投影，命令面只透传四个查询维度，不传 conv。
        let mut query: Vec<(&str, String)> = Vec::new();
        if let Some(v) = p.get("category").and_then(Value::as_str) {
            query.push(("category", v.to_string()));
        }
        if let Some(v) = p.get("folder").and_then(Value::as_str) {
            query.push(("folder", v.to_string()));
        }
        if let Some(v) = p.get("sort").and_then(Value::as_str) {
            query.push(("sort", v.to_string()));
        }
        if let Some(v) = p.get("cursor").and_then(Value::as_str) {
            query.push(("cursor", v.to_string()));
        }
        if let Some(limit) = p.get("limit").and_then(Value::as_u64) {
            query.push(("limit", limit.to_string()));
        }
        let mut path = "/api/v1/files".to_string();
        for (i, (k, v)) in query.iter().enumerate() {
            path.push_str(if i == 0 { "?" } else { "&" });
            path.push_str(&format!("{k}={}", urlencode(v)));
        }
        http.expect_json("GET", &path, None)
    }),
    ("media.upload.get", |_ex, http, p| {
        let id = path_segment(str_param(p, "upload_id")?, "upload_id")?;
        http.expect_json("GET", &format!("/api/v1/uploads/{id}"), None)
    }),
    // ---- 写 ----
    ("msg.send", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let key = str_param(p, "idempotency_key")?;
        // body 构造抽成纯函数 `build_send_body`：字段逐字段断言在单测里做，
        // 这里只负责拼路径与幂等 POST。
        let body = build_send_body(p)?;
        // 服务端把 key 派生成 msg_id：重试落在同一条消息上
        http.post_idempotent(&format!("/api/conv/{conv}/send"), &body, key)
    }),
    ("conv.ack", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        match p["seq"].as_u64() {
            Some(seq) => http.mark_conv_read_upto(conv, seq),
            None => http.mark_conv_read(conv),
        }
    }),
    ("msg.forward", |_ex, http, p| {
        let from = str_param(p, "from_conv")?;
        // 目标会话进 URL 路径，必须过严格会话段校验；来源会话只进 JSON body。
        let to = path_conv(str_param(p, "to_conv")?, "to_conv")?;
        let msg_id = str_param(p, "msg_id")?;
        let key = str_param(p, "idempotency_key")?;
        // 路径里是**目标**会话；来源会话在 body，两边都由服务端鉴权
        http.post_idempotent(
            &format!("/api/conv/{to}/forward"),
            &json!({
                "from_conv": from, "to_conv": to,
                "msg_id": msg_id, "idempotency_key": key,
            }),
            key,
        )
    }),
    ("group.create", |_ex, http, p| {
        let name = str_param(p, "name")?;
        let key = str_param(p, "idempotency_key")?;
        let members = p.get("member_ids").cloned().unwrap_or_else(|| json!([]));
        // 幂等键**必填**：建群重试两次就是两个群，没有键就没有安全网
        http.post_idempotent(
            "/api/groups",
            &json!({ "name": name, "member_ids": members }),
            key,
        )
    }),
    ("group.add_member", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let ids = p
            .get("user_ids")
            .cloned()
            .ok_or_else(|| "缺少参数 user_ids".to_string())?;
        http.expect_json(
            "POST",
            &format!("/api/groups/{conv}/members"),
            Some(&json!({ "user_ids": ids })),
        )
    }),
    // ---- 写：好友申请（#316；移动端真实化：支持 handle/phone 目标）----
    ("friend.request.create", |_ex, http, p| {
        // 三种目标互斥且恰好一个：to_user_id（旧）/ to_handle（WxLike 号）/
        // to_phone（手机号）。服务端 `resolve_friend_target` 做最终校验与解析，
        // 这里只把非空键原样透传，不在客户端猜测格式。
        let mut body = serde_json::Map::new();
        let mut target_count = 0u32;
        // 三次显式字面读取（变量键循环无法被参数比对模型识别）；语义同互斥三选一。
        for (key, value) in [
            ("to_user_id", p.get("to_user_id").and_then(Value::as_str)),
            ("to_handle", p.get("to_handle").and_then(Value::as_str)),
            ("to_phone", p.get("to_phone").and_then(Value::as_str)),
        ] {
            if let Some(v) = value.filter(|v| !v.is_empty()) {
                body.insert(key.to_string(), json!(v));
                target_count += 1;
            }
        }
        if target_count != 1 {
            return Err(
                "friend.request.create 需要恰好一个 to_user_id/to_handle/to_phone".to_string(),
            );
        }
        // 附言不给就**不发这个键**：服务端 `RequestBody.message` 是
        // `Option<String>` + `#[serde(default)]`，缺席与空串在落库与系统消息
        // 文案上不是一个意思。
        if let Some(msg) = p.get("message").and_then(Value::as_str) {
            body.insert("message".to_string(), json!(msg));
        }
        let body = Value::Object(body);
        // 走 `expect_json` 而不是 `post_idempotent`：服务端 `create_request`
        // 不读 `Idempotency-Key` 头，键发了也没人消费。重试由唯一键去重，
        // 依据写在 catalog 的 `friend.request.create` 注释里。
        http.expect_json("POST", "/api/friends/requests", Some(&body))
    }),
    ("friend.request.accept", |_ex, http, p| {
        // 只有申请 id：我是谁由 token 决定，服务端 `req.to_uid != me` → Forbidden
        // （`crates/platform/src/friends.rs:200-202`），命令面递不出别人的身份。
        let id = path_id(str_param(p, "req_id")?, "req_id")?;
        http.expect_json("POST", &format!("/api/friends/requests/{id}/accept"), None)
    }),
    ("friend.request.decline", |_ex, http, p| {
        let id = path_id(str_param(p, "req_id")?, "req_id")?;
        http.expect_json("POST", &format!("/api/friends/requests/{id}/decline"), None)
    }),
    // ---- 写：好友备注与删除（#317）----
    ("friend.remark.set", |_ex, http, p| {
        // 只能给自己的好友改：服务端 `UPDATE … WHERE user_id = authed`，
        // 不是好友就 404。`user_id` 走 `path_id`——拼进路径前先验形状。
        let uid = path_id(str_param(p, "user_id")?, "user_id")?;
        let remark = str_param(p, "remark")?;
        http.expect_empty(
            "PUT",
            &format!("/api/friends/{uid}/remark"),
            Some(&json!({ "remark": remark })),
        )
        .map(|()| json!({ "remark_set": uid }))
    }),
    ("friend.remove", |_ex, http, p| {
        // 确认在策略层已过（catalog `Confirmation::Required`）：到这里的
        // `p` 里令牌已被剥掉，只剩真参数。删除是双向的、不可撤销，
        // 服务端删完还给对方推系统消息——重复删第二次是 404（不是好友）。
        let uid = path_id(str_param(p, "user_id")?, "user_id")?;
        http.expect_empty("DELETE", &format!("/api/friends/{uid}"), None)
            .map(|()| json!({ "removed": uid }))
    }),
    // ---- 黑名单与隐私（#317）----
    ("friend.block.list", |_ex, http, _p| {
        http.expect_json("GET", "/api/blocks", None)
    }),
    ("friend.block.add", |_ex, http, p| {
        // 确认在策略层已过（同 friend.remove）。服务端 `INSERT OR IGNORE`：
        // 重复拉黑仍是同一状态；拉黑自己/不存在的用户由服务端回错。
        let uid = path_id(str_param(p, "user_id")?, "user_id")?;
        http.expect_empty("PUT", &format!("/api/blocks/{uid}"), None)
            .map(|()| json!({ "blocked": uid }))
    }),
    ("friend.block.remove", |_ex, http, p| {
        let uid = path_id(str_param(p, "user_id")?, "user_id")?;
        http.expect_empty("DELETE", &format!("/api/blocks/{uid}"), None)
            .map(|()| json!({ "unblocked": uid }))
    }),
    ("friend.privacy.get", |_ex, http, _p| {
        http.expect_json("GET", "/api/settings/strangers", None)
    }),
    ("friend.privacy.set", |_ex, http, p| {
        // 键名与服务端 `StrangerSetting` 对齐（`allow`），不做改名翻译；
        // 回执里把 `get` 的口径（`allow_strangers`）带回来方便对照。
        let allow = p["allow"]
            .as_bool()
            .ok_or_else(|| "缺少参数 allow（是否允许陌生人发消息请求）".to_string())?;
        http.expect_empty(
            "PUT",
            "/api/settings/strangers",
            Some(&json!({ "allow": allow })),
        )
        .map(|()| json!({ "allow_strangers": allow }))
    }),
    ("video.job.create", |_ex, http, p| {
        // 读本地文件是 agent 侧唯一碰磁盘的地方：路径由调用方给，
        // 但能力等级是 Write——没开写权限时根本走不到这里。
        let path = str_param(p, "path")?;
        // 读根白名单 + 大小上限在 Http 层强制：canonicalize 后必须位于允许根内，
        // 符号链接逃逸 / `..` / 超限一律 fail-closed，不把文件整体无界读入内存。
        let bytes = http.read_allowed_local_file(path)?;
        let callback = p.get("callback_url").and_then(|v| v.as_str());
        http.post_video_job(&bytes, callback)
    }),
    ("video.job.retry", |_ex, http, p| {
        let id = path_id(str_param(p, "job_id")?, "job_id")?;
        http.expect_json("POST", &format!("/api/video/jobs/{id}/retry"), None)
    }),
    ("video.view.report", |_ex, http, p| {
        let id = path_id(str_param(p, "video_id")?, "video_id")?;
        let viewer = str_param(p, "viewer")?;
        let watched = p["watched_ms"]
            .as_u64()
            .ok_or_else(|| "缺少参数 watched_ms（本次**新增**时长，必须为正）".to_string())?;
        http.expect_json(
            "POST",
            &format!("/api/video/{id}/view"),
            Some(&json!({
                "viewer": viewer,
                "watched_ms": watched,
                "position_ms": p["position_ms"].as_u64().unwrap_or(0),
                "completed": p["completed"].as_bool().unwrap_or(false),
                "session_id": p.get("session_id").and_then(|v| v.as_str()).unwrap_or_default(),
            })),
        )
    }),
    // ---- 媒体对象写（#319）----
    ("media.upload.start", |_ex, http, p| {
        let size = p["size"]
            .as_u64()
            .ok_or_else(|| "缺少参数 size（声明大小，字节）".to_string())?;
        let mut body = json!({
            "purpose": str_param(p, "purpose")?,
            "name": str_param(p, "name")?,
            "size": size,
            "mime": str_param(p, "mime")?,
        });
        if let Some(d) = p.get("digest").and_then(Value::as_str) {
            body["digest"] = json!(d);
        }
        // 语音上传会话随附时长/波形（服务端 media crate 按 purpose=voice 校验）。
        if let Some(duration) = p.get("duration_ms").and_then(Value::as_u64) {
            body["duration_ms"] = json!(duration);
        }
        if let Some(waveform) = p.get("waveform").and_then(Value::as_array) {
            body["waveform"] = json!(waveform);
        }
        http.expect_json("POST", "/api/v1/uploads", Some(&body))
    }),
    // 分片上传（v1 可续传）：字节来源二选一——`data_base64`（JSON/CLI 传参）或
    // `file`（执行器读本地文件）。成功原样返回服务端 `UploadProgress`
    // `{upload_id,offset,declared_size,complete,...}`，不二次加工、不造字段。
    // 401/403/404/409/413 由 `Http::upload_chunk` 的 `status_error` 保留状态码后缀上抛。
    ("media.upload.part", |_ex, http, p| {
        let id = path_segment(str_param(p, "upload_id")?, "upload_id")?;
        let offset = p["offset"]
            .as_u64()
            .ok_or_else(|| "缺少参数 offset（本片在整文件中的字节偏移，非 part_no）".to_string())?;
        let sha = p.get("sha256").and_then(Value::as_str);

        let bytes = if let Some(b64) = p.get("data_base64").and_then(Value::as_str) {
            if b64.trim().is_empty() {
                return Err(
                    "MEDIA_PART_PAYLOAD_REQUIRED: data_base64 为空且未提供 file 参数".to_string(),
                );
            }
            base64_decode(b64).map_err(|e| format!("MEDIA_PART_PAYLOAD_INVALID: {e}"))?
        } else if let Some(path) = p.get("file").and_then(Value::as_str) {
            if path.trim().is_empty() {
                return Err(
                    "MEDIA_PART_PAYLOAD_REQUIRED: file 为空且未提供 data_base64 参数".to_string(),
                );
            }
            // 白名单 / 大小上限 / 符号链接与 `..` 逃逸都在
            // `Http::read_allowed_local_file` 内 fail-closed，错误文本自带
            // MEDIA_PART_FILE_NOT_FOUND / LOCAL_FILE_ROOT_DENIED 等标记。
            http.read_allowed_local_file(path)?
        } else {
            return Err(
                "MEDIA_PART_PAYLOAD_REQUIRED: media.upload.part 需要 data_base64 或 file 参数（分片原始字节）".to_string()
            );
        };
        if bytes.is_empty() {
            return Err("MEDIA_PART_PAYLOAD_INVALID: 分片字节为空（服务端拒绝空片）".to_string());
        }

        http.upload_chunk(id, offset, &bytes, sha)
    }),
    ("media.upload.complete", |_ex, http, p| {
        let id = path_segment(str_param(p, "upload_id")?, "upload_id")?;
        let mut body = json!({});
        if let Some(d) = p.get("digest").and_then(Value::as_str) {
            body["digest"] = json!(d);
        }
        // 语音完成时把时长/波形一并带到 complete（服务端按会话 purpose 复核）。
        if let Some(duration) = p.get("duration_ms").and_then(Value::as_u64) {
            body["duration_ms"] = json!(duration);
        }
        if let Some(waveform) = p.get("waveform").and_then(Value::as_array) {
            body["waveform"] = json!(waveform);
        }
        http.expect_json(
            "POST",
            &format!("/api/v1/uploads/{id}/complete"),
            Some(&body),
        )
    }),
    ("media.upload.cancel", |_ex, http, p| {
        let id = path_segment(str_param(p, "upload_id")?, "upload_id")?;
        http.expect_json(
            "POST",
            &format!("/api/v1/uploads/{id}/cancel"),
            Some(&json!({})),
        )
    }),
    ("media.object.access", |_ex, http, p| {
        let id = path_segment(str_param(p, "object_id")?, "object_id")?;
        http.expect_json(
            "POST",
            &format!("/api/v1/objects/{id}/access"),
            Some(&json!({})),
        )
    }),
    ("media.object.revoke", |_ex, http, p| {
        let id = path_segment(str_param(p, "object_id")?, "object_id")?;
        http.expect_json(
            "POST",
            &format!("/api/v1/objects/{id}/revoke"),
            Some(&json!({})),
        )
    }),
    // ---- 破坏性 ----
    ("group.kick", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let uid = path_id(str_param(p, "user_id")?, "user_id")?;
        http.expect_empty("DELETE", &format!("/api/groups/{conv}/members/{uid}"), None)
            .map(|()| json!({ "removed": uid }))
    }),
    ("msg.recall", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let msg_id = str_param(p, "msg_id")?;
        http.expect_json(
            "POST",
            &format!("/api/conv/{conv}/recall"),
            Some(&json!({ "msg_id": msg_id })),
        )
    }),
    ("msg.secret.send", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let peer = str_param(p, "peer")?;
        let sender_device = str_param(p, "sender_device")?;
        let pre_key = p
            .get("pre_key")
            .and_then(Value::as_bool)
            .ok_or_else(|| "缺少参数 pre_key".to_string())?;
        let body = str_param(p, "body")?;
        let key = str_param(p, "idempotency_key")?;
        http.post_idempotent(
            &format!("/api/conv/{conv}/secret/send"),
            &json!({
                "peer": peer, "sender_device": sender_device,
                "pre_key": pre_key, "body": body, "idempotency_key": key,
            }),
            key,
        )
    }),
    ("msg.typing", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        http.expect_json(
            "POST",
            &format!("/api/conv/{conv}/typing"),
            Some(&json!({})),
        )
    }),
    ("msg.receipt.read", |_ex, http, p| {
        let conv = path_conv(str_param(p, "conv")?, "conv")?;
        let msg_id = str_param(p, "msg_id")?;
        http.expect_json(
            "POST",
            &format!("/api/conv/{conv}/receipt/read"),
            Some(&json!({ "msg_id": msg_id })),
        )
    }),
    ("msg.forward.merge", |_ex, http, p| {
        let to = path_conv(str_param(p, "to_conv")?, "to_conv")?;
        let msg_ids = p
            .get("msg_ids")
            .cloned()
            .ok_or_else(|| "缺少参数 msg_ids".to_string())?;
        let key = str_param(p, "idempotency_key")?;
        http.post_idempotent(
            &format!("/api/conv/{to}/forward/merge"),
            &json!({ "to_conv": to, "msg_ids": msg_ids, "idempotency_key": key }),
            key,
        )
    }),
];

// ── 参数与编码辅助（handler 专用；测试经 execute.rs 再导出引用）──
pub(super) fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("缺少参数 {key}"))
}

/// 构造 `POST /api/conv/{conv}/send` 的请求体，字段**严格对齐**服务端
/// `server/src/history/model.rs::SendBody`（只读核对，不改服务器）：
///
/// | 客户端参数 | 线字段 | 说明 |
/// |---|---|---|
/// | `text` | `text` | `kind=text` 必填非空；`kind=image` 可选（服务端图片分支不持久化说明文字） |
/// | `kind` | `kind` | 服务端当前接受 `text`（默认）/ `image` / `voice`；其它值服务端 400，这里本地先拒 |
/// | `media_id` | `media_id` | `kind=image`/`voice` 必填，缺失本地直接 `MEDIA_ID_REQUIRED`，不静默降级成文本 |
/// | `duration_ms` | `duration_ms` | `kind=voice` 必填，1..=60000；与 `waveform` 一起透传服务端落库 |
/// | `waveform` | `waveform` | `kind=voice` 必填，恰好 40 个 0..=100 整数 |
/// | `quote_of` / `reply_to` | `quote_of` | 优先显式 `quote_of`，否则用命令面 `reply_to`（#331） |
/// | `idempotency_key` | `idempotency_key` | 必填；同时作为 `Idempotency-Key` 头，重试复用同一键 |
///
/// 语音（`kind=voice`）已在服务端 `history` 落库并经 history/sync 读回，故这里
/// 按真实 `SendBody` 序列化 `duration_ms`/`waveform`。视频/文件/位置/名片对应的
/// `kind` 服务端尚未实现，仍在本地以 `UNSUPPORTED_MESSAGE_KIND` 明确拒绝。
///
/// 纯函数、不碰网络：单测逐字段断言 body，避免"字段被白名单丢掉"再次发生。
pub(super) fn build_send_body(params: &Value) -> Result<Value, String> {
    // 按 text/image/voice/quote 分域构造，见 `handlers/send_body/`；
    // 这里保留 `pub(super)` 入口与既有单测调用面不变。
    send_body::build_send_body(params)
}

/// 路径段允许的最大字符数——与服务端 `validate::id`（`crates/platform/src/validate.rs:21`
/// 的 `MAX_ID_CHARS = 64`）同一口径，写成常量免得两边各数一遍。
const MAX_PATH_ID_CHARS: usize = 64;

/// 要拼进 **URL 路径段** 的 id：只接受非空字母数字，否则给可见错误。
///
/// 为什么在执行器侧就判（服务端 `validate::id` 也会判）：`req_id` 这类值直接进
/// `format!("/api/friends/requests/{id}/accept")`，带 `/`、`?`、`#` 的值会把这次
/// 调用**改写成另一条路由**——那时"这条命令打到哪个端点"就不再是 catalog 说了算，
/// 审计里的 `X-Wxlike-Command` 与实际请求的端点也会各说一套。
/// 与服务端同口径还让合法 id 少一次无谓往返（400 变成本地错误）。
/// 返回的是 `&str` 而不是 panic：错误必须是调用方能看见的文本。
pub(super) fn path_id<'a>(raw: &'a str, key: &str) -> Result<&'a str, String> {
    if raw.is_empty()
        || raw.chars().count() > MAX_PATH_ID_CHARS
        || !raw.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(format!(
            "参数 {key} 不是合法 id：只许字母数字，长度 1~{MAX_PATH_ID_CHARS}"
        ));
    }
    Ok(raw)
}

/// 路径段校验（媒体域专用）：media 的 id 形状与 relations 不同——
/// 上传会话是 `up_<hex>`（带下划线，`ids::opaque_id`），对象 id 是
/// 64 位 hex digest。用 `path_id` 会把每个真实 upload_id 都拒掉；
/// 放宽到 `[A-Za-z0-9_-]` 的同时仍挡住 `/ ? # %` 与空白——路径穿越
/// 和查询串注入才是这个校验真正要防的东西，两边一样严。
pub(super) fn path_segment<'a>(raw: &'a str, key: &str) -> Result<&'a str, String> {
    if raw.is_empty()
        || raw.chars().count() > 128
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "参数 {key} 不是合法 id：只许字母、数字、下划线与连字符，长度 1~128；拒绝 `/`、`\\`、`.`、`%`、空白"
        ));
    }
    Ok(raw)
}

/// 会话路径段：群/频道 id 形如 `g-1`、`ch-1`，直聊 id 形如 `d-alice~bob`（含 `~`）。
/// 允许 `[A-Za-z0-9_-~]`，**拒绝** `/`、`\`、`.`、`%`、空白与控制字符——
/// `g-1/../../blocks/victim`、`g-1%2f..%2f` 这类穿越形状在拼进 URL 前就被挡下，
/// 不依赖 `Policy::glob_match` 对 `*` 的匹配语义（那是 cmd 侧 G 线的根因修复）。
pub(super) fn path_conv<'a>(raw: &'a str, key: &str) -> Result<&'a str, String> {
    if raw.is_empty()
        || raw.chars().count() > 128
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '~')
    {
        return Err(format!(
            "参数 {key} 不是合法会话 id：只许字母、数字、`_`、`-`、`~`，长度 1~128；拒绝 `/`、`\\`、`.`、`%`、空白"
        ));
    }
    Ok(raw)
}

/// 最小标准 base64 解码（`media.upload.part` 的 `data_base64` 入参专用；
/// client crate 不引 base64 依赖，也不改 Cargo.toml）。忽略空白，遇 `=` 结束，
/// 非法字符返回可见错误（由 handler 包成 `MEDIA_PART_PAYLOAD_INVALID`）。
pub(super) fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let clean: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() {
        return Err("base64 为空".to_string());
    }
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for c in clean.chars() {
        if c == '=' {
            break;
        }
        // 非 ASCII 字符（如 U+0141 `Ł` 低字节恰为 `A`）绝不能 `c as u8` 截断后
        // 误判成合法字母：先显式拒绝，fail-closed，不做截断。
        if !c.is_ascii() {
            return Err(format!("非法 base64 字符 {c:?}（非 ASCII，拒绝截断）"));
        }
        let v = ALPHABET
            .iter()
            .position(|&a| a == c as u8)
            .ok_or_else(|| format!("非法 base64 字符 {c:?}"))? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= if bits == 0 { 0 } else { (1u32 << bits) - 1 };
        }
    }
    Ok(out)
}

/// RFC 3986 percent-encoding（query 值用）：unreserved 字符
/// `A-Z a-z 0-9 - . _ ~` 原样保留，其余字符（含空格、`/`、`:`、`=`、`+`、
/// `?`、`#`、`%` 等）一律按 UTF-8 字节编码成 `%XX`；非 ASCII 先转 UTF-8 字节。
pub(super) fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod voice_send_body_tests {
    use super::build_send_body;
    use serde_json::json;

    fn waveform(n: usize, value: u64) -> Vec<serde_json::Value> {
        (0..n).map(|_| json!(value)).collect()
    }

    #[test]
    fn voice_body_carries_duration_and_waveform() {
        let body = build_send_body(&json!({
            "idempotency_key": "idem-v-1",
            "kind": "voice",
            "media_id": "med-abc",
            "duration_ms": 3200,
            "waveform": waveform(40, 50),
        }))
        .expect("合法 voice body");
        assert_eq!(body["kind"], "voice");
        assert_eq!(body["media_id"], "med-abc");
        assert_eq!(body["duration_ms"], 3200);
        assert_eq!(body["waveform"].as_array().unwrap().len(), 40);
        assert_eq!(body["idempotency_key"], "idem-v-1");
    }

    #[test]
    fn voice_without_media_id_rejected_before_network() {
        let err = build_send_body(&json!({
            "idempotency_key": "idem-v-2",
            "kind": "voice",
            "duration_ms": 1000,
            "waveform": waveform(40, 1),
        }))
        .unwrap_err();
        assert!(err.contains("MEDIA_ID_REQUIRED"), "{err}");
    }

    #[test]
    fn voice_duration_out_of_range_rejected() {
        for bad in [0u64, 60_001] {
            let err = build_send_body(&json!({
                "idempotency_key": "idem-v-d",
                "kind": "voice",
                "media_id": "m",
                "duration_ms": bad,
                "waveform": waveform(40, 1),
            }))
            .unwrap_err();
            assert!(
                err.contains("VOICE_DURATION_OUT_OF_RANGE"),
                "bad={bad}: {err}"
            );
        }
    }

    #[test]
    fn voice_waveform_length_and_range_rejected() {
        let too_few = build_send_body(&json!({
            "idempotency_key": "idem-v-w1",
            "kind": "voice",
            "media_id": "m",
            "duration_ms": 1000,
            "waveform": waveform(39, 1),
        }))
        .unwrap_err();
        assert!(too_few.contains("VOICE_WAVEFORM_LENGTH"), "{too_few}");

        let out_of_range = build_send_body(&json!({
            "idempotency_key": "idem-v-w2",
            "kind": "voice",
            "media_id": "m",
            "duration_ms": 1000,
            "waveform": waveform(40, 101),
        }))
        .unwrap_err();
        assert!(
            out_of_range.contains("VOICE_WAVEFORM_VALUE"),
            "{out_of_range}"
        );
    }

    #[test]
    fn unknown_kind_still_rejected() {
        let err = build_send_body(&json!({
            "idempotency_key": "idem-v-x",
            "kind": "video",
            "media_id": "m",
        }))
        .unwrap_err();
        assert!(err.contains("UNSUPPORTED_MESSAGE_KIND"), "{err}");
    }
}

// ── #655 子线 F：路径穿越 / base64 截断 / urlencode 编码的本地负向测试 ──
#[cfg(test)]
mod security_path_tests {
    use super::*;

    #[test]
    fn path_conv_accepts_real_shapes_and_rejects_traversal() {
        assert!(path_conv("g-1", "conv").is_ok());
        assert!(path_conv("d-alice~bob", "conv").is_ok());
        assert!(path_conv("ch-1", "conv").is_ok());
        for bad in [
            "g-1/../../blocks/victim",
            "g-1\\..\\x",
            "..",
            ".",
            "%2e%2e",
            "a/b",
            "a%2fb",
            "a b",
            "",
        ] {
            assert!(path_conv(bad, "conv").is_err(), "{bad} 必须被拒");
        }
    }

    #[test]
    fn path_id_and_segment_reject_encoded_traversal() {
        assert!(path_id("a1b2c3", "id").is_ok());
        assert!(path_segment("up_ab12cd", "upload_id").is_ok());
        for bad in ["a/b", "..%2f", "%2e%2e", "a b", "a?x", ""] {
            assert!(path_id(bad, "id").is_err(), "path_id 应拒 {bad}");
            assert!(path_segment(bad, "seg").is_err(), "path_segment 应拒 {bad}");
        }
    }

    #[test]
    fn base64_decode_rejects_non_ascii_without_truncation() {
        // U+0141 `Ł` 低字节恰为 0x41（'A'）：旧实现 `c as u8` 会截断误判成合法字母。
        assert!(base64_decode("Ł").is_err());
        assert!(base64_decode("Ā").is_err());
        // 合法 base64 仍可解码。
        assert_eq!(base64_decode("SGVsbG8=").expect("valid b64"), b"Hello");
    }

    #[test]
    fn urlencode_follows_rfc3986() {
        assert_eq!(urlencode("a b&c#d+e?f%g"), "a%20b%26c%23d%2Be%3Ff%25g");
        assert_eq!(urlencode("a/b:c=d~e"), "a%2Fb%3Ac%3Dd~e");
        // 非 ASCII 先按 UTF-8 字节编码（é = 0xC3 0xA9）。
        assert_eq!(urlencode("é"), "%C3%A9");
        // unreserved 字符不编码。
        assert_eq!(urlencode("A-Z_a-z0-9.~-"), "A-Z_a-z0-9.~-");
    }
}
