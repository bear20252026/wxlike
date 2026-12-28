//! Task 3 / 交付 C：同一会话 50 路并发提交的 seq 一致性回归（只加测试，不改实现）。
//!
//! seq 单一源已在 `crates/message` 落地（`owner_seq` 表 + 事务内 `UPDATE ... RETURNING`
//! 原子分配，空信箱走同一分配器，幂等重放返回原 seq）。本测试在真实起栈的
//! HTTP + QUIC/WS 边界证明三件事：
//! 1. 50 路并发 HTTP 发送全部成功（状态码 200 且 `accepted:true`）；
//! 2. HTTP 历史拉取的 seq 严格连续、无重复、无空洞；
//! 3. 在线收件人经 WS/QUIC 推送收到的 seq 集合与 HTTP 拉取完全一致。
//!
//! 并发构造说明（避免把测试自身的风控误判成 seq 缺陷）：默认 Send 风控为
//! 单发送者 20 条 / 10s 窗口（`crates/limits` `send_throttle_at`）。若用**单一发送者**
//! 一次性并发 50 条，超出阈值的帧会在 hub 发送闸门被静默丢弃（`SendGate::Throttle`
//! 走 `rate_limit_reject` 后 `return Ok(())`，HTTP 控制面仍回 200 `accepted:true`），
//! 表现为落库条数少于 50——这是限流/控制面语义问题，不是 seq 分配器问题。
//! 因此这里采用真实群聊形态：5 个发送成员各发 10 条（每发送者 10 < 20 阈值），
//! 全部落到同一个 group conv，由同一 `(Group, gid)` owner 串行分配 seq；另设 1 个
//! 只收不发的 watcher 作为 WS/HTTP 权威收件人，避免发送者自身回显造成计数歧义。
//! 核心不变量（同一 conv 的 seq 连续、无重、无洞、HTTP==WS）不做任何放宽。
//!
//! 【CI 死锁教训 / 2026-12】37769148 曾把单发送者节流用例改成 `current_thread` 运行时，
//! 想用「单线程下 send_gate 的 check→record 之间无 `.await` 故计数串行」锁定放行数 19，
//! 但该用例在 async 测试线程上直接发阻塞式 ureq（首个 `register`），而 `start_stack`
//! 不另建 runtime、axum/hub 任务经 `tokio::spawn` 跑在**同一 current_thread** 上：唯一
//! 工作线程被 `ureq::recv` 占死，server 任务永远得不到 poll，ureq 又无超时，于是永久
//! hang（run 49286307783 三平台 test + coverage 卡约 2h；gdb 全线程栈见 HANG-ROOTCAUSE.md）。
//! 最终修复：① 运行时统一 `multi_thread(worker_threads=4)`，不再用 `current_thread`；
//! ② 恢复 50 路真实并发（`launch_concurrent_sends`），放行确定性改由服务端原子
//! `RiskStore::check_and_record`（同一把锁内裁决+预留）保证，而非把并发降到 1；
//! ③ `test_agent()` 加 connect/global 硬超时，测试体再包 `tokio::time::timeout`
//! （节流 60s、5×10 并发 120s），卡死必须在 1~2 分钟内变成明确失败，绝不占 runner 数小时。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use wxlike_core::MsgBody;
use wxlike_server::{start_stack, StackOptions};
use wxlike_transport_client::Client;

/// 发送成员数；每个成员发 [`PER_SENDER`] 条，合计 [`TOTAL`] 路并发。
const SENDERS: usize = 5;
const PER_SENDER: usize = 10;
const TOTAL: usize = SENDERS * PER_SENDER;
/// 额外的只收不发观察者（WS 收件人 + 历史/未读权威口径）。
const WATCHERS: usize = 1;

/// 单发送者突发规模（真实客户端在 10s 窗口内的并发突发）。
const SINGLE_SENDER_BURST: usize = 50;
/// Send 风控名义阈值（`crates/limits` `send_throttle_at`，10s 窗口）。
const SEND_THROTTLE_AT: usize = 20;
/// 当前 `MemoryStore` 并发突发下**实际放行**的条数。
///
/// 名义阈值是 20，但 `MemoryStore::check_and_record`/`check` 以 `extra=1` 把本次尝试
/// 计入裁决（`decide(.., 1)`，`n = events.len()+1`，`n >= throttle_at` 即 Throttle）：
/// 已记录 19 条时第 20 次裁决即 Throttle，故突发实际放行 19 条。这里锁**真实契约**
/// 而非名义 20；原子预留保证 50 路并发下该计数确定性成立（见 `crates/risk`）。
const SINGLE_SENDER_ACCEPTED: usize = 19;
const SINGLE_SENDER_REJECTED: usize = SINGLE_SENDER_BURST - SINGLE_SENDER_ACCEPTED;

/// CI 投递延迟预算（毫秒，debug 测试构建）。
///
/// 口径：从每次 HTTP `POST /api/conv/{conv}/send` 发起（进入服务端前）到只收不发的
/// watcher 经 QUIC/WS 收到对应文本帧的端到端延迟。覆盖 50 路并发 + 文件 SQLite
/// 同步后端（真实 blocking-pool 压力）下的鉴权、成员、风控/审核、归档与 MqHub
/// 投递全链路。预算按跨平台 CI 取：本地 Linux debug 实测 p95≈0.27s；GitHub
/// windows-latest 首次实跑（run 52229894772）50 路并发 p95=5.56s，主要来自
/// Windows 文件 SQLite 串行事务/fsync 的抖动，因此给 p95=10s/p99=15s 的调度与
/// 落盘余量；同时该预算仍远低于同步 DB 饿死 worker 时的 60s 请求超时/挂死，
/// 能把 Tokio worker 被阻塞的投递尾部失控变成明确失败。结果由测试打印，超预算即失败。
const DELIVERY_P95_BUDGET_MS: u128 = 10_000;
const DELIVERY_P99_BUDGET_MS: u128 = 15_000;

// 并发语义（#735 教训）：两个用例各自起真实 HTTP+QUIC 栈并同时发 50 路阻塞
// HTTP；生产热路径上的同步 Platform/Store 查询已全部移入 blocking pool（A3），
// 因此这里**不再使用静态串行锁**，也不再把 `worker_threads` 从 4 提到 8 来
// 掩盖 Tokio worker 饥饿。rust test harness 可并行执行两个用例。

fn test_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        // 测试客户端必须自带硬超时：曾因 current_thread runtime 饥饿叠加 ureq 默认
        // 无全局超时，首个 register 永久阻塞在 recv（run 49286307783）。connect 5s、
        // 单次请求全局 60s，卡死立即变成明确失败，而不是占着 runner 数小时。
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(60)))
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
        // #682 PR2.4 B1：集成测试显式放行非持久化 content 内存装配（temp 文件库仅用于消息/平台库）。
        allow_nonpersistent_content: true,
        hub_id: format!("seq-{name}"),
        db_path: Some(path.to_string_lossy().to_string()),
        mq_mode: "memory".into(),
        http_bind: "127.0.0.1:0".parse().expect("http bind"),
        quic_bind: "127.0.0.1:0".parse().expect("quic bind"),
        admin: None,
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

fn register_members(agent: &ureq::Agent, base: &str, n: usize) -> Vec<(String, String)> {
    (0..n)
        .map(|i| register(agent, base, &format!("seq-member-{i}")))
        .collect()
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
    body["group_id"].as_str().expect("group_id").to_string()
}

async fn wait_head_seq(agent: &ureq::Agent, base: &str, conv: &str, token: &str, want: u64) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (status, body) = call(
            agent,
            "GET",
            &format!("{base}/api/conv/{conv}/unread"),
            Some(token),
            None,
        );
        // head_seq 仅作投递就绪信号（可能含建群系统消息占用的起点偏移），
        // 故用 >=；seq 连续/无重/无洞的权威断言在 history/WS 侧精确比对。
        if status == 200 && body["head_seq"].as_u64().is_some_and(|h| h >= want) {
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

async fn wait_history_seqs(
    agent: &ureq::Agent,
    base: &str,
    conv: &str,
    token: &str,
    want: usize,
) -> Vec<i64> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (status, body) = call(
            agent,
            "GET",
            &format!("{base}/api/history/{conv}?limit=200"),
            Some(token),
            None,
        );
        if status == 200 {
            if let Some(arr) = body["messages"].as_array() {
                let seqs: Vec<i64> = arr
                    .iter()
                    .filter(|m| m["text"].as_str().is_some_and(is_batch_text))
                    .filter_map(|m| m["seq"].as_i64())
                    .collect();
                if seqs.len() >= want {
                    return seqs;
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "history 未拉到 {want} 条批次消息：status={status} {body}"
        );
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

fn batch_index(text: &str) -> Option<usize> {
    text.strip_prefix("seqconc-")?.parse::<usize>().ok()
}

/// watcher 收到的一条批次文本帧：seq、发送编号与到达时刻（用于 p95/p99 预算）。
struct WsArrival {
    seq: i64,
    idx: usize,
    received_at: Instant,
}

async fn collect_ws_text_seqs(client: &Client, conv: &str, want: usize) -> Vec<WsArrival> {
    let mut arrivals = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while arrivals.len() < want && Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), client.next_envelope()).await {
            Ok(Ok(env)) if env.conv_id == conv => {
                if let MsgBody::Text(t) = &env.body {
                    if let Some(idx) = batch_index(t) {
                        arrivals.push(WsArrival {
                            seq: env.seq as i64,
                            idx,
                            received_at: Instant::now(),
                        });
                    }
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(err)) => panic!("WS 读帧失败（连接断流/流重置）：{err}"),
            Err(_) => {}
        }
    }
    arrivals
}

/// 一路并发发送的结果，用于在失败时给出状态码 / accepted 分布与原始响应体，
/// 并保留发起时刻供端到端投递延迟预算比对。
struct SendOutcome {
    idx: usize,
    sender: usize,
    status: u16,
    accepted: Option<bool>,
    body: Value,
    started_at: Instant,
}

/// `total` 路真实并发 HTTP 发送（spawn_blocking 跑阻塞 ureq，服务端并发处理）。
/// 发送者在 `sender_tokens` 间轮转；单发送者时所有路共用同一 token（用于节流用例）。
async fn launch_concurrent_sends(
    agent: &ureq::Agent,
    base: &str,
    gid: &str,
    sender_tokens: &[String],
    total: usize,
) -> Vec<SendOutcome> {
    let sender_count = sender_tokens.len();
    let mut tasks = Vec::new();
    for idx in 0..total {
        let agent = agent.clone();
        let base = base.to_string();
        let gid = gid.to_string();
        let sender = idx % sender_count;
        let token = sender_tokens[sender].clone();
        tasks.push(tokio::task::spawn_blocking(move || {
            let started_at = Instant::now();
            let (status, body) = call(
                &agent, "POST", &format!("{base}/api/conv/{gid}/send"), Some(&token),
                Some(json!({"text": format!("seqconc-{idx}"), "idempotency_key": format!("seq-conc-{idx}")})),
            );
            SendOutcome {
                idx,
                sender,
                status,
                accepted: body["accepted"].as_bool(),
                body,
                started_at,
            }
        }));
    }
    futures_util::future::join_all(tasks)
        .await
        .into_iter()
        .map(|joined| joined.expect("并发发送任务不应 panic"))
        .collect()
}

/// 断言 50 路发送全部 HTTP 200 且 `accepted:true`；否则打印状态分布与每条失败响应体。
fn assert_all_accepted(outcomes: &[SendOutcome]) {
    let mut histogram: BTreeMap<(u16, Option<bool>), u32> = BTreeMap::new();
    let mut failures = Vec::new();
    for outcome in outcomes {
        *histogram
            .entry((outcome.status, outcome.accepted))
            .or_insert(0) += 1;
        if outcome.status != 200 || outcome.accepted != Some(true) {
            failures.push(format!(
                "#{} sender={} status={} accepted={:?} body={}",
                outcome.idx, outcome.sender, outcome.status, outcome.accepted, outcome.body
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "存在非 200 或 accepted!=true 的发送；状态分布={histogram:?}\n{}",
        failures.join("\n")
    );
}

/// nearest-rank 百分位（输入必须非空）。
fn percentile_ms(sorted: &[u128], percentile: usize) -> u128 {
    assert!(!sorted.is_empty(), "latency samples must not be empty");
    let rank = (percentile * sorted.len()).div_ceil(100).max(1);
    sorted[rank.min(sorted.len()) - 1]
}

/// 断言端到端投递 p95/p99 在 CI 预算内，并打印可复现的 n/p95/p99/max 结果。
fn assert_delivery_budget(
    label: &str,
    outcomes: &[SendOutcome],
    arrivals: &[WsArrival],
    expected: usize,
) {
    let started: BTreeMap<usize, Instant> = outcomes
        .iter()
        .map(|outcome| (outcome.idx, outcome.started_at))
        .collect();
    let mut samples: Vec<u128> = arrivals
        .iter()
        .filter_map(|arrival| {
            started.get(&arrival.idx).map(|start| {
                arrival
                    .received_at
                    .saturating_duration_since(*start)
                    .as_millis()
            })
        })
        .collect();
    assert_eq!(
        samples.len(),
        expected,
        "{label} 应恰有 {expected} 条带发送起点的投递延迟样本"
    );
    samples.sort_unstable();
    let p95 = percentile_ms(&samples, 95);
    let p99 = percentile_ms(&samples, 99);
    let max = *samples.last().expect("samples non-empty");
    eprintln!(
        "[delivery-budget] {label}: n={} p95={p95}ms p99={p99}ms max={max}ms \
         budget p95<={DELIVERY_P95_BUDGET_MS}ms p99<={DELIVERY_P99_BUDGET_MS}ms",
        samples.len()
    );
    assert!(
        p95 <= DELIVERY_P95_BUDGET_MS,
        "{label} 投递 p95={p95}ms 超过 CI 预算 {DELIVERY_P95_BUDGET_MS}ms（样本 max={max}ms）"
    );
    assert!(
        p99 <= DELIVERY_P99_BUDGET_MS,
        "{label} 投递 p99={p99}ms 超过 CI 预算 {DELIVERY_P99_BUDGET_MS}ms（样本 max={max}ms）"
    );
}

/// 断言 seq 集合恰好是长度 `want` 的连续区间（无重复、无空洞），返回排序后的序列。
fn assert_contiguous(mut seqs: Vec<i64>, want: usize, label: &str) -> Vec<i64> {
    seqs.sort_unstable();
    assert_eq!(seqs.len(), want, "{label} 应恰好返回 {want} 条批次消息");
    let first = seqs[0];
    let expected: Vec<i64> = (first..first + want as i64).collect();
    assert_eq!(
        seqs, expected,
        "{label} seq 必须连续无重无洞（起点={first}）"
    );
    seqs
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_group_sends_have_contiguous_seq_and_match_ws_push() {
    // 5×10 并发层：120s 总超时兜底，任何卡死都变成明确失败而非占 runner 2h。
    tokio::time::timeout(
        Duration::from_secs(120),
        concurrent_group_sends_have_contiguous_seq_and_match_ws_push_inner(),
    )
    .await
    .expect("5×10 并发 seq 测试超时（疑似死锁）");
}

async fn concurrent_group_sends_have_contiguous_seq_and_match_ws_push_inner() {
    let stack = start_stack(boot_opts("conc")).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();

    let (_owner, owner_token) = register(&agent, &base, "seq-owner");
    let members = register_members(&agent, &base, SENDERS + WATCHERS);
    let member_ids: Vec<&str> = members.iter().map(|(id, _)| id.as_str()).collect();
    let gid = create_group(&agent, &base, &owner_token, "seq-group", &member_ids);

    // 前 SENDERS 个成员作为并发发送者；最后一个成员只收不发，作为权威 WS/HTTP 观察者。
    let sender_tokens: Vec<String> = members[..SENDERS]
        .iter()
        .map(|(_, token)| token.clone())
        .collect();
    let watcher_token = members[SENDERS].1.clone();
    let watcher = Client::connect(stack.quic_addr, "localhost", &watcher_token)
        .await
        .expect("watcher WS 连接");
    tokio::time::sleep(Duration::from_millis(200)).await;
    drain_ws(&watcher).await;

    // 发送期间必须持续 poll watcher：QUIC/WS 客户端不读会导致服务端写窗口打满，
    // 2s 投递超时会把正常推送误判成故障（Windows runner 上稳定复现）。
    let ws_collector = tokio::spawn({
        let conv = gid.clone();
        async move { collect_ws_text_seqs(&watcher, &conv, TOTAL).await }
    });
    let outcomes = launch_concurrent_sends(&agent, &base, &gid, &sender_tokens, TOTAL).await;
    assert_all_accepted(&outcomes);

    wait_head_seq(&agent, &base, &gid, &watcher_token, TOTAL as u64).await;
    let http_seqs = wait_history_seqs(&agent, &base, &gid, &watcher_token, TOTAL).await;

    // 收集 WS/QUIC 推送的文本帧 seq（watcher 不发送，不存在自身回显）。
    let ws_arrivals = ws_collector.await.expect("WS collector task");
    assert_eq!(ws_arrivals.len(), TOTAL, "WS 应收到 {TOTAL} 条群消息帧");
    assert_delivery_budget("50 路并发 seq", &outcomes, &ws_arrivals, TOTAL);

    let ws_seqs: Vec<i64> = ws_arrivals.iter().map(|arrival| arrival.seq).collect();
    let http_sorted = assert_contiguous(http_seqs, TOTAL, "HTTP 历史");
    let ws_sorted = assert_contiguous(ws_seqs, TOTAL, "WS 推送");
    assert_eq!(
        http_sorted, ws_sorted,
        "HTTP 拉取与 WS/QUIC 推送看到的 seq 必须一致"
    );
}

/// 单发送者 50 路并发突发：风控必须**诚实拒绝**超限帧（429 + 稳定错误码 +
/// `retry_after_ms`），而不是回 `200 accepted:true` 却在 hub 闸门静默丢消息。
///
/// 这是本轮「假成功」修复的回归测试：旧实现里超阈值帧在闸门被折叠成 `Ok(None)`，
/// HTTP 控制面仍回 200，CI 上 50 路只落 19 条（`head_seq=19`、`unread=19`）。现在：
/// - 恰好 [`SINGLE_SENDER_ACCEPTED`] 路 `200 accepted:true`（并发突发下原子预留的真实放行数）；
/// - 其余 [`SINGLE_SENDER_REJECTED`] 路全部 `429 accepted:false`，带
///   顶层 `code="send_rate_limited"` 与正的 `retry_after_ms`；
/// - HTTP 历史里批次消息恰好等于被接受的那 [`SINGLE_SENDER_ACCEPTED`] 条，
///   连续、无重、无洞；被拒帧绝不落库；
/// - watcher 的 WS/QUIC 推送集合与 HTTP 历史完全一致。
///
/// 运行时统一 `multi_thread(worker_threads=4)`（曾用 `current_thread` + 在 async
/// 线程上直接阻塞 ureq 打同一 runtime 的 server，导致 CI 三平台 + coverage 死锁 2h，
/// 见文件顶部教训与 HANG-ROOTCAUSE.md）。恢复 50 路真实并发；放行数确定性由服务端
/// 原子 `RiskStore::check_and_record`（裁决+预留同一临界区）保证为 19，而非串行降级。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_sender_burst_is_throttled_with_honest_429_and_history_matches() {
    // 60s 总超时兜底：任何死锁/长等待都在 1~2 分钟内变成明确失败。
    tokio::time::timeout(
        Duration::from_secs(60),
        single_sender_burst_is_throttled_with_honest_429_and_history_matches_inner(),
    )
    .await
    .expect("单发送者节流测试超时（疑似死锁）");
}

async fn single_sender_burst_is_throttled_with_honest_429_and_history_matches_inner() {
    let stack = start_stack(boot_opts("throttle")).await.expect("stack");
    let base = format!("http://{}", stack.http_addr);
    let agent = test_agent();

    let (_owner, owner_token) = register(&agent, &base, "throttle-owner");
    let members = register_members(&agent, &base, 1 + WATCHERS);
    let member_ids: Vec<&str> = members.iter().map(|(id, _)| id.as_str()).collect();
    let gid = create_group(&agent, &base, &owner_token, "throttle-group", &member_ids);

    let sender_token = members[0].1.clone();
    let watcher_token = members[1].1.clone();
    let watcher = Client::connect(stack.quic_addr, "localhost", &watcher_token)
        .await
        .expect("watcher WS 连接");
    tokio::time::sleep(Duration::from_millis(200)).await;
    drain_ws(&watcher).await;

    // 恢复 50 路真实并发：服务端 send_gate 用原子 check_and_record 预留计数，
    // 并发突发下放行数确定性为 19、其余 31 路 429（不再用串行降级规避竞态）。
    let ws_collector = tokio::spawn({
        let conv = gid.clone();
        async move { collect_ws_text_seqs(&watcher, &conv, SINGLE_SENDER_ACCEPTED).await }
    });
    let outcomes =
        launch_concurrent_sends(&agent, &base, &gid, &[sender_token], SINGLE_SENDER_BURST).await;

    // 严格分类：每一路都必须是「接受」或「明确拒绝」之一，杜绝 200+accepted:false
    // 或 5xx 等含糊/静默结果。
    let mut accepted = 0usize;
    let mut rejected = 0usize;
    let mut histogram: BTreeMap<(u16, Option<bool>, Option<String>), u32> = BTreeMap::new();
    for outcome in &outcomes {
        let code = outcome.body["code"].as_str().map(str::to_string);
        *histogram
            .entry((outcome.status, outcome.accepted, code.clone()))
            .or_insert(0) += 1;
        if outcome.status == 200 && outcome.accepted == Some(true) {
            accepted += 1;
        } else if outcome.status == 429
            && outcome.accepted == Some(false)
            && code.as_deref() == Some("send_rate_limited")
        {
            let retry = outcome.body["retry_after_ms"]
                .as_u64()
                .expect("429 必须带 retry_after_ms");
            assert!(retry > 0, "retry_after_ms 必须为正：{}", outcome.body);
            rejected += 1;
        } else {
            panic!(
                "发送结果既非 200/accepted:true 也非 429/send_rate_limited：#{} status={} accepted={:?} body={}",
                outcome.idx, outcome.status, outcome.accepted, outcome.body
            );
        }
    }
    assert_eq!(
        accepted + rejected,
        SINGLE_SENDER_BURST,
        "50 路必须全部被明确归类；分布={histogram:?}"
    );
    assert_eq!(
        accepted,
        SINGLE_SENDER_ACCEPTED,
        "50 路并发突发应恰好放行 {SINGLE_SENDER_ACCEPTED} 条（原子 check_and_record + check extra=1 契约）；分布={histogram:?}"
    );
    assert_eq!(
        rejected, SINGLE_SENDER_REJECTED,
        "其余必须被明确 429 拒绝；分布={histogram:?}"
    );
    // 容量上限不放宽：放行数不得超过名义 Send 阈值 20。
    assert!(accepted <= SEND_THROTTLE_AT, "放行数超过名义 Send 阈值 20");

    // 以 /api/history 的 seq 集合为权威口径（不依赖 head_seq 的 owner 视角）。
    let http_seqs =
        wait_history_seqs(&agent, &base, &gid, &watcher_token, SINGLE_SENDER_ACCEPTED).await;
    let ws_arrivals = ws_collector.await.expect("WS collector task");
    assert_eq!(
        ws_arrivals.len(),
        SINGLE_SENDER_ACCEPTED,
        "WS 应恰好收到放行的 {SINGLE_SENDER_ACCEPTED} 条群消息帧"
    );
    assert_delivery_budget(
        "单发送者 50 路节流",
        &outcomes,
        &ws_arrivals,
        SINGLE_SENDER_ACCEPTED,
    );

    // 被拒的 31 条绝不能落库：HTTP 历史批次条数恰为接受数，且连续无重无洞。
    let ws_seqs: Vec<i64> = ws_arrivals.iter().map(|arrival| arrival.seq).collect();
    let http_sorted = assert_contiguous(http_seqs, SINGLE_SENDER_ACCEPTED, "HTTP 历史");
    let ws_sorted = assert_contiguous(ws_seqs, SINGLE_SENDER_ACCEPTED, "WS 推送");
    assert_eq!(http_sorted.len(), accepted, "历史条数必须等于被接受条数");
    assert_eq!(
        http_sorted, ws_sorted,
        "HTTP 历史与 WS/QUIC 推送的 seq 集合必须一致"
    );
}
