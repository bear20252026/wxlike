//! S2：帧形状契约——result 帧 flatten 规范 ActionResult，error 帧带规范
//! DomainError，fatal 帧带 message。生成端 decodeCoreFrame 据此解码。
use super::*;
use wxlike_types::{ActionId, ActionResult, Cursor, CursorKind, Seq};

#[test]
fn result_frame_flattens_action_result() {
    let result = ActionResult::ok(
        ActionId::parse("me.info").unwrap(),
        json!({"user_id": "u-1"}),
        1_700_000_000_000,
    );
    let frame: Value = serde_json::from_str(&result_json("req-9", &result)).unwrap();
    assert_eq!(frame["kind"], "result");
    assert_eq!(frame["request_id"], "req-9");
    assert_eq!(frame["action_id"], "me.info");
    assert_eq!(frame["status"], "ok");
    assert_eq!(frame["data"]["user_id"], "u-1");
    assert_eq!(frame["completed_at_ms"], 1_700_000_000_000u64);
    assert!(frame.get("payload").is_none(), "不应有 payload 包裹");
}

#[test]
fn result_frame_preserves_cursor_and_failed_error() {
    let mut result = ActionResult::ok(ActionId::parse("conv.history").unwrap(), json!({}), 1);
    result.cursor = Some(Cursor::at(CursorKind::Message, Seq::new(42)));
    let frame: Value = serde_json::from_str(&result_json("req-1", &result)).unwrap();
    assert!(frame["cursor"].is_string(), "cursor 不能丢：{frame}");

    let failed = ActionResult::failed(
        ActionId::parse("msg.send").unwrap(),
        DomainError::InvalidArgument {
            message: "bad".to_string(),
            field: None,
        },
        2,
    );
    let frame: Value = serde_json::from_str(&result_json("req-2", &failed)).unwrap();
    assert_eq!(frame["status"], "failed");
    assert_eq!(frame["error"]["code"], "invalid_argument");
}

#[test]
fn error_frame_nests_domain_error() {
    let err = DomainError::unavailable("net down");
    let frame: Value = serde_json::from_str(&error_json("req-3", &err)).unwrap();
    assert_eq!(frame["kind"], "error");
    assert_eq!(frame["request_id"], "req-3");
    assert_eq!(frame["error"]["code"], "unavailable");
    assert!(frame["retryable"].is_boolean());
    assert!(frame.get("code").is_none(), "code 不应拍平到顶层");
}

#[test]
fn fatal_frame_has_message() {
    let json = serde_json::to_string(&FatalFrame {
        kind: "fatal",
        message: "runtime gone",
    })
    .unwrap();
    let frame: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(frame["kind"], "fatal");
    assert_eq!(frame["message"], "runtime gone");
}

/// S3：队列有界——超容量丢最旧，队长不超过 QUEUE_CAP。
#[test]
fn bounded_queue_caps_length() {
    let q = BoundedQueue::default();
    for i in 0..(QUEUE_CAP + 500) {
        q.push(format!("evt-{i}"));
    }
    assert_eq!(q.len(), QUEUE_CAP, "队长必须封顶在 QUEUE_CAP");
}

/// S3：溢出后 drain 批首前置 overflow 帧，带丢弃数；消费者据此重同步。
#[test]
fn bounded_queue_drain_prepends_overflow_marker() {
    let q = BoundedQueue::default();
    for i in 0..(QUEUE_CAP + 10) {
        q.push(format!("evt-{i}"));
    }
    let batch = q.drain(Duration::from_millis(10), POLL_BATCH);
    let first: Value = serde_json::from_str(&batch[0]).unwrap();
    assert_eq!(first["kind"], "overflow", "批首应是 overflow 帧");
    assert_eq!(first["dropped"], 10, "丢了 10 条");
    // overflow 帧不占 batch 名额：其后还有真实事件（裸字符串）。
    assert!(batch.len() > 1, "overflow 后应仍有真实事件");
    assert!(batch[1].starts_with("evt-"), "第二条应是真实事件");
    // 溢出计数已清零：再 drain 不再重复报 overflow。
    let rest = q.drain(Duration::from_millis(10), POLL_BATCH);
    if !rest.is_empty() {
        assert!(
            !rest[0].contains("\"overflow\""),
            "溢出计数应已清零：{}",
            rest[0]
        );
    }
}

/// R5：batch=1 且有溢出时，同一批里 overflow + 首条真实事件都拿到
/// （overflow 不占名额，sink 线程不再延迟一个 tick）。
#[test]
fn overflow_does_not_consume_batch_slot() {
    let q = BoundedQueue::default();
    for i in 0..(QUEUE_CAP + 3) {
        q.push(format!("evt-{i}"));
    }
    let batch = q.drain(Duration::from_millis(10), 1);
    assert_eq!(
        batch.len(),
        2,
        "batch=1 应是 overflow + 1 条事件：{batch:?}"
    );
    let first: Value = serde_json::from_str(&batch[0]).unwrap();
    assert_eq!(first["kind"], "overflow");
    assert!(batch[1].starts_with("evt-"), "第二条应是真实事件");
}

/// S3：未溢出时 drain 不插 overflow 帧（正常路径不受影响）。
#[test]
fn bounded_queue_no_overflow_marker_when_not_full() {
    let q = BoundedQueue::default();
    q.push("a".to_string());
    q.push("b".to_string());
    let batch = q.drain(Duration::from_millis(10), POLL_BATCH);
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0], "a");
    assert_eq!(batch[1], "b");
}
