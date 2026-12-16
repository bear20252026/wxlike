//! `runtime::router` 单元测试（从原 `router.rs` 内联 `#[cfg(test)]` 迁出）。

use super::*;
use crate::ports::{TransportError, TransportResponse};
use std::collections::VecDeque;

fn action(id: &str) -> ActionId {
    ActionId::parse(id).expect("action id")
}

#[test]
fn every_catalog_action_is_either_routed_or_declared_composite() {
    // 防漂移：catalog 加一条命令，这里必须跟着表态
    for spec in wxlike_cmd::CATALOG {
        let routed = ROUTES.iter().any(|r| r.id == spec.id);
        let composite = COMPOSITE.iter().any(|(id, _)| *id == spec.id);
        assert!(
            routed ^ composite,
            "{} 既没路由也没登记为复合命令（或两边都登记了）",
            spec.id
        );
    }
    // 反向：路由表里不许有 catalog 没有的命令
    for route in ROUTES {
        assert!(
            wxlike_cmd::CATALOG.iter().any(|s| s.id == route.id),
            "{} 在路由表里但 catalog 里没有",
            route.id
        );
    }
}

#[test]
fn path_placeholders_are_substituted_and_encoded() {
    let params = json!({"conv": "d-a~b", "before_seq": 10, "limit": 20});
    let request = route(&action("conv.history"), &params).expect("route");
    assert_eq!(request.path, "/api/history/d-a~b?before_seq=10&limit=20");
    assert_eq!(request.method, HttpMethod::Get);
}

#[test]
fn optional_params_get_defaults() {
    let request = route(&action("conv.history"), &json!({"conv": "c1"})).expect("route");
    assert_eq!(request.path, "/api/history/c1?before_seq=0&limit=50");
}

#[test]
fn query_metacharacters_do_not_break_the_path() {
    let request = route(&action("msg.search"), &json!({"q": "a b&c#d"})).expect("route");
    assert_eq!(
        request.path,
        "/api/search/messages?q=a%20b%26c%23d&limit=20"
    );
}

#[test]
fn non_ascii_path_and_query_are_utf8_percent_encoded() {
    let request =
        route(&action("msg.search"), &json!({"q": "你好 😀", "limit": 20})).expect("route");
    assert_eq!(
        request.path,
        "/api/search/messages?q=%E4%BD%A0%E5%A5%BD%20%F0%9F%98%80&limit=20"
    );

    let request = route(
        &action("conv.history"),
        &json!({"conv": "会话/一", "before_seq": 0, "limit": 50}),
    )
    .expect("route");
    assert_eq!(
        request.path,
        "/api/history/%E4%BC%9A%E8%AF%9D%2F%E4%B8%80?before_seq=0&limit=50"
    );
}

#[test]
fn msg_send_carries_reply_to_as_quote_of() {
    let request = route(
        &action("msg.send"),
        &json!({
            "conv": "c1", "text": "hi", "reply_to": "00112233445566778899aabbccddeeff"
        }),
    )
    .expect("route");
    let body: Value = serde_json::from_slice(request.body.as_ref().expect("body")).expect("json");
    assert_eq!(body["quote_of"], "00112233445566778899aabbccddeeff");
    assert!(body.get("reply_to").is_none());
}

#[test]
fn request_idempotency_key_is_the_only_source() {
    let key = IdempotencyKey::parse("k-1").expect("key");
    let params = with_request_idempotency(&json!({"conv": "c1"}), Some(&key)).expect("merge");
    assert_eq!(params["idempotency_key"], "k-1");

    let params = with_request_idempotency(&json!({"idempotency_key": "k-1"}), Some(&key))
        .expect("same key is accepted");
    assert_eq!(params["idempotency_key"], "k-1");

    let err = with_request_idempotency(&json!({"idempotency_key": "other"}), Some(&key))
        .expect_err("conflicting keys must fail");
    assert_eq!(err.code(), "invalid_argument");
}

#[test]
fn write_body_keeps_only_declared_fields() {
    let params = json!({
        "conv": "c1", "text": "hi", "idempotency_key": "k1",
        "extra": "should be dropped"
    });
    let request = route(&action("msg.send"), &params).expect("route");
    let body: Value = serde_json::from_slice(request.body.as_ref().expect("body")).expect("json");
    assert_eq!(body["text"], "hi");
    assert!(body.get("extra").is_none(), "未声明字段不该进 body");
    assert_eq!(
        request.command.as_ref().map(|c| c.as_str()),
        Some("msg.send"),
        "审计标记必须带上"
    );
}

#[test]
fn missing_required_param_is_a_field_error() {
    let err = route(&action("msg.get"), &json!({"conv": "c1"})).expect_err("缺 msg_id");
    assert_eq!(err.code(), "invalid_argument");
    assert!(err.message().contains("msg_id"), "{}", err.message());
}

#[test]
fn composite_commands_fail_with_a_reason() {
    let err = route(&action("conv.list"), &json!({})).expect_err("复合命令");
    assert!(err.message().contains("会话列表"), "{}", err.message());
    let err = route(&action("msg.unknown"), &json!({})).expect_err("未登记");
    assert!(err.message().contains("未登记"), "{}", err.message());
}

/// 复合命令测试替身：按脚本吐响应，记录路径。
struct ScriptTransport {
    script: std::sync::Mutex<VecDeque<Result<TransportResponse, TransportError>>>,
    paths: std::sync::Mutex<Vec<String>>,
}

impl ScriptTransport {
    fn with(script: Vec<(u16, Value)>) -> Self {
        Self {
            script: std::sync::Mutex::new(
                script
                    .into_iter()
                    .map(|(status, body)| {
                        Ok(TransportResponse {
                            status,
                            body: body.to_string().into_bytes(),
                        })
                    })
                    .collect(),
            ),
            paths: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn paths(&self) -> Vec<String> {
        self.paths.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[async_trait::async_trait]
impl Transport for ScriptTransport {
    async fn send(&self, request: TransportRequest) -> Result<TransportResponse, TransportError> {
        self.paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(request.path);
        self.script
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
            .unwrap_or(Ok(TransportResponse {
                status: 503,
                body: b"{\"error\":\"no script\"}".to_vec(),
            }))
    }

    async fn subscribe(
        &self,
        _request: wxlike_types::SubscribeRequest,
    ) -> Result<Box<dyn crate::ports::EventSource>, TransportError> {
        Err(TransportError::Protocol("测试替身不支持订阅".to_string()))
    }
}

/// `conv.list` 复合：一次 dispatch 打多个端点，字段与 Executor 的版本一致。
#[tokio::test]
async fn conv_list_composite_fans_out_to_groups_friends_and_unread() {
    let transport = ScriptTransport::with(vec![
        (200, json!({"user_id": "alice"})), // /api/me
        (200, json!([{"id": "g-1", "name": "群", "member_count": 3}])), // /api/groups/mine
        (200, json!([{"friend_id": "bob"}])), // /api/friends
        (200, json!({"unread": 2})),        // 群未读
        (200, json!({"unread": 5})),        // 直聊未读
    ]);
    let value = composite(&transport, &action("conv.list"), &json!({}), None)
        .await
        .expect("复合 conv.list");
    let list = value.as_array().expect("数组");
    assert_eq!(list.len(), 2, "{value}");
    assert_eq!(list[0]["conv"], "g-1");
    assert_eq!(list[0]["kind"], "group");
    assert_eq!(list[0]["unread"], 2);
    // 直聊 id 是确定性推导（d-小~大）
    assert_eq!(list[1]["conv"], "d-alice~bob");
    assert_eq!(list[1]["unread"], 5);
    let paths = transport.paths();
    assert_eq!(
        paths,
        vec![
            "/api/me",
            "/api/groups/mine",
            "/api/friends",
            "/api/conv/g-1/unread",
            "/api/conv/d-alice~bob/unread",
        ]
    );
}

/// 未读单条失败不炸列表：会话仍在，未读置空并带原因码。
#[tokio::test]
async fn conv_list_tolerates_unread_failures() {
    let transport = ScriptTransport::with(vec![
        (200, json!({"user_id": "a"})),
        (200, json!([])), // 没有群
        (200, json!([{"friend_id": "b"}])),
        (403, json!({"error": "not a member"})),
    ]);
    let value = composite(&transport, &action("conv.list"), &json!({}), None)
        .await
        .expect("复合 conv.list");
    let list = value.as_array().expect("数组");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["unread"], Value::Null);
    assert_eq!(list[0]["unread_error"], "forbidden");
}

/// 群/好友列表失败必须显式报错：不能把半份会话清单当成完整结果。
#[tokio::test]
async fn conv_list_surfaces_group_and_friend_failures() {
    let transport = ScriptTransport::with(vec![
        (200, json!({"user_id": "a"})),
        (500, json!({"error": "groups unavailable"})),
    ]);
    let err = composite(&transport, &action("conv.list"), &json!({}), None)
        .await
        .expect_err("groups failure must surface");
    assert_eq!(err.code(), "internal", "{err:?}");

    let transport = ScriptTransport::with(vec![
        (200, json!({"user_id": "a"})),
        (200, json!([])),
        (403, json!({"error": "friends forbidden"})),
    ]);
    let err = composite(&transport, &action("conv.list"), &json!({}), None)
        .await
        .expect_err("friends failure must surface");
    assert_eq!(err.code(), "forbidden", "{err:?}");
}

/// `conv.ack` 复合：带 seq / 不带 seq 两种 body，同一端点。
#[tokio::test]
async fn conv_ack_composite_picks_the_body_by_seq() {
    let with_seq = ScriptTransport::with(vec![(200, json!({"ok": true}))]);
    let value = composite(
        &with_seq,
        &action("conv.ack"),
        &json!({"conv": "g-1", "seq": 42}),
        None,
    )
    .await
    .expect("带 seq");
    assert_eq!(value["ok"], true);
    assert_eq!(with_seq.paths(), vec!["/api/conv/g-1/read"]);

    let no_seq = ScriptTransport::with(vec![(200, json!({"ok": true}))]);
    composite(&no_seq, &action("conv.ack"), &json!({"conv": "g-1"}), None)
        .await
        .expect("不带 seq");
    assert_eq!(no_seq.paths(), vec!["/api/conv/g-1/read"]);
}

/// 核心未实现的复合命令：立刻、明确地报错，且**不可重试**——
/// 写命令的可重试错误会被 outbox 当成"已排队"，那就是静默丢给后台空转。
#[tokio::test]
async fn host_only_composites_fail_fast_with_a_named_fallback() {
    for id in ["msg.list", "video.job.create"] {
        let err = composite(
            &ScriptTransport::with(vec![]),
            &action(id),
            &json!({}),
            None,
        )
        .await
        .expect_err(id);
        assert_eq!(err.code(), "invalid_argument", "{id}");
        assert!(!err.is_retryable(), "{id} 不可重试");
        assert!(
            err.message().contains("wxlike-client"),
            "{id} 必须点名宿主回退路径：{}",
            err.message()
        );
    }
}
