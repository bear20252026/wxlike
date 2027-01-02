//! P0 安全修复：`platform.file.read_chunk` 从"任意路径读"改为
//! **句柄令牌 + 允许根白名单**（`platform.file.open/read_chunk/close`）。
//!
//! 本文件走真实 `core_dispatch` 路由（`dispatch` + mock AppHandle + AppState），
//! 钉住 Rust 侧授权边界（前端拦截不是安全边界）：
//! 1. `/etc/passwd`、`../` 逃逸、符号链接越界 → 权限类错误（FORBIDDEN），绝不成功；
//! 2. 伪造/过期句柄、close 后再读 → NOT_FOUND；
//! 3. 旧 `path` 入参 → VALIDATION（breaking：必须先 open）；
//! 4. 允许根内正常文件 open→read→close 往返成功，close 幂等；
//! 5. 新 action 已登记进能力目录。
//!
//! 纯句柄表逻辑（TTL/LRU/grant/规范化）在 `src/app_state/file_handles.rs` 单测；
//! 本文件只覆盖经 dispatch 的线协议行为。

use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{dispatch, CoreRequest, CoreState, IMPLEMENTED_ACTIONS};
use wxlike_ui_lib::AppState;

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

fn request(action: &str, params: Value) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("p0-file-handle-{action}"),
        idempotency_key: None,
        params,
    }
}

fn boot() -> (MockApp, MockHandle) {
    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    app.manage(AppState::new("http://127.0.0.1:1"));
    let handle = app.handle().clone();
    (app, handle)
}

fn call(app: &MockHandle, action: &str, params: Value) -> Value {
    let handle = app.clone();
    let req = request(action, params);
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, req)).unwrap()
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn ok_data<'a>(reply: &'a Value, what: &str) -> &'a Value {
    assert_eq!(reply["ok"], json!(true), "{what} 必须成功，实际：{reply}");
    reply
        .get("data")
        .unwrap_or_else(|| panic!("{what} 成功信封必须带 data：{reply}"))
}

fn error_code(reply: &Value, what: &str) -> String {
    assert_eq!(
        reply["ok"],
        json!(false),
        "{what} 必须失败，不许伪造成功：{reply}"
    );
    reply["error"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("{what} 失败信封必须带 error.code：{reply}"))
        .to_string()
}

/// 唯一临时目录（位于系统 temp 根内，因此是合法允许根）。
fn temp_dir(tag: &str) -> std::path::PathBuf {
    let uniq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "wxlike-bridge-file-{tag}-{}-{uniq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn arbitrary_absolute_path_is_denied() {
    let (_app, handle) = boot();
    #[cfg(unix)]
    {
        let reply = call(
            &handle,
            "platform.file.open",
            json!({"path": "/etc/passwd"}),
        );
        let code = error_code(&reply, "open /etc/passwd");
        assert_eq!(code, "FORBIDDEN", "任意绝对路径必须被 Rust 侧拒绝：{reply}");
        assert_ne!(code, "NOT_IMPLEMENTED");
    }
}

#[test]
fn dotdot_escape_is_denied() {
    let dir = temp_dir("dotdot");
    let (_app, handle) = boot();
    // 从允许根内拼足够多的 `..` 爬到文件系统根，再指向 /etc/passwd；
    // canonicalize 后真实路径落在允许根之外，必须被拒（兼容任意深度 TMPDIR）。
    let mut escape = dir.clone();
    for _ in 0..16 {
        escape = escape.join("..");
    }
    escape = escape.join("etc/passwd");
    let reply = call(
        &handle,
        "platform.file.open",
        json!({"path": escape.to_string_lossy()}),
    );
    let code = error_code(&reply, "open ../ 逃逸");
    assert_eq!(code, "FORBIDDEN", "../ 逃逸必须被拒：{reply}");
    let _ = std::fs::remove_dir_all(&dir);
}

// 符号链接越界用例依赖 Unix 风格的 /etc/passwd 作为"允许根之外的真实文件"；
// Windows 上允许根是 app data/cache/temp，需另选系统文件，本机 CI 为 Linux，故仅 unix 跑。
#[cfg(unix)]
#[test]
fn symlink_escape_is_denied() {
    let dir = temp_dir("symlink");
    let link = dir.join("link-to-outside");
    std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();

    let (_app, handle) = boot();
    let reply = call(
        &handle,
        "platform.file.open",
        json!({"path": link.to_string_lossy()}),
    );
    let code = error_code(&reply, "open 符号链接越界");
    assert_eq!(code, "FORBIDDEN", "符号链接指向允许根之外必须被拒：{reply}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn forged_handle_is_rejected() {
    let (_app, handle) = boot();
    let reply = call(
        &handle,
        "platform.file.read_chunk",
        json!({"handle": 999_999_u64, "offset": 0, "length": 16}),
    );
    let code = error_code(&reply, "read_chunk 伪造句柄");
    assert_eq!(code, "NOT_FOUND", "伪造句柄必须 NOT_FOUND：{reply}");
}

#[test]
fn legacy_path_parameter_is_rejected_with_validation() {
    let (_app, handle) = boot();
    // 旧契约 {path,offset,length} 已 breaking：必须先 open 拿 handle。
    let reply = call(
        &handle,
        "platform.file.read_chunk",
        json!({"path": "/etc/passwd", "offset": 0, "length": 16}),
    );
    let code = error_code(&reply, "read_chunk 旧 path 入参");
    assert_eq!(code, "VALIDATION", "仍传 path 必须显式 VALIDATION：{reply}");
}

#[test]
fn open_missing_file_returns_not_found() {
    let dir = temp_dir("missing");
    let (_app, handle) = boot();
    let reply = call(
        &handle,
        "platform.file.open",
        json!({"path": dir.join("nope.txt").to_string_lossy()}),
    );
    let code = error_code(&reply, "open 不存在文件");
    assert_eq!(code, "NOT_FOUND");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_read_close_roundtrip_inside_allowed_root() {
    let dir = temp_dir("happy");
    let file = dir.join("hello.txt");
    std::fs::write(&file, b"hello bridge file").unwrap();

    let (_app, handle) = boot();

    // open → 句柄 + 规范化路径 + size。
    let opened = ok_data(
        &call(
            &handle,
            "platform.file.open",
            json!({"path": file.to_string_lossy()}),
        ),
        "open 允许根内文件",
    )
    .clone();
    let handle_id = opened["handle"]
        .as_u64()
        .unwrap_or_else(|| panic!("open 必须返回 u64 handle：{opened}"));
    assert!(handle_id > 0);
    // "hello bridge file" 共 17 字节（hello=5 + 空格 + bridge=6 + 空格 + file=4）。
    assert_eq!(opened["size"], json!(17));

    // 第一次读 5 字节：eof=false，base64 解码为 "hello"。
    let chunk1 = ok_data(
        &call(
            &handle,
            "platform.file.read_chunk",
            json!({"handle": handle_id, "offset": 0, "length": 5}),
        ),
        "read_chunk 第一段",
    )
    .clone();
    assert_eq!(chunk1["eof"], json!(false));
    let b64 = chunk1["base64"].as_str().unwrap();
    let decoded = base64_decode(b64);
    assert_eq!(decoded, b"hello");

    // 读到尾：eof=true。
    let chunk2 = ok_data(
        &call(
            &handle,
            "platform.file.read_chunk",
            json!({"handle": handle_id, "offset": 5, "length": 1024}),
        ),
        "read_chunk 尾段",
    )
    .clone();
    assert_eq!(chunk2["eof"], json!(true));
    assert_eq!(
        base64_decode(chunk2["base64"].as_str().unwrap()),
        b" bridge file"
    );

    // offset 越界 → VALIDATION（不是 NotImpl）。
    let over = call(
        &handle,
        "platform.file.read_chunk",
        json!({"handle": handle_id, "offset": 999_999, "length": 16}),
    );
    assert_eq!(error_code(&over, "offset 越界"), "VALIDATION");

    // close → closed=true；重复 close 幂等 closed=false。
    let closed = ok_data(
        &call(&handle, "platform.file.close", json!({"handle": handle_id})),
        "close",
    )
    .clone();
    assert_eq!(closed["closed"], json!(true));
    let closed_again = ok_data(
        &call(&handle, "platform.file.close", json!({"handle": handle_id})),
        "重复 close",
    )
    .clone();
    assert_eq!(closed_again["closed"], json!(false));

    // close 后再读 → NOT_FOUND。
    let after = call(
        &handle,
        "platform.file.read_chunk",
        json!({"handle": handle_id, "offset": 0, "length": 16}),
    );
    assert_eq!(error_code(&after, "close 后读"), "NOT_FOUND");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_handle_actions_are_advertised_in_catalog() {
    for action in [
        "platform.file.open",
        "platform.file.read_chunk",
        "platform.file.close",
    ] {
        assert!(
            IMPLEMENTED_ACTIONS.contains(&action),
            "{action} 必须让 UI 能发现"
        );
    }
}

fn base64_decode(s: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .expect("测试 base64 必须合法")
}
