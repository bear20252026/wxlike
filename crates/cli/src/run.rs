//! 执行与输出：**退出码是契约**，脚本靠它分支。
//!
//! | 码 | 含义 | 典型原因 |
//! |----|------|----------|
//! | 0 | 成功 | |
//! | 2 | 用法/配置错误 | 参数拼错、缺 token、未知命令 |
//! | 3 | 权限拒绝 | 会话不在白名单、没开 `--allow-write` |
//! | 4 | 命令不存在 | catalog 里没有这个 id |
//! | 5 | 执行失败 | 服务端返回错误、本地文件读不到 |
//! | 6 | 网络/超时 | 连不上服务端 |
//! | 7 | 待确认 | 危险动作没带 `--confirm`（此时只打印计划，不执行） |
//!
//! 退出码由 `DomainError` 的分类派生（`contract::classify`）：
//! `invalid_argument`→2、`unauthorized`/`forbidden`→3、`not_found`→4、
//! `timeout`/`unavailable`→6，其余→5。这样 CLI、MCP `isError` 与 UI 的
//! 错误码三者同源，不会出现"CLI 说没权限、UI 说参数错"。
//!
//! 3 与 5 必须分开：脚本遇到"没权限"要人改配置，遇到"业务失败"要重试或报障。

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{json, Value};

use wxlike_client::execute::Executor;
use wxlike_client::Http;
use wxlike_cmd::auth::{guard_channel, AuthGate, Channel, Provenance, ScopeSet};
use wxlike_cmd::catalog::{self, CommandSpec};
use wxlike_cmd::contract;
use wxlike_cmd::policy::Policy;
use wxlike_types::{ActionResult, DomainError};

use crate::args::{Command, Invocation, Options};

pub const EXIT_OK: u8 = 0;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_DENIED: u8 = 3;
pub const EXIT_UNKNOWN: u8 = 4;
pub const EXIT_FAILED: u8 = 5;
pub const EXIT_NETWORK: u8 = 6;
pub const EXIT_CONFIRMATION_REQUIRED: u8 = 7;

/// `media.upload.part` 经 stdin 读分片的流式字节上限：超限 fail-closed，
/// 不把整条管道无界读进内存（与 client 侧本地文件上限同量级）。
const MAX_STDIN_PART_BYTES: u64 = 64 * 1024 * 1024;

/// 执行一次调用，返回退出码。
pub fn execute(inv: Invocation) -> ExitCode {
    ExitCode::from(run(inv))
}

fn run(inv: Invocation) -> u8 {
    let policy = build_policy(&inv.options);
    let Invocation { options, command } = inv;
    // `--file` 是 media.upload.part 专属的字节源 flag：其他命令收到必须明确报错，
    // 不能静默忽略（否则用户以为文件被读了，实际什么都没发生）。
    // 解析期它是合法全局 flag（未知 flag 仍在 args.rs 解析期报错），适用性在这里判。
    if options.file.is_some()
        && !matches!(
            &command,
            Command::Invoke { spec, .. } if spec.id == "media.upload.part"
        )
    {
        eprintln!("--file 仅支持 media.upload.part（分片字节源）；该命令不支持 --file");
        return EXIT_USAGE;
    }
    match command {
        Command::Help(domain) => {
            print!("{}", catalog::cli_help(domain.as_deref()));
            EXIT_OK
        }
        Command::List(query) => {
            print_list(&query, options.json);
            EXIT_OK
        }
        Command::Policy => {
            print!("{}", wxlike_cmd::policy::render(&policy));
            EXIT_OK
        }
        Command::Auth => auth_report(&options, &policy),
        Command::Doctor => doctor(&options, &policy),
        Command::Coverage => {
            if options.json {
                emit(&wxlike_cmd::domains::report(), true);
            } else {
                print!("{}", wxlike_cmd::domains::render());
            }
            EXIT_OK
        }
        Command::Inspect => with_executor(&options, &policy).map_or_else(
            |code| code,
            |exec| inspect(&exec, options.json, options.token.as_deref()),
        ),
        // `run --cmd` 不再走独立旁路：逐条并入 invoke_command 同一套流水线
        // （AuthGate / scope / 确认令牌含 HumanOnly / 契约超时与幂等）。
        Command::Run(cmds) => run_commands(&options, &policy, &cmds),
        Command::Invoke { spec, params } => invoke_command(&options, &policy, spec, &params),
    }
}

/// 环境变量打底 → 命令行开关 → `--read-only` 钳制。三层的顺序是刻意的：
/// 命令行只能更严（只读）或更宽（显式开写），不会因为漏传而意外收窄。
fn build_policy(options: &Options) -> Policy {
    let mut p = Policy::from_env();
    p.extend_convs(options.allow_conv.iter().cloned());
    if options.allow_write || options.allow_destructive {
        p.grant_write();
    }
    if options.allow_destructive {
        p.grant_destructive();
    }
    if options.read_only {
        p.force_read_only();
    }
    p
}

/// 一条业务命令的执行路径：闸门 → 执行器 → 输出。
fn invoke_command(options: &Options, policy: &Policy, spec: &CommandSpec, params: &Value) -> u8 {
    // `--file` flag 先并入参数对象（flag 覆盖 `--param file=` / `--param data_base64=`），
    // 这样 dry-run 计划与真实执行看到的是同一份参数。
    let merged = apply_file_flag(params, options.file.as_deref());
    let params = &merged;
    if options.dry_run {
        return emit_plan(spec, params, options.json, "dry_run");
    }
    // media.upload.part：把 stdin / `file=-` 字节源在进契约层与执行器前归一成
    // data_base64（file 真实路径保留给 handler 读）。缺源在本地以用法错误退出，不挂起。
    let prepared: Option<Value> = if spec.id == "media.upload.part" {
        match prepare_media_part(params) {
            Ok(p) => Some(p),
            Err(code) => return code,
        }
    } else {
        None
    };
    let params: &Value = prepared.as_ref().unwrap_or(params);
    let gate = match build_gate(options) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("{e}");
            return EXIT_USAGE;
        }
    };
    let env = match contract::Envelope::from_raw(
        options.trace_id.as_deref(),
        options.entry_id.as_deref(),
        options.deadline_ms,
    ) {
        Ok(env) => env,
        Err(e) => return fail_contract(spec, &e, options.json),
    };
    let exec = match with_executor(options, policy) {
        Ok(exec) => exec,
        Err(code) => return code,
    };
    invoke(
        &exec,
        spec,
        params,
        options.json,
        gate.as_ref(),
        options.confirm,
        &env,
        options.token.as_deref(),
    )
}

/// 打印"将要发生什么"。
///
/// `mode = "dry_run"` → 退出 0（这是用户主动要的计划）；
/// `mode = "confirmation_required"` → 退出 7（脚本据此知道要人确认）。
fn emit_plan(spec: &CommandSpec, params: &Value, json_out: bool, mode: &str) -> u8 {
    let plan = wxlike_cmd::confirmation::plan(spec, params);
    let (domain, verb) = spec.cli_path();
    let payload = json!({
        "mode": mode,
        "confirmation_required": spec.confirmation.needs_plan_step(),
        "confirmation": spec.confirmation.as_str(),
        "capability": spec.capability.as_str(),
        "plan": plan.to_json(),
        "hint": if mode == "dry_run" {
            format!("只出计划，未执行。确认无误后去掉 --dry-run：wxlike {domain} {verb} ...")
        } else {
            format!("确认无误后加 --confirm 重新执行：wxlike {domain} {verb} --confirm ...")
        },
    });
    emit(&payload, json_out);
    if mode == "dry_run" {
        EXIT_OK
    } else {
        EXIT_CONFIRMATION_REQUIRED
    }
}

/// `wxlike doctor`：本机诊断。**不联网**——诊断本身不该制造故障。
fn doctor(options: &Options, policy: &Policy) -> u8 {
    let report = doctor_report(options, policy);
    emit(&report, options.json);
    if report["problems"].as_array().is_some_and(|p| !p.is_empty()) {
        return 1;
    }
    EXIT_OK
}

fn doctor_report(options: &Options, policy: &Policy) -> Value {
    let mut problems: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    if options.token.is_none() && std::env::var("WXLIKE_TOKEN").is_err() {
        warnings.push("没有 token：执行类命令会被服务端拒绝".into());
    }
    if policy.conv_patterns().is_empty() {
        warnings.push("会话白名单为空：所有会话类命令都会被拒".into());
    }
    let scope = options
        .scope
        .clone()
        .or_else(|| std::env::var("WXLIKE_SCOPE").ok());
    let invalid: Vec<String> = scope
        .as_deref()
        .map(|s| wxlike_cmd::auth::ScopeSet::parse(s).invalid().to_vec())
        .unwrap_or_default();
    if !invalid.is_empty() {
        problems.push(format!("--scope 里有无法解析的条目：{invalid:?}"));
    }
    let server = options
        .server
        .clone()
        .or_else(|| std::env::var("WXLIKE_SERVER").ok())
        .unwrap_or_else(|| "http://127.0.0.1:8099".to_string());
    json!({
        "report": "wxlike-cli doctor",
        "version": env!("CARGO_PKG_VERSION"),
        "server": server,
        "token": if options.token.is_some() || std::env::var("WXLIKE_TOKEN").is_ok() {
            "已配置"
        } else {
            "未配置"
        },
        "policy": {
            "convs": policy.conv_patterns(),
            "write": policy.allow_write(),
            "destructive": policy.allow_destructive(),
        },
        "scope": scope.unwrap_or_else(|| "（未配置，仅按本地策略）".to_string()),
        "catalog": {
            "commands": wxlike_cmd::catalog::CATALOG.len(),
            "note": "MCP 侧另有元工具（list/execute/inspect/jobs），由 wxlike-mcp 自己报",
        },
        "coverage": wxlike_cmd::domains::summary(),
        "protocol": {
            "mcp_versions": ["2025-06-18", "2025-03-26", "2024-11-05"],
        },
        "warnings": warnings,
        "problems": problems,
    })
}

/// 会话/scope 闸门。没配 `--scope` 就不挂：本地单用户场景由 `policy` 负责，
/// 远程调用必须配（否则等于把"谁能做什么"全交给服务端一次判定）。
fn build_gate(options: &Options) -> Result<Option<AuthGate>, String> {
    let Some(scope) = &options.scope else {
        return Ok(None);
    };
    if !ScopeSet::parse(scope).invalid().is_empty() {
        return Err(format!("--scope 里有无法解析的条目：{scope}"));
    }
    if options.actor.trim().is_empty() {
        return Err("--scope 需要 --actor（身份不能为空）".to_string());
    }
    let session = options
        .session_id
        .clone()
        .ok_or_else(|| "--scope 需要配合 --session-id（会话必须绑定）".to_string())?;
    AuthGate::from_parts(
        &options.actor,
        &session,
        scope,
        Some(&session),
        options.origin_allow.clone(),
        // CLI 算有人守着：`--confirm` 是人敲下去的那一下（`args.rs:75`）。
        // 这只对"人坐在终端前"这个前提成立；若把 CLI 接到无人值守的编排里，
        // 那条编排就同时握着 `--confirm`，HumanOnly 拦不住它——那种用法请走
        // `wxlike-mcp`（进程身份写死为 Agent），别用 CLI 冒充人。
        wxlike_cmd::auth::Channel::Human,
    )
    .map(Some)
    .map_err(|e| e.to_string())
}

/// `wxlike auth`：把"我是谁、我能在哪些资源上做什么"一次说清。
fn auth_report(options: &Options, policy: &Policy) -> u8 {
    match build_gate(options) {
        Ok(Some(gate)) => {
            print!("{}", gate.render(policy));
            EXIT_OK
        }
        Ok(None) => {
            eprintln!("未配置 --scope（也没有 WXLIKE_SCOPE）：只按本地策略判定");
            eprintln!("示例：wxlike auth --scope 'conv:g-* media:*' --session-id s-1");
            EXIT_USAGE
        }
        Err(e) => {
            eprintln!("{e}");
            EXIT_USAGE
        }
    }
}

/// 执行类命令必须先有服务端地址与 token。
fn with_executor(options: &Options, policy: &Policy) -> Result<Executor, u8> {
    // 环境变量未设置是正常的缺省路径（不是被吞掉的错误）。
    let token = options
        .token
        .clone()
        .or_else(|| std::env::var("WXLIKE_TOKEN").ok());
    let Some(token) = token else {
        eprintln!("缺少 token：--token 或 WXLIKE_TOKEN");
        return Err(EXIT_USAGE);
    };
    // 命令行明文 token 安全告警：确认拿到 token 后、进入执行器前提示一次
    // （`run --cmd` 多条命令会反复进入本函数，由 once 守卫去重）。
    let token_source = if options.token.is_some() {
        TokenSource::Cli
    } else {
        TokenSource::Env
    };
    if let Some(message) = cli_token_warning(token_source) {
        warn_cli_token_once(message);
    }
    let server = options
        .server
        .clone()
        .or_else(|| std::env::var("WXLIKE_SERVER").ok())
        .unwrap_or_else(|| "http://127.0.0.1:8099".to_string());
    // 非回环明文 HTTP 默认 fail-closed：token 明文可被窃听/篡改；只有显式
    // `--allow-insecure-http` 才放行，绝不在无开关时静默允许。
    ensure_plaintext_http_allowed(&server, options.allow_insecure_http)?;
    let mut http = Http::new(server);
    http.token = Some(token);
    // 读根白名单随 Http 带到 handler（Http::with_command 会 clone 保留）。
    http.file_roots = collect_file_roots(options);
    Ok(Executor::new(http, policy.clone()))
}

/// 合并 `--file-root`（可重复）与 `WXLIKE_FILE_ROOT`（逗号分隔）为读根列表。
/// 空列表 = client 侧默认拒绝一切本地文件读取（fail-closed），不静默放开。
fn collect_file_roots(options: &Options) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = options
        .file_roots
        .iter()
        .map(|s| PathBuf::from(s.as_str()))
        .collect();
    if let Ok(env_roots) = std::env::var("WXLIKE_FILE_ROOT") {
        roots.extend(
            env_roots
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
        );
    }
    roots
}

/// token 来源：命令行明文 `--token`（会进进程列表/历史）或 `WXLIKE_TOKEN` 环境变量。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenSource {
    /// 来自 `--token` 命令行参数。
    Cli,
    /// 来自 `WXLIKE_TOKEN` 环境变量。
    Env,
}

/// 仅当 token 来自命令行明文时返回安全告警文案；环境变量来源不告警。
/// 纯函数便于单测；文案固定，绝不包含 token 本身。
fn cli_token_warning(source: TokenSource) -> Option<&'static str> {
    match source {
        TokenSource::Cli => Some(
            "安全提示：--token 明文会出现在进程列表（如 ps）与 shell 历史中，\
             建议改用 WXLIKE_TOKEN 环境变量；本提示不会打印 token 本身。",
        ),
        TokenSource::Env => None,
    }
}

/// 进程内只告警一次：`run --cmd` 多条命令会反复进入 [`with_executor`]，
/// 不能每条都刷屏。`compare_exchange` 失败说明已告警过，属预期去重而非吞错。
static CLI_TOKEN_WARNING_SHOWN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn warn_cli_token_once(message: &'static str) {
    if CLI_TOKEN_WARNING_SHOWN
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        )
        .is_ok()
    {
        eprintln!("{message}");
    }
}

/// 严格解析出的 `http://` authority（仅用于明文 HTTP 安全判定与脱敏展示）。
struct HttpAuthority {
    /// 不含 userinfo 的主机（IPv6 保留方括号）。
    host: String,
    port: Option<u16>,
}

impl HttpAuthority {
    /// 不含 userinfo 的安全展示形式（`host:port`），避免把 `user:pass@` 打进错误。
    fn display(&self) -> String {
        match self.port {
            Some(port) => format!("{}:{}", self.host, port),
            None => self.host.clone(),
        }
    }
}

/// 严格解析 `http://` URL 的 authority：
/// - 拒绝任何反斜杠（特殊 scheme 下会被部分客户端当路径分隔符，造成 authority 混淆，
///   如 `http://evil.com\@127.0.0.1`）；
/// - 以最后一个原始 `@` 切分 userinfo（`[::1]@evil.com` 中 `[::1]` 是 userinfo，
///   真实主机是 `evil.com`，不得误判回环）；
/// - 正确处理括号 IPv6 与 `:port`，畸形端口/括号/空主机 fail-closed；
/// - 绝不靠 `starts_with`/`strip_prefix` 猜主机。
fn parse_http_authority(server: &str) -> Result<HttpAuthority, &'static str> {
    let rest = server.strip_prefix("http://").ok_or("不是 http:// 地址")?;
    if rest.contains('\\') {
        return Err("地址含反斜杠，存在 authority 混淆风险");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err("缺少主机名");
    }
    // userinfo 以最后一个原始 '@' 为界；userinfo 内的 '@' 必须百分号编码。
    let hostport = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    if hostport.is_empty() {
        return Err("userinfo 之后缺少主机名");
    }
    // 括号 IPv6：`[::1]` 或 `[::1]:8099`。
    if let Some(after_bracket) = hostport.strip_prefix('[') {
        let close = after_bracket.find(']').ok_or("IPv6 字面量缺少右括号 ']'")?;
        let ip_literal = &after_bracket[..close];
        if ip_literal.is_empty() {
            return Err("IPv6 字面量为空");
        }
        let tail = &after_bracket[close + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            let port_str = tail
                .strip_prefix(':')
                .ok_or("IPv6 字面量后只能跟 ':端口'")?;
            Some(parse_port(port_str)?)
        };
        return Ok(HttpAuthority {
            host: format!("[{ip_literal}]"),
            port,
        });
    }
    // 非括号形式：host[:port]。裸冒号（未加括号的 IPv6）直接拒绝，避免歧义。
    let (host, port) = match hostport.split_once(':') {
        Some((h, p)) => {
            if h.is_empty() {
                return Err("主机名为空");
            }
            (h, Some(parse_port(p)?))
        }
        None => (hostport, None),
    };
    if host.contains(':') {
        return Err("IPv6 地址必须用方括号包裹");
    }
    Ok(HttpAuthority {
        host: host.to_string(),
        port,
    })
}

fn parse_port(s: &str) -> Result<u16, &'static str> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err("端口必须是纯数字");
    }
    s.parse::<u16>().map_err(|_| "端口超出 0-65535 范围")
}

/// 回环判定：仅 `127.0.0.0/8`、`::1` 与精确 `localhost` 语义放行；
/// 其余（含 `127.0.0.1.evil` 这类公网域名）一律非回环。
fn authority_is_loopback(auth: &HttpAuthority) -> bool {
    let h = auth.host.trim().to_ascii_lowercase();
    if h == "localhost" {
        return true;
    }
    let bare = h
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(h.as_str());
    // 必须按 IP 语义解析，绝不能用 `starts_with("127.")`：`127.0.0.1.evil.com`
    // 是公网域名却满足字符串前缀，会把明文 HTTP 安全闸绕过。
    match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => false,
    }
}

/// 非回环明文 `http://` 拒绝；`https://` 与回环地址（`127.0.0.0/8`、`::1`、
/// `localhost`）放行。`explicit_allow`（`--allow-insecure-http`）是唯一显式旁路。
fn ensure_plaintext_http_allowed(server: &str, explicit_allow: bool) -> Result<(), u8> {
    let trimmed = server.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") {
        return Ok(()); // https:// 或其它 scheme：不在明文拦截范围
    }
    if explicit_allow {
        return Ok(());
    }
    let auth = match parse_http_authority(&lower) {
        Ok(auth) => auth,
        Err(reason) => {
            // 不回显原始 URL（可能含 userinfo 口令），只给解析失败原因。
            eprintln!(
                "拒绝明文 HTTP 地址：{reason}；如确需访问请显式加 --allow-insecure-http（风险自担），或改用 https://。"
            );
            return Err(EXIT_USAGE);
        }
    };
    if authority_is_loopback(&auth) {
        return Ok(());
    }
    eprintln!(
        "拒绝明文 HTTP 到非回环地址 {}：token 会以明文传输，可被窃听/篡改。\
         回环地址（127.0.0.0/8、::1、localhost）默认允许；如确需访问非回环明文 HTTP，\
         请显式加 --allow-insecure-http（风险自担），或改用 https://。",
        auth.display()
    );
    Err(EXIT_USAGE)
}

/// 把 token（`--token` 入参或 `WXLIKE_TOKEN` 环境变量）从错误文本中抹掉，
/// 防止网络/IO 错误回显 URL 或参数时把密钥带进 stderr/stdout。
fn redact_secrets(text: &str, token: Option<&str>) -> String {
    let env_t = std::env::var("WXLIKE_TOKEN")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let mut secrets: Vec<&str> = Vec::new();
    if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
        secrets.push(t);
    }
    if let Some(ref env_t) = env_t {
        secrets.push(env_t.as_str());
    }
    let mut out = text.to_string();
    for secret in secrets {
        if out.contains(secret) {
            out = out.replace(secret, "***REDACTED***");
        }
    }
    out
}

fn invoke(
    exec: &Executor,
    spec: &CommandSpec,
    params: &Value,
    json_out: bool,
    gate: Option<&AuthGate>,
    confirmed: bool,
    env: &contract::Envelope,
    token: Option<&str>,
) -> u8 {
    // 危险动作先出计划：没 `--confirm` 就停在这里，**不发任何请求**。
    // `HumanOnly` 也走这一步——在这里它是"人自己确认"，令牌机制才是不给人
    // 走的通道用的。
    if spec.confirmation.needs_plan_step() && !confirmed {
        return emit_plan(spec, params, json_out, "confirmation_required");
    }
    // HumanOnly 显式通道闸门：CLI 恒为 Human（这里不会拒），但即使没配
    // `--scope`（gate=None）也显式过一遍共享校验，保证 `run --cmd` 与 Invoke
    // 走同一套通道判定，不留下"无 scope 即跳过 HumanOnly"的旁路。
    if let Err(e) = guard_channel(spec, Channel::Human) {
        eprintln!("{}: {e}", spec.id);
        return EXIT_DENIED;
    }
    // scope 先行：注定被服务端拒的请求不发出去，也顺便省掉一次网络往返
    if let Some(gate) = gate {
        if let Err(e) = gate.check(spec, params, Provenance::Trusted) {
            eprintln!("{}: {e}", spec.id);
            return EXIT_DENIED;
        }
    }
    // 契约层校验：写命令缺幂等键、trace/entry 不合法、deadline 已过都在这里拒
    if let Err(e) = contract::build_request(spec, params, env) {
        return fail_contract(spec, &e, json_out);
    }
    if let Err(e) = contract::check_deadline(env, contract::now_ms_i64()) {
        return fail_contract(spec, &e, json_out);
    }
    match exec.run(spec.id, params) {
        Ok(v) => {
            let result = contract::ok_result(spec, v, contract::now_ms());
            emit_result(&result, json_out);
            EXIT_OK
        }
        Err(e) => {
            // 错误文本可能回显 URL/参数；统一脱敏 token，避免经 stderr/stdout 泄露。
            let safe = redact_secrets(&e, token);
            let err = contract::classify(&safe);
            let result = contract::failed_result(spec, err.clone(), contract::now_ms());
            emit_result(&result, json_out);
            eprintln!("{}: {safe}", spec.id);
            exit_code_for(&err)
        }
    }
}

/// 契约层失败（还没发请求）：也输出 ActionResult，脚本只需认一种形状。
fn fail_contract(spec: &CommandSpec, err: &DomainError, json_out: bool) -> u8 {
    let result = contract::failed_result(spec, err.clone(), contract::now_ms());
    emit_result(&result, json_out);
    eprintln!("{}: {}", spec.id, err.message());
    exit_code_for(err)
}

/// 结果的机器形态（`--json`）与人的形态（默认只打 data）。
fn emit_result(result: &ActionResult, json_out: bool) {
    if json_out {
        println!(
            "{}",
            serde_json::to_string(&contract::result_json(result)).unwrap_or_default()
        );
        return;
    }
    match &result.outcome {
        wxlike_types::ActionOutcome::Ok { data } => {
            println!("{}", serde_json::to_string_pretty(data).unwrap_or_default());
        }
        wxlike_types::ActionOutcome::Empty => println!("（空结果）"),
        wxlike_types::ActionOutcome::Failed { error } => {
            eprintln!("{}: {}", error.code(), error.message());
        }
    }
}

/// `DomainError` → 退出码。**唯一一处**做这个映射。
pub fn exit_code_for(err: &DomainError) -> u8 {
    match err.code() {
        "invalid_argument" => EXIT_USAGE,
        "unauthorized" | "forbidden" => EXIT_DENIED,
        "not_found" => EXIT_UNKNOWN,
        "timeout" | "unavailable" => EXIT_NETWORK,
        _ => EXIT_FAILED,
    }
}

fn inspect(exec: &Executor, json_out: bool, token: Option<&str>) -> u8 {
    let mut out = serde_json::Map::new();
    for id in ["me.info", "conv.list"] {
        let Some(spec) = wxlike_cmd::catalog::get(id) else {
            return fail(id, &format!("unknown command {id}"), token);
        };
        match exec.run(id, &json!({})) {
            Ok(v) => {
                out.insert(
                    id.to_string(),
                    contract::result_json(&contract::ok_result(spec, v, contract::now_ms())),
                );
            }
            Err(e) => return fail(id, &e, token),
        }
    }
    emit(&Value::Object(out), json_out);
    EXIT_OK
}

/// `run --cmd` 保留"**一条失败就停**"的老语义，但**不再有独立旁路**：
/// 每条 `id={json}` 先解析出 catalog spec，再并入 [`invoke_command`]，与
/// `<域> <动作>` 走完全相同的 AuthGate / scope / 确认令牌（含 HumanOnly）/
/// 契约超时与幂等流水线。未知 id 直接退出 4（catalog 里没有），不发请求。
fn run_commands(options: &Options, policy: &Policy, cmds: &[String]) -> u8 {
    for raw in cmds {
        let (id, params) = match parse_cmd(raw) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("{e}");
                return EXIT_USAGE;
            }
        };
        let Some(spec) = catalog::get(&id) else {
            eprintln!("unknown command {id:?}");
            return EXIT_UNKNOWN;
        };
        let code = invoke_command(options, policy, spec, &params);
        if code != EXIT_OK {
            return code;
        }
    }
    EXIT_OK
}

/// 解析 `--cmd`：`id` 或 `id={json}`。
fn parse_cmd(raw: &str) -> Result<(String, Value), String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("空的 --cmd".into());
    }
    match raw.split_once('=') {
        None => Ok((raw.to_string(), json!({}))),
        Some((id, rest)) => {
            let v: Value =
                serde_json::from_str(rest).map_err(|e| format!("{id} 的参数不是合法 JSON: {e}"))?;
            if !v.is_object() {
                return Err(format!("{id} 的参数必须是对象"));
            }
            Ok((id.to_string(), v))
        }
    }
}

/// 把 `--file` flag 合并进 `media.upload.part` 的参数对象。
///
/// 优先级（三者共存时）：**`--file` flag 覆盖 `--param file=` 与
/// `--param data_base64=`**。具体地：flag 存在时覆写 `file`，并移除共存的
/// `data_base64`——handler 优先读 `data_base64`，不移除会让 `--file` 被静默架空。
/// flag 缺席时原样返回（`--param` 路径行为不变）。
fn apply_file_flag(params: &Value, file: Option<&str>) -> Value {
    let Some(file) = file else {
        return params.clone();
    };
    let mut out = params.as_object().cloned().unwrap_or_default();
    out.insert("file".to_string(), Value::String(file.to_string()));
    out.remove("data_base64");
    Value::Object(out)
}

/// `media.upload.part` 字节源的纯分类结果（不碰 stdin/磁盘，便于单测）。
enum MediaSource {
    /// 显式 stdin（`--file -` / `--param file=-`），stdin 非终端：读管道。
    StdinExplicit,
    /// 未给来源且 stdin 非终端：自动读管道。
    StdinAuto,
    /// 显式 stdin 但 stdin 是终端（非管道/重定向）：拒绝阻塞，用法错误。
    StdinTerminal,
    /// 真实文件路径：原样交给 handler 读盘。
    FilePath,
    /// 已有非空 `data_base64`：原样透传。
    Base64,
    /// 缺来源且 stdin 是终端：用法错误（不阻塞）。
    Missing,
}

/// 按 `file` / `data_base64` / stdin 是否终端判定字节源。
fn classify_media_source(file: &str, has_b64: bool, stdin_is_terminal: bool) -> MediaSource {
    if file == "-" {
        return if stdin_is_terminal {
            MediaSource::StdinTerminal
        } else {
            MediaSource::StdinExplicit
        };
    }
    if !has_b64 && file.is_empty() {
        return if stdin_is_terminal {
            MediaSource::Missing
        } else {
            MediaSource::StdinAuto
        };
    }
    if !file.is_empty() {
        MediaSource::FilePath
    } else {
        MediaSource::Base64
    }
}

/// 有界读取：最多读 `max_bytes` 字节；超出返回 [`BoundedReadError::TooLarge`]，
/// IO 错误原样上抛。调用方据此 fail-closed，绝不无界 `read_to_end`。
fn read_bounded<R: Read>(reader: R, max_bytes: u64) -> Result<Vec<u8>, BoundedReadError> {
    let mut buf = Vec::new();
    reader
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(BoundedReadError::Io)?;
    if buf.len() as u64 > max_bytes {
        return Err(BoundedReadError::TooLarge(max_bytes));
    }
    Ok(buf)
}

#[derive(Debug)]
enum BoundedReadError {
    Io(std::io::Error),
    TooLarge(u64),
}

impl std::fmt::Display for BoundedReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BoundedReadError::Io(e) => write!(f, "读取失败: {e}"),
            BoundedReadError::TooLarge(n) => {
                write!(f, "字节数超过上限 {n}，已拒绝（不全部读入内存）")
            }
        }
    }
}

/// `media.upload.part` 的字节源归一（CLI 侧，只在 run.rs 内）。
///
/// 三种来源（`--file` flag 与 `--param` 汇入同一参数对象，flag 优先，见
/// [`apply_file_flag`]）：
/// 1. `--file <path>` / `--param file=<path>`：真实路径原样保留，由 client handler
///    读盘；文件不存在时 handler 回 `MEDIA_PART_FILE_NOT_FOUND`（CLI 退出码 4）。
/// 2. `--file -` / `--param file=-`，或未给 `file`/`data_base64` 且 stdin 是管道：
///    读 stdin 原始字节，内联 base64 编码成 `data_base64` 交给 handler（client 不引
///    base64 依赖）。显式 `-` 但 stdin 是终端（非管道/重定向）时直接用法错误（退出码 2），
///    不阻塞等待输入；管道为空同样退出 2。
/// 3. `--param data_base64=<b64>`：原样透传，handler 解码。
///
/// 终端（TTY）且没有任何来源时**不阻塞读 stdin**，直接用法错误（退出码 2）并给指引。
fn prepare_media_part(params: &Value) -> Result<Value, u8> {
    let mut out = params.as_object().cloned().unwrap_or_default();
    let file = out
        .get("file")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let has_b64 = out
        .get("data_base64")
        .and_then(Value::as_str)
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    match classify_media_source(file, has_b64, std::io::stdin().is_terminal()) {
        MediaSource::StdinExplicit | MediaSource::StdinAuto => {
            // stdin 流式上限：超限 fail-closed，不把整条管道无界读进内存。
            let mut stdin = std::io::stdin().lock();
            let buf = match read_bounded(&mut stdin, MAX_STDIN_PART_BYTES) {
                Ok(b) => b,
                Err(BoundedReadError::TooLarge(n)) => {
                    eprintln!(
                        "media.upload.part: stdin 字节超过上限 {n}，已拒绝（不全部读入内存）"
                    );
                    return Err(EXIT_USAGE);
                }
                Err(BoundedReadError::Io(e)) => {
                    eprintln!("media.upload.part: 读取 stdin 失败: {e}");
                    return Err(EXIT_FAILED);
                }
            };
            if buf.is_empty() {
                eprintln!(
                    "media.upload.part: stdin 没有字节；请用 --file <path>、\
                     --param data_base64=<base64>，或经管道传入分片（--file - 显式读 stdin）"
                );
                return Err(EXIT_USAGE);
            }
            out.remove("file");
            out.insert(
                "data_base64".to_string(),
                Value::String(base64_encode(&buf)),
            );
            Ok(Value::Object(out))
        }
        MediaSource::StdinTerminal => {
            eprintln!(
                "media.upload.part: --file -（或 --param file=-）需要从管道/重定向读取 stdin，\
                 但当前 stdin 是终端；请用 `... | wxlike media upload.part --file -`，\
                 或改用 --file <path> / --param data_base64=<base64>"
            );
            Err(EXIT_USAGE)
        }
        MediaSource::Missing => {
            eprintln!(
                "media.upload.part: 缺少分片字节源：--file <path>、\
                 --param data_base64=<base64>，或经 stdin 管道传入（--file - 显式读 stdin）"
            );
            Err(EXIT_USAGE)
        }
        // 真实 file 路径或已有 data_base64：原样交给执行器。
        MediaSource::FilePath | MediaSource::Base64 => Ok(Value::Object(out)),
    }
}

/// 最小标准 base64 编码（CLI 把 stdin 字节包成 `data_base64`；无外部依赖）。
fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
        if chunk.len() >= 2 {
            out.push(ALPHABET[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() >= 3 {
            out.push(ALPHABET[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn print_list(query: &str, json_out: bool) {
    let specs = catalog::search(query);
    if json_out {
        let items: Vec<Value> = specs
            .iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "tool": s.tool_name(),
                    "capability": s.capability.as_str(),
                    "scope": s.scope.as_str(),
                    "summary": s.summary,
                })
            })
            .collect();
        emit(&json!({"count": items.len(), "commands": items}), true);
        return;
    }
    for s in specs {
        println!("{:<20} {:<12} {}", s.id, s.capability, s.summary);
    }
}

/// 成功输出：`--json` 时单行紧凑（喂管道），否则缩进（给人看）。
fn emit(value: &Value, json_out: bool) {
    if json_out {
        println!("{}", serde_json::to_string(value).unwrap_or_default());
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_default()
        );
    }
}

fn fail(id: &str, error: &str, token: Option<&str>) -> u8 {
    let safe = redact_secrets(error, token);
    let code = classify(&safe);
    eprintln!("{id}: {safe}");
    code
}

/// 错误文本 → 退出码：先过 `contract::classify` 得到契约错误码，再映射。
///
/// 以前这里是一串 `contains`，与 MCP / UI 各判一套；现在分类只在契约一处。
pub fn classify(error: &str) -> u8 {
    exit_code_for(&contract::classify(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_are_stable_per_failure_class() {
        // 权限拒绝（三种文案都来自 policy::Deny 的 Display）
        assert_eq!(classify("conversation g-2 is not allowed: outside the allowlist (grant it with --allow-conv)"), EXIT_DENIED);
        assert_eq!(
            classify("msg.send writes and write access was not granted (add --allow-write)"),
            EXIT_DENIED
        );
        assert_eq!(
            classify("group.kick is destructive and destructive access was not granted (add --allow-destructive)"),
            EXIT_DENIED
        );
        assert_eq!(
            classify(
                "msg.send is a write command and this session is read-only (drop --read-only)"
            ),
            EXIT_DENIED
        );
        // 缺参数是"命令写错了"（usage=2），不是"没权限"：
        // 契约把它归到 invalid_argument，脚本据此改命令行而不是找管理员。
        assert_eq!(
            classify("conv.unread needs a `conv` param, but none was given"),
            EXIT_USAGE
        );
        // 命令不存在
        assert_eq!(
            classify("unknown command \"msg.send_for_ai\""),
            EXIT_UNKNOWN
        );
        // 网络
        assert_eq!(classify("connection refused: connect error"), EXIT_NETWORK);
        assert_eq!(classify("request timed out"), EXIT_NETWORK);
        // G15-02 的会话/scope 拒绝也归 3：脚本的动作一样是"找人改授权"
        assert_eq!(
            classify("missing scope conv:g-2 (grant it in the token, not in the prompt)"),
            EXIT_DENIED
        );
        assert_eq!(
            classify("group.kick is an admin action and this actor has no admin role"),
            EXIT_DENIED
        );
        // 参数/确认类错误同样是 usage
        assert_eq!(classify("token audience \"x\" is not ours"), EXIT_DENIED);
        // 其它一律业务失败
        assert_eq!(classify("server: 500 internal error"), EXIT_FAILED);
    }

    #[test]
    fn parse_cmd_accepts_bare_id_and_json() {
        assert_eq!(parse_cmd("me.info").unwrap(), ("me.info".into(), json!({})));
        let (id, p) = parse_cmd(r#"conv.unread={"conv":"d-a~b"}"#).unwrap();
        assert_eq!(id, "conv.unread");
        assert_eq!(p["conv"], "d-a~b");
    }

    #[test]
    fn parse_cmd_rejects_bad_json_and_non_object() {
        assert!(parse_cmd("conv.unread={oops}").is_err());
        assert!(parse_cmd("conv.unread=[1,2]").is_err());
        assert!(parse_cmd("  ").is_err());
    }

    /// 被权限拒绝时**不该发任何请求**：给一个必然连不上的地址，
    /// 如果错误是"连接失败"就说明权限没拦住。
    #[test]
    fn policy_denies_before_any_network_call() {
        let exec = Executor::new(Http::new("http://127.0.0.1:1"), Policy::none());
        let err = exec
            .run("conv.unread", &json!({"conv": "d-a~b"}))
            .unwrap_err();
        assert!(err.contains("not allowed"), "{err}");
        assert!(!err.contains("connect"), "不该走到网络：{err}");
        assert_eq!(classify(&err), EXIT_DENIED);
    }

    /// scope 没配就不挂闸门；配了就必须绑定会话。
    #[test]
    fn gate_needs_session_and_rejects_unknown_scope_class() {
        let none = Options::default();
        assert!(build_gate(&none).expect("ok").is_none());

        let scoped = Options {
            actor: "u-alice".into(),
            scope: Some("conv:*".into()),
            ..Options::default()
        };
        assert!(build_gate(&scoped).unwrap_err().contains("session-id"));

        let bad = Options {
            actor: "u-alice".into(),
            scope: Some("conv:* money:*".into()),
            session_id: Some("s-1".into()),
            ..Options::default()
        };
        assert!(build_gate(&bad).unwrap_err().contains("无法解析"));

        let good = Options {
            actor: "u-alice".into(),
            scope: Some("conv:g-1".into()),
            session_id: Some("s-1".into()),
            ..Options::default()
        };
        let gate = build_gate(&good).expect("ok").expect("gate");
        assert_eq!(gate.context().session_id, "s-1");
    }

    /// `--read-only` 必须压过环境变量里开的写权限。
    #[test]
    fn read_only_flag_overrides_grants() {
        let options = Options {
            allow_write: true,
            allow_destructive: true,
            read_only: true,
            ..Options::default()
        };
        let p = build_policy(&options);
        assert!(!p.allow_write());
        assert!(!p.allow_destructive());
    }

    #[test]
    fn apply_file_flag_overrides_file_and_data_base64_params() {
        // flag 覆盖 `--param file=`：同名键被改写。
        let params = json!({"upload_id": "up_1", "offset": 0, "file": "/old/path"});
        let merged = apply_file_flag(&params, Some("/new/path"));
        assert_eq!(merged["file"], "/new/path");

        // flag 覆盖 `--param data_base64=`：handler 优先读 data_base64，
        // 所以共存时必须移除 data_base64，否则 --file 被静默架空。
        let params = json!({"upload_id": "up_1", "offset": 0, "data_base64": "AAAA"});
        let merged = apply_file_flag(&params, Some("/new/path"));
        assert_eq!(merged["file"], "/new/path");
        assert!(merged.get("data_base64").is_none(), "{merged}");

        // `--file -` 同样覆盖，留给 prepare_media_part 走 stdin。
        let params = json!({"data_base64": "AAAA"});
        let merged = apply_file_flag(&params, Some("-"));
        assert_eq!(merged["file"], "-");
        assert!(merged.get("data_base64").is_none());
    }

    #[test]
    fn apply_file_flag_absent_keeps_params_untouched() {
        let params = json!({"upload_id": "up_1", "offset": 0, "file": "/old/path"});
        let merged = apply_file_flag(&params, None);
        assert_eq!(merged, params);
    }

    #[test]
    fn classify_media_source_covers_stdin_terminal_and_missing() {
        // 显式 `file=-`：非终端读管道；终端直接拒绝（不阻塞）。
        assert!(matches!(
            classify_media_source("-", false, false),
            MediaSource::StdinExplicit
        ));
        assert!(matches!(
            classify_media_source("-", false, true),
            MediaSource::StdinTerminal
        ));
        // 无来源：非终端自动读管道；终端报缺源。
        assert!(matches!(
            classify_media_source("", false, false),
            MediaSource::StdinAuto
        ));
        assert!(matches!(
            classify_media_source("", false, true),
            MediaSource::Missing
        ));
        // 真实路径与已有 base64 透传。
        assert!(matches!(
            classify_media_source("/tmp/x", false, true),
            MediaSource::FilePath
        ));
        assert!(matches!(
            classify_media_source("", true, true),
            MediaSource::Base64
        ));
        // 路径与 b64 同时给：路径优先透传（handler 自己决定读哪个）。
        assert!(matches!(
            classify_media_source("/tmp/x", true, true),
            MediaSource::FilePath
        ));
    }

    #[test]
    fn prepare_media_part_passes_through_real_file_and_base64() {
        // 真实路径不做本地读取（读盘在 client handler），原样保留。
        let out = prepare_media_part(&json!({
            "upload_id": "up_1",
            "offset": 0,
            "file": "/tmp/chunk.bin",
        }))
        .expect("file 路径透传");
        assert_eq!(out["file"], "/tmp/chunk.bin");
        assert!(out.get("data_base64").is_none());

        // 已有 data_base64 原样透传。
        let out = prepare_media_part(&json!({
            "upload_id": "up_1",
            "offset": 0,
            "data_base64": "AAAA",
        }))
        .expect("data_base64 透传");
        assert_eq!(out["data_base64"], "AAAA");
    }

    // ── #655 子线 F：run --cmd 必须并入 invoke_command 同一套流水线 ──

    fn loopback_options() -> Options {
        Options {
            server: Some("http://127.0.0.1:1".into()),
            token: Some("test-token".into()),
            ..Options::default()
        }
    }

    /// 越权 scope 经 `run --cmd` 也必须在发请求前被 AuthGate 拒（退出 3），
    /// 不能再像旧旁路那样绕过 scope。
    #[test]
    fn run_cmd_scope_denied_goes_through_gate() {
        let options = Options {
            actor: "u-alice".into(),
            session_id: Some("s-1".into()),
            scope: Some("conv:g-1".into()),
            ..loopback_options()
        };
        let policy = Policy::new(["g-1"], true, false);
        let code = run_commands(&options, &policy, &[r#"conv.unread={"conv":"g-2"}"#.into()]);
        assert_eq!(code, EXIT_DENIED, "越权 scope 必须被拒：{code}");
    }

    /// 需确认的破坏性命令经 `run --cmd` 无 `--confirm` 时停在确认步（退出 7）。
    #[test]
    fn run_cmd_destructive_without_confirm_is_7() {
        let options = Options {
            allow_conv: vec!["g-1".into()],
            allow_destructive: true,
            ..loopback_options()
        };
        let policy = build_policy(&options);
        let code = run_commands(
            &options,
            &policy,
            &[r#"group.kick={"conv":"g-1","user_id":"u2"}"#.into()],
        );
        assert_eq!(
            code, EXIT_CONFIRMATION_REQUIRED,
            "缺 confirm 必须停在 7：{code}"
        );
    }

    /// 写命令缺幂等键经 `run --cmd` 也被契约层拒（退出 2）。
    #[test]
    fn run_cmd_write_missing_idempotency_key_is_2() {
        let options = Options {
            allow_conv: vec!["g-1".into()],
            allow_write: true,
            ..loopback_options()
        };
        let policy = build_policy(&options);
        let code = run_commands(
            &options,
            &policy,
            &[r#"msg.send={"conv":"g-1","text":"hi"}"#.into()],
        );
        assert_eq!(code, EXIT_USAGE, "缺幂等键必须在契约层拒：{code}");
    }

    /// 过期 deadline 经 `run --cmd` 也被契约超时拦截（退出 6），不发请求。
    #[test]
    fn run_cmd_expired_deadline_is_6() {
        let options = Options {
            deadline_ms: Some(1),
            ..loopback_options()
        };
        let policy = Policy::none();
        let code = run_commands(&options, &policy, &["me.info".into()]);
        assert_eq!(code, EXIT_NETWORK, "过期 deadline 必须归超时 6：{code}");
    }

    /// 未知命令 id 经 `run --cmd` 直接退出 4（catalog 没有），不发请求。
    #[test]
    fn run_cmd_unknown_id_is_4() {
        let options = loopback_options();
        let policy = Policy::none();
        let code = run_commands(&options, &policy, &["nope.nada".into()]);
        assert_eq!(code, EXIT_UNKNOWN);
    }

    /// HumanOnly 命令不能被 `run --cmd` 绕过：未确认停 7；即便已确认，
    /// Agent 通道也被 guard_channel 拒（3）。CLI 自身恒为 Human 通道。
    #[test]
    fn human_only_command_cannot_bypass_confirm_or_agent_channel() {
        let exec = Executor::new(Http::new("http://127.0.0.1:1"), Policy::none());
        let env = contract::Envelope::default();
        let spec = CommandSpec {
            id: "test.human_only",
            summary: "test",
            params: "",
            args: &[],
            capability: wxlike_cmd::catalog::Capability::Write,
            needs_conv: false,
            scope: wxlike_cmd::catalog::ScopeClass::Account,
            confirmation: wxlike_cmd::catalog::Confirmation::HumanOnly,
            idempotency: wxlike_cmd::catalog::Idempotency::None,
            platforms: wxlike_cmd::catalog::Platforms::ALL,
            host: wxlike_cmd::catalog::HostCapability::None,
        };
        // 未带 --confirm：确认步先拦（7），与走哪条入口（Invoke 还是 run --cmd）无关。
        let code = invoke(&exec, &spec, &json!({}), false, None, false, &env, None);
        assert_eq!(code, EXIT_CONFIRMATION_REQUIRED);

        // CLI 恒为 Human 通道：带 --confirm 后越过确认步，不再返回 7/3
        // （合成 id 无 handler，最终落到执行失败码，但绝不能被确认/通道闸误拦）。
        let code = invoke(&exec, &spec, &json!({}), false, None, true, &env, None);
        assert_ne!(
            code, EXIT_CONFIRMATION_REQUIRED,
            "Human+confirm 应越过确认步"
        );
        assert_ne!(code, EXIT_DENIED, "Human 通道不应被 HumanOnly 通道闸误拒");

        // 共享通道闸门本身：Agent 通道执行 HumanOnly 必须被拒（3 语义），
        // 这正是旧 `run --cmd` 旁路会漏掉的那道检查；CLI 走 Human，仍受上面的确认约束。
        assert!(
            guard_channel(&spec, Channel::Agent).is_err(),
            "Agent 通道必须被 HumanOnly 拒绝"
        );
        assert!(
            guard_channel(&spec, Channel::Human).is_ok(),
            "Human 通道（CLI）应通过通道闸门"
        );
    }

    #[test]
    fn plaintext_http_guard_allows_loopback_and_https() {
        for ok in [
            "http://127.0.0.1:8099",
            "http://localhost:8099",
            "http://[::1]:8099",
            "http://127.0.0.1",
            "https://example.com",
        ] {
            assert!(
                ensure_plaintext_http_allowed(ok, false).is_ok(),
                "{ok} 应放行"
            );
        }
        for bad in [
            "http://192.168.1.5:8099",
            "http://example.com",
            "http://0.0.0.0:8099",
            "http://10.0.0.1:80",
            // 字符串前缀 `127.` 不能当回环：公网域名不得被默认放行明文 HTTP。
            "http://127.0.0.1.evil.example:8099",
            "http://127.example.com",
        ] {
            assert_eq!(
                ensure_plaintext_http_allowed(bad, false),
                Err(EXIT_USAGE),
                "{bad} 非回环明文必须默认拒绝"
            );
            // 显式开关是唯一旁路，且必须显式给出。
            assert!(
                ensure_plaintext_http_allowed(bad, true).is_ok(),
                "{bad} 显式放行"
            );
        }
    }

    /// #655 残余项 3：反斜杠混淆、`[::1]@evil` userinfo 边界、`user:pass@`、
    /// `127.0.0.1.evil` 伪装域名都必须默认拒绝；合法回环/https 边界放行。
    #[test]
    fn strict_http_authority_blocks_bypass_and_allows_loopback_boundaries() {
        for bad in [
            // 反斜杠在特殊 scheme 下可能被客户端当路径分隔符：fail-closed 拒绝。
            "http://evil.com\\@127.0.0.1:8099",
            "http://evil.com\\@127.0.0.1",
            // `[::1]` 位于 userinfo 位置时，真实主机是 '@' 之后的 evil.com。
            "http://[::1]@evil.com:8099",
            "http://[::1]@evil.com",
            // userinfo 后主机非回环。
            "http://user:pass@evil.com:8099",
            // 字符串前缀伪装域名（旧 starts_with("127.") 误判）。
            "http://127.0.0.1.evil:8099",
            "http://127.0.0.1.evil.com",
            // 畸形端口 / 括号 / 空主机 / 空 userinfo fail-closed。
            "http://127.0.0.1:abc",
            "http://127.0.0.1:99999",
            "http://[::1",
            "http://",
            "http://user@",
        ] {
            assert_eq!(
                ensure_plaintext_http_allowed(bad, false),
                Err(EXIT_USAGE),
                "{bad} 必须默认拒绝"
            );
            // 显式开关语义保持：即使混淆/畸形地址也由用户显式承担风险放行。
            assert!(
                ensure_plaintext_http_allowed(bad, true).is_ok(),
                "{bad} 显式 --allow-insecure-http 应放行"
            );
        }
        for ok in [
            "http://127.0.0.1:8099",
            "http://127.0.0.0",
            "http://127.255.255.255:9",
            "http://[::1]:8099",
            "http://[::1]",
            "http://localhost:8099",
            "http://user:pass@127.0.0.1:8099",
            "http://user@[::1]:8099",
            // https 不在明文拦截范围，即使主机是公网也放行。
            "https://127.0.0.1:8099",
            "https://evil.com",
        ] {
            assert!(
                ensure_plaintext_http_allowed(ok, false).is_ok(),
                "{ok} 应放行"
            );
        }
    }

    /// `--token` 明文来源给告警文案；`WXLIKE_TOKEN` 来源不告警；文案不含 token。
    #[test]
    fn cli_token_warning_only_for_cli_source() {
        let msg = cli_token_warning(TokenSource::Cli).expect("CLI 来源必须告警");
        assert!(msg.contains("WXLIKE_TOKEN"), "{msg}");
        assert!(msg.contains("进程列表"), "{msg}");
        assert!(msg.contains("shell 历史"), "{msg}");
        assert!(cli_token_warning(TokenSource::Env).is_none());
        // 固定提示文案不得包含任何真实 token 形态。
        assert!(!msg.contains("test-token"));
    }

    #[test]
    fn read_bounded_stops_at_limit_and_errors_on_overflow() {
        let ok = read_bounded(std::io::Cursor::new(vec![1u8, 2, 3]), 10).expect("within");
        assert_eq!(ok, vec![1, 2, 3]);
        let err = read_bounded(std::io::Cursor::new(vec![0u8; 11]), 10).unwrap_err();
        assert!(matches!(err, BoundedReadError::TooLarge(10)), "{err}");
    }

    #[test]
    fn redact_secrets_replaces_token_in_error_text() {
        let text = "connect failed to http://127.0.0.1:1 with Authorization: Bearer secret-xyz-123";
        let out = redact_secrets(text, Some("secret-xyz-123"));
        assert!(!out.contains("secret-xyz-123"), "{out}");
        assert!(out.contains("***REDACTED***"), "{out}");
        assert_eq!(redact_secrets("plain", None), "plain");
    }
}
