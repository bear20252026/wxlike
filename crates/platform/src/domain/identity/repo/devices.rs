//! **仓储层**（`devices`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::domain::identity::devices::DeviceRow;
use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

pub(in crate::domain) async fn token(
    conn: &StorageConnection,
    user_id: &str,
    platform: &str,
) -> Result<Option<String>> {
    conn.query_row(
        "SELECT device_token FROM devices WHERE user_id = ?1 AND platform = ?2",
        params![user_id, platform],
        |r| r.get::<_, String>(0),
    )
    .await
    .optional()
}

/// 注册同时返回旧 token（`Some` = 替换了已有行），调用方据此给出 replaced。
pub(in crate::domain) async fn register(
    conn: &StorageConnection,
    user_id: &str,
    platform: &str,
    device_token: &str,
    now: i64,
) -> Result<Option<String>> {
    let existing = token(conn, user_id, platform).await?;
    conn.execute(
        "INSERT INTO devices(user_id, platform, device_token, last_seen) VALUES(?1, ?2, ?3, ?4) ON CONFLICT(user_id, platform) DO UPDATE SET device_token = excluded.device_token, last_seen = excluded.last_seen",
        params![user_id, platform, device_token, now],
    ).await?;
    Ok(existing)
}

pub(in crate::domain) async fn list(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<DeviceRow>> {
    let stmt = conn.prepare(
        "SELECT platform, device_token, last_seen FROM devices WHERE user_id = ?1 ORDER BY last_seen DESC",
    )?;
    let rows = stmt
        .query_map(params![user_id], |r| {
            Ok(DeviceRow {
                platform: r.get(0)?,
                device_token: r.get(1)?,
                last_seen: r.get(2)?,
            })
        })
        .await?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

/// 删除某用户在某平台上的推送注册行（远程下线的推送侧清理）。
/// 返回删除行数；调用方按 `(user_id, platform)` 作用域，跨用户删不到。
pub(in crate::domain) async fn delete(
    conn: &StorageConnection,
    user_id: &str,
    platform: &str,
) -> Result<usize> {
    conn.execute(
        "DELETE FROM devices WHERE user_id = ?1 AND platform = ?2",
        params![user_id, platform],
    )
    .await
}

#[cfg(test)]
mod pg_tests {
    use super::{delete, list, register, token};
    use crate::storage::{params, StorageConnection, StorageProfile};
    use crate::Db;

    const PREFIX: &str = "pgtest-dev-";

    fn pg_db() -> Option<Db> {
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db"))
    }

    async fn cleanup(conn: &StorageConnection) {
        conn.execute(
            "DELETE FROM devices WHERE user_id LIKE ?1",
            params![format!("{PREFIX}%")],
        )
        .await
        .expect("cleanup devices");
    }

    /// 原生 PG 读写：UPSERT 冲突目标 (user_id, platform)、多平台并存、
    /// last_seen 排序与删除路径。SQLite 路径由既有单测覆盖，这里只跑 PG。
    #[tokio::test]
    async fn postgres_devices_register_list_upsert_and_delete() {
        let Some(db) = pg_db() else { return };
        let conn = db.acquire();
        cleanup(&conn).await;

        let user = format!("{PREFIX}u1");
        assert_eq!(
            register(&conn, &user, "android", "tok-a", 100)
                .await
                .expect("register"),
            None
        );
        assert_eq!(
            token(&conn, &user, "android")
                .await
                .expect("token")
                .as_deref(),
            Some("tok-a")
        );

        // 同 (user_id, platform) 重复注册走 ON CONFLICT DO UPDATE，返回旧 token。
        let old = register(&conn, &user, "android", "tok-b", 200)
            .await
            .expect("re-register");
        assert_eq!(old.as_deref(), Some("tok-a"));
        assert_eq!(
            token(&conn, &user, "android")
                .await
                .expect("token")
                .as_deref(),
            Some("tok-b")
        );

        register(&conn, &user, "ios", "tok-i", 150)
            .await
            .expect("register ios");
        let rows = list(&conn, &user).await.expect("list");
        assert_eq!(rows.len(), 2);
        // ORDER BY last_seen DESC：android(200) 在 ios(150) 前。
        assert_eq!(rows[0].platform, "android");
        assert_eq!(rows[0].device_token, "tok-b");
        assert_eq!(rows[1].platform, "ios");

        assert_eq!(delete(&conn, &user, "ios").await.expect("delete"), 1);
        assert!(token(&conn, &user, "ios").await.expect("token").is_none());
        assert_eq!(delete(&conn, &user, "ios").await.expect("delete again"), 0);

        cleanup(&conn).await;
    }
}
