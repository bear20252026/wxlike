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

mod auth;
mod handlers;
mod media;
mod messaging;
mod relations;
mod support;

#[cfg(test)]
mod tests;

use auth::AUTH_ROUTES;
use media::MEDIA_ROUTES;
use messaging::MESSAGING_ROUTES;
use relations::RELATIONS_ROUTES;
use support::{host_only_error, percent_encode};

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

/// 全部已登记路由：按协议族汇总（auth / messaging / relations / media）。
///
/// 路由匹配只按 `id` 查找，族内拼接顺序不影响行为；公开类型与 `find` 语义与
/// 拆分前的单一 `ROUTES` 常量完全一致。Rust 数组字面量不支持 `...` 展开，
/// 故用 const fn 在编译期把四个族切片拷贝进一个定长数组，再以 `&[Route]` 暴露。
const ROUTES_LEN: usize = auth::AUTH_ROUTES.len()
    + messaging::MESSAGING_ROUTES.len()
    + relations::RELATIONS_ROUTES.len()
    + media::MEDIA_ROUTES.len();

const ROUTE_PLACEHOLDER: Route = Route {
    id: "",
    method: HttpMethod::Get,
    path: "",
    body: &[],
};

const fn build_routes() -> [Route; ROUTES_LEN] {
    let mut out = [ROUTE_PLACEHOLDER; ROUTES_LEN];
    let mut i = 0usize;
    let mut j = 0usize;
    while j < auth::AUTH_ROUTES.len() {
        out[i] = auth::AUTH_ROUTES[j];
        i += 1;
        j += 1;
    }
    j = 0;
    while j < messaging::MESSAGING_ROUTES.len() {
        out[i] = messaging::MESSAGING_ROUTES[j];
        i += 1;
        j += 1;
    }
    j = 0;
    while j < relations::RELATIONS_ROUTES.len() {
        out[i] = relations::RELATIONS_ROUTES[j];
        i += 1;
        j += 1;
    }
    j = 0;
    while j < media::MEDIA_ROUTES.len() {
        out[i] = media::MEDIA_ROUTES[j];
        i += 1;
        j += 1;
    }
    out
}

pub const ROUTES: &[Route] = &build_routes();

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
/// 具体编排（conv.list / conv.ack / media.upload.part）在 [`handlers`] 子模块；
/// 未登记的 action 走 [`support::host_only_error`] 给出明确的宿主侧指引。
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
        "conv.list" => handlers::conv_list(transport, action, deadline).await,
        "conv.ack" => handlers::conv_ack(transport, action, params, deadline).await,
        "media.upload.part" => handlers::upload_part(transport, params, deadline).await,
        other => Err(host_only_error(other)),
    }
}
