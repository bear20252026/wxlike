//! MCP 协议核心：**一帧请求进、一帧响应出**，不碰 stdin/stdout。
//!
//! 拆出来是为了可测：本地 stdio 与（将来的）远程 transport 都只是"搬运字节"，
//! 协议语义只有这一份实现。G15-05 的契约 fixture 直接喂这里。
//!
//! 覆盖的方法：
//! * `initialize` / `ping`
//! * `tools/list` / `tools/call`（每个命令一个工具，schema 由 catalog 生成）
//! * `resources/list` / `resources/read`（catalog、覆盖表、策略、单条动作 schema）
//!
//! 危险动作走 `prepare → confirmation_token → execute`（G15-04）：
//! 第一次调用只回计划与令牌，**不执行**；带令牌再调才真正执行，且令牌一次性。
//!
//! **但这条链在 MCP 上不是"问过人了"**：这里没有人在场，计划与令牌都回给
//! 同一个 agent，它自己能走完两步。它的价值是"参数摘要必须再核一遍"
//! （换人/换金额要重新确认、跨动作不能挪用），不是人的批准。
//! 真正要"只有人能做"的动作标 `Confirmation::HumanOnly`：本进程是
//! [`Channel::Agent`]，这类命令在 [`wxlike_cmd::auth::guard_channel`]
//! 处直接拒，**不签发也不兑换令牌**，错误消息让人去有人守着的界面里做。
//!
//! #320 之后，JSON-RPC 的分派与 MCP 的数据模型都由官方 **rmcp** 承担
//! （根 `Cargo.toml` 钉 3.8.0，只开 `server` / `transport-io`）：本文件不再自己
//! 数 `method` 字符串、不再自己拼 `{"jsonrpc":"2.0",...}` 错误帧、也不再自己
//! 解释 `initialize` 的版本协商。剩下的职责只有一层适配：
//! * 把 catalog 生成的工具表交给 rmcp 的 `Tool` 模型；
//! * 把 rmcp 解析出来的请求转给 `wxlike_client::execute::Executor`；
//! * 守住 wxlike 特有而 rmcp 不管的口径：未握手拒 `-32002`、一次性确认令牌、
//!   作业账、参数/响应上限、`_meta` 里的 contract-v1 信封。
//!
//! 帧的边界仍然由 [`crate::transport`] 一帧一帧地喂（`Server::handle_line`），
//! 所以**没有**引入第二个 MCP 框架，也**没有**因为"rmcp 自带 transport"就
//! 开出远程监听：rmcp 的 streamable-http / SSE feature 一个都没开，
//! `Transport::parse` 继续拒绝 http/sse（见 G15-02）。

use std::borrow::Cow;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ClientJsonRpcMessage,
    CompleteRequestMethod, CompleteRequestParams, CompleteResult, CustomRequest, CustomResult,
    ErrorCode, ErrorData as McpError, GetPromptRequestMethod, GetPromptRequestParams,
    GetPromptResponse, Implementation, InitializeRequestParams, InitializeResult,
    ListPromptsRequestMethod, ListPromptsResult, ListResourceTemplatesRequestMethod,
    ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, PaginatedRequestParams,
    ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult,
    RequestId, RequestMetaObject, ResourcesCapability, ServerCapabilities, ServerConfig,
    ServerJsonRpcMessage, Tool, ToolsCapability,
};
use rmcp::service::{serve_directly, RequestContext};
use rmcp::transport::Transport as RmcpTransport;
use rmcp::{RoleServer, ServerHandler};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use wxlike_types::{ActionResult, DomainError};

use wxlike_client::execute::Executor;
use wxlike_cmd::auth::{ActorContext, AuthGate, Channel, Provenance};
use wxlike_cmd::availability;
use wxlike_cmd::catalog::{self, ArgError, CommandSpec};
use wxlike_cmd::confirmation::ConfirmationStore;
use wxlike_cmd::contract;
use wxlike_cmd::jobs::{JobRegistry, LONG_RUNNING_ACTION};
use wxlike_cmd::policy::Policy;


mod core;
mod framing;
mod handler;
mod protocol;
mod tools;
mod transport;

#[cfg(test)]
mod tests;

use core::Core;
use framing::{error_frame, frame_id};
use handler::Handler;
use tools::tool_definitions;
use transport::FrameTransport;

use protocol::*;
use tools::*;

/// 我们实现的协议版本，**从新到旧**。客户端报的版本在这个表里就按它回。
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// 默认协商版本（客户端没报或报了个我们不认识的，就回这个）。
pub const DEFAULT_PROTOCOL: &str = PROTOCOL_VERSIONS[0];

/// 元工具：不执行具体业务，只做发现、自查与作业账。
const META_TOOLS: [&str; 4] = ["im_list_commands", "im_execute", "im_inspect", "im_jobs"];

/// 单次调用参数上限（64 KiB）。再大就不是"参数"，是把文件塞进 JSON。
const MAX_ARGS_BYTES: usize = 64 * 1024;

/// 工具文本响应上限（256 KiB）。超出就截断并**明确说明截断了**，
/// 免得调用方以为自己拿到了完整结果。
const MAX_TEXT_BYTES: usize = 256 * 1024;

/// 本服务实现的方法。rmcp 认得的方法名远不止这些（`tasks/*`、`prompts/*`…），
/// 已知方法落到 `on_custom_request` 就说明参数不符合 MCP 模型（`-32602`），
/// 未知方法才是 `-32601`——这张表就是两者的分界。
const SERVED_METHODS: [&str; 5] = [
    "ping",
    "tools/list",
    "tools/call",
    "resources/list",
    "resources/read",
];

/// 没有配 `--actor/--session-id` 时的本地身份。
///
/// 它不是信任边界（服务端仍会再验），只是为了让确认令牌**永远绑定到某个
/// 主体与会话**——"没有身份"不能成为跳过绑定的理由。
const LOCAL_ACTOR: &str = "local-agent";

const LOCAL_SESSION: &str = "local-session";

/// 本进程的通道身份。**写死，不是命令行开关**：一个能被调用方（或它的模型）
/// 改成 `Human` 的闸门等于没有闸门。将来若加远程 transport 或定时任务入口，
/// 各自在自己的进程里同样写死，不共用这个常量。
const CHANNEL: Channel = Channel::Agent;

/// JSON-RPC / MCP 错误码。
pub mod code {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    /// rmcp 的循环已经收不到下一帧（会话结束）。
    pub const INTERNAL_ERROR: i64 = -32603;
    /// 还没 `initialize` 就调业务方法。
    pub const NOT_INITIALIZED: i64 = -32002;
}

/// 一个协议层错误。帧级错误（解析失败、会话结束）与业务侧拒绝都用它表达，
/// 出边界时统一换成 rmcp 的 `ErrorData`。
#[derive(Debug, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn to_mcp(&self) -> McpError {
        McpError::new(
            ErrorCode(self.code as i32),
            self.message.as_str().to_owned(),
            None,
        )
    }
}

/// 出边界时，协议层错误就是 rmcp 的 `ErrorData`：错误码与文案原样带过去，
/// 帧本身由 rmcp 序列化（这一层不再手拼 `{"jsonrpc":...}`）。
impl From<RpcError> for McpError {
    fn from(e: RpcError) -> Self {
        e.to_mcp()
    }
}

/// 服务器状态：一条 rmcp 会话 + 与它共享的执行状态。
pub struct Server {
    /// 与 rmcp 服务面共享的可变状态（锁在同步处理里取，跨 `.await` 不持有）。
    core: Arc<Mutex<Core>>,
    /// 塞进 rmcp 会话循环的帧。
    to_rmcp: mpsc::UnboundedSender<ClientJsonRpcMessage>,
    /// rmcp 会话循环产出的帧。
    from_rmcp: mpsc::UnboundedReceiver<ServerJsonRpcMessage>,
    /// rmcp 是异步的，而这一层的边界是同步的"一帧进一帧出"：
    /// 用一个当前线程运行时把两者接起来，不改变调用方的形态。
    rt: Option<tokio::runtime::Runtime>,
}

/// 有运行时就在上面跑 rmcp 会话；建不出运行时就把通道丢掉，让每一帧都在
/// `pump` 里拿到明确的 INTERNAL_ERROR 回包——"一帧进一帧出"的契约不因启动
/// 失败而破。
fn spawn_session(
    rt: Option<&tokio::runtime::Runtime>,
    handler: Handler,
    in_rx: mpsc::UnboundedReceiver<ClientJsonRpcMessage>,
    out_tx: mpsc::UnboundedSender<ServerJsonRpcMessage>,
) {
    let Some(rt) = rt else {
        drop(in_rx);
        drop(out_tx);
        return;
    };
    rt.spawn(async move {
        let session = serve_directly(
            handler,
            FrameTransport {
                incoming: in_rx,
                outgoing: out_tx,
            },
            None,
        );
        let _ = session.waiting().await;
    });
}

impl Server {
    pub fn new(exec: Executor, policy: Policy) -> Self {
        Self::start(exec, policy, None)
    }
    /// 挂上会话/scope 闸门。**没挂不等于没权限**：服务端仍会再验一次，
    /// 但本地就不会提前拦——所以远程 transport 必须挂。
    ///
    /// 改的是与 rmcp 服务面共享的状态；此刻会话循环还没收到任何帧。
    pub fn with_gate(self, gate: Option<AuthGate>) -> Self {
        self.lock().gate = gate;
        self
    }

    /// 当前会话协商到的协议版本（未握手时是默认口径）。
    pub fn protocol(&self) -> &'static str {
        self.lock().protocol
    }

    /// `tools/list` 的裸 JSON（诊断/夹具用，不需要先 `initialize`）。
    pub fn tools_dump(&self) -> String {
        let tools = tool_definitions();
        serde_json::to_string_pretty(&json!({ "tools": tools })).unwrap_or_default()
    }

    /// 处理一帧（可能是一行 JSON）。返回 `None` = 通知，不该回包。
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let raw: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(err) => {
                let e = RpcError::new(code::PARSE_ERROR, format!("parse error: {err}"));
                return Some(error_frame(None, &e));
            }
        };
        // rmcp 的消息模型负责判定这是请求、通知还是别的；读不进 MCP 的帧
        // 一律 INVALID_REQUEST（-32600），不静默当成通知吞掉。
        let msg = match serde_json::from_value::<ClientJsonRpcMessage>(raw.clone()) {
            Ok(m) => m,
            Err(err) => {
                let e = RpcError::new(code::INVALID_REQUEST, format!("invalid request: {err}"));
                return Some(error_frame(frame_id(&raw), &e));
            }
        };
        match msg {
            ClientJsonRpcMessage::Request(_) | ClientJsonRpcMessage::Notification(_) => {
                self.pump(msg)
            }
            // 本服务不向客户端发起请求，所以客户端的 response/error 无处投递。
            _ => {
                let e = RpcError::new(
                    code::INVALID_REQUEST,
                    "invalid request: 这里是服务端，不收 response/error 帧",
                );
                Some(error_frame(frame_id(&raw), &e))
            }
        }
    }

    /// 处理一帧已解析的 JSON。通知（无 `id`）一律返回 `None`。
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let line = serde_json::to_string(msg).ok()?;
        let reply = self.handle_line(&line)?;
        let id = msg.get("id").cloned();
        // 帧是我们自己序列化的，解不出来＝实现坏了。回一帧协议错误，
        // 不 panic：panic 会把整条 stdio 连接砸断，连累后面好好的请求。
        Some(
            serde_json::from_str::<Value>(&reply)
                .unwrap_or_else(|_| json!({"jsonrpc":"2.0","id":id,"error":{"code":code::INTERNAL_ERROR,"message":"会话循环产出了无法解析的帧"}})),
        )
    }

    fn start(exec: Executor, policy: Policy, gate: Option<AuthGate>) -> Self {
        let core = Arc::new(Mutex::new(Core::new(exec, policy, gate)));
        let (in_tx, in_rx) = mpsc::unbounded_channel();
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let rt = single_thread_runtime();
        let handler = Handler {
            core: Arc::clone(&core),
        };
        spawn_session(rt.as_ref(), handler, in_rx, out_tx);
        Server {
            core,
            to_rmcp: in_tx,
            from_rmcp: out_rx,
            rt,
        }
    }

    /// 一帧进、一帧出：请求等它的回包，通知不回包。
    ///
    /// 通知不"等它被处理完"：rmcp 的循环读帧是**串行**的，同一会话里后面的
    /// 帧一定排在它之后，所以既不会挤掉它，也不会让请求拿到错位的回包。
    fn pump(&mut self, msg: ClientJsonRpcMessage) -> Option<String> {
        let is_request = matches!(msg, ClientJsonRpcMessage::Request(_));
        if self.to_rmcp.send(msg).is_err() {
            let e = RpcError::new(code::INTERNAL_ERROR, "协议会话已结束");
            return Some(error_frame(None, &e));
        }
        if !is_request {
            return None;
        }
        let Some(rt) = self.rt.as_ref() else {
            let e = RpcError::new(
                code::INTERNAL_ERROR,
                "协议核心未启动（建不出 tokio 运行时）",
            );
            return Some(error_frame(None, &e));
        };
        let rx = &mut self.from_rmcp;
        rt.block_on(terminal_reply(rx))
            .map(|frame| serde_json::to_string(&frame).unwrap_or_default())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Core> {
        // 与 platform/db.rs 同一处理：毒锁只在 SQL/处理里 panic 过时出现，
        // 连接与状态都还在，恢复 guard 比把进程砸了更好。
        self.core.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 单线程运行时：帧是同步推进的，同一时刻只有一帧在会话里。
fn single_thread_runtime() -> Option<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
}

/// 会话循环可能先产出非终帧（通知）；只把 response/error 当作这一帧的回包。
async fn terminal_reply(
    rx: &mut mpsc::UnboundedReceiver<ServerJsonRpcMessage>,
) -> Option<ServerJsonRpcMessage> {
    loop {
        let frame = rx.recv().await?;
        if matches!(
            frame,
            ServerJsonRpcMessage::Response(_) | ServerJsonRpcMessage::Error(_)
        ) {
            return Some(frame);
        }
    }
}

