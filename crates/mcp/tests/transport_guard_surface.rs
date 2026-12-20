//! #681 第 1 项：`wxlike-mcp` 二进制级接线验证。
//!
//! 共享实现（`wxlike_client::transport_guard`）的完整向量在 client crate 单测覆盖；
//! 这里只验证 MCP 进程真的：
//! 1. `--token` 命令行来源走共享一次性告警，且只进 stderr、不含 token 本身；
//! 2. `WXLIKE_TOKEN` 环境变量来源静默（不能误告警）；
//! 3. 明文 HTTP 闸失败时打印 stderr 并退出 2，错误不回显 userinfo/口令；
//! 4. 必配安全向量在二进制入口同样成立（反斜杠 / userinfo / IPv6 / 伪装域名）。
//!
//! 全部用 `--print-tools` 走"构造 Server 后打印目录即退出"的诊断路径，不发网络请求。

use std::process::{Command, Stdio};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wxlike-mcp"))
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = bin()
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("spawn wxlike-mcp");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `--token` 命令行来源：stderr 一次性安全告警（含 WXLIKE_TOKEN/进程列表提示），
/// 不进 stdout，且任何输出都不含 token 本身。
#[test]
fn token_warning_for_cli_source_goes_to_stderr_and_never_echoes_token() {
    let secret = "mcp-cli-secret-xyz";
    let (code, stdout, stderr) = run(&[
        "--print-tools",
        "--server",
        "http://127.0.0.1:1",
        "--token",
        secret,
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains("WXLIKE_TOKEN"),
        "应提示改用环境变量：{stderr}"
    );
    assert!(
        stderr.contains("进程列表"),
        "应提示进程列表暴露风险：{stderr}"
    );
    assert!(!stderr.contains(secret), "告警不得回显 token：{stderr}");
    assert!(
        !stdout.contains("WXLIKE_TOKEN"),
        "告警不得进 stdout（stdout 是协议通道）：{stdout}"
    );
    assert!(!stdout.contains(secret), "stdout 不得回显 token：{stdout}");
}

/// `WXLIKE_TOKEN` 环境变量来源：不打印命令行明文告警，且 token 不出现在输出里。
#[test]
fn env_token_source_is_silent() {
    let secret = "mcp-env-secret-abc";
    let out = bin()
        .env("WXLIKE_TOKEN", secret)
        .args(["--print-tools", "--server", "http://127.0.0.1:1"])
        .stdin(Stdio::null())
        .output()
        .expect("spawn wxlike-mcp");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        !stderr.contains("进程列表"),
        "env 来源不应触发 --token 明文告警：{stderr}"
    );
    assert!(!stderr.contains(secret), "{stderr}");
    assert!(!stdout.contains(secret), "{stdout}");
}

/// 明文闸拒绝：退出 2、stderr 含固定前缀、绝不回显 userinfo 口令或原始 URL。
#[test]
fn plaintext_gate_rejects_userinfo_secret_without_echo() {
    let (code, stdout, stderr) = run(&[
        "--print-tools",
        "--server",
        "http://user:secret@example.com",
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("明文 HTTP"), "{stderr}");
    assert!(!stderr.contains("secret"), "错误不得含口令：{stderr}");
    assert!(!stderr.contains("user:"), "错误不得含 userinfo：{stderr}");
    assert!(
        stderr.contains("example.com"),
        "应只展示脱敏 host:port：{stderr}"
    );
    assert!(
        stdout.is_empty(),
        "闸失败时不得打印 tools 到 stdout：{stdout}"
    );
}

/// 必配向量在 MCP 二进制入口的接线：反斜杠混淆 / `[::1]@evil` / 伪装域名拒绝；
/// 回环 IPv6 带 userinfo 放行；显式开关是唯一旁路。
#[test]
fn required_authority_vectors_hold_at_binary_entry() {
    for bad in [
        "http://evil.com\\@127.0.0.1",
        "http://[::1]@evil.com",
        "http://127.0.0.1.evil.com",
    ] {
        let (code, _, stderr) = run(&["--print-tools", "--server", bad]);
        assert_eq!(code, 2, "{bad} 必须被拒：{stderr}");
        assert!(stderr.contains("明文 HTTP"), "{bad}: {stderr}");
    }

    // 回环 IPv6（userinfo 为 user:pass）默认放行。
    let (code, _, stderr) = run(&["--print-tools", "--server", "http://user:pass@[::1]:8099"]);
    assert_eq!(code, 0, "回环 IPv6 应放行：{stderr}");

    // 显式 --allow-insecure-http 放行公网明文（用户显式承担风险）。
    let (code, _, stderr) = run(&[
        "--print-tools",
        "--allow-insecure-http",
        "--server",
        "http://example.com:8099",
    ]);
    assert_eq!(code, 0, "显式开关应放行：{stderr}");
}
