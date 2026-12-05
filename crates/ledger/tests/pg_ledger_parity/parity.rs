use rusqlite::Connection;
use wxlike_ledger::{init_schema, SqliteLedgerRepo};

use crate::common::{nanos, run_script, setup_pg, teardown_pg};

#[test]
fn pg_ledger_sqlite_pg_parity() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG parity（本地无 PG）");
        return;
    };

    // ---- SQLite 临时文件库 ----
    let sqlite_path = std::env::temp_dir().join(format!(
        "wxlike_ledger_parity_{}_{}.db",
        std::process::id(),
        nanos()
    ));
    let conn = Connection::open(&sqlite_path).expect("open sqlite temp file");
    init_schema(&conn).expect("init sqlite schema");
    let sqlite_repo = SqliteLedgerRepo::new(&conn);
    let sqlite_snap = run_script(&sqlite_repo).expect("sqlite script");
    drop(conn);
    let _ = std::fs::remove_file(&sqlite_path);
    let _ = std::fs::remove_file(format!("{}.wal", sqlite_path.display()));
    let _ = std::fs::remove_file(format!("{}.shm", sqlite_path.display()));

    // ---- PG 临时 schema（真实 5432）----
    let (pg, schema) = setup_pg(&url);
    let version: String = pg
        .block_on(async {
            sqlx::query_scalar("select version()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("select version()");
    let db: String = pg
        .block_on(async {
            sqlx::query_scalar("select current_database()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("current_database()");
    let current_schema: String = pg
        .block_on(async {
            sqlx::query_scalar("select current_schema()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("current_schema()");
    eprintln!("PG 连接证据: version={version} db={db} schema={current_schema}");
    assert!(
        version.contains("PostgreSQL 19"),
        "必须连到 PG19，实际: {version}"
    );

    let pg_snap = run_script(&pg).expect("pg script");

    // ---- 逐字段 parity ----
    assert_eq!(sqlite_snap, pg_snap, "SQLite 与 PG 业务快照必须完全一致");

    // 关键语义的显式断言（不依赖快照对比也能证明口径）。
    let alice = sqlite_snap
        .balances
        .iter()
        .find(|(a, _, _, _)| a == "alice")
        .unwrap();
    assert_eq!(
        alice.1, 950_000,
        "alice 已入账余额 = 1,000,000 - 30,000 - 20,000"
    );
    assert_eq!(alice.2, 0, "捕获后无冻结");
    assert_eq!(alice.3, 950_000);
    assert!(sqlite_snap.conservation);
    assert!(sqlite_snap.verify_journals_ok);
    assert!(sqlite_snap.pay_bad_absent, "余额不足的分录不得落库");
    assert_eq!(sqlite_snap.insufficient_tag, "insufficient");
    assert_eq!(sqlite_snap.idem_conflict_tag, "idem_conflict");
    assert_eq!(sqlite_snap.hold_conflict_tag, "idem_conflict");
    assert_eq!(sqlite_snap.closing_conflict_tag, "closing_conflict");
    assert_eq!(sqlite_snap.closings.len(), 1);
    assert_eq!(
        sqlite_snap.closings[0].debits,
        sqlite_snap.closings[0].credits
    );
    assert_eq!(sqlite_snap.closings[0].balance_total, 0);

    teardown_pg(&pg, &schema);
}
