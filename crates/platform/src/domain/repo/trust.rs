//! **仓储层**（`trust`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::domain::trust::QueuedItem;
use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

/// 入队一条审核项所需的全部字段。
pub(in crate::domain) struct ModerationEnqueueInput<'a> {
    pub id: &'a str,
    pub conv_id: &'a str,
    pub sender: &'a str,
    pub text: &'a str,
    pub labels: &'a str,
    pub decision: &'a str,
    pub now: i64,
}

pub(in crate::domain) async fn enqueue(
    conn: &StorageConnection,
    input: &ModerationEnqueueInput<'_>,
) -> Result<()> {
    let ModerationEnqueueInput { id, conv_id, sender, text, labels, decision, now } = *input;
    conn.execute(
        "INSERT INTO moderation_queue(id, conv_id, sender, text, labels, decision, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, conv_id, sender, text, labels, decision, now],
    )
    .await?;
    Ok(())
}

pub(in crate::domain) async fn queue(
    conn: &StorageConnection,
    limit: i64,
) -> Result<Vec<QueuedItem>> {
    let stmt = conn
        .prepare(
            "SELECT id, conv_id, sender, text, labels, created_at
             FROM moderation_queue ORDER BY created_at ASC LIMIT ?1",
        )
        ?;
    let rows = stmt
        .query_map(params![limit], item_from_row).await
        ?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(in crate::domain) async fn item(
    conn: &StorageConnection,
    id: &str,
) -> Result<Option<QueuedItem>> {
    conn.query_row(
        "SELECT id, conv_id, sender, text, labels, created_at
         FROM moderation_queue WHERE id = ?1",
        params![id],
        item_from_row,
    ).await
    
    .optional()
}

/// 放行与拒绝共用：返回被删行数，调用方据此决定是否审计。
pub(in crate::domain) async fn delete(conn: &StorageConnection, id: &str) -> Result<usize> {
    conn.execute("DELETE FROM moderation_queue WHERE id = ?1", params![id])
        .await
}

fn item_from_row(r: &crate::storage::StorageRow) -> Result<QueuedItem> {
    let labels: String = r.get(4)?;
    Ok(QueuedItem {
        id: r.get(0)?,
        conv_id: r.get(1)?,
        sender: r.get(2)?,
        text: r.get(3)?,
        labels: serde_json::from_str(&labels).unwrap_or_default(),
        created_at: r.get(5)?,
    })
}
