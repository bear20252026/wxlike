//! Startup DDL serialization across concurrent server nodes.
//!
//! Two independently opened pools run the same multi-statement idempotent DDL
//! script at the same time. Before `PostgresPool::execute_script` took a
//! transaction-scoped advisory lock, PostgreSQL deadlocked two concurrent
//! `CREATE TABLE/INDEX IF NOT EXISTS` runs (observed when a second server
//! instance started while the first was still ensuring its identity schema).
//! Env-gated like the other real-PG tests: no DSN -> early return.

use std::sync::{Arc, Barrier};

#[tokio::test]
async fn postgres_execute_script_serializes_concurrent_startup_ddl() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let pool_a = wxlike_platform::storage::PostgresPool::open(&url).expect("open pool A");
    let pool_b = wxlike_platform::storage::PostgresPool::open(&url).expect("open pool B");
    let ddl = "CREATE TABLE IF NOT EXISTS _wxlike_startup_ddl_lock_test (id bigint primary key);\n\
               CREATE INDEX IF NOT EXISTS _wxlike_startup_ddl_lock_test_idx ON _wxlike_startup_ddl_lock_test (id);";
    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = [pool_a, pool_b]
        .into_iter()
        .map(|pool| {
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                pool.execute_script(ddl)
                    .expect("concurrent DDL must succeed");
                pool.execute_script("DROP TABLE IF EXISTS _wxlike_startup_ddl_lock_test;")
                    .expect("cleanup");
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("DDL thread panicked");
    }
}
