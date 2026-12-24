//! 历史归档正文 PG 仓储真实集成测试（#684 Stage 3B-3a，M037）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用
//! M037 `history_archive_*` 迁移）；缺失时 early-return，不计 ignored、不报错。
//! 测试函数统一 `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 message
//! 段自动发现（`crates/message/tests/postgres_*.rs`）。
//!
//! 覆盖：
//! 1. 写入 + 按 msg_id 批量/单条读 + 会话列表；
//! 2. 归档正文可见性等待（延迟写入 + 轮询就绪，跨连接池可见）；
//! 3. 撤回与可见性裁决（作者绑定、占位正文、幂等、非作者拒绝）；
//! 4. keyset 分页（DESC 取页反转升序、游标不重不漏）；
//! 5. 多实例读一致（实例 A 写/撤回，实例 B 经独立连接池读 page/message_at/withdrawn）。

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
    format!("pghist-{}-{nanos}", std::process::id())
}

async fn connect() -> Option<(PgHistoryArchive, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let archive = PgHistoryArchive::open(&url)
        .await
        .expect("connect to real PostgreSQL");
    Some((archive, tag))
}

/// 每个测试用独立 tag 前缀，结束后只清理本测试写入的归档行（FK ON DELETE CASCADE）。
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_history_archive_write_and_read_by_id() {
    let Some((archive, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 历史归档测试");
        return;
    };
    let conv = format!("{tag}-c1");
    let env = sample_env(&conv, "alice", 1, "hello archive");

    let seq = archive
        .append(&env, false)
        .await
        .expect("append archive row")
        .expect("first append returns seq");
    assert!(seq > 0, "BIGSERIAL seq 应为正整数");

    // 批量按 id 取正文。
    let bodies = archive
        .bodies_by_msg_ids(&[env.msg_id.to_vec()])
        .await
        .expect("bodies_by_msg_ids");
    let stored = bodies
        .get(env.msg_id.as_slice())
        .expect("写入后应能按 msg_id 读到正文");
    assert_eq!(stored.envelope.conv_id, conv);
    assert_eq!(stored.envelope.sender, "alice");
    assert_eq!(
        stored.envelope.body,
        MsgBody::Text("hello archive".to_string())
    );
    assert!(!stored.withdrawn);

    // 单条按 id 读。
    let one = archive
        .message_by_id(&env.msg_id)
        .await
        .expect("message_by_id")
        .expect("message exists");
    assert_eq!(one.seq, seq);

    // 会话列表包含该会话。
    let convs = archive
        .list_conversations()
        .await
        .expect("list conversations");
    assert!(
        convs.iter().any(|c| c.id == conv),
        "list_conversations 应包含 {conv}"
    );

    // 批量多 id（bytea[] + `= ANY($1)`）：两条一起取均应命中。回归 B1——曾误用
    // 单值 `msg_id = $1` 绑定 `Vec<Vec<u8>>`，PG 运行期报 `bytea = bytea[]`。
    let env2 = sample_env(&conv, "alice", 2, "second batch body");
    archive
        .append(&env2, false)
        .await
        .expect("append second")
        .expect("second append returns seq");
    let both = archive
        .bodies_by_msg_ids(&[env.msg_id.to_vec(), env2.msg_id.to_vec()])
        .await
        .expect("batch bodies_by_msg_ids");
    assert_eq!(both.len(), 2, "批量按 msg_id 应返回两条");
    assert!(both.contains_key(env.msg_id.as_slice()));
    assert!(both.contains_key(env2.msg_id.as_slice()));

    // 重复 msg_id 幂等丢弃（返回 None，不产生第二行）。
    let duplicate = archive.append(&env, false).await.expect("duplicate append");
    assert!(duplicate.is_none(), "重复 msg_id 应被部分唯一索引幂等丢弃");

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_history_archive_visibility_wait_across_instances() {
    let Some((archive_a, tag)) = connect().await else {
        return;
    };
    let url = pg_url().expect("url present");
    let archive_b = PgHistoryArchive::open(&url)
        .await
        .expect("second pool connects");
    let conv = format!("{tag}-wait");
    let env = sample_env(&conv, "bob", 1, "delayed body");
    let msg_id = env.msg_id;

    // 模拟写侧延迟落库：100ms 后由实例 A 写入；实例 B 轮询等待正文就绪。
    let writer = archive_a.clone();
    let delayed = env.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let _ = writer.append(&delayed, false).await;
    });

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    let mut visible = false;
    while tokio::time::Instant::now() < deadline {
        let bodies = archive_b
            .bodies_by_msg_ids(&[msg_id.to_vec()])
            .await
            .expect("poll bodies");
        if bodies.contains_key(msg_id.as_slice()) {
            visible = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(
        visible,
        "实例 B 应在写侧落库后轮询到归档正文（跨连接池可见）"
    );

    let row = archive_b
        .message_by_id(&msg_id)
        .await
        .expect("message_by_id")
        .expect("visible row");
    assert_eq!(row.envelope.body, MsgBody::Text("delayed body".to_string()));

    cleanup(&archive_a, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_history_archive_withdraw_and_visibility() {
    let Some((archive, tag)) = connect().await else {
        return;
    };
    let conv = format!("{tag}-withdraw");
    let env = sample_env(&conv, "carol", 1, "to be recalled");
    let seq = archive
        .append(&env, false)
        .await
        .expect("append")
        .expect("seq");

    // 非作者撤回被拒（WHERE sender 绑定）。
    let forged = archive
        .withdraw(&env.msg_id, &conv, "intruder")
        .await
        .expect("withdraw forged");
    assert!(!forged, "非作者撤回必须返回 false");
    assert!(
        !archive
            .is_withdrawn_by_seq(&conv, seq)
            .await
            .expect("withdrawn check"),
        "伪造撤回不得改变可见性"
    );

    // 作者撤回成功。
    let ok = archive
        .withdraw(&env.msg_id, &conv, "carol")
        .await
        .expect("withdraw author");
    assert!(ok, "作者本人撤回应成功");
    assert!(
        archive
            .is_withdrawn_by_seq(&conv, seq)
            .await
            .expect("withdrawn check"),
        "撤回后 is_withdrawn_by_seq 应为 true"
    );

    // 正文被覆盖为撤回占位符，原始正文不可再读。
    let row = archive
        .message_by_id(&env.msg_id)
        .await
        .expect("message_by_id")
        .expect("row");
    assert!(row.withdrawn);
    assert_eq!(row.envelope.body, MsgBody::Notice("消息已撤回".to_string()));

    // 重复撤回幂等返回 false。
    let again = archive
        .withdraw(&env.msg_id, &conv, "carol")
        .await
        .expect("withdraw again");
    assert!(!again, "已撤回行重复撤回应返回 false");

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_history_archive_pagination_keyset() {
    let Some((archive, tag)) = connect().await else {
        return;
    };
    let conv = format!("{tag}-page");
    let mut inserted_seqs = Vec::new();
    for i in 1..=5u64 {
        let env = sample_env(&conv, "dave", i, &format!("page-{i}"));
        let seq = archive
            .append(&env, false)
            .await
            .expect("append")
            .expect("seq");
        inserted_seqs.push(seq);
    }

    // 第一页 2 条：DESC 取最新两条后反转为升序，游标为本页最老 seq。
    let (page1, next1) = archive.page_messages(&conv, 0, 2).await.expect("page1");
    assert_eq!(page1.len(), 2);
    assert!(page1[0].seq < page1[1].seq, "页内应升序");
    let cursor1 = next1.expect("未满页应返回下一页游标");

    // 续翻直到耗尽，收集全部 5 条且严格升序、无重复。
    let mut all = page1;
    let mut before = cursor1;
    let mut guard = 0;
    loop {
        let (page, next) = archive.page_messages(&conv, before, 2).await.expect("page");
        if page.is_empty() {
            break;
        }
        all.extend(page);
        match next {
            Some(cursor) => before = cursor,
            None => break,
        }
        guard += 1;
        assert!(guard < 10, "分页不应死循环");
    }
    assert_eq!(all.len(), 5, "5 条消息应全部翻到");
    let seqs: Vec<i64> = all.iter().map(|m| m.seq).collect();
    let mut sorted = seqs.clone();
    sorted.sort_unstable();
    // 游标翻页从最新页往旧页走：每页内部升序，但跨页是「新页在前、旧页在后」。
    // 5 条 / 每页 2 条 ⇒ 期望收集顺序为 [seq4,seq5, seq2,seq3, seq1]。
    let mut expected = Vec::with_capacity(sorted.len());
    let mut end = sorted.len();
    while end > 0 {
        let start = end.saturating_sub(2);
        expected.extend_from_slice(&sorted[start..end]);
        end = start;
    }
    assert_eq!(seqs, expected, "应按页从新到旧、页内升序收集");
    let unique: std::collections::HashSet<i64> = seqs.iter().copied().collect();
    assert_eq!(unique.len(), 5, "分页不得重复消息");
    for seq in inserted_seqs {
        assert!(seqs.contains(&seq), "应包含归档 seq {seq}");
    }

    cleanup(&archive, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_history_archive_multi_instance_read_consistency() {
    let Some((archive_a, tag)) = connect().await else {
        return;
    };
    let url = pg_url().expect("url present");
    let archive_b = PgHistoryArchive::open(&url)
        .await
        .expect("second pool connects");
    let conv = format!("{tag}-multi");
    let env = sample_env(&conv, "erin", 1, "cross-instance");
    let seq = archive_a
        .append(&env, false)
        .await
        .expect("append A")
        .expect("seq");

    // 实例 B 经独立连接池读到 A 写入的行（page + message_at）。
    let (page, _) = archive_b.page_messages(&conv, 0, 10).await.expect("B page");
    assert_eq!(page.len(), 1);
    assert_eq!(
        page[0].envelope.body,
        MsgBody::Text("cross-instance".to_string())
    );
    let at = archive_b
        .message_at(&conv, seq)
        .await
        .expect("message_at")
        .expect("B sees A row");
    assert_eq!(at.envelope.msg_id, env.msg_id);

    // A 撤回后，B 的可见性裁决立即一致。
    assert!(archive_a
        .withdraw(&env.msg_id, &conv, "erin")
        .await
        .expect("withdraw A"));
    assert!(
        archive_b
            .is_withdrawn_by_seq(&conv, seq)
            .await
            .expect("B withdrawn check"),
        "实例 B 应读到 A 的撤回状态"
    );
    let after = archive_b
        .message_at(&conv, seq)
        .await
        .expect("B message_at after withdraw")
        .expect("row still present");
    assert!(after.withdrawn);

    cleanup(&archive_a, &tag).await;
}
