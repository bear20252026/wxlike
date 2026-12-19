//! `MessageStorePort` 在 SQLite 后端上的对象安全与读 / 游标往返测试（issue #571 方向 2）。
//!
//! 不依赖 PostgreSQL：默认 `cargo test -p wxlike-message` 即执行。PG 后端的同端口
//! 分派测试在 `tests/postgres_message_store.rs` 的 `postgres_*` 用例里（env-gated，
//! 由 `ci/jobs/build/pg_platform_tests.sh` 的 message 段选中）。

use std::sync::Arc;

use wxlike_message::{MessageStore, MessageStorePort, OwnerType};

/// 经 `Arc<dyn MessageStorePort>` 走 trait 分派，验证 SQLite 适配器的
/// `fetch` / `fetch_before` / `head_seq` / `seq_of` / `ack` / `unread`
/// 与具体 `MessageStore` 语义一致（序号连续、历史翻页游标、已读单调、未读饱和）。
#[tokio::test]
async fn sqlite_port_dispatch_read_cursor_roundtrip() {
    let store = MessageStore::open(None).expect("open in-memory sqlite");
    let owner = (OwnerType::Direct, "port-sqlite-owner");

    // 用具体同步仓储播种（写入路径不在本端口第一小步范围内）。
    for i in 1..=3u64 {
        let seq = store
            .append(owner, "alice", "text", &format!("port-sqlite-m{i}"), "{}")
            .expect("append")
            .expect("new seq");
        assert_eq!(seq, i);
    }

    // 对象安全：`Arc<dyn MessageStorePort>` 可由 SQLite 具体类型构造。
    let port: Arc<dyn MessageStorePort> = Arc::new(store);

    assert_eq!(port.head_seq(owner).await.expect("head_seq"), 3);

    let seq = port
        .seq_of(owner, "port-sqlite-m2")
        .await
        .expect("seq_of")
        .expect("m2 exists");
    assert_eq!(seq, 2);
    assert_eq!(
        port.seq_of(owner, "missing").await.expect("seq_of none"),
        None
    );

    let (asc, next) = port.fetch(owner, 0, 10).await.expect("fetch");
    assert_eq!(asc.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(next, None);

    // before_seq=3 取 seq<3 的降序前 2 条（seq 2,1），反转为升序 [1,2]；
    // 满页时游标为本页最老 seq=1。
    let (page, cursor) = port.fetch_before(owner, 3, 2).await.expect("fetch_before");
    assert_eq!(page.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(cursor, Some(1));

    // 未读初始 = head 3 - 0 = 3。
    assert_eq!(port.unread(owner, "bob").await.expect("unread"), 3);

    // ack 单调前进：首次 2 -> true，未读 3-2=1；陈旧 1 -> false，游标不回退。
    assert!(port.ack(owner, "bob", 2).await.expect("ack first"));
    assert_eq!(
        port.unread(owner, "bob").await.expect("unread after ack"),
        1
    );
    assert!(!port.ack(owner, "bob", 1).await.expect("ack stale"));
    assert_eq!(
        port.unread(owner, "bob").await.expect("unread unchanged"),
        1
    );

    // 前进到 3 -> 未读 0。
    assert!(port.ack(owner, "bob", 3).await.expect("ack advance"));
    assert_eq!(port.unread(owner, "bob").await.expect("unread zero"), 0);
}

/// #636 P2：SQLite 端口适配器把同步 rusqlite 调用卸到 `spawn_blocking` 后，
/// 返回的 future 必须仍是 `Send`（可 `tokio::spawn` 跨线程移动），且在
/// multi-thread runtime 下经阻塞池完成读路径。适配器先克隆 owned
/// `MessageStore`（`Arc<Mutex<Connection>>`）与键，future 不借用 `self`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sqlite_port_future_is_send_and_runs_on_blocking_pool() {
    let store = MessageStore::open(None).expect("open in-memory sqlite");
    let owner = (OwnerType::Direct, "port-send-owner");
    for i in 1..=2u64 {
        store
            .append(owner, "alice", "text", &format!("port-send-m{i}"), "{}")
            .expect("append")
            .expect("new seq");
    }
    let port: Arc<dyn MessageStorePort> = Arc::new(store);

    // `tokio::spawn` 要求 future: Send；若适配器 future 捕获了非 Send 的借用，
    // 这里会在编译期失败。
    let port_for_spawn = port.clone();
    let owner_for_spawn = owner;
    let handle = tokio::spawn(async move { port_for_spawn.head_seq(owner_for_spawn).await });
    assert_eq!(handle.await.expect("spawned task").expect("head_seq"), 2);

    // 阻塞池路径在 multi-thread runtime 下完成增量分页。
    let (page, next) = port.fetch(owner, 0, 10).await.expect("fetch");
    assert_eq!(page.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(next, None);

    // 游标 / 已读 / 未读同样走阻塞池，结果与同步仓储一致。
    assert_eq!(
        port.seq_of(owner, "port-send-m2").await.expect("seq_of"),
        Some(2)
    );
    assert!(port.ack(owner, "bob", 2).await.expect("ack"));
    assert_eq!(port.unread(owner, "bob").await.expect("unread"), 0);
}
