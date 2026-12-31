//! **仓储层**（`notification`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

pub(in crate::domain) async fn set(
    conn: &StorageConnection,
    user: &str,
    conv: &str,
    level: &str,
    keywords: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO notification_settings(user_id, conv_id, level, keywords)
         VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(user_id, conv_id) DO UPDATE SET
           level = excluded.level, keywords = excluded.keywords",
        params![user, conv, level, keywords],
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn get(
    conn: &StorageConnection,
    user: &str,
    conv: &str,
) -> Result<Option<(String, String)>> {
    conn
        .query_row(
            "SELECT level, keywords FROM notification_settings
             WHERE user_id = ?1 AND conv_id = ?2",
            params![user, conv],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .await.optional()
}

pub(in crate::domain) async fn list(
    conn: &StorageConnection,
    user: &str,
) -> Result<Vec<(String, String, String)>> {
    let stmt = conn.prepare(
        "SELECT conv_id, level, keywords FROM notification_settings
         WHERE user_id = ?1 ORDER BY conv_id",
    )?;
    let rows = stmt.query_map(params![user], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    }).await?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}
