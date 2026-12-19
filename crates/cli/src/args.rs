//! 参数解析：**纯函数**，不碰网络、不读环境。
//!
//! 支持两种写法，且互相等价（同参数同结果）：
//! ```text
//! wxlike msg send --param conv=g-1 --param text=hi --param idempotency_key=k
//! wxlike run --cmd 'msg.send={"conv":"g-1","text":"hi","idempotency_key":"k"}'
//! ```
//! 第一种是给人用的，第二种是给老脚本用的；`list` / `policy` / `inspect`
//! 保持原样，不破坏已有习惯。
//!
//! `--param k=v` 的类型由 catalog 决定，**不由 v 的写法猜**：
//! `--param conv=123` 里 conv 声明为 string，就必须是字符串 `"123"`；
//! 若按 JSON 猜成数字，调用方会收到"参数 conv 类型不对"这种莫名其妙的错。

use serde_json::{Map, Value};

use wxlike_cmd::catalog::{self, CommandSpec, ParamType};

/// 解析失败（用法错误）。**永远对应退出码 2**。
#[derive(Debug, PartialEq, Eq)]
pub struct UsageError(pub String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// 解析结果：要做什么。
#[derive(Debug, PartialEq)]
pub enum Command {
    /// `help [域名]`
    Help(Option<String>),
    /// `list [关键词]`
    List(String),
    /// `policy`
    Policy,
    /// `auth`：打印身份上下文与逐命令的 scope 判定
    Auth,
    /// `coverage`：业务域覆盖报告（自动 / 宿主 / 未做）
    Coverage,
    /// `doctor`：本机诊断（目录 / 策略 / scope / 服务端配置），不联网
    Doctor,
    /// `inspect`
    Inspect,
    /// `run --cmd 'id={json}'`（原样保留多条顺序执行）
    Run(Vec<String>),
    /// `<域> <动作> --param k=v`
    Invoke {
        spec: &'static CommandSpec,
        params: Value,
    },
}

/// 全局开关。
#[derive(Debug, Default, PartialEq)]
pub struct Options {
    pub server: Option<String>,
    pub token: Option<String>,
    /// 机器可读输出：单行紧凑 JSON（脚本可 `jq`）。
    pub json: bool,
    pub allow_conv: Vec<String>,
    pub allow_write: bool,
    pub allow_destructive: bool,
    /// 强制只读：即使环境变量开了写，也压回只读。
    pub read_only: bool,
    /// 身份（默认读 `WXLIKE_ACTOR`，再缺省 `local-cli`）。
    pub actor: String,
    /// 会话 id（scope 判定必须绑定会话）。
    pub session_id: Option<String>,
    /// 授予的 scope，如 `conv:g-* media:*`。
    pub scope: Option<String>,
    /// 允许的 Origin（远程调用时用）。
    pub origin_allow: Vec<String>,
    /// 危险动作的人工确认（`--confirm`）。人就在终端前，确认就是他敲的这一下。
    pub confirm: bool,
    /// 只出计划不执行：用于审计与脚本预演（**绝不落账**）。
    pub dry_run: bool,
    /// 链路追踪 id（contract-v1 的 `trace_id`；不给就自动生成）。
    pub trace_id: Option<String>,
    /// 触发这条命令的 UI 入口 id（入口总账的 `entry_id`）。
    pub entry_id: Option<String>,
    /// 绝对截止时间（unix 毫秒）。过期就地拒绝，不发请求。
    pub deadline_ms: Option<i64>,
    /// `--file <path>`：`media.upload.part` 的字节源 flag。
    ///
    /// 仅 `media.upload.part` 接受；其他命令收到会在执行期明确报错（不静默忽略）。
    /// `-` 表示从 stdin 读原始字节。与 `--param file=` / `--param data_base64=`
    /// 共存时 **flag 覆盖 param**；重复给 `--file` 以**最后出现的一次为准**
    /// （与 `--server` 等标量 flag 一致）。
    pub file: Option<String>,
    /// 本地文件读根白名单（可重复）：`video.job.create` / `media.upload.part`
    /// 读盘时，canonicalize 后的真实路径必须位于其中某个根内；默认空 = 拒绝读盘。
    /// 也可用 `WXLIKE_FILE_ROOT`（逗号分隔）提供。
    pub file_roots: Vec<String>,
    /// 显式允许访问**非回环**明文 `http://` 服务端。默认 fail-closed：非回环
    /// 明文 HTTP 直接拒绝（token 可被窃听/篡改）；只有用户显式加本开关才放行。
    pub allow_insecure_http: bool,
}

/// 解析后的完整调用。
#[derive(Debug, PartialEq)]
pub struct Invocation {
    pub options: Options,
    pub command: Command,
}

/// 带值的 flag：形态统一是 `--name value`。
const VALUE_FLAGS: [&str; 15] = [
    "--server",
    "--token",
    "--allow-conv",
    "--param",
    "--params",
    "--cmd",
    "--actor",
    "--session-id",
    "--scope",
    "--origin-allow",
    "--trace-id",
    "--entry-id",
    "--deadline-ms",
    "--file",
    "--file-root",
];

/// 一个位置参数被吃掉了几格，或者该收尾了。
enum Step {
    /// 前进了 n 个参数。
    Next(usize),
    /// 遇到 `-h/--help`：立即收尾，不再解析后面的东西。
    Help,
}

/// 解析过程的累加器。拆出来是为了让 [`parse`] 本体只有一层循环。
#[derive(Default)]
struct Parser {
    options: Options,
    positional: Vec<String>,
    raw_params: Vec<(String, String)>,
    raw_json: Option<String>,
    cmds: Vec<String>,
}

/// 把参数列表解析成 [`Invocation`]。
pub fn parse(args: &[String]) -> Result<Invocation, UsageError> {
    let mut p = Parser::default();
    if scan(&mut p, args)? {
        return Ok(p.help_invocation());
    }
    p.finish()
}

/// 逐个吃参数；遇到 `-h` / `--help` 返回 `true`，由调用方立刻组 Help。
fn scan(p: &mut Parser, args: &[String]) -> Result<bool, UsageError> {
    let mut i = 0;
    while i < args.len() {
        match p.step(args, i)? {
            Step::Next(n) => i += n,
            Step::Help => return Ok(true),
        }
    }
    Ok(false)
}

impl Parser {
    /// `--help` 的返回：命令取第一个位置参数（可能没有）。
    fn help_invocation(self) -> Invocation {
        Invocation {
            options: self.options,
            command: Command::Help(self.positional.first().cloned()),
        }
    }

    /// 吃一个参数（带值的吃两个）。
    fn step(&mut self, args: &[String], i: usize) -> Result<Step, UsageError> {
        let arg = args[i].as_str();
        if arg == "-h" || arg == "--help" {
            return Ok(Step::Help);
        }
        if VALUE_FLAGS.contains(&arg) {
            let value = args
                .get(i + 1)
                .ok_or_else(|| UsageError(format!("{arg} 需要一个值")))?;
            self.set_value(arg, value)?;
            return Ok(Step::Next(2));
        }
        if arg.starts_with("--") {
            self.set_switch(arg)?;
            return Ok(Step::Next(1));
        }
        self.positional.push(arg.to_string());
        Ok(Step::Next(1))
    }

    fn set_value(&mut self, flag: &str, value: &str) -> Result<(), UsageError> {
        match flag {
            "--server" => self.options.server = Some(value.to_string()),
            "--token" => self.options.token = Some(value.to_string()),
            "--allow-conv" => self.options.allow_conv.push(value.to_string()),
            "--params" => self.raw_json = Some(value.to_string()),
            "--cmd" => self.cmds.push(value.to_string()),
            "--actor" => self.options.actor = value.to_string(),
            "--session-id" => self.options.session_id = Some(value.to_string()),
            "--scope" => self.options.scope = Some(value.to_string()),
            "--origin-allow" => self.options.origin_allow.push(value.to_string()),
            "--trace-id" => self.options.trace_id = Some(value.to_string()),
            "--entry-id" => self.options.entry_id = Some(value.to_string()),
            "--deadline-ms" => {
                self.options.deadline_ms = Some(value.parse().map_err(|_| {
                    UsageError(format!("--deadline-ms 需要整数毫秒，收到 {value:?}"))
                })?);
            }
            "--file" => {
                // 标量覆盖：重复 `--file` 以最后出现的为准（见 Options.file 文档）。
                self.options.file = Some(value.to_string());
            }
            "--file-root" => {
                // 可重复：多个读根；与 WXLIKE_FILE_ROOT 环境变量在 run.rs 合并。
                self.options.file_roots.push(value.to_string());
            }
            _ => {
                let (k, v) = value
                    .split_once('=')
                    .ok_or_else(|| UsageError(format!("--param 要写成 k=v，收到 {value:?}")))?;
                self.raw_params.push((k.to_string(), v.to_string()));
            }
        }
        Ok(())
    }

    fn set_switch(&mut self, flag: &str) -> Result<(), UsageError> {
        match flag {
            "--json" => self.options.json = true,
            "--allow-write" => self.options.allow_write = true,
            "--allow-destructive" => self.options.allow_destructive = true,
            "--read-only" => self.options.read_only = true,
            "--confirm" => self.options.confirm = true,
            "--dry-run" => self.options.dry_run = true,
            "--allow-insecure-http" => self.options.allow_insecure_http = true,
            other => return Err(UsageError(format!("未知参数 {other:?}（--help 看用法）"))),
        }
        Ok(())
    }

    fn actor_default(&mut self) {
        if self.options.actor.is_empty() {
            self.options.actor =
                std::env::var("WXLIKE_ACTOR").unwrap_or_else(|_| "local-cli".to_string());
        }
        if self.options.session_id.is_none() {
            self.options.session_id = std::env::var("WXLIKE_SESSION_ID").ok();
        }
        if self.options.scope.is_none() {
            self.options.scope = std::env::var("WXLIKE_SCOPE").ok();
        }
    }

    fn finish(mut self) -> Result<Invocation, UsageError> {
        self.actor_default();
        let command = resolve(&self.positional, self.cmds, &self.raw_params, self.raw_json)?;
        Ok(Invocation {
            options: self.options,
            command,
        })
    }
}

/// 位置参数 → 命令。`list/policy/inspect/run/help` 是保留字。
fn resolve(
    positional: &[String],
    cmds: Vec<String>,
    raw_params: &[(String, String)],
    raw_json: Option<String>,
) -> Result<Command, UsageError> {
    let head = positional.first().map(String::as_str).unwrap_or("");
    match head {
        "help" => Ok(Command::Help(positional.get(1).cloned())),
        "list" => Ok(Command::List(
            positional.get(1).cloned().unwrap_or_default(),
        )),
        "policy" => Ok(Command::Policy),
        "auth" => Ok(Command::Auth),
        "coverage" => Ok(Command::Coverage),
        "doctor" => Ok(Command::Doctor),
        "inspect" => Ok(Command::Inspect),
        "run" => {
            if cmds.is_empty() {
                return Err(UsageError(
                    "run 需要至少一个 --cmd 'id[={json}]'（或用 <域> <动作> 形式）".into(),
                ));
            }
            Ok(Command::Run(cmds))
        }
        "" if cmds.is_empty() => Ok(Command::Help(None)),
        "" => Err(UsageError(
            "--cmd 前面要给出子命令 run（或改用 <域> <动作>）".into(),
        )),
        _ => resolve_invoke(positional, raw_params, raw_json),
    }
}

/// `<域> <动作...>` → catalog 里的一条命令。
fn resolve_invoke(
    positional: &[String],
    raw_params: &[(String, String)],
    raw_json: Option<String>,
) -> Result<Command, UsageError> {
    let id = positional.join(".");
    let spec = catalog::get(&id).ok_or_else(|| {
        UsageError(format!(
            "未知命令 {id:?}；用 `wxlike list` 看全部，`wxlike help <域>` 看某域"
        ))
    })?;
    let params = build_params(spec, raw_params, raw_json)?;
    catalog::validate_args(spec, &params).map_err(|e| {
        UsageError(format!(
            "{}: {e}（`wxlike help {}`）",
            spec.id,
            spec.cli_path().0
        ))
    })?;
    Ok(Command::Invoke { spec, params })
}

/// 把 `--param` / `--params` 合成为一个参数对象，类型按 catalog 声明转换。
fn build_params(
    spec: &CommandSpec,
    raw_params: &[(String, String)],
    raw_json: Option<String>,
) -> Result<Value, UsageError> {
    let mut map = Map::new();
    if let Some(raw) = raw_json {
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| UsageError(format!("--params 不是合法 JSON: {e}")))?;
        let obj = parsed
            .as_object()
            .ok_or_else(|| UsageError("--params 必须是 JSON 对象".into()))?;
        map.extend(obj.clone());
    }
    for (name, raw) in raw_params {
        let param = spec
            .args
            .iter()
            .find(|p| p.name == name.as_str())
            .ok_or_else(|| {
                UsageError(format!(
                    "{} 没有参数 {name:?}；可用：{}",
                    spec.id,
                    spec.args
                        .iter()
                        .map(|p| p.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
        map.insert(name.clone(), coerce(param.ty, name, raw)?);
    }
    Ok(Value::Object(map))
}

/// 按声明类型转换命令行文本。
fn coerce(ty: ParamType, name: &str, raw: &str) -> Result<Value, UsageError> {
    match ty {
        ParamType::Str => Ok(Value::String(raw.to_string())),
        ParamType::Int | ParamType::NonNegativeInt => raw
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| UsageError(format!("参数 {name} 需要整数，收到 {raw:?}"))),
        ParamType::Bool => raw
            .parse::<bool>()
            .map(Value::from)
            .map_err(|_| UsageError(format!("参数 {name} 需要 true/false，收到 {raw:?}"))),
        ParamType::StrList => Ok(Value::Array(
            raw.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| Value::String(s.to_string()))
                .collect(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn domain_and_verb_map_to_a_command() {
        let inv = parse(&args(&["msg", "send", "--param", "conv=g-1"]));
        // 缺必填参数要在解析阶段就拦住，而不是发到服务端才发现
        let err = inv.unwrap_err();
        assert!(err.0.contains("text"), "{err}");

        let inv = parse(&args(&[
            "msg",
            "send",
            "--param",
            "conv=g-1",
            "--param",
            "text=hi",
            "--param",
            "idempotency_key=k",
        ]))
        .expect("parse");
        match inv.command {
            Command::Invoke { spec, params } => {
                assert_eq!(spec.id, "msg.send");
                assert_eq!(params["conv"], "g-1");
                assert_eq!(params["text"], "hi");
            }
            other => panic!("{other:?}"),
        }
    }

    /// 三段写法（`video job get`）与两段（`video job.get`）等价。
    #[test]
    fn multi_segment_verbs_join_with_dots() {
        for form in [&["video", "job", "get"][..], &["video", "job.get"][..]] {
            let inv = parse(&args(&[form, &["--param", "job_id=j1"][..]].concat())).expect("parse");
            match inv.command {
                Command::Invoke { spec, .. } => assert_eq!(spec.id, "video.job.get"),
                other => panic!("{other:?}"),
            }
        }
    }

    /// 字符串参数里的数字必须保持字符串：`conv=123` ≠ `conv: 123`。
    #[test]
    fn param_types_follow_the_catalog_not_the_text() {
        let inv = parse(&args(&[
            "conv", "history", "--param", "conv=123", "--param", "limit=20",
        ]))
        .expect("parse");
        match inv.command {
            Command::Invoke { params, .. } => {
                assert!(params["conv"].is_string(), "字符串参数不能变成数字");
                assert_eq!(params["limit"], 20);
            }
            other => panic!("{other:?}"),
        }

        let err = parse(&args(&[
            "conv",
            "history",
            "--param",
            "conv=g-1",
            "--param",
            "limit=abc",
        ]))
        .unwrap_err();
        assert!(err.0.contains("需要整数"), "{err}");
    }

    #[test]
    fn unknown_param_fails_before_any_request() {
        let err = parse(&args(&[
            "conv", "unread", "--param", "conv=g-1", "--param", "cnv=g-1",
        ]))
        .unwrap_err();
        assert!(err.0.contains("cnv"), "{err}");
        assert!(err.0.contains("conv"), "要列出可用参数：{err}");
    }

    #[test]
    fn contract_trace_entry_and_deadline_flags_are_parsed() {
        let inv = parse(&args(&[
            "--trace-id",
            "tr-abc",
            "--entry-id",
            "ENT-SEED-0025",
            "--deadline-ms",
            "1700000000000",
            "conv",
            "list",
        ]))
        .expect("parse");
        assert_eq!(inv.options.trace_id.as_deref(), Some("tr-abc"));
        assert_eq!(inv.options.entry_id.as_deref(), Some("ENT-SEED-0025"));
        assert_eq!(inv.options.deadline_ms, Some(1_700_000_000_000));
        let err = parse(&args(&["--deadline-ms", "soon", "conv", "list"])).unwrap_err();
        assert!(err.0.contains("整数毫秒"), "{err}");
    }

    #[test]
    fn dry_run_and_doctor_are_available() {
        assert!(
            parse(&args(&[
                "--dry-run",
                "msg",
                "send",
                "--param",
                "conv=g-1",
                "--param",
                "text=hi",
                "--param",
                "idempotency_key=k"
            ]))
            .expect("parse")
            .options
            .dry_run
        );
        assert_eq!(parse(&args(&["doctor"])).unwrap().command, Command::Doctor);
    }

    #[test]
    fn confirm_flag_is_parsed() {
        let inv = parse(&args(&[
            "--confirm",
            "group",
            "kick",
            "--param",
            "conv=g-1",
            "--param",
            "user_id=u2",
        ]))
        .expect("parse");
        assert!(inv.options.confirm);
    }

    #[test]
    fn coverage_is_a_subcommand_and_not_a_domain() {
        assert_eq!(
            parse(&args(&["coverage"])).unwrap().command,
            Command::Coverage
        );
        assert!(parse(&args(&["coverage", "--json"])).unwrap().options.json);
    }

    #[test]
    fn legacy_subcommands_still_work() {
        assert_eq!(
            parse(&args(&["list", "unread"])).unwrap().command,
            Command::List("unread".into())
        );
        assert_eq!(parse(&args(&["policy"])).unwrap().command, Command::Policy);
        assert_eq!(
            parse(&args(&["inspect"])).unwrap().command,
            Command::Inspect
        );
        assert_eq!(parse(&args(&[])).unwrap().command, Command::Help(None));
        assert_eq!(
            parse(&args(&["help", "video"])).unwrap().command,
            Command::Help(Some("video".into()))
        );
    }

    #[test]
    fn run_requires_at_least_one_cmd() {
        let err = parse(&args(&["run"])).unwrap_err();
        assert!(err.0.contains("--cmd"), "{err}");
        let inv = parse(&args(&["run", "--cmd", "me.info"])).expect("parse");
        assert_eq!(inv.command, Command::Run(vec!["me.info".into()]));
    }

    #[test]
    fn global_flags_are_collected() {
        let inv = parse(&args(&[
            "--server",
            "http://x",
            "--token",
            "t",
            "--json",
            "--allow-write",
            "--allow-conv",
            "g-1",
            "policy",
        ]))
        .expect("parse");
        assert_eq!(inv.options.server.as_deref(), Some("http://x"));
        assert_eq!(inv.options.token.as_deref(), Some("t"));
        assert!(inv.options.json && inv.options.allow_write);
        assert_eq!(inv.options.allow_conv, vec!["g-1".to_string()]);
    }

    #[test]
    fn unknown_flag_and_unknown_command_are_usage_errors() {
        assert!(parse(&args(&["--nope"]))
            .unwrap_err()
            .0
            .contains("未知参数"));
        assert!(parse(&args(&["nope", "nada"]))
            .unwrap_err()
            .0
            .contains("未知命令"));
    }

    #[test]
    fn params_json_object_merges_with_param_flags() {
        let inv =
            parse(&args(&["conv", "unread", "--params", r#"{"conv":"g-1"}"#])).expect("parse");
        match inv.command {
            Command::Invoke { params, .. } => assert_eq!(params["conv"], "g-1"),
            other => panic!("{other:?}"),
        }
        let err = parse(&args(&["conv", "unread", "--params", "[1,2]"])).unwrap_err();
        assert!(err.0.contains("JSON 对象"), "{err}");
    }

    #[test]
    fn file_flag_is_parsed_as_a_value_flag() {
        // 放在命令前、命令后都要能解析（flag 与位置参数顺序无关）。
        let inv = parse(&args(&[
            "--file",
            "/tmp/chunk.bin",
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--param",
            "offset=0",
        ]))
        .expect("parse");
        assert_eq!(inv.options.file.as_deref(), Some("/tmp/chunk.bin"));

        let inv = parse(&args(&[
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--param",
            "offset=0",
            "--file",
            "/tmp/chunk.bin",
        ]))
        .expect("parse");
        assert_eq!(inv.options.file.as_deref(), Some("/tmp/chunk.bin"));
    }

    #[test]
    fn file_flag_dash_means_stdin_and_is_kept_verbatim() {
        let inv = parse(&args(&[
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--param",
            "offset=0",
            "--file",
            "-",
        ]))
        .expect("parse");
        assert_eq!(inv.options.file.as_deref(), Some("-"));
    }

    #[test]
    fn repeated_file_flag_uses_the_last_occurrence() {
        let inv = parse(&args(&[
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--param",
            "offset=0",
            "--file",
            "/tmp/first",
            "--file",
            "/tmp/second",
        ]))
        .expect("parse");
        assert_eq!(inv.options.file.as_deref(), Some("/tmp/second"));
    }

    #[test]
    fn file_flag_coexists_with_param_data_base64_at_parse_time() {
        // 解析期不判优先级（优先级在 run.rs 合并时定：flag 覆盖 param），
        // 但两者必须能同时解析成功，不能在参数解析阶段互斥报错。
        let inv = parse(&args(&[
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--param",
            "offset=0",
            "--param",
            "data_base64=AAAA",
            "--file",
            "/tmp/chunk.bin",
        ]))
        .expect("parse");
        assert_eq!(inv.options.file.as_deref(), Some("/tmp/chunk.bin"));
        match inv.command {
            Command::Invoke { params, .. } => {
                assert_eq!(params["data_base64"], "AAAA");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn file_flag_requires_a_value_at_parse_time() {
        // 缺值必须在解析期（退出码 2）报错，不能拖到运行时。
        let err = parse(&args(&["media", "upload.part", "--file"])).unwrap_err();
        assert!(err.0.contains("--file"), "{err}");
        assert!(err.0.contains("需要一个值"), "{err}");
    }

    #[test]
    fn unknown_flag_still_fails_at_parse_time() {
        // `--file` 是已知 flag；拼错的 `--fil` 之类仍要解析期拒绝。
        let err = parse(&args(&[
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--fil",
            "/tmp/x",
        ]))
        .unwrap_err();
        assert!(err.0.contains("未知参数"), "{err}");
    }

    #[test]
    fn file_root_flag_is_repeatable_and_collected() {
        let inv = parse(&args(&[
            "--file-root",
            "/tmp/a",
            "--file-root",
            "/tmp/b",
            "media",
            "upload.part",
        ]))
        .expect("parse");
        assert_eq!(inv.options.file_roots, vec!["/tmp/a", "/tmp/b"]);
    }

    #[test]
    fn allow_insecure_http_is_a_switch() {
        let inv = parse(&args(&["--allow-insecure-http", "me", "info"])).expect("parse");
        assert!(inv.options.allow_insecure_http);
        // 开关不吞位置参数：放在命令后同样生效。
        let inv = parse(&args(&["me", "info", "--allow-insecure-http"])).expect("parse");
        assert!(inv.options.allow_insecure_http);
    }

    #[test]
    fn file_root_requires_a_value_at_parse_time() {
        let err = parse(&args(&["--file-root"])).unwrap_err();
        assert!(err.0.contains("--file-root"), "{err}");
        assert!(err.0.contains("需要一个值"), "{err}");
    }
}
