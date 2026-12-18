//! **仓储层**（`keys`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageDialect};


pub(in crate::domain) fn upsert_bundle(
    c: &StorageConnection<'_>,
    user: &str,
    identity: &str,
    identity_signing: &str,
    signature: &str,
    otks: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO prekey_bundles(user_id, identity, identity_signing, signature, otks, updated_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(user_id) DO UPDATE SET
           identity = excluded.identity,
           identity_signing = excluded.identity_signing,
           signature = excluded.signature,
           otks = excluded.otks,
           updated_at = excluded.updated_at",
        params![user, identity, identity_signing, signature, otks, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn shares_group(c: &StorageConnection<'_>, a: &str, b: &str) -> Result<bool> {
    // 必须排除已解散群（issue #634 P1-6）：解散是软删除（group_meta.dissolved_at），
    // group_members 行仍在，旧 SQL 会让前成员在群解散后继续认领对方 OTK。
    // LEFT JOIN + COALESCE 兼容迁移前缺少 group_meta 行的老群（视为未解散）。
    let shares: Option<i64> = c
        .query_row(
            "SELECT 1 FROM group_members a
                JOIN group_members b ON a.group_id = b.group_id
                LEFT JOIN group_meta g ON g.group_id = a.group_id
             WHERE a.user_id = ?1 AND b.user_id = ?2
               AND COALESCE(g.dissolved_at, 0) = 0 LIMIT 1",
            params![a, b],
            |r| r.get(0),
        )
        .optional()?;
    Ok(shares.is_some())
}

pub(in crate::domain) fn identity_for(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Option<String>> {
    c.query_row(
        "SELECT identity FROM prekey_bundles WHERE user_id = ?1",
        params![user],
        |r| r.get(0),
    )
    .optional()
}

pub(in crate::domain) struct BundleRow {
    pub(crate) identity: String,
    pub(crate) identity_signing: String,
    pub(crate) signature: String,
    pub(crate) otks: String,
}

pub(in crate::domain) fn bundle_row(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Option<BundleRow>> {
    c.query_row(
        "SELECT identity, identity_signing, signature, otks FROM prekey_bundles WHERE user_id = ?1",
        params![user],
        |r| {
            Ok(BundleRow {
                identity: r.get(0)?,
                identity_signing: r.get(1)?,
                signature: r.get(2)?,
                otks: r.get(3)?,
            })
        },
    )
    .optional()
}

/// 认领专用的读行：必须在 [`crate::db::Db::with_tx`] 事务内调用。
///
/// PostgreSQL 下 `SELECT ... FOR UPDATE` 对目标行加行锁，并发认领在同一行上
/// 串行化：后到的事务等前者提交后读到最新 `otks` 再弹一个，同一把 OTK 不会
/// 发给两个调用方（issue #634 P0-3）。SQLite 没有 `FOR UPDATE` 方言，且
/// `with_tx` 已用互斥锁把整个读-弹-写临界区串行化，用普通 SELECT 即可。
pub(in crate::domain) fn claim_bundle_row(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Option<BundleRow>> {
    let sql = match c.dialect() {
        StorageDialect::Postgres => {
            "SELECT identity, identity_signing, signature, otks FROM prekey_bundles \
             WHERE user_id = ?1 FOR UPDATE"
        }
        StorageDialect::Sqlite => {
            "SELECT identity, identity_signing, signature, otks FROM prekey_bundles WHERE user_id = ?1"
        }
    };
    c.query_row(sql, params![user], |r| {
        Ok(BundleRow {
            identity: r.get(0)?,
            identity_signing: r.get(1)?,
            signature: r.get(2)?,
            otks: r.get(3)?,
        })
    })
    .optional()
}

pub(in crate::domain) fn update_otks(
    c: &StorageConnection<'_>,
    user: &str,
    otks: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "UPDATE prekey_bundles SET otks = ?1, updated_at = ?2 WHERE user_id = ?3",
        params![otks, now, user],
    )?;
    Ok(())
}
