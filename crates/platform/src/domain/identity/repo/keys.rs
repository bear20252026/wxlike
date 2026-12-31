//! **仓储层**（`keys`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageDialect};

pub(in crate::domain) async fn upsert_bundle(
    c: &StorageConnection,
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
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn shares_group(
    c: &StorageConnection,
    a: &str,
    b: &str,
) -> Result<bool> {
    // 群关系语义统一到 relations 规范层
    // [`wxlike_relations::group::shares_active_group_via`]（经 `RelExec` 端口，
    // SQLite/PG 同一份）：两边都必须是成员、排除已解散群（issue #634 P1-6，
    // 解散是软删除、group_members 行仍在）、LEFT JOIN 兼容迁移前缺少
    // group_meta 行的老群（视为未解散）、无共同群返回 false。这里只做
    // `RelExecAdapter` 适配与 `RelError → PlatformError` 映射；认领闸门
    // （self、双向 blocks、好友）仍在 `Platform::may_claim_keys_of`。
    let exec = crate::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::shares_active_group_via(&exec, a, b)
        .await
        .map_err(Into::into)
}

pub(in crate::domain) async fn identity_for(
    c: &StorageConnection,
    user: &str,
) -> Result<Option<String>> {
    c.query_row(
        "SELECT identity FROM prekey_bundles WHERE user_id = ?1",
        params![user],
        |r| r.get(0),
    )
    .await
    .optional()
}

pub(in crate::domain) struct BundleRow {
    pub(crate) identity: String,
    pub(crate) identity_signing: String,
    pub(crate) signature: String,
    pub(crate) otks: String,
}

pub(in crate::domain) async fn bundle_row(
    c: &StorageConnection,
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
    .await
    .optional()
}

/// 认领专用的读行：必须在 [`crate::db::Db::with_tx`] 事务内调用。
///
/// PostgreSQL 下 `SELECT ... FOR UPDATE` 对目标行加行锁，并发认领在同一行上
/// 串行化：后到的事务等前者提交后读到最新 `otks` 再弹一个，同一把 OTK 不会
/// 发给两个调用方（issue #634 P0-3）。SQLite 没有 `FOR UPDATE` 方言，且
/// `with_tx` 已用互斥锁把整个读-弹-写临界区串行化，用普通 SELECT 即可。
pub(in crate::domain) async fn claim_bundle_row(
    c: &StorageConnection,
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
    .await
    .optional()
}

pub(in crate::domain) async fn update_otks(
    c: &StorageConnection,
    user: &str,
    otks: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "UPDATE prekey_bundles SET otks = ?1, updated_at = ?2 WHERE user_id = ?3",
        params![otks, now, user],
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod pg_tests {
    use super::{bundle_row, claim_bundle_row, identity_for, update_otks, upsert_bundle};
    use crate::storage::{params, StorageConnection, StorageProfile};
    use crate::Db;

    const PREFIX: &str = "pgtest-key-";

    fn pg_db() -> Option<Db> {
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db"))
    }

    async fn cleanup(conn: &StorageConnection) {
        conn.execute(
            "DELETE FROM prekey_bundles WHERE user_id LIKE ?1",
            params![format!("{PREFIX}%")],
        )
        .await
        .expect("cleanup prekey_bundles");
    }

    /// 原生 PG 读写：prekey_bundles UPSERT 覆盖、事务内 `FOR UPDATE` 认领、
    /// OTK 回写与缺失用户返回 None。
    #[tokio::test]
    async fn postgres_keys_bundle_upsert_claim_for_update_and_otk_update() {
        let Some(db) = pg_db() else { return };
        let conn = db.acquire();
        cleanup(&conn).await;

        let user = format!("{PREFIX}u1");
        upsert_bundle(&conn, &user, "id-1", "sign-1", "sig-1", "otks-1", 100)
            .await
            .expect("upsert");
        assert_eq!(
            identity_for(&conn, &user).await.expect("id"),
            Some("id-1".to_string())
        );
        let row = bundle_row(&conn, &user).await.expect("row").expect("some");
        assert_eq!(row.identity, "id-1");
        assert_eq!(row.otks, "otks-1");

        // 重签：ON CONFLICT(user_id) DO UPDATE 覆盖全部字段。
        upsert_bundle(&conn, &user, "id-2", "sign-2", "sig-2", "otks-2", 200)
            .await
            .expect("upsert2");
        assert_eq!(
            identity_for(&conn, &user).await.expect("id2"),
            Some("id-2".to_string())
        );

        // 认领必须在事务内：PG 分支走 SELECT ... FOR UPDATE。
        let user_for_claim = user.clone();
        let claimed = db
            .with_tx(|c| async move { claim_bundle_row(&c, &user_for_claim).await })
            .await
            .expect("claim tx")
            .expect("claimed row");
        assert_eq!(claimed.identity, "id-2");

        update_otks(&conn, &user, "otks-3", 300)
            .await
            .expect("update otks");
        let row2 = bundle_row(&conn, &user).await.expect("row2").expect("some");
        assert_eq!(row2.otks, "otks-3");

        let missing = db
            .with_tx(|c| async move { claim_bundle_row(&c, "pgtest-key-missing").await })
            .await
            .expect("claim missing");
        assert!(missing.is_none());

        cleanup(&conn).await;
    }
}
