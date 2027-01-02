//! Shared helpers for platform integration tests: a real axum router driven by
//! `tower::oneshot`, plus an `EventSink` recorder that captures the system
//! envelopes the platform pushes through the hub abstraction.
//!
//! Each `tests/*.rs` file compiles its own copy of this module and uses a
//! different subset of it, so unused helpers are expected, not dead code.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_core::Envelope;
use wxlike_platform::{AccountFundsGate, Platform, PlatformOptions, PlatformState};
// #684 3B-2f：关系域 HTTP 编排与服务层已迁到 server relations_mount。
// 平台集成测试经 dev-dep 复用真实挂载（dev 边不参与生产分层守卫）。
use wxlike_server::relations_mount::{
    assemble, FriendRequests, GroupMembership, GroupModeration, RelationsService, SocialGraph,
    SocialRelations,
};

pub fn platform() -> PlatformState {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        ..Default::default()
    };
    Platform::in_memory_with(opts).unwrap().shared()
}

/// 零余额资金闸：账户注销在真实装配中必须注入 commerce 读数；平台集成测试
/// 不装配 commerce 时，用它明确表示“钱包已结清”，避免默认 fail-closed 闸挡住
/// 仅验证非钱包域行为的注销 worker 测试。
pub struct ZeroFundsGate;

#[async_trait::async_trait]
impl AccountFundsGate for ZeroFundsGate {
    async fn available_minor(&self, _user_id: &str) -> wxlike_platform::Result<i64> {
        Ok(0)
    }

    async fn locked_minor(&self, _user_id: &str) -> wxlike_platform::Result<i64> {
        Ok(0)
    }
}

pub fn inject_zero_funds_gate(st: &PlatformState) {
    st.set_account_funds_gate(Arc::new(ZeroFundsGate));
}

/// 同一 `PlatformState` 对应的关系挂载（路由 + 服务）。按 `Arc` 指针缓存，
/// 保证 `app(state)` 发出的 HTTP 请求与测试里直接调用的关系服务（故障注入、
/// 直接断言）落在同一个 `RelationsService` 实例上（共享群缓存/故障开关）。
struct RelationMount {
    router: Router,
    service: Arc<RelationsService>,
}

static RELATION_MOUNTS: OnceLock<Mutex<HashMap<usize, RelationMount>>> = OnceLock::new();

fn relation_mount(state: &PlatformState) -> RelationMount {
    let key = Arc::as_ptr(state) as usize;
    let map = RELATION_MOUNTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(mount) = guard.get(&key) {
        return RelationMount {
            router: mount.router.clone(),
            service: mount.service.clone(),
        };
    }
    let (router, service) = assemble(state);
    let mount = RelationMount { router, service };
    guard.insert(
        key,
        RelationMount {
            router: mount.router.clone(),
            service: mount.service.clone(),
        },
    );
    mount
}

/// 测试专用：取与 [`app`] 同一实例的关系服务（故障注入/直接断言用）。
pub fn relations_service(state: &PlatformState) -> Arc<RelationsService> {
    relation_mount(state).service
}

pub fn app(state: PlatformState) -> Router {
    let mount = relation_mount(&state);
    // 平台存活路由 + #684 3B-2f 迁入 server 的关系域路由（friends/groups/
    // groups_admin/relations），保持旧 `Platform::router` 时代的完整 HTTP 面。
    Platform::router(state).merge(mount.router)
}

/// 测试适配扩展：#684 3B-2f 后关系域方法从 `Platform` 迁到 server
/// `RelationsService`。平台集成测试仍按旧调用面 `state.are_friends(...)`、
/// `state.create_group(...)` 书写；这里委托给与 [`app`] 共享的缓存服务，避免
/// 逐文件改写数十个调用点，且不重写任何规则（规则仍在 server relations_mount
/// 与 wxlike-relations crate）。
pub trait PlatformRelExt {
    fn rel_service(&self) -> Arc<RelationsService>;

    async fn are_friends(&self, a: &str, b: &str) -> wxlike_platform::Result<bool>;
    async fn friends(
        &self,
        me: &str,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::FriendRow>>;
    async fn send_friend_request(
        &self,
        from: &str,
        to: &str,
        message: &str,
    ) -> wxlike_platform::Result<(String, String)>;
    async fn shared_group_ids(&self, a: &str, b: &str) -> wxlike_platform::Result<Vec<String>>;
    async fn stranger_accepted(&self, a: &str, b: &str) -> wxlike_platform::Result<bool>;
    async fn is_muted(&self, group: &str, user: &str) -> wxlike_platform::Result<bool>;
    async fn group_qr_joinability(
        &self,
        group: &str,
        user: &str,
    ) -> wxlike_platform::Result<wxlike_server::relations_mount::GroupQrJoinability>;
    async fn may_join_by_qr(&self, group: &str, user: &str) -> wxlike_platform::Result<bool>;
    async fn create_group(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
    ) -> wxlike_platform::Result<String>;
    fn fault_inject_group_create(&self, on: bool);

    // ---- 好友申请切片（FriendRequests）----
    async fn accept_request(
        &self,
        me: &str,
        req_id: &str,
    ) -> wxlike_platform::Result<wxlike_server::relations_mount::RequestRow>;
    async fn decline_request(
        &self,
        me: &str,
        req_id: &str,
    ) -> wxlike_platform::Result<wxlike_server::relations_mount::RequestRow>;
    async fn incoming_requests(
        &self,
        me: &str,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::RequestRow>>;
    async fn outgoing_requests(
        &self,
        me: &str,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::RequestRow>>;

    // ---- 好友变更/消息门（SocialRelations）----
    async fn changes(
        &self,
        me: &str,
        since: i64,
        limit: i64,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::ChangeRow>>;
    async fn changes_head(&self, me: &str) -> wxlike_platform::Result<i64>;
    async fn may_message(
        &self,
        from: &str,
        to: &str,
    ) -> wxlike_platform::Result<wxlike_relations::port::MessageGate>;

    // ---- 群生命周期/缓存（RelationsServiceApi）----
    async fn add_members(
        &self,
        group_id: &str,
        actor: &str,
        user_ids: &[String],
    ) -> wxlike_platform::Result<usize>;
    async fn remove_member(
        &self,
        group_id: &str,
        actor: &str,
        target: &str,
    ) -> wxlike_platform::Result<()>;
    async fn leave_group(&self, group_id: &str, actor: &str) -> wxlike_platform::Result<()>;
    async fn cached_members(&self, group_id: &str) -> wxlike_platform::Result<Option<Vec<String>>>;
    fn group_cache_len(&self) -> usize;
    async fn decide_join_request(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> wxlike_platform::Result<()>;
    async fn group_header(
        &self,
        group_id: &str,
    ) -> wxlike_platform::Result<Option<(String, String, String, i64)>>;
    async fn is_member(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<bool>;
    async fn role_of(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<String>;
}

impl PlatformRelExt for PlatformState {
    fn rel_service(&self) -> Arc<RelationsService> {
        relations_service(self)
    }

    async fn are_friends(&self, a: &str, b: &str) -> wxlike_platform::Result<bool> {
        self.rel_service().are_friends(a, b).await
    }

    async fn friends(
        &self,
        me: &str,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::FriendRow>> {
        self.rel_service().friends(me).await
    }

    async fn send_friend_request(
        &self,
        from: &str,
        to: &str,
        message: &str,
    ) -> wxlike_platform::Result<(String, String)> {
        self.rel_service()
            .send_friend_request(from, to, message)
            .await
    }

    async fn shared_group_ids(&self, a: &str, b: &str) -> wxlike_platform::Result<Vec<String>> {
        self.rel_service().shared_group_ids(a, b).await
    }

    async fn stranger_accepted(&self, a: &str, b: &str) -> wxlike_platform::Result<bool> {
        self.rel_service().stranger_accepted(a, b).await
    }

    async fn is_muted(&self, group: &str, user: &str) -> wxlike_platform::Result<bool> {
        self.rel_service().is_muted(group, user).await
    }

    async fn group_qr_joinability(
        &self,
        group: &str,
        user: &str,
    ) -> wxlike_platform::Result<wxlike_server::relations_mount::GroupQrJoinability> {
        self.rel_service().group_qr_joinability(group, user).await
    }

    async fn may_join_by_qr(&self, group: &str, user: &str) -> wxlike_platform::Result<bool> {
        self.rel_service().may_join_by_qr(group, user).await
    }

    async fn create_group(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
    ) -> wxlike_platform::Result<String> {
        self.rel_service()
            .create_group(owner, name, member_ids)
            .await
    }

    fn fault_inject_group_create(&self, on: bool) {
        self.rel_service().fault_inject_group_create(on)
    }

    async fn accept_request(
        &self,
        me: &str,
        req_id: &str,
    ) -> wxlike_platform::Result<wxlike_server::relations_mount::RequestRow> {
        self.rel_service().accept_request(me, req_id).await
    }

    async fn decline_request(
        &self,
        me: &str,
        req_id: &str,
    ) -> wxlike_platform::Result<wxlike_server::relations_mount::RequestRow> {
        self.rel_service().decline_request(me, req_id).await
    }

    async fn incoming_requests(
        &self,
        me: &str,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::RequestRow>> {
        self.rel_service().incoming_requests(me).await
    }

    async fn outgoing_requests(
        &self,
        me: &str,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::RequestRow>> {
        self.rel_service().outgoing_requests(me).await
    }

    async fn changes(
        &self,
        me: &str,
        since: i64,
        limit: i64,
    ) -> wxlike_platform::Result<Vec<wxlike_server::relations_mount::ChangeRow>> {
        self.rel_service().changes(me, since, limit).await
    }

    async fn changes_head(&self, me: &str) -> wxlike_platform::Result<i64> {
        self.rel_service().changes_head(me).await
    }

    async fn may_message(
        &self,
        from: &str,
        to: &str,
    ) -> wxlike_platform::Result<wxlike_relations::port::MessageGate> {
        self.rel_service().may_message(from, to).await
    }

    async fn add_members(
        &self,
        group_id: &str,
        actor: &str,
        user_ids: &[String],
    ) -> wxlike_platform::Result<usize> {
        self.rel_service()
            .add_members(group_id, actor, user_ids)
            .await
    }

    async fn remove_member(
        &self,
        group_id: &str,
        actor: &str,
        target: &str,
    ) -> wxlike_platform::Result<()> {
        self.rel_service()
            .remove_member(group_id, actor, target)
            .await
    }

    async fn leave_group(&self, group_id: &str, actor: &str) -> wxlike_platform::Result<()> {
        self.rel_service().leave_group(group_id, actor).await
    }

    async fn cached_members(&self, group_id: &str) -> wxlike_platform::Result<Option<Vec<String>>> {
        self.rel_service().cached_members(group_id).await
    }

    fn group_cache_len(&self) -> usize {
        self.rel_service().group_cache_len()
    }

    async fn decide_join_request(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> wxlike_platform::Result<()> {
        self.rel_service()
            .decide_join_request(group, actor, user, approve)
            .await
    }

    async fn group_header(
        &self,
        group_id: &str,
    ) -> wxlike_platform::Result<Option<(String, String, String, i64)>> {
        self.rel_service().group_header(group_id).await
    }

    async fn is_member(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<bool> {
        self.rel_service().is_member(group_id, user_id).await
    }

    async fn role_of(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<String> {
        self.rel_service().role_of(group_id, user_id).await
    }
}

pub fn req(method: &str, path: &str, body: Option<Value>, token: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    b.body(match body {
        Some(v) => Body::from(v.to_string()),
        None => Body::empty(),
    })
    .unwrap()
}

pub async fn call(app: &Router, r: Request<Body>) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, body)
}

/// Registers a user and returns `(user_id, token)`.
pub async fn signup(app: &Router, name: &str) -> (String, String) {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/register",
            Some(json!({"name": name, "password": "pw"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "signup {name}: {body}");
    (
        body["user_id"].as_str().unwrap().to_string(),
        body["token"].as_str().unwrap().to_string(),
    )
}

/// Captures system envelopes instead of sending them over QUIC.
#[derive(Clone, Default)]
pub struct Recorder {
    events: Arc<Mutex<Vec<Envelope>>>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn take(&self) -> Vec<Envelope> {
        let mut v = self.events.lock().unwrap();
        std::mem::take(&mut *v)
    }

    pub fn count(&self) -> usize {
        self.events.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl wxlike_platform::EventSink for Recorder {
    async fn publish(&self, env: Envelope) -> anyhow::Result<()> {
        self.events.lock().unwrap().push(env);
        Ok(())
    }
}
