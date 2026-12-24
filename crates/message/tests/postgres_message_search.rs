//! 全局消息搜索 PG 原生投影仓储集成测试（#684 Stage 3B-3g，M039）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用 M037 + M039
//! `history_archive_*` / `search_text` 迁移）；缺失时 early-return，不计 ignored、不报错。
//! 测试函数统一 `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 message
//! 段自动发现（`crates/message/tests/postgres_*.rs`）。
//!
//! 覆盖 `PgHistoryArchive::search_messages` 的跨实例契约：
//! 1. 大小写不敏感子串命中 + 中文子串；
//! 2. limit 截断（最新优先）；
//! 3. 撤回行排除（withdrawn=FALSE，撤回占位正文不可搜）；
//! 4. 可见会话过滤（conv_id = ANY 授权集）+ 空授权集 fail-closed；
//! 5. ILIKE 通配符 `%` / `_` / `\` 按字面量转义（不被当模式元字符）；
//! 6. 跨实例可见（实例 A 写入，实例 B 经独立连接池搜索命中）。
//!
//! 数据隔离：唯一 `tag` 前缀的 conv_id；结束后按前缀删除归档会话（FK ON DELETE CASCADE
//! 连带删除消息行）。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_core::types::{Envelope, MsgBody, MsgKind, PROTOCOL_VERSION};
use wxlike_message::PgHistoryArchive;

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
    format!("pgsearch-{}-{nanos}", std::process::id())
}

async fn connect() -> Option<(PgHistoryArchive, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let archive = PgHistoryArchive::open(&url)
        .await
        .expect("connect to real PostgreSQL");
    Some((archive, tag))
}

async fn cleanup(archive: &PgHistoryArchive, tag: &str) {
    let pool = archive.pool();
    let like = format!("{tag}-%");
    let _ = sqlx::query("DELETE FROM history_archive_conversations WHERE id LIKE $1")
        .bind(like.as_str())
        .execute(pool)
        .await;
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

async fn insert(archive: &PgHistoryArchive, conv: &str, sender: &str, seq: u64, text: &str) -> i64 {
    archive
        .append(&sample_env(conv, sender, seq, text), false)
        .await
        .expect("append archive row")
        .expect("first append returns seq")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_message_search_matches_case_insensitive_and_chinese() {
    let Some((archive, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 消息搜索测试");
        return;
    };
    let conv = format!("{tag}-case");
    insert(&archive, &conv, "alice", 1, "HelloWorld 你好世界").await;

    // 大小写不敏感（ILIKE）。
    let hits = archive
        .search_messages("helloworld", std::slice::from_ref(&conv), 10)
        .await
        .expect("search lowercase");
    assert_eq!(hits.len(), 1, "小写 needle 应命中大写正文");
    assert_eq!(hits[0].conv_id, conv);
    assert_eq!(hits[0].sender, "alice");
    assert!(hits[0].seq > 0);

    let hits = archive
        .search_messages("HELLO", std::slice::from_ref(&conv), 10)
        .await
        .expect("search uppercase");
    assert_eq!(hits.len(), 1, "大写 needle 应命中混合大小写正文");

    // 中文子串（无词边界，子串匹配）。
    let hits = archive
        .search_messages("世界", std::slice::from_ref(&conv), 10)
        .await
        .expect("search chinese");
    assert_eq!(hits.len(), 1, "中文子串「世界」应命中");
    let hits = archive
        .search_messages("你好", &[conv], 10)
        .await
        .expect("search chinese prefix");
    assert_eq!(hits.len(), 1, "中文子串「你好」应命中");

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_message_search_respects_limit() {
    let Some((archive, tag)) = connect().await else {
        return;
    };
    let conv = format!("{tag}-limit");
    for i in 1..=5u64 {
        insert(&archive, &conv, "bob", i, "limitword 公共正文").await;
    }

    let hits = archive
        .search_messages("limitword", std::slice::from_ref(&conv), 2)
        .await
        .expect("search limit 2");
    assert_eq!(hits.len(), 2, "limit=2 应只返回 2 条候选");

    // limit 0 被仓储 clamp 到 1（对齐 Store::search_messages 的 clamp 1..=100）。
    let hits = archive
        .search_messages("limitword", &[conv], 0)
        .await
        .expect("search limit 0 clamp");
    assert_eq!(hits.len(), 1, "limit=0 应被 clamp 为 1");

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_message_search_excludes_withdrawn() {
    let Some((archive, tag)) = connect().await else {
        return;
    };
    let conv = format!("{tag}-withdraw");
    let env = sample_env(&conv, "carol", 1, "seekret 撤回前正文");
    let seq = archive
        .append(&env, false)
        .await
        .expect("append")
        .expect("seq");

    let hits = archive
        .search_messages("seekret", std::slice::from_ref(&conv), 10)
        .await
        .expect("search before withdraw");
    assert_eq!(hits.len(), 1, "撤回前应可搜索");

    // 作者撤回成功；search_text 被置空且 withdrawn=TRUE，SQL 层排除。
    assert!(archive
        .withdraw(&env.msg_id, &conv, "carol")
        .await
        .expect("withdraw"));
    let hits = archive
        .search_messages("seekret", std::slice::from_ref(&conv), 10)
        .await
        .expect("search after withdraw");
    assert!(hits.is_empty(), "撤回行不得出现在搜索结果中");

    // 撤回占位正文「消息已撤回」也不应因 search_text 置空而被命中。
    let hits = archive
        .search_messages("消息已撤回", &[conv], 10)
        .await
        .expect("search recall placeholder");
    assert!(hits.is_empty(), "撤回占位符不应可搜索");
    let _ = seq;

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_message_search_enforces_visible_conversations() {
    let Some((archive, tag)) = connect().await else {
        return;
    };
    let conv_a = format!("{tag}-a");
    let conv_b = format!("{tag}-b");
    insert(&archive, &conv_a, "alice", 1, "sharedword in A").await;
    insert(&archive, &conv_b, "bob", 1, "sharedword in B").await;

    // 只授权会话 A：B 的命中不得返回（conv_id = ANY 下推）。
    let hits = archive
        .search_messages("sharedword", std::slice::from_ref(&conv_a), 10)
        .await
        .expect("search conv A only");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].conv_id, conv_a);

    // 两个会话都授权：两条都返回。
    let mut hits = archive
        .search_messages("sharedword", &[conv_a.clone(), conv_b.clone()], 10)
        .await
        .expect("search both");
    hits.sort_by(|a, b| a.conv_id.cmp(&b.conv_id));
    assert_eq!(hits.len(), 2);
    assert!(hits.iter().any(|h| h.conv_id == conv_a));
    assert!(hits.iter().any(|h| h.conv_id == conv_b));

    // 空授权集 fail-closed：不做全库扫描。
    let hits = archive
        .search_messages("sharedword", &[], 10)
        .await
        .expect("empty filter");
    assert!(hits.is_empty(), "空会话授权集必须返回空");

    // 空 needle 同样短路。
    let hits = archive
        .search_messages("", &[conv_a], 10)
        .await
        .expect("empty needle");
    assert!(hits.is_empty());

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_message_search_escapes_like_wildcards() {
    let Some((archive, tag)) = connect().await else {
        return;
    };
    let conv_wild = format!("{tag}-wild");
    let conv_plain = format!("{tag}-plain");
    let conv_underscore = format!("{tag}-under");
    insert(&archive, &conv_wild, "alice", 1, "100% done_").await;
    insert(&archive, &conv_plain, "alice", 2, "plain abc text").await;
    insert(
        &archive,
        &conv_underscore,
        "alice",
        3,
        "doneX no underscore",
    )
    .await;

    // 完整字面量（含 % 与 _）只命中字面行。
    let hits = archive
        .search_messages("100% done_", std::slice::from_ref(&conv_wild), 10)
        .await
        .expect("literal pattern");
    assert_eq!(hits.len(), 1, "「100% done_」应按字面量命中");

    // 单独的 % 不得当通配符：纯文本会话无字面 %，必须为空。
    let hits = archive
        .search_messages("%", std::slice::from_ref(&conv_plain), 10)
        .await
        .expect("percent escaped");
    assert!(
        hits.is_empty(),
        "转义后的 % 必须按字面量匹配，不得匹配任意串"
    );

    // 单独的 _ 不得当单字符通配符：「done_」不得命中「doneX」。
    let hits = archive
        .search_messages("done_", std::slice::from_ref(&conv_underscore), 10)
        .await
        .expect("underscore escaped");
    assert!(
        hits.is_empty(),
        "转义后的 _ 必须按字面量匹配，不得匹配 doneX"
    );

    // 反斜杠本身按字面量（ESCAPE 符）：插入含反斜杠的正文并搜索。
    let conv_backslash = format!("{tag}-slash");
    insert(&archive, &conv_backslash, "alice", 4, r"path\to\file").await;
    let hits = archive
        .search_messages(r"path\to\file", std::slice::from_ref(&conv_backslash), 10)
        .await
        .expect("backslash literal");
    assert_eq!(hits.len(), 1, "反斜杠应按字面量匹配");

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_message_search_cross_instance_visibility() {
    let Some((archive_a, tag)) = connect().await else {
        return;
    };
    let url = pg_url().expect("url present");
    let archive_b = PgHistoryArchive::open(&url)
        .await
        .expect("second pool connects");
    let conv = format!("{tag}-cross");
    insert(&archive_a, &conv, "erin", 1, "cross-instance searchable").await;

    // 实例 B 经独立连接池搜索到实例 A 写入的归档行（无进程内状态）。
    let hits = archive_b
        .search_messages("cross-instance", std::slice::from_ref(&conv), 10)
        .await
        .expect("instance B search");
    assert_eq!(hits.len(), 1, "跨实例应共享 M039 投影搜索结果");
    assert_eq!(hits[0].conv_id, conv);
    assert_eq!(hits[0].sender, "erin");

    cleanup(&archive_a, &tag).await;
}
