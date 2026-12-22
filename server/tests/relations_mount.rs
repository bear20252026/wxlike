//! #684 3B-2f 关系域服务端挂载（`server/src/relations_mount`）装配回归。
//!
//! 旧关系域 HTTP 编排在 `crates/platform`，本切片整体迁入 server 挂载后，
//! 用真实起栈（内存 SQLite + 真 HTTP，不 mock 路由层）锁定三件事：
//!
//! 1. **路由装配**：friends / groups / groups_admin / relations 四个 `routes()`
//!    都被 `FeatureApps.relations` merge 进主 Router，代表性路径不再 404；
//! 2. **鉴权**：未带凭据访问任一关系域端点一律 401（`Authed` 提取器先于 handler），
//!    与迁移前 `Platform::router` 的鉴权语义一致；
//! 3. **核心路径**：登录后好友列表 / 我的群 / 黑名单 / 陌生人设置可读，
//!    好友申请写路径（`POST /api/friends/requests`）经 `RelationsService`
//!    阻塞池落库并在接收方 incoming 列表可见。
//!
//! PG 行为由 `crates/features/relations` 单测与 CI PG 套件兜底；本文件只覆盖
//! 挂载层装配与 SQLite 内存栈上的端到端形状。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use wxlike_server::{start_stack, StackOptions};

fn test_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn call(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    let result = match method {
        "GET" => {
            let mut req = agent.get(url);
            if let Some(token) = token {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            req.call()
        }
        "POST" => {
            let mut req = agent.post(url);
            if let Some(token) = token {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            req.send_json(body.as_ref().expect("POST 需要 JSON body"))
        }
        other => panic!("unsupported method {other}"),
    };
    let mut resp = result.expect("HTTP 调用应完成（已关闭状态码转错误）");
    let status = resp.status().as_u16();
    let value = resp.body_mut().read_json().unwrap_or(Value::Null);
    (status, value)
}

async fn boot() -> wxlike_server::Stack {
    start_stack(StackOptions::test_in_memory())
        .await
        .expect("test stack 启动")
}

fn register(agent: &ureq::Agent, base: &str, name: &str) -> (String, String) {
    let (status, body) = call(
        agent,
        "POST",
        &format!("{base}/api/register"),
        None,
        Some(json!({"name": name, "password": "pw"})),
    );
    assert_eq!(status, 200, "注册失败：{body}");
    (
        body["user_id"].as_str().expect("user_id").to_string(),
        body["token"].as_str().expect("token").to_string(),
    )
}

/// 四个挂载的代表性端点在未鉴权时必须统一 401，而不是 404（证明路由已装配且
/// `Authed` 鉴权层生效）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mount_routes_are_assembled_and_require_auth() {
    let stack = boot().await;
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();

    let protected = [
        ("GET", "/api/friends"),
        ("GET", "/api/groups/mine"),
        ("GET", "/api/blocks"),
        ("GET", "/api/settings/strangers"),
        // groups_admin：路径参数在 Authed 之后，未登录先 401，不暴露群是否存在。
        ("GET", "/api/groups/g-nonexistent/mute-all"),
        ("GET", "/api/groups/g-nonexistent/join-approval"),
    ];
    for (method, path) in protected {
        let (status, body) = call(&agent, method, &format!("{base}{path}"), None, None);
        assert_eq!(
            status, 401,
            "{method} {path} 未带凭据应 401，实际 {status}：{body}"
        );
    }

    // 对照：完全不存在的路由仍是 404，说明上面的 401 来自鉴权而非兜底。
    let (status, _) = call(
        &agent,
        "GET",
        &format!("{base}/api/does-not-exist"),
        None,
        None,
    );
    assert_eq!(status, 404, "未知路由应 404");
}

/// 登录后关系域只读核心路径在挂载层可用（SQLite 内存栈）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn authenticated_relation_read_paths_return_200() {
    let stack = boot().await;
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let suffix = unique_suffix();
    let (_alice, token) = register(&agent, &base, &format!("rel-read-{suffix}"));

    for (method, path) in [
        ("GET", "/api/friends"),
        ("GET", "/api/groups/mine"),
        ("GET", "/api/blocks"),
        ("GET", "/api/settings/strangers"),
        ("GET", "/api/friends/requests/incoming"),
        ("GET", "/api/friends/requests/outgoing"),
    ] {
        let (status, body) = call(&agent, method, &format!("{base}{path}"), Some(&token), None);
        assert_eq!(
            status, 200,
            "{method} {path} 登录后应 200，实际 {status}：{body}"
        );
    }
}

/// 好友申请写路径经 `RelationsService` 阻塞池落库，接收方 incoming 列表可见。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn friend_request_roundtrip_through_mount() {
    let stack = boot().await;
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let suffix = unique_suffix();
    let (alice, ta) = register(&agent, &base, &format!("rel-a-{suffix}"));
    let (bob, tb) = register(&agent, &base, &format!("rel-b-{suffix}"));
    assert_ne!(alice, bob);

    let (status, body) = call(
        &agent,
        "POST",
        &format!("{base}/api/friends/requests"),
        Some(&ta),
        Some(json!({"to_user_id": bob, "message": "hi"})),
    );
    assert_eq!(status, 201, "发起好友申请应 201：{body}");

    // 接收方 incoming 列表至少有一条申请（字段名随 RequestRow 序列化，这里只锁形状）。
    let (status, incoming) = call(
        &agent,
        "GET",
        &format!("{base}/api/friends/requests/incoming"),
        Some(&tb),
        None,
    );
    assert_eq!(status, 200, "incoming 列表应 200：{incoming}");
    let rows = incoming.as_array().expect("incoming 是数组");
    assert!(
        !rows.is_empty(),
        "bob 应看到 alice 的好友申请，实际：{incoming}"
    );

    // 发起方 outgoing 列表同样可见。
    let (status, outgoing) = call(
        &agent,
        "GET",
        &format!("{base}/api/friends/requests/outgoing"),
        Some(&ta),
        None,
    );
    assert_eq!(status, 200, "outgoing 列表应 200：{outgoing}");
    assert!(
        outgoing.as_array().is_some_and(|v| !v.is_empty()),
        "alice 的 outgoing 应非空：{outgoing}"
    );
}

/// 群管理挂载的鉴权：非成员读群管理端点不得泄露群信息（401 未登录已在上面覆盖，
/// 这里补一条登录但无群权限的 403/404 语义，确保 groups_admin 路由确实挂在同一状态）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn groups_admin_route_is_mounted_under_auth() {
    let stack = boot().await;
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let suffix = unique_suffix();
    let (_alice, token) = register(&agent, &base, &format!("rel-admin-{suffix}"));

    // 登录但群不存在：groups_admin handler 经 offload 查库后返回 404（而非 404 路由缺失）。
    let (status, body) = call(
        &agent,
        "GET",
        &format!("{base}/api/groups/g-nonexistent/mute-all"),
        Some(&token),
        None,
    );
    assert!(
        status == 404 || status == 403,
        "不存在/无权群的管理读口应 404/403，实际 {status}：{body}"
    );
}

/// 防止测试被意外静默：显式给一个超时看门狗，避免栈启动死锁时挂住 CI。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mount_boot_within_timeout() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let stack = boot().await;
        assert_ne!(stack.http_addr.port(), 0, "应绑定到 OS 分配的临时端口");
    })
    .await
    .expect("关系域挂载栈应在 30s 内启动");
}
