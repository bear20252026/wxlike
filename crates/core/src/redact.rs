//! 日志 PII 脱敏的**唯一权威实现**：服务端 `wxlike-server` 与桌面壳 `wxlike-ui`
//! 共用同一份规则，避免两端各抄一份、改阈值时靠“记得改两处”。
//!
//! 所有进入 `tracing` / 日志的用户可控字段（手机号、邮箱、token/session）都应经
//! `redact_value`；脱敏只作用于日志输出，不改变任何业务数据。
//!
//! 规则口径：
//! * 手机号：`1[3-9]` 开头的 11 位大陆手机号 → 留前 3 后 4（`138****5678`）；
//! * 邮箱：本地名与域名各留首字符 → `a***@e***.com`；
//! * token / session：≥24 字符的 hex / base64url / UUID 形态（至少 2 个数字）
//!   → 留前 4 后 2（`abcd****ef`）；
//! * 不匹配任何敏感形态的短标识（如 16 位 hex 的内部 user_id、`device-42`）原样返回，
//!   保留排障关联能力。
//!
//! 桌面壳另有整句错误文本的分词脱敏（`wxlike_ui::core_bridge::redact::redact_log_text`），
//! 其逐 token 判定复用本模块的 `redact_value`，不在壳侧重复规则。

use std::borrow::Cow;

/// 结构化字段值脱敏：按形态分派（邮箱 / 手机号 / 长密钥），不匹配则原样返回。
pub fn redact_value(value: &str) -> Cow<'_, str> {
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
        .unwrap_or_else(|| format!("{}***", domain.chars().next().unwrap_or('*')));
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
    fn phone_keeps_prefix3_suffix4() {
        assert_eq!(redact_value("13812345678"), "138****5678");
        assert_eq!(redact_value("19900001111"), "199****1111");
    }

    #[test]
    fn phone_requires_eleven_digits_and_valid_prefix() {
        // 11 位但前缀不是 1[3-9]：不是大陆手机号，原样透传（避免误掩码普通数字串）。
        assert_eq!(redact_value("12812345678"), "12812345678");
        // 10 位 / 12 位数字不匹配。
        assert_eq!(redact_value("1381234567"), "1381234567");
        assert_eq!(redact_value("138123456789"), "138123456789");
        // 含非数字字符不算手机号。
        assert_eq!(redact_value("138-1234-5678"), "138-1234-5678");
    }

    #[test]
    fn email_keeps_first_char_of_local_and_domain() {
        assert_eq!(redact_value("alice@example.com"), "a***@e***.com");
        assert_eq!(redact_value("a@b.io"), "a***@b***.io");
    }

    #[test]
    fn email_requires_at_and_domain_dot() {
        assert_eq!(redact_value("aliceexample.com"), "aliceexample.com");
        assert_eq!(redact_value("alice@example"), "alice@example");
        assert_eq!(redact_value("@example.com"), "@example.com");
        // 域名无点（alice@example）与空本地名（@example.com）都不匹配邮箱形态，原样透传。
    }

    #[test]
    fn long_token_and_session_masked_prefix4_suffix2() {
        let token = "0123456789abcdef0123456789abcdef"; // 32 hex
        let masked = redact_value(token);
        assert_eq!(masked, "0123****ef");
        assert!(!masked.contains("0123456789abcdef0123456789abcdef"));
        // UUID 形态（含连字符，≥24 字符）同样掩码。
        let uuid = "550e8400-e29b-41d4-a716-446655440000";
        assert!(redact_value(uuid).contains("****"));
    }

    #[test]
    fn secret_requires_length_charset_and_two_digits() {
        // 恰好 23 字符（低于 ≥24 阈值）：即使含数字且字符集合法，也原样透传。
        assert_eq!(
            redact_value("0123456789abcdef0123456"),
            "0123456789abcdef0123456"
        );
        // 足够长但全字母、数字不足 2 个：普通长词不误判为密钥。
        let long_word = "abcdefghijklmnopqrstuvwxyz"; // 26 letters, 0 digits
        assert_eq!(redact_value(long_word), long_word);
        // 含非法字符（空格）不匹配密钥字符集。
        assert_eq!(
            redact_value("0123456789abcdef01234567 89"),
            "0123456789abcdef01234567 89"
        );
    }

    #[test]
    fn short_opaque_ids_pass_through() {
        // 16 位 hex 内部 id / 短设备 id 不是 PII，保留关联能力。
        assert_eq!(redact_value("a1b2c3d4e5f60718"), "a1b2c3d4e5f60718");
        assert_eq!(redact_value("device-42"), "device-42");
        assert_eq!(redact_value("governance"), "governance");
        assert_eq!(redact_value(""), "");
    }

    #[test]
    fn already_masked_value_is_not_double_masked() {
        let masked = redact_value("13812345678");
        assert_eq!(masked, "138****5678");
        // 掩码结果含 `*`，不满足手机号/邮箱/密钥形态，二次脱敏保持不变。
        assert_eq!(redact_value(&masked), masked);
    }
}
