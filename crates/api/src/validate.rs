//! 薄输入校验 newtypes（#680 PR-B）。
//!
//! 供 Stage 2–3 各域直接复用的**最小通用集**：只做"真校验"，不搞过度设计。
//! 全部纯 std，无新外部依赖；每个类型都提供 [`Validate`] 风格的 `parse(&str)`、
//! `TryFrom<&str>`、`as_str()` 与 [`std::fmt::Display`]。
//!
//! * [`ValidatedId`]：通用业务 id（拒空/空白/控制字符/路径分隔符/超长）；
//! * [`PathSegment`]：单段路径参数（拒 `.`/`..`/`/`/`\`/控制字符/超长，防路径穿越）；
//! * [`Sha256Hex`]：严格 64 位 ASCII hex（规范化为小写）；
//! * [`SafeHttpsUrl`]：仅 `https://`、非空 host、拒 userinfo/控制空白/保守端口；
//! * [`PassiveInlineMime`]：安全被动图片栅格白名单（明确拒 SVG/HTML/JS/PDF 等）。

use std::fmt;

/// 五类 newtype 共用的校验错误。只描述"哪一类不合法"，不回显用户输入原值
/// （输入可能含控制字符/恶意片段，错误信息进日志即可，不进响应体）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// 空串或纯空白。
    Empty,
    /// 超过允许长度。
    TooLong { max: usize },
    /// 含非法字符（控制字符、空白、路径分隔符等）。
    InvalidCharacter,
    /// 形状不合法（hex 长度/字符、URL scheme/authority、MIME 白名单等）。
    InvalidFormat,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValidationError::Empty => write!(f, "值为空"),
            ValidationError::TooLong { max } => write!(f, "值超过最大长度 {max}"),
            ValidationError::InvalidCharacter => write!(f, "含非法字符"),
            ValidationError::InvalidFormat => write!(f, "格式不合法"),
        }
    }
}

impl std::error::Error for ValidationError {}

/// 通用业务 id：允许常见 id 字符（字母数字与 `- _ . : @`），拒绝空白/控制字符、
/// 路径分隔符 `/` `\` 与超长。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ValidatedId(String);

impl ValidatedId {
    pub const MAX_LEN: usize = 128;

    pub fn parse(raw: &str) -> Result<Self, ValidationError> {
        if raw.is_empty() {
            return Err(ValidationError::Empty);
        }
        if raw.chars().count() > Self::MAX_LEN {
            return Err(ValidationError::TooLong { max: Self::MAX_LEN });
        }
        let allowed =
            |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '@');
        if !raw.chars().all(allowed) {
            return Err(ValidationError::InvalidCharacter);
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl TryFrom<&str> for ValidatedId {
    type Error = ValidationError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl fmt::Display for ValidatedId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ValidatedId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// 单段路径参数：拒绝空、`.`、`..`、`/`、`\`、控制字符/空白与超长，
/// 从类型上杜绝路径穿越（`../` 无法作为单段进入）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PathSegment(String);

impl PathSegment {
    pub const MAX_LEN: usize = 255;

    pub fn parse(raw: &str) -> Result<Self, ValidationError> {
        if raw.is_empty() {
            return Err(ValidationError::Empty);
        }
        if raw == "." || raw == ".." {
            return Err(ValidationError::InvalidFormat);
        }
        if raw.chars().count() > Self::MAX_LEN {
            return Err(ValidationError::TooLong { max: Self::MAX_LEN });
        }
        if raw
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control() || c.is_whitespace())
        {
            return Err(ValidationError::InvalidCharacter);
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl TryFrom<&str> for PathSegment {
    type Error = ValidationError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl fmt::Display for PathSegment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for PathSegment {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// SHA-256 十六进制摘要：严格 64 位 ASCII hex，接受大写并规范化为小写。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Sha256Hex(String);

impl Sha256Hex {
    pub const LEN: usize = 64;

    pub fn parse(raw: &str) -> Result<Self, ValidationError> {
        if raw.len() != Self::LEN {
            return Err(ValidationError::InvalidFormat);
        }
        if !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ValidationError::InvalidCharacter);
        }
        Ok(Self(raw.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<&str> for Sha256Hex {
    type Error = ValidationError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl fmt::Display for Sha256Hex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for Sha256Hex {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// 安全的被动 https URL：仅允许 `https://`、非空 host、拒绝 userinfo（`@`）、
/// 控制/空白/反斜杠，并保守解析端口（纯数字 1–65535，拒绝 IPv6 字面量）。
///
/// 明确拒绝 `http://`、`javascript:`、`data:`、相对路径等可被用于脚本注入或
/// 协议降级的形态。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SafeHttpsUrl(String);

impl SafeHttpsUrl {
    pub fn parse(raw: &str) -> Result<Self, ValidationError> {
        if raw.is_empty() {
            return Err(ValidationError::Empty);
        }
        if raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return Err(ValidationError::InvalidCharacter);
        }
        // 仅接受小写 https scheme；http/javascript/data/相对 URL 在此被拒。
        let Some(rest) = raw.strip_prefix("https://") else {
            return Err(ValidationError::InvalidFormat);
        };
        if rest.is_empty() {
            return Err(ValidationError::InvalidFormat);
        }
        // userinfo（`user:pass@host`）一律拒绝。
        if raw.contains('@') {
            return Err(ValidationError::InvalidFormat);
        }
        // authority 止于第一个路径/查询/片段分隔符。
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() {
            return Err(ValidationError::InvalidFormat);
        }
        // 保守拒绝 IPv6 字面量（`[::1]`），避免端口/host 解析歧义。
        if authority.contains('[') || authority.contains(']') {
            return Err(ValidationError::InvalidFormat);
        }
        let host = match authority.rsplit_once(':') {
            Some((host, port)) => {
                if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(ValidationError::InvalidFormat);
                }
                let port: u16 = port.parse().map_err(|_| ValidationError::InvalidFormat)?;
                if port == 0 {
                    return Err(ValidationError::InvalidFormat);
                }
                host
            }
            None => authority,
        };
        if host.is_empty() || host.contains(':') {
            return Err(ValidationError::InvalidFormat);
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<&str> for SafeHttpsUrl {
    type Error = ValidationError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl fmt::Display for SafeHttpsUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for SafeHttpsUrl {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// 可内联展示的被动图片 MIME 白名单：仅安全栅格图片。
///
/// 明确拒绝 `text/html`、`image/svg+xml`（可内嵌脚本）、`application/javascript`、
/// `application/pdf`、`application/xhtml+xml` 等可执行/可导航类型。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PassiveInlineMime(String);

impl PassiveInlineMime {
    pub const ALLOWED: &'static [&'static str] = &[
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/avif",
    ];

    pub fn parse(raw: &str) -> Result<Self, ValidationError> {
        // 取 MIME essence（`;` 之前），去空白并小写后比对白名单。
        let essence = raw
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if essence.is_empty() {
            return Err(ValidationError::Empty);
        }
        if !Self::ALLOWED.contains(&essence.as_str()) {
            return Err(ValidationError::InvalidFormat);
        }
        Ok(Self(essence))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<&str> for PassiveInlineMime {
    type Error = ValidationError;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl fmt::Display for PassiveInlineMime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for PassiveInlineMime {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validated_id_accepts_common_ids_and_rejects_bad() {
        assert!(ValidatedId::parse("abc123").is_ok());
        assert!(ValidatedId::parse("user_42-1.0:tag@x").is_ok());
        assert!(ValidatedId::parse("").is_err());
        assert!(ValidatedId::parse("   ").is_err());
        assert!(ValidatedId::parse("a/b").is_err());
        assert!(ValidatedId::parse("a\\b").is_err());
        assert!(ValidatedId::parse("a b").is_err());
        assert!(ValidatedId::parse("a\u{0000}b").is_err());
        assert!(ValidatedId::parse(&"x".repeat(ValidatedId::MAX_LEN + 1)).is_err());
        // TryFrom / Display / AsRef 契约。
        let id = ValidatedId::try_from("ok-id").unwrap();
        assert_eq!(id.as_str(), "ok-id");
        assert_eq!(id.to_string(), "ok-id");
        assert_eq!(id.as_ref(), "ok-id");
    }

    #[test]
    fn path_segment_blocks_traversal_and_separators() {
        assert!(PathSegment::parse("photo.png").is_ok());
        assert!(PathSegment::parse("a-b_c.1").is_ok());
        assert!(PathSegment::parse("").is_err());
        assert!(PathSegment::parse(".").is_err());
        assert!(PathSegment::parse("..").is_err());
        assert!(PathSegment::parse("../etc").is_err());
        assert!(PathSegment::parse("a/b").is_err());
        assert!(PathSegment::parse("a\\b").is_err());
        assert!(PathSegment::parse("a b").is_err());
        assert!(PathSegment::parse("a\u{0000}").is_err());
        assert!(PathSegment::parse(&"x".repeat(PathSegment::MAX_LEN + 1)).is_err());
    }

    #[test]
    fn sha256_hex_strict_length_and_lowercases() {
        let upper = "A".repeat(64);
        let parsed = Sha256Hex::parse(&upper).unwrap();
        assert_eq!(parsed.as_str(), "a".repeat(64));
        assert!(Sha256Hex::parse(&"a".repeat(63)).is_err());
        assert!(Sha256Hex::parse(&"a".repeat(65)).is_err());
        assert!(Sha256Hex::parse(&format!("{}g", "a".repeat(63))).is_err());
        assert!(Sha256Hex::parse("not-hex").is_err());
        assert!(Sha256Hex::parse("a/b").is_err());
    }

    #[test]
    fn safe_https_url_accepts_https_and_rejects_injection() {
        assert!(SafeHttpsUrl::parse("https://example.com").is_ok());
        assert!(SafeHttpsUrl::parse("https://example.com/path?q=1#frag").is_ok());
        assert!(SafeHttpsUrl::parse("https://example.com:8443/x").is_ok());
        assert!(SafeHttpsUrl::parse("http://example.com").is_err());
        assert!(SafeHttpsUrl::parse("javascript:alert(1)").is_err());
        assert!(SafeHttpsUrl::parse("data:text/html,<script>").is_err());
        assert!(SafeHttpsUrl::parse("/relative/path").is_err());
        assert!(SafeHttpsUrl::parse("https://user@example.com/").is_err());
        assert!(SafeHttpsUrl::parse("https://example.com:99999/").is_err());
        assert!(SafeHttpsUrl::parse("https://example.com:abc/").is_err());
        assert!(SafeHttpsUrl::parse("https://example.com:0/").is_err());
        assert!(SafeHttpsUrl::parse("https:///path").is_err());
        assert!(SafeHttpsUrl::parse("https://example.com/ with space").is_err());
        assert!(SafeHttpsUrl::parse("https://example.com\\x").is_err());
        assert!(SafeHttpsUrl::parse("https://[::1]/").is_err());
        assert!(SafeHttpsUrl::parse("").is_err());
    }

    #[test]
    fn passive_inline_mime_whitelist_only_safe_raster() {
        for allowed in [
            "image/png",
            "image/jpeg",
            "image/gif",
            "image/webp",
            "image/avif",
        ] {
            assert!(
                PassiveInlineMime::parse(allowed).is_ok(),
                "{allowed} 应被允许"
            );
        }
        // 带参数也接受 essence。
        let with_param = PassiveInlineMime::parse("image/png; name=shot").unwrap();
        assert_eq!(with_param.as_str(), "image/png");
        // 大写规范化。
        assert_eq!(
            PassiveInlineMime::parse("IMAGE/JPEG").unwrap().as_str(),
            "image/jpeg"
        );
        for rejected in [
            "text/html",
            "image/svg+xml",
            "application/javascript",
            "application/pdf",
            "application/xhtml+xml",
            "image/jpg",
            "image/pngx",
            "",
            "   ",
        ] {
            assert!(
                PassiveInlineMime::parse(rejected).is_err(),
                "{rejected} 必须被拒绝"
            );
        }
    }

    #[test]
    fn validation_error_implements_std_traits() {
        let err = ValidationError::InvalidFormat;
        let cloned = err.clone();
        assert_eq!(err, cloned);
        assert!(format!("{err}").contains("格式"));
        let _: &dyn std::error::Error = &err;
    }
}
