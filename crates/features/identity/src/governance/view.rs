//! G02-09 管理端用户元数据视图（`AdminUserView`）。
//!
//! **白名单投影**：只返回 [`METADATA_FIELDS`] 里的字段，与 admin 共享
//! [`wxlike_core::privacy::METADATA_FIELDS`] 这一份定义。结构体上根本没有"消息正文"字段——
//! 从源头就不给，比 admin 侧 `project()` 再丢一遍更早一层（双保险的第一层）。
//!
//! 跨域计数（群数/举报数）经 [`UserMetadataPort`] 注入：identity 不直接读
//! relations / 平台 reports 表。测试与未装配场景可用 [`NoCounts`]（计 0）。
use async_trait::async_trait;

use serde::Serialize;

use super::{check_target, user::user_state_with, UserMetadataPort};
use crate::sqlport::{ColKind, SqlExec, SqlParam, SqlValue};
use crate::Result;

pub use wxlike_core::privacy::METADATA_FIELDS;

/// 管理端设备视图。只含设备元数据；**不含** `identity_key`（设备身份公钥的
/// 配对私钥材料），也不含任何消息正文。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AdminDeviceView {
    pub device_id: String,
    pub user_id: String,
    pub platform: String,
    pub label: String,
    pub os_version: String,
    pub app_version: String,
    pub trust: String,
    pub created_at: i64,
    pub last_seen: i64,
    pub revoked_at: Option<i64>,
}

/// 管理端用户视图。**只有元数据**：没有任何消息正文/密文/会话密钥字段。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AdminUserView {
    pub user_id: String,
    pub display_name: String,
    pub state: String,
    pub created_at: i64,
    pub last_seen_ms: i64,
    pub device_count: i64,
    pub group_count: i64,
    pub report_count: i64,
    pub suspended_until_ms: Option<i64>,
    pub labels: Vec<String>,
}

/// 未装配跨域计数时的占位实现（计 0）。生产装配由 G00 注入真实端口。
pub struct NoCounts;

#[async_trait]
impl UserMetadataPort for NoCounts {
    async fn group_count(&self, _user_id: &str) -> Result<i64> {
        Ok(0)
    }
    async fn report_count(&self, _user_id: &str) -> Result<i64> {
        Ok(0)
    }
}

/// 端口版管理视图：鉴权、治理状态、平台 Profile、会话活跃、设备数、标签。
pub async fn user_view_with<E: SqlExec + ?Sized>(
    exec: &E,
    operator_token: &str,
    user_id: &str,
    counts: &dyn UserMetadataPort,
    now: i64,
) -> Result<AdminUserView> {
    super::authenticate_operator_with(exec, operator_token, now).await?;
    let target = check_target(user_id)?;
    super::require_user_with(exec, &target).await?;

    let state = user_state_with(exec, &target, now).await?;
    let until_ms = read_until(exec, &target).await?;
    // 到期未结算：对外不展示一个已经失效的封禁期限。
    let until_ms = if state == super::UserState::Expired {
        None
    } else {
        until_ms
    };

    let (display_name, created_at) = profile_of_with(exec, &target).await?;
    let last_seen_ms = last_seen_with(exec, &target).await?;
    let device_count = crate::device::active_count_with(exec, &target).await?;
    let labels = labels_of_with(exec, &target).await?;

    Ok(AdminUserView {
        user_id: target.clone(),
        display_name,
        state: state.as_str().to_string(),
        created_at,
        last_seen_ms,
        device_count,
        group_count: counts.group_count(&target).await?,
        report_count: counts.report_count(&target).await?,
        suspended_until_ms: until_ms,
        labels,
    })
}

/// 设备当前状态视图。管理端危险操作预览与复读共用这一条路径：服务端重新
/// 读库，客户端不能自带状态。鉴权与用户视图同口径（Admin audience）。
pub async fn device_view_with<E: SqlExec + ?Sized>(
    exec: &E,
    operator_token: &str,
    device_id: &str,
    now: i64,
) -> Result<AdminDeviceView> {
    super::authenticate_operator_with(exec, operator_token, now).await?;
    let target = check_target(device_id)?;
    let row = crate::device::get_with(exec, &target)
        .await?
        .ok_or(crate::IdError::NotFound("device"))?;
    Ok(AdminDeviceView {
        device_id: row.device_id,
        user_id: row.user_id,
        platform: row.platform,
        label: row.label,
        os_version: row.os_version,
        app_version: row.app_version,
        trust: row.trust.as_str().to_string(),
        created_at: row.created_at,
        last_seen: row.last_seen,
        revoked_at: row.revoked_at,
    })
}

async fn read_until<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<Option<i64>> {
    let Some(row) = exec
        .query(
            "SELECT suspended_until_ms FROM identity_user_governance WHERE user_id = ?1",
            &[SqlParam::Text(user_id.to_string())],
            &[ColKind::OptInt],
        )
        .await?
    else {
        return Ok(None);
    };
    match row.into_iter().next() {
        Some(SqlValue::Int(v)) => Ok(Some(v)),
        Some(SqlValue::Null) => Ok(None),
        _ => Err(crate::IdError::Corrupt("governance until column")),
    }
}

async fn last_seen_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<i64> {
    let Some(row) = exec
        .query(
            "SELECT COALESCE(MAX(last_seen), 0) FROM sessions WHERE user_id = ?1",
            &[SqlParam::Text(user_id.to_string())],
            &[ColKind::Int],
        )
        .await?
    else {
        return Ok(0);
    };
    match row.into_iter().next() {
        Some(SqlValue::Int(v)) => Ok(v),
        _ => Err(crate::IdError::Corrupt("session last_seen column")),
    }
}

/// 读平台 users 表的展示名与注册时间（只读；无表/无行回落空名/0）。
async fn profile_of_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<(String, i64)> {
    if !exec.table_exists("users").await? {
        return Ok((String::new(), 0));
    }
    let Some(row) = exec
        .query(
            "SELECT name, created_at FROM users WHERE id = ?1",
            &[SqlParam::Text(user_id.to_string())],
            &[ColKind::Text, ColKind::Int],
        )
        .await?
    else {
        return Ok((String::new(), 0));
    };
    let mut it = row.into_iter();
    let name = match it.next() {
        Some(SqlValue::Text(v)) => v,
        _ => return Err(crate::IdError::Corrupt("user name column")),
    };
    let created_at = match it.next() {
        Some(SqlValue::Int(v)) => v,
        _ => return Err(crate::IdError::Corrupt("user created_at column")),
    };
    Ok((name, created_at))
}

async fn labels_of_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<Vec<String>> {
    let rows = exec.query_many(
        "SELECT label FROM identity_governance_label WHERE user_id = ?1 ORDER BY created_at ASC",
        &[SqlParam::Text(user_id.to_string())],
        &[ColKind::Text],
    ).await?;
    rows.into_iter()
        .map(|row| match row.into_iter().next() {
            Some(SqlValue::Text(v)) => Ok(v),
            _ => Err(crate::IdError::Corrupt("governance label column")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlport::SqliteExec;
    use crate::testing::db;
    use crate::{device::Registration, Audience, IdError};
    use rusqlite::Connection;

    struct FixedCounts;
    #[async_trait]
    impl UserMetadataPort for FixedCounts {
        async fn group_count(&self, _user_id: &str) -> Result<i64> {
            Ok(3)
        }
        async fn report_count(&self, _user_id: &str) -> Result<i64> {
            Ok(2)
        }
    }

    async fn admin_token(conn: &Connection) -> String {
        let reg = Registration {
            platform: "desktop".into(),
            ..Default::default()
        };
        crate::device::register_with(
            &crate::sqlport::SqliteExec(conn),
            "ops",
            "dev-ops00001",
            &reg,
            1_000,
        )
        .await
        .unwrap();
        crate::session::open_default(conn, "ops", "dev-ops00001", Audience::Admin, "", 1_000)
            .await
            .unwrap()
            .access_token
    }

    #[tokio::test]
    async fn view_serializes_exactly_the_whitelist() {
        let conn = db();
        let token = admin_token(&conn).await;
        let view = user_view_with(
            &crate::sqlport::SqliteExec(&conn),
            &token,
            "u1",
            &FixedCounts,
            1_000,
        )
        .await
        .unwrap();
        let value = serde_json::to_value(&view).unwrap();
        let obj = value.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(|s| s.as_str()).collect();
        keys.sort_unstable();
        let mut want: Vec<&str> = METADATA_FIELDS.to_vec();
        want.sort_unstable();
        assert_eq!(keys, want, "视图字段必须与白名单逐字一致");
        assert_eq!(view.group_count, 3);
        assert_eq!(view.report_count, 2);
    }

    #[tokio::test]
    async fn view_never_carries_message_content() {
        let conn = db();
        let token = admin_token(&conn).await;
        // 即便库里别处有正文，视图结构体也没有承载它的字段。
        let view = user_view_with(
            &crate::sqlport::SqliteExec(&conn),
            &token,
            "u1",
            &NoCounts,
            1_000,
        )
        .await
        .unwrap();
        let text = serde_json::to_string(&view).unwrap();
        for field in ["message", "ciphertext", "session_key", "content", "body"] {
            assert!(
                !text.contains(field),
                "视图出现正文相关字段 {field}: {text}"
            );
        }
    }

    #[tokio::test]
    async fn device_view_never_carries_the_identity_key() {
        let conn = db();
        let token = admin_token(&conn).await;
        let view = device_view_with(&SqliteExec(&conn), &token, "dev-ops00001", 1_000)
            .await
            .unwrap();
        assert_eq!(view.user_id, "ops");
        let text = serde_json::to_string(&view).unwrap();
        assert!(
            !text.contains("identity_key") && !text.contains("key-"),
            "设备视图不能带身份密钥材料: {text}"
        );
    }

    #[tokio::test]
    async fn user_token_cannot_read_admin_view() {
        let conn = db();
        let reg = Registration {
            platform: "android".into(),
            ..Default::default()
        };
        crate::device::register_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "dev-aaaa1111",
            &reg,
            1_000,
        )
        .await
        .unwrap();
        let user =
            crate::session::open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000)
                .await
                .unwrap();
        let err = user_view_with(
            &crate::sqlport::SqliteExec(&conn),
            &user.access_token,
            "u1",
            &NoCounts,
            1_100,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, IdError::Unauthorized(_)));
    }
}
