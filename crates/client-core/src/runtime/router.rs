//! 命令 → HTTP 的路由表：**客户端唯一一份**。
//!
//! 以前这份映射在三个地方各有一份：`crates/client/src/execute.rs`（桌面/CLI/MCP）、
//! `crates/ffi/src/client.rs`（手机，自己拼 URL）、`ui/src-tauri/src/commands.rs`
//! （桌面 Tauri）。三份里任意一份改了、另两份没改，表现就是"桌面能发、手机 404"。
//!
//! 这里把它变成数据：一条 action 一行。加命令 = catalog 加一条 + 这里加一行，
//! `every_catalog_action_is_routed` 会盯着两边不漂移。
//!
//! 少数命令**故意不在这张表里**（[`COMPOSITE`]）：它们要么由多个端点拼出来
//! （会话列表 = 群 + 好友 + 未读），要么需要文件上传通道（视频任务）。
//! 把它们硬塞进"一个 action 一个 URL"反而会掩盖真实语义。

use serde_json::{json, Map, Value};
use wxlike_types::{ActionId, Deadline, DomainError, IdempotencyKey};

use crate::ports::{HttpMethod, Transport, TransportRequest};

/// 一条路由。
#[derive(Clone, Copy, Debug)]
pub struct Route {
    /// 命令 id。
    pub id: &'static str,
    /// HTTP 方法。
    pub method: HttpMethod,
    /// 路径模板，`{name}` 会被同名参数替换。
    pub path: &'static str,
    /// 写命令的请求体字段（从参数里挑，其余丢掉）。
    pub body: &'static [&'static str],
}

/// 需要多个端点或上传通道的命令，以及原因。
pub const COMPOSITE: &[(&str, &str)] = &[
    ("conv.list", "会话列表 = 群列表 + 好友列表 + 逐会话未读"),
    ("msg.list", "区间查询由 history 翻页 + 本地过滤拼出"),
    ("conv.ack", "带 seq 走 mark_upto、不带走 mark_all，两条路径"),
    ("video.job.create", "需要二进制上传通道，不走 JSON 路由"),
    (
        "media.upload.part",
        "二进制分片上传：data_base64 解码后走 Transport::upload_chunk（PUT 原始字节 + x-chunk-sha256），不走 JSON 路由",
    ),
];

/// 路由表。顺序与 catalog 一致，便于人工比对。
pub const ROUTES: &[Route] = &[
    Route {
        id: "conv.unread",
        method: HttpMethod::Get,
        path: "/api/conv/{conv}/unread",
        body: &[],
    },
    Route {
        id: "conv.history",
        method: HttpMethod::Get,
        path: "/api/history/{conv}?before_seq={before_seq}&limit={limit}",
        body: &[],
    },
    Route {
        id: "conv.sync",
        method: HttpMethod::Get,
        path: "/api/conv/{conv}/sync?version={version}",
        body: &[],
    },
    Route {
        id: "msg.search",
        method: HttpMethod::Get,
        path: "/api/search/messages?q={q}&limit={limit}",
        body: &[],
    },
    Route {
        id: "msg.get",
        method: HttpMethod::Get,
        path: "/api/conv/{conv}/msg/{msg_id}",
        body: &[],
    },
    Route {
        id: "group.members",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}/members",
        body: &[],
    },
    Route {
        id: "group.info",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}",
        body: &[],
    },
    // #318 群管理：公告读 + 公告写 + 全员禁言开关。写权限由服务端
    // 二次授权（assert_manager）；全员禁言状态查询的读取端点已在本
    // 批补齐（platform `GET /api/groups/{id}/mute-all`，仅成员）。
    Route {
        id: "group.announcement.get",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}/announcement",
        body: &[],
    },
    Route {
        id: "group.mute_all.get",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}/mute-all",
        body: &[],
    },
    Route {
        id: "group.announcement.set",
        method: HttpMethod::Put,
        path: "/api/groups/{conv}/announcement",
        body: &["text", "media_id"],
    },
    Route {
        id: "group.mute_all.set",
        method: HttpMethod::Put,
        path: "/api/groups/{conv}/mute-all",
        body: &["on"],
    },
    Route {
        id: "community.threads",
        method: HttpMethod::Get,
        path: "/api/community/{community}/threads?limit={limit}",
        body: &[],
    },
    Route {
        id: "channel.roles",
        method: HttpMethod::Get,
        path: "/api/channel/{conv}/roles",
        body: &[],
    },
    Route {
        id: "me.info",
        method: HttpMethod::Get,
        path: "/api/me",
        body: &[],
    },
    Route {
        id: "me.sessions",
        method: HttpMethod::Get,
        path: "/api/sessions",
        body: &[],
    },
    // #316 好友与申请。三条读命令不带参数：服务端按 `authed.user_id` 取数，
    // 命令面没有"看谁的名单"这个入口。写命令只有 `to_user_id`（+ 可选附言），
    // 我是谁由 token 决定。
    Route {
        id: "friend.list",
        method: HttpMethod::Get,
        path: "/api/friends",
        body: &[],
    },
    Route {
        id: "friend.requests.incoming",
        method: HttpMethod::Get,
        path: "/api/friends/requests/incoming",
        body: &[],
    },
    Route {
        id: "friend.requests.outgoing",
        method: HttpMethod::Get,
        path: "/api/friends/requests/outgoing",
        body: &[],
    },
    Route {
        id: "friend.request.create",
        method: HttpMethod::Post,
        path: "/api/friends/requests",
        // `message` 缺席与空串在服务端落库/系统消息文案上不是一回事，
        // 所以只在参数里真有这个键时才进 body（`body_of` 按存在性挑字段）。
        body: &["to_user_id", "message"],
    },
    Route {
        id: "friend.request.accept",
        method: HttpMethod::Post,
        path: "/api/friends/requests/{req_id}/accept",
        body: &[],
    },
    Route {
        id: "friend.request.decline",
        method: HttpMethod::Post,
        path: "/api/friends/requests/{req_id}/decline",
        body: &[],
    },
    // #317 relations 第二批：备注/删除/黑名单/隐私。删除与拉黑的确认在
    // 策略层（catalog `Confirmation::Required`），路由表只管分派；
    // `privacy.set` 的参数名与服务端请求体同名（`allow`），不需改名。
    Route {
        id: "friend.remark.set",
        method: HttpMethod::Put,
        path: "/api/friends/{user_id}/remark",
        body: &["remark"],
    },
    Route {
        id: "friend.remove",
        method: HttpMethod::Delete,
        path: "/api/friends/{user_id}",
        body: &[],
    },
    Route {
        id: "friend.block.list",
        method: HttpMethod::Get,
        path: "/api/blocks",
        body: &[],
    },
    Route {
        id: "friend.block.add",
        method: HttpMethod::Put,
        path: "/api/blocks/{user_id}",
        body: &[],
    },
    Route {
        id: "friend.block.remove",
        method: HttpMethod::Delete,
        path: "/api/blocks/{user_id}",
        body: &[],
    },
    Route {
        id: "friend.privacy.get",
        method: HttpMethod::Get,
        path: "/api/settings/strangers",
        body: &[],
    },
    Route {
        id: "friend.privacy.set",
        method: HttpMethod::Put,
        path: "/api/settings/strangers",
        body: &["allow"],
    },
    Route {
        id: "video.select",
        method: HttpMethod::Get,
        path: "/api/video/{video_id}/select?kbps={kbps}",
        body: &[],
    },
    Route {
        id: "video.stats",
        method: HttpMethod::Get,
        path: "/api/video/{video_id}/stats",
        body: &[],
    },
    Route {
        id: "video.job.get",
        method: HttpMethod::Get,
        path: "/api/video/jobs/{job_id}",
        body: &[],
    },
    // #319 媒体对象（features/media 的 /api/v1 面）：查询维度走 query
    // 串（category/folder/sort/cursor/limit），不在路径模板里展开。
    Route {
        id: "media.files.list",
        method: HttpMethod::Get,
        path: "/api/v1/files",
        body: &[],
    },
    Route {
        id: "media.upload.get",
        method: HttpMethod::Get,
        path: "/api/v1/uploads/{upload_id}",
        body: &[],
    },
    Route {
        id: "msg.send",
        method: HttpMethod::Post,
        path: "/api/conv/{conv}/send",
        // 命令面叫 reply_to，HTTP 面叫 quote_of（服务端 SendBody）。
        // kind/media_id 透传图片消息（kind:"image" + media_id）；缺 media_id
        // 的图片在 route() 里被前置拒绝（MEDIA_ID_REQUIRED），不会静默退化成文本。
        body: &["text", "quote_of", "idempotency_key", "kind", "media_id"],
    },
    Route {
        id: "msg.forward",
        method: HttpMethod::Post,
        path: "/api/conv/{to_conv}/forward",
        body: &["from_conv", "to_conv", "msg_id", "idempotency_key"],
    },
    Route {
        id: "group.create",
        method: HttpMethod::Post,
        path: "/api/groups",
        body: &["name", "member_ids"],
    },
    Route {
        id: "group.add_member",
        method: HttpMethod::Post,
        path: "/api/groups/{conv}/members",
        body: &["user_ids"],
    },
    Route {
        id: "video.job.retry",
        method: HttpMethod::Post,
        path: "/api/video/jobs/{job_id}/retry",
        body: &[],
    },
    Route {
        id: "video.view.report",
        method: HttpMethod::Post,
        path: "/api/video/{video_id}/view",
        body: &[
            "viewer",
            "watched_ms",
            "position_ms",
            "completed",
            "session_id",
        ],
    },
    // #319 媒体对象写：上传会话与对象授权。complete 的 digest 是可选
    // 核对字段；access/revoke 无请求体（路径即目标）。
    Route {
        id: "media.upload.start",
        method: HttpMethod::Post,
        path: "/api/v1/uploads",
        body: &["purpose", "name", "size", "mime", "digest"],
    },
    Route {
        id: "media.upload.complete",
        method: HttpMethod::Post,
        path: "/api/v1/uploads/{upload_id}/complete",
        body: &["digest"],
    },
    Route {
        id: "media.upload.cancel",
        method: HttpMethod::Post,
        path: "/api/v1/uploads/{upload_id}/cancel",
        body: &[],
    },
    Route {
        id: "media.object.access",
        method: HttpMethod::Post,
        path: "/api/v1/objects/{object_id}/access",
        body: &[],
    },
    Route {
        id: "media.object.revoke",
        method: HttpMethod::Post,
        path: "/api/v1/objects/{object_id}/revoke",
        body: &[],
    },
    Route {
        id: "msg.recall",
        method: HttpMethod::Post,
        path: "/api/conv/{conv}/recall",
        body: &["msg_id"],
    },
    Route {
        id: "group.kick",
        method: HttpMethod::Delete,
        path: "/api/groups/{conv}/members/{user_id}",
        body: &[],
    },
];

/// 分页命令的默认页大小。
///
/// 取自 [`wxlike_limits::DEFAULT_PAGE_LIMIT`]——**这是唯一的出处**。这里曾经是自
/// 己的 `100`：于是同一条 `conv.history`，MCP 路径（`wxlike-client`，用共享值）
/// 要 50 条、运行时路径（本 crate）要 100 条，而编译器对此一言不发。
///
/// 换成共享值是**零行为变更**：`conv.history` 唯一真实调用点
/// （`ffi::client::history`）显式传 `limit`；`msg.search` / `community.threads`
/// 没有经由本路由的调用方。默认值只在调用方省略时生效，目前只有本文件的单测
/// 会走到（`optional_params_get_defaults` / `query_metacharacters_do_not_break_the_path`）。
const DEFAULT_PAGE_LIMIT: i64 = wxlike_limits::DEFAULT_PAGE_LIMIT as i64;
/// 搜索命令的默认返回条数。同样取自共享 crate（搜索比历史更贵，所以更小）。
const DEFAULT_SEARCH_LIMIT: i64 = wxlike_limits::DEFAULT_SEARCH_LIMIT as i64;
/// 拼路径时预留的额外容量（参数替换会变长）。
const PATH_SLACK: usize = 32;

/// 参数默认值：GET 命令的可选参数在这里补齐，模板里就不用写分支。
fn defaults(id: &str) -> &'static [(&'static str, i64)] {
    match id {
        "conv.history" => &[("before_seq", 0), ("limit", DEFAULT_PAGE_LIMIT)],
        "conv.sync" => &[("version", 0)],
        "msg.search" => &[("limit", DEFAULT_SEARCH_LIMIT)],
        "community.threads" => &[("limit", DEFAULT_SEARCH_LIMIT)],
        _ => &[],
    }
}

/// 补默认值（不改调用方的对象）。
fn with_defaults(id: &str, params: &Value) -> Value {
    let mut out = params.clone();
    let Some(object) = out.as_object_mut() else {
        return out;
    };
    for (key, value) in defaults(id) {
        object.entry((*key).to_string()).or_insert(json!(value));
    }
    out
}

/// 找路由。
#[must_use]
pub fn find(id: &ActionId) -> Option<&'static Route> {
    ROUTES.iter().find(|route| route.id == id.as_str())
}

/// 把参数填进路径模板。
fn fill(template: &str, params: &Value) -> Result<String, DomainError> {
    let mut out = String::with_capacity(template.len() + PATH_SLACK);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let Some(end) = tail.find('}') else {
            return Err(DomainError::invalid(format!(
                "路径模板缺少右括号：{template}"
            )));
        };
        let name = &tail[..end];
        out.push_str(&scalar(params, name)?);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// 取一个标量参数并转成 URL 片段。
fn scalar(params: &Value, name: &str) -> Result<String, DomainError> {
    let value = params
        .get(name)
        .ok_or_else(|| DomainError::invalid_field(name, format!("缺少参数 {name}")))?;
    match value {
        Value::String(text) => Ok(percent_encode(text)),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(flag.to_string()),
        _ => Err(DomainError::invalid_field(
            name,
            format!("参数 {name} 必须是标量"),
        )),
    }
}

/// RFC 3986 的 unreserved 字符原样保留，其余字节一律 `%XX`。
///
/// 旧实现只转义 7 个 URL 元字符，非 ASCII 字节被 `byte as char` 转成
/// Latin-1 字符（"你" 的 0xE4 会变成 'ä'），服务端收到的路径/查询已损坏。
/// 按 UTF-8 字节逐个编码才是正确的 percent-encoding。
fn percent_encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// 命令参数到 HTTP body 的字段别名。命令面保留 `reply_to`（契约名称），
/// 服务端 `SendBody` 收的是 `quote_of`；两者必须在唯一的路由层翻译一次。
fn wire_aliases(id: &str, params: &Value) -> Value {
    let mut out = params.clone();
    if id == "msg.send" && out.get("quote_of").is_none() {
        if let Some(reply_to) = out.get("reply_to").cloned() {
            if let Some(map) = out.as_object_mut() {
                map.insert("quote_of".to_string(), reply_to);
            }
        }
    }
    out
}

/// `msg.send` 前置校验：图片消息必须带 `media_id`。
///
/// 服务端 `SendBody` 用 `kind:"image"` + `media_id` 表达图片；旧路由只挑
/// `text`，会把 `kind/media_id` 静默丢掉、退化成一条空文本。这里在发请求前
/// 直接按 400 语义（`invalid_argument`，消息带稳定标记 `MEDIA_ID_REQUIRED`）
/// 拒绝，不发 HTTP、不进 outbox 重试。
fn validate_msg_send(params: &Value) -> Result<(), DomainError> {
    let kind = params.get("kind").and_then(Value::as_str).unwrap_or("");
    let media_id = params.get("media_id").and_then(Value::as_str).unwrap_or("");
    if kind.eq_ignore_ascii_case("image") && media_id.trim().is_empty() {
        return Err(DomainError::invalid_field(
            "media_id",
            "MEDIA_ID_REQUIRED: kind=image 的消息必须携带非空 media_id（先完成 \
             media.upload.complete 取得 media_id），不得静默退化为文本",
        ));
    }
    Ok(())
}

/// 命令别名归一化：壳侧常用名 → catalog 权威 action id。
///
/// 只放**纯别名**（同一端点、同一参数形状）；`media.upload.part` 是二进制
/// 通道，走 [`COMPOSITE`] 而不是这里。
#[must_use]
pub fn canonical_action(action: &ActionId) -> ActionId {
    match action.as_str() {
        // FFI 方法名 media_upload_begin 对应 catalog 的 media.upload.start；
        // 壳在 CoreHandle.dispatch 里可能直接发 begin/status 这两个口语名。
        "media.upload.begin" => {
            ActionId::parse("media.upload.start").unwrap_or_else(|_| action.clone())
        }
        "media.upload.status" => {
            ActionId::parse("media.upload.get").unwrap_or_else(|_| action.clone())
        }
        _ => action.clone(),
    }
}

/// 把调用方的独立幂等键合并进 wire 参数。`ActionRequest.idempotency_key`
/// 是唯一权威；params 里同名键只允许与它一致（旧调用方兼容），不一致直接
/// 拒绝，避免"请求头一个键、body 另一个键"。
pub fn with_request_idempotency(
    params: &Value,
    key: Option<&IdempotencyKey>,
) -> Result<Value, DomainError> {
    let mut out = params.clone();
    let Some(key) = key else {
        if out.get("idempotency_key").is_some() {
            return Err(DomainError::invalid_field(
                "idempotency_key",
                "幂等键必须由 ActionRequest.idempotency_key 提供",
            ));
        }
        return Ok(out);
    };
    if let Some(existing) = out.get("idempotency_key") {
        if existing.as_str() != Some(key.as_str()) {
            return Err(DomainError::invalid_field(
                "idempotency_key",
                "params.idempotency_key 与请求幂等键不一致",
            ));
        }
    }
    if let Some(map) = out.as_object_mut() {
        map.insert(
            "idempotency_key".to_string(),
            Value::String(key.as_str().to_string()),
        );
    }
    Ok(out)
}

/// 按 `body` 字段清单从参数里挑出请求体。
fn body_of(route: &Route, params: &Value) -> Option<Vec<u8>> {
    if route.body.is_empty() {
        return None;
    }
    let mut object = Map::new();
    for field in route.body {
        if let Some(value) = params.get(*field) {
            object.insert((*field).to_string(), value.clone());
        }
    }
    serde_json::to_vec(&Value::Object(object)).ok()
}

/// 把一条命令变成待发请求。
///
/// # Errors
/// 命令是复合命令、缺参数、或路径模板有问题时返回 [`DomainError`]。
pub fn route(action: &ActionId, params: &Value) -> Result<TransportRequest, DomainError> {
    let route = find(action).ok_or_else(|| {
        let hint = COMPOSITE
            .iter()
            .find(|(id, _)| *id == action.as_str())
            .map(|(_, why)| (*why).to_string())
            .unwrap_or_else(|| "未登记的命令".to_string());
        DomainError::invalid(format!("{} 不能直接路由：{hint}", action.as_str()))
    })?;
    let filled = wire_aliases(route.id, &with_defaults(route.id, params));
    if route.id == "msg.send" {
        validate_msg_send(&filled)?;
    }
    let path = fill(route.path, &filled)?;
    let mut request = TransportRequest {
        method: route.method,
        path,
        body: body_of(route, &filled),
        content_type: None,
        headers: Vec::new(),
        command: Some(action.clone()),
        deadline: None,
    };
    if request.body.is_some() {
        request.content_type = Some("application/json".to_string());
    }
    Ok(request)
}

// ---------------------------------------------------------------------------
// 复合命令：核心内的最小实现
//
// 依赖方向说明（先查再写，见会话层的调用）：`wxlike-client` 的 `Executor`
// 依赖 `wxlike-cmd`，而 `wxlike-client-core` 也只依赖 `wxlike-cmd`——
// **核心不能反过来调 Executor**。所以这里用 [`Transport`] 端口把
// "一个 action = 多个请求"的最小拼装实现一遍（与 Executor::conv_list
// 同一套端点），核心三端都能用；宿主想要会话白名单过滤时仍可走 Executor。
// ---------------------------------------------------------------------------

/// 这条命令是不是复合命令（`route` 不认识、但 catalog 登记）。
#[must_use]
pub fn is_composite(action: &ActionId) -> bool {
    COMPOSITE.iter().any(|(id, _)| *id == action.as_str())
}

/// 在核心内执行一条复合命令：一次 dispatch = 多个 [`Transport`] 请求。
///
/// * `conv.list`：`/api/me` + `/api/groups/mine` + `/api/friends` + 逐会话未读；
/// * `conv.ack`：带 seq 走 `{"seq": n}`、不带走 `{}`，都 POST 到 `/read`；
/// * `msg.list` / `video.job.create`：核心**不做**——返回不可重试的明确错误，
///   写明宿主该走哪条路（Executor 的区间拼接 / 二进制上传通道）。宁可
///   立刻报清楚，也不悄悄返回 `invalid_argument` 或让 outbox 无限空转。
///
/// # Errors
/// 命令不在 [`COMPOSITE`] 里、或底层请求失败。
pub async fn composite(
    transport: &dyn Transport,
    action: &ActionId,
    params: &Value,
    deadline: Option<Deadline>,
) -> Result<Value, DomainError> {
    match action.as_str() {
        "conv.list" => conv_list(transport, action, deadline).await,
        "conv.ack" => conv_ack(transport, action, params, deadline).await,
        "media.upload.part" => upload_part(transport, params, deadline).await,
        other => Err(host_only_error(other)),
    }
}

/// `media.upload.part`：解码 `data_base64` 后走二进制分片通道。
///
/// 参数形状与 `crates/cmd` catalog 的 `media.upload.part` 一致：
/// `upload_id`、`offset`（字节偏移，不是 part_no）、可选 `sha256`、
/// `data_base64`（JSON/壳传参惯例）或 `file`（本地路径，核心不读文件系统，
/// 由壳/CLI 读取后以 `data_base64` 传入）。
///
/// 成功回包是服务端 `UploadProgress{upload_id,offset,declared_size,complete}`；
/// HTTP 4xx/5xx 由 [`TransportResponse::json`] 映射成规范 [`DomainError`]，
/// 不返回假分片回执。
async fn upload_part(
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

/// 核心未实现的复合命令：不可重试（重试也不会变好），点名宿主回退路径。
fn host_only_error(id: &str) -> DomainError {
    let why = COMPOSITE
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, why)| *why)
        .unwrap_or("未登记的命令");
    DomainError::invalid(format!(
        "{id} 是复合命令（{why}），客户端核心未实现；宿主请改用 \
         wxlike-client 的 Executor / Http::post_video_job"
    ))
}

/// 发一个 GET 并解析 JSON（复合命令的构件）。
///
/// 审计标记带**复合命令**的 id：服务端看到的是"这次请求属于 conv.list"，
/// 而不是它内部拼的某个子请求。
async fn get_json(
    transport: &dyn Transport,
    command: &ActionId,
    path: String,
    deadline: Option<Deadline>,
) -> Result<Value, DomainError> {
    let mut request = TransportRequest::get(path).with_command(command.clone());
    request.deadline = deadline;
    let response = transport
        .send(request)
        .await
        .map_err(|err| err.into_domain())?;
    response.json()
}

/// 会话清单：群 + 直聊（由好友列表推导），并附未读。
///
/// 与 `wxlike-client::Executor::conv_list` 同一套端点与字段；差别只有一处：
/// 核心没有会话白名单（那是 CLI/MCP 的策略，不是三端契约），所有会话都返回。
async fn conv_list(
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

/// 已读确认：带 seq 推到 seq，不带走到最新（同一个端点，两种 body）。
async fn conv_ack(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{TransportError, TransportResponse};
    use std::collections::VecDeque;

    fn action(id: &str) -> ActionId {
        ActionId::parse(id).expect("action id")
    }

    #[test]
    fn every_catalog_action_is_either_routed_or_declared_composite() {
        // 防漂移：catalog 加一条命令，这里必须跟着表态
        for spec in wxlike_cmd::CATALOG {
            let routed = ROUTES.iter().any(|r| r.id == spec.id);
            let composite = COMPOSITE.iter().any(|(id, _)| *id == spec.id);
            assert!(
                routed ^ composite,
                "{} 既没路由也没登记为复合命令（或两边都登记了）",
                spec.id
            );
        }
        // 反向：路由表里不许有 catalog 没有的命令
        for route in ROUTES {
            assert!(
                wxlike_cmd::CATALOG.iter().any(|s| s.id == route.id),
                "{} 在路由表里但 catalog 里没有",
                route.id
            );
        }
    }

    #[test]
    fn path_placeholders_are_substituted_and_encoded() {
        let params = json!({"conv": "d-a~b", "before_seq": 10, "limit": 20});
        let request = route(&action("conv.history"), &params).expect("route");
        assert_eq!(request.path, "/api/history/d-a~b?before_seq=10&limit=20");
        assert_eq!(request.method, HttpMethod::Get);
    }

    #[test]
    fn optional_params_get_defaults() {
        let request = route(&action("conv.history"), &json!({"conv": "c1"})).expect("route");
        assert_eq!(request.path, "/api/history/c1?before_seq=0&limit=50");
    }

    #[test]
    fn query_metacharacters_do_not_break_the_path() {
        let request = route(&action("msg.search"), &json!({"q": "a b&c#d"})).expect("route");
        assert_eq!(
            request.path,
            "/api/search/messages?q=a%20b%26c%23d&limit=20"
        );
    }

    #[test]
    fn non_ascii_path_and_query_are_utf8_percent_encoded() {
        let request =
            route(&action("msg.search"), &json!({"q": "你好 😀", "limit": 20})).expect("route");
        assert_eq!(
            request.path,
            "/api/search/messages?q=%E4%BD%A0%E5%A5%BD%20%F0%9F%98%80&limit=20"
        );

        let request = route(
            &action("conv.history"),
            &json!({"conv": "会话/一", "before_seq": 0, "limit": 50}),
        )
        .expect("route");
        assert_eq!(
            request.path,
            "/api/history/%E4%BC%9A%E8%AF%9D%2F%E4%B8%80?before_seq=0&limit=50"
        );
    }

    #[test]
    fn msg_send_carries_reply_to_as_quote_of() {
        let request = route(
            &action("msg.send"),
            &json!({
                "conv": "c1", "text": "hi", "reply_to": "00112233445566778899aabbccddeeff"
            }),
        )
        .expect("route");
        let body: Value =
            serde_json::from_slice(request.body.as_ref().expect("body")).expect("json");
        assert_eq!(body["quote_of"], "00112233445566778899aabbccddeeff");
        assert!(body.get("reply_to").is_none());
    }

    #[test]
    fn request_idempotency_key_is_the_only_source() {
        let key = IdempotencyKey::parse("k-1").expect("key");
        let params = with_request_idempotency(&json!({"conv": "c1"}), Some(&key)).expect("merge");
        assert_eq!(params["idempotency_key"], "k-1");

        let params = with_request_idempotency(&json!({"idempotency_key": "k-1"}), Some(&key))
            .expect("same key is accepted");
        assert_eq!(params["idempotency_key"], "k-1");

        let err = with_request_idempotency(&json!({"idempotency_key": "other"}), Some(&key))
            .expect_err("conflicting keys must fail");
        assert_eq!(err.code(), "invalid_argument");
    }

    #[test]
    fn write_body_keeps_only_declared_fields() {
        let params = json!({
            "conv": "c1", "text": "hi", "idempotency_key": "k1",
            "extra": "should be dropped"
        });
        let request = route(&action("msg.send"), &params).expect("route");
        let body: Value =
            serde_json::from_slice(request.body.as_ref().expect("body")).expect("json");
        assert_eq!(body["text"], "hi");
        assert!(body.get("extra").is_none(), "未声明字段不该进 body");
        assert_eq!(
            request.command.as_ref().map(|c| c.as_str()),
            Some("msg.send"),
            "审计标记必须带上"
        );
    }

    #[test]
    fn missing_required_param_is_a_field_error() {
        let err = route(&action("msg.get"), &json!({"conv": "c1"})).expect_err("缺 msg_id");
        assert_eq!(err.code(), "invalid_argument");
        assert!(err.message().contains("msg_id"), "{}", err.message());
    }

    #[test]
    fn composite_commands_fail_with_a_reason() {
        let err = route(&action("conv.list"), &json!({})).expect_err("复合命令");
        assert!(err.message().contains("会话列表"), "{}", err.message());
        let err = route(&action("msg.unknown"), &json!({})).expect_err("未登记");
        assert!(err.message().contains("未登记"), "{}", err.message());
    }

    /// 复合命令测试替身：按脚本吐响应，记录路径。
    struct ScriptTransport {
        script: std::sync::Mutex<VecDeque<Result<TransportResponse, TransportError>>>,
        paths: std::sync::Mutex<Vec<String>>,
    }

    impl ScriptTransport {
        fn with(script: Vec<(u16, Value)>) -> Self {
            Self {
                script: std::sync::Mutex::new(
                    script
                        .into_iter()
                        .map(|(status, body)| {
                            Ok(TransportResponse {
                                status,
                                body: body.to_string().into_bytes(),
                            })
                        })
                        .collect(),
                ),
                paths: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn paths(&self) -> Vec<String> {
            self.paths.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    #[async_trait::async_trait]
    impl Transport for ScriptTransport {
        async fn send(
            &self,
            request: TransportRequest,
        ) -> Result<TransportResponse, TransportError> {
            self.paths
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(request.path);
            self.script
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front()
                .unwrap_or(Ok(TransportResponse {
                    status: 503,
                    body: b"{\"error\":\"no script\"}".to_vec(),
                }))
        }

        async fn subscribe(
            &self,
            _request: wxlike_types::SubscribeRequest,
        ) -> Result<Box<dyn crate::ports::EventSource>, TransportError> {
            Err(TransportError::Protocol("测试替身不支持订阅".to_string()))
        }
    }

    /// `conv.list` 复合：一次 dispatch 打多个端点，字段与 Executor 的版本一致。
    #[tokio::test]
    async fn conv_list_composite_fans_out_to_groups_friends_and_unread() {
        let transport = ScriptTransport::with(vec![
            (200, json!({"user_id": "alice"})), // /api/me
            (200, json!([{"id": "g-1", "name": "群", "member_count": 3}])), // /api/groups/mine
            (200, json!([{"friend_id": "bob"}])), // /api/friends
            (200, json!({"unread": 2})),        // 群未读
            (200, json!({"unread": 5})),        // 直聊未读
        ]);
        let value = composite(&transport, &action("conv.list"), &json!({}), None)
            .await
            .expect("复合 conv.list");
        let list = value.as_array().expect("数组");
        assert_eq!(list.len(), 2, "{value}");
        assert_eq!(list[0]["conv"], "g-1");
        assert_eq!(list[0]["kind"], "group");
        assert_eq!(list[0]["unread"], 2);
        // 直聊 id 是确定性推导（d-小~大）
        assert_eq!(list[1]["conv"], "d-alice~bob");
        assert_eq!(list[1]["unread"], 5);
        let paths = transport.paths();
        assert_eq!(
            paths,
            vec![
                "/api/me",
                "/api/groups/mine",
                "/api/friends",
                "/api/conv/g-1/unread",
                "/api/conv/d-alice~bob/unread",
            ]
        );
    }

    /// 未读单条失败不炸列表：会话仍在，未读置空并带原因码。
    #[tokio::test]
    async fn conv_list_tolerates_unread_failures() {
        let transport = ScriptTransport::with(vec![
            (200, json!({"user_id": "a"})),
            (200, json!([])), // 没有群
            (200, json!([{"friend_id": "b"}])),
            (403, json!({"error": "not a member"})),
        ]);
        let value = composite(&transport, &action("conv.list"), &json!({}), None)
            .await
            .expect("复合 conv.list");
        let list = value.as_array().expect("数组");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["unread"], Value::Null);
        assert_eq!(list[0]["unread_error"], "forbidden");
    }

    /// 群/好友列表失败必须显式报错：不能把半份会话清单当成完整结果。
    #[tokio::test]
    async fn conv_list_surfaces_group_and_friend_failures() {
        let transport = ScriptTransport::with(vec![
            (200, json!({"user_id": "a"})),
            (500, json!({"error": "groups unavailable"})),
        ]);
        let err = composite(&transport, &action("conv.list"), &json!({}), None)
            .await
            .expect_err("groups failure must surface");
        assert_eq!(err.code(), "internal", "{err:?}");

        let transport = ScriptTransport::with(vec![
            (200, json!({"user_id": "a"})),
            (200, json!([])),
            (403, json!({"error": "friends forbidden"})),
        ]);
        let err = composite(&transport, &action("conv.list"), &json!({}), None)
            .await
            .expect_err("friends failure must surface");
        assert_eq!(err.code(), "forbidden", "{err:?}");
    }

    /// `conv.ack` 复合：带 seq / 不带 seq 两种 body，同一端点。
    #[tokio::test]
    async fn conv_ack_composite_picks_the_body_by_seq() {
        let with_seq = ScriptTransport::with(vec![(200, json!({"ok": true}))]);
        let value = composite(
            &with_seq,
            &action("conv.ack"),
            &json!({"conv": "g-1", "seq": 42}),
            None,
        )
        .await
        .expect("带 seq");
        assert_eq!(value["ok"], true);
        assert_eq!(with_seq.paths(), vec!["/api/conv/g-1/read"]);

        let no_seq = ScriptTransport::with(vec![(200, json!({"ok": true}))]);
        composite(&no_seq, &action("conv.ack"), &json!({"conv": "g-1"}), None)
            .await
            .expect("不带 seq");
        assert_eq!(no_seq.paths(), vec!["/api/conv/g-1/read"]);
    }

    /// 核心未实现的复合命令：立刻、明确地报错，且**不可重试**——
    /// 写命令的可重试错误会被 outbox 当成"已排队"，那就是静默丢给后台空转。
    #[tokio::test]
    async fn host_only_composites_fail_fast_with_a_named_fallback() {
        for id in ["msg.list", "video.job.create"] {
            let err = composite(
                &ScriptTransport::with(vec![]),
                &action(id),
                &json!({}),
                None,
            )
            .await
            .expect_err(id);
            assert_eq!(err.code(), "invalid_argument", "{id}");
            assert!(!err.is_retryable(), "{id} 不可重试");
            assert!(
                err.message().contains("wxlike-client"),
                "{id} 必须点名宿主回退路径：{}",
                err.message()
            );
        }
    }
}
