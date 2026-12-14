//! Task 3 / 交付 C：同一会话 50 路并发提交的 seq 一致性回归（只加测试，不改实现）。
//!
//! seq 单一源已在 `crates/message` 落地（`owner_seq` 表 + 事务内 `UPDATE ... RETURNING`
//! 原子分配，空信箱走同一分配器，幂等重放返回原 seq）。本测试在真实起栈的
//! HTTP + QUIC/WS 边界证明三件事：
//! 1. 50 路并发 HTTP 发送全部成功；
//! 2. HTTP 历史拉取的 seq 严格 1..=50，无重复、无空洞；
//! 3. 在线收件人经 WS/QUIC 推送收到的 seq 集合与 HTTP 拉取完全一致。

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use wxlike_core::MsgBody;
use wxlike_net::Client;
use wxlike_server::{start_stack, StackOptions};

fn test_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

fn boot_opts(name: &str) -> StackOptions {
    // 必须文件库：内存库下 Platform 与 hub 的 MessageStore 各开一份，信箱镜像不可见。
    let dir = std::env::temp_dir().join(format!("wxlike-seq-conc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join("wxlike.db");
    StackOptions {
        hub_id: format!("seq-{name}"),
        db_path: Some(path.to_string_lossy().to_string()),
        mq_mode: "memory".into(),
        http_bind: "127.0.0.1:0".parse().expect("http bind"),
        quic_bind: "127.0.0.1:0".parse().expect("quic bind"),
    }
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
        other => panic!("unsupported method {other}"),
    };
    let mut resp = result.expect("HTTP 调用应完成（已关闭状态码转错误）");
    let status = resp.status().as_u16();
    let value = resp.body_mut().read_json().unwrap_or(Value::Null);
    (status, value)
}

fn register(agent: &ureq::Agent, base: &str, name: &str) -> (String, String) {
    let (status, body) = call(
        agent, "POST", &format!("{base}/api/register"), None,
        Some(json!({"name": name, "password": "pw"})),
    );
    assert_eq!(status, 200, "注册失败：{body}");
    (
        body["user_id"].as_str().expect("user_id").to_string(),
        body["token"].as_str().expect("token").to_string(),
    )
}

fn create_group(agent: &ureq::Agent, base: &str, token: &str, name: &str, members: &[&str]) -> String {
    let (status, body) = call(
        agent, "POST", &format!("{base}/api/groups"), Some(token),
        Some(json!({"name": name, "member_ids": members})),
    );
    assert_eq!(status, 200, "建群失败：{body}");
    body["group_id"].as_str().expect("group_id").to_string()
}

async fn wait_head_seq(agent: &ureq::Agent, base: &str, conv: &str, token: &str, want: u64) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (status, body) = call(agent, "GET", &format!("{base}/api/conv/{conv}/unread"), Some(token), None);
        if status == 200 && body["head_seq"].as_u64() == Some(want) {
            return;
        }
        assert!(Instant::now() < deadline, "head_seq 未到 {want}：{body}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// 只认本批次并发发送的文本，隔离建群系统通知（`MsgBody::Notice`、seq=0）等噪声。
fn is_batch_text(text: &str) -> bool {
    text.starts_with("seqconc-")
}

async fn wait_history_seqs(agent: &ureq::Agent, base: &str, conv: &str, token: &str, want: usize) -> Vec<i64> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (status, body) = call(
            agent, "GET", &format!("{base}/api/history/{conv}?limit=200"), Some(token), None,
        );
        if status == 200 {
            if let Some(arr) = body["messages"].as_array() {
                let seqs: Vec<i64> = arr
                    .iter()
                    .filter(|m| {
                        m["text"].as_str().map_or(false, is_batch_text)
                    })
                    .filter_map(|m| m["seq"].as_i64())
                    .collect();
                if seqs.len() >= want {
                    return seqs;
                }
            }
        }
        assert!(Instant::now() < deadline, "history 未拉到 {want} 条批次消息：status={status} {body}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn drain_ws(client: &Client) {
    let deadline = Instant::now() + Duration::from_millis(400);
    while Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(100), client.next_envelope()).await {
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
}

async fn collect_ws_text_seqs(client: &Client, conv: &str, want: usize) -> Vec<i64> {
    let mut seqs = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(25);
    while seqs.len() < want && Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), client.next_envelope()).await {
            Ok(Ok(env))
                if env.conv_id == conv
                    && matches!(&env.body, MsgBody::Text(t) if is_batch_text(t)) =>
            {
                seqs.push(env.seq as i64);
            }
            Ok(Ok(_)) => {}
            Ok(Err(err)) => panic!("WS 读帧失败：{err}"),
            Err(_) => {}
        }
    }
    seqs
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_group_sends_have_contiguous_seq_and_match_ws_push() {
    let stack = start_stack(boot_opts("conc")).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();
    let (_alice, ta) = register(&agent, &base, "seq-owner");
    let (bob, tb) = register(&agent, &base, "seq-member");
    let gid = create_group(&agent, &base, &ta, "seq-group", &[&bob]);

    // 收件人先连 WS，避免漏掉并发期间的扇出帧。
    let bob_c = Client::connect(stack.quic_addr, "localhost", &tb).await.expect("bob WS 连接");
    tokio::time::sleep(Duration::from_millis(200)).await;
    drain_ws(&bob_c).await;

    // 50 路真实并发 HTTP 发送（spawn_blocking 跑阻塞 ureq，服务端并发处理）。
    let mut tasks = Vec::new();
    for i in 0..50 {
        let agent = agent.clone();
        let (base, ta, gid) = (base.clone(), ta.clone(), gid.clone());
        tasks.push(tokio::task::spawn_blocking(move || {
            let (status, body) = call(
                &agent, "POST", &format!("{base}/api/conv/{gid}/send"), Some(&ta),
                Some(json!({"text": format!("seqconc-{i}"), "idempotency_key": format!("seq-conc-{i}")})),
            );
            (i, status, body)
        }));
    }
    for joined in futures_util::future::join_all(tasks).await {
        let (i, status, body) = joined.expect("并发发送任务不应 panic");
        assert_eq!(status, 200, "并发发送 #{i} 失败：{body}");
    }

    wait_head_seq(&agent, &base, &gid, &tb, 50).await;
    let http_seqs = wait_history_seqs(&agent, &base, &gid, &tb, 50).await;

    // 收集 WS/QUIC 推送的文本帧 seq。
    let ws_seqs = collect_ws_text_seqs(&bob_c, &gid, 50).await;
    assert_eq!(ws_seqs.len(), 50, "WS 应收到 50 条群消息帧");

    // 并发批次的 50 个 seq 必须严格递增、无重复、无空洞（连续区间）。
    let mut http_sorted = http_seqs.clone();
    http_sorted.sort_unstable();
    assert_eq!(http_sorted.len(), 50, "HTTP 历史应恰好返回 50 条批次消息");
    let http_first = http_sorted[0];
    assert_eq!(
        http_sorted,
        (http_first..http_first + 50).collect::<Vec<i64>>(),
        "HTTP 历史 seq 必须连续无重无洞（起点随信箱既有消息而定）"
    );

    let mut ws_sorted = ws_seqs.clone();
    ws_sorted.sort_unstable();
    assert_eq!(ws_sorted.len(), 50, "WS 应恰好推送 50 条批次文本帧");
    let ws_first = ws_sorted[0];
    assert_eq!(
        ws_sorted,
        (ws_first..ws_first + 50).collect::<Vec<i64>>(),
        "WS 推送 seq 必须连续无重无洞"
    );

    assert_eq!(http_sorted, ws_sorted, "HTTP 拉取与 WS/QUIC 推送看到的 seq 必须一致");
}
