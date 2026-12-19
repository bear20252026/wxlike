//! #571 方向 2 W1b：server 组合根消息后端装配的真实 PostgreSQL 集成测试。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用
//! M019/M020 消息表迁移）；缺失时 early-return，**不使用 `#[ignore]`**。PG 测试
//! 函数统一 `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 server 段
//! （`SERVER_BINARIES`）选中并真实执行；其余纯函数测试在普通 `cargo test` 下始终运行。
//!
//! 覆盖：
//! 1. 组合根纯映射：`StorageProfile::parse` → `MessageBackend`（sqlite 默认 / postgres）。
//! 2. 全栈守卫：#571 方向 2 收口后 `pg_stack_blockers()` 为空、
//!    `ensure_stack_message_backend(Postgres)` 放行（W1d hub 写 / W1c 投影 /
//!    conversations 设备本地语义均已落地）。
//! 3. PG 读端口装配（纯 PG smoke）：`build_message_read_port` / `open_message_port`
//!    经 `PgMessageStore::open` 连上真实 PG，PG 分支不打开任何 SQLite（`sqlite`
//!    入参传 `None`），并通过 `Arc<dyn MessageStorePort>` 做 head_seq/fetch/seq_of 读分派。
//!
//! 本测试不启动整个 `start_stack`（它会另开 SQLite sidecar、QUIC/后台 worker），
//! 只直接验证组合根的后端选择与读端口装配接缝；默认 SQLite 全栈零回归由既有
//! `server/tests/*_api.rs`（history_search_api / conversations_archive_api /
//! mailbox_mirror / seq_concurrency_api 等）在 `test (ubuntu/windows)` 覆盖。

use wxlike_message::{ConversationFilter, ConversationScope, OwnerType, PgMessageStore};
use wxlike_platform::storage::StorageProfile;
use wxlike_server::message_backend::{
    build_message_read_port, ensure_stack_message_backend, message_backend_from_profile,
    open_message_port, pg_stack_blockers, MessageBackend,
};

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

#[test]
fn sqlite_profile_maps_to_sqlite_backend() {
    let profile = StorageProfile::parse(None, None, None).expect("default sqlite profile");
    assert_eq!(
        message_backend_from_profile(profile).expect("map"),
        MessageBackend::Sqlite
    );
}

#[test]
fn postgres_profile_maps_and_full_stack_guard_allows() {
    let profile =
        StorageProfile::parse(Some("postgres"), Some("postgres://u:p@h/db"), None).unwrap();
    let backend = message_backend_from_profile(profile).expect("map");
    assert_eq!(
        backend,
        MessageBackend::Postgres {
            url: "postgres://u:p@h/db".to_string()
        }
    );
    // #571 方向 2 收口：W1d / W1c / conversations 三阶段落地后台账为空，
    // PG 全栈组合根放行（纯函数断言，不依赖本地 SQLite 文件或 PG 实例）。
    assert!(pg_stack_blockers().is_empty(), "PG 阻塞台账应已清空");
    ensure_stack_message_backend(&backend)
        .expect("PG full-stack boot allowed after blockers cleared");
}

#[test]
fn postgres_missing_url_is_rejected_by_profile_parse() {
    assert!(StorageProfile::parse(Some("postgres"), None, None).is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_message_read_port_assembles_and_reads() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 装配测试");
        return;
    };

    let tag = format!(
        "pgw1b-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let owner_id = format!("{tag}-read");
    let owner = (OwnerType::Direct, owner_id.as_str());

    // 播种：端口只读，写仍经原生 PG store 的 append（与 W1a 同一注册类型 "text"）。
    let seed = PgMessageStore::open(&url)
        .await
        .expect("connect seed PG store");
    seed.append(owner, "alice", "text", &format!("{tag}-m1"), "{}")
        .await
        .expect("append m1")
        .expect("new seq m1");
    seed.append(owner, "alice", "text", &format!("{tag}-m2"), "{}")
        .await
        .expect("append m2")
        .expect("new seq m2");

    // 组合根装配：PG backend → Arc<dyn MessageStorePort>。PG 分支不打开任何 SQLite
    // （sqlite 入参传 None），这是纯 PG 装配 smoke：连接与读端口分派全部走真实 PG。
    let backend = MessageBackend::Postgres { url: url.clone() };
    let port = build_message_read_port(&backend, None)
        .await
        .expect("build PG read port");

    let head = port.head_seq(owner).await.expect("head_seq");
    assert_eq!(head, 2, "两条 append 后属主 head_seq=2");

    let (mails, next) = port.fetch(owner, 0, 10).await.expect("fetch");
    assert_eq!(mails.len(), 2, "增量拉取返回两条");
    assert_eq!(next, None, "未满页不返回下一页游标");

    let seq = port
        .seq_of(owner, &format!("{tag}-m1"))
        .await
        .expect("seq_of");
    assert_eq!(seq, Some(1), "m1 的属主内 seq=1");

    // 唯一 tag 前缀保证不与其他测试/作业数据碰撞；pg-integration 服务容器按 job 销毁，
    // 这里不引入 sqlx 直连清理（wxlike-server 不直接依赖 sqlx）。
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_open_message_port_uses_pg_without_sqlite() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 组合根装配测试");
        return;
    };

    let tag = format!(
        "pgopen-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let owner_id = format!("{tag}-open");
    let owner = (OwnerType::Direct, owner_id.as_str());

    let seed = PgMessageStore::open(&url)
        .await
        .expect("connect seed PG store");
    seed.append(owner, "alice", "text", &format!("{tag}-m1"), "{}")
        .await
        .expect("append m1")
        .expect("new seq m1");

    let backend = MessageBackend::Postgres { url: url.clone() };
    // 组合根 helper：PG 分支忽略 sqlite_path（传 None），只连 PG、不打开 SQLite 信箱。
    let port = open_message_port(&backend, None)
        .await
        .expect("open_message_port PG");

    let head = port.head_seq(owner).await.expect("head_seq");
    assert_eq!(head, 1, "一条 append 后属主 head_seq=1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_conversations_list_via_port() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 会话列表测试");
        return;
    };

    let tag = format!(
        "pgconv-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let conv_id = format!("{tag}-conv");
    let user = format!("{tag}-user");
    let owner = (OwnerType::Direct, conv_id.as_str());

    let seed = PgMessageStore::open(&url)
        .await
        .expect("connect seed PG store");
    seed.append(owner, "alice", "text", &format!("{tag}-m1"), "{}")
        .await
        .expect("append m1")
        .expect("new seq m1");
    seed.append(owner, "alice", "text", &format!("{tag}-m2"), "{}")
        .await
        .expect("append m2")
        .expect("new seq m2");
    // 跨端偏好：归档（conversation_pref JOIN）。
    seed.set_archived(&user, &conv_id, true)
        .await
        .expect("set archived");

    let backend = MessageBackend::Postgres { url: url.clone() };
    let port = build_message_read_port(&backend, None)
        .await
        .expect("build PG read port");

    let scope = ConversationScope::Only(std::slice::from_ref(&conv_id));

    // all() 不过滤归档、包含隐藏：应读到该会话，账号级字段经四表 JOIN 得出。
    let page = port
        .conversations(&user, scope, ConversationFilter::all(), None, 20)
        .await
        .expect("conversations all");
    assert_eq!(page.items.len(), 1, "all() 应返回归档会话");
    let row = &page.items[0];
    assert_eq!(row.conv_id, conv_id);
    assert_eq!(row.last_seq, 2);
    assert_eq!(row.unread, 2, "无已读游标时未读=last_seq");
    assert!(row.archived, "归档偏好经 conversation_pref JOIN 读出");
    assert_eq!(
        row.manual_unread, 0,
        "PG 设备本地手动未读基线暂缺，取默认 0"
    );
    assert_eq!(row.local_delete_status, None);

    // 默认主列表排除已归档 → 0 条。
    let default_page = port
        .conversations(
            &user,
            ConversationScope::Only(std::slice::from_ref(&conv_id)),
            ConversationFilter::default(),
            None,
            20,
        )
        .await
        .expect("conversations default");
    assert_eq!(default_page.items.len(), 0, "默认列表排除已归档会话");

    // archived_only() → 1 条。
    let archived_page = port
        .conversations(
            &user,
            ConversationScope::Only(std::slice::from_ref(&conv_id)),
            ConversationFilter::archived_only(),
            None,
            20,
        )
        .await
        .expect("conversations archived_only");
    assert_eq!(archived_page.items.len(), 1, "archived_only 应返回该会话");
}
