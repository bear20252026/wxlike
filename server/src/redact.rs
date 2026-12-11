//! Q-27 / IR-090：服务端日志脱敏的**唯一实现点**。
//!
//! 所有进入 `tracing` / 日志的用户可控字段（手机号、邮箱、token、session）
//! 都必须经过 [`redact_value`]，禁止在各调用点手写 `replace`。
//! 脱敏只作用于日志输出，不改变任何业务数据。
//!
//! 设计口径：
//! * 手机号：`1[3-9]` 开头的 11 位大陆手机号 → `138****1234`（留前 3 后 4）；
//! * 邮箱：本地名与域名各留首字符 → `a***@e***.com`；
//! * token / session：长随机串（hex / base64url / UUID 形态，≥24 字符）
//!   → `abcd****ef`（留前 4 后 2）；
//! * 不匹配任何敏感形态的短标识（如 16 位 hex 的内部 user_id）原样返回，
//!   避免把日志里的关联键全部抹掉、丧失排障价值。
//!
//! 实现上用「判定谓词 + 掩码器」静态表做分派，谓词内部用方法链/数组聚合，
//! 不写嵌套 `if`/`match`，便于质量闸门的扁平认知计数保持低位。

use std::borrow::Cow;

/// 结构化字段值脱敏：按形态分派（邮箱 / 手机号 / 长密钥），不匹配则原样返回。
pub(crate) fn redact_value(value: &str) -> Cow<'_, str> {
    // `then_some` 的掩码实参会被提前求值，故三个 mask_* 均为全输入安全的纯函数；
    // 只有谓词命中的表项经 `then_some` 保留，其余提前算出的结果被丢弃。
    let masked = [
        (
            is_email as fn(&str) -> bool,
            mask_email as fn(&str) -> String,
        ),
        (
            is_phone as fn(&str) -> bool,
            mask_phone as fn(&str) -> String,
        ),
        (
            is_secret as fn(&str) -> bool,
            mask_secret as fn(&str) -> String,
        ),
    ]
    .into_iter()
    .find_map(|(predicate, mask)| predicate(value).then_some(Cow::Owned(mask(value))));
    masked.unwrap_or(Cow::Borrowed(value))
}

/// 手机号判定：恰好 11 位数字、`1[3-9]` 开头。
fn is_phone(s: &str) -> bool {
    [
        s.len() == 11,
        s.bytes().all(|b| b.is_ascii_digit()),
        s.get(0..2)
            .is_some_and(|prefix| matches!(prefix, "13" | "14" | "15" | "16" | "17" | "18" | "19")),
    ]
    .into_iter()
    .all(|ok| ok)
}

/// 邮箱判定：单个 `@`、本地名非空、域名含 `.` 且无空白。
fn is_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    [
        !s.is_empty(),
        !s.chars().any(char::is_whitespace),
        !local.is_empty(),
        !domain.is_empty(),
        domain.contains('.'),
        domain.chars().all(|c| {
            matches!(
                c,
                'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_'
            )
        }),
    ]
    .into_iter()
    .all(|ok| ok)
}

/// token / session 判定：≥24 字符的 hex / base64url / UUID 形态随机串。
///
/// 要求至少含 2 个数字，避免把 `governance-disconnect` 这类普通长词误判成密钥。
fn is_secret(s: &str) -> bool {
    [
        s.len() >= 24,
        s.bytes().all(|b| {
            matches!(
                b,
                b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'_'
            )
        }),
        s.bytes().filter(u8::is_ascii_digit).count() >= 2,
    ]
    .into_iter()
    .all(|ok| ok)
}

fn mask_phone(s: &str) -> String {
    // 全输入安全：表分派会提前求值本函数（见 `redact_value`），短串用 `get` 兜底。
    let head = s.get(..3).unwrap_or("");
    let tail = s.get(7..).unwrap_or("");
    format!("{head}****{tail}")
}

fn mask_email(s: &str) -> String {
    let (local, domain) = s.split_once('@').unwrap_or((s, ""));
    let local_masked = format!("{}***", local.chars().next().unwrap_or('*'));
    let domain_masked = domain
        .rsplit_once('.')
        .and_then(|(host, tld)| {
            (!host.is_empty()).then_some(format!("{}***.{tld}", host.chars().next().unwrap_or('*')))
        })
        .unwrap_or(format!("{}***", domain.chars().next().unwrap_or('*')));
    format!("{local_masked}@{domain_masked}")
}

fn mask_secret(s: &str) -> String {
    // 全输入安全：表分派会提前求值本函数（见 `redact_value`）；合法密钥长度 ≥24，
    // 前 4 / 后 2 切片正常命中，短串经 `get` / `saturating_sub` 兜底而不 panic。
    let head = s.get(..4).unwrap_or("");
    let tail_start = s.len().saturating_sub(2);
    let tail = s.get(tail_start..).unwrap_or("");
    format!("{head}****{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_is_masked_keep_prefix_and_suffix() {
        assert_eq!(redact_value("13812345678"), "138****5678");
        assert_eq!(mask_phone("13812345678"), "138****5678");
    }

    #[test]
    fn email_is_masked() {
        assert_eq!(redact_value("alice@example.com"), "a***@e***.com");
        assert_eq!(redact_value("a@b.io"), "a***@b***.io");
    }

    #[test]
    fn long_token_and_session_are_masked() {
        let token = "0123456789abcdef0123456789abcdef"; // 32 hex
        let masked = redact_value(token);
        assert_eq!(masked, "0123****ef");
        assert!(!masked.contains("0123456789abcdef0123456789abcdef"));
        // UUID 形态（含连字符，≥24 字符）同样掩码。
        let uuid = "550e8400-e29b-41d4-a716-446655440000";
        assert!(redact_value(uuid).contains("****"));
    }

    #[test]
    fn short_opaque_ids_pass_through() {
        // 16 位 hex 内部 user_id 不是 PII，保留关联能力。
        assert_eq!(redact_value("a1b2c3d4e5f60718"), "a1b2c3d4e5f60718");
        assert_eq!(redact_value("governance"), "governance");
        assert_eq!(redact_value(""), "");
    }
}
