//! WP-10 A2: the Redis Streams backend, against a real Redis.
//!
//! These are `#[ignore]`d (so a normal `cargo test` never needs a server) and
//! additionally check `REDIS_URL` at run time rather than skipping unconditionally:
//!
//! ```text
//! REDIS_URL=redis://127.0.0.1:6399 cargo test -p wxlike-mq --features redis -- --ignored
//! ```
//!
//! The target itself only builds with `--features redis` (see Cargo.toml).

use std::time::Duration;

use wxlike_mq::streams::BacklogBudget;
use wxlike_mq::{MessageQueue, ReliableQueue};

fn redis_url() -> Option<String> {
    std::env::var("REDIS_URL")
        .ok()
        .or_else(|| std::env::var("WXLIKE_REDIS_URL").ok())
}

macro_rules! require_redis {
    () => {
        match redis_url() {
            Some(url) => url,
            None => {
                eprintln!("skip: set REDIS_URL to exercise the streams backend");
                return;
            }
        }
    };
}

fn unique_queue(tag: &str) -> String {
    format!("wxlike:test:{tag}:{}", std::process::id())
}

/// `consume_entry` long-polls by design (that is the point of a work queue), so
/// tests must put a deadline on it: a missing entry has to fail, not hang.
async fn read_within(mq: &wxlike_mq::streams::RedisStreamsMq, queue: &str) -> (String, Vec<u8>) {
    tokio::time::timeout(Duration::from_secs(10), mq.consume_entry(queue))
        .await
        .expect("entry should arrive within 10s (a skip here means the group was created after the publish)")
        .unwrap()
}

#[tokio::test]
#[ignore = "requires REDIS_URL; run with: cargo test -p wxlike-mq --features redis -- --ignored"]
async fn streams_roundtrip_and_ack() {
    let url = require_redis!();
    let mq = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("test-consumer-1"))
        .unwrap()
        .with_timeouts(2_000, 1_000);
    let queue = unique_queue("roundtrip");

    mq.publish(&queue, b"across the wire".to_vec())
        .await
        .unwrap();
    let (id, payload) = read_within(&mq, &queue).await;
    assert_eq!(payload, b"across the wire");
    assert_eq!(
        mq.pending_count(&queue).await.unwrap(),
        1,
        "pending before ack"
    );
    mq.ack(&queue, &id).await.unwrap();
    assert_eq!(mq.pending_count(&queue).await.unwrap(), 0, "acked");
}

#[tokio::test]
#[ignore = "requires REDIS_URL"]
async fn streams_consumer_group_splits_entries() {
    let url = require_redis!();
    let queue = unique_queue("split");
    let a = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("split-a"))
        .unwrap()
        .with_timeouts(2_000, 1_000);
    let b = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("split-b"))
        .unwrap()
        .with_timeouts(2_000, 1_000);

    for i in 0..4u8 {
        a.publish(&queue, vec![b's', i]).await.unwrap();
    }
    let mut ids = std::collections::HashSet::new();
    for _ in 0..2 {
        ids.insert(read_within(&a, &queue).await.0);
        ids.insert(read_within(&b, &queue).await.0);
    }
    assert_eq!(ids.len(), 4, "one group, two consumers: no double reads");
    for id in ids {
        a.ack(&queue, &id).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires REDIS_URL"]
async fn streams_reclaim_a_dead_consumers_entry() {
    let url = require_redis!();
    let queue = unique_queue("reclaim");
    // short idle window so the test does not wait the production 60s
    let dead = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("dead-consumer"))
        .unwrap()
        .with_timeouts(2_000, 300);
    let alive = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("alive-consumer"))
        .unwrap()
        .with_timeouts(2_000, 300);

    dead.publish(&queue, b"abandoned".to_vec()).await.unwrap();
    let (id, payload) = read_within(&dead, &queue).await;
    assert_eq!(payload, b"abandoned");
    // and it is never acknowledged, as if that process were killed

    tokio::time::sleep(Duration::from_millis(500)).await;
    let reclaimed = alive.claim_stale(&queue, 300).await.unwrap();
    assert_eq!(reclaimed.len(), 1, "XAUTOCLAIM hands it to the survivor");
    assert_eq!(reclaimed[0].0, id);
    assert_eq!(reclaimed[0].1, b"abandoned");
    alive.ack(&queue, &id).await.unwrap();
    assert!(alive.claim_stale(&queue, 300).await.unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires REDIS_URL"]
async fn streams_default_claim_window_meets_the_contract() {
    let url = require_redis!();
    let mq = wxlike_mq::streams::RedisStreamsMq::connect(&url, None).unwrap();
    assert!(
        mq.claim_idle_ms() >= 60_000,
        "contract asks for >= 60s, got {}",
        mq.claim_idle_ms()
    );
    assert!(!mq.consumer().is_empty(), "generated consumer name");
}

/// issue #20：保留策略必须**只裁已确认的**，不能把 pending 一起裁掉。
///
/// 崩溃的 hub 靠 pending + XAUTOCLAIM 捞回消息——裁剪裁到 pending 头上，
/// 那条消息就真的没了。
#[tokio::test]
#[ignore = "requires REDIS_URL"]
async fn streams_trim_never_touches_pending() {
    let url = require_redis!();
    let queue = unique_queue("trim");
    // 每 1 次 ack 就扫一次，测试不用等 256 次
    let mq = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("trim-consumer"))
        .unwrap()
        .with_timeouts(2_000, 1_000)
        .with_retention(10, 1);

    for i in 0..5u8 {
        mq.publish(&queue, vec![b't', i]).await.unwrap();
    }
    // 读两条但**不 ack**：它们必须留在 pending 里
    let first = read_within(&mq, &queue).await.0;
    let second = read_within(&mq, &queue).await.0;
    assert_eq!(mq.pending_count(&queue).await.unwrap(), 2);

    // 再发几条并 ack 掉，触发裁剪
    for i in 0..3u8 {
        mq.publish(&queue, vec![b'a', i]).await.unwrap();
    }
    for _ in 0..3 {
        let (id, _) = read_within(&mq, &queue).await;
        mq.ack(&queue, &id).await.unwrap();
    }

    // 关键断言：那两条 pending 一条都没少
    assert_eq!(
        mq.pending_count(&queue).await.unwrap(),
        2,
        "裁剪不能裁到 pending 头上"
    );
    // 而且它们还能被重新领走
    let reclaimed = mq.claim_stale(&queue, 0).await.unwrap();
    let ids: Vec<&str> = reclaimed.iter().map(|(id, _)| id.as_str()).collect();
    assert!(ids.contains(&first.as_str()), "first pending still there");
    assert!(ids.contains(&second.as_str()), "second pending still there");
    for (id, _) in &reclaimed {
        mq.ack(&queue, id).await.unwrap();
    }
}

/// H-29：消费者崩溃留下 pending 后，即使 retention 阈值很小、后续还有
/// backlog，也不能把那条 pending 一起裁掉。旧实现的 `XADD MAXLEN ~` 会在
/// 这里删掉最老的 pending，导致 XAUTOCLAIM 永远捞不回来。
#[tokio::test]
#[ignore = "requires REDIS_URL"]
async fn streams_retention_never_trims_pending() {
    let url = require_redis!();
    let queue = unique_queue("pending-retention");
    let mq = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("pending-retention-consumer"))
        .unwrap()
        .with_timeouts(2_000, 1_000)
        .with_retention(2, 1);

    // 先造出 backlog，再让一个消费者读走最老的一条但不 ack。
    for i in 0..6u16 {
        mq.publish(&queue, format!("before-{i}").into_bytes())
            .await
            .unwrap();
    }
    let (pending_id, _) = read_within(&mq, &queue).await;
    assert_eq!(mq.pending_count(&queue).await.unwrap(), 1);

    // 后续 backlog 把 max_len 远远甩开；裁剪只能动 pending 之前的已确认前缀。
    for i in 0..20u16 {
        mq.publish(&queue, format!("after-{i}").into_bytes())
            .await
            .unwrap();
    }
    assert_eq!(
        mq.pending_count(&queue).await.unwrap(),
        1,
        "retention 不能删掉未 ack 的 pending"
    );
    let reclaimed = mq.claim_stale(&queue, 0).await.unwrap();
    assert!(
        reclaimed.iter().any(|(id, _)| id == &pending_id),
        "pending {pending_id} 必须还能被 XAUTOCLAIM 领走"
    );
    for (id, _) in &reclaimed {
        mq.ack(&queue, id).await.unwrap();
    }
}

/// H-35：全局额度满了就拒绝**新**发布——不是裁旧条目。
///
/// 用进程内账本（`MemoryBacklog`）钉住语义，走的是真 Redis 的 `XADD`：
/// 预算 3 时前三次进得去，第四次在碰 Redis 之前就被拒；ack 掉最老的一条、
/// 触发一次精确裁剪后额度归还，发布恢复。
#[tokio::test]
#[ignore = "requires REDIS_URL"]
async fn streams_backlog_budget_rejects_then_recovers() {
    let url = require_redis!();
    let queue = unique_queue("budget");
    let budget = wxlike_mq::streams::MemoryBacklog::new(3);
    let mq = wxlike_mq::streams::RedisStreamsMq::connect(&url, Some("budget-consumer"))
        .unwrap()
        .with_timeouts(2_000, 1_000)
        // 每次 ack / publish 都扫一遍，测试不用等 256 次
        .with_retention(1, 1)
        .with_backlog(budget);

    for i in 0..3u8 {
        mq.publish(&queue, vec![b'b', i]).await.unwrap();
    }
    assert_eq!(mq.backlog_total().await, 3);
    let err = mq
        .publish(&queue, b"over budget".to_vec())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("budget"), "{err}");
    assert_eq!(
        mq.stream_len(&queue).await.unwrap(),
        3,
        "被拒的发布不能落库，也不能为了腾地方裁掉旧条目"
    );

    // 消费并 ack 最老的一条：ack 触发 sweep，额度吃紧时走精确裁剪，
    // 物理行删掉后额度归还。
    let (id, _) = read_within(&mq, &queue).await;
    mq.ack(&queue, &id).await.unwrap();
    assert_eq!(mq.backlog_total().await, 2, "ack + 精确裁剪后归还一格");
    assert_eq!(mq.stream_len(&queue).await.unwrap(), 2);

    mq.publish(&queue, b"fits again".to_vec()).await.unwrap();
    assert_eq!(mq.backlog_total().await, 3);
}

/// H-35：`RedisBacklog` 是跨进程共享的计数器，占额/归还必须对得上。
///
/// 只断言**增量**：全局 key 可能被同一次运行里的其他用例动过，绝对值不可靠。
#[tokio::test]
#[ignore = "requires REDIS_URL"]
async fn redis_backlog_counts_across_instances() {
    let url = require_redis!();
    let stream = unique_queue("ledger");
    let client = redis::Client::open(url.as_str()).unwrap();
    let a = wxlike_mq::streams::RedisBacklog::new(client.clone(), 1_000_000);
    let b = wxlike_mq::streams::RedisBacklog::new(client, 1_000_000);

    let base = a.total().await;
    a.reserve(&stream).await.unwrap();
    b.reserve(&stream).await.unwrap();
    assert_eq!(a.total().await, base + 2, "两个实例共用一个计数器");
    assert_eq!(b.total().await, base + 2);

    b.release(2).await;
    assert_eq!(a.total().await, base, "归还后回到基线");
}
