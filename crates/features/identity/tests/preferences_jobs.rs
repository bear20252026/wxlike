//! G02-05 作业行的**不许假装**契约（#114）。
//!
//! 审计在 `preferences.rs` 抓到两处把坏数据折成好状态的写法：
//!
//! * `head_seq` 的 `unwrap_or(0)`——库读不动 = "这个账号没有偏好"；
//! * `job_row` 的 `unwrap_or(JobKind::Export)` / `JobStatus::parse` 的
//!   `_ => Queued`——一条解析不出来的作业 = "一个正在排队的导出"。
//!
//! 后者最要命的地方：注销作业被读成导出作业之后，`export_link` 的
//! `kind != Export` 守卫就形同虚设，平台会给一份根本没产生的产物签发下载地址。
//! 这一组测试全部走公开 API，用真 SQL 造出损坏行，断言**必须报错**。

use rusqlite::Connection;
use wxlike_core::test_support::memory_db;
use wxlike_identity::preferences::{self, JobKind, JobStatus};

fn db() -> Connection {
    memory_db(|conn| wxlike_identity::migrate(conn).expect("identity migrate"))
        .expect("in-memory sqlite")
}

/// 直接写原文：这些行模拟"迁移/人工/别的写入方留下的坏数据"，
/// 不是任何公开 API 能产生的形状——正是必须失败的那一类。
fn insert_raw_job(conn: &Connection, id: &str, kind: &str, status: &str) {
    insert_raw_job_at(conn, id, kind, status, 1_000);
}

fn insert_raw_job_at(conn: &Connection, id: &str, kind: &str, status: &str, requested_at: i64) {
    conn.execute(
        "INSERT INTO identity_job(id, user_id, kind, status, requested_at, artifact, bytes, error) \
         VALUES(?1, 'u1', ?2, ?3, ?4, '', 0, '')",
        rusqlite::params![id, kind, status, requested_at],
    )
    .expect("insert raw job");
}

#[tokio::test]
async fn unknown_kind_is_an_error_not_an_export() {
    let conn = db();
    insert_raw_job(&conn, "j1", "deleet", "queued");

    let err = preferences::job_with(&wxlike_identity::sqlport::SqliteExec(&conn), "j1")
        .await
        .expect_err("坏 kind 必须失败，不能折成 Export");
    assert!(
        err.to_string().contains("identity_job.kind"),
        "错误要指到具体列：{err}"
    );

    // list 也不能放过它（作业列表页读的就是这个）
    let err = preferences::list_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1")
        .await
        .expect_err("list 同样不得折默认值");
    assert!(err.to_string().contains("identity_job.kind"), "{err}");
}

#[tokio::test]
async fn unknown_status_is_an_error_not_a_queue() {
    let conn = db();
    // 'don'：一个字母的 typo 在旧实现里读成 Queued，进度条从此永不推进
    insert_raw_job(&conn, "j1", "export", "don");
    let err = preferences::job_with(&wxlike_identity::sqlport::SqliteExec(&conn), "j1")
        .await
        .expect_err("坏 status 必须失败");
    assert!(err.to_string().contains("identity_job.status"), "{err}");
}

#[tokio::test]
async fn deleting_a_corrupt_job_cannot_be_mistaken_for_a_downloadable_export() {
    let conn = db();
    // 旧代码的真实事故形状：kind 写成 'deleet' 的注销作业，读出来是 Export，
    // 于是 claim→finish→export_link 一路畅通，给一份不存在的产物签了下载链接。
    insert_raw_job(&conn, "j1", "deleet", "queued");

    // M-47：坏行会被 dead-letter，而不是永远卡在队列头；没有好行时 claim 返回
    // None，不把整条队列变成 500。
    let claimed = preferences::claim_with(&wxlike_identity::sqlport::SqliteExec(&conn), 1_100)
        .await
        .expect("坏行要被隔离，不阻断 claim");
    assert!(claimed.is_none(), "没有正常作业时不应返回坏行");

    let (status, error): (String, String) = conn
        .query_row(
            "SELECT status, error FROM identity_job WHERE id = 'j1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, "failed", "坏行要 dead-letter，不能留在 queued");
    assert!(error.contains("identity_job.kind"), "{error}");

    // 后面的正常作业仍然能被取走：这是审计要求的“坏 job 不毒死 worker”。
    let good =
        preferences::request_export_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u2", 1_200)
            .await
            .unwrap();
    let next = preferences::claim_with(&wxlike_identity::sqlport::SqliteExec(&conn), 1_300)
        .await
        .unwrap()
        .expect("正常作业");
    assert_eq!(next.id, good.id);
}

#[tokio::test]
async fn only_one_open_job_per_user_kind_is_enforced_by_the_database() {
    let conn = db();
    let first =
        preferences::request_export_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 1_000)
            .await
            .unwrap();

    let duplicate = conn.execute(
        "INSERT INTO identity_job(id, user_id, kind, status, requested_at, artifact, bytes, error) \
         VALUES('j2', 'u1', 'export', 'queued', 1_001, '', 0, '')",
        [],
    );
    assert!(
        duplicate.is_err(),
        "同一 user/kind 的第二条 queued 行必须被唯一索引拒绝"
    );

    // 完成第一条之后，历史 done 行可以有多条，且能再开一条新作业。
    preferences::claim_with(&wxlike_identity::sqlport::SqliteExec(&conn), 1_100)
        .await
        .unwrap()
        .expect("claim first");
    preferences::finish_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &first.id,
        "/tmp/one.zip",
        1,
        1_200,
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO identity_job(id, user_id, kind, status, requested_at, artifact, bytes, error) \
         VALUES('j3', 'u1', 'export', 'done', 1_250, '/tmp/two.zip', 1, '')",
        [],
    )
    .expect("done 行不受部分唯一索引约束");
    let fresh =
        preferences::request_export_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 1_300)
            .await
            .unwrap();
    assert_ne!(fresh.id, first.id);
}

#[tokio::test]
async fn migrate_prefers_a_running_job_over_a_newer_queued_duplicate() {
    let conn = db();
    conn.execute_batch("DROP INDEX idx_identity_job_one_open")
        .unwrap();
    insert_raw_job_at(&conn, "active", "export", "running", 1_000);
    insert_raw_job_at(&conn, "queued", "export", "queued", 2_000);

    wxlike_identity::migrate(&conn).expect("收敛重复开放行");

    let active: String = conn
        .query_row(
            "SELECT status FROM identity_job WHERE id = 'active'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(active, "running", "正在执行的工作不能被较新的排队行顶掉");
    let queued: String = conn
        .query_row(
            "SELECT status FROM identity_job WHERE id = 'queued'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(queued, "failed");
    assert!(
        preferences::claim_with(&wxlike_identity::sqlport::SqliteExec(&conn), 3_000)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn migrate_dedupes_legacy_open_jobs_before_creating_the_unique_index() {
    let conn = db();
    conn.execute_batch("DROP INDEX idx_identity_job_one_open")
        .unwrap();
    insert_raw_job_at(&conn, "old", "export", "queued", 1_000);
    insert_raw_job_at(&conn, "new", "export", "queued", 2_000);

    wxlike_identity::migrate(&conn).expect("旧库重复行要能被收敛后升级");

    let open: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM identity_job WHERE user_id = 'u1' AND kind = 'export' \
             AND status IN ('queued', 'running')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(open, 1, "每个 user/kind 只能留一条开放作业");
    let (status, error): (String, String) = conn
        .query_row(
            "SELECT status, error FROM identity_job WHERE id = 'old'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status, "failed");
    assert!(error.contains("superseded"), "{error}");
    let survivor: String = conn
        .query_row("SELECT id FROM identity_job WHERE id = 'new'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(survivor, "new", "保留最新请求的开放作业");

    // 索引已重建：再插重复行仍然失败；migrate 也可重入。
    assert!(conn
        .execute(
            "INSERT INTO identity_job(id, user_id, kind, status, requested_at) \
             VALUES('dup', 'u1', 'export', 'queued', 3_000)",
            [],
        )
        .is_err());
    wxlike_identity::migrate(&conn).expect("migrate 可重入");
}

#[tokio::test]
async fn well_known_values_still_round_trip() {
    let conn = db();
    let job =
        preferences::request_export_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 1_000)
            .await
            .unwrap();
    assert_eq!(job.kind, JobKind::Export);
    assert_eq!(job.status, JobStatus::Queued);
    preferences::claim_with(&wxlike_identity::sqlport::SqliteExec(&conn), 1_100)
        .await
        .unwrap()
        .expect("能领走");
    preferences::finish_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &job.id,
        "/tmp/a.zip",
        10,
        1_200,
    )
    .await
    .unwrap();
    let done = preferences::job_with(&wxlike_identity::sqlport::SqliteExec(&conn), &job.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.status, JobStatus::Done);
    assert_eq!(done.artifact, "/tmp/a.zip");

    let del =
        preferences::request_delete_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u2", 1_300)
            .await
            .unwrap();
    assert_eq!(del.kind, JobKind::Delete);
    assert_eq!(
        preferences::job_with(&wxlike_identity::sqlport::SqliteExec(&conn), &del.id)
            .await
            .unwrap()
            .unwrap()
            .kind,
        JobKind::Delete
    );
}

#[tokio::test]
async fn same_key_update_advances_seq_and_reaches_another_device() {
    let conn = db();
    let mut first = std::collections::BTreeMap::new();
    first.insert("notify.dm".to_string(), "off".to_string());
    preferences::patch(&conn, "u1", &first, "dev-a", 1_000)
        .await
        .unwrap();
    let cursor = preferences::head_seq_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1")
        .await
        .unwrap();

    let mut second = std::collections::BTreeMap::new();
    second.insert("notify.dm".to_string(), "on".to_string());
    preferences::patch(&conn, "u1", &second, "dev-b", 2_000)
        .await
        .unwrap();
    let new_head = preferences::head_seq_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1")
        .await
        .unwrap();
    assert!(new_head > cursor, "同 key 更新必须推进 seq");

    let rows = preferences::since_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u1",
        cursor,
        10,
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "另一台设备应看到这次更新: {rows:?}");
    assert_eq!(rows[0].key, "notify.dm");
    assert_eq!(rows[0].value, "on");
    assert_eq!(rows[0].device_id, "dev-b");
    assert_eq!(rows[0].seq, new_head);

    // 临时分配行不能留在偏好表里。
    let leftovers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = 'u1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leftovers, 1);
}

#[tokio::test]
async fn head_seq_reports_a_broken_database_instead_of_zero() {
    let conn = db();
    // 正常的空账号：0 是真答案
    assert_eq!(
        preferences::head_seq_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1")
            .await
            .unwrap(),
        0
    );

    // 表没了：旧实现 .unwrap_or(0) 与"没有偏好"完全同形，客户端会把游标
    // 重置到 0 并静默漏掉之后所有增量
    conn.execute("DROP TABLE identity_pref", []).unwrap();
    let err = preferences::head_seq_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1")
        .await
        .expect_err("读库失败必须报错");
    assert!(
        matches!(err, wxlike_identity::IdError::Db(_)),
        "应当是库错误而不是编造的状态：{err:?}"
    );
}

#[tokio::test]
async fn patch_and_read_survive_a_head_seq_failure() {
    // 写路径本来就会传播 `?`；这里守的是"写进去的值立刻读得出来"，
    // 让 GET /api/preferences 的 head_seq 有真实游标可用。
    let conn = db();
    let mut patch = std::collections::BTreeMap::new();
    patch.insert("notify.dm".to_string(), "off".to_string());
    preferences::patch(&conn, "u1", &patch, "dev-a", 1_000)
        .await
        .unwrap();
    assert_eq!(
        preferences::head_seq_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1")
            .await
            .unwrap(),
        1
    );
    assert!(
        !preferences::get_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1")
            .await
            .unwrap()
            .get_bool("notify.dm", true),
        "关掉的开关不能被读成开"
    );
}

#[path = "common/pg.rs"]
mod pg;

/// #684 3B-2b：偏好导出作业在真实 PostgreSQL 上的状态机 parity（排队→取消），
/// 并经 `job_with` 读回 `kind`，覆盖 PG 上的作业行读写与枚举解析。
#[tokio::test]
async fn postgres_preferences_job_lifecycle_and_kind_roundtrip() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-jobs");
            pg::seed_user(exec, &user, 1_000).await;
            let job = preferences::request_export_with(exec, &user, 1_100)
                .await
                .expect("export job on pg");
            assert!(matches!(job.status, JobStatus::Queued));
            let fetched = preferences::job_with(exec, &job.id)
                .await
                .expect("job row")
                .expect("job exists");
            assert_eq!(fetched.kind, JobKind::Export);
            let cancelled = preferences::cancel_with(exec, &job.id, &user, 1_200)
                .await
                .expect("cancel on pg");
            assert!(matches!(cancelled.status, JobStatus::Cancelled));
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}
