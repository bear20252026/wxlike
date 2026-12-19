//! 原生 PostgreSQL 消息仓储真实集成测试（issue #571 方向 2）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入并已应用
//! M019/M020 迁移）；缺失时 early-return，不计 ignored、不报错。所有测试函数
//! 统一 `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 message 段选中。
//!
//! 覆盖：50 路并发 seq 连续无洞无重、时间线增量/历史游标往返、未读/已读水位
//! 单调与饱和、并发 ack 最终游标、归档版本幂等与并发同值、投影缺失拒绝归档。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_message::{
    MailError, MessageStorePort, MessageStorePortError, OwnerType, PgMessageError, PgMessageStore,
};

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
        "DELETE FROM member_snapshot WHERE owner_id LIKE $1",
        "DELETE FROM mailbox_change WHERE owner_id LIKE $1",
        "DELETE FROM device_cursor WHERE conv_id LIKE $1",
        "DELETE FROM delivery_task WHERE msg_id LIKE $1",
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

/// 双实例无状态（#571 方向 2 终态缺口）：两个独立 `PgMessageStore`（各自连接池、
/// 无共享内存状态）连同一个 PG 库，验证：
/// 1. 实例 A 写入后实例 B 立即可读（head/fetch/seq_of），反向亦然；
/// 2. 跨实例重复 `msg_id` 幂等去重（`append` 返回 `None`、不推进 seq、不产生重复行）；
/// 3. 跨实例并发同一 `msg_id` 恰好一个新 seq（唯一约束冲突回滚 seq 递增，不烧号）；
/// 4. 不同 owner（会话/信箱）在共享库中相互隔离。
///
/// 这是消息后端层的双实例无状态测试。完整 `start_stack` 双实例 PG 启动仍被
/// `ensure_stack_message_backend` fail-fast 拦截（W1c platform 会话投影 / W1d hub 写路径
/// 尚未 PG 端口化）；全栈双实例测试待 W1c/W1d 放开后补，缺口清单见 audit-core PR 正文。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_two_instances_share_db_stateless_cross_instance_idempotency() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过双实例无状态测试");
        return;
    };
    let tag = unique_tag();
    let a = PgMessageStore::open(&url).await.expect("open instance A");
    let b = PgMessageStore::open(&url).await.expect("open instance B");

    let owner1 = format!("{tag}-dual1");
    let o1 = (OwnerType::Direct, owner1.as_str());
    let owner2 = format!("{tag}-dual2");
    let o2 = (OwnerType::Direct, owner2.as_str());

    // 1. A 写两条，B（全新连接、无本地状态）从共享 PG 读到。
    let seq1 = a
        .append(o1, "alice", "text", &format!("{tag}-d1"), "{}")
        .await
        .expect("append d1")
        .expect("new seq d1");
    let seq2 = a
        .append(o1, "alice", "text", &format!("{tag}-d2"), "{}")
        .await
        .expect("append d2")
        .expect("new seq d2");
    assert_eq!((seq1, seq2), (1, 2));
    assert_eq!(b.head_seq(o1).await.expect("B head"), 2);
    let (mails_b, next_b) = b.fetch(o1, 0, 10).await.expect("B fetch");
    assert_eq!(mails_b.len(), 2);
    assert_eq!(next_b, None);
    assert_eq!(
        b.seq_of(o1, &format!("{tag}-d1")).await.expect("B seq_of"),
        Some(1)
    );

    // 2. 跨实例幂等：B 用同一 msg_id 重复提交 → None，seq 不推进、行数不增。
    let dup = b
        .append(o1, "alice", "text", &format!("{tag}-d1"), "{}")
        .await
        .expect("duplicate append must not error");
    assert_eq!(dup, None, "跨实例重复 msg_id 必须去重");
    assert_eq!(b.head_seq(o1).await.expect("head unchanged"), 2);
    let (mails_after_dup, _) = b.fetch(o1, 0, 10).await.expect("fetch after dup");
    assert_eq!(mails_after_dup.len(), 2, "重复提交不得产生重复行");

    // 3. 反向可见：B 写第三条，A 立即读到。
    let seq3 = b
        .append(o1, "bob", "text", &format!("{tag}-d3"), "{}")
        .await
        .expect("append d3")
        .expect("new seq d3");
    assert_eq!(seq3, 3);
    assert_eq!(a.head_seq(o1).await.expect("A sees B write"), 3);
    let (mails_a, _) = a.fetch(o1, 0, 10).await.expect("A fetch");
    assert_eq!(mails_a.len(), 3);

    // 4. 跨实例并发同一 msg_id：恰好一个赢家。
    let race_id = format!("{tag}-race");
    let (ra, rb) = tokio::join!(
        a.append(o1, "alice", "text", &race_id, "{}"),
        b.append(o1, "alice", "text", &race_id, "{}"),
    );
    let sa = ra.expect("A race append");
    let sb = rb.expect("B race append");
    let winners = [sa, sb].iter().filter(|s| s.is_some()).count();
    assert_eq!(winners, 1, "跨实例并发同 msg_id 只能有一个新 seq");
    let (mails_race, _) = b.fetch(o1, 0, 10).await.expect("fetch after race");
    assert_eq!(mails_race.len(), 4, "并发重复不得产生重复行");

    // 5. 会话/信箱隔离：owner2 与 owner1 互不串读。
    assert_eq!(b.head_seq(o2).await.expect("owner2 empty head"), 0);
    let (mails_o2, _) = b.fetch(o2, 0, 10).await.expect("owner2 fetch");
    assert!(mails_o2.is_empty(), "不同 owner（会话）必须隔离");
    b.append(o2, "carol", "text", &format!("{tag}-o2m"), "{}")
        .await
        .expect("owner2 append")
        .expect("new seq owner2");
    assert_eq!(a.head_seq(o2).await.expect("A sees owner2"), 1);
    assert_eq!(a.head_seq(o1).await.expect("owner1 unaffected"), 4);

    cleanup(&a, &tag).await;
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

/// 端口写路径 `append` 经 `Arc<dyn MessageStorePort>` 分派到 PG：成功分配 seq、
/// 重复 msg_id 幂等返回 None 且不烧号、下一条 seq 连续。
#[tokio::test]
async fn postgres_write_port_append_idempotent() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 写端口 append 测试");
        return;
    };
    let oid = format!("{tag}-wappend");
    let owner = (OwnerType::Direct, oid.as_str());
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    let first = port
        .append(owner, "alice", "text", &format!("{tag}-pa1"), "{}")
        .await
        .expect("append first");
    assert_eq!(first, Some(1));

    let dup = port
        .append(owner, "alice", "text", &format!("{tag}-pa1"), "{}")
        .await
        .expect("duplicate append must not error");
    assert_eq!(dup, None, "重复 msg_id 幂等去重");

    let second = port
        .append(owner, "bob", "text", &format!("{tag}-pa2"), "{}")
        .await
        .expect("append second");
    assert_eq!(second, Some(2), "重复回滚 seq 递增，下一条仍为 2");
    assert_eq!(store.head_seq(owner).await.unwrap(), 2);

    cleanup(&store, &tag).await;
}

/// 端口写路径 `withdraw` 经 PG：非作者/不存在拒绝（归一到 WithdrawRefused），
/// 作者本人撤回成功并写 mailbox_change（recall/alice/version=1）、刷新投影
/// （last_withdrawn=1、preview 清空），重复撤回拒绝且不产生第二条事件。
#[tokio::test]
async fn postgres_write_port_withdraw_author_change_event_projection() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 写端口 withdraw 测试");
        return;
    };
    let oid = format!("{tag}-wwd");
    let owner = (OwnerType::Group, oid.as_str());
    store
        .append(
            owner,
            "alice",
            "text",
            &format!("{tag}-wm1"),
            "{\"t\":\"secret\"}",
        )
        .await
        .unwrap();
    // 只播种 wm1 并使其保持为最新一条：本用例断言「撤回最新消息 → 投影
    // last_withdrawn=1、preview 清空」。若再追加更新的 wm2 后撤回较早的 wm1，
    // 投影刷新按设计不会移动列表头（last_withdrawn 保持 0），那是另一语义分支，
    // 不在本用例断言范围内。
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    let forged = port
        .withdraw(owner, &format!("{tag}-wm1"), "mallory")
        .await
        .expect_err("非作者撤回必须拒绝");
    assert!(
        matches!(
            forged,
            MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
        ),
        "期望 Postgres(Channel(WithdrawRefused))，实际 {forged:?}"
    );

    let missing = port
        .withdraw(owner, &format!("{tag}-ghost"), "alice")
        .await
        .expect_err("不存在消息撤回必须拒绝");
    assert!(
        matches!(
            missing,
            MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
        ),
        "期望 WithdrawRefused，实际 {missing:?}"
    );

    port.withdraw(owner, &format!("{tag}-wm1"), "alice")
        .await
        .expect("author withdraw succeeds");

    let (mails, _) = store.fetch(owner, 0, 10).await.unwrap();
    let m1 = mails
        .iter()
        .find(|m| m.msg_id == format!("{tag}-wm1"))
        .expect("m1 remains (logical delete)");
    assert!(m1.withdrawn);
    assert!(m1.recalled_at_ms.is_some());

    // mailbox_change 恰好一条 recall 事件，actor=alice，version=1。
    let (kind, actor, version): (String, String, i64) = sqlx::query_as(
        "SELECT kind, actor, version FROM mailbox_change
          WHERE owner_type = 'group' AND owner_id = $1 ORDER BY version",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .expect("mailbox_change row");
    assert_eq!(
        (kind.as_str(), actor.as_str(), version),
        ("recall", "alice", 1)
    );

    // 最新消息被撤：投影 last_withdrawn=1 且预览清空。
    let (last_withdrawn, preview): (i64, String) = sqlx::query_as(
        "SELECT last_withdrawn, preview FROM conversation_projection WHERE conv_id = $1",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .expect("projection row");
    assert_eq!(last_withdrawn, 1);
    assert_eq!(preview, "", "撤回头消息不投影正文");

    // 重复撤回拒绝，且不产生第二条事件。
    let repeat = port
        .withdraw(owner, &format!("{tag}-wm1"), "alice")
        .await
        .expect_err("重复撤回必须拒绝");
    assert!(matches!(
        repeat,
        MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
    ));
    let change_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mailbox_change WHERE owner_id = $1")
            .bind(oid.as_str())
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(change_count, 1, "重复撤回不写第二条变更事件");

    cleanup(&store, &tag).await;
}

/// 端口写路径 `members` 经 PG：空表返回空 Vec；乱序播种后按 user_id 升序；
/// 不同属主隔离。
#[tokio::test]
async fn postgres_write_port_members_ordered_and_empty() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 写端口 members 测试");
        return;
    };
    let oid = format!("{tag}-wmembers");
    let owner = (OwnerType::Group, oid.as_str());
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    assert!(
        port.members(owner).await.expect("empty members").is_empty(),
        "空成员表返回空列表"
    );

    for user in ["zoe", "alice", "mike"] {
        sqlx::query(
            "INSERT INTO member_snapshot(owner_type, owner_id, user_id)
             VALUES ('group', $1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(oid.as_str())
        .bind(user)
        .execute(store.pool())
        .await
        .unwrap();
    }

    let members = port.members(owner).await.expect("members");
    assert_eq!(
        members,
        vec!["alice", "mike", "zoe"],
        "PG 成员按 user_id 升序"
    );

    let other_id = format!("{tag}-wmembers-other");
    let other = (OwnerType::Group, other_id.as_str());
    assert!(
        port.members(other).await.expect("other owner").is_empty(),
        "不同属主成员隔离"
    );

    cleanup(&store, &tag).await;
}

/// 端口写路径 `stored_ack` 经 PG：seq=0 不落库；首次前进、重复/陈旧拒绝、
/// 更高游标前进；device_cursor 单调且按设备隔离；前进时同事务把匹配设备
/// （含通配 '*'）的投递任务推进到 stored，其它设备任务保持 pending。
#[tokio::test]
async fn postgres_write_port_stored_ack_monotonic_and_delivery_retire() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 写端口 stored_ack 测试");
        return;
    };
    let conv = format!("{tag}-wack");
    let owner = (OwnerType::Group, conv.as_str());
    let msg_id = format!("{tag}-wack-m1");
    store
        .append(owner, "alice", "text", &msg_id, "{}")
        .await
        .unwrap();
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    // seq=0 恒 false 且不建游标行。
    assert!(!port
        .stored_ack("bob", "dev0", &conv, 0)
        .await
        .expect("zero ack"));
    let zero_row: Option<i64> = sqlx::query_scalar(
        "SELECT stored_cursor FROM device_cursor WHERE device_id = $1 AND conv_id = $2",
    )
    .bind("dev0")
    .bind(conv.as_str())
    .fetch_optional(store.pool())
    .await
    .unwrap();
    assert_eq!(zero_row, None, "零值 ack 不得落库");

    // 播种三条投递任务：dev1（应退役）、dev9（不匹配，保持 pending）、'*'（通配退役）。
    for device in ["dev1", "dev9", "*"] {
        sqlx::query(
            "INSERT INTO delivery_task(msg_id, target_user, target_device, state, created_at, updated_at)
             VALUES ($1, 'bob', $2, 'pending', 1, 1)
             ON CONFLICT (msg_id, target_user, target_device) DO NOTHING",
        )
        .bind(msg_id.as_str())
        .bind(device)
        .execute(store.pool())
        .await
        .unwrap();
    }

    // 首次 3 前进。
    assert!(port
        .stored_ack("bob", "dev1", &conv, 3)
        .await
        .expect("first stored ack"));
    let stored: i64 = sqlx::query_scalar(
        "SELECT stored_cursor FROM device_cursor WHERE device_id = $1 AND conv_id = $2",
    )
    .bind("dev1")
    .bind(conv.as_str())
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(stored, 3);

    let state = |device: &str| {
        let pool = store.pool().clone();
        let msg_id = msg_id.clone();
        let device = device.to_string();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT state FROM delivery_task
                  WHERE msg_id = $1 AND target_user = 'bob' AND target_device = $2",
            )
            .bind(msg_id)
            .bind(device)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(state("dev1").await, "stored", "本设备任务退役");
    assert_eq!(state("*").await, "stored", "通配设备任务退役");
    assert_eq!(state("dev9").await, "pending", "其它设备任务不受影响");

    // 重复 / 陈旧拒绝，游标不回退。
    assert!(!port.stored_ack("bob", "dev1", &conv, 3).await.unwrap());
    assert!(!port.stored_ack("bob", "dev1", &conv, 2).await.unwrap());
    let stored_after: i64 = sqlx::query_scalar(
        "SELECT stored_cursor FROM device_cursor WHERE device_id = $1 AND conv_id = $2",
    )
    .bind("dev1")
    .bind(conv.as_str())
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(stored_after, 3);

    // 更高游标前进。
    assert!(port.stored_ack("bob", "dev1", &conv, 5).await.unwrap());
    let stored_high: i64 = sqlx::query_scalar(
        "SELECT stored_cursor FROM device_cursor WHERE device_id = $1 AND conv_id = $2",
    )
    .bind("dev1")
    .bind(conv.as_str())
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(stored_high, 5);

    // 设备隔离：dev2 从未 ack。
    let dev2: Option<i64> = sqlx::query_scalar(
        "SELECT stored_cursor FROM device_cursor WHERE device_id = $1 AND conv_id = $2",
    )
    .bind("dev2")
    .bind(conv.as_str())
    .fetch_optional(store.pool())
    .await
    .unwrap();
    assert_eq!(dev2, None);

    cleanup(&store, &tag).await;
}

// ===========================================================================
// #571 方向 2：conversations PG 设备本地语义（M030：session_unread_flag /
// session_local_delete）。本段追加在文件末尾，独立成组，避免与并行代理追加的
// 其他 PG 测试在文件中部冲突；合并时由编排统一处理。全部用例仅在
// WXLIKE_TEST_PG_URL 存在时运行（connect() 缺失即 early-return）。
// ===========================================================================

/// 清理本批两张设备本地表与会话域事件（共享 `cleanup` 未覆盖这三表）。
async fn cleanup_conv_local(store: &PgMessageStore, tag: &str) {
    let pool = store.pool();
    let like = format!("{tag}-%");
    for sql in [
        "DELETE FROM session_unread_flag WHERE conv_id LIKE $1",
        "DELETE FROM session_local_delete WHERE conv_id LIKE $1",
        "DELETE FROM conversation_event WHERE conv_id LIKE $1",
    ] {
        let _ = sqlx::query(sql).bind(like.as_str()).execute(pool).await;
    }
}

/// 手动未读基线叠加：先把账号已读游标推到 head（派生未读为 0），标记未读后
/// `manual_unread` 与叠加后的 `unread` 都为 1；清除标记后回到 0。
#[tokio::test]
async fn postgres_conversations_manual_unread_baseline_overlay_and_clear() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 手动未读测试");
        return;
    };
    let conv = format!("{tag}-manual");
    let owner = (OwnerType::Direct, conv.as_str());

    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("{tag}-m{i}"), "{}")
            .await
            .unwrap()
            .expect("new seq");
    }
    // 账号已读游标推进到 head=3，派生未读归零，便于观察手动基线叠加。
    assert!(store.ack(owner, "bob", 3).await.unwrap());

    let page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conversation row");
    assert_eq!(row.manual_unread, 0);
    assert_eq!(row.unread, 0);

    // 标记未读：基线 = head-1 = 2，manual_unread = 3-2 = 1，叠加 unread = 1。
    let forced = store.session_mark_unread("bob", &conv).await.unwrap();
    assert_eq!(forced, 1);

    let page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conversation row after mark");
    assert_eq!(row.manual_unread, 1);
    assert_eq!(row.unread, 1, "手动基线差值应叠加进总未读");

    let baseline: i64 = sqlx::query_scalar(
        "SELECT manual_unread_seq FROM session_unread_flag WHERE user_id = $1 AND conv_id = $2",
    )
    .bind("bob")
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(baseline, 2);

    // 清除手动标记后回到 0。
    store.session_clear_unread_flag("bob", &conv).await.unwrap();
    let page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conversation row after clear");
    assert_eq!(row.manual_unread, 0);
    assert_eq!(row.unread, 0);

    cleanup_conv_local(&store, &tag).await;
    cleanup(&store, &tag).await;
}

/// 本机删除：窗口内默认列表隐藏、回收站（managed）可见并带状态/恢复时间；
/// 恢复后默认列表可见且状态为 restored；过期墓碑在默认列表放行；过期清理生效。
#[tokio::test]
async fn postgres_conversations_local_delete_filter_recover_and_restore() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 本机删除测试");
        return;
    };
    let conv = format!("{tag}-del");
    let owner = (OwnerType::Direct, conv.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-d1"), "{}")
        .await
        .unwrap()
        .expect("new seq");

    let state = store.session_local_delete("bob", &conv).await.unwrap();
    assert_eq!(state.status, "deleted");
    assert!(state.recover_until_ms > state.deleted_at_ms);

    // 窗口内重复删除幂等：返回同一墓碑，不延长恢复窗口。
    let again = store.session_local_delete("bob", &conv).await.unwrap();
    assert_eq!(again.recover_until_ms, state.recover_until_ms);

    // 默认列表隐藏窗口内墓碑。
    let default_page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    assert!(
        default_page.items.iter().all(|r| r.conv_id != conv),
        "窗口内本机删除会话不得出现在默认列表"
    );

    // 回收站（include_deleted=true）可见，带 status / recover_until_ms。
    let bin = store
        .conversations_managed(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
            true,
        )
        .await
        .unwrap();
    let bin_row = bin
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("recycle bin row");
    assert_eq!(bin_row.local_delete_status.as_deref(), Some("deleted"));
    assert!(bin_row.recover_until_ms.is_some());

    // 单读与回收站列表。
    let got = store
        .session_local_delete_get("bob", &conv)
        .await
        .unwrap()
        .expect("tombstone");
    assert_eq!(got.status, "deleted");
    let listed = store
        .session_list_deleted("bob", wxlike_core::types::now_ms())
        .await
        .unwrap();
    assert!(listed.iter().any(|s| s.conv_id == conv));

    // 恢复后默认列表重新可见，状态 restored；再次恢复是幂等 no-op。
    assert!(store.session_restore_local("bob", &conv).await.unwrap());
    let restored_page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let restored_row = restored_page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("restored row visible in default list");
    assert_eq!(
        restored_row.local_delete_status.as_deref(),
        Some("restored")
    );
    assert!(!store.session_restore_local("bob", &conv).await.unwrap());

    // 过期墓碑（recover_until_ms=1，早于当前时间）在默认列表放行。
    let conv_exp = format!("{tag}-exp");
    let owner_exp = (OwnerType::Direct, conv_exp.as_str());
    store
        .append(owner_exp, "alice", "text", &format!("{tag}-e1"), "{}")
        .await
        .unwrap()
        .expect("new seq");
    sqlx::query(
        "INSERT INTO session_local_delete(user_id, conv_id, status, deleted_at_ms, \
         recover_until_ms, restored_at_ms)
         VALUES ('bob', $1, 'deleted', 1, 1, NULL)
         ON CONFLICT (user_id, conv_id) DO NOTHING",
    )
    .bind(&conv_exp)
    .execute(store.pool())
    .await
    .unwrap();

    let expired_page = store
        .conversations(
            "bob",
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::default(),
            None,
            50,
        )
        .await
        .unwrap();
    let expired_row = expired_page
        .items
        .iter()
        .find(|r| r.conv_id == conv_exp)
        .expect("expired tombstone row visible");
    assert_eq!(expired_row.local_delete_status.as_deref(), Some("deleted"));
    assert_eq!(expired_row.recover_until_ms, Some(1));

    // 物理清理过期墓碑（全局口径，与 SQLite session_purge_expired_local_deletes 一致）。
    let purged = store
        .session_purge_expired_local_deletes(wxlike_core::types::now_ms())
        .await
        .unwrap();
    assert!(purged >= 1, "至少清掉本用例播种的过期墓碑");

    cleanup_conv_local(&store, &tag).await;
    cleanup(&store, &tag).await;
}

/// 对不存在的会话标记未读：投影缺失统一返回 BadOwner（对齐 SQLite）。
#[tokio::test]
async fn postgres_session_mark_unread_unknown_conversation_is_bad_owner() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 标记未读错误路径测试");
        return;
    };
    let err = store
        .session_mark_unread("bob", &format!("{tag}-missing"))
        .await
        .expect_err("missing projection must error");
    assert!(
        matches!(err, PgMessageError::BadOwner(_)),
        "期望 BadOwner，实际: {err:?}"
    );

    cleanup(&store, &tag).await;
}

// ===========================================================================
// #571 方向 2「PG 消息仓储余项」env-gated 集成测试：changes 事件流、
// withdraw_as 代撤、withdraw_within 时间窗、member_log 入账、conversation_clear
// 清空水位。全部 `postgres_` 前缀，由 pg_platform_tests.sh 的 message 段选中；
// 未设置 WXLIKE_TEST_PG_URL 时开头 early-return（不计 ignored）。本块只追加在
// 文件尾部，不改动既有用例 / import / cleanup；额外清理 member_log /
// conversation_clear / conversation_event 三张表。
// ===========================================================================

/// 余项测试专用清理：在既有 `cleanup` 之外补删 member_log / conversation_clear /
/// conversation_event（均以 tag 前缀归属本测试，不碰其他作业数据）。
async fn cleanup_rest_msg_rest(store: &PgMessageStore, tag: &str) {
    let pool = store.pool();
    let like = format!("{tag}-%");
    for sql in [
        "DELETE FROM member_log WHERE owner_id LIKE $1",
        "DELETE FROM conversation_clear WHERE conv_id LIKE $1",
        "DELETE FROM conversation_event WHERE conv_id LIKE $1",
    ] {
        let _ = sqlx::query(sql).bind(like.as_str()).execute(pool).await;
    }
}

/// changes：升序、满页游标、增量 since、limit=0 截断到 1，字段对齐 MailChange。
#[tokio::test]
async fn postgres_rest_changes_order_pagination_and_clamp() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG changes 测试");
        return;
    };
    let oid = format!("{tag}-changes");
    let owner = (OwnerType::Group, oid.as_str());
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("{tag}-c{i}"), "{}")
            .await
            .unwrap();
    }
    // 三条作者撤回 → mailbox_change version 1/2/3（#change 独立序列）。
    for i in 1..=3u64 {
        port.withdraw(owner, &format!("{tag}-c{i}"), "alice")
            .await
            .expect("author withdraw");
    }

    let (all, next) = port.changes(owner, 0, 10).await.expect("changes all");
    assert_eq!(all.len(), 3);
    assert_eq!(next, None, "未满页无下一页游标");
    assert_eq!(
        all.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert!(all.iter().all(|c| c.kind == "recall" && c.actor == "alice"));
    assert_eq!(all[0].msg_id, format!("{tag}-c1"));
    assert!(all[0].at_ms > 0, "at_ms 落库为真实时间戳");

    // 满页：limit=2 返回末条 version=2 作游标；续拉 version>2 得第 3 条。
    let (page1, cursor) = port.changes(owner, 0, 2).await.expect("changes page1");
    assert_eq!(
        page1.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(cursor, Some(2));
    let (page2, cursor2) = port
        .changes(owner, cursor.unwrap(), 2)
        .await
        .expect("changes page2");
    assert_eq!(page2.iter().map(|c| c.version).collect::<Vec<_>>(), vec![3]);
    assert_eq!(cursor2, None);

    // 增量 since_version：严格大于游标。
    let (delta, _) = port.changes(owner, 1, 10).await.expect("changes delta");
    assert_eq!(
        delta.iter().map(|c| c.version).collect::<Vec<_>>(),
        vec![2, 3]
    );

    // 截断：limit=0 被 clamp 到 1（至少返回 1 条），满页游标为该条 version。
    let (clamped, clamped_next) = port.changes(owner, 0, 0).await.expect("changes clamp");
    assert_eq!(clamped.len(), 1);
    assert_eq!(clamped[0].version, 1);
    assert_eq!(clamped_next, Some(1));

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// withdraw_as：非作者 mod 代撤成功（不校验 sender），事件 actor 记 mod；
/// 重复代撤 / 不存在消息拒绝且不产生第二条事件。
#[tokio::test]
async fn postgres_rest_withdraw_as_without_author_check_records_actor() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG withdraw_as 测试");
        return;
    };
    let oid = format!("{tag}-was");
    let owner = (OwnerType::Group, oid.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-w1"), "{}")
        .await
        .unwrap();
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    port.withdraw_as(owner, &format!("{tag}-w1"), "mod")
        .await
        .expect("moderator withdraw_as");

    let (mails, _) = store.fetch(owner, 0, 10).await.unwrap();
    let m1 = mails
        .iter()
        .find(|m| m.msg_id == format!("{tag}-w1"))
        .expect("m1 remains (logical delete)");
    assert!(m1.withdrawn);
    assert!(m1.recalled_at_ms.is_some());

    let (kind, actor, version): (String, String, i64) = sqlx::query_as(
        "SELECT kind, actor, version FROM mailbox_change
          WHERE owner_type = 'group' AND owner_id = $1 ORDER BY version",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .expect("mailbox_change row");
    assert_eq!(
        (kind.as_str(), actor.as_str(), version),
        ("recall", "mod", 1)
    );

    let repeat = port
        .withdraw_as(owner, &format!("{tag}-w1"), "mod")
        .await
        .expect_err("重复代撤必须拒绝");
    assert!(matches!(
        repeat,
        MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
    ));
    let ghost = port
        .withdraw_as(owner, &format!("{tag}-ghost"), "mod")
        .await
        .expect_err("不存在消息代撤必须拒绝");
    assert!(matches!(
        ghost,
        MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
    ));
    let change_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mailbox_change WHERE owner_id = $1")
            .bind(oid.as_str())
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(change_count, 1, "拒绝路径不写第二条变更事件");

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// withdraw_within：窗口内成功；超窗返回 RecallWindowElapsed(age) 且不落库；
/// 非作者优先 WithdrawRefused（作者校验先于窗口判定）。
#[tokio::test]
async fn postgres_rest_withdraw_within_window_success_and_elapsed() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG withdraw_within 测试");
        return;
    };
    let oid = format!("{tag}-wwin");
    let owner = (OwnerType::Group, oid.as_str());
    store
        .append(owner, "alice", "text", &format!("{tag}-ok"), "{}")
        .await
        .unwrap();
    store
        .append(owner, "alice", "text", &format!("{tag}-old"), "{}")
        .await
        .unwrap();
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    // 窗口内（60s）作者撤回成功。
    port.withdraw_within(owner, &format!("{tag}-ok"), "alice", Some(60_000))
        .await
        .expect("within window withdraw succeeds");

    // 超窗：sleep 后用 1ms 窗口，返回 RecallWindowElapsed(age)，消息不被撤回。
    std::thread::sleep(std::time::Duration::from_millis(10));
    let err = port
        .withdraw_within(owner, &format!("{tag}-old"), "alice", Some(1))
        .await
        .expect_err("超窗必须拒绝");
    match err {
        MessageStorePortError::Postgres(PgMessageError::Channel(
            MailError::RecallWindowElapsed(age),
        )) => assert!(age >= 1, "age={age} 应至少为 1ms"),
        other => panic!("期望 RecallWindowElapsed，实际 {other:?}"),
    }
    let (mails, _) = store.fetch(owner, 0, 10).await.unwrap();
    let old = mails
        .iter()
        .find(|m| m.msg_id == format!("{tag}-old"))
        .expect("old message remains");
    assert!(!old.withdrawn, "超窗撤回不得落库");

    // 非作者：作者校验先于窗口，返回 WithdrawRefused。
    let forged = port
        .withdraw_within(owner, &format!("{tag}-old"), "mallory", Some(60_000))
        .await
        .expect_err("非作者必须拒绝");
    assert!(matches!(
        forged,
        MessageStorePortError::Postgres(PgMessageError::Channel(MailError::WithdrawRefused))
    ));

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// member_log：入账 version 复用 #change 序列连续；head 版本；since 增量与 limit 截断；
/// 同时写一条 actor=system 的 mailbox_change（与 SQLite bump_change 共用版本空间）。
#[tokio::test]
async fn postgres_rest_member_log_append_version_head_and_since() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG member_log 测试");
        return;
    };
    let oid = format!("{tag}-member");
    let owner = (OwnerType::Group, oid.as_str());
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());

    assert_eq!(
        port.member_head_version(owner).await.expect("head empty"),
        0
    );

    let v1 = port
        .append_member_change(owner, "join", "u1", r#"{"role":"member"}"#)
        .await
        .expect("append join");
    assert_eq!(v1, 1);
    let v2 = port
        .append_member_change(owner, "leave", "u1", "{}")
        .await
        .expect("append leave");
    assert_eq!(v2, 2, "member_log 复用 #change 序列，version 连续");

    assert_eq!(port.member_head_version(owner).await.expect("head"), 2);

    let (kind, user_id, payload, version): (String, String, String, i64) = sqlx::query_as(
        "SELECT kind, user_id, payload, version FROM member_log
          WHERE owner_type = 'group' AND owner_id = $1 ORDER BY version LIMIT 1",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .expect("member_log row");
    assert_eq!(
        (kind.as_str(), user_id.as_str(), payload.as_str(), version),
        ("join", "u1", r#"{"role":"member"}"#, 1)
    );

    let delta = port
        .member_changes_since(owner, 1, 10)
        .await
        .expect("member delta");
    assert_eq!(delta.len(), 1);
    assert_eq!(delta[0].version, 2);
    assert_eq!(delta[0].kind, "leave");
    assert_eq!(delta[0].user_id, "u1");

    // limit=1 截断：只回 version=1。
    let first = port
        .member_changes_since(owner, 0, 1)
        .await
        .expect("member limit1");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].version, 1);

    let system_changes: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mailbox_change WHERE owner_id = $1 AND actor = 'system'",
    )
    .bind(oid.as_str())
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(system_changes, 2, "两次成员入账各写一条 system 变更事件");

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}

/// conversation_clear：写入水位、单调不回退、超头 clamp、影响会话列表 unread；
/// 其他用户视图隔离；仅在水位前进时写 conversation.cleared 事件；投影缺失 BadOwner。
#[tokio::test]
async fn postgres_rest_conversation_clear_monotonic_unread_and_event() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG conversation_clear 测试");
        return;
    };
    let conv = format!("{tag}-clear");
    let owner = (OwnerType::Group, conv.as_str());
    for i in 1..=3u64 {
        store
            .append(owner, "alice", "text", &format!("{tag}-m{i}"), "{}")
            .await
            .unwrap();
    }
    let port: std::sync::Arc<dyn MessageStorePort> = std::sync::Arc::new(store.clone());
    let bob = format!("{tag}-bob");
    let carol = format!("{tag}-carol");

    // bob 清空到 seq=2：返回 2；列表 unread = last_seq3 - max(ack0, clear2) = 1。
    let cleared = port
        .clear_local_history(&bob, &conv, 2)
        .await
        .expect("clear to 2");
    assert_eq!(cleared, 2);

    let page = store
        .conversations(
            &bob,
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::all(),
            None,
            10,
        )
        .await
        .expect("bob conversations");
    let row = page
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conv row");
    assert_eq!(row.cleared_before_seq, 2);
    assert_eq!(row.unread, 1);

    // 单调：更旧的水位 1 不能回退，仍返回 2，DB 行保持 2。
    let rolled = port
        .clear_local_history(&bob, &conv, 1)
        .await
        .expect("older watermark no rollback");
    assert_eq!(rolled, 2);
    let db_water: i64 = sqlx::query_scalar(
        "SELECT cleared_before_seq FROM conversation_clear WHERE user_id = $1 AND conv_id = $2",
    )
    .bind(&bob)
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(db_water, 2);

    // 超过头序的水位被 clamp 到 head=3，unread 归零。
    let to_head = port
        .clear_local_history(&bob, &conv, 99)
        .await
        .expect("clear beyond head clamped");
    assert_eq!(to_head, 3);
    let page2 = store
        .conversations(
            &bob,
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::all(),
            None,
            10,
        )
        .await
        .expect("bob conversations after head");
    let row2 = page2
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("conv row 2");
    assert_eq!(row2.cleared_before_seq, 3);
    assert_eq!(row2.unread, 0);

    // 其他用户 carol 视图不受影响：无清空水位，unread=3。
    let page_c = store
        .conversations(
            &carol,
            wxlike_message::ConversationScope::All,
            wxlike_message::ConversationFilter::all(),
            None,
            10,
        )
        .await
        .expect("carol conversations");
    let row_c = page_c
        .items
        .iter()
        .find(|r| r.conv_id == conv)
        .expect("carol conv row");
    assert_eq!(row_c.cleared_before_seq, 0);
    assert_eq!(row_c.unread, 3);

    // 域事件仅在水位实际前进时写：0→2、2→3 共 2 条；2→2（传 1 被 max 挡住）不写。
    let event_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM conversation_event
          WHERE conv_id = $1 AND kind = 'conversation.cleared'",
    )
    .bind(&conv)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(event_count, 2);

    // 投影缺失（未删除）拒绝 BadOwner。
    let missing = port
        .clear_local_history(&bob, &format!("{tag}-nope"), 1)
        .await
        .expect_err("missing projection must be rejected");
    assert!(
        matches!(
            missing,
            MessageStorePortError::Postgres(PgMessageError::BadOwner(_))
        ),
        "期望 BadOwner，实际 {missing:?}"
    );

    cleanup(&store, &tag).await;
    cleanup_rest_msg_rest(&store, &tag).await;
}
