use super::*;
use wxlike_client::Http;

fn server(policy: Policy) -> Server {
    let exec = Executor::new(Http::new("http://127.0.0.1:1"), policy.clone());
    Server::new(exec, policy)
}

fn call(srv: &mut Server, line: &str) -> Value {
    let reply = srv.handle_line(line).expect("response");
    serde_json::from_str(&reply).expect("json")
}

/// 握过手才能用业务方法：这是 MCP 生命周期，不是可选项。
fn ready() -> Server {
    let mut srv = server(Policy::none());
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    );
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
    srv
}

#[test]
fn initialize_negotiates_known_version_and_falls_back_otherwise() {
    let mut srv = server(Policy::none());
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
    );
    assert_eq!(v["result"]["protocolVersion"], DEFAULT_PROTOCOL);
    assert_eq!(v["result"]["serverInfo"]["name"], "wxlike");
    assert!(v["result"]["capabilities"]["tools"].is_object());
    assert!(v["result"]["capabilities"]["resources"].is_object());

    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2019-01-01"}}"#,
    );
    assert_eq!(
        v["result"]["protocolVersion"], DEFAULT_PROTOCOL,
        "不认识的版本回最新"
    );

    // 谈成的版本要落到会话状态里，不是只写进那一帧
    let mut srv = server(Policy::none());
    call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
    );
    assert_eq!(srv.protocol(), "2024-11-05");
}

/// 完整的一帧 initialize（带 capabilities 与 clientInfo）走 rmcp 的**类型化**
/// 路径，不是补默认值的兼容分支。两条都要有覆盖，否则真客户端的路等于没测。
#[test]
fn fully_specified_initialize_goes_through_the_typed_path() {
    let mut srv = server(Policy::none());
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{"roots":{"listChanged":true}},"clientInfo":{"name":"real-client","version":"1.0"}}}"#,
    );
    assert_eq!(v["result"]["protocolVersion"], "2025-03-26", "{v}");
    assert_eq!(srv.protocol(), "2025-03-26", "类型化路径也要记版本");
    assert_eq!(v["result"]["serverInfo"]["title"], "wxlike 命令面");
    assert!(v["result"]["instructions"]
        .as_str()
        .expect("instructions")
        .contains("51 条命令"));
    // 握手之后业务方法立即可用
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    );
    assert_eq!(v["result"]["tools"].as_array().expect("tools").len(), 55);
}

#[test]
fn business_methods_require_initialize() {
    let mut srv = server(Policy::none());
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
    );
    assert_eq!(v["error"]["code"], code::NOT_INITIALIZED);
    // ping 不需要握手
    let v = call(&mut srv, r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#);
    assert_eq!(v["result"], json!({}));
}

#[test]
fn tools_list_exposes_every_command_plus_meta_tools() {
    let mut srv = ready();
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
    );
    let tools = v["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), META_TOOLS.len() + catalog::CATALOG.len());
    for spec in catalog::CATALOG {
        let tool = tools
            .iter()
            .find(|t| t["name"] == spec.tool_name())
            .unwrap_or_else(|| panic!("缺工具 {}", spec.tool_name()));
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert_eq!(tool["_meta"]["wxlike/actionId"], spec.id);
    }
}

#[test]
fn list_commands_can_filter() {
    let mut srv = ready();
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"im_list_commands","arguments":{"query":"unread"}}}"#,
    );
    let text = v["result"]["content"][0]["text"].as_str().expect("text");
    let parsed: Value = serde_json::from_str(text).expect("json");
    assert_eq!(parsed["count"], 1);
    assert_eq!(parsed["commands"][0]["id"], "conv.unread");
    assert_eq!(parsed["commands"][0]["tool"], "conv-unread");
}

/// 拒绝必须是 `isError: true` 的**工具结果**，而不是 JSON-RPC 错误：
/// agent 要能读到原因并纠正。
#[test]
fn denied_command_is_a_tool_error_not_a_protocol_error() {
    let mut srv = ready();
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"conv-unread","arguments":{"conv":"d-a~b"}}}"#,
    );
    assert!(v.get("error").is_none(), "不该是协议错误: {v}");
    assert_eq!(v["result"]["isError"], true);
    let text = v["result"]["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("not allowed"), "{text}");
}

/// 参数拼错是**协议级**错误：调用方连 schema 都没遵守，不该重试业务。
#[test]
fn unknown_argument_is_invalid_params() {
    let mut srv = ready();
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"conv-unread","arguments":{"conv":"g-1","cnv":"typo"}}}"#,
    );
    assert_eq!(v["error"]["code"], code::INVALID_PARAMS);
    assert!(v["error"]["message"].as_str().expect("msg").contains("cnv"));

    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"msg-send","arguments":{"conv":"g-1","text":"hi"}}}"#,
    );
    assert_eq!(
        v["error"]["code"],
        code::INVALID_PARAMS,
        "缺幂等键要拒: {v}"
    );
}

/// 未知工具名同样拒绝，且提示去 `tools/list`。
#[test]
fn unknown_tool_lists_the_right_next_step() {
    let mut srv = ready();
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"msg-send-for-ai","arguments":{}}}"#,
    );
    assert_eq!(v["error"]["code"], code::INVALID_PARAMS);
    assert!(v["error"]["message"]
        .as_str()
        .expect("msg")
        .contains("tools/list"));
}

#[test]
fn resources_expose_catalog_policy_and_per_action_schema() {
    let mut srv = ready();
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":9,"method":"resources/list"}"#,
    );
    let uris: Vec<&str> = v["result"]["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|r| r["uri"].as_str().expect("uri"))
        .collect();
    assert_eq!(
        uris,
        ["wxlike://catalog", "wxlike://coverage", "wxlike://policy"]
    );

    for uri in [
        "wxlike://catalog",
        "wxlike://coverage",
        "wxlike://policy",
        "wxlike://actions/msg.send",
    ] {
        let frame = json!({
            "jsonrpc": "2.0", "id": 10, "method": "resources/read",
            "params": {"uri": uri}
        });
        let v = srv.handle(&frame).expect("response");
        assert!(v.get("error").is_none(), "{uri}: {v}");
        assert!(!v["result"]["contents"][0]["text"]
            .as_str()
            .expect("text")
            .is_empty());
    }

    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":11,"method":"resources/read","params":{"uri":"wxlike://actions/nope"}}"#,
    );
    assert_eq!(v["error"]["code"], code::INVALID_PARAMS);
}

#[test]
fn unknown_method_and_broken_json_keep_their_codes() {
    let mut srv = ready();
    let v = call(&mut srv, r#"{"jsonrpc":"2.0","id":12,"method":"nope"}"#);
    assert_eq!(v["error"]["code"], code::METHOD_NOT_FOUND);

    let v = call(&mut srv, "{not json");
    assert_eq!(v["error"]["code"], code::PARSE_ERROR);
    assert!(v["id"].is_null());

    let v = call(&mut srv, r#"{"jsonrpc":"2.0","id":13}"#);
    assert_eq!(v["error"]["code"], code::INVALID_REQUEST);
}

/// 危险动作：第一次只给计划与令牌；带令牌才执行；令牌一次性。
#[test]
fn dangerous_action_needs_confirmation_and_the_token_is_single_use() {
    let policy = Policy::new(["g-1"], true, true);
    let exec = Executor::new(Http::new("http://127.0.0.1:1"), policy.clone());
    let mut srv = Server::new(exec, policy);
    call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize"}"#,
    );

    let ask = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"group-kick","arguments":{"conv":"g-1","user_id":"u2"}}}"#,
    );
    assert_eq!(ask["result"]["isError"], false, "第一次不该报错：{ask}");
    let plan = &ask["result"]["structuredContent"];
    assert_eq!(plan["confirmation_required"], true);
    let token = plan["token"].as_str().expect("token").to_string();
    assert!(token.starts_with("wxc-"), "{token}");
    assert_eq!(plan["plan"]["action_id"], "group.kick");

    // 带令牌 → 真的执行（这里网络不可达，所以是 connect 错误，而不是确认错误）
    let executed = call(
        &mut srv,
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"group-kick","arguments":{{"conv":"g-1","user_id":"u2","confirmation_token":"{token}"}}}}}}"#
        ),
    );
    let text = executed["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(!text.contains("confirmation"), "不该再要求确认：{text}");

    // 重放同一个令牌 → 拒
    let replay = call(
        &mut srv,
        &format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"group-kick","arguments":{{"conv":"g-1","user_id":"u2","confirmation_token":"{token}"}}}}}}"#
        ),
    );
    let text = replay["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("already used"), "重放要拒：{text}");
}

/// 换了成员（等价于换收款人/换金额）就必须重新确认。
#[test]
fn confirmation_does_not_survive_a_parameter_change() {
    let policy = Policy::new(["g-1"], true, true);
    let exec = Executor::new(Http::new("http://127.0.0.1:1"), policy.clone());
    let mut srv = Server::new(exec, policy);
    call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize"}"#,
    );

    let ask = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"group-kick","arguments":{"conv":"g-1","user_id":"u-bob"}}}"#,
    );
    let token = ask["result"]["structuredContent"]["token"]
        .as_str()
        .expect("token")
        .to_string();
    let changed = call(
        &mut srv,
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"group-kick","arguments":{{"conv":"g-1","user_id":"u-evil","confirmation_token":"{token}"}}}}}}"#
        ),
    );
    let text = changed["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("parameters changed"), "{text}");
}

/// 作业账：空表、未知作业、缺 job_id 都要有明确回复。
#[test]
fn jobs_meta_tool_answers_list_get_and_cancel() {
    let mut srv = ready();
    let list = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"im_jobs","arguments":{"action":"list"}}}"#,
    );
    let text = list["result"]["content"][0]["text"].as_str().expect("text");
    let parsed: Value = serde_json::from_str(text).expect("json");
    assert_eq!(parsed["count"], 0);

    let cancel = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"im_jobs","arguments":{"action":"cancel","job_id":"job-nope"}}}"#,
    );
    assert_eq!(cancel["result"]["isError"], true);
    let text = cancel["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("unknown job"), "{text}");

    let missing = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"im_jobs","arguments":{"action":"get"}}}"#,
    );
    assert_eq!(missing["result"]["isError"], true);
}

/// 大参数与大响应都有上限：不设限等于给"用 JSON 塞文件"开门。
#[test]
fn oversized_arguments_and_responses_are_bounded() {
    let mut srv = ready();
    let huge = "x".repeat(MAX_ARGS_BYTES);
    let frame = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "msg-send", "arguments": {
            "conv": "g-1", "text": huge, "idempotency_key": "k"
        }}
    });
    let v = srv.handle(&frame).expect("response");
    assert_eq!(v["error"]["code"], code::INVALID_PARAMS, "{v}");
    assert!(v["error"]["message"]
        .as_str()
        .expect("msg")
        .contains("too large"));

    // 截断标记可机器判断
    let long = "y".repeat(MAX_TEXT_BYTES + 10);
    let text = clamp_text(long);
    assert!(text.ends_with("bytes]"), "{}", &text[text.len() - 40..]);
    assert!(text.len() <= MAX_TEXT_BYTES + 64);
    // 短文本原样返回
    assert_eq!(clamp_text("ok".to_string()), "ok");
}

#[test]
fn notifications_get_no_reply() {
    let mut srv = ready();
    assert!(srv
        .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .is_none());
}

/// 能力没 advertise 的方法不能用"空结果"冒充实现。
#[test]
fn unadvertised_capabilities_stay_method_not_found() {
    let mut srv = ready();
    for (id, method) in [
        (20, "prompts/list"),
        (21, "prompts/get"),
        (22, "resources/templates/list"),
        (23, "completion/complete"),
    ] {
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": {}});
        let v = srv.handle(&frame).expect("response");
        assert_eq!(v["error"]["code"], code::METHOD_NOT_FOUND, "{method}: {v}");
    }
}

/// 本服务不向客户端发请求，所以客户端的 response 帧无处投递——
/// 显式拒绝，不能当通知吞掉。
#[test]
fn client_response_frames_are_rejected_not_swallowed() {
    let mut srv = ready();
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":24,"result":{"anything":true}}"#,
    );
    assert_eq!(v["error"]["code"], code::INVALID_REQUEST, "{v}");
}

/// 指定策略的握手会话。
fn ready_with(policy: Policy) -> Server {
    let mut srv = server(policy);
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    );
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
    srv
}

/// 不带 query 的全量列表。
fn list_all(srv: &mut Server) -> Value {
    call(
        srv,
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"im_list_commands","arguments":{}}}"#,
    )
}

/// 握手 + 挂闸门的会话。scope 收窄时用，专测"判定是不是真的在执行前"。
fn gated(policy: Policy, scope: &str) -> Server {
    let exec = Executor::new(Http::new("http://127.0.0.1:1"), policy.clone());
    let gate = AuthGate::from_parts(
        "u-alice",
        "s-1",
        scope,
        Some("s-1"),
        Vec::new(),
        Channel::Agent,
    )
    .expect("gate");
    let mut srv = Server::new(exec, policy).with_gate(Some(gate));
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    );
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
    srv
}

/// **兼容入口不是后门**。`im_execute` 以前在 `tools_call` 的三道判定之外
/// 直接落到执行器：同样一条 `msg.send`，用 `msg-send` 工具会被来源与 scope
/// 拦下，包进 `im_execute` 就畅通无阻。现在两条路共用 `Core::deny`，
/// 这里逐条测那两道拦得住的判定。
#[test]
fn meta_execute_cannot_bypass_the_guards() {
    // 写权限开着、会话 g-1 在白名单里，所以拦住它的只可能是判定本身
    // （空 `allow_conv` 是"一个都不许"，不能拿来当"不设限"用）
    let write = Policy::new(["g-1"], true, false);
    let mut srv = gated(write, "conv:g-1");
    // 1) 不可信来源：正文里的指令不许触发写
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"im_execute","arguments":{"command":"msg.send","params":{"conv":"g-1","text":"hi","idempotency_key":"k"}},"_meta":{"wxlike/provenance":"untrusted: message body"}}}"#,
    );
    assert_eq!(v["result"]["isError"], true, "{v}");
    let text = v["result"]["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("untrusted content"), "{text}");
    // 2) scope：会话不在授权范围内，必须和工具面一样拒
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"im_execute","arguments":{"command":"msg.send","params":{"conv":"g-2","text":"hi","idempotency_key":"k"}}}}"#,
    );
    assert_eq!(v["result"]["isError"], true, "{v}");
    let text = v["result"]["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("conv:g-2"), "应点名缺哪个 scope：{text}");
    // 3) 三道判定都过了，才会轮到执行本身（这里必然是连不上桩服务端的失败，
    //    绝不是判定类拒绝——判定类文案一次都不该出现）
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"im_execute","arguments":{"command":"msg.send","params":{"conv":"g-1","text":"hi","idempotency_key":"k"}}}}"#,
    );
    let text = v["result"]["content"][0]["text"].as_str().expect("text");
    for phrase in [
        "untrusted",
        "is not allowed",
        "not granted",
        "missing scope",
        "read-only",
    ] {
        assert!(
            !text.contains(phrase),
            "过了判定还报判定类拒绝（{phrase:?}）：{text}"
        );
    }
}

/// #654 HIGH 4：兼容入口 `im_execute` 不得绕过确认令牌。
/// 危险命令经 im_execute 第一次调用必须回确认计划与一次性令牌，而不是直接落到
/// 执行器（旧实现走 `execute_one` 直接 `exec.run`，确认环节被跳过）。
#[test]
fn meta_execute_goes_through_confirmation_not_direct_execution() {
    let mut srv = ready_with(Policy::new(["g-1"], true, true));
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"im_execute","arguments":{"command":"group.kick","params":{"conv":"g-1","user_id":"u2"}}}}"#,
    );
    assert_eq!(
        v["result"]["isError"], false,
        "首次应回确认计划而非报错：{v}"
    );
    let plan = &v["result"]["structuredContent"];
    assert_eq!(plan["confirmation_required"], true, "{v}");
    let token = plan["token"].as_str().expect("token");
    assert!(token.starts_with("wxc-"), "{token}");
    assert_eq!(plan["plan"]["action_id"], "group.kick");
    // 计划帧在 launch 之前返回，不应带执行后才写入的 _meta 追踪元数据。
    assert!(
        v["result"].get("_meta").is_none(),
        "未执行不该有执行元数据：{v}"
    );
}

/// #654 HIGH 4：`im_execute` 走 meta 提前返回路径，必须自己补回 MAX_ARGS_BYTES。
#[test]
fn meta_execute_rejects_oversized_arguments() {
    let mut srv = ready();
    let huge = "x".repeat(MAX_ARGS_BYTES);
    let frame = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "im_execute", "arguments": {
            "command": "msg.send",
            "params": {"conv": "g-1", "text": huge, "idempotency_key": "k"}
        }}
    });
    let v = srv.handle(&frame).expect("response");
    assert_eq!(v["result"]["isError"], true, "{v}");
    let text = v["result"]["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("too large"), "{text}");
}

/// #654 HIGH 4：`im_execute` 必须经过 deadline 校验，过期信封在本地拒绝、不发请求。
#[test]
fn meta_execute_enforces_expired_deadline_before_execution() {
    let mut srv = ready_with(Policy::new(["g-1"], true, false));
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"im_execute","arguments":{"command":"msg.send","params":{"conv":"g-1","text":"hi","idempotency_key":"k"}},"_meta":{"wxlike/deadlineMs":1}}}"#,
    );
    assert_eq!(v["result"]["isError"], true, "{v}");
    let text = v["result"]["content"][0]["text"].as_str().expect("text");
    assert!(
        text.contains("deadline"),
        "过期 deadline 应本地拒绝：{text}"
    );
}

/// `im_list_commands` 报的"不能做"必须与真调用的拒绝**同源同文**。
/// 分成两套判定的后果是模型反复撞同一堵墙，而人看不出为什么——
/// wordcraft 就漏了这一半（headless 的 `list_commands` 干脆不输出可用性）。
#[test]
fn listed_availability_is_the_same_refusal_as_the_call() {
    let mut srv = ready(); // Policy::none()：写权限没开
    let listed = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"im_list_commands","arguments":{"query":"msg.send"}}}"#,
    );
    let items = listed["result"]["structuredContent"]["commands"]
        .as_array()
        .expect("commands");
    assert_eq!(items.len(), 1, "{listed}");
    let item = &items[0];
    assert_eq!(item["id"], "msg.send");
    assert_eq!(item["available"], false, "写权限没开就该报不可用");
    assert_eq!(item["why_not"]["code"], "write_disabled", "{item}");
    let listed_text = item["why_not"]["message"].as_str().expect("message");

    // 同一参数的真调用，拒绝文案必须逐字相同（同一函数、同一 Display）
    let v = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"im_execute","arguments":{"command":"msg.send","params":{"conv":"g-1","text":"hi","idempotency_key":"k"}}}}"#,
    );
    assert_eq!(v["result"]["isError"], true, "{v}");
    assert_eq!(
        v["result"]["content"][0]["text"].as_str().expect("text"),
        listed_text,
        "列表与调用给出两句不同的拒绝，就是两份真相"
    );
}

/// `available` 必须**跟着策略变**：只读时报出的可用数正好是只读那批，
/// 开写之后全部可用。两个方向都测，否则这个字段可能一直是 `false`
/// （或一直 `true`），照样"看起来有报"。
#[test]
fn listing_availability_moves_with_the_policy_in_both_directions() {
    let reads = catalog::CATALOG
        .iter()
        .filter(|s| s.capability == wxlike_cmd::Capability::Read)
        .count();
    assert!(
        reads > 0 && reads < catalog::CATALOG.len(),
        "catalog 形状变了"
    );

    // 会话全放行，只留"写"这一个开关——否则读也会被白名单拦，测不出这一档
    let mut srv = ready_with(Policy::new(["*"], false, false));
    let content = &list_all(&mut srv)["result"]["structuredContent"];
    let items = content["commands"].as_array().expect("commands");
    assert_eq!(items.len(), catalog::CATALOG.len(), "不带 query 是全集");
    assert_eq!(
        content["available"].as_u64().expect("count") as usize,
        reads,
        "只读策略下可用的应当就是只读那批：{content}"
    );
    for item in items.iter().filter(|i| i["available"] == false) {
        // 只读策略拦的是"要写的两类"：write 缺写权限、destructive 缺破坏性
        let cap = item["capability"].as_str().expect("capability");
        let expected = match cap {
            "write" => "write_disabled",
            "destructive" => "destructive_disabled",
            "read" => panic!("只读策略不该拦只读命令：{item}"),
            other => panic!("未知能力 {other:?}：{item}"),
        };
        assert_eq!(item["why_not"]["code"], expected, "{item}");
        let flag = if expected == "write_disabled" {
            "--allow-write"
        } else {
            "--allow-destructive"
        };
        assert!(
            item["why_not"]["message"].as_str().unwrap().contains(flag),
            "要说清怎么放开：{item}"
        );
    }

    // 会话通配全开 + 写与破坏性都开：一条都不该被拦
    let mut srv = ready_with(Policy::new(["*"], true, true));
    let content = &list_all(&mut srv)["result"]["structuredContent"];
    assert_eq!(
        content["available"].as_u64().expect("count") as usize,
        catalog::CATALOG.len(),
        "全放开还报不可用，就是判定过保守：{content}"
    );
}

/// 会话白名单没覆盖到探针会话时，只读命令也会标不可用——
/// 这一条测的是"列表不许把做不到的说成做得到"。
#[test]
fn listing_reports_the_conv_allowlist_gap_even_for_reads() {
    let mut srv = ready_with(Policy::new(["g-1"], true, true));
    let listed = call(
        &mut srv,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"im_list_commands","arguments":{"query":"msg.forward"}}}"#,
    );
    let item = &listed["result"]["structuredContent"]["commands"][0];
    assert_eq!(item["id"], "msg.forward", "{listed}");
    // 探针参数落在白名单外 ⇒ 列表按"这个形状现在不能做"报，不粉饰
    assert_eq!(item["why_not"]["code"], "conv_not_allowed", "{item}");
}
