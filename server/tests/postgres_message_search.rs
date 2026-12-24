//! #684 Stage 3B-3g 服务端组合根搜索端口 PG 闭环测试。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用 M037 + M039）；
//! 缺失时 early-return，**不使用 ignore 属性**。测试函数统一 `postgres_` 前缀，由
//! `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现（`server/tests/*.rs` 内含
//! `postgres_` 测试函数即纳入）。
//!
//! 本测试在**生产装配类型**层面验证 PG 消息搜索闭环（不启动 `start_stack`、不绑端口）：
//! 1. 实例 A 经 `PgHistoryArchive` 写入 M037，实例 B 经生产端口
//!    [`PgArchiveMessageSearch`]（实现 `wxlike_server::MessageSearchPort`）跨实例搜到候选；
//! 2. 候选经 `HistoryArchivePort`（`PgHistoryArchiveAdapter`）做 handler 同款裁决：
//!    `is_withdrawn_by_seq` + `message_at` 取权威正文；作者撤回后搜索候选消失、裁决为撤回；
//! 3. 可见会话过滤、limit、中文与 ILIKE 通配符转义经端口契约生效。
//!
//! 这保证组合根 PG 模式装配的搜索端口是真实 PG 仓储（而非未接线的本地 Tantivy 占位），
//! 且候选→归档裁决链路与 `search_messages` handler 一致。数据隔离用唯一 tag 前缀；
//! pg-integration 容器按 job 销毁，不做 sqlx 直连清理（与 `pg_dual_instance.rs` 一致）。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_core::types::{Envelope, MsgBody, MsgKind, PROTOCOL_VERSION};
use wxlike_message::PgHistoryArchive;
use wxlike_server::{
    HistoryArchivePort, MessageSearchPort, PgArchiveMessageSearch, PgHistoryArchiveAdapter,
};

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
    format!("pgsearchsrv-{}-{nanos}", std::process::id())
}

fn sample_env(conv: &str, sender: &str, seq: u64, text: &str) -> Envelope {
    Envelope {
        version: PROTOCOL_VERSION,
        conv_id: conv.to_string(),
        sender: sender.to_string(),
        to: vec![],
        seq,
        kind: MsgKind::Text,
        body: MsgBody::Text(text.to_string()),
        sent_at_ms: 1_700_000_000_000 + seq,
        msg_id: Envelope::new_msg_id(),
        quote_of: None,
        receipt: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_pg_search_port_cross_instance_candidate_and_archive_adjudication() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 服务端搜索端口测试");
        return;
    };
    let tag = unique_tag();
    let conv = format!("{tag}-c1");

    // 两个独立连接池 = 两个无状态实例；A 写，B 搜 + 裁决。
    let pool_a = Arc::new(PgHistoryArchive::open(&url).await.expect("open A"));
    let pool_b = Arc::new(PgHistoryArchive::open(&url).await.expect("open B"));

    // 生产组合根 PG 模式装配的两个端口（共用 B 池）。
    let search: Arc<dyn MessageSearchPort> = Arc::new(PgArchiveMessageSearch::new(pool_b.clone()));
    let reader: Arc<dyn HistoryArchivePort> =
        Arc::new(PgHistoryArchiveAdapter::new(pool_b.clone()));

    let env = sample_env(&conv, "alice", 1, "跨实例搜索正文 cross-instance");
    let seq = pool_a
        .append(&env, false)
        .await
        .expect("append A")
        .expect("seq");

    // 1) 实例 B 经生产搜索端口跨实例命中候选。
    let candidates = search
        .search_candidates("cross-instance", std::slice::from_ref(&conv), 20)
        .await
        .expect("search port");
    assert_eq!(candidates.len(), 1, "PG 搜索端口应跨实例返回 1 条候选");
    let hit = &candidates[0];
    assert_eq!(hit.conv_id, conv);
    assert_eq!(hit.seq, seq);
    assert_eq!(hit.sender, "alice");

    // 2) handler 同款归档裁决：未撤回 + 权威正文可取。
    assert!(
        !reader
            .is_withdrawn_by_seq(&conv, hit.seq)
            .await
            .expect("withdrawn check"),
        "新消息不应被标记撤回"
    );
    let row = reader
        .message_at(&conv, hit.seq)
        .await
        .expect("message_at")
        .expect("authoritative row");
    assert_eq!(row.envelope.msg_id, env.msg_id);
    assert!(matches!(row.envelope.body, MsgBody::Text(t) if t.contains("cross-instance")));

    // 3) 作者在实例 A 撤回后，实例 B 搜索候选消失，归档裁决为撤回。
    assert!(pool_a
        .withdraw(&env.msg_id, &conv, "alice")
        .await
        .expect("withdraw A"));
    let after = search
        .search_candidates("cross-instance", std::slice::from_ref(&conv), 20)
        .await
        .expect("search after withdraw");
    assert!(after.is_empty(), "撤回后搜索端口不得再返回该候选");
    assert!(
        reader
            .is_withdrawn_by_seq(&conv, seq)
            .await
            .expect("withdrawn after"),
        "实例 B 应读到 A 的撤回状态"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_pg_search_port_filters_limit_chinese_and_escapes() {
    let Some(url) = pg_url() else {
        return;
    };
    let tag = unique_tag();
    let pool = Arc::new(PgHistoryArchive::open(&url).await.expect("open"));
    let search: Arc<dyn MessageSearchPort> = Arc::new(PgArchiveMessageSearch::new(pool.clone()));

    let conv_a = format!("{tag}-a");
    let conv_b = format!("{tag}-b");
    for i in 1..=4u64 {
        pool.append(
            &sample_env(&conv_a, "alice", i, &format!("limitword 中文世界 {i}")),
            false,
        )
        .await
        .expect("append A");
    }
    pool.append(&sample_env(&conv_b, "bob", 1, "limitword in B"), false)
        .await
        .expect("append B");
    pool.append(
        &sample_env(&format!("{tag}-wild"), "alice", 1, "100% done_"),
        false,
    )
    .await
    .expect("append wild");

    // 可见会话过滤：只授权 A，B 不返回。
    let hits = search
        .search_candidates("limitword", std::slice::from_ref(&conv_a), 100)
        .await
        .expect("conv filter");
    assert_eq!(hits.len(), 4, "A 会话 4 条全部命中");
    assert!(hits.iter().all(|h| h.conv_id == conv_a));

    // limit 生效。
    let hits = search
        .search_candidates("limitword", std::slice::from_ref(&conv_a), 2)
        .await
        .expect("limit");
    assert_eq!(hits.len(), 2);

    // 中文子串 + 大小写不敏感。
    let hits = search
        .search_candidates("世界", std::slice::from_ref(&conv_a), 10)
        .await
        .expect("chinese");
    assert_eq!(hits.len(), 4, "中文子串应命中 A 全部 4 条");

    // 空授权集 fail-closed。
    let hits = search
        .search_candidates("limitword", &[], 10)
        .await
        .expect("empty filter");
    assert!(hits.is_empty());

    // ILIKE 通配符转义：「100% done_」按字面量命中，% 不当通配符。
    let wild_conv = format!("{tag}-wild");
    let hits = search
        .search_candidates("100% done_", std::slice::from_ref(&wild_conv), 10)
        .await
        .expect("literal wildcards");
    assert_eq!(hits.len(), 1);
    let hits = search
        .search_candidates("%", std::slice::from_ref(&conv_a), 10)
        .await
        .expect("escaped percent");
    assert!(hits.is_empty(), "转义 % 不得匹配不含字面 % 的 A 会话");
}
