//! rmcp `ServerHandler` 适配：把 [`Core`] 接进 MCP 方法分派。

use super::*;
use super::core::Core;

/// rmcp 的服务面：把 [`Core`] 接进 MCP 的分派。
pub(super) struct Handler {
    pub(super) core: Arc<Mutex<Core>>,
}

impl Handler {
    fn with<T>(&self, f: impl FnOnce(&mut Core) -> T) -> T {
        let mut core = self.core.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut core)
    }

    /// 未握手的业务调用一律拒：MCP 生命周期不是可选项。
    fn ready(&self) -> Result<(), McpError> {
        if self.with(|core| core.initialized) {
            return Ok(());
        }
        Err(RpcError::new(
            code::NOT_INITIALIZED,
            "server not initialized: send initialize first",
        )
        .to_mcp())
    }

    /// 记下协商结果：握手状态 + 实际谈成的版本。
    fn mark_ready(&self, negotiated: &ProtocolVersion) {
        // rmcp 只会谈成 `supported_protocol_versions` 里的那个表，落不进去
        // 就按默认口径记（不猜第三个值）。
        let recorded = PROTOCOL_VERSIONS
            .iter()
            .find(|v| **v == negotiated.as_str())
            .copied()
            .unwrap_or(DEFAULT_PROTOCOL);
        self.with(|core| {
            core.initialized = true;
            core.protocol = recorded;
        });
    }
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        let mut tools = ToolsCapability::default();
        tools.list_changed = Some(false);
        let mut resources = ResourcesCapability::default();
        resources.subscribe = Some(false);
        resources.list_changed = Some(false);
        let mut capabilities = ServerCapabilities::default();
        capabilities.tools = Some(tools);
        capabilities.resources = Some(resources);
        let mut server_info = Implementation::new("wxlike", env!("CARGO_PKG_VERSION"));
        server_info.title = Some("wxlike 命令面".to_string());
        let mut info = ServerConfig::new(capabilities)
            .with_server_info(server_info)
            .with_instructions(format!(
                "先 im_list_commands 发现能力，再按工具名调用。共 {} 条命令；\
                 写操作需要启动时授予 --allow-write，破坏性操作另需 --allow-destructive。",
                catalog::CATALOG.len()
            ));
        // 协商的默认口径 = 我们支持的最新版本；客户端报了不认识的版本就回它。
        info.protocol_version = ProtocolVersion::V_2025_06_18;
        info
    }

    /// 只声明这三个版本；报了别的（含更新的）一律回退到最新的那个，不报错。
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Owned(
            PROTOCOL_VERSIONS
                .iter()
                .map(|v| version_of(v))
                .collect::<Vec<ProtocolVersion>>(),
        )
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, McpError> {
        let info = self.negotiate_initialize(&request)?;
        self.mark_ready(&info.protocol_version);
        Ok(info)
    }

    /// 每个命令一个工具 + 四个元工具。顺序稳定（元工具在前、catalog 顺序），便于快照。
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        self.ready()?;
        let tools = tool_definitions()
            .into_iter()
            .map(|t| {
                serde_json::from_value::<Tool>(t).map_err(|e| {
                    McpError::internal_error(format!("工具定义进不了 MCP 模型: {e}"), None)
                })
            })
            .collect::<Result<Vec<Tool>, _>>()?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        self.ready()?;
        let args = Value::Object(request.arguments.clone().unwrap_or_default());
        // `_meta` 由 rmcp 收在请求上下文里（不在 params 上），这里原样交给契约层。
        let frame = self.with(|core| core.tools_call(&request.name, &args, &context.meta))?;
        tool_frame(frame)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        self.ready()?;
        let frame = self.with(|core| core.resources_list());
        from_model(frame)
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        self.ready()?;
        let frame = self.with(|core| core.resources_read(&request.uri))?;
        // 内容与顺序都由这层的帧决定，rmcp 只负责把它装进它自己的结果类型。
        Ok(from_model::<ReadResourceResult>(frame)?.into())
    }

    /// 未实现的能力显式回 `-32601`，不用 rmcp 的默认空结果冒充"实现了但刚好为空"。
    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        Err(McpError::method_not_found::<ListPromptsRequestMethod>())
    }

    async fn get_prompt(
        &self,
        _request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        Err(McpError::method_not_found::<GetPromptRequestMethod>())
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        Err(McpError::method_not_found::<
            ListResourceTemplatesRequestMethod,
        >())
    }

    async fn complete(
        &self,
        _request: CompleteRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CompleteResult, McpError> {
        Err(McpError::method_not_found::<CompleteRequestMethod>())
    }

    /// rmcp 把它认得的方法分完之后，剩下的都到这里：
    /// `initialize` 允许是不完整的一帧（旧客户端不带 clientInfo / capabilities），
    /// 其余已知方法是参数不合法，未知方法是 `-32601`。
    async fn on_custom_request(
        &self,
        request: CustomRequest,
        _context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, McpError> {
        let method = request.method.as_str();
        if method == "initialize" {
            let params = lenient_initialize(request.params.as_ref());
            let info = self.negotiate_initialize(&params)?;
            self.mark_ready(&info.protocol_version);
            return serde_json::to_value(info)
                .map(CustomResult)
                .map_err(|e| McpError::internal_error(format!("握手结果异常: {e}"), None));
        }
        if SERVED_METHODS.contains(&method) {
            return Err(McpError::invalid_params(
                format!("{method} 的参数不符合 MCP 模型"),
                None,
            ));
        }
        self.ready()?;
        Err(McpError::new(
            ErrorCode::METHOD_NOT_FOUND,
            format!("method not found: {method}"),
            None,
        ))
    }
}

