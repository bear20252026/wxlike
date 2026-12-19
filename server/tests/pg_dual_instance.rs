//! #571 方向 2：双实例共享 PostgreSQL 的无状态分裂测试（env-gated）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用
//! M019/M020 消息表迁移）；缺失时 early-return，**不使用 `#[ignore]`**。测试函数
//! 统一 `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 server 段
//! 自动发现（`server/tests/pg_dual_instance.rs` 内含 `postgres_` 测试函数）并真实执行。
//!
//! 本测试在**存储 / 端口层**验证多实例无状态（不启动 `start_stack`、不经过
//! `ensure_stack_message_backend` 启动守卫；#652 后守卫默认对部分 PG 栈 fail-closed，
//! 仅显式 `WXLIKE_PG_PARTIAL_OPT_IN=1` 允许受控部分启动。本测试只在存储 / 端口层
//! 验证多实例共享 PG 的无状态语义，不依赖启动守卫）：
//! 1. 两个独立 `PgMessageStore`（各自连接池）/ `Arc<dyn MessageStorePort>` 指向同一 PG；
//! 2. 实例 A 追加，实例 B 立即读到（无进程内信箱状态）；
//! 3. A 的已读 ack 对 B 的未读计数可见（read_cursor 共享，无进程内游标副本）；
//! 4. 两实例并发对同一 owner 追加（各 25 路，共 50），PG 原子序列号保证无重复 seq、
//!    无丢失、无死锁。
//!
//! 数据隔离：唯一 `tag` 前缀的 owner_id / msg_id，pg-integration 容器按 job 销毁；
//! 不引入 sqlx 直连清理（wxlike-server 不直接依赖 sqlx）。

use std::sync::Arc;

use tokio::task::JoinSet;
use wxlike_message::{MessageStorePort, OwnerType, PgMessageStore};

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn unique_tag(label: &str) -> String {
    format!(
        "pgdual-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_dual_instance_shared_pg_no_split() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 双实例测试");
        return;
    };

    let tag = unique_tag("shared");
    let owner_id = format!("{tag}-owner");
    let owner = (OwnerType::Direct, owner_id.as_str());

    // 两个独立连接池 = 两个无状态实例；各自再包成 Arc<dyn MessageStorePort>。
    let store_a = PgMessageStore::open(&url).await.expect("open instance A");
    let store_b = PgMessageStore::open(&url).await.expect("open instance B");
    let port_a: Arc<dyn MessageStorePort> = Arc::new(store_a.clone());
    let port_b: Arc<dyn MessageStorePort> = Arc::new(store_b.clone());

    // 1) A 写 3 条，B 立即读到（跨实例共享 PG，无进程内状态）。
    for i in 0..3u32 {
        store_a
            .append(owner, "alice", "text", &format!("{tag}-seed-{i}"), "{}")
            .await
            .expect("append seed")
            .expect("new seq seed");
    }
    let head_b = port_b.head_seq(owner).await.expect("B head_seq");
    assert_eq!(head_b, 3, "实例 B 应看到 A 写入的 3 条");
    let (mails_b, next_b) = port_b.fetch(owner, 0, 10).await.expect("B fetch");
    assert_eq!(mails_b.len(), 3);
    assert_eq!(next_b, None);

    // 2) A ack 到 seq=3，B 的未读归零（read_cursor 共享，无进程内游标副本）。
    let advanced = port_a.ack(owner, "bob", 3).await.expect("A ack");
    assert!(advanced, "首次 ack 应前进游标");
    let unread_b = port_b.unread(owner, "bob").await.expect("B unread");
    assert_eq!(unread_b, 0, "A 的已读游标必须对 B 可见");

    // 3) 并发：A/B 各 25 路追加到同一 owner，共 50，原子 seq 不重号 / 不丢失。
    let mut tasks = JoinSet::new();
    for i in 0..25u32 {
        let store = store_a.clone();
        let oid = owner_id.clone();
        let t = tag.clone();
        tasks.spawn(async move {
            store
                .append(
                    (OwnerType::Direct, oid.as_str()),
                    "alice",
                    "text",
                    &format!("{t}-ca-{i}"),
                    "{}",
                )
                .await
        });
    }
    for i in 0..25u32 {
        let store = store_b.clone();
        let oid = owner_id.clone();
        let t = tag.clone();
        tasks.spawn(async move {
            store
                .append(
                    (OwnerType::Direct, oid.as_str()),
                    "alice",
                    "text",
                    &format!("{t}-cb-{i}"),
                    "{}",
                )
                .await
        });
    }

    let mut appended = 0u32;
    while let Some(joined) = tasks.join_next().await {
        let seq = joined
            .expect("spawned task joins")
            .expect("append result")
            .expect("new seq assigned");
        assert!(seq >= 1, "分配的 seq 必须为正");
        appended += 1;
    }
    assert_eq!(appended, 50, "50 路并发追加全部成功");

    let head_final = port_a.head_seq(owner).await.expect("final head_seq");
    assert_eq!(head_final, 53, "3 条种子 + 50 条并发 = 53");

    let (all, _) = port_a.fetch(owner, 0, 200).await.expect("fetch all");
    assert_eq!(all.len(), 53, "53 条消息全部可读，无丢失");
    let mut seqs: Vec<u64> = all.iter().map(|m| m.seq).collect();
    seqs.sort_unstable();
    seqs.dedup();
    assert_eq!(seqs.len(), 53, "并发追加无重复 seq");
}
