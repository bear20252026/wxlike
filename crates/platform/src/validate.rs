//! Input validation shared by every platform endpoint.
//!
//! Two layers, deliberately asymmetric:
//! * every field gets shape limits (length, no control characters) and every
//!   statement is parameterized, so free text like `it's me` is stored inertly
//!   and cannot reach SQL;
//! * **names** additionally veto quoting metacharacters, because WP-01 A4 asks
//!   for injection-shaped input to be *rejected* rather than merely survived.
//!   That veto is not applied to notes/remarks/signatures, where an apostrophe
//!   is ordinary language.
//!
//! Generated identifiers (user_id, media_id, ...) are hex and go through
//! [`id`], never through the text checks.

use crate::error::{PlatformError, Result};

pub const MAX_NAME_CHARS: usize = 64;
pub const MAX_PASSWORD_CHARS: usize = 256;
pub const MAX_SIGNATURE_CHARS: usize = 200;
pub const MAX_AVATAR_CHARS: usize = 512;
pub const MAX_ID_CHARS: usize = 64;
pub const MAX_REMARK_CHARS: usize = 64;
/// 性别是展示字段：短文本（male/female/other/保密 或客户端自定义），
/// 不做枚举硬限制，只卡长度与控制字符。
pub const MAX_GENDER_CHARS: usize = 16;
/// 地区是展示字段（省/市），短文本。
pub const MAX_REGION_CHARS: usize = 64;
/// 手机号归一化后最多 15 位数字（E.164 上限），最少 7 位（兼容短号/区号）。
pub const MAX_PHONE_DIGITS: usize = 15;
pub const MIN_PHONE_DIGITS: usize = 7;

const METACHARS: [char; 5] = ['\'', '"', ';', '\\', '%'];

fn check_shape(field: &'static str, s: &str, max: usize) -> Result<()> {
    if s.chars().count() > max {
        return Err(PlatformError::BadInput(match field {
            "name" => "name too long",
            "signature" => "signature too long",
            "avatar" => "avatar too long",
            "remark" => "remark too long",
            "note" => "note too long",
            _ => "text too long",
        }));
    }
    if s.chars().any(|c| c.is_control()) {
        return Err(PlatformError::BadInput(match field {
            "name" => "name contains control characters",
            "remark" => "remark contains control characters",
            "note" => "note contains control characters",
            _ => "text contains control characters",
        }));
    }
    Ok(())
}

/// Names only: refuse quoting metacharacters and SQL comment sequences.
fn check_label(s: &str) -> Result<()> {
    if s.chars().any(|c| METACHARS.contains(&c)) || s.contains("--") || s.contains("/*") {
        return Err(PlatformError::BadInput(
            "name contains forbidden characters",
        ));
    }
    Ok(())
}

pub fn name(s: &str) -> Result<&str> {
    if s.trim().is_empty() {
        return Err(PlatformError::BadInput("name must not be empty"));
    }
    check_shape("name", s, MAX_NAME_CHARS)?;
    check_label(s)?;
    Ok(s.trim())
}

pub fn password(s: &str) -> Result<&str> {
    if s.is_empty() {
        return Err(PlatformError::BadInput("password must not be empty"));
    }
    if s.chars().count() > MAX_PASSWORD_CHARS {
        return Err(PlatformError::BadInput("password too long"));
    }
    Ok(s)
}

/// Free text: shape limits only, so `it's me` is accepted.
pub fn signature(s: &str) -> Result<&str> {
    check_shape("signature", s, MAX_SIGNATURE_CHARS)?;
    Ok(s)
}

pub fn avatar(s: &str) -> Result<&str> {
    check_shape("avatar", s, MAX_AVATAR_CHARS)?;
    Ok(s)
}

/// 性别展示字段：允许空串（清空），只做长度/控制字符约束。
pub fn gender(s: &str) -> Result<&str> {
    check_shape("gender", s, MAX_GENDER_CHARS)?;
    Ok(s.trim())
}

/// 地区展示字段：允许空串（清空），只做长度/控制字符约束。
pub fn region(s: &str) -> Result<&str> {
    check_shape("region", s, MAX_REGION_CHARS)?;
    Ok(s.trim())
}

/// 手机号归一化与形状校验。
///
/// 接受 `+86 138 0000 0000`、`138-0000-0000`、`(010)12345678` 等常见写法：
/// 去掉空白、`-`、`(`、`)`，保留唯一前导 `+`，其余必须全是数字，
/// 数字位数在 [`MIN_PHONE_DIGITS`]..=[`MAX_PHONE_DIGITS`]。
///
/// 空串合法（表示"清空手机号"），返回空 `String`。
/// 非法输入返回 [`PlatformError::BadInput`]，**不**静默截断或猜测。
pub fn normalize_phone(s: &str) -> Result<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let mut digits = String::with_capacity(trimmed.len());
    let mut plus = false;
    for ch in trimmed.chars() {
        match ch {
            '0'..='9' => digits.push(ch),
            '+' if !plus && digits.is_empty() => {
                plus = true;
            }
            ' ' | '-' | '(' | ')' | '\t' => {}
            _ => {
                return Err(PlatformError::BadInput("phone contains invalid characters"));
            }
        }
    }
    let n = digits.chars().count();
    if !(MIN_PHONE_DIGITS..=MAX_PHONE_DIGITS).contains(&n) {
        return Err(PlatformError::BadInput("phone length invalid"));
    }
    Ok(if plus { format!("+{digits}") } else { digits })
}

/// WxLike 号（登录名）查找入参：复用登录名的形状规则（非空、长度、
/// 拒绝引号/注释元字符）。它不是 user_id（16 位十六进制），解析在
/// `Platform::resolve_friend_target` 内完成。
pub fn handle(s: &str) -> Result<&str> {
    name(s)
}

/// Friend remarks: short free text, empty allowed (clearing a remark is a
/// legitimate update).
pub fn remark(s: &str) -> Result<&str> {
    check_shape("remark", s, MAX_REMARK_CHARS)?;
    Ok(s.trim())
}

pub fn note(s: &str) -> Result<&str> {
    check_shape("note", s, MAX_SIGNATURE_CHARS)?;
    Ok(s)
}

/// Generated identifiers only: alphanumeric, bounded length. Guards lookups
/// and path parameters against traversal and oversized keys.
pub fn id(s: &str) -> Result<&str> {
    if s.is_empty() || s.len() > MAX_ID_CHARS || !s.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(PlatformError::BadInput("malformed identifier"));
    }
    Ok(s)
}

/// WP-06: lowercase platform tag, small alphabet so it can never be confused
/// with a path or SQL fragment downstream.
pub fn device_platform(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() || s.len() > 32 {
        return Err(PlatformError::BadInput("platform tag malformed"));
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(PlatformError::BadInput("platform tag malformed"));
    }
    Ok(s)
}

/// Conversation ids: direct chats are `d-{user}~{user}`, groups are bare hex,
/// later pillars add their own prefixed forms — a conservative shared
/// alphabet (alphanumeric plus `-` `~` `_`) covers them all without letting a
/// conversation id smuggle path or SQL metacharacters.
pub fn conv(s: &str) -> Result<&str> {
    if s.is_empty() || s.len() > MAX_ID_CHARS * 2 {
        return Err(PlatformError::BadInput("conversation id malformed"));
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '~' || c == '_')
    {
        return Err(PlatformError::BadInput("conversation id malformed"));
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apostrophes_are_allowed_in_free_text_but_not_in_names() {
        assert!(note("hi it's me").is_ok());
        assert!(remark("老同学").is_ok());
        assert!(signature("don't panic").is_ok());
        assert!(name("it's me").is_err(), "names keep the strict veto");
        assert!(name("alice").is_ok());
    }

    #[test]
    fn shape_limits() {
        assert!(name("").is_err());
        assert!(name("   ").is_err());
        assert!(name(&"a".repeat(65)).is_err());
        assert!(note(&"x".repeat(201)).is_err());
        assert!(password("").is_err());
        assert!(name("ali\nce").is_err());
        assert!(note("line\nbreak").is_err());
        assert!(id("deadbeef").is_ok());
        assert!(id("../../etc/passwd").is_err());
        assert!(id(&"a".repeat(65)).is_err());
        assert!(remark("").is_ok(), "clearing a remark is legal");
    }

    #[test]
    fn phone_normalization_accepts_common_formats_and_rejects_garbage() {
        assert_eq!(normalize_phone("").unwrap(), "");
        assert_eq!(normalize_phone("  ").unwrap(), "");
        assert_eq!(normalize_phone("138 0000 0000").unwrap(), "13800000000");
        assert_eq!(
            normalize_phone("+86 138-0000-0000").unwrap(),
            "+8613800000000"
        );
        assert_eq!(normalize_phone("(010)12345678").unwrap(), "01012345678");
        // 非法字符 / 位数不足 / 超长 / 前导 + 后还有 + 都拒绝，不静默截断
        assert!(normalize_phone("138abc").is_err());
        assert!(normalize_phone("12345").is_err());
        assert!(normalize_phone(&"1".repeat(16)).is_err());
        assert!(normalize_phone("+86+13800000000").is_err());
        assert!(
            normalize_phone("138\n00000000").is_err(),
            "内嵌控制字符拒绝"
        );
    }

    #[test]
    fn gender_and_region_are_bounded_free_text() {
        assert_eq!(gender(" 女 ").unwrap(), "女");
        assert!(gender(&"x".repeat(17)).is_err());
        assert_eq!(region("湖北 十堰").unwrap(), "湖北 十堰");
        assert!(region(&"x".repeat(65)).is_err());
        assert!(gender("").is_ok(), "empty gender clears the field");
        assert!(region("").is_ok(), "empty region clears the field");
    }
}
