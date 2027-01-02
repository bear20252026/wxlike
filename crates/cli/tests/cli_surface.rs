//! 端到端：真的跑二进制、真的连一个本地 HTTP 桩。
//!
//! 单测只能证明"函数对"，证明不了"退出码与 stdout 形状对"——而脚本只认这两个。
//! 这里刻意不 mock 网络库：桩服务器就是一个 20 行的 TcpListener，够用且没有依赖。

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::process::{Command, Stdio};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_wxlike-cli"))
}

/// 起一个"你说什么我都回这个 JSON"的桩，返回 base url。
fn stub_server(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    std::thread::spawn(move || {
        for mut sock in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}")
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = bin().args(args).output().expect("spawn");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn list_lists_every_command_without_a_server() {
    let (code, stdout, _) = run(&["list"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("msg.send"), "{stdout}");
    // #316：relations 第一批 +6 条好友命令（26 → 32）；#317：第二批 +7 → 39；#318：群管理 +3 → 42；#319：媒体 +7 → 49；#318 缺口收口 +1 → 50；
    // media.upload.part 分片上传执行链接入 catalog → 51；B2 新增秘密密文/typing/已读回执/合并转发 → 55。
    assert_eq!(stdout.lines().count(), 55, "每条命令一行：{stdout}");
    assert!(
        stdout.contains("friend.list")
            && stdout.contains("friend.request.accept")
            && stdout.contains("friend.requests.outgoing"),
        "#316 的好友命令没出现在 list 里：{stdout}"
    );
}

#[test]
fn help_is_generated_from_the_catalog() {
    let (code, stdout, _) = run(&["help", "video"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("wxlike video job.get"), "{stdout}");
    assert!(stdout.contains("--param job_id=<string> 必填"), "{stdout}");
}

#[test]
fn usage_errors_exit_with_2() {
    for bad in [
        vec!["nope", "nada"],
        vec!["conv", "unread", "--param", "cnv=g-1"],
        vec!["--nope"],
        vec!["me", "info", "--fil", "/tmp/x"],
        vec!["media", "upload.part", "--file"],
        vec!["run"],
    ] {
        let (code, _, stderr) = run(&bad);
        assert_eq!(code, 2, "{bad:?} 应当是用法的错: {stderr}");
        assert!(!stderr.is_empty(), "用法错误必须有提示");
    }
}

/// 没 token 就执行 = 配置错误（2），而不是网络错误（6）。
#[test]
fn missing_token_is_a_config_error_not_a_network_error() {
    let (code, _, stderr) = run(&["me", "info"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("token"), "{stderr}");
}

#[test]
fn json_output_is_one_line_and_parseable() {
    let base = stub_server(r#"{"user_id":"u1","name":"alice","devices":[]}"#);
    let (code, stdout, stderr) = run(&[
        "--server",
        &base,
        "--token",
        "test-token",
        "--json",
        "me",
        "info",
    ]);
    assert_eq!(code, 0, "{stderr}");
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "机器输出必须单行：{stdout}");
    // contract-v1：机器输出是 ActionResult（action_id + status + data + completed_at_ms）
    let v: serde_json::Value = serde_json::from_str(lines[0]).expect("json");
    assert_eq!(v["action_id"], "me.info");
    assert_eq!(v["status"], "ok");
    assert_eq!(v["data"]["user_id"], "u1", "{v}");
    assert!(v["completed_at_ms"].as_u64().is_some(), "要带完成时间：{v}");
}

/// 权限拒绝发生在发请求之前：给一个连不上的地址，退出码必须是 3 而不是 6。
#[test]
fn denied_call_exits_with_3_before_any_request() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "conv",
        "unread",
        "--param",
        "conv=g-1",
    ]);
    assert_eq!(code, 3, "{stderr}");
    assert!(stderr.contains("not allowed"), "{stderr}");
}

/// `--read-only` 压过环境变量：写命令被拒，退出码 3。
#[test]
fn read_only_flag_wins_over_env_grants() {
    let out = bin()
        .env("WXLIKE_AGENT_ALLOW_CONV", "g-1")
        .env("WXLIKE_AGENT_ALLOW_WRITE", "1")
        .env("WXLIKE_TOKEN", "test-token")
        .env("WXLIKE_SERVER", "http://127.0.0.1:1")
        .args([
            "--read-only",
            "msg",
            "send",
            "--param",
            "conv=g-1",
            "--param",
            "text=hi",
            "--param",
            "idempotency_key=k",
        ])
        .output()
        .expect("spawn");
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// scope 闸门在发请求之前生效：地址不可达 → 仍然必须是 3（权限），不是 6（网络）。
#[test]
fn scope_gate_denies_before_any_request() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--actor",
        "u-alice",
        "--session-id",
        "s-1",
        "--scope",
        "conv:g-1",
        "conv",
        "unread",
        "--param",
        "conv=g-2",
    ]);
    assert_eq!(code, 3, "{stderr}");
    assert!(stderr.contains("missing scope"), "{stderr}");
    assert!(stderr.contains("g-2"), "{stderr}");
}

/// `wxlike auth` 是自查入口：给 scope 就列出逐命令判定，不给就是用法错误。
#[test]
fn auth_report_lists_each_command_verdict() {
    let (code, stdout, stderr) = run(&[
        "auth",
        "--actor",
        "u-alice",
        "--session-id",
        "s-1",
        "--scope",
        "conv:g-1",
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("actor=u-alice"), "{stdout}");
    assert!(stdout.contains("conv.unread"), "{stdout}");
    assert!(
        stdout
            .lines()
            .filter(|l| l.contains("允许") || l.contains("拒绝"))
            .count()
            >= 32,
        "每条命令一行：{stdout}"
    );

    let (code, _, stderr) = run(&["auth"]);
    assert_eq!(code, 2, "没配 scope 是用法问题：{stderr}");
    assert!(stderr.contains("--scope"), "{stderr}");
}

/// `coverage` 是"支持全业务"的可验证形态：缺口必须写清负责组与 issue。
#[test]
fn coverage_report_lists_every_domain_and_gap_owner() {
    let (code, stdout, stderr) = run(&["coverage"]);
    assert_eq!(code, 0, "{stderr}");
    for domain in [
        "messaging",
        "relations",
        "content",
        "media",
        "payment",
        "miniprogram",
        "service",
        "admin",
    ] {
        assert!(stdout.contains(domain), "覆盖表漏了域 {domain}");
    }
    assert!(stdout.contains("阻塞于 G14 #176"), "{stdout}");

    let (code, stdout, stderr) = run(&["coverage", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    // #316：automated 26 → 32；#317：→ 39；#318：→ 42；#319：七条媒体命令各登记一条 media 入口 → 49；缺口收口翻一条 messaging 入口 → 50；
    // media.upload.part 分片上传补登记一条 media automated 入口 → 51；B2 四条 → 55。
    assert_eq!(v["summary"]["automated"], 55);
    assert_eq!(v["domains"].as_array().map(Vec::len), Some(8));
}

/// 危险动作：没有 `--confirm` 时只打印计划，退出码 7，且不发请求。
#[test]
fn dangerous_action_stops_for_confirmation_with_exit_7() {
    let (code, stdout, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-conv",
        "g-1",
        "--allow-destructive",
        "--json",
        "group",
        "kick",
        "--param",
        "conv=g-1",
        "--param",
        "user_id=u2",
    ]);
    assert_eq!(code, 7, "{stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["confirmation_required"], true);
    assert_eq!(v["plan"]["action_id"], "group.kick");
    assert_eq!(v["plan"]["params"]["user_id"], "u2");
    assert_eq!(
        v["plan"]["digest"].as_str().map(str::len),
        Some(64),
        "计划要带规范参数摘要：{v}"
    );
    assert!(v["hint"].as_str().expect("hint").contains("--confirm"));
}

/// 加了 `--confirm` 才真的发请求（这里地址不可达 → 网络错误 6，说明已经出网）。
#[test]
fn confirmed_action_reaches_the_network() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-conv",
        "g-1",
        "--allow-destructive",
        "--confirm",
        "group",
        "kick",
        "--param",
        "conv=g-1",
        "--param",
        "user_id=u2",
    ]);
    assert_ne!(code, 7, "加 --confirm 后不该再停在确认：{stderr}");
    assert!(
        stderr.contains("connect") || code == 6,
        "应当已经尝试出网：{code} {stderr}"
    );
}

/// dry-run：没有 token、地址不可达也能出计划，且退出 0（只计划，不落账）。
#[test]
fn dry_run_plans_without_credentials_or_network() {
    let (code, stdout, stderr) = run(&[
        "--dry-run",
        "--json",
        "msg",
        "send",
        "--param",
        "conv=g-1",
        "--param",
        "text=hi",
        "--param",
        "idempotency_key=k",
    ]);
    assert_eq!(code, 0, "dry-run 不需要 token：{stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["mode"], "dry_run");
    assert_eq!(v["confirmation_required"], false);
    assert_eq!(v["plan"]["action_id"], "msg.send");
    assert_eq!(v["plan"]["params"]["text"], "hi");
    assert!(
        v["plan"].get("token").is_none(),
        "dry-run 不该签发令牌：{v}"
    );
}

/// doctor：本机诊断不联网，报告结构稳定；token 只报"是否配置"。
#[test]
fn doctor_reports_local_state_without_network() {
    let (code, stdout, stderr) = run(&["doctor", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["report"], "wxlike-cli doctor");
    // #316：catalog 命令数 26 → 32；#317：→ 39；#318：→ 42；#319：→ 49；缺口收口 → 50；
    // media.upload.part 接入 → 51；B2 四条 → 55。
    assert_eq!(v["catalog"]["commands"], 55);
    assert!(
        v["coverage"]["blocked"].as_u64().is_some(),
        "覆盖统计里的 blocked 必须是数字"
    );
    assert!(v["scope"].as_str().is_some());
    assert!(
        v["warnings"].as_array().is_some(),
        "缺 token 应该是 warning 而不是 problem"
    );
    assert!(v["problems"].as_array().is_some_and(|p| p.is_empty()));

    // 人的形态也给一份
    let (code, stdout, _) = run(&["doctor"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("wxlike-cli doctor"), "{stdout}");
}

/// 非法 scope 是 problem：doctor 必须退出 1，让 CI/脚本能拦住坏配置。
#[test]
fn doctor_fails_on_unparsable_scope() {
    let (code, stdout, _) = run(&[
        "doctor",
        "--json",
        "--scope",
        "conv:* money:*",
        "--session-id",
        "s-1",
    ]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert!(!v["problems"].as_array().expect("problems").is_empty());
}

/// 示例脚本必须只读：出现任何写/破坏性命令就是审计事故的种子。
#[test]
fn example_scripts_stay_read_only() {
    use std::path::Path;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).expect("examples dir").flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("sh") {
            continue;
        }
        checked += 1;
        let text = std::fs::read_to_string(&path).expect("read script");
        assert!(
            text.contains("--json"),
            "{} 应当输出可解析 JSON",
            path.display()
        );
        for spec in wxlike_cmd::CATALOG
            .iter()
            .filter(|s| s.capability != wxlike_cmd::Capability::Read)
        {
            let (domain, verb) = spec.cli_path();
            let needle = format!("{domain} {verb}");
            assert!(
                !text.contains(&needle),
                "{} 里出现了会改数据的命令 {needle}（如确需演示，必须加 --dry-run）",
                path.display()
            );
        }
    }
    assert!(checked >= 3, "示例脚本少于 3 个：{checked}");
}

/// contract-v1 的 deadline：过期就地拒绝（退出码 6 = 超时），不发请求。
#[test]
fn expired_deadline_is_rejected_locally_with_timeout() {
    let (code, stdout, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--deadline-ms",
        "1",
        "--json",
        "me",
        "info",
    ]);
    assert_eq!(code, 6, "超时归 6：{stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["status"], "failed");
    assert_eq!(v["error"]["code"], "timeout");
    assert!(v["completed_at_ms"].as_u64().is_some());
}

/// 非法 trace id 是 usage 错误（2），且错误码来自契约的 invalid_argument。
#[test]
fn illegal_trace_id_is_a_usage_error() {
    let (code, stdout, _) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--trace-id",
        "bad id with spaces",
        "--json",
        "me",
        "info",
    ]);
    assert_eq!(code, 2);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["error"]["code"], "invalid_argument");
}

/// 写命令缺幂等键在本地就被拒（不发请求）：参数校验先于任何网络动作。
#[test]
fn missing_idempotency_key_fails_before_network() {
    let (code, _stdout, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-conv",
        "g-1",
        "--allow-write",
        "--json",
        "msg",
        "send",
        "--param",
        "conv=g-1",
        "--param",
        "text=hi",
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("idempotency_key"), "{stderr}");
}

// ---------------------------------------------------------------- --file flag

/// 起一个捕获请求行与请求体的桩：固定回 200 + UploadProgress，
/// 把每次 `(path, body)` 存进共享 Vec，供断言字节源是否真的到达 handler。
#[allow(clippy::type_complexity)] // 测试桩返回值即该复杂类型；clippy 建议抽 alias，测试代码保持显式
fn stub_capture_upload() -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let cap = captured.clone();
    std::thread::spawn(move || {
        for mut sock in listener.incoming().flatten() {
            let mut buf = Vec::new();
            let mut header_end = None;
            while header_end.is_none() {
                let mut chunk = [0u8; 4096];
                match sock.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                        }
                    }
                }
                if buf.len() > 1_000_000 {
                    break;
                }
            }
            let Some(he) = header_end else {
                continue;
            };
            let header = String::from_utf8_lossy(&buf[..he]);
            if header.to_ascii_lowercase().contains("expect: 100-continue") {
                let _ = sock.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
            }
            let path = header
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .to_string();
            let content_length: usize = header
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap_or(0))
                })
                .unwrap_or(0);
            let mut body = buf[he..].to_vec();
            while body.len() < content_length {
                let mut chunk = [0u8; 4096];
                match sock.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => body.extend_from_slice(&chunk[..n]),
                }
            }
            body.truncate(content_length);
            cap.lock().unwrap().push((path, body.clone()));
            let resp_body =
                r#"{"upload_id":"up_1","offset":0,"declared_size":11,"complete":false}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = sock.write_all(resp.as_bytes());
        }
    });
    (format!("http://{addr}"), captured)
}

/// `--file <path>`：本地文件被 handler 原样读成 PUT body，退出 0。
#[test]
fn file_flag_reads_local_path_and_uploads_raw_bytes() {
    let (base, captured) = stub_capture_upload();
    let root = std::env::temp_dir();
    let path = root.join(format!("wxlike-cli-file-{}.bin", std::process::id()));
    let payload = b"file-bytes-0123456789";
    std::fs::write(&path, payload).expect("write temp file");
    let (code, stdout, stderr) = run(&[
        "--server",
        &base,
        "--token",
        "test-token",
        "--allow-write",
        "--file-root",
        root.to_str().unwrap(),
        "--json",
        "media",
        "upload.part",
        "--param",
        "upload_id=up_1",
        "--param",
        "offset=0",
        "--file",
        path.to_str().unwrap(),
    ]);
    let _ = std::fs::remove_file(&path);
    assert_eq!(code, 0, "{stderr}");
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 1, "应当恰好发出一次 PUT：{reqs:?}");
    let (req_path, body) = &reqs[0];
    assert!(
        req_path.starts_with("/api/v1/uploads/up_1/chunks"),
        "{req_path}"
    );
    assert!(req_path.contains("offset=0"), "{req_path}");
    assert_eq!(body, payload, "本地文件字节应原样作为请求体");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["status"], "ok");
}

/// `--file -`：stdin 管道字节被内联 base64 归一后由 handler 解码上传，退出 0。
#[test]
fn file_flag_dash_reads_piped_stdin_and_uploads_raw_bytes() {
    let (base, captured) = stub_capture_upload();
    let mut child = bin()
        .args([
            "--server",
            &base,
            "--token",
            "test-token",
            "--allow-write",
            "--json",
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--param",
            "offset=0",
            "--file",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let payload = b"stdin-chunk-bytes";
    {
        let mut stdin = child.stdin.take().expect("stdin");
        stdin.write_all(payload).expect("write stdin");
    } // drop 关闭 stdin，触发 EOF
    let out = child.wait_with_output().expect("wait");
    let code = out.status.code().unwrap_or(-1);
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&out.stderr));
    let reqs = captured.lock().unwrap();
    assert_eq!(reqs.len(), 1, "应当恰好发出一次 PUT：{reqs:?}");
    let (req_path, body) = &reqs[0];
    assert!(
        req_path.starts_with("/api/v1/uploads/up_1/chunks"),
        "{req_path}"
    );
    assert_eq!(
        body, payload,
        "stdin 字节应原样作为请求体（经 base64 往返）"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["status"], "ok");
}

/// `--file -` 但 stdin 为空（/dev/null）：本地用法错误，退出 2，不挂起。
#[test]
fn file_flag_dash_with_empty_stdin_is_usage_error() {
    let out = bin()
        .args([
            "media",
            "upload.part",
            "--param",
            "upload_id=up_1",
            "--param",
            "offset=0",
            "--file",
            "-",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("spawn");
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("stdin 没有字节"), "{stderr}");
}

/// `--file <不存在路径>`（在显式读根内）：handler 读盘失败回
/// MEDIA_PART_FILE_NOT_FOUND，退出码 4。
#[test]
fn file_flag_missing_path_reports_media_part_file_not_found_exit_4() {
    let root = std::env::temp_dir();
    let missing = root.join(format!("wxlike-missing-{}.bin", std::process::id()));
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-write",
        "--file-root",
        root.to_str().unwrap(),
        "media",
        "upload.part",
        "--param",
        "upload_id=up_1",
        "--param",
        "offset=0",
        "--file",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(code, 4, "{stderr}");
    assert!(stderr.contains("MEDIA_PART_FILE_NOT_FOUND"), "{stderr}");
}

/// 读根白名单 fail-closed：文件在允许根之外（即便存在）也拒绝，退出非 0，
/// 且错误带 LOCAL_FILE_ROOT_DENIED；符号链接/`..` 逃逸同理在 client 层被挡。
#[test]
fn file_flag_outside_allowed_root_is_denied() {
    let base = std::env::temp_dir().join(format!("wxlike-root-deny-{}", std::process::id()));
    let allowed = base.join("allowed");
    let outside = base.join("outside");
    std::fs::create_dir_all(&allowed).expect("mkdir allowed");
    std::fs::create_dir_all(&outside).expect("mkdir outside");
    let secret = outside.join("secret.bin");
    std::fs::write(&secret, b"secret").expect("write outside file");
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-write",
        "--file-root",
        allowed.to_str().unwrap(),
        "media",
        "upload.part",
        "--param",
        "upload_id=up_1",
        "--param",
        "offset=0",
        "--file",
        secret.to_str().unwrap(),
    ]);
    assert_ne!(code, 0, "根外文件必须被拒：{stderr}");
    assert!(stderr.contains("LOCAL_FILE_ROOT_DENIED"), "{stderr}");
    let _ = std::fs::remove_dir_all(&base);
}

/// 未配置任何读根时，真实文件读取默认拒绝（LOCAL_FILE_READ_DISABLED），
/// 不静默放开到整个文件系统。
#[test]
fn file_flag_without_any_root_is_disabled() {
    let path = std::env::temp_dir().join(format!("wxlike-noroot-{}.bin", std::process::id()));
    std::fs::write(&path, b"x").expect("write");
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-write",
        "media",
        "upload.part",
        "--param",
        "upload_id=up_1",
        "--param",
        "offset=0",
        "--file",
        path.to_str().unwrap(),
    ]);
    assert_ne!(code, 0, "无读根必须 fail-closed：{stderr}");
    assert!(stderr.contains("LOCAL_FILE_READ_DISABLED"), "{stderr}");
    let _ = std::fs::remove_file(&path);
}

/// `--file` 与 `--param data_base64=` 同时给：flag 覆盖 param。
/// 若 data_base64 胜出，handler 会去连 127.0.0.1:1（退出 6）；
/// flag 胜出则先读显式读根内不存在的文件，回 MEDIA_PART_FILE_NOT_FOUND（退出 4）。
#[test]
fn file_flag_overrides_data_base64_param() {
    let root = std::env::temp_dir();
    let missing = root.join(format!(
        "wxlike-override-missing-{}.bin",
        std::process::id()
    ));
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-write",
        "--file-root",
        root.to_str().unwrap(),
        "media",
        "upload.part",
        "--param",
        "upload_id=up_1",
        "--param",
        "offset=0",
        "--param",
        "data_base64=AAAA",
        "--file",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(code, 4, "{stderr}");
    assert!(stderr.contains("MEDIA_PART_FILE_NOT_FOUND"), "{stderr}");
}

/// 非 media 命令传 `--file`：明确报"该命令不支持 --file"，退出 2，不静默忽略。
#[test]
fn non_media_command_rejects_file_flag() {
    let (code, _, stderr) = run(&["me", "info", "--file", "/tmp/x"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("不支持 --file"), "{stderr}");
}

/// `--file` 缺值在解析期就报错（退出 2），不拖到运行时。
#[test]
fn file_flag_without_value_is_parse_usage_error() {
    let (code, _, stderr) = run(&["media", "upload.part", "--file"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("--file"), "{stderr}");
    assert!(stderr.contains("需要一个值"), "{stderr}");
}

// ---------------------------------------------------------------- #655 子线 F
// `run --cmd` 必须并入 invoke_command 同一套流水线（旧实现是旁路）。

/// 越权 scope 经 `run --cmd` 也在发请求前被 AuthGate 拒（退出 3）。
#[test]
fn run_cmd_scope_denied_goes_through_auth_gate() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--actor",
        "u-alice",
        "--session-id",
        "s-1",
        "--scope",
        "conv:g-1",
        "run",
        "--cmd",
        r#"conv.unread={"conv":"g-2"}"#,
    ]);
    assert_eq!(code, 3, "{stderr}");
    assert!(stderr.contains("missing scope"), "{stderr}");
}

/// 需确认的破坏性命令经 `run --cmd` 无 `--confirm` 时停在确认步（退出 7）。
#[test]
fn run_cmd_destructive_without_confirm_stops_at_7() {
    let (code, stdout, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-conv",
        "g-1",
        "--allow-destructive",
        "--json",
        "run",
        "--cmd",
        r#"group.kick={"conv":"g-1","user_id":"u2"}"#,
    ]);
    assert_eq!(code, 7, "{stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["confirmation_required"], true);
    assert_eq!(v["plan"]["action_id"], "group.kick");
}

/// 加了 `--confirm` 后 `run --cmd` 不再停在确认步，而是进入执行/网络阶段。
#[test]
fn run_cmd_confirmed_destructive_reaches_network() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-conv",
        "g-1",
        "--allow-destructive",
        "--confirm",
        "run",
        "--cmd",
        r#"group.kick={"conv":"g-1","user_id":"u2"}"#,
    ]);
    assert_ne!(code, 7, "加 --confirm 后不该再停在确认：{stderr}");
    assert!(
        stderr.contains("connect") || code == 6,
        "应当已经尝试出网：{code} {stderr}"
    );
}

/// 写命令缺幂等键经 `run --cmd` 也被契约层拒（退出 2）。
#[test]
fn run_cmd_write_missing_idempotency_key_rejected() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--allow-conv",
        "g-1",
        "--allow-write",
        "run",
        "--cmd",
        r#"msg.send={"conv":"g-1","text":"hi"}"#,
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("幂等键"), "{stderr}");
}

/// 过期 deadline 经 `run --cmd` 也被契约超时拦截（退出 6），不发请求。
#[test]
fn run_cmd_expired_deadline_times_out() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "--deadline-ms",
        "1",
        "run",
        "--cmd",
        "me.info",
    ]);
    assert_eq!(code, 6, "{stderr}");
}

/// 未知命令 id 经 `run --cmd` 直接退出 4（catalog 没有），不发请求。
#[test]
fn run_cmd_unknown_command_exits_4() {
    let (code, _, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        "test-token",
        "run",
        "--cmd",
        "nope.nada",
    ]);
    assert_eq!(code, 4, "{stderr}");
}

/// 非回环明文 HTTP 默认 fail-closed（退出 2），不静默传输 token。
#[test]
fn non_loopback_plaintext_http_is_rejected_by_default() {
    let (code, _, stderr) = run(&[
        "me",
        "info",
        "--server",
        "http://192.0.2.1:8099",
        "--token",
        "test-token",
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("明文 HTTP"), "{stderr}");
}

/// token 不得出现在错误输出（stdout/stderr）里：连不上服务端时错误体脱敏。
#[test]
fn token_is_not_echoed_in_error_output() {
    let secret = "secret-xyz-123";
    let (code, stdout, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        secret,
        "--json",
        "me",
        "info",
    ]);
    assert_eq!(code, 6, "{stderr}");
    assert!(!stdout.contains(secret), "stdout 不得回显 token：{stdout}");
    assert!(!stderr.contains(secret), "stderr 不得回显 token：{stderr}");
}

/// #655 残余项 3：`--token` 明文来源在 stderr 给安全告警（不进 stdout、不回显 token）；
/// `WXLIKE_TOKEN` 环境变量来源不告警。
#[test]
fn token_warning_for_cli_source_goes_to_stderr_and_env_is_silent() {
    let secret = "cli-secret-abc";
    let (code, stdout, stderr) = run(&[
        "--server",
        "http://127.0.0.1:1",
        "--token",
        secret,
        "me",
        "info",
    ]);
    assert_eq!(code, 6, "{stderr}");
    assert!(
        stderr.contains("WXLIKE_TOKEN"),
        "应提示改用环境变量：{stderr}"
    );
    assert!(
        stderr.contains("进程列表"),
        "应提示进程列表暴露风险：{stderr}"
    );
    assert!(
        !stderr.contains(secret),
        "告警/错误都不得回显 token：{stderr}"
    );
    assert!(
        !stdout.contains("WXLIKE_TOKEN"),
        "告警不得进 stdout：{stdout}"
    );
    assert!(!stdout.contains(secret), "stdout 不得回显 token：{stdout}");

    // env 来源：不打印命令行明文告警，且 token 仍被错误脱敏。
    let out = bin()
        .env("WXLIKE_TOKEN", secret)
        .env("WXLIKE_SERVER", "http://127.0.0.1:1")
        .args(["me", "info"])
        .output()
        .expect("spawn");
    let code = out.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(code, 6, "{stderr}");
    assert!(!stderr.contains("进程列表"), "env 来源不应告警：{stderr}");
    assert!(!stderr.contains(secret), "{stderr}");
}

/// #681：userinfo 口令不得出现在 CLI 错误输出里——共享闸只展示脱敏 authority（host:port）。
#[test]
fn plaintext_guard_does_not_echo_userinfo_secret() {
    let secret = "user-secret-xyz";
    let (code, stdout, stderr) = run(&[
        "me",
        "info",
        "--server",
        &format!("http://user:{secret}@example.com"),
        "--token",
        "test-token",
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("明文 HTTP"), "{stderr}");
    assert!(!stderr.contains(secret), "stderr 不得回显口令：{stderr}");
    assert!(!stdout.contains(secret), "stdout 不得回显口令：{stdout}");
    assert!(!stderr.contains("user:"), "错误不得含 userinfo：{stderr}");
}

/// #655 残余项 3：反斜杠混淆与 `[::1]@evil` userinfo 绕过经二进制也必须被拦（退出 2）。
#[test]
fn plaintext_guard_blocks_backslash_and_userinfo_bypass() {
    for bad in [
        "http://evil.com\\@127.0.0.1:8099",
        "http://[::1]@evil.com:8099",
        "http://user:pass@evil.com:8099",
        "http://127.0.0.1.evil:8099",
    ] {
        let (code, _, stderr) = run(&["me", "info", "--server", bad, "--token", "test-token"]);
        assert_eq!(code, 2, "{bad} 必须被明文 HTTP 闸拒绝：{stderr}");
        assert!(stderr.contains("明文 HTTP"), "{bad}: {stderr}");
        assert!(
            !stderr.contains("pass"),
            "错误不得回显 userinfo 口令：{stderr}"
        );
    }
}
