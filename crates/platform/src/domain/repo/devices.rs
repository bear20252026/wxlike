//! **仓储层**（`devices`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::domain::devices::DeviceRow;
use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

pub(in crate::domain) fn token(
    conn: &StorageConnection<'_>,
    user_id: &str,
    platform: &str,
) -> Result<Option<String>> {
    conn.query_row(
        "SELECT device_token FROM devices WHERE user_id = ?1 AND platform = ?2",
        params![user_id, platform],
        |r| r.get::<_, String>(0),
    )
    .optional()
}

/// 注册同时返回旧 token（`Some` = 替换了已有行），调用方据此给出 replaced。
pub(in crate::domain) fn register(
    conn: &StorageConnection<'_>,
    user_id: &str,
    platform: &str,
    device_token: &str,
    now: i64,
) -> Result<Option<String>> {
    let existing = token(conn, user_id, platform)?;
    conn.execute(
        "INSERT INTO devices(user_id, platform, device_token, last_seen)
         VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(user_id, platform) DO UPDATE SET
           device_token = excluded.device_token,
           last_seen = excluded.last_seen",
        params![user_id, platform, device_token, now],
    )?;
    Ok(existing)
}

pub(in crate::domain) fn list(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<DeviceRow>> {
    let stmt = conn.prepare(
        "SELECT platform, device_token, last_seen FROM devices
          WHERE user_id = ?1 ORDER BY last_seen DESC",
    )?;
    let rows = stmt.query_map(params![user_id], |r| {
        Ok(DeviceRow {
            platform: r.get(0)?,
            device_token: r.get(1)?,
            last_seen: r.get(2)?,
        })
    })?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

/// 删除某用户在某平台上的推送注册行（远程下线的推送侧清理）。
/// 返回删除行数；调用方按 `(user_id, platform)` 作用域，跨用户删不到。
pub(in crate::domain) fn delete(
    conn: &StorageConnection<'_>,
    user_id: &str,
    platform: &str,
) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM devices WHERE user_id = ?1 AND platform = ?2",
        params![user_id, platform],
    )?)
}
