//! M-36：真实组合根上的封禁必须主动关闭 idle 的 QUIC 连接。
//!
//! 之前的验收只证明平台端口能投递命令、hub 能被手动断开；`start_stack`
//! 没有注入 `ChannelGovernanceSink`，所以生产路径里封禁只删除 sessions 行，
//! 一个不说话的连接不会收到下一帧，可能一直挂到自然断开。这个测试从
//! **真实 HTTP 管理端点**打到 **真实 hub**，并刻意让受害者保持 idle。

use std::time::{Duration, Instant};

use rusqlite::Connection;
use wxlike_core::types::now_ms;
use wxlike_identity::{device, session, Audience};
use wxlike_server::{start_stack, Stack, StackOptions};
use wxlike_transport_client::Client;

fn opts() -> (StackOptions, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-m36-{}-{}",
        std::process::id(),
        wxlike_platform::random_hex(6)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("wxlike.db");
    (
        StackOptions {
            allow_nonpersistent_content: true,
            hub_id: "m36".into(),
            db_path: Some(db.to_string_lossy().to_string()),
            mq_mode: "memory".into(),
            http_bind: "127.0.0.1:0".parse().unwrap(),
            quic_bind: "127.0.0.1:0".parse().unwrap(),
            admin: None,
        },
        db,
    )
}

fn register(base: &str, name: &str) -> (String, String) {
    let reply: serde_json::Value = ureq::post(&format!("{base}/api/register"))
        .send_json(serde_json::json!({"name": name, "password": "pw"}))
        .expect("register")
        .body_mut()
        .read_json()
        .unwrap();
    (
        reply["user_id"].as_str().unwrap().to_string(),
        reply["token"].as_str().unwrap().to_string(),
    )
}

/// 在平台库里直接签发一个 Admin audience 会话（管理端登录的测试等价物）。
fn admin_token(db: &std::path::Path, operator: &str) -> String {
    let conn = Connection::open(db).unwrap();
    conn.execute_batch("PRAGMA busy_timeout = 5000;").unwrap();
    let reg = device::Registration {
        platform: "desktop".to_string(),
        label: "M-36 admin".to_string(),
        os_version: "linux".to_string(),
        app_version: "1.0.0".to_string(),
        identity_key: "m36-admin-key".to_string(),
    };
    device::register_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        operator,
        "m36-admin-device",
        &reg,
        now_ms() as i64,
    )
    .unwrap();
    session::open(
        &conn,
        operator,
        "m36-admin-device",
        Audience::Admin,
        60_000,
        "127.0.0.1",
        now_ms() as i64,
    )
    .unwrap()
    .access_token
}

async fn wait_conn(stack: &Stack, user: &str, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while stack.hub.conn_count(user).await != expected {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {user} to have {expected} connection(s)"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn admin_suspend_closes_an_idle_live_quic_connection() {
    let (options, db) = opts();
    let stack = start_stack(options).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);

    let (victim, victim_token) = register(&base, "m36-victim");
    let (operator, _operator_user_token) = register(&base, "m36-operator");
    let admin = admin_token(&db, &operator);

    // 受害者只握手，不说话：这正是旧实现漏掉的 idle registered connection。
    let client = Client::connect(stack.quic_addr, "localhost", &victim_token)
        .await
        .expect("victim connects");
    wait_conn(&stack, &victim, 1).await;

    let reply: serde_json::Value =
        ureq::post(&format!("{base}/api/admin/identity/users/{victim}/suspend"))
            .header("x-admin-token", &admin)
            .send_json(serde_json::json!({
                "reason": "M-36 live revoke",
                "actor": "m36-test",
                "trace": "m36"
            }))
            .expect("suspend request")
            .body_mut()
            .read_json()
            .unwrap();
    assert!(
        reply["sessions_revoked"].as_u64().unwrap_or(0) >= 1,
        "封禁必须撤销会话: {reply}"
    );

    wait_conn(&stack, &victim, 0).await;

    // 对端读侧必须观察到关闭，而不是只看到数据库行变了。
    let outcome = tokio::time::timeout(Duration::from_secs(5), client.next_envelope()).await;
    assert!(
        matches!(outcome, Ok(Err(_))),
        "idle client should see connection close, got {outcome:?}"
    );

    stack.shutdown(Duration::from_secs(2)).await;
}
