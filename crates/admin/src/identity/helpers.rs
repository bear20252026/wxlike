use crate::auth::Resource;
use crate::error::{AdminError, Result};

/// 对象种类 → 权限资源。写在一处，避免每个入口各判一遍走偏。
pub(super) fn resource_for(object_kind: &str) -> Resource {
    match object_kind {
        "device" => Resource::Device,
        "group" => Resource::Group,
        "case" => Resource::Case,
        _ => Resource::Identity,
    }
}

pub(super) fn required_reason(reason: &str) -> Result<String> {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return Err(AdminError::bad_input(
            "处置理由不能为空：封禁/驳回/解封都要能复核依据",
        ));
    }
    if trimmed.chars().count() > crate::audit::REASON_MAX_CHARS {
        return Err(AdminError::bad_input("处置理由过长（上限 512 字符）"));
    }
    Ok(trimmed.to_string())
}
