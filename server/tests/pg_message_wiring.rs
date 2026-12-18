//! #571 方向 2 W1b：server 组合根消息后端装配的真实 PostgreSQL 集成测试。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用
//! M019/M020 消息表迁移）；缺失时 early-return，**不使用 `#[ignore]`**。PG 测试
//! 函数统一 `postgres_` 前缀，由 `ci/jobs/build/pg_platform_tests.sh` 的 server 段
//! （`SERVER_BINARIES`）选中并真实执行；其余纯函数测试在普通 `cargo test` 下始终运行。
//!
//! 覆盖：
//! 1. 组合根纯映射：`StorageProfile::parse` → `MessageBackend`（sqlite 默认 / postgres）。
//! 2. 全栈守卫：PG 写侧 / 投影未接通前 fail-closed（W1d hub 写 / W1c 投影 / conversations 列表）。
//! 3. PG 读端口装配（纯 PG smoke）：`build_message_read_port` 经 `PgMessageStore::open`
//!    连上真实 PG，PG 分支不打开任何 SQLite（`sqlite` 入参传 `None`），并通过
//!    `Arc<dyn MessageStorePort>` 做 head_seq/fetch/seq_of 读分派。
//!
//! 本测试不启动整个 `start_stack`（它会另开 SQLite sidecar、QUIC/后台 worker），
//! 只直接验证组合根的后端选择与读端口装配接缝；默认 SQLite 全栈零回归由既有
//! `server/tests/*_api.rs`（history_search_api / conversations_archive_api /
//! mailbox_mirror / seq_concurrency_api 等）在 `test (ubuntu/windows)` 覆盖。

use wxlike_message::{OwnerType, PgMessageStore};
use wxlike_platform::storage::StorageProfile;
use wxlike_server::message_backend::{
    build_message_read_port, ensure_stack_message_backend, message_backend_from_profile,
    MessageBackend,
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
fn postgres_profile_maps_and_full_stack_guard_blocks() {
    let profile =
        StorageProfile::parse(Some("postgres"), Some("postgres://u:p@h/db"), None).unwrap();
    let backend = message_backend_from_profile(profile).expect("map");
    assert_eq!(
        backend,
        MessageBackend::Postgres {
            url: "postgres://u:p@h/db".to_string()
        }
    );
    // 写侧 / 投影未接通前 PG 全栈启动必须 fail-closed（避免读 PG 写 SQLite 分裂脑），
    // 错误文案如实点名 W1d / W1c / conversations 三个剩余阶段。
    let err = ensure_stack_message_backend(&backend).expect_err("PG full-stack boot blocked");
    let msg = err.to_string();
    assert!(msg.contains("W1d"), "fail-closed 文案应指向 W1d: {msg}");
    assert!(msg.contains("W1c"), "fail-closed 文案应指向 W1c: {msg}");
    assert!(
        msg.contains("conversations"),
        "fail-closed 文案应指向 conversations: {msg}"
    );
    assert!(
        msg.contains("分裂脑"),
        "应说明避免读 PG 写 SQLite 分裂脑: {msg}"
    );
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
