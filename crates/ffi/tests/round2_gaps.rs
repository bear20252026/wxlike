//! Round2 五个上游缺口的定向集成测试：真实 core（client-native + client-core
//! router/session）+ 回环 HTTP / 真实 SQLite，不是 mock trait。
//!
//! 覆盖：
//! 1. `msg.send` 图片消息透传 `kind`/`media_id`；缺 `media_id` 前置 400
//!    `MEDIA_ID_REQUIRED`，不静默退化成文本、不发 HTTP。
//! 2. `media.upload.part` 经 client-core router 走二进制分片通道（PUT 原始字节
//!    + `x-chunk-sha256`）。
//! 3. outbox 状态读取 / 补发 / 重试 / 删除。
//! 4. `set_token` 注入 `Authorization`，`clear_token` 移除。
//! 5. `open_with_secrets` 注入 cache-key 打开核心；非法 hex 被拒。

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wxlike_ffi::{CoreHandle, WxlikeError};

#[path = "support/mod.rs"]
mod support;

fn open_with(base_url: &str, dir: &Path) -> Arc<CoreHandle> {
    let config = serde_json::json!({
        "base_url": base_url,
        "data_dir": dir.to_string_lossy(),
    })
    .to_string();
    CoreHandle::open(config).expect("打开核心")
}

/// 写命令请求（带顶层幂等键，submit_write 强制）。
fn write_request(action: &str, params: serde_json::Value, idem: &str) -> String {
    serde_json::json!({
        "action_id": action,
        "params": params,
        "idempotency_key": idem,
        "trace_id": format!("t-{idem}"),
        "contract": "1.0",
    })
    .to_string()
}

/// 读命令请求（不带幂等键）。
fn read_request(action: &str, params: serde_json::Value) -> String {
    serde_json::json!({
        "action_id": action,
        "params": params,
        "trace_id": format!("t-read-{action}"),
        "contract": "1.0",
    })
    .to_string()
}

/// 轮询 `poll` 直到出现匹配帧；poll 会排空队列，故每个用例只投一条命令。
fn wait_frame<F>(handle: &CoreHandle, predicate: F, timeout_ms: u64) -> serde_json::Value
where
    F: Fn(&serde_json::Value) -> bool,
{
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(timeout_ms) {
        let batch = handle.poll(200);
        if batch != "[]" {
            let frames: Vec<serde_json::Value> = serde_json::from_str(&batch).unwrap_or_default();
            if let Some(frame) = frames.into_iter().find(&predicate) {
                return frame;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("超时未等到目标帧");
}

/// 缺口①：图片消息的 kind/media_id 必须透传到服务端 SendBody。
#[test]
fn msg_send_image_preserves_kind_and_media_id() {
    let server = support::FakeHttp::start(r#"{"id":"m-1","status":"sent"}"#);
    let dir = tempfile::tempdir().expect("临时目录");
    let handle = open_with(&server.url(), dir.path());

    let request = write_request(
        "msg.send",
        serde_json::json!({
            "conv": "c-1",
            "text": "看图",
            "kind": "image",
            "media_id": "med-1",
        }),
        "idem-img-1",
    );
    handle.dispatch(request).expect("投递");
    let frame = wait_frame(
        &handle,
        |f| f["kind"] == "result" && f["action_id"] == "msg.send",
        8_000,
    );
    assert_eq!(frame["status"], "ok", "{frame}");

    let send = server
        .requests()
        .into_iter()
        .find(|r| r.path.contains("/api/conv/c-1/send"))
        .expect("应 POST 到 /api/conv/c-1/send");
    assert_eq!(send.method, "POST");
    let body: serde_json::Value =
        serde_json::from_str(&send.body_string()).expect("wire body 是 JSON");
    assert_eq!(body["kind"], "image", "wire body 缺 kind：{body}");
    assert_eq!(body["media_id"], "med-1", "wire body 缺 media_id：{body}");
    handle.dispose();
}

/// 缺口①：kind=image 但缺 media_id → 400 语义 MEDIA_ID_REQUIRED，不发 HTTP。
#[test]
fn msg_send_image_without_media_id_rejected_without_http() {
    let server = support::FakeHttp::start(r#"{"id":"x"}"#);
    let dir = tempfile::tempdir().expect("临时目录");
    let handle = open_with(&server.url(), dir.path());

    let request = write_request(
        "msg.send",
        serde_json::json!({"conv": "c-1", "text": "x", "kind": "image"}),
        "idem-img-bad",
    );
    handle.dispatch(request).expect("投递");
    let frame = wait_frame(&handle, |f| f["kind"] == "error", 8_000);
    assert_eq!(frame["error"]["code"], "invalid_argument", "{frame}");
    let message = frame["error"]["message"].as_str().unwrap_or("");
    assert!(
        message.contains("MEDIA_ID_REQUIRED"),
        "错误消息应带稳定标记 MEDIA_ID_REQUIRED：{message}"
    );
    assert!(
        server.requests().is_empty(),
        "前置校验失败不应发出 HTTP：{:?}",
        server.hit_paths()
    );
    handle.dispose();
}

/// 缺口②：media.upload.part 经 router 走二进制分片通道（PUT 原始字节）。
#[test]
fn media_upload_part_routed_over_loopback() {
    let server = support::FakeHttp::start(r#"{"upload_id":"up-1","offset":0,"complete":false}"#);
    let dir = tempfile::tempdir().expect("临时目录");
    let handle = open_with(&server.url(), dir.path());

    // "hello" 的标准 base64。
    let request = write_request(
        "media.upload.part",
        serde_json::json!({
            "upload_id": "up-1",
            "offset": 0,
            "sha256": "abc123",
            "data_base64": "aGVsbG8=",
        }),
        "idem-part-1",
    );
    handle.dispatch(request).expect("投递");
    let frame = wait_frame(
        &handle,
        |f| f["kind"] == "result" && f["action_id"] == "media.upload.part",
        8_000,
    );
    assert_eq!(frame["status"], "ok", "{frame}");
    // 帧里带上 `retry_reason`、回环命中路径与 outbox 行的 `last_error`：分片是写命令，
    // HTTP 一旦被判成可重试错误就会被 outbox 收进队列、回 `{"queued":true,...}`
    // 而不是分片回执（Windows CI 上出现过 data 里没有 upload_id 的形态）。
    // 这三样合起来足以区分"请求根本没到达服务端"、"到了但回执形状不对"与
    // "到了但客户端解码失败"。
    assert_eq!(
        frame["data"]["upload_id"],
        "up-1",
        "分片回执缺 upload_id：frame={frame}；命中路径={:?}；outbox={}",
        server.hit_paths(),
        handle.outbox_status().unwrap_or_else(|e| format!("<{e}>"))
    );

    let part = server
        .requests()
        .into_iter()
        .find(|r| r.path.contains("/chunks"))
        .expect("应 PUT 到 chunks 端点");
    assert_eq!(part.method, "PUT");
    assert!(
        part.path.contains("/api/v1/uploads/up-1/chunks"),
        "path={}",
        part.path
    );
    assert!(part.path.contains("offset=0"), "path={}", part.path);
    assert_eq!(part.header("x-chunk-sha256"), Some("abc123"));
    // 原始字节，不是 base64 文本。
    assert_eq!(part.body, b"hello");
    handle.dispose();
}

/// 缺口③：outbox 状态读取 / 补发 / 重试 / 删除（死服务端 → 记录留在 outbox）。
#[test]
fn outbox_status_flush_retry_drop_roundtrip() {
    let dir = tempfile::tempdir().expect("临时目录");
    // 127.0.0.1:1 连接立即被拒，写命令走 retryable → queued，记录落 outbox。
    let handle = open_with("http://127.0.0.1:1", dir.path());

    let request = write_request(
        "msg.send",
        serde_json::json!({"conv": "c-1", "text": "queued"}),
        "idem-outbox-1",
    );
    handle.dispatch(request).expect("投递");
    let queued = wait_frame(
        &handle,
        |f| f["kind"] == "result" && f["data"]["queued"] == true,
        8_000,
    );
    assert_eq!(queued["status"], "ok", "{queued}");

    // status：能读到这条待发记录。
    let status = handle.outbox_status().expect("outbox_status");
    let records: Vec<serde_json::Value> = serde_json::from_str(&status).expect("JSON 数组");
    assert!(
        records
            .iter()
            .any(|r| { r["idempotency_key"] == "idem-outbox-1" && r["action_id"] == "msg.send" }),
        "outbox_status 应含该记录：{status}"
    );

    // flush：死服务端 → attempted>=1（deferred/failed 均可）。
    let flush = handle.outbox_flush(10).expect("outbox_flush");
    let report: serde_json::Value = serde_json::from_str(&flush).expect("报告 JSON");
    assert!(
        report["attempted"].as_u64().unwrap_or(0) >= 1,
        "flush 应尝试至少一条：{flush}"
    );

    // retry：找到并重置预算。
    assert!(handle
        .outbox_retry("idem-outbox-1".to_string())
        .expect("outbox_retry"));

    // drop：删除且不发送。
    assert!(handle
        .outbox_drop("idem-outbox-1".to_string())
        .expect("outbox_drop"));
    let after = handle.outbox_status().expect("outbox_status after drop");
    let after_records: Vec<serde_json::Value> = serde_json::from_str(&after).expect("JSON 数组");
    assert!(
        !after_records
            .iter()
            .any(|r| r["idempotency_key"] == "idem-outbox-1"),
        "drop 后不应再含该记录：{after}"
    );
    handle.dispose();
}

/// 缺口④：set_token 后鉴权头出现；clear_token 后消失。
#[test]
fn set_token_adds_authorization_clear_removes() {
    let server = support::FakeHttp::start(r#"{"user_id":"u-tok"}"#);
    let dir = tempfile::tempdir().expect("临时目录");
    let handle = open_with(&server.url(), dir.path());

    handle
        .set_token("tok-secret-123".to_string())
        .expect("set_token");
    handle
        .dispatch(read_request("me.info", serde_json::json!({})))
        .expect("投递");
    wait_frame(
        &handle,
        |f| f["kind"] == "result" && f["action_id"] == "me.info",
        8_000,
    );
    let first = server.last().expect("第一条请求");
    assert_eq!(
        first.header("authorization"),
        Some("Bearer tok-secret-123"),
        "set_token 后应带 Bearer 头"
    );

    handle.clear_token().expect("clear_token");
    handle
        .dispatch(read_request("me.info", serde_json::json!({})))
        .expect("投递");
    wait_frame(
        &handle,
        |f| f["kind"] == "result" && f["action_id"] == "me.info",
        8_000,
    );
    let second = server.last().expect("第二条请求");
    assert!(
        second.header("authorization").is_none(),
        "clear_token 后不应带 Authorization：{:?}",
        second.headers
    );
    handle.dispose();
}

/// 缺口⑤：open_with_secrets 注入 cache-key（64 hex）后核心正常打开并服务。
#[test]
fn open_with_secrets_injects_cache_key_and_opens() {
    let server = support::FakeHttp::start(r#"{"user_id":"u-sec"}"#);
    let dir = tempfile::tempdir().expect("临时目录");
    let config = serde_json::json!({
        "base_url": server.url(),
        "data_dir": dir.path().to_string_lossy(),
    })
    .to_string();
    let cache_key = "ab".repeat(32); // 64 个 hex 字符 = 32 字节
    let secrets = serde_json::json!({"cache-key": cache_key}).to_string();

    let handle = CoreHandle::open_with_secrets(config, secrets).expect("注入密钥打开");
    handle
        .dispatch(read_request("me.info", serde_json::json!({})))
        .expect("投递");
    let frame = wait_frame(
        &handle,
        |f| f["kind"] == "result" && f["action_id"] == "me.info",
        8_000,
    );
    assert_eq!(frame["status"], "ok", "{frame}");
    handle.dispose();
}

/// 缺口⑤：非法 cache-key（非 hex）在构造期被拒，不静默回退文件后端。
#[test]
fn open_with_secrets_rejects_bad_cache_key() {
    let dir = tempfile::tempdir().expect("临时目录");
    let config = serde_json::json!({
        "base_url": "http://127.0.0.1:1",
        "data_dir": dir.path().to_string_lossy(),
    })
    .to_string();
    let secrets = serde_json::json!({"cache-key": "not-hex"}).to_string();
    let err = CoreHandle::open_with_secrets(config, secrets).expect_err("非法 hex 必须拒绝");
    assert!(matches!(err, WxlikeError::Invalid { .. }), "{err:?}");
}
