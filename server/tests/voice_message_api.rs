//! Android 语音消息（voice）服务端端到端验收：
//! `POST /api/conv/{conv}/send` 的 `kind=voice` 分支。
//!
//! 打的是 `Stack::app`（与监听端口同一个 Router、同一条 `HubHandle::submit`
//! 入站路径），读回用 `GET /api/history/{conv}` 与单条 `GET .../msg/{id}`，
//! 走的是信箱 + 归档 + `message_json` 真读路径，不是 handler 回显。
//!
//! 覆盖验收矩阵：
//! 1. 合法 voice ⇒ 落库，history/单条原样读回 `kind=voice` + media_id +
//!    duration_ms + 40 格 waveform；同幂等键重放仍是同一条。
//! 2. 非成员 ⇒ 403（授权在媒体校验之前）。
//! 3. 非 owner 引用他人媒体 ⇒ 403 MEDIA_NOT_OWNED。
//! 4. 非法时长：缺失 / 0 / 超 60s ⇒ 400，且不落库。
//! 5. 非法波形：缺失 / 长度非 40 / 取值 >100 ⇒ 400。
//! 6. media 不存在 ⇒ 404；引用非 audio 且非 voice 用途媒体 ⇒ 400 MEDIA_NOT_VOICE。

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_media::ids;
use wxlike_server::{start_stack, StackOptions};

async fn boot() -> wxlike_server::Stack {
    start_stack(StackOptions::test_in_memory())
        .await
        .expect("stack 起不来")
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.expect("router");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, body)
}

fn request(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    match body {
        Some(value) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .expect("request"),
        None => builder.body(Body::empty()).expect("request"),
    }
}

async fn register(app: &Router, name: &str) -> (String, String) {
    let (status, reply) = send(
        app,
        request(
            "POST",
            "/api/register",
            None,
            Some(json!({ "name": name, "password": "pw" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "register {name}: {reply}");
    (
        reply["user_id"].as_str().expect("user_id").to_string(),
        reply["token"].as_str().expect("token").to_string(),
    )
}

async fn befriend(app: &Router, a_tok: &str, b_uid: &str, b_tok: &str) {
    let (status, body) = send(
        app,
        request(
            "POST",
            "/api/friends/requests",
            Some(a_tok),
            Some(json!({ "to_user_id": b_uid, "message": "" })),
        ),
    )
    .await;
    assert!(status.is_success(), "friend request: {status} {body}");
    let (status, incoming) = send(
        app,
        request("GET", "/api/friends/requests/incoming", Some(b_tok), None),
    )
    .await;
    assert!(status.is_success(), "incoming: {status} {incoming}");
    let id = incoming[0]["id"].as_str().expect("request id").to_string();
    let (status, body) = send(
        app,
        request(
            "POST",
            &format!("/api/friends/requests/{id}/accept"),
            Some(b_tok),
            None,
        ),
    )
    .await;
    assert!(status.is_success(), "accept: {status} {body}");
}

fn direct(a: &str, b: &str) -> String {
    wxlike_platform::direct_conv_id(a, b)
}

async fn post_send(app: &Router, token: &str, conv: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        request(
            "POST",
            &format!("/api/conv/{conv}/send"),
            Some(token),
            Some(body),
        ),
    )
    .await
}

async fn history(app: &Router, token: &str, conv: &str) -> Vec<Value> {
    let (status, page) = send(
        app,
        request(
            "GET",
            &format!("/api/history/{conv}?limit=50"),
            Some(token),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "history: {page}");
    page["messages"].as_array().expect("messages 数组").clone()
}

async fn wait_rows(app: &Router, token: &str, conv: &str, n: usize) -> Vec<Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let rows = history(app, token, conv).await;
        if rows.len() >= n {
            return rows;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "会话 {conv} 始终只有 {} 条（期望 >= {n}）",
            rows.len()
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// 走真实上传栈造一个属于 `token` 用户的语音对象（purpose=voice, audio/aac）。
/// 返回 object_id（= media_id）。
async fn upload_voice_object(
    app: &Router,
    token: &str,
    name: &str,
    mime: &str,
    bytes: &[u8],
    duration_ms: u32,
    waveform: &[u8],
) -> String {
    let digest = ids::sha256_hex(bytes);
    let (status, started) = send(
        app,
        request(
            "POST",
            "/api/v1/uploads",
            Some(token),
            Some(json!({
                "purpose": "voice",
                "name": name,
                "size": bytes.len(),
                "mime": mime,
                "digest": digest,
                "duration_ms": duration_ms,
                "waveform": waveform,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "start voice upload: {started}");
    let upload_id = started["upload_id"]
        .as_str()
        .expect("upload_id")
        .to_string();

    let chunk = Request::builder()
        .method("PUT")
        .uri(format!("/api/v1/uploads/{upload_id}/chunks?offset=0"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-chunk-sha256", &digest)
        .body(Body::from(bytes.to_vec()))
        .unwrap();
    let (status, progress) = send(app, chunk).await;
    assert_eq!(status, StatusCode::OK, "voice chunk: {progress}");

    let (status, done) = send(
        app,
        request(
            "POST",
            &format!("/api/v1/uploads/{upload_id}/complete"),
            Some(token),
            Some(json!({
                "digest": digest,
                "duration_ms": duration_ms,
                "waveform": waveform,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "complete voice upload: {done}");
    done["object_id"].as_str().expect("object_id").to_string()
}

/// 造一个普通文件对象（purpose=file, text/plain），用于"非语音媒体"拒绝用例。
async fn upload_file_object(app: &Router, token: &str, bytes: &[u8]) -> String {
    let digest = ids::sha256_hex(bytes);
    let (status, started) = send(
        app,
        request(
            "POST",
            "/api/v1/uploads",
            Some(token),
            Some(json!({
                "purpose": "file",
                "name": "note.txt",
                "size": bytes.len(),
                "mime": "text/plain",
                "digest": digest,
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "start file upload: {started}");
    let upload_id = started["upload_id"]
        .as_str()
        .expect("upload_id")
        .to_string();
    let chunk = Request::builder()
        .method("PUT")
        .uri(format!("/api/v1/uploads/{upload_id}/chunks?offset=0"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-chunk-sha256", &digest)
        .body(Body::from(bytes.to_vec()))
        .unwrap();
    let (status, _) = send(app, chunk).await;
    assert_eq!(status, StatusCode::OK);
    let (status, done) = send(
        app,
        request(
            "POST",
            &format!("/api/v1/uploads/{upload_id}/complete"),
            Some(token),
            Some(json!({ "digest": digest })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "complete file upload: {done}");
    done["object_id"].as_str().expect("object_id").to_string()
}

fn waveform40(value: u8) -> Vec<u8> {
    vec![value; 40]
}

/// 造一个表情对象（purpose=sticker, image/png），用于 sticker 正向与 file 非图片拒绝用例。
async fn upload_sticker_object(app: &Router, token: &str, bytes: &[u8]) -> String {
    let digest = ids::sha256_hex(bytes);
    let (status, started) = send(
        app,
        request(
            "POST",
            "/api/v1/uploads",
            Some(token),
            Some(json!({
                "purpose": "sticker",
                "name": "wave.png",
                "size": bytes.len(),
                "mime": "image/png",
                "digest": digest,
            })),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "start sticker upload: {started}"
    );
    let upload_id = started["upload_id"]
        .as_str()
        .expect("upload_id")
        .to_string();
    let chunk = Request::builder()
        .method("PUT")
        .uri(format!("/api/v1/uploads/{upload_id}/chunks?offset=0"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("x-chunk-sha256", &digest)
        .body(Body::from(bytes.to_vec()))
        .unwrap();
    let (status, _) = send(app, chunk).await;
    assert_eq!(status, StatusCode::OK);
    let (status, done) = send(
        app,
        request(
            "POST",
            &format!("/api/v1/uploads/{upload_id}/complete"),
            Some(token),
            Some(json!({ "digest": digest })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "complete sticker upload: {done}");
    done["object_id"].as_str().expect("object_id").to_string()
}

// ---------------------------------------------------------------------------

/// 合法语音：落库并从 history / 单条读回完整 voice 字段；同键重放不产生第二条。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_send_round_trips_through_history() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "voice-ok-a").await;
    let (bob, tb) = register(&app, "voice-ok-b").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);

    let media_id = upload_voice_object(
        &app,
        &ta,
        "a.m4a",
        "audio/mp4",
        b"fake-aac-bytes-for-server-test",
        3200,
        &waveform40(57),
    )
    .await;

    let (status, sent) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": media_id,
            "duration_ms": 3200,
            "waveform": waveform40(57),
            "idempotency_key": "voice-ok-1",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "send voice: {sent}");
    let msg_id = sent["msg_id"].as_str().expect("msg_id").to_string();

    // 收件人 bob 从 history 读回（信箱 + 归档真路径）。
    let rows = wait_rows(&app, &tb, &conv, 1).await;
    let v = &rows[0];
    assert_eq!(v["kind"], "voice", "必须是 voice 而非文本：{v}");
    assert_eq!(v["media_id"], media_id);
    assert_eq!(v["duration_ms"], 3200);
    let wf = v["waveform"].as_array().expect("waveform 数组");
    assert_eq!(wf.len(), 40, "波形必须正好 40 格");
    assert!(
        wf.iter().all(|b| b.as_u64().is_some_and(|n| n <= 100)),
        "每格 0..=100：{wf:?}"
    );
    assert!(
        v.get("text")
            .is_none_or(|t| t.as_str().unwrap_or("").is_empty()),
        "voice 不应带可渲染文本：{v}"
    );

    // 单条读接口走同一个 message_json。
    let (status, one) = send(
        &app,
        request(
            "GET",
            &format!("/api/conv/{conv}/msg/{msg_id}"),
            Some(&ta),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "one_message: {one}");
    assert_eq!(one["kind"], "voice");
    assert_eq!(one["duration_ms"], 3200);
    assert_eq!(one["media_id"], media_id);
    assert_eq!(one["waveform"].as_array().unwrap().len(), 40);

    // 同幂等键重放：同一 msg_id，history 仍只有一条。
    let (status, replay) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": media_id,
            "duration_ms": 3200,
            "waveform": waveform40(57),
            "idempotency_key": "voice-ok-1",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "replay: {replay}");
    assert_eq!(replay["msg_id"], msg_id, "同键重放必须落在同一条消息");
    let rows = history(&app, &tb, &conv).await;
    assert_eq!(rows.len(), 1, "重放不得产生第二条：{rows:?}");

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}

/// 非会话成员发送 ⇒ 403，且不触达媒体/落库。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_denies_non_member() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "voice-nm-a").await;
    let (bob, tb) = register(&app, "voice-nm-b").await;
    let (mallory, tm) = register(&app, "voice-nm-m").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);
    let media_id = upload_voice_object(
        &app,
        &ta,
        "a.m4a",
        "audio/aac",
        b"aac",
        1000,
        &waveform40(10),
    )
    .await;

    let (status, body) = post_send(
        &app,
        &tm,
        &conv,
        json!({
            "kind": "voice",
            "media_id": media_id,
            "duration_ms": 1000,
            "waveform": waveform40(10),
            "idempotency_key": "voice-nm-1",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "非成员必须 403：{body}");
    assert!(history(&app, &tb, &conv).await.is_empty(), "被拒后不得落库");
    let _ = mallory;

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}

/// 引用他人拥有的媒体 ⇒ 403 MEDIA_NOT_OWNED。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_denies_non_owner_media() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "voice-no-a").await;
    let (bob, tb) = register(&app, "voice-no-b").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);
    // 媒体属于 bob，alice 引用它。
    let bob_media = upload_voice_object(
        &app,
        &tb,
        "b.m4a",
        "audio/aac",
        b"bob-aac",
        1000,
        &waveform40(20),
    )
    .await;

    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": bob_media,
            "duration_ms": 1000,
            "waveform": waveform40(20),
            "idempotency_key": "voice-no-1",
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "非 owner 媒体必须 403：{body}"
    );
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("MEDIA_NOT_OWNED")
            || body.to_string().contains("MEDIA_NOT_OWNED"),
        "错误码应是 MEDIA_NOT_OWNED：{body}"
    );
    assert!(history(&app, &tb, &conv).await.is_empty());

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}

/// 非法时长：缺失 / 0 / 超过 60s ⇒ 400，且不落库。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_rejects_bad_duration() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "voice-dur-a").await;
    let (bob, tb) = register(&app, "voice-dur-b").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);
    let media_id = upload_voice_object(
        &app,
        &ta,
        "a.m4a",
        "audio/aac",
        b"aac",
        1000,
        &waveform40(10),
    )
    .await;

    let base = json!({
        "kind": "voice",
        "media_id": media_id,
        "waveform": waveform40(10),
        "idempotency_key": "voice-dur-0",
    });
    // 缺失 duration_ms
    let (status, body) = post_send(&app, &ta, &conv, base).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "缺时长：{body}");
    assert!(
        body.to_string().contains("VOICE_DURATION_REQUIRED"),
        "{body}"
    );

    for (key, dur, marker) in [
        ("voice-dur-zero", 0u32, "VOICE_DURATION_OUT_OF_RANGE"),
        ("voice-dur-over", 60_001u32, "VOICE_DURATION_OUT_OF_RANGE"),
    ] {
        let (status, body) = post_send(
            &app,
            &ta,
            &conv,
            json!({
                "kind": "voice",
                "media_id": media_id,
                "duration_ms": dur,
                "waveform": waveform40(10),
                "idempotency_key": key,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "dur={dur}：{body}");
        assert!(body.to_string().contains(marker), "{body}");
    }
    assert!(
        history(&app, &tb, &conv).await.is_empty(),
        "非法时长不得落库"
    );

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}

/// 非法波形：缺失 / 长度不是 40 / 某格 >100 ⇒ 400。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_rejects_bad_waveform() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "voice-wf-a").await;
    let (bob, tb) = register(&app, "voice-wf-b").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);
    let media_id = upload_voice_object(
        &app,
        &ta,
        "a.m4a",
        "audio/aac",
        b"aac",
        1000,
        &waveform40(10),
    )
    .await;

    // 缺失 waveform
    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": media_id,
            "duration_ms": 1000,
            "idempotency_key": "voice-wf-missing",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "缺波形：{body}");
    assert!(
        body.to_string().contains("VOICE_WAVEFORM_REQUIRED"),
        "{body}"
    );

    // 长度 39
    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": media_id,
            "duration_ms": 1000,
            "waveform": vec![10u8; 39],
            "idempotency_key": "voice-wf-len",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "长度 39：{body}");
    assert!(body.to_string().contains("VOICE_WAVEFORM_LENGTH"), "{body}");

    // 某格 101
    let mut bad = waveform40(10);
    bad[3] = 101;
    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": media_id,
            "duration_ms": 1000,
            "waveform": bad,
            "idempotency_key": "voice-wf-val",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "取值 101：{body}");
    assert!(body.to_string().contains("VOICE_WAVEFORM_VALUE"), "{body}");

    assert!(
        history(&app, &tb, &conv).await.is_empty(),
        "非法波形不得落库"
    );

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}

/// media 不存在 ⇒ 404；引用非 audio 且非 voice 用途媒体 ⇒ 400 MEDIA_NOT_VOICE。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn voice_rejects_missing_and_non_voice_media() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "voice-media-a").await;
    let (bob, tb) = register(&app, "voice-media-b").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);

    // 不存在的 media_id（合法 hex 形状但库里没有）
    let missing = "a".repeat(64);
    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": missing,
            "duration_ms": 1000,
            "waveform": waveform40(10),
            "idempotency_key": "voice-media-missing",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "缺失媒体应 404：{body}");

    // 普通文本文件（purpose=file, text/plain）不能当语音
    let file_id = upload_file_object(&app, &ta, b"not audio at all").await;
    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "voice",
            "media_id": file_id,
            "duration_ms": 1000,
            "waveform": waveform40(10),
            "idempotency_key": "voice-media-file",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "非语音媒体应 400：{body}");
    assert!(body.to_string().contains("MEDIA_NOT_VOICE"), "{body}");

    assert!(history(&app, &tb, &conv).await.is_empty());

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}

/// 文件消息走 HTTP：落库 `msg.file`，大小/digest 校验媒体对象，同键重放同 msg_id。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_send_round_trips_and_is_idempotent() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "file-ok-a").await;
    let (bob, tb) = register(&app, "file-ok-b").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);

    let bytes = b"hello file over http";
    let media_id = upload_file_object(&app, &ta, bytes).await;
    let digest = ids::sha256_hex(bytes);

    // 声明大小与媒体对象不一致 ⇒ 400，不得落库。
    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "file",
            "media_id": media_id,
            "name": "note.txt",
            "size": bytes.len() + 1,
            "sha256": digest,
            "idempotency_key": "file-bad-size",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "大小不符：{body}");
    assert!(body.to_string().contains("FILE_SIZE_MISMATCH"), "{body}");

    let payload = json!({
        "kind": "file",
        "media_id": media_id,
        "name": "note.txt",
        "size": bytes.len(),
        "sha256": digest,
        "idempotency_key": "file-ok-1",
    });
    let (status, sent) = post_send(&app, &ta, &conv, payload.clone()).await;
    assert_eq!(status, StatusCode::OK, "send file: {sent}");
    let msg_id = sent["msg_id"].as_str().expect("msg_id").to_string();

    let rows = wait_rows(&app, &tb, &conv, 1).await;
    let v = &rows[0];
    assert_eq!(v["kind"], "msg.file", "文件消息类型：{v}");
    assert_eq!(v["payload"]["media_id"], media_id);
    assert_eq!(v["payload"]["name"], "note.txt");
    assert_eq!(v["payload"]["size"], bytes.len());
    assert_eq!(v["payload"]["sha256"], digest);

    let (status, replay) = post_send(&app, &ta, &conv, payload).await;
    assert_eq!(status, StatusCode::OK, "replay file: {replay}");
    assert_eq!(replay["msg_id"], msg_id, "同键重放必须同一 msg_id");
    assert_eq!(history(&app, &tb, &conv).await.len(), 1, "不得重复落库");

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}

/// 表情消息走 HTTP：只接受 image/* 或 purpose=sticker；落库 `msg.sticker`，同键重放同 msg_id。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sticker_send_round_trips_and_rejects_text_media() {
    let stack = boot().await;
    let app = stack.app.clone();
    let (alice, ta) = register(&app, "sticker-ok-a").await;
    let (bob, tb) = register(&app, "sticker-ok-b").await;
    befriend(&app, &ta, &bob, &tb).await;
    let conv = direct(&alice, &bob);

    // 普通文本文件不能当表情。
    let text_id = upload_file_object(&app, &ta, b"not an image").await;
    let (status, body) = post_send(
        &app,
        &ta,
        &conv,
        json!({
            "kind": "sticker",
            "media_id": text_id,
            "sticker": "note",
            "pack": "default",
            "idempotency_key": "sticker-bad",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "非图片媒体：{body}");
    assert!(body.to_string().contains("MEDIA_NOT_STICKER"), "{body}");

    let media_id = upload_sticker_object(&app, &ta, b"fake-png-sticker").await;
    let payload = json!({
        "kind": "sticker",
        "media_id": media_id,
        "sticker": "wave",
        "pack": "default",
        "idempotency_key": "sticker-ok-1",
    });
    let (status, sent) = post_send(&app, &ta, &conv, payload.clone()).await;
    assert_eq!(status, StatusCode::OK, "send sticker: {sent}");
    let msg_id = sent["msg_id"].as_str().expect("msg_id").to_string();

    let rows = wait_rows(&app, &tb, &conv, 1).await;
    let v = &rows[0];
    assert_eq!(v["kind"], "msg.sticker", "表情消息类型：{v}");
    assert_eq!(v["payload"]["media_id"], media_id);
    assert_eq!(v["payload"]["pack"], "default");
    assert_eq!(v["payload"]["id"], "wave");

    let (status, replay) = post_send(&app, &ta, &conv, payload).await;
    assert_eq!(status, StatusCode::OK, "replay sticker: {replay}");
    assert_eq!(replay["msg_id"], msg_id, "同键重放必须同一 msg_id");
    assert_eq!(history(&app, &tb, &conv).await.len(), 1, "不得重复落库");

    stack.shutdown(std::time::Duration::from_secs(2)).await;
}
