use wxlike_sqlstore::Row;

use crate::error::{AdminError, Result};

use super::*;

pub(super) fn row_to_release(row: &Row) -> std::result::Result<Release, wxlike_sqlstore::Error> {
    let signature: Option<String> = row.get(6)?;
    Ok(Release {
        id: row.get(0)?,
        app_id: row.get(1)?,
        version: row.get(2)?,
        state: row.get(3)?,
        signed_by: row.get(4)?,
        published_by: row.get(5)?,
        signature_digest: signature
            .map(|s| crate::audit::digest(&serde_json::json!(s)))
            .unwrap_or_default(),
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

pub(super) fn row_to_service(
    row: &Row,
) -> std::result::Result<ServiceConfig, wxlike_sqlstore::Error> {
    let regions: String = row.get(3)?;
    let key_ref: String = row.get(5)?;
    Ok(ServiceConfig {
        service_id: row.get(0)?,
        title: row.get(1)?,
        category: row.get(2)?,
        regions: serde_json::from_str(&regions).unwrap_or_default(),
        enabled: row.get::<_, i64>(4)? != 0,
        secret_configured: !key_ref.is_empty(),
        key_ref,
        version: row.get(6)?,
        updated_at: row.get(7)?,
        updated_by: row.get(8)?,
    })
}

pub(super) fn required_reason(reason: &str) -> Result<String> {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return Err(AdminError::bad_input("审核结论必须写理由（复核要看依据）"));
    }
    if trimmed.chars().count() > crate::audit::REASON_MAX_CHARS {
        return Err(AdminError::bad_input("理由过长（上限 512 字符）"));
    }
    Ok(trimmed.to_string())
}
