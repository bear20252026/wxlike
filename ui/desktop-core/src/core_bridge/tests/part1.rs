#[cfg(test)]
use super::super::*;
#[cfg(test)]
use super::*;
#[cfg(test)]
use base64::Engine as _;

#[test]
fn send_dedupe_failure_and_unknown_shape_are_not_persisted() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = TempDedupeDir::new("no-cache-fail");
    let core = CoreState::new_with_dedupe_dir(dir.path()).unwrap();
    let key = ("d-c".to_string(), "k-err-disk".to_string());
    let attempts = AtomicUsize::new(0);

    let err = core.send_dedupe(Some(&key), || {
        attempts.fetch_add(1, Ordering::SeqCst);
        Err(BridgeError::Offline("模拟网络失败".into()))
    });
    assert!(err.is_err(), "首次失败必须如实返回错误");
    assert_eq!(
        dir.read_disk()["records"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0),
        0,
        "Err 结果不得落盘"
    );

    // 未知响应形状（state 非 SERVER_ACCEPTED/LOCAL_QUEUED）同样 abort、不落盘。
    let key2 = ("d-c".to_string(), "k-weird".to_string());
    let weird = core
        .send_dedupe(Some(&key2), || {
            Ok(json!({ "msg_id": "m-weird", "state": "WHATEVER" }))
        })
        .unwrap();
    assert_eq!(weird["state"], json!("WHATEVER"));
    assert_eq!(
        dir.read_disk()["records"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0),
        0,
        "未知形状不得缓存/落盘"
    );

    // 失败后重试成功：允许重发并落盘。
    let ok = core
        .send_dedupe(Some(&key), || {
            attempts.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "msg_id": "m-ok", "state": "SERVER_ACCEPTED" }))
        })
        .unwrap();
    assert_eq!(ok["msg_id"], json!("m-ok"));
    assert_eq!(attempts.load(Ordering::SeqCst), 2, "失败后必须允许重试");
    let disk = dir.read_disk();
    assert_eq!(disk["records"].as_array().unwrap().len(), 1);
    assert_eq!(disk["records"][0]["msg_id"], json!("m-ok"));
}

#[test]
fn send_dedupe_stale_marker_is_claimed_after_lease() {
    let dir = TempDedupeDir::new("stale-marker");
    let store = SendDedupeStore::new(dir.path()).unwrap();
    let key = ("d-c".to_string(), "k-stale".to_string());

    assert!(matches!(
        store.claim(&key, 1000).unwrap(),
        SendDedupeClaim::Leader
    ));

    // 模拟持有者崩溃：marker 时间戳拨到租约（120s）之外。
    let path = dir.path().join("send_dedupe.json");
    let mut disk: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    disk["markers"][0]["started_at_ms"] = json!(0);
    std::fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();

    // 新实例（新"进程"）应能接管过期 marker，而不是永久等待。
    let store2 = SendDedupeStore::new(dir.path()).unwrap();
    assert!(
        matches!(
            store2.claim(&key, 200_000).unwrap(),
            SendDedupeClaim::Leader
        ),
        "超过租约的残留 marker 必须可被接管"
    );
}

// ---------------------------------------------------------------- 服务端幂等透传

#[test]
fn messaging_send_wire_body_carries_key_and_server_shape() {
    // 文本：kind/text/idempotency_key 齐备，键在 body（服务端不读头）。
    let text = messaging_send_wire_body("text", "你好", "", Some("k-text")).unwrap();
    assert_eq!(text["kind"], json!("text"));
    assert_eq!(text["text"], json!("你好"));
    assert_eq!(text["idempotency_key"], json!("k-text"));

    // 图片：kind=image + media_id，文本可空。
    let image = messaging_send_wire_body("image", "", "med-1", Some("k-img")).unwrap();
    assert_eq!(image["kind"], json!("image"));
    assert_eq!(image["media_id"], json!("med-1"));
    assert_eq!(image["idempotency_key"], json!("k-img"));

    // 无键 / 空白键：不插入该字段，绝不替调用方编键。
    let no_key = messaging_send_wire_body("text", "hi", "", None).unwrap();
    assert!(no_key.get("idempotency_key").is_none());
    let blank = messaging_send_wire_body("text", "hi", "", Some("   ")).unwrap();
    assert!(blank.get("idempotency_key").is_none());

    // 旧 text/image 构造器不承担富消息；file/voice/sticker 由 rich 构造器走 HTTP。
    assert!(messaging_send_wire_body("file", "x", "", Some("k")).is_none());
    assert!(messaging_send_wire_body("voice", "x", "", Some("k")).is_none());

    let file = messaging_send_rich_wire_body(
        "file",
        &json!({"media_id":"m1","name":"a.txt","size":12,"sha256":"ab"}),
        Some("k-file"),
    )
    .unwrap();
    assert_eq!(file["kind"], json!("file"));
    assert_eq!(file["name"], json!("a.txt"));
    assert_eq!(file["size"], json!(12));
    assert_eq!(file["idempotency_key"], json!("k-file"));

    let voice = messaging_send_rich_wire_body(
        "voice",
        &json!({"media_id":"m2","duration_ms":1000,"waveform":[1,2,3]}),
        None,
    )
    .unwrap();
    assert_eq!(voice["kind"], json!("voice"));
    assert_eq!(voice["duration_ms"], json!(1000));
    assert!(voice.get("idempotency_key").is_none());

    let sticker = messaging_send_rich_wire_body(
        "sticker",
        &json!({"media_id":"m3","sticker":"wave"}),
        Some("k-sticker"),
    )
    .unwrap();
    assert_eq!(sticker["pack"], json!("default"));
    assert_eq!(sticker["sticker"], json!("wave"));
    assert_eq!(sticker["idempotency_key"], json!("k-sticker"));
}

/// 真起一个回环 HTTP server（std::net，无外部依赖），验证 `send_message_http`
/// 把 `idempotency_key` 放进 POST body、打到 `/api/conv/{conv}/send` 并带鉴权头。
#[test]
fn send_message_http_posts_idempotency_key_in_body() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_server = stop.clone();
    let server = std::thread::spawn(move || {
        let mut recorded: Vec<(String, String)> = Vec::new();
        while !stop_server.load(Ordering::SeqCst) {
            let (mut stream, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(15));
                    continue;
                }
                Err(_) => break,
            };
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            while header_end.is_none() {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                        }
                    }
                    Err(_) => break,
                }
            }
            let Some(he) = header_end else { continue };
            let head = String::from_utf8_lossy(&buf[..he]).to_string();
            // 头名大小写不敏感：ureq 3.x 实际发小写 `content-length`。
            let cl = head
                .lines()
                .find_map(|l| {
                    l.to_lowercase()
                        .strip_prefix("content-length: ")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            while buf.len() < he + cl {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    Err(_) => break,
                }
            }
            let body = String::from_utf8_lossy(&buf[he..he + cl]).to_string();
            let request_line = head.lines().next().unwrap_or("").to_string();
            if request_line.contains("/send") {
                recorded.push((head.clone(), body.clone()));
                let resp = r#"{"msg_id":"0123456789abcdef0123456789abcdef","accepted":true}"#;
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp.len(),
                        resp
                    )
                    .as_bytes(),
                );
            } else {
                // 回显路径会调 GET /api/me；给一个最小身份。
                let resp = r#"{"user_id":"u-1","name":"t"}"#;
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp.len(),
                        resp
                    )
                    .as_bytes(),
                );
            }
            let _ = stream.flush();
        }
        recorded
    });

    let state = AppState::new(format!("http://{addr}"));
    state.set_auth_token("test-token");
    let wire =
        messaging_send_wire_body("text", "你好", "", Some("messaging.send:d-u1~u2:c1")).unwrap();
    let reply = state.send_message_http("d-u1~u2", vec![], &wire).unwrap();
    assert!(reply.is_some(), "2xx 必须返回 Some(reply)");

    stop.store(true, Ordering::SeqCst);
    let recorded = server.join().expect("fake server thread");
    assert_eq!(recorded.len(), 1, "应只发出一次 POST /send");
    let (head, body) = &recorded[0];
    assert!(
        head.starts_with("POST /api/conv/d-u1~u2/send"),
        "请求行/路径错误: {head}"
    );
    // HTTP 头名大小写不敏感；ureq 实际按小写 `authorization` 发出。
    let head_lc = head.to_lowercase();
    assert!(
        head_lc.contains("authorization: bearer test-token"),
        "必须带鉴权头: {head}"
    );
    let v: Value = serde_json::from_str(body).expect("wire body 是 JSON");
    assert_eq!(v["idempotency_key"], json!("messaging.send:d-u1~u2:c1"));
    assert_eq!(v["text"], json!("你好"));
    assert_eq!(v["kind"], json!("text"));
}

// ==================== r42/a1：群能力 + 桌面平台能力 ====================

#[test]
fn group_member_add_body_and_array_validation() {
    let body = group_member_add_body(&["u1".to_string(), "u2".to_string()]);
    assert_eq!(body["user_ids"], serde_json::json!(["u1", "u2"]));

    let ok =
        string_array_param(&serde_json::json!({"user_ids": ["a", " b "]}), "user_ids").unwrap();
    assert_eq!(ok, vec!["a", "b"]);

    assert!(string_array_param(&serde_json::json!({}), "user_ids").is_err());
    assert!(string_array_param(&serde_json::json!({"user_ids": "x"}), "user_ids").is_err());
    assert!(string_array_param(&serde_json::json!({"user_ids": [1]}), "user_ids").is_err());
    assert!(string_array_param(&serde_json::json!({"user_ids": [""]}), "user_ids").is_err());
}

#[test]
fn group_member_remove_rejects_empty_ids_before_http() {
    // 失败路径：空 group_id / user_id 必须在发请求前被 VALIDATION 拦下。
    let err = param_path_id(
        &serde_json::json!({"group_id": "", "user_id": "u1"}),
        "group_id",
    )
    .unwrap_err();
    assert_eq!(err.code(), "VALIDATION");
    let err = param_path_id(
        &serde_json::json!({"group_id": "g1", "user_id": "bad/id"}),
        "user_id",
    )
    .unwrap_err();
    assert_eq!(err.code(), "VALIDATION");
}

#[test]
fn group_settings_plan_routes_real_server_fields() {
    let params = serde_json::json!({
        "join_approval": true,
        "all_muted": false,
        "visibility": "private"
    });
    let writes = plan_group_settings_writes("g-1", &params).unwrap();
    assert_eq!(writes.len(), 3);
    assert_eq!(writes[0].field, "join_approval");
    assert_eq!(writes[0].path, "/api/groups/g-1/approval");
    assert_eq!(writes[0].body["on"], true);
    assert_eq!(writes[1].field, "all_muted");
    assert_eq!(writes[1].path, "/api/groups/g-1/mute-all");
    assert_eq!(writes[1].body["on"], false);
    assert_eq!(writes[2].field, "visibility");
    assert_eq!(writes[2].path, "/api/groups/g-1/visibility");
    assert_eq!(writes[2].body["visibility"], "private");
}

#[test]
fn group_settings_plan_rejects_rename_and_bad_inputs() {
    // 群名服务端无 PUT 路由：明确 NOT_IMPLEMENTED，不打到 405 假装成功。
    let err =
        plan_group_settings_writes("g-1", &serde_json::json!({"name": "新群名"})).unwrap_err();
    assert_eq!(err.code(), "NOT_IMPLEMENTED");
    assert!(err.message().contains("群名称"));

    // 非法 visibility / 错误类型 / 空 patch 都是 VALIDATION。
    let err =
        plan_group_settings_writes("g-1", &serde_json::json!({"visibility": "weird"})).unwrap_err();
    assert_eq!(err.code(), "VALIDATION");
    let err = plan_group_settings_writes("g-1", &serde_json::json!({"join_approval": "yes"}))
        .unwrap_err();
    assert_eq!(err.code(), "VALIDATION");
    let err = plan_group_settings_writes("g-1", &serde_json::json!({})).unwrap_err();
    assert_eq!(err.code(), "VALIDATION");
}

#[test]
fn group_announcement_payload_handles_404_and_200() {
    let empty = group_announcement_payload("g-1", None);
    assert_eq!(empty["exists"], false);
    assert!(empty["text"].is_null());

    let full = group_announcement_payload(
        "g-1",
        Some(
            &serde_json::json!({"text": "公告", "media_id": "m1", "updated_at": 1792886400000i64}),
        ),
    );
    assert_eq!(full["exists"], true);
    assert_eq!(full["text"], "公告");
    assert_eq!(full["media_id"], "m1");
    assert_eq!(full["updated_at_ms"], "2026-10-25T00:00:00.000Z");
}

#[test]
fn group_settings_get_payload_marks_unreadable_approval() {
    let info = serde_json::json!({
        "name": "群", "owner_uid": "o1", "my_role": "owner",
        "visibility": "public", "dissolved": false
    });
    let ann = group_announcement_payload("g-1", None);
    let payload = group_settings_get_payload("g-1", &info, Some(ann), Some(true));
    assert_eq!(payload["name"], "群");
    assert_eq!(payload["all_muted"], true);
    assert!(payload["join_approval"].is_null());
    assert_eq!(payload["join_approval_readable"], false);
    assert_eq!(payload["writable"]["name"], false);
    assert_eq!(payload["writable"]["announcement"], true);
    assert_eq!(payload["writable"]["remark"], true);
}

#[test]
fn group_qr_get_returns_structured_not_implemented() {
    let err = group_qr_not_implemented();
    assert_eq!(err.code(), "NOT_IMPLEMENTED");
    assert!(err.message().contains("二维码"));
    assert!(err.message().contains("invites"));
}

#[test]
fn group_remark_set_allows_empty_and_announcement_requires_text() {
    // 备注允许空串（清空）；公告 text 缺失必须 VALIDATION。
    let remark = opt_str(&serde_json::json!({"remark": ""}), "remark").unwrap();
    assert_eq!(remark, "");
    assert!(param_str(&serde_json::json!({}), "text").is_err());
    assert!(param_str(&serde_json::json!({"text": "  "}), "text").is_err());
}

#[test]
fn storage_dir_size_and_cache_clear_keep_db() {
    let dir = TempDedupeDir::new("storage-cache");
    let data = dir.path();
    std::fs::create_dir_all(data.join("cache/sub")).unwrap();
    std::fs::write(data.join("cache/a.txt"), b"aaaa").unwrap(); // 4
    std::fs::write(data.join("cache/sub/b.bin"), b"bbbbbb").unwrap(); // 6
    std::fs::write(data.join("messages.db"), b"db").unwrap(); // 2，绝不能被清

    assert_eq!(dir_size_bytes(&data.join("cache")), 10);
    let (freed, cleared) = clear_cache_dir_contents(&data.join("cache"));
    assert_eq!(freed, 10);
    assert_eq!(cleared.len(), 2);
    assert!(data.join("cache").is_dir()); // 目录本身保留
    assert!(data.join("messages.db").exists()); // 消息库保留
    assert_eq!(dir_size_bytes(&data.join("cache")), 0);

    // 不存在的缓存目录：0 字节、空清单，不报错。
    let (freed2, cleared2) = clear_cache_dir_contents(&data.join("no-cache"));
    assert_eq!(freed2, 0);
    assert!(cleared2.is_empty());
}

#[test]
fn storage_probe_writable_detects_temp_dir_and_missing() {
    let dir = TempDedupeDir::new("storage-probe");
    assert!(probe_dir_writable(dir.path()));
    assert!(!probe_dir_writable(&dir.path().join("does-not-exist")));
}

#[test]
fn autostart_artifact_paths_and_mechanism_are_real() {
    let home = std::path::Path::new("/tmp/fake-home");
    assert_eq!(
        autostart_launch_agent_path(home),
        std::path::PathBuf::from("/tmp/fake-home/Library/LaunchAgents/com.wxlike.desktop.plist")
    );
    assert_eq!(
        autostart_windows_run_key(),
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"
    );
    let (mechanism, artifact) = autostart_mechanism_info();
    assert!(mechanism.contains("autostart"));
    assert!(!artifact.is_empty());
}

#[test]
fn app_update_check_no_source_is_not_implemented() {
    let err = update_check_manifest_decision("1.0.0", None).unwrap_err();
    assert_eq!(err.code(), "NOT_IMPLEMENTED");
    assert!(err.message().contains("tauri-plugin-updater"));
    assert!(err.message().contains("发布源"));
}

#[test]
fn app_update_check_manifest_compares_versions() {
    let newer = serde_json::json!({"latest": "2.0.0", "download_url": "https://example.com/wxlike-2.0.0.exe"});
    let available = update_check_manifest_decision("1.0.0", Some(&newer)).unwrap();
    assert_eq!(available["available"], true);
    assert_eq!(available["latest"], "2.0.0");
    assert_eq!(
        available["download_url"],
        "https://example.com/wxlike-2.0.0.exe"
    );

    let same = serde_json::json!({"latest": "1.0.0", "download_url": "https://example.com/x"});
    let up_to_date = update_check_manifest_decision("1.0.0", Some(&same)).unwrap();
    assert_eq!(up_to_date["available"], false);
    assert_eq!(up_to_date["download_url"], "");

    let bad = serde_json::json!({"download_url": "https://example.com/x"});
    assert!(update_check_manifest_decision("1.0.0", Some(&bad)).is_err());
}

#[test]
fn app_info_payload_uses_real_package_version_and_platform() {
    let info = app_info_payload();
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["platform"], std::env::consts::OS);
    assert_eq!(info["arch"], std::env::consts::ARCH);
    assert!(matches!(
        info["build_profile"].as_str(),
        Some("debug") | Some("release")
    ));
}

#[test]
fn not_implemented_error_uses_structured_code() {
    let err = BridgeError::NotImpl("缺依赖".into());
    assert_eq!(err.code(), "NOT_IMPLEMENTED");
    assert_eq!(err.message(), "缺依赖");
}

// ==================== P0：platform.file 句柄令牌 + 允许根白名单 ====================

#[test]
fn file_handle_error_maps_to_semantic_bridge_codes() {
    use crate::app_state::FileHandleError;
    assert_eq!(
        file_handle_err(FileHandleError::Permission("x".into())).code(),
        "FORBIDDEN"
    );
    assert_eq!(
        file_handle_err(FileHandleError::NotFound("x".into())).code(),
        "NOT_FOUND"
    );
    assert_eq!(
        file_handle_err(FileHandleError::Validation("x".into())).code(),
        "VALIDATION"
    );
    assert_eq!(
        file_handle_err(FileHandleError::Io("x".into())).code(),
        "IO_ERROR"
    );
}

#[test]
fn io_errors_never_map_to_not_implemented() {
    let not_found = io_err_to_bridge(std::io::Error::new(std::io::ErrorKind::NotFound, "gone"));
    assert_eq!(not_found.code(), "NOT_FOUND");
    let denied = io_err_to_bridge(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "denied",
    ));
    assert_eq!(denied.code(), "FORBIDDEN");
    let other = io_err_to_bridge(std::io::Error::new(std::io::ErrorKind::Other, "boom"));
    assert_eq!(other.code(), "IO_ERROR");
    for code in [not_found.code(), denied.code(), other.code()] {
        assert_ne!(code, "NOT_IMPLEMENTED", "IO 错误禁止映射成 NotImpl");
    }
}

#[test]
fn read_chunk_from_disk_roundtrips_base64_and_eof() {
    let dir = TempDedupeDir::new("file-chunk");
    let path = dir.path().join("data.bin");
    std::fs::write(&path, b"hello-file-handle").unwrap();

    let first = read_chunk_from_disk(&path, 0, 5).unwrap();
    assert_eq!(first["eof"], false);
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(first["base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded, b"hello");

    let rest = read_chunk_from_disk(&path, 5, 1024).unwrap();
    assert_eq!(rest["eof"], true);
    let decoded_rest = base64::engine::general_purpose::STANDARD
        .decode(rest["base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded_rest, b"-file-handle");

    // offset 越界 → VALIDATION（不是 NotImpl）。
    let err = read_chunk_from_disk(&path, 999_999, 16).unwrap_err();
    assert_eq!(err.code(), "VALIDATION");
    // 不存在文件 → NOT_FOUND（不是 NotImpl）。
    let err = read_chunk_from_disk(&dir.path().join("missing.bin"), 0, 16).unwrap_err();
    assert_eq!(err.code(), "NOT_FOUND");
}

#[test]
fn allowed_roots_always_include_temp_dir_in_mock_runtime() {
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    let roots = platform_file_allowed_roots(&handle);
    assert!(
        roots.iter().any(|r| r == &std::env::temp_dir()),
        "系统临时目录必须是允许根之一：{roots:?}"
    );
}

// ---- Q-26：app.state panic 面收口到 bridge_state（缺失回 NOT_READY，不 abort）----

#[derive(Default, Debug)]
struct ProbeBridgeState;

#[test]
fn bridge_state_missing_returns_not_ready_instead_of_panic() {
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();

    // 未注册 CoreState / AppState：访问器必须返回 Err(NOT_READY)，而不是 panic。
    // 不用 unwrap_err：State<CoreState> 未实现 Debug，改用 err() 取错误。
    let core_err = handle
        .bridge_state::<CoreState>()
        .err()
        .expect("CoreState 未注册时必须返回 Err(NOT_READY)");
    assert_eq!(core_err.code(), "NOT_READY");
    assert!(
        core_err.message().contains("CoreState"),
        "错误消息应带类型名便于定位：{}",
        core_err.message()
    );

    let app_err = handle
        .bridge_state::<crate::AppState>()
        .err()
        .expect("AppState 未注册时必须返回 Err(NOT_READY)");
    assert_eq!(app_err.code(), "NOT_READY");
    assert!(
        !app_err.retryable(),
        "状态未注册属装配问题，不应提示自动重试"
    );
}

#[test]
fn bridge_state_managed_returns_state() {
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    app.manage(ProbeBridgeState::default());
    let state = handle.bridge_state::<ProbeBridgeState>();
    assert!(state.is_ok(), "已注册状态必须可取回：{state:?}");
}

#[test]
fn core_subscribe_not_ready_envelope_shape() {
    // commands::core_subscribe（裸 Value 返回面）在状态缺失时经
    // bridge_error_to_value 构造错误信封；这里锁定信封形状：
    // NOT_READY / retryable=false / request_id 透传 / 消息带类型名，绝不 panic/abort。
    let err = BridgeError::NotReady("核心状态尚未就绪（CoreState 未注册）".into());
    let value = CoreReply::bridge_error_to_value(&err, "req-1");
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "NOT_READY");
    assert_eq!(value["error"]["retryable"], false);
    assert_eq!(value["error"]["request_id"], "req-1");
    assert!(
        value["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("CoreState"),
        "错误消息应带类型名便于定位：{value}"
    );
}

#[test]
fn emit_core_missing_core_does_not_panic() {
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    // fire-and-forget 事件出口在状态缺失时静默放弃本条事件，不得 abort。
    emit_core(&handle, "test.event", "agg-1", json!({ "x": 1 }));
}

#[test]
fn platform_secret_get_missing_core_returns_not_ready() {
    let app = tauri::test::mock_app();
    let handle = app.handle().clone();
    // platform.inc 六个收口点之一：首行即访问器，缺失直接 NOT_READY，不触达 keyring。
    let err = platform_secret_get(&handle, "q26-probe-key").unwrap_err();
    assert_eq!(err.code(), "NOT_READY");
}

#[test]
fn all_app_state_access_sites_go_through_bridge_state() {
    // 静态收口扫描：Q-26 清单里的五个文件不得再出现裸 app.state::<T>()，
    // 且每个文件都必须经 bridge_state 取状态（防回归，覆盖全部收口点）。
    // B2 后 core_bridge 内碎片转为标准 .rs 子模块：platform/identity 拆成 mod+partN，
    // 这里按新路径在运行时读取，并把同一逻辑文件的各分片拼接后参与扫描。
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |rel: &str| -> String {
        std::fs::read_to_string(manifest.join(rel))
            .unwrap_or_else(|e| panic!("读取收口扫描源文件 {rel} 失败: {e}"))
    };
    let read_group =
        |rels: &[&str]| -> String { rels.iter().map(|r| read(*r)).collect::<Vec<_>>().concat() };
    let files = [
        read("../src-tauri/src/commands.rs"),
        read_group(&[
            "src/core_bridge/platform/mod.rs",
            "src/core_bridge/platform/part0.rs",
            "src/core_bridge/platform/part1.rs",
        ]),
        read_group(&[
            "src/core_bridge/identity/mod.rs",
            "src/core_bridge/identity/part0.rs",
            "src/core_bridge/identity/part1.rs",
        ]),
        read("src/core_bridge/server.rs"),
        read("src/core_bridge/support/events.rs"),
    ];
    for src in &files {
        assert!(
            !src.contains(".state::<"),
            "仍存在裸 app.state::<T>() 调用，必须收口到 bridge_state：\n{src}"
        );
        assert!(
            src.contains("bridge_state"),
            "该收口点文件必须使用 bridge_state：\n{src}"
        );
    }
}

#[test]
fn messaging_effective_key_derives_and_rejects_missing() {
    assert_eq!(
        messaging_effective_key("c1", "m1", Some(" k1 ")).as_deref(),
        Some("k1")
    );
    assert_eq!(
        messaging_effective_key("c1", "m1", None).as_deref(),
        Some("messaging.send:c1:m1")
    );
    assert_eq!(
        messaging_effective_key("c1", "  ", Some("   ")),
        None,
        "请求键与 client_msg_id 都为空必须拒绝，不能退回无键直发"
    );
}
