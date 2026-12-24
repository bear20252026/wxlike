use crate::error::{AdminError, Result};

use super::*;

pub(super) fn to_item(r: wxlike_publishing::ReviewItem) -> Item {
    Item {
        id: r.id,
        kind: r.kind,
        subject_id: r.subject_id,
        version: r.version,
        rule_version: r.rule_version,
        state: r.state,
        submitted_by: r.submitted_by,
        decided_by: r.decided_by,
        reason: r.reason,
        created_at: r.created_at,
        decided_at: r.decided_at,
    }
}

pub(super) fn to_release(r: wxlike_publishing::ReleaseRecord) -> Release {
    Release {
        id: r.id,
        app_id: r.app_id,
        version: r.version,
        state: r.state,
        signed_by: r.signed_by,
        published_by: r.published_by,
        signature_digest: r.signature_digest,
        manifest_digest: r.manifest_digest,
        package_url: r.package_url,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

pub(super) fn to_service(r: wxlike_publishing::ServiceRecord) -> ServiceConfig {
    let secret_configured = !r.key_ref.is_empty();
    ServiceConfig {
        service_id: r.service_id,
        title: r.title,
        category: r.category,
        regions: serde_json::from_str(&r.regions).unwrap_or_default(),
        enabled: r.enabled,
        secret_configured,
        key_ref: r.key_ref,
        version: r.version,
        updated_at: r.updated_at,
        updated_by: r.updated_by,
    }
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
