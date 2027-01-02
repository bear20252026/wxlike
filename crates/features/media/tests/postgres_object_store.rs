//! PostgreSQL canonical object bytes integration test (`media.media_object_blob`).
//!
//! Env-gated by `WXLIKE_TEST_PG_URL`; CI `pg-integration` applies
//! `migrations/0009_media_object_blob.sql` via the root migration runner.
//! Test names start with `postgres_` so `ci/jobs/build/pg_platform_tests.sh`
//! auto-discovers this binary.

use std::io::Read as _;

use wxlike_media::{ids, ObjectStore as _, PgObjectStore};

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
}

#[tokio::test]
async fn postgres_object_store_bytes_are_shared_across_instances() {
    let Some(url) = pg_url() else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let instance_a = sqlx::PgPool::connect(&url).await.expect("pool a");
    let instance_b = sqlx::PgPool::connect(&url).await.expect("pool b");
    let scratch_a = tempfile::tempdir().expect("scratch a");
    let scratch_b = tempfile::tempdir().expect("scratch b");
    let store_a = PgObjectStore::from_pool(instance_a, scratch_a.path())
        .await
        .expect("store a");
    let store_b = PgObjectStore::from_pool(instance_b, scratch_b.path())
        .await
        .expect("store b");

    let payload = format!(
        "pg shared media object {} {}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let object_id = ids::sha256_hex(payload.as_bytes());
    assert_eq!(
        store_a
            .put_bytes(&object_id, payload.as_bytes())
            .await
            .expect("put"),
        payload.len() as u64
    );
    assert_eq!(
        store_b.size(&object_id).await.expect("size"),
        Some(payload.len() as u64)
    );

    // 第二个“实例”只有自己的 scratch 目录；字节必须来自共享 PG 行而不是
    // 第一个实例的节点目录（scratch_a 随后直接删除也不影响读取）。
    drop(store_a);
    std::fs::remove_dir_all(scratch_a.path()).expect("remove scratch a");

    let range = store_b
        .read_range(&object_id, 3, 6)
        .await
        .expect("read_range")
        .expect("object exists");
    assert_eq!(range, payload.as_bytes()[3..9].to_vec());

    let mut file = store_b
        .open(&object_id)
        .await
        .expect("open")
        .expect("object exists");
    let mut opened = Vec::new();
    file.read_to_end(&mut opened).expect("read open file");
    assert_eq!(opened, payload.as_bytes());

    // 幂等写入不会改变对象大小，删除后两边都不可见。
    assert_eq!(
        store_b
            .put_bytes(&object_id, payload.as_bytes())
            .await
            .expect("idempotent put"),
        payload.len() as u64
    );
    assert!(store_b.delete(&object_id).await.expect("delete"));
    assert_eq!(
        store_b.size(&object_id).await.expect("size after delete"),
        None
    );
    assert!(store_b
        .open(&object_id)
        .await
        .expect("open after delete")
        .is_none());
}
