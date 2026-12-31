//! G02-06 协议同意记录（ConsentReceipt）。
//!
//! **勾选不是认证。** 这里只记录"谁在什么时候同意了哪个版本的哪份文件"，
//! 不签发任何会话；调用顺序必须是"先验证身份成功，再落回执"，否则等于让
//! 一次勾选变成登录。
//!
//! 回执按 `(user, doc, version)` 唯一：重复提交是幂等的（返回同一条），
//! 升级版本会产生新的一条，历史版本保留——这是"同意时间/版本"要能审计的前提。

use crate::{random_hex, IdError, Result};

/// 需要留痕的协议文件。
pub const DOCS: [&str; 3] = ["terms", "privacy", "community"];
/// 允许的用途：注册、登录、显式同意页。
pub const PURPOSES: [&str; 3] = ["signup", "login", "settings"];
/// 版本号最大长度。
pub const MAX_VERSION_CHARS: usize = 32;
/// 语言标记最大长度。
pub const MAX_LOCALE_CHARS: usize = 16;
/// 回执 id 的随机字节数。
pub const RECEIPT_ID_BYTES: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsentReceipt {
    pub id: String,
    pub user_id: String,
    pub doc: String,
    pub version: String,
    pub purpose: String,
    pub locale: String,
    pub agreed_at: i64,
}

fn validate(doc: &str, purpose: &str, version: &str, locale: &str) -> Result<()> {
    if !DOCS.contains(&doc) {
        return Err(IdError::BadInput("doc"));
    }
    if !PURPOSES.contains(&purpose) {
        return Err(IdError::BadInput("purpose"));
    }
    if version.is_empty() || version.chars().count() > MAX_VERSION_CHARS {
        return Err(IdError::BadInput("version"));
    }
    if version.chars().any(|c| !(c.is_ascii_digit() || c == '.')) {
        return Err(IdError::BadInput("version"));
    }
    if locale.chars().count() > MAX_LOCALE_CHARS || locale.chars().any(|c| c.is_control()) {
        return Err(IdError::BadInput("locale"));
    }
    Ok(())
}

/// 记录一次协议同意所需的全部字段。
pub struct ConsentRecordInput<'a> {
    pub user_id: &'a str,
    pub doc: &'a str,
    pub version: &'a str,
    pub purpose: &'a str,
    pub locale: &'a str,
    pub ip_hash: &'a str,
    pub now: i64,
}

/// 端口版 `record`：`ON CONFLICT DO NOTHING` 在 SQLite / PG 上同一语义。
pub async fn record_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    input: &ConsentRecordInput<'_>,
) -> Result<ConsentReceipt> {
    let ConsentRecordInput {
        user_id,
        doc,
        version,
        purpose,
        locale,
        ip_hash,
        now,
    } = *input;
    use crate::sqlport::SqlParam;
    validate(doc, purpose, version, locale)?;
    exec.exec(
        "INSERT INTO identity_consent(id, user_id, doc, version, purpose, locale, \
         agreed_at, ip_hash) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT(user_id, doc, version) DO NOTHING",
        &[
            SqlParam::Text(random_hex(RECEIPT_ID_BYTES)),
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(doc.to_string()),
            SqlParam::Text(version.to_string()),
            SqlParam::Text(purpose.to_string()),
            SqlParam::Text(locale.to_string()),
            SqlParam::Int(now),
            SqlParam::Text(ip_hash.to_string()),
        ],
    )
    .await?;
    latest_of_with(exec, user_id, doc, Some(version))
        .await?
        .ok_or(IdError::NotFound("consent receipt"))
}

/// 端口版 `latest`。
pub async fn latest_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    doc: &str,
) -> Result<Option<ConsentReceipt>> {
    if !DOCS.contains(&doc) {
        return Err(IdError::BadInput("doc"));
    }
    latest_of_with(exec, user_id, doc, None).await
}

async fn latest_of_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    doc: &str,
    version: Option<&str>,
) -> Result<Option<ConsentReceipt>> {
    use crate::sqlport::{ColKind, SqlParam};
    let (sql, params) = match version {
        Some(version) => (
            "SELECT id, user_id, doc, version, purpose, locale, agreed_at FROM identity_consent \
             WHERE user_id = ?1 AND doc = ?2 AND version = ?3",
            vec![
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(doc.to_string()),
                SqlParam::Text(version.to_string()),
            ],
        ),
        None => (
            "SELECT id, user_id, doc, version, purpose, locale, agreed_at FROM identity_consent \
             WHERE user_id = ?1 AND doc = ?2 ORDER BY agreed_at DESC LIMIT 1",
            vec![
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(doc.to_string()),
            ],
        ),
    };
    let Some(row) = exec
        .query(
            sql,
            &params,
            &[
                ColKind::Text,
                ColKind::Text,
                ColKind::Text,
                ColKind::Text,
                ColKind::Text,
                ColKind::Text,
                ColKind::Int,
            ],
        )
        .await?
    else {
        return Ok(None);
    };
    let mut it = row.into_iter();
    Ok(Some(ConsentReceipt {
        id: text(it.next())?,
        user_id: text(it.next())?,
        doc: text(it.next())?,
        version: text(it.next())?,
        purpose: text(it.next())?,
        locale: text(it.next())?,
        agreed_at: int(it.next())?,
    }))
}

fn text(value: Option<crate::sqlport::SqlValue>) -> Result<String> {
    match value {
        Some(crate::sqlport::SqlValue::Text(v)) => Ok(v),
        _ => Err(IdError::Corrupt("identity_consent.row column")),
    }
}

fn int(value: Option<crate::sqlport::SqlValue>) -> Result<i64> {
    match value {
        Some(crate::sqlport::SqlValue::Int(v)) => Ok(v),
        _ => Err(IdError::Corrupt("identity_consent.row column")),
    }
}

/// 端口版 `has_accepted`。
pub async fn has_accepted_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    doc: &str,
    required: &str,
) -> Result<bool> {
    use crate::sqlport::{ColKind, SqlParam};
    let rows = exec
        .query_many(
            "SELECT version FROM identity_consent WHERE user_id = ?1 AND doc = ?2",
            &[
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(doc.to_string()),
            ],
            &[ColKind::Text],
        )
        .await?;
    let mut accepted = false;
    for row in rows {
        let mut it = row.into_iter();
        let version = text(it.next())?;
        if version_at_least(&version, required)? {
            accepted = true;
        }
    }
    Ok(accepted)
}

/// 点分数字版本比较：逐段比，短的一方补 0。
pub fn version_at_least(have: &str, required: &str) -> Result<bool> {
    let a = parse_version(have)?;
    let b = parse_version(required)?;
    let len = a.len().max(b.len());
    for i in 0..len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return Ok(x > y);
        }
    }
    Ok(true)
}

fn parse_version(raw: &str) -> Result<Vec<u64>> {
    let mut out = Vec::new();
    for part in raw.split('.') {
        let n: u64 = part
            .parse()
            .map_err(|_| IdError::BadInput("version segment"))?;
        out.push(n);
    }
    if out.is_empty() {
        return Err(IdError::BadInput("version"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    #[tokio::test]
    async fn record_is_idempotent() {
        let conn = db();
        let a = record_with(
            &crate::sqlport::SqliteExec(&conn),
            &ConsentRecordInput {
                user_id: "u1",
                doc: "terms",
                version: "1.0",
                purpose: "signup",
                locale: "zh-CN",
                ip_hash: "iphash",
                now: 1_000,
            },
        )
        .await
        .unwrap();
        let b = record_with(
            &crate::sqlport::SqliteExec(&conn),
            &ConsentRecordInput {
                user_id: "u1",
                doc: "terms",
                version: "1.0",
                purpose: "login",
                locale: "zh-CN",
                ip_hash: "iphash",
                now: 2_000,
            },
        )
        .await
        .unwrap();
        assert_eq!(a.id, b.id, "同一版本重复提交必须返回同一条");
        assert_eq!(a.agreed_at, 1_000, "首次同意时间不被覆盖");
        assert_eq!(
            latest_with(&crate::sqlport::SqliteExec(&conn), "u1", "terms")
                .await
                .unwrap()
                .unwrap()
                .id,
            a.id
        );
    }

    #[tokio::test]
    async fn version_upgrade_keeps_history_and_gates() {
        let conn = db();
        record_with(
            &crate::sqlport::SqliteExec(&conn),
            &ConsentRecordInput {
                user_id: "u1",
                doc: "privacy",
                version: "1.0",
                purpose: "signup",
                locale: "zh-CN",
                ip_hash: "",
                now: 1_000,
            },
        )
        .await
        .unwrap();
        assert!(
            has_accepted_with(&crate::sqlport::SqliteExec(&conn), "u1", "privacy", "1.0")
                .await
                .unwrap()
        );
        assert!(
            !has_accepted_with(&crate::sqlport::SqliteExec(&conn), "u1", "privacy", "1.1")
                .await
                .unwrap()
        );
        record_with(
            &crate::sqlport::SqliteExec(&conn),
            &ConsentRecordInput {
                user_id: "u1",
                doc: "privacy",
                version: "1.1",
                purpose: "login",
                locale: "zh-CN",
                ip_hash: "",
                now: 2_000,
            },
        )
        .await
        .unwrap();
        assert!(
            has_accepted_with(&crate::sqlport::SqliteExec(&conn), "u1", "privacy", "1.1")
                .await
                .unwrap()
        );
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM identity_consent", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2, "历史版本必须保留");
        assert!(
            latest_with(&crate::sqlport::SqliteExec(&conn), "u1", "privacy")
                .await
                .unwrap()
                .unwrap()
                .version
                == "1.1"
        );
    }

    #[tokio::test]
    async fn dotted_compare_is_numeric_not_lexicographic() {
        assert!(version_at_least("1.10", "1.9").unwrap());
        assert!(!version_at_least("1.9", "1.10").unwrap());
        assert!(version_at_least("2", "1.99").unwrap());
        assert!(version_at_least("1.0.0", "1").unwrap());
    }

    #[tokio::test]
    async fn empty_and_bad_input() {
        let conn = db();
        assert!(
            latest_with(&crate::sqlport::SqliteExec(&conn), "u1", "terms")
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            record_with(
                &crate::sqlport::SqliteExec(&conn),
                &ConsentRecordInput {
                    user_id: "u1",
                    doc: "eula",
                    version: "1.0",
                    purpose: "signup",
                    locale: "",
                    ip_hash: "",
                    now: 1,
                },
            )
            .await,
            Err(IdError::BadInput("doc"))
        ));
        assert!(matches!(
            record_with(
                &crate::sqlport::SqliteExec(&conn),
                &ConsentRecordInput {
                    user_id: "u1",
                    doc: "terms",
                    version: "v1",
                    purpose: "signup",
                    locale: "",
                    ip_hash: "",
                    now: 1,
                },
            )
            .await,
            Err(IdError::BadInput("version"))
        ));
        assert!(matches!(
            record_with(
                &crate::sqlport::SqliteExec(&conn),
                &ConsentRecordInput {
                    user_id: "u1",
                    doc: "terms",
                    version: "1.0",
                    purpose: "browse",
                    locale: "",
                    ip_hash: "",
                    now: 1,
                },
            )
            .await,
            Err(IdError::BadInput("purpose"))
        ));
    }
}
