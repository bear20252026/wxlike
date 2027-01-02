//! 导入落地与回滚共用的对象/引用 SQL 辅助：恢复行发布、撤销落地、无主游标与对象判定。

use super::*;

use sqlx::Row;

use crate::access::{add_ref_conn, object_by_id_conn, remove_ref_conn, RefSpec};
use crate::db::now_ms;
use crate::error::Result;
use crate::model::{Audience, Purpose, RefType};

/// Publish the metadata half of one restored entry. Runs inside the caller's
/// transaction so the object row, its retention ref, the synthetic file row
/// and the per-entry cursor commit (or roll back) together. Historical object
/// ids are kept verbatim; a live `ready` row is left completely untouched
/// (that is the dedup path), while a row previously *deleted by a rollback of
/// this same backup* is revived — otherwise re-importing after a rollback
/// would publish a `ready` cursor over soft-deleted garbage.
pub(super) async fn restored_object_conn(
    c: &mut sqlx::PgConnection,
    user_id: &str,
    backup_id: &str,
    entry: &BackupEntry,
    now: i64,
) -> Result<()> {
    let file_id = format!("restore_{backup_id}_{}", entry.index);
    let name = if entry.name.is_empty() {
        format!("restored-{}", entry.index)
    } else {
        entry.name.clone()
    };
    sqlx::query(
        "INSERT INTO media.media_object
            (object_id, owner, size, digest, mime, status, access_epoch, created_at)
         VALUES ($1, $2, $3, $1, $4, 'ready', 0, $5)
         ON CONFLICT(object_id) DO UPDATE
             SET owner = excluded.owner, size = excluded.size, mime = excluded.mime,
                 status = 'ready', deleted_at = NULL
             WHERE media.media_object.status = 'deleted'",
    )
    .bind(&entry.object_id)
    .bind(user_id)
    .bind(entry.size as i64)
    .bind(entry.mime.clone())
    .bind(now)
    .execute(&mut *c)
    .await?;
    let audience = Audience::User {
        id: user_id.to_string(),
    };
    let spec = RefSpec {
        ref_type: RefType::File,
        ext_id: &file_id,
        owner: user_id,
        audience: &audience,
        purpose: Purpose::File,
    };
    add_ref_conn(&mut *c, &entry.object_id, &spec, now).await?;
    sqlx::query(
        "INSERT INTO media.media_file
            (file_id, object_id, owner, name, folder, category, size, created_at, updated_at)
         VALUES ($1, $2, $3, $4, '', $5, $6, $7, $7) ON CONFLICT DO NOTHING",
    )
    .bind(file_id)
    .bind(&entry.object_id)
    .bind(user_id)
    .bind(name)
    .bind(entry.category.clone())
    .bind(entry.size as i64)
    .bind(now)
    .execute(&mut *c)
    .await?;
    Ok(())
}

/// Undo the per-entry metadata half of a rollback: for every landed entry,
/// drop the synthetic restore ref + file row and reset the `imported` cursor.
/// Runs inside the caller's transaction. Returns the object ids touched (for
/// the caller's ref-counted GC), the ids of entries whose cursor never
/// advanced but whose bytes may have survived a crash (checked unclaimed here,
/// freed after commit) and how many file rows were removed.
pub(super) async fn undo_landed_entries(
    tx: &mut sqlx::PgConnection,
    user_id: &str,
    backup_id: &str,
) -> Result<(Vec<String>, Vec<String>, u32)> {
    let landed: Vec<(i64, String)> = sqlx::query(
        "SELECT entry_idx, object_id FROM media.media_backup_entry
         WHERE backup_id = $1 AND imported = 1 ORDER BY entry_idx",
    )
    .bind(backup_id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|row| (row.get(0), row.get(1)))
    .collect();
    let mut removed_files = 0u32;
    let now = now_ms();
    for (index, object_id) in &landed {
        let file_id = format!("restore_{backup_id}_{index}");
        remove_ref_conn(&mut *tx, object_id, RefType::File, &file_id, now).await?;
        let deleted = sqlx::query("DELETE FROM media.media_file WHERE file_id = $1 AND owner = $2")
            .bind(file_id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        removed_files += deleted.rows_affected() as u32;
        sqlx::query(
            "UPDATE media.media_backup_entry SET imported = 0
             WHERE backup_id = $1 AND entry_idx = $2",
        )
        .bind(backup_id)
        .bind(index)
        .execute(&mut *tx)
        .await?;
    }
    let orphaned = unclaimed_uncursored_entries(&mut *tx, backup_id, now).await?;
    Ok((
        landed.into_iter().map(|(_, id)| id).collect(),
        orphaned,
        removed_files,
    ))
}

/// Entries of this backup whose import cursor never moved. A crash between the
/// store publish and the cursor transaction leaves their bytes on the platter
/// with nothing in the metadata plane pointing at them — but only ids that are
/// genuinely unclaimed may be freed, so content the local library already owns
/// (a dedup hit, another user's object, a still-live ref or share) is left
/// alone. Decided inside the write transaction, next to the cursor reset.
async fn unclaimed_uncursored_entries(
    tx: &mut sqlx::PgConnection,
    backup_id: &str,
    now: i64,
) -> Result<Vec<String>> {
    let pending: Vec<String> = sqlx::query(
        "SELECT object_id FROM media.media_backup_entry
         WHERE backup_id = $1 AND imported = 0 ORDER BY entry_idx",
    )
    .bind(backup_id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|row| row.get(0))
    .collect();
    let mut orphaned = Vec::new();
    for object_id in pending {
        if object_is_unclaimed(&mut *tx, &object_id, now).await? {
            orphaned.push(object_id);
        }
    }
    Ok(orphaned)
}

/// Nothing — not this restore, not the rest of the library — owns this content
/// address: no `media_object` row (live or soft-deleted), no retention ref, no
/// file row, no unexpired share.
async fn object_is_unclaimed(
    c: &mut sqlx::PgConnection,
    object_id: &str,
    now: i64,
) -> Result<bool> {
    if object_by_id_conn(&mut *c, object_id).await?.is_some() {
        return Ok(false);
    }
    let live_refs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM media.media_ref WHERE object_id = $1 AND deleted_at IS NULL",
    )
    .bind(object_id)
    .fetch_one(&mut *c)
    .await?;
    let live_files: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM media.media_file WHERE object_id = $1")
            .bind(object_id)
            .fetch_one(&mut *c)
            .await?;
    let live_shares: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM media.media_share
         WHERE object_id = $1 AND revoked_at IS NULL AND expires_at > $2",
    )
    .bind(object_id)
    .bind(now)
    .fetch_one(&mut *c)
    .await?;
    Ok(live_refs + live_files + live_shares == 0)
}
