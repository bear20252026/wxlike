//! 工具目录与执行帧构造：一条命令一个工具 + 四个元工具的 JSON 形状。

use super::*;

/// `im_execute` 的执行段：判定已经在外层做过，这里只剩"跑 + 包结果"。
pub(super) fn execute_one(exec: &Executor, spec: &CommandSpec, params: &Value) -> Value {
    match exec.run(spec.id, params) {
        Ok(data) => tool_result(&contract::ok_result(spec, data, contract::now_ms())),
        Err(message) => tool_failed(spec, &contract::classify(&message)),
    }
}

/// 一条拒绝的**外形**映射，与三道判定收敛前逐字一致：
///
/// * 参数来源不可信、本地策略（写/破坏性没开、会话不在白名单）这两类，原来
///   就是从 `guard_provenance` / `Executor.run` 里以 contract-v1 失败结果出去
///   的，业务面看得见 `status`，所以继续走 `tool_failed`；
/// * 通道与 scope 原来就是工具错误（改配置或换 token 即可重试），继续 `tool_err`。
///
/// 收敛的是**判断**，不是响应形状——形状一变就会把 contract-v1 的既有断言
/// 一起卷进来，那种改法该单独走一次基线变更。
pub(super) fn refusal(spec: &CommandSpec, denial: &availability::Denial) -> Value {
    const RESULT_SHAPED: [&str; 6] = [
        "untrusted_content",
        "read_only",
        "write_disabled",
        "destructive_disabled",
        "conv_not_allowed",
        "missing_conv",
    ];
    if RESULT_SHAPED.contains(&denial.code) {
        return tool_failed(spec, &contract::classify(&denial.message));
    }
    tool_err(&denial.message)
}

pub(super) fn inspect(exec: &Executor) -> Value {
    let mut out = serde_json::Map::new();
    for id in ["me.info", "conv.list"] {
        match exec.run(id, &json!({})) {
            Ok(v) => {
                out.insert(id.to_string(), v);
            }
            Err(e) => return tool_err(&format!("{id}: {e}")),
        }
    }
    tool_ok(&Value::Object(out))
}

pub(super) fn catalog_list(query: &str, ctx: &availability::Context<'_>) -> Value {
    let items: Vec<Value> = catalog::search(query)
        .into_iter()
        .map(|s| {
            // 可用性由 `wxlike_cmd::availability` 判定，与执行路径同一个函数、
            // 与 `wxlike policy` 同一组探针参数。这里不加任何本地推断。
            let denial = availability::why_not(s, &availability::probe_params(s), ctx);
            json!({
                "id": s.id,
                "action_id": s.action_id(),
                "tool": s.tool_name(),
                "summary": s.summary,
                "params": s.params,
                "capability": s.capability.as_str(),
                "scope": s.scope.as_str(),
                "confirmation": s.confirmation.as_str(),
                "idempotency": if s.idempotency.is_required() { "required" } else { "none" },
                "platforms": s.platforms.names(),
                "host": s.host.as_str(),
                "available": denial.is_none(),
                "why_not": denial.map(|d| json!({ "code": d.code, "message": d.message })),
            })
        })
        .collect();
    let available = items
        .iter()
        .filter(|i| i["available"] == Value::Bool(true))
        .count();
    json!({ "count": items.len(), "available": available, "commands": items })
}

/// 工具面的**唯一出处**：四个元工具在前，然后按 catalog 顺序一条命令一个工具。
/// `tools_dump`（诊断）与 rmcp 的 `tools/list` 都从这里取，两条通道不会分叉。
pub(super) fn tool_definitions() -> Vec<Value> {
    let mut tools: Vec<Value> = META_TOOLS.iter().map(|name| meta_tool(name)).collect();
    tools.extend(catalog::CATALOG.iter().map(catalog::tool_definition));
    tools
}

pub(super) fn meta_tool(name: &str) -> Value {
    match name {
        "im_list_commands" => list_commands_tool(),
        "im_inspect" => inspect_tool(),
        "im_jobs" => jobs_tool(),
        _ => execute_tool(),
    }
}

pub(super) fn list_commands_tool() -> Value {
    let input_schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {"query": {"type": "string", "description": "按 id 或说明过滤，空=全部"}}
    });
    json!({
            "name": "im_list_commands",
            "description": "列出可用的 IM 命令（id / 工具名 / 参数 / 能力 / scope）。先用它发现能力，再按工具名调用。",
            "inputSchema": input_schema,
            "annotations": {"readOnlyHint": true, "destructiveHint": false}
    })
}

pub(super) fn inspect_tool() -> Value {
    json!({
            "name": "im_inspect",
            "description": "不用截图就能自查：我是谁、我有哪些会话、各自未读多少。",
            "inputSchema": {"type": "object", "additionalProperties": false, "properties": {}},
            "annotations": {"readOnlyHint": true, "destructiveHint": false}
    })
}

pub(super) fn jobs_tool() -> Value {
    let action = json!({
        "type": "string",
        "enum": ["list", "get", "cancel"],
        "description": "默认 list"
    });
    let job_id = json!({"type": "string", "description": "get/cancel 必填"});
    let mut properties = serde_json::Map::new();
    properties.insert("action".into(), action);
    properties.insert("job_id".into(), job_id);
    json!({
        "name": "im_jobs",
        "description": "长任务账：list 看全部、get 看单个、cancel 请求取消（远端是否停住会如实回报）。",
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "properties": properties
        },
        "annotations": {"readOnlyHint": false, "destructiveHint": false}
    })
}

pub(super) fn execute_tool() -> Value {
    let mut properties = serde_json::Map::new();
    properties.insert(
        "command".into(),
        json!({"type": "string", "description": "im_list_commands 给出的 id"}),
    );
    properties.insert(
        "params".into(),
        json!({"type": "object", "description": "该命令的参数对象"}),
    );
    json!({
            "name": "im_execute",
            "description": "【兼容入口，建议改用按命令生成的工具】执行一条 IM 命令；参数同样按 catalog 校验。",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["command"],
                "properties": properties
            },
            "annotations": {"readOnlyHint": false, "destructiveHint": true}
    })
}

pub(super) fn tool_ok(value: &Value) -> Value {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    json!({
        "content": [{"type": "text", "text": clamp_text(text)}],
        "structuredContent": value,
        "isError": false
    })
}

/// 业务结果：`structuredContent` 是 contract-v1 的 `ActionResult`
/// （`action_id` + `status` + `data|error` + `completed_at_ms`），
/// `isError` 与 `status` 同源——不会出现"UI 说失败、MCP 说成功"。
pub(super) fn tool_result(result: &ActionResult) -> Value {
    let json = contract::result_json(result);
    let text = match &result.outcome {
        wxlike_types::ActionOutcome::Ok { data } => {
            serde_json::to_string_pretty(data).unwrap_or_default()
        }
        wxlike_types::ActionOutcome::Empty => "（空结果）".to_string(),
        wxlike_types::ActionOutcome::Failed { error } => error.message().to_string(),
    };
    json!({
        "content": [{"type": "text", "text": clamp_text(text)}],
        "structuredContent": json,
        "isError": !result.is_ok()
    })
}

/// 失败结果：同样带 `ActionResult`，agent 能直接读 `error.code` 决定下一步。
pub(super) fn tool_failed(spec: &CommandSpec, error: &DomainError) -> Value {
    tool_result(&contract::failed_result(
        spec,
        error.clone(),
        contract::now_ms(),
    ))
}

pub(super) fn tool_err(message: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": message}],
        "isError": true
    })
}

