//! CLI / MCP 共享的命令行传输安全闸与基础传输配置（#681 第 1 项）。
//!
//! 背景：`wxlike-cli`（`crates/cli`）与 `wxlike-mcp`（`crates/mcp`）此前各有一份
//! 明文 HTTP  authority 解析与回环判定，MCP 旧实现允许反斜杠、IPv6 分支未先剥
//! userinfo、错误直接回显原始 URL（可能含口令），且 MCP 没有 `--token` 明文告警。
//! 本模块把**唯一一份**严格实现放在 `wxlike-client`，两个二进制共同调用：
//!
//! - [`parse_http_authority`]：严格解析 `http://` authority（拒反斜杠、最后一个
//!   `@` 切 userinfo、括号 IPv6、拒裸冒号/畸形端口，错误不回显原始 URL）；
//! - [`authority_is_loopback`]：按 `IpAddr` 语义判定回环（非 `starts_with`）；
//! - [`ensure_plaintext_http_allowed`]：非回环明文 `http://` 默认 fail-closed，
//!   `https://`、回环地址与显式 `--allow-insecure-http` 放行；
//! - [`TokenSource`] / [`token_warning_message`] / [`warn_cli_token_once`]：
//!   `--token` 命令行来源的一次性 stderr 告警（进程内 `AtomicBool` 去重），
//!   `WXLIKE_TOKEN` 环境变量来源静默；
//! - [`CliTransportConfig`]：cli/mcp 共同使用的基础传输策略（server / token /
//!   token_source / allow_insecure_http / file_roots）与校验入口。
//!
//! 安全约束：所有面向用户的错误文案只允许出现**脱敏 authority（host:port）**，
//! 绝不包含 userinfo / token / 原始 URL。

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// token 来源：命令行明文 `--token`（会进进程列表/历史）或 `WXLIKE_TOKEN` 环境变量。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TokenSource {
    /// 来自 `--token` 命令行参数：需要一次性明文告警。
    Cli,
    /// 来自 `WXLIKE_TOKEN` 环境变量（或未提供 token）：不告警。
    #[default]
    Env,
}

/// 命令行明文 token 的固定告警文案。绝不包含 token 本身；纯常量便于单测。
pub const CLI_TOKEN_WARNING_MESSAGE: &str =
    "安全提示：--token 明文会出现在进程列表（如 ps）与 shell 历史中，\
     建议改用 WXLIKE_TOKEN 环境变量；本提示不会打印 token 本身。";

/// 仅当 token 来自命令行明文时返回安全告警文案；环境变量来源不告警。
/// 纯函数便于单测；文案固定，绝不包含 token 本身。
pub fn token_warning_message(source: TokenSource) -> Option<&'static str> {
    match source {
        TokenSource::Cli => Some(CLI_TOKEN_WARNING_MESSAGE),
        TokenSource::Env => None,
    }
}

/// 进程内只告警一次：CLI `run --cmd` 多条命令会反复进入执行器构造，
/// MCP 进程也只应提示一次，不能每条都刷屏。`compare_exchange` 失败说明已告警过，
/// 属预期去重而非吞错。
static CLI_TOKEN_WARNING_SHOWN: AtomicBool = AtomicBool::new(false);

/// 进程内一次性 stderr 告警；重复调用直接忽略（去重）。
pub fn warn_cli_token_once(message: &str) {
    if CLI_TOKEN_WARNING_SHOWN
        .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        eprintln!("{message}");
    }
}

/// 按 token 来源告警：仅 [`TokenSource::Cli`] 打印一次，[`TokenSource::Env`] 静默。
pub fn warn_token_source_once(source: TokenSource) {
    if let Some(message) = token_warning_message(source) {
        warn_cli_token_once(message);
    }
}

/// 严格解析出的 `http://` authority（仅用于明文 HTTP 安全判定与脱敏展示）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpAuthority {
    /// 不含 userinfo 的主机（IPv6 保留方括号）。
    pub host: String,
    /// 端口（缺省为 `None`）。
    pub port: Option<u16>,
}

impl HttpAuthority {
    /// 不含 userinfo 的安全展示形式（`host:port`），避免把 `user:pass@` 打进错误。
    pub fn display(&self) -> String {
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
///
/// 错误只返回固定原因短语（`&'static str`），**不回显原始 URL**（可能含 userinfo 口令）。
pub fn parse_http_authority(server: &str) -> Result<HttpAuthority, &'static str> {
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
pub fn authority_is_loopback(auth: &HttpAuthority) -> bool {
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

/// 明文 HTTP 闸拒绝结果。[`Display`] 文案始终脱敏：只含固定原因或 `host:port`，
/// 绝不包含 userinfo / token / 原始 URL。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaintextHttpError {
    message: String,
}

impl fmt::Display for PlaintextHttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PlaintextHttpError {}

/// 非回环明文 `http://` 拒绝；`https://` 与回环地址（`127.0.0.0/8`、`::1`、
/// `localhost`）放行。`explicit_allow`（`--allow-insecure-http`）是唯一显式旁路。
///
/// 与旧 CLI 实现逐字对齐的用户可见文案；调用方负责打印与映射退出码
/// （CLI → usage=2，MCP → stderr + 退出 2）。
pub fn ensure_plaintext_http_allowed(
    server: &str,
    explicit_allow: bool,
) -> Result<(), PlaintextHttpError> {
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
            return Err(PlaintextHttpError {
                message: format!(
                    "拒绝明文 HTTP 地址：{reason}；如确需访问请显式加 --allow-insecure-http（风险自担），或改用 https://。"
                ),
            });
        }
    };
    if authority_is_loopback(&auth) {
        return Ok(());
    }
    Err(PlaintextHttpError {
        message: format!(
            "拒绝明文 HTTP 到非回环地址 {}：token 会以明文传输，可被窃听/篡改。\
             回环地址（127.0.0.0/8、::1、localhost）默认允许；如确需访问非回环明文 HTTP，\
             请显式加 --allow-insecure-http（风险自担），或改用 https://。",
            auth.display()
        ),
    })
}

/// CLI / MCP 共同使用的基础传输策略：服务端地址、token 及其来源、明文 HTTP 开关、
/// 本地文件读根。两个二进制各自解析参数后构造本类型，再走同一套校验入口。
#[derive(Clone, Debug, Default)]
pub struct CliTransportConfig {
    /// 服务端 base URL（`http://` / `https://`）。
    pub server: String,
    /// 生效 token（`--token` 或 `WXLIKE_TOKEN` 解析后）。
    pub token: Option<String>,
    /// token 来源：决定是否打印一次性明文告警。
    pub token_source: TokenSource,
    /// 显式允许非回环明文 `http://`（`--allow-insecure-http`）；默认 fail-closed。
    pub allow_insecure_http: bool,
    /// 本地文件读根白名单（`--file-root` / `WXLIKE_FILE_ROOT`）；空 = 拒绝读本地文件。
    pub file_roots: Vec<PathBuf>,
}

impl CliTransportConfig {
    /// 以服务端地址构造默认配置（token/开关/读根随后用 builder 注入）。
    pub fn new(server: impl Into<String>) -> Self {
        Self {
            server: server.into(),
            ..Self::default()
        }
    }

    /// 注入 token 与其来源。
    pub fn with_token(mut self, token: Option<String>, source: TokenSource) -> Self {
        self.token = token;
        self.token_source = source;
        self
    }

    /// 注入显式明文 HTTP 开关。
    pub fn with_allow_insecure_http(mut self, allow_insecure_http: bool) -> Self {
        self.allow_insecure_http = allow_insecure_http;
        self
    }

    /// 注入本地文件读根列表。
    pub fn with_file_roots(mut self, file_roots: Vec<PathBuf>) -> Self {
        self.file_roots = file_roots;
        self
    }

    /// 明文 HTTP 安全闸（cli/mcp 唯一共享校验入口）。
    pub fn validate_plaintext_http(&self) -> Result<(), PlaintextHttpError> {
        ensure_plaintext_http_allowed(&self.server, self.allow_insecure_http)
    }

    /// 按 token 来源打印一次性 stderr 告警；env 来源静默。
    pub fn warn_token_once(&self) {
        warn_token_source_once(self.token_source);
    }

    /// 解析 token：命令行 `--token` 优先（来源 [`TokenSource::Cli`]），
    /// 缺省回退 `WXLIKE_TOKEN` 环境变量（来源 [`TokenSource::Env`]）。
    pub fn resolve_token(cli_token: Option<String>) -> (Option<String>, TokenSource) {
        Self::resolve_token_from(cli_token, std::env::var("WXLIKE_TOKEN").ok())
    }

    /// 纯函数版 token 解析（env 值由调用方注入，便于单测与复用）。
    pub fn resolve_token_from(
        cli_token: Option<String>,
        env_token: Option<String>,
    ) -> (Option<String>, TokenSource) {
        match cli_token {
            Some(token) => (Some(token), TokenSource::Cli),
            None => match env_token {
                Some(token) => (Some(token), TokenSource::Env),
                None => (None, TokenSource::Env),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── #681 第 1 项：必配安全向量（共享实现唯一一份，cli/mcp 接线另测） ──

    #[test]
    fn backslash_authority_confusion_is_rejected() {
        let err = ensure_plaintext_http_allowed("http://evil.com\\@127.0.0.1", false)
            .expect_err("反斜杠混淆必须拒绝");
        assert!(err.to_string().contains("反斜杠"), "{err}");
        // 错误文案不得回显原始 URL（其中可能含 userinfo）。
        assert!(!err.to_string().contains("evil.com"), "{err}");
        assert!(!err.to_string().contains('\\'), "{err}");
    }

    #[test]
    fn userinfo_secret_is_rejected_and_never_echoed() {
        let raw = "http://user:secret@example.com";
        let err = ensure_plaintext_http_allowed(raw, false).expect_err("公网明文必须拒绝");
        let text = err.to_string();
        assert!(text.contains("明文 HTTP"), "{text}");
        assert!(!text.contains("secret"), "错误不得含口令：{text}");
        assert!(!text.contains("user:"), "错误不得含 userinfo：{text}");
        assert!(
            text.contains("example.com"),
            "应只展示脱敏 host:port：{text}"
        );

        // 解析层同样只暴露脱敏 authority。
        let auth = parse_http_authority(raw).expect("语法可解析但安全闸拒绝");
        assert_eq!(auth.display(), "example.com");
        assert!(!auth.display().contains("secret"));
    }

    #[test]
    fn loopback_ipv6_with_userinfo_is_allowed() {
        // userinfo 是 user:pass，真实主机是 [::1] 回环：放行。
        ensure_plaintext_http_allowed("http://user:pass@[::1]:8099", false)
            .expect("回环 IPv6（含 userinfo）应放行");
        let auth = parse_http_authority("http://user:pass@[::1]:8099").unwrap();
        assert_eq!(auth.host, "[::1]");
        assert_eq!(auth.port, Some(8099));
    }

    #[test]
    fn bracket_ipv6_in_userinfo_position_is_rejected() {
        // `[::1]@evil.com`：最后一个 '@' 之后才是真实主机 evil.com，
        // 不得把 userinfo 里的 [::1] 误判为回环。
        let err = ensure_plaintext_http_allowed("http://[::1]@evil.com", false)
            .expect_err("userinfo 位置的 [::1] 不得当回环放行");
        let text = err.to_string();
        assert!(text.contains("evil.com"), "{text}");
        assert!(!text.contains("[::1]"), "脱敏展示不得带 userinfo：{text}");
    }

    #[test]
    fn dotted_prefix_disguised_domain_is_rejected() {
        // 字符串前缀 `127.` 不能当回环：公网域名必须默认拒绝。
        ensure_plaintext_http_allowed("http://127.0.0.1.evil.com", false)
            .expect_err("127.0.0.1.evil.com 是公网域名，必须拒绝");
        ensure_plaintext_http_allowed("http://127.0.0.1.evil.com:8099", false)
            .expect_err("带端口的伪装域名也必须拒绝");
    }

    #[test]
    fn loopback_https_and_explicit_allow_keep_semantics() {
        for ok in [
            "http://127.0.0.1:8099",
            "http://127.0.0.1",
            "http://127.0.0.0",
            "http://127.255.255.255:9",
            "http://localhost:8099",
            "http://localhost",
            "http://[::1]:8099",
            "http://[::1]",
            "http://user@127.0.0.1:8099",
            "http://user@[::1]:8099",
            // https 不在明文拦截范围，即使主机是公网也放行。
            "https://example.com",
            "https://127.0.0.1:8099",
        ] {
            ensure_plaintext_http_allowed(ok, false).unwrap_or_else(|e| panic!("{ok} 应放行：{e}"));
        }
        for bad in [
            "http://192.168.1.5:8099",
            "http://example.com",
            "http://0.0.0.0:8099",
            "http://10.0.0.1:80",
            "http://127.0.0.1.evil.example:8099",
            "http://127.example.com",
            "http://user:pass@evil.com:8099",
            "http://[::1]@evil.com:8099",
            "http://evil.com\\@127.0.0.1:8099",
        ] {
            assert!(
                ensure_plaintext_http_allowed(bad, false).is_err(),
                "{bad} 必须默认拒绝"
            );
            // 显式开关是唯一旁路，且必须显式给出（畸形/混淆地址也由用户自担风险）。
            ensure_plaintext_http_allowed(bad, true)
                .unwrap_or_else(|e| panic!("{bad} 显式 --allow-insecure-http 应放行：{e}"));
        }
    }

    #[test]
    fn malformed_authorities_fail_closed() {
        for bad in [
            "http://127.0.0.1:abc",
            "http://127.0.0.1:99999",
            "http://[::1",
            "http://[::1]:",
            "http://",
            "http://user@",
            "http://:8099",
        ] {
            assert!(
                ensure_plaintext_http_allowed(bad, false).is_err(),
                "{bad} 畸形 authority 必须 fail-closed"
            );
            ensure_plaintext_http_allowed(bad, true)
                .unwrap_or_else(|e| panic!("{bad} 显式开关应放行：{e}"));
        }
        // 带路径/查询/片段的合法回环 URL 仍应放行（authority 之后的部分不影响判定）。
        ensure_plaintext_http_allowed("http://127.0.0.1:8099/extra?x=1#frag", false)
            .expect("authority 之后的路径不影响判定");
    }

    #[test]
    fn parse_authority_distinguishes_userinfo_and_ipv6() {
        let a = parse_http_authority("http://user:pass@[::1]:8099/path").unwrap();
        assert_eq!(a.host, "[::1]");
        assert_eq!(a.port, Some(8099));
        assert_eq!(a.display(), "[::1]:8099");

        let a = parse_http_authority("http://127.0.0.1:8099").unwrap();
        assert_eq!(a.host, "127.0.0.1");
        assert_eq!(a.port, Some(8099));

        // 裸冒号 IPv6（未加括号）拒绝，避免歧义。
        assert!(parse_http_authority("http://::1:8099").is_err());
        // 非 http scheme 不在本解析器范围。
        assert!(parse_http_authority("https://example.com").is_err());
    }

    // ── token 来源枚举与一次性告警 ──

    #[test]
    fn token_warning_only_for_cli_source_and_never_contains_token() {
        let msg = token_warning_message(TokenSource::Cli).expect("CLI 来源必须告警");
        assert!(msg.contains("WXLIKE_TOKEN"), "{msg}");
        assert!(msg.contains("进程列表"), "{msg}");
        assert!(msg.contains("shell 历史"), "{msg}");
        assert!(token_warning_message(TokenSource::Env).is_none());
        assert!(!msg.contains("test-token"));
    }

    #[test]
    fn warn_token_source_once_does_not_panic_and_env_is_silent() {
        // Env 来源不打印（纯函数已保证 None）；Cli 来源走 AtomicBool 去重，
        // 重复调用不得 panic（测试进程内最多打印一次到 stderr）。
        warn_token_source_once(TokenSource::Env);
        warn_token_source_once(TokenSource::Cli);
        warn_token_source_once(TokenSource::Cli);
    }

    #[test]
    fn resolve_token_prefers_cli_then_env() {
        let (token, source) =
            CliTransportConfig::resolve_token_from(Some("cli-t".into()), Some("env-t".into()));
        assert_eq!(token.as_deref(), Some("cli-t"));
        assert_eq!(source, TokenSource::Cli);

        let (token, source) = CliTransportConfig::resolve_token_from(None, Some("env-t".into()));
        assert_eq!(token.as_deref(), Some("env-t"));
        assert_eq!(source, TokenSource::Env);

        let (token, source) = CliTransportConfig::resolve_token_from(None, None);
        assert!(token.is_none());
        assert_eq!(source, TokenSource::Env);
    }

    // ── CliTransportConfig 接线 ──

    #[test]
    fn config_validate_uses_shared_gate_and_sanitizes_errors() {
        let ok = CliTransportConfig::new("http://127.0.0.1:8099")
            .with_token(Some("t".into()), TokenSource::Env);
        ok.validate_plaintext_http().expect("回环放行");

        let bad = CliTransportConfig::new("http://user:secret@example.com")
            .with_token(Some("secret".into()), TokenSource::Cli);
        let err = bad.validate_plaintext_http().expect_err("公网明文拒绝");
        assert!(!err.to_string().contains("secret"), "{err}");

        let allowed = CliTransportConfig::new("http://example.com").with_allow_insecure_http(true);
        allowed.validate_plaintext_http().expect("显式开关放行");
    }

    #[test]
    fn config_warn_token_once_follows_source() {
        let cli = CliTransportConfig::new("http://127.0.0.1:1")
            .with_token(Some("t".into()), TokenSource::Cli);
        cli.warn_token_once(); // 进程内一次性，重复调用去重

        let env = CliTransportConfig::new("http://127.0.0.1:1")
            .with_token(Some("t".into()), TokenSource::Env);
        env.warn_token_once(); // env 来源静默
    }
}
