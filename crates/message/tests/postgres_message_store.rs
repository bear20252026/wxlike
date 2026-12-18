//! 原生 PostgreSQL 消息仓储真实集成测试（issue #571 方向 2）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入并已应用
//! M019/M020 迁移）；缺失时 early-return，不计 ignored、不报错。所有测试函数
//! 统一 `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 message 段选中。
//!
//! 覆盖：50 路并发 seq 连续无洞无重、时间线增量/历史游标往返、未读/已读水位
//! 单调与饱和、并发 ack 最终游标、归档版本幂等与并发同值、投影缺失拒绝归档。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_message::{MessageStorePort, OwnerType, PgMessageError, PgMessageStore};

/// 并发分配路数：共享一个 PgPool，50 个 tokio 任务并发 append。
const CONCURRENCY: usize = 50;

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn unique_tag() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pgmsg-{}-{nanos}", std::process::id())
}

/// 每个测试用独立 tag 前缀，结束后只清理本测试写入的行，不碰其他测试/作业数据。
async fn cleanup(store: &PgMessageStore, tag: &str) {
    let pool = store.pool();
    let like = format!("{tag}-%");
    for sql in [
        "DELETE FROM mailbox WHERE owner_id LIKE $1",
        "DELETE FROM owner_seq WHERE owner_id LIKE $1",
        "DELETE FROM read_cursor WHERE owner_id LIKE $1",
        "DELETE FROM conversation_pref WHERE conv_id LIKE $1",
        "DELETE FROM conversation_projection WHERE conv_id LIKE $1",
    ] {
        let _ = sqlx::query(sql).bind(like.as_str()).execute(pool).await;
    }
}

async fn connect() -> Option<(PgMessageStore, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let store = PgMessageStore::open(&url)
        .await
        .expect("connect to real PostgreSQL");
    Some((store, tag))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_owner_seq_50_way_no_gaps_or_dupes() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 并发测试");
        return;
    };
    let owner_id = format!("{tag}-seq");

    let mut tasks = Vec::with_capacity(CONCURRENCY);
    for i in 0..CONCURRENCY {
        let store = store.clone();
        let oid = owner_id.clone();
        let msg_id = format!("{tag}-m{i}");
        tasks.push(tokio::spawn(async move {
            store
                .append((OwnerType::Direct, &oid), "alice", "text", &msg_id, "{}")
                .await
        }));
    }

    let mut seqs = Vec::with_capacity(CONCURRENCY);
    for task in tasks {
        let outcome = task.await.expect("spawned append task");
        let seq = outcome
            .expect("append should succeed")
            .expect("new message seq");
        seqs.push(seq);
    }
    seqs.sort_unstable();
    let expected: Vec<u64> = (1..=CONCURRENCY as u64).collect();
    assert_eq!(seqs, expected, "50 路并发分配必须连续、无重复、无缺号");

    let db_seqs: Vec<i64> = sqlx::query_scalar(
        "SELECT seq FROM mailbox WHERE owner_type = 'direct' AND owner_id = $1 ORDER BY seq",
    )
    .bind(owner_id.as_str())
    .fetch_all(store.pool())
    .await
    .expect("query mailbox seqs");
    let db_expected: Vec<i64> = (1..=CONCURRENCY as i64).collect();
    assert_eq!(db_seqs, db_expected, "PG 内 mailbox seq 同样连续无洞");

    let head: i64 = sqlx::query_scalar(
        "SELECT seq FROM owner_seq WHERE owner_type = 'direct' AND owner_id = $1",
    )
    .bind(owner_id.as_str())
    .fetch_one(store.pool())
    .await
    .expect("owner_seq row");
    assert_eq!(head, CONCURRENCY as i64, "owner_seq 计数器等于提交条数");

    cleanup(&store, &tag).await;
}

#[tokio::test]
async fn postgres_fetch_ascending_and_fetch_before_cursor() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 读取测试");
        return;
    };
    let oid = format!("{tag}-fetch");
    let owner = (OwnerType::Direct, oid.as_str());

    for i in 1..=3u64 {
        let seq = store
            .append(owner, "alice", "text", &format!("{tag}-f{i}"), "{}")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(seq, i);
    }

    let (mails, next) = store.fetch(owner, 0, 10).await.unwrap();
    assert_eq!(mails.len(), 3);
    assert_eq!(
        mails.iter().map(|m| m.seq).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(next, None, "未满页不返回下一页游标");

    let (page, next) = store.fetch(owner, 1, 2).await.unwrap();
    assert_eq!(page.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![2, 3]);
    assert_eq!(next, Some(3), "满页返回末条 seq 作增量游标");

    let (hist, next_before) = store.fetch_before(owner, 3, 2).await.unwrap();
    assert_eq!(hist.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(next_before, Some(1), "历史翻页返回本页最老 seq");

    let (older, next_older) = store.fetch_before(owner, 1, 2).await.unwrap();
    assert!(older.is_empty());
    assert_eq!(next_older, None);

    assert_eq!(store.head_seq(owner).await.unwrap(), 3);
    assert_eq!(
        store.seq_of(owner, &format!("{tag}-f2")).await.unwrap(),
        Some(2)
    );

    cleanup(&store, &tag).await;
}

#[tokio::test]
async fn postgres_unread_ack_monotonic_and_saturating() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 水位测试");
        return;
    };
    let oid = format!("{tag}-wm");
    let user = format!("{tag}-u");
    let owner = (OwnerType::Direct, oid.as_str());

    for i in 1..=3u64 {
        store
            .append(owner, "a", "text", &format!("{tag}-w{i}"), "{}")
            .await
            .unwrap();
    }

    assert_eq!(store.unread(owner, &user).await.unwrap(), 3);
    assert!(store.ack(owner, &user, 2).await.unwrap());
    assert_eq!(store.unread(owner, &user).await.unwrap(), 1);
    assert!(
        !store.ack(owner, &user, 2).await.unwrap(),
        "重复 ack 同一游标不前进"
    );
    assert!(
        store.ack(owner, &user, 5).await.unwrap(),
        "允许越过当前 head 的高游标（与 SQLite 一致）"
    );
    assert_eq!(
        store.unread(owner, &user).await.unwrap(),
        0,
        "游标超过 head 时未读饱和为 0，不为负"
    );
    assert!(
        !store.ack(owner, &user, 1).await.unwrap(),
        "低游标被单调拒绝"
    );

    cleanup(&store, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_ack_concurrent_final_cursor_is_max() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 并发 ack 测试");
        return;
    };
    let oid = format!("{tag}-ack");
    let user = format!("{tag}-au");
    let owner = (OwnerType::Direct, oid.as_str());

    for i in 1..=20u64 {
        store
            .append(owner, "a", "text", &format!("{tag}-a{i}"), "{}")
            .await
            .unwrap();
    }

    let mut tasks = Vec::with_capacity(20);
    for i in 1..=20u64 {
        let store = store.clone();
        let oid = oid.clone();
        let user = user.clone();
        tasks.push(tokio::spawn(async move {
            store.ack((OwnerType::Direct, &oid), &user, i).await
        }));
    }
    for task in tasks {
        task.await.expect("spawned ack task").expect("ack ok");
    }

    let cursor: i64 = sqlx::query_scalar(
        "SELECT last_ack_seq FROM read_cursor WHERE owner_type = 'direct' AND owner_id = $1 AND user_id = $2",
    )
    .bind(oid.as_str())
    .bind(user.as_str())
    .fetch_one(store.pool())
    .await
    .expect("read_cursor row");
    assert_eq!(cursor, 20, "并发 ack 后最终游标必须是最大值 20");

    cleanup(&store, &tag).await;
}

#[tokio::test]
async fn postgres_archive_roundtrip_version_idempotent_and_concurrent() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 归档测试");
        return;
    };
    let user = format!("{tag}-arc");
    let conv = format!("{tag}-c");
    let owner = (OwnerType::Direct, conv.as_str());

    // 先 append 建立 conversation_projection（SQLite 归档要求投影已存在）。
    store
        .append(owner, "a", "text", &format!("{tag}-c1"), "{}")
        .await
        .unwrap();

    let first = store.set_archived(&user, &conv, true).await.unwrap();
    assert!(first.archived);
    assert_eq!(first.version, 1, "首次置 true：默认行 version=0 后 +1");

    let repeat = store.set_archived(&user, &conv, true).await.unwrap();
    assert_eq!(repeat.version, 1, "重复同值不 bump version");

    let unarchived = store.set_archived(&user, &conv, false).await.unwrap();
    assert!(!unarchived.archived);
    assert_eq!(unarchived.version, 2, "值变化时 version +1");

    let read_back = store.conversation_prefs(&user, &conv).await.unwrap();
    assert!(!read_back.archived);
    assert_eq!(read_back.version, 2);

    let missing = store
        .set_archived(&user, &format!("{tag}-missing"), true)
        .await;
    assert!(
        matches!(missing, Err(PgMessageError::BadOwner(_))),
        "投影缺失必须拒绝归档（对齐 SQLite ensure_conversation_exists_tx）"
    );

    // 并发同值归档：新会话 10 路同时置 true，最终 version 只能是 1。
    let conv2 = format!("{tag}-c2");
    let owner2 = (OwnerType::Direct, conv2.as_str());
    store
        .append(owner2, "a", "text", &format!("{tag}-c2m"), "{}")
        .await
        .unwrap();
    let user2 = format!("{tag}-arc2");

    let mut tasks = Vec::with_capacity(10);
    for _ in 0..10 {
        let store = store.clone();
        let user2 = user2.clone();
        let conv2 = conv2.clone();
        tasks.push(tokio::spawn(async move {
            store.set_archived(&user2, &conv2, true).await
        }));
    }
    for task in tasks {
        let prefs = task
            .await
            .expect("spawned archive task")
            .expect("archive ok");
        assert!(prefs.archived);
    }
    let final_prefs = store.conversation_prefs(&user2, &conv2).await.unwrap();
    assert!(final_prefs.archived);
    assert_eq!(final_prefs.version, 1, "并发同值归档只允许 bump 一次");

    cleanup(&store, &tag).await;
}

/// 经 `Arc<dyn MessageStorePort>` 走 trait 分派到原生 PG 实现，验证端口的
/// fetch/fetch_before/head_seq/seq_of/ack/unread 与 PG 仓储语义一致（对象安全）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_message_store_port_dispatch_read_cursor() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 端口分派测试");
        return;
    };
    let owner_id = format!("{tag}-port");
    let owner = (OwnerType::Direct, owner_id.as_str());

    for i in 1..=3u64 {
        let seq = store
            .append(owner, "alice", "text", &format!("{tag}-p{i}"), "{}")
            .await
            .expect("append")
            .expect("new seq");
        assert_eq!(seq, i);
    }

    // 对象安全：`Arc<dyn MessageStorePort>` 可由 PgMessageStore 构造。
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    assert_eq!(port.head_seq(owner).await.expect("head_seq"), 3);
    assert_eq!(
        port.seq_of(owner, &format!("{tag}-p2"))
            .await
            .expect("seq_of")
            .expect("p2 exists"),
        2
    );
    assert_eq!(
        port.seq_of(owner, &format!("{tag}-missing"))
            .await
            .expect("seq_of none"),
        None
    );

    let (asc, next) = port.fetch(owner, 0, 10).await.expect("fetch");
    assert_eq!(asc.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(next, None);

    // before_seq=3 取 seq<3 的降序前 2 条反转为 [1,2]，满页游标=最老 seq=1。
    let (page, cursor) = port.fetch_before(owner, 3, 2).await.expect("fetch_before");
    assert_eq!(page.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(cursor, Some(1));

    assert_eq!(port.unread(owner, "bob").await.expect("unread"), 3);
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
    assert!(port.ack(owner, "bob", 3).await.expect("ack advance"));
    assert_eq!(port.unread(owner, "bob").await.expect("unread zero"), 0);

    cleanup(&store, &tag).await;
}
