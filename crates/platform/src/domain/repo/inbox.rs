//! **仓储层**（`inbox`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::domain::inbox::Notification;
use crate::error::Result;
use crate::storage::StorageConnection;
use crate::storage::params;

/// 事务内插入一条通知所需的全部字段。
pub(in crate::domain) struct NotificationInput<'a> {
    pub user_id: &'a str,
    pub kind: &'a str,
    pub actor: &'a str,
    pub target_kind: &'a str,
    pub target_id: &'a str,
    pub text: &'a str,
    pub dedupe: &'a str,
    pub now: i64,
}

/// 事务内插入一条通知。空 `dedupe` = 不参与去重（如每条评论各一条）。
pub(in crate::domain) async fn notify(
    conn: &StorageConnection,
    input: &NotificationInput<'_>,
) -> Result<()> {
    let NotificationInput { user_id, kind, actor, target_kind, target_id, text, dedupe, now } =
        *input;
    if user_id == actor {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO notifications(id, user_id, kind, actor, target_kind, target_id, text,
                                   dedupe_key, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(user_id, dedupe_key) WHERE dedupe_key <> '' DO NOTHING",
        params![
            crate::auth::random_hex(8),
            user_id,
            kind,
            actor,
            target_kind,
            target_id,
            text,
            dedupe,
            now
        ],
    ).await?;
    Ok(())
}

/// 通知分页（按 `seq` 倒序）。
pub(in crate::domain) async fn page(
    conn: &StorageConnection,
    user: &str,
    before: i64,
    limit: i64,
) -> Result<Vec<Notification>> {
    let stmt = conn.prepare(
        "SELECT seq, id, kind, actor, target_kind, target_id, text, created_at, read_at
         FROM notifications WHERE user_id = ?1 AND seq < ?2
         ORDER BY seq DESC LIMIT ?3",
    )?;
    let it = stmt.query_map(params![user, before, limit], |r| {
        Ok(Notification {
            seq: r.get(0)?,
            id: r.get(1)?,
            kind: r.get(2)?,
            actor: r.get(3)?,
            target_kind: r.get(4)?,
            target_id: r.get(5)?,
            text: r.get(6)?,
            created_at: r.get(7)?,
            read: r.get::<_, Option<i64>>(8)?.is_some(),
        })
    }).await?;
    it.collect::<std::result::Result<Vec<_>, _>>()
}

pub(in crate::domain) async fn unread(conn: &StorageConnection, user: &str) -> Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM notifications WHERE user_id = ?1 AND read_at IS NULL",
        params![user],
        |r| r.get(0),
    ).await
}

pub(in crate::domain) async fn mark_up_to(
    conn: &StorageConnection,
    user: &str,
    up_to: i64,
    now: i64,
) -> Result<usize> {
    conn.execute(
        "UPDATE notifications SET read_at = ?1
         WHERE user_id = ?2 AND seq <= ?3 AND read_at IS NULL",
        params![now, user, up_to],
    ).await
}

pub(in crate::domain) async fn mark_id(
    conn: &StorageConnection,
    user: &str,
    id: &str,
    now: i64,
) -> Result<usize> {
    conn.execute(
        "UPDATE notifications SET read_at = ?1
         WHERE user_id = ?2 AND id = ?3 AND read_at IS NULL",
        params![now, user, id],
    ).await
}

#[cfg(test)]
mod pg_tests {
    use super::{mark_id, notify, page, NotificationInput};
    use crate::storage::{PostgresPool, StorageConnection};
    use std::sync::Arc;

    #[tokio::test]
    async fn postgres_notify_dedupes_and_marks_read() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = Arc::new(PostgresPool::open(&url).expect("postgres pool"));
        sqlx::query("DELETE FROM notifications WHERE user_id = 'pgbe-inbox'")
            .execute(pg.pool())
            .await
            .expect("cleanup");

        let conn = StorageConnection::Postgres(Arc::clone(&pg));
        notify(
            &conn,
            &NotificationInput {
                user_id: "pgbe-inbox",
                kind: "mention",
                actor: "pgbe-actor",
                target_kind: "thread",
                target_id: "t1",
                text: "hello",
                dedupe: "d1",
                now: 10,
            },
        )
        .await.expect("notify");
        notify(
            &conn,
            &NotificationInput {
                user_id: "pgbe-inbox",
                kind: "mention",
                actor: "pgbe-actor",
                target_kind: "thread",
                target_id: "t1",
                text: "hello",
                dedupe: "d1",
                now: 11,
            },
        )
        .await.expect("dedupe");
        let rows = page(&conn, "pgbe-inbox", i64::MAX, 10).await.expect("page");
        assert_eq!(rows.len(), 1, "dedupe key suppresses the second notify");
        assert_eq!(mark_id(&conn, "pgbe-inbox", &rows[0].id, 12).await.expect("mark"), 1);

        sqlx::query("DELETE FROM notifications WHERE user_id = 'pgbe-inbox'")
            .execute(pg.pool())
            .await
            .expect("cleanup end");
    }
}
