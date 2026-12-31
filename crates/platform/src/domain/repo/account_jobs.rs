//! **仓储层**（`account_jobs`）：账号导出作业生命周期的端口版。
//!
//! SQL 与状态规则在 identity `preferences` 的 `*_with` 函数里只有一份；这里只把
//! `StorageConnection` 适配成 `SqlExec`。注销申请仍走 `preferences::request_delete`
//! （它要撤销会话/刷新链/step-up，属于后续批次）。

use crate::error::Result;
use crate::storage::sql_port::StorageSqlExec;
use crate::storage::StorageConnection;
use wxlike_identity::preferences::{self, Job};

pub(in crate::domain) async fn request_export(
    conn: &StorageConnection,
    user_id: &str,
    now: i64,
) -> Result<Job> {
    Ok(preferences::request_export_with(
        &StorageSqlExec(conn),
        user_id,
        now,
    )
    .await?)
}

pub(in crate::domain) async fn request_delete(
    conn: &StorageConnection,
    user_id: &str,
    now: i64,
) -> Result<Job> {
    Ok(preferences::request_delete_with(
        &StorageSqlExec(conn),
        user_id,
        now,
    )
    .await?)
}

pub(in crate::domain) async fn job(conn: &StorageConnection, job_id: &str) -> Result<Option<Job>> {
    Ok(preferences::job_with(&StorageSqlExec(conn), job_id).await?)
}

pub(in crate::domain) async fn list(conn: &StorageConnection, user_id: &str) -> Result<Vec<Job>> {
    Ok(preferences::list_with(&StorageSqlExec(conn), user_id).await?)
}

pub(in crate::domain) async fn cancel(
    conn: &StorageConnection,
    job_id: &str,
    user_id: &str,
    now: i64,
) -> Result<Job> {
    Ok(preferences::cancel_with(
        &StorageSqlExec(conn),
        job_id,
        user_id,
        now,
    )
    .await?)
}

pub(in crate::domain) async fn claim(conn: &StorageConnection, now: i64) -> Result<Option<Job>> {
    Ok(preferences::claim_with(&StorageSqlExec(conn), now).await?)
}

pub(in crate::domain) async fn finish(
    conn: &StorageConnection,
    job_id: &str,
    artifact: &str,
    bytes: i64,
    now: i64,
) -> Result<()> {
    Ok(preferences::finish_with(
        &StorageSqlExec(conn),
        job_id,
        artifact,
        bytes,
        now,
    )
    .await?)
}

pub(in crate::domain) async fn fail(
    conn: &StorageConnection,
    job_id: &str,
    reason: &str,
    now: i64,
) -> Result<()> {
    Ok(preferences::fail_with(
        &StorageSqlExec(conn),
        job_id,
        reason,
        now,
    )
    .await?)
}

pub(in crate::domain) async fn redeem_link(
    conn: &StorageConnection,
    raw: &str,
    now: i64,
) -> Result<String> {
    Ok(preferences::redeem_link_with(
        &StorageSqlExec(conn),
        raw,
        now,
    )
    .await?)
}

pub(in crate::domain) async fn export_link(
    conn: &StorageConnection,
    job_id: &str,
    user_id: &str,
    now: i64,
) -> Result<String> {
    Ok(preferences::export_link_with(
        &StorageSqlExec(conn),
        job_id,
        user_id,
        now,
    )
    .await?)
}

#[cfg(test)]
mod pg_tests {
    use super::{cancel, job, list, request_delete, request_export};
    use crate::storage::{params, StorageProfile};
    use crate::Db;
    use wxlike_identity::preferences::JobStatus;

    #[tokio::test]
    async fn postgres_account_export_job_is_created_listed_and_cancelled() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let db = Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db");
        let user = "pg-acct-jobs";
        let conn = db.acquire();
        conn.execute("DELETE FROM identity_job WHERE user_id = ?1", params![user])
            .await.expect("clean jobs");
        drop(conn);

        let created = db
            .with_tx(|c| async move { request_export(&c, user, 1_000).await })
            .await.expect("request export");
        assert_eq!(created.status, JobStatus::Queued);
        let listed = db.with_tx(|c| async move { list(&c, user).await }).await.expect("list");
        assert_eq!(listed.len(), 1);
        let id_for_job = created.id.clone();
        let found = db.with_tx(|c| async move { job(&c, &id_for_job).await }).await.expect("job");
        assert_eq!(found.expect("row").id, created.id);
        let id_for_cancel = created.id.clone();
        let cancelled = db
            .with_tx(|c| async move { cancel(&c, &id_for_cancel, user, 1_100).await })
            .await.expect("cancel");
        assert_eq!(cancelled.status, JobStatus::Cancelled);
        let delete_job = db
            .with_tx(|c| async move { request_delete(&c, user, 1_200).await })
            .await.expect("request delete");
        assert_ne!(delete_job.id, created.id);
        assert!(matches!(
            delete_job.kind,
            wxlike_identity::preferences::JobKind::Delete
        ));
    }
}
