//! 协议核心状态机：工具调用守卫、确认/执行/作业账与资源读取。

use super::*;

/// 执行面需要的状态。业务动作一律转 `Executor`，这里只做协议侧的记账。
pub(super) struct Core {
    pub(super) exec: Executor,
    pub(super) policy: Policy,
    /// 会话/scope 闸门（G15-02）。`None` = 只跑本地策略（stdio 单用户场景）。
    pub(super) gate: Option<AuthGate>,
    /// 一次性确认令牌（G15-04）。进程内即可：跨进程就是换了会话。
    pub(super) confirm: ConfirmationStore,
    /// 长任务账（G15-04）：可查、可取消、输出脱敏。
    pub(super) jobs: JobRegistry,
    /// 请求序号：每个 `tools/call` 一个 request_id / operation_id，便于审计追踪。
    pub(super) seq: u64,
    /// 握手状态：MCP 生命周期要求先 `initialize`，rmcp 不管这一条（它假设
    /// 会话由握手建立），所以口径留在这一层。
    pub(super) initialized: bool,
    /// 协商到的协议版本，**只用于记账与诊断**：出帧的能力表不随版本变，
    /// 三个版本走的是同一套方法。
    pub(super) protocol: &'static str,
}

impl Core {
    pub(super) fn new(exec: Executor, policy: Policy, gate: Option<AuthGate>) -> Self {
        Self {
            exec,
            policy,
            gate,
            confirm: ConfirmationStore::new(),
            jobs: JobRegistry::new(),
            seq: 0,
            initialized: false,
            protocol: DEFAULT_PROTOCOL,
        }
    }

    pub(super) fn tools_call(
        &mut self,
        name: &str,
        args: &Value,
        meta: &RequestMetaObject,
    ) -> Result<Value, RpcError> {
        if META_TOOLS.contains(&name) {
            return Ok(self.meta_call(name, args, meta));
        }
        let spec = self.resolve_tool(name)?;
        if args.to_string().len() > MAX_ARGS_BYTES {
            return Err(RpcError::new(
                code::INVALID_PARAMS,
                format!("arguments too large (limit {MAX_ARGS_BYTES} bytes)"),
            ));
        }
        // 未知/缺失/类型不符一律协议级拒绝：这不是"业务失败"，是调用方拼错了。
        catalog::validate_args(spec, args).map_err(arg_error)?;
        if let Some(denial) = self.deny(spec, args, meta) {
            return Ok(refusal(spec, &denial));
        }
        let env = match envelope_of(meta) {
            Ok(env) => env,
            Err(e) => return Ok(tool_failed(spec, &e)),
        };
        Ok(self.execute_checked(spec, args, &env))
    }

    /// 执行前的判定，**只有这一处实现**：全部委托给
    /// [`wxlike_cmd::availability`]，它内部按执行顺序调用与以前相同的三个原语
    /// （通道 → 参数来源 → scope → 本地策略）。
    ///
    /// 为什么不再在这里直接调 `guard_*`：`im_execute` 这条兼容路径以前**绕过了
    /// 全部三道判定**（`meta_call` 在 `tools_call` 的守卫之前就 return 了），
    /// 一次 `{"command":"group.kick"}` 就能带着不可信参数走到底。判定收敛到一个
    /// 函数之后，两条入口共用同一份，`listed_availability_is_the_same_refusal`
    /// 与 `meta_execute_cannot_bypass_the_guards` 一边测一致、一边测绕过。
    fn deny(
        &self,
        spec: &CommandSpec,
        params: &Value,
        meta: &RequestMetaObject,
    ) -> Option<availability::Denial> {
        let ctx = availability::Context {
            channel: CHANNEL,
            provenance: provenance_of(meta),
            gate: self.gate.as_ref(),
            policy: &self.policy,
        };
        availability::why_not(spec, params, &ctx)
    }

    fn resolve_tool(&self, name: &str) -> Result<&'static CommandSpec, RpcError> {
        catalog::CATALOG
            .iter()
            .find(|s| s.tool_name() == name)
            .ok_or_else(|| {
                RpcError::new(
                    code::INVALID_PARAMS,
                    format!("unknown tool {name:?}（先 tools/list）"),
                )
            })
    }

    /// 过完协议与授权检查之后：先过确认，再执行，最后记作业账与追踪 id。
    fn execute_checked(
        &mut self,
        spec: &'static CommandSpec,
        args: &Value,
        env: &contract::Envelope,
    ) -> Value {
        if spec.confirmation.is_required() {
            match self.confirm_step(spec, args) {
                Ok(Some(plan_only)) => return plan_only,
                Ok(None) => {}
                Err(e) => return tool_failed(spec, &contract::classify(&e.to_string())),
            }
        }
        self.launch(spec, args, env)
    }

    /// 确认这一步：没令牌就出计划，令牌不对就拒（**都不执行**）。
    fn confirm_step(
        &mut self,
        spec: &'static CommandSpec,
        args: &Value,
    ) -> Result<Option<Value>, wxlike_cmd::confirmation::ConfirmError> {
        let ctx = self.actor_ctx();
        let token = args
            .get("confirmation_token")
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty());
        let Some(raw) = token else {
            let prepared = self.confirm.prepare(&ctx, spec, args, now())?;
            return Ok(Some(tool_ok(&prepared.to_json())));
        };
        self.confirm.redeem(&ctx, spec, args, raw, now())?;
        Ok(None)
    }

    /// 真正执行：契约校验 → 执行 → ActionResult → 作业账 → 追踪 id。
    fn launch(&mut self, spec: &CommandSpec, args: &Value, env: &contract::Envelope) -> Value {
        // 写命令缺幂等键 / deadline 已过：本地就拒，**不发请求**
        if let Err(e) = contract::build_request(spec, args, env) {
            return tool_failed(spec, &e);
        }
        if let Err(e) = contract::check_deadline(env, contract::now_ms_i64()) {
            return tool_failed(spec, &e);
        }
        self.seq += 1;
        let operation_id = format!("op-{}-{}", self.seq, spec.id);
        let mut frame = match self.exec.run(spec.id, args) {
            Ok(data) => {
                let result = contract::ok_result(spec, data, contract::now_ms());
                self.record_job(spec, &operation_id, &result);
                tool_result(&result)
            }
            Err(message) => tool_failed(spec, &contract::classify(&message)),
        };
        frame["_meta"] = json!({
            "wxlike/requestId": format!("req-{}", self.seq),
            "wxlike/operationId": operation_id,
            "wxlike/traceId": env.trace_id.as_str(),
        });
        frame
    }

    /// 身份上下文：配了闸门用闸门的，否则用本地身份（仍然绑定，不豁免）。
    fn actor_ctx(&self) -> ActorContext {
        match &self.gate {
            Some(gate) => gate.context().clone(),
            None => wxlike_cmd::auth::context_from_parts(LOCAL_ACTOR, LOCAL_SESSION, "conv:*"),
        }
    }

    /// 可用性判定的现场：本进程的通道、当前闸门与策略。
    /// 列表侧用**可信来源**：这里回答的是"这条命令在此进程里能不能做"，
    /// 某一次调用的参数是不是从聊天正文里抠出来的，由 `tools_call` 那关管。
    fn availability_ctx(&self) -> availability::Context<'_> {
        availability::Context {
            channel: CHANNEL,
            provenance: Provenance::Trusted,
            gate: self.gate.as_ref(),
            policy: &self.policy,
        }
    }

    /// 只有长任务进作业账：一次就结束的写命令记进去只会让账变噪音。
    fn record_job(&mut self, spec: &CommandSpec, operation_id: &str, result: &ActionResult) {
        if spec.id != LONG_RUNNING_ACTION {
            return;
        }
        let job = self.jobs.submit(spec.id, operation_id, now());
        let output = contract::result_json(result);
        let _ = self.jobs.finish(&job.id, output, now());
    }

    fn meta_call(&mut self, name: &str, args: &Value, meta: &RequestMetaObject) -> Value {
        match name {
            "im_list_commands" => {
                let q = args.get("query").and_then(Value::as_str).unwrap_or("");
                tool_ok(&catalog_list(q, &self.availability_ctx()))
            }
            "im_inspect" => inspect(&self.exec),
            "im_jobs" => self.jobs_call(args),
            // 兼容旧客户端的统一执行入口。它不再是判定之外的一条路：
            // 解析、校验参数、过同一份 `deny`，与 `tools/call` 完全同源。
            _ => self.meta_execute(args, meta),
        }
    }

    /// `im_execute` 的一整条路：解析 → 大小/契约信封 → 判定 → 确认/执行/台账。
    /// 单独成函数而不是嵌在 `match` 里，是为了让"判定在中间"这件事在缩进上
    /// 也看得出来（同时压住质量闸门的嵌套层数指标）。
    ///
    /// 与 `tools_call` 共用唯一执行面 [`Core::execute_checked`]：兼容入口不得绕过
    /// 确认令牌、`MAX_ARGS_BYTES`、幂等键、deadline 与作业台账（#654 HIGH 4）。
    fn meta_execute(&mut self, args: &Value, meta: &RequestMetaObject) -> Value {
        let (spec, params) = match self.resolve_execute_request(args) {
            Err(frame) => return frame,
            Ok(pair) => pair,
        };
        // 与 tools_call L49 同一道参数上限：meta 工具在 tools_call 里提前 return，
        // 跳过了那道检查，兼容入口必须自己补回，不能借 im_execute 塞超大 JSON。
        if args.to_string().len() > MAX_ARGS_BYTES {
            return tool_err(&format!(
                "arguments too large (limit {MAX_ARGS_BYTES} bytes)"
            ));
        }
        let env = match envelope_of(meta) {
            Ok(env) => env,
            Err(e) => return tool_failed(spec, &e),
        };
        if let Some(denial) = self.deny(spec, &params, meta) {
            return refusal(spec, &denial);
        }
        self.execute_checked(spec, &params, &env)
    }

    /// `im_execute` 的入参解析：把 `{"command","params"}` 变成 `(spec, params)`。
    /// 返回 `Err(Value)` 时那个帧就是最终响应（形状与收敛前一致）。
    fn resolve_execute_request(
        &self,
        args: &Value,
    ) -> Result<(&'static CommandSpec, Value), Value> {
        let Some(cmd) = args.get("command").and_then(Value::as_str) else {
            return Err(tool_err("im_execute 需要 command 参数"));
        };
        let Some(spec) = catalog::get(cmd) else {
            return Err(tool_err(&format!(
                "unknown command {cmd:?}（先 im_list_commands）"
            )));
        };
        let params = args.get("params").cloned().unwrap_or_else(|| json!({}));
        if let Err(e) = catalog::validate_args(spec, &params) {
            return Err(tool_err(&e.to_string()));
        }
        Ok((spec, params))
    }

    /// 作业账：`list` / `get` / `cancel`。取消只改本地账，远端是否停住如实回报。
    fn jobs_call(&mut self, args: &Value) -> Value {
        let action = args.get("action").and_then(Value::as_str).unwrap_or("list");
        let job_id = args.get("job_id").and_then(Value::as_str);
        match (action, job_id) {
            ("list", _) => self.jobs_list(),
            ("get", Some(id)) => self.jobs_get(id),
            ("cancel", Some(id)) => self.jobs_cancel(id),
            ("get" | "cancel", None) => tool_err("im_jobs 的 get/cancel 需要 job_id"),
            (other, _) => tool_err(&format!(
                "unknown im_jobs action {other:?}（list/get/cancel）"
            )),
        }
    }

    fn jobs_list(&self) -> Value {
        let items: Vec<Value> = self.jobs.list().iter().map(|j| j.to_json()).collect();
        tool_ok(&json!({"count": items.len(), "jobs": items}))
    }

    fn jobs_get(&self, id: &str) -> Value {
        match self.jobs.get(id) {
            Some(job) => tool_ok(&job.to_json()),
            None => tool_err(&format!("unknown job {id:?}")),
        }
    }

    fn jobs_cancel(&mut self, id: &str) -> Value {
        match self.jobs.cancel(id, now()) {
            Ok(outcome) => tool_ok(&outcome.to_json()),
            Err(e) => tool_err(&e.to_string()),
        }
    }

    pub(super) fn resources_list(&self) -> Value {
        json!({"resources": [
            {
                "uri": "wxlike://catalog",
                "name": "动作目录",
                "description": "全部命令的 id / 能力 / 参数 / 平台 / 确认要求",
                "mimeType": "application/json",
            },
            {
                "uri": "wxlike://coverage",
                "name": "业务覆盖报告",
                "description": "业务域 → 入口 → 状态（自动 / 宿主能力 / 未做，未做带负责组与 issue）",
                "mimeType": "application/json",
            },
            {
                "uri": "wxlike://policy",
                "name": "当前生效策略",
                "description": "会话白名单与三个能力开关的判定结果（给人看的表格）",
                "mimeType": "text/plain",
            }
        ]})
    }

    pub(super) fn resources_read(&self, uri: &str) -> Result<Value, RpcError> {
        let (text, mime) = match uri {
            "wxlike://catalog" => (
                serde_json::to_string_pretty(&catalog_list("", &self.availability_ctx()))
                    .unwrap_or_default(),
                "application/json",
            ),
            "wxlike://policy" => (wxlike_cmd::policy::render(&self.policy), "text/plain"),
            "wxlike://coverage" => (
                serde_json::to_string_pretty(&wxlike_cmd::domains::report()).unwrap_or_default(),
                "application/json",
            ),
            other => {
                let Some(id) = other.strip_prefix(catalog::ACTION_URI_PREFIX) else {
                    return Err(RpcError::new(
                        code::INVALID_PARAMS,
                        format!("unknown resource {other:?}"),
                    ));
                };
                let spec = catalog::get(id).ok_or_else(|| {
                    RpcError::new(code::INVALID_PARAMS, format!("unknown action {id:?}"))
                })?;
                (
                    serde_json::to_string_pretty(&catalog::schema_of(spec)).unwrap_or_default(),
                    "application/json",
                )
            }
        };
        Ok(json!({"contents": [{"uri": uri, "mimeType": mime, "text": text}]}))
    }
}
