//! #684 Stage 3B-3a 写侧闭环：hub 归档写端口（`wxlike_net::ArchiveWritePort`）
//! 经 server PG 适配器写入 M037，另一实例经 history 读端口（`HistoryArchivePort`）读出。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用 M037
//! `history_archive_*` 迁移）；缺失时 early-return，**不使用 `#[ignore]`**。测试函数统一
//! `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现
//! （`server/tests/*.rs` 内含 `postgres_` 测试函数即纳入）。
//!
//! 本测试在**端口/适配器层**验证生产装配口径（不启动 `start_stack`、不绑 QUIC 端口）：
//! 1. 实例 A 的 `PgHistoryArchiveAdapter` 作为 `Arc<dyn ArchiveWritePort>`（hub 写侧注入
//!    类型）append 一帧，返回正 seq；
//! 2. 实例 B（独立连接池）的同一适配器作为 `Arc<dyn HistoryArchivePort>`（history 读侧）
//!    经 page / message_at / bodies 立即读到——多实例共享 M037，无进程内状态；
//! 3. 写端口的 `archive_message_by_id`（hub 重放冲突校验 / 回执归属校验所用）取回原信封；
//! 4. 重复 msg_id 幂等返回 `None`（部分唯一索引胜者），原行仍可按 id 读；
//! 5. 非作者撤回被拒（false，可见性不变），作者撤回成功后实例 B 的 `is_withdrawn_by_seq`
//!    立即为 true、`message_at` 正文为撤回占位符；重复撤回幂等 false。
//!
//! 数据隔离：唯一 `tag` 前缀的 conv_id / msg_id；pg-integration 容器按 job 销毁，
//! 不做 sqlx 直连清理（与 `pg_dual_instance.rs` 一致）。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_core::types::{Envelope, MsgBody, MsgKind, PROTOCOL_VERSION};
use wxlike_message::PgHistoryArchive;
use wxlike_net::ArchiveWritePort;
use wxlike_server::{HistoryArchivePort, PgHistoryArchiveAdapter};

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
    format!("pghubwrite-{}-{nanos}", std::process::id())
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
async fn postgres_hub_archive_write_port_cross_instance_read_and_withdraw() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG hub 归档写端口测试");
        return;
    };
    let tag = unique_tag();
    let conv = format!("{tag}-c1");

    // 两个独立连接池 = 两个无状态实例；A 作 hub 写端口，B 作 history 读端口。
    let pool_a = Arc::new(PgHistoryArchive::open(&url).await.expect("open instance A"));
    let pool_b = Arc::new(PgHistoryArchive::open(&url).await.expect("open instance B"));
    let writer: Arc<dyn ArchiveWritePort> = Arc::new(PgHistoryArchiveAdapter::new(pool_a));
    let reader: Arc<dyn HistoryArchivePort> = Arc::new(PgHistoryArchiveAdapter::new(pool_b));

    let env = sample_env(&conv, "alice", 1, "hub-written body");

    // 1) 经 hub 写端口写入 M037。
    let seq = writer
        .append_archive(&env, false)
        .await
        .expect("append_archive")
        .expect("first append returns seq");
    assert!(seq > 0, "BIGSERIAL seq 应为正整数");

    // 2) 另一实例经 history 读端口立即读到（page / message_at / bodies 三口径）。
    let (page, next) = reader
        .page_messages(&conv, 0, 10)
        .await
        .expect("page_messages");
    assert_eq!(page.len(), 1, "实例 B 应读到 A 经写端口写入的 1 条");
    assert_eq!(page[0].seq, seq);
    assert_eq!(
        page[0].envelope.body,
        MsgBody::Text("hub-written body".to_string())
    );
    assert!(next.is_none(), "单条未满页，游标应为 None");

    let at = reader
        .message_at(&conv, seq)
        .await
        .expect("message_at")
        .expect("B sees A row by (conv,seq)");
    assert_eq!(at.envelope.msg_id, env.msg_id);

    let bodies = reader
        .bodies_by_msg_ids(&[env.msg_id.to_vec()])
        .await
        .expect("bodies_by_msg_ids");
    assert!(
        bodies.contains_key(env.msg_id.as_slice()),
        "B 应按 msg_id 读到正文"
    );

    assert!(
        reader
            .list_conversations()
            .await
            .expect("list_conversations")
            .iter()
            .any(|c| c.id == conv),
        "会话列表应包含 {conv}"
    );

    // 3) 写端口按 msg_id 取回原信封（hub 重放校验 / 回执归属路径）。
    let fetched = writer
        .archive_message_by_id(&env.msg_id)
        .await
        .expect("archive_message_by_id")
        .expect("written row fetchable via write port");
    assert_eq!(fetched.conv_id, conv);
    assert_eq!(fetched.sender, "alice");
    assert_eq!(fetched.body, MsgBody::Text("hub-written body".to_string()));

    // 4) 重复 msg_id 幂等丢弃（None），原行仍可读。
    let duplicate = writer
        .append_archive(&env, false)
        .await
        .expect("duplicate append");
    assert!(duplicate.is_none(), "重复 msg_id 应被部分唯一索引幂等丢弃");
    assert!(writer
        .archive_message_by_id(&env.msg_id)
        .await
        .expect("row still present")
        .is_some());

    // 5) 非作者撤回被拒，读侧可见性不变。
    let forged = writer
        .withdraw_archive(&env.msg_id, &conv, "intruder")
        .await
        .expect("forged withdraw");
    assert!(!forged, "非作者撤回必须返回 false");
    assert!(
        !reader
            .is_withdrawn_by_seq(&conv, seq)
            .await
            .expect("withdrawn check"),
        "伪造撤回不得改变实例 B 的可见性"
    );

    // 作者撤回成功，实例 B 立即读到撤回状态与占位正文。
    let withdrawn = writer
        .withdraw_archive(&env.msg_id, &conv, "alice")
        .await
        .expect("author withdraw");
    assert!(withdrawn, "作者本人撤回应成功");
    assert!(
        reader
            .is_withdrawn_by_seq(&conv, seq)
            .await
            .expect("withdrawn check"),
        "实例 B 应读到 A 的撤回状态"
    );
    let after = reader
        .message_at(&conv, seq)
        .await
        .expect("message_at after withdraw")
        .expect("row still present");
    assert!(after.withdrawn);
    assert_eq!(
        after.envelope.body,
        MsgBody::Notice("消息已撤回".to_string())
    );

    // 重复撤回幂等 false。
    let again = writer
        .withdraw_archive(&env.msg_id, &conv, "alice")
        .await
        .expect("withdraw again");
    assert!(!again, "已撤回行重复撤回应返回 false");
}
