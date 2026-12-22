//! Task 3 / 交付 B：`PUT /api/groups/{id}` 群改名鉴权与参数回归。
//!
//! 覆盖四类：
//! * 200：群主改名成功、响应回新名、`audit_log` 落一条 `group.rename`；同名幂等不重复审计。
//! * 403：普通成员改名被拒（`code=forbidden`），审计不落。
//! * 404：非成员与不存在的群统一 404（不向陌生人确认群存在，与 `GET /api/groups/{id}` 同口径）。
//! * 400/422：空名/纯空白 400（handler 显式），超长名 422（全局 `validate::name`），群名不变。
//!
//! 真实起栈（内存/文件库 + 真 HTTP），不 mock 路由层。

use std::time::Duration;

use serde_json::{json, Value};
use wxlike_server::{start_stack, StackOptions};

fn test_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

fn boot_opts(name: &str) -> (StackOptions, String) {
    let dir =
        std::env::temp_dir().join(format!("wxlike-group-rename-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let db_path = dir.join("wxlike.db");
    let opts = StackOptions {
        allow_nonpersistent_content: true,
        hub_id: format!("gr-{name}"),
        db_path: Some(db_path.to_string_lossy().to_string()),
        mq_mode: "memory".into(),
        http_bind: "127.0.0.1:0".parse().expect("http bind"),
        quic_bind: "127.0.0.1:0".parse().expect("quic bind"),
        admin: None,
    };
    (opts, db_path.to_string_lossy().to_string())
}

fn call(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (u16, Value) {
    // ureq 3 的 get/delete 与 post/put 构造器泛型不同，不能合并成一个 req 变量；
    // 各分支直接返回 Result<Response, Error>，由返回类型统一。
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
        "PUT" => {
            let mut req = agent.put(url);
            if let Some(token) = token {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            req.send_json(body.as_ref().expect("PUT 需要 JSON body"))
        }
        "DELETE" => {
            let mut req = agent.delete(url);
            if let Some(token) = token {
                req = req.header("Authorization", format!("Bearer {token}"));
            }
            req.call()
        }
        other => panic!("unsupported method {other}"),
    };
    let mut resp = result.expect("HTTP 调用应完成（已关闭状态码转错误）");
    let status = resp.status().as_u16();
    let value = resp.body_mut().read_json().unwrap_or(Value::Null);
    (status, value)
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

fn create_group(
    agent: &ureq::Agent,
    base: &str,
    token: &str,
    name: &str,
    members: &[&str],
) -> String {
    let (status, body) = call(
        agent,
        "POST",
        &format!("{base}/api/groups"),
        Some(token),
        Some(json!({"name": name, "member_ids": members})),
    );
    assert_eq!(status, 200, "建群失败：{body}");
    body["group_id"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .expect("group_id")
        .to_string()
}

fn group_name(agent: &ureq::Agent, base: &str, token: &str, gid: &str) -> String {
    let (status, body) = call(
        agent,
        "GET",
        &format!("{base}/api/groups/{gid}"),
        Some(token),
        None,
    );
    assert_eq!(status, 200, "读群失败：{body}");
    body["name"].as_str().expect("name").to_string()
}

fn audit_count(db_path: &str, actor: &str, action: &str, target: &str) -> i64 {
    let conn = rusqlite::Connection::open(db_path).expect("open audit db");
    conn.query_row(
        "SELECT COUNT(*) FROM audit_log WHERE actor=?1 AND action=?2 AND target=?3",
        rusqlite::params![actor, action, target],
        |row| row.get(0),
    )
    .expect("audit query")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn group_rename_owner_success_and_audit() {
    tokio::time::timeout(
        Duration::from_secs(60),
        group_rename_owner_success_and_audit_inner(),
    )
    .await
    .expect("group_rename_owner_success_and_audit 超时（疑似死锁）");
}

async fn group_rename_owner_success_and_audit_inner() {
    let (opts, db_path) = boot_opts("owner");
    let stack = start_stack(opts).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let (alice, ta) = register(&agent, &base, "owner-alice");
    let (bob, _tb) = register(&agent, &base, "member-bob");
    let gid = create_group(&agent, &base, &ta, "old-name", &[&bob]);

    let (status, body) = call(
        &agent,
        "PUT",
        &format!("{base}/api/groups/{gid}"),
        Some(&ta),
        Some(json!({"name": "new-name"})),
    );
    assert_eq!(status, 200, "群主改名应成功：{body}");
    assert_eq!(body["name"].as_str(), Some("new-name"));
    assert_eq!(group_name(&agent, &base, &ta, &gid), "new-name");
    assert_eq!(
        audit_count(&db_path, &alice, "group.rename", &gid),
        1,
        "改名成功必须落一条审计"
    );

    // 同名幂等：200 且不新增审计（域层同名不写库、不写审计）。
    let (status, _) = call(
        &agent,
        "PUT",
        &format!("{base}/api/groups/{gid}"),
        Some(&ta),
        Some(json!({"name": "new-name"})),
    );
    assert_eq!(status, 200);
    assert_eq!(
        audit_count(&db_path, &alice, "group.rename", &gid),
        1,
        "同名幂等不得重复写审计"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn group_rename_member_forbidden() {
    tokio::time::timeout(
        Duration::from_secs(60),
        group_rename_member_forbidden_inner(),
    )
    .await
    .expect("group_rename_member_forbidden 超时（疑似死锁）");
}

async fn group_rename_member_forbidden_inner() {
    let (opts, db_path) = boot_opts("member");
    let stack = start_stack(opts).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let (_alice, ta) = register(&agent, &base, "owner-a");
    let (bob, tb) = register(&agent, &base, "plain-bob");
    let gid = create_group(&agent, &base, &ta, "keep-name", &[&bob]);

    let (status, body) = call(
        &agent,
        "PUT",
        &format!("{base}/api/groups/{gid}"),
        Some(&tb),
        Some(json!({"name": "hack-name"})),
    );
    assert_eq!(status, 403, "普通成员改名必须 403：{body}");
    assert_eq!(body["code"].as_str(), Some("forbidden"));
    assert_eq!(
        audit_count(&db_path, &bob, "group.rename", &gid),
        0,
        "被拒操作不得写审计"
    );
    assert_eq!(group_name(&agent, &base, &ta, &gid), "keep-name");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn group_rename_outsider_and_missing_are_404() {
    tokio::time::timeout(
        Duration::from_secs(60),
        group_rename_outsider_and_missing_are_404_inner(),
    )
    .await
    .expect("group_rename_outsider_and_missing_are_404 超时（疑似死锁）");
}

async fn group_rename_outsider_and_missing_are_404_inner() {
    let (opts, db_path) = boot_opts("missing");
    let stack = start_stack(opts).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let (_alice, ta) = register(&agent, &base, "owner-a");
    let (carol, tc) = register(&agent, &base, "outsider-c");
    let gid = create_group(&agent, &base, &ta, "secret-group", &[]);

    // 非成员：统一 404，不向陌生人确认群是否存在。
    let (status, body) = call(
        &agent,
        "PUT",
        &format!("{base}/api/groups/{gid}"),
        Some(&tc),
        Some(json!({"name": "x"})),
    );
    assert_eq!(status, 404, "非成员改名应 404（防存在性侧信道）：{body}");
    assert_eq!(body["code"].as_str(), Some("not_found"));

    // 群不存在但 id 格式合法（validate::id 仅允许字母数字）→ 404 而非 400。
    let missing = "nonexistentgroup0001";
    let (status, body) = call(
        &agent,
        "PUT",
        &format!("{base}/api/groups/{missing}"),
        Some(&ta),
        Some(json!({"name": "x"})),
    );
    assert_eq!(status, 404, "不存在的群应 404：{body}");
    assert_eq!(body["code"].as_str(), Some("not_found"));
    assert_eq!(audit_count(&db_path, &carol, "group.rename", &gid), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn group_rename_invalid_name_rejected() {
    tokio::time::timeout(
        Duration::from_secs(60),
        group_rename_invalid_name_rejected_inner(),
    )
    .await
    .expect("group_rename_invalid_name_rejected 超时（疑似死锁）");
}

async fn group_rename_invalid_name_rejected_inner() {
    let (opts, db_path) = boot_opts("badname");
    let stack = start_stack(opts).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let (alice, ta) = register(&agent, &base, "owner-a");
    let gid = create_group(&agent, &base, &ta, "keep-name", &[]);

    // 空名 / 纯空白：handler 请求体级 400。
    for empty in ["", "   "] {
        let (status, body) = call(
            &agent,
            "PUT",
            &format!("{base}/api/groups/{gid}"),
            Some(&ta),
            Some(json!({"name": empty})),
        );
        assert_eq!(status, 400, "空名必须 400：{body}");
        assert!(
            body["error"].as_str().unwrap_or("").contains("empty"),
            "{body}"
        );
    }

    // 超长名（65 > MAX_NAME_CHARS=64）：全局 validate::name → 422 稳定码。
    let long = "a".repeat(65);
    let (status, body) = call(
        &agent,
        "PUT",
        &format!("{base}/api/groups/{gid}"),
        Some(&ta),
        Some(json!({"name": long})),
    );
    assert_eq!(status, 422, "超长名应 422：{body}");
    assert_eq!(body["code"].as_str(), Some("invalid_argument"));

    assert_eq!(
        group_name(&agent, &base, &ta, &gid),
        "keep-name",
        "非法改名不得落库"
    );
    assert_eq!(audit_count(&db_path, &alice, "group.rename", &gid), 0);
}
