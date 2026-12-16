// Q-27 桌面半边：壳侧失败日志 PII 掩码。
//
// 掩码规则与服务端 `server/src/redact.rs` 完全一致（同前缀/后缀保留位数、同 token
// 阈值）：
// * 手机号：`1[3-9]` 开头的 11 位大陆手机号 → 留前 3 后 4（`138****5678`）；
// * 邮箱：本地名与域名各留首字符 → `a***@e***.com`；
// * token / session：≥24 字符的 hex / base64url / UUID 形态（至少 2 个数字）
//   → 留前 4 后 2（`abcd****ef`）；
// * 短 opaque id（如 16 位 hex 内部 user_id / `device-42`）原样透传，保留排障关联。
//
// 与服务端不同：壳侧日志多为整句错误文本（keyring / Windows ACL 的 `{e}` Display），
// 故额外提供 [`redact_log_text`]——按非敏感字符切 token 后逐段分派，分隔符原样保留。
// 本文件只做日志输出脱敏，不改变任何业务数据；禁止在调用点手写 `replace`。

use std::borrow::Cow;

/// 大陆手机号固定 11 位数字（与 server `is_phone` 同规则）。
const PHONE_DIGIT_LEN: usize = 11;

/// 单个字段值脱敏：按形态分派（邮箱 / 手机号 / 长密钥），不匹配则原样返回。
pub(crate) fn redact_log_value(value: &str) -> Cow<'_, str> {
    let masked = [
        (
            is_log_email as fn(&str) -> bool,
            mask_log_email as fn(&str) -> String,
        ),
        (
            is_log_phone as fn(&str) -> bool,
            mask_log_phone as fn(&str) -> String,
        ),
        (
            is_log_secret as fn(&str) -> bool,
            mask_log_secret as fn(&str) -> String,
        ),
    ]
    .into_iter()
    .find_map(|(predicate, mask)| predicate(value).then_some(Cow::Owned(mask(value))));
    masked.unwrap_or(Cow::Borrowed(value))
}

/// 整段日志文本脱敏：把连续的"敏感字符"（ASCII 字母/数字/`@._-`）切成 token，
/// 逐 token 走 [`redact_log_value`]；其余字符（空格、标点、中文、`=`、引号等）原样保留。
pub(crate) fn redact_log_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    for ch in text.chars() {
        if is_log_token_char(ch) {
            token.push(ch);
        } else {
            flush_log_token(&mut out, &mut token);
            out.push(ch);
        }
    }
    flush_log_token(&mut out, &mut token);
    out
}

fn flush_log_token(out: &mut String, token: &mut String) {
    if token.is_empty() {
        return;
    }
    out.push_str(&redact_log_value(token));
    token.clear();
}

fn is_log_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '@' | '.' | '_' | '-')
}

/// 手机号判定：恰好 11 位数字、`1[3-9]` 开头（与 server `is_phone` 同规则）。
fn is_log_phone(s: &str) -> bool {
    [
        s.len() == PHONE_DIGIT_LEN,
        s.bytes().all(|b| b.is_ascii_digit()),
        s.get(0..2)
            .is_some_and(|prefix| matches!(prefix, "13" | "14" | "15" | "16" | "17" | "18" | "19")),
    ]
    .into_iter()
    .all(|ok| ok)
}

/// 邮箱判定：单个 `@`、本地名非空、域名含 `.` 且无空白（与 server `is_email` 同规则）。
fn is_log_email(s: &str) -> bool {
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

/// token / session 判定：≥24 字符的 hex / base64url / UUID 形态随机串，至少 2 个数字
/// （与 server `is_secret` 同阈值；避免把普通长词误判成密钥）。
fn is_log_secret(s: &str) -> bool {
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

fn mask_log_phone(s: &str) -> String {
    // 全输入安全：表分派会提前求值本函数（见 redact_log_value），短串用 `get` 兜底，
    // 与服务端 `mask_phone` 同实现（前 3 / 后 4）。
    let head = s.get(..3).unwrap_or("");
    let tail = s.get(7..).unwrap_or("");
    format!("{head}****{tail}")
}

fn mask_log_email(s: &str) -> String {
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

fn mask_log_secret(s: &str) -> String {
    // 全输入安全：表分派会提前求值本函数（见 redact_log_value）；合法密钥长度 ≥24，
    // 前 4 / 后 2 切片正常命中，短串经 `get` / `saturating_sub` 兜底而不 panic，
    // 与服务端 `mask_secret` 同实现（前 4 / 后 2）。
    let head = s.get(..4).unwrap_or("");
    let tail_start = s.len().saturating_sub(2);
    let tail = s.get(tail_start..).unwrap_or("");
    format!("{head}****{tail}")
}

#[cfg(test)]
mod redact_tests {
    use super::*;

    #[test]
    fn phone_keeps_prefix3_suffix4() {
        assert_eq!(redact_log_value("13812345678"), "138****5678");
        assert_eq!(
            redact_log_text("key=13812345678 read failed"),
            "key=138****5678 read failed"
        );
    }

    #[test]
    fn email_keeps_first_char_of_local_and_domain() {
        assert_eq!(redact_log_value("alice@example.com"), "a***@e***.com");
        assert_eq!(redact_log_value("a@b.io"), "a***@b***.io");
        assert_eq!(
            redact_log_text("user=alice@example.com denied"),
            "user=a***@e***.com denied"
        );
    }

    #[test]
    fn long_token_and_session_masked_prefix4_suffix2() {
        let token = "0123456789abcdef0123456789abcdef"; // 32 hex
        let masked = redact_log_value(token);
        assert_eq!(masked, "0123****ef");
        assert!(!masked.contains("0123456789abcdef0123456789abcdef"));
        // UUID 形态（含连字符，≥24 字符）同样掩码。
        let uuid = "550e8400-e29b-41d4-a716-446655440000";
        assert!(redact_log_value(uuid).contains("****"));
        // 整句错误文本里的 token 也必须被掩码（keyring/ACL 失败日志形态）。
        let line = format!("keyring 读取失败：No entry for key {token}");
        let out = redact_log_text(&line);
        assert!(!out.contains(token));
        assert!(out.contains("0123****ef"));
    }

    #[test]
    fn short_opaque_ids_pass_through() {
        // 16 位 hex 内部 id / 短设备 id 不是 PII，保留关联能力。
        assert_eq!(redact_log_value("a1b2c3d4e5f60718"), "a1b2c3d4e5f60718");
        assert_eq!(redact_log_value("device-42"), "device-42");
        assert_eq!(redact_log_value(""), "");
        assert_eq!(redact_log_text("key=device-42 ok"), "key=device-42 ok");
    }

    #[test]
    fn realistic_keyring_and_acl_error_lines_have_no_raw_pii() {
        let phone_err =
            "keyring 读取失败，降级加密文件存储：No entry for service wxlike-desktop, key 13812345678";
        let out = redact_log_text(phone_err);
        assert!(!out.contains("13812345678"));
        assert!(out.contains("138****5678"));

        let email_err = "keyring 写入失败：failed to store alice@example.com";
        let out = redact_log_text(email_err);
        assert!(!out.contains("alice@example.com"));
        assert!(out.contains("a***@e***.com"));

        let token_err = "ACL 收紧失败：icacls 退出码 1，session=0123456789abcdef0123456789abcdef";
        let out = redact_log_text(token_err);
        assert!(!out.contains("0123456789abcdef0123456789abcdef"));
        assert!(out.contains("0123****ef"));

        // 短 id 不被抹掉，保留排障关联。
        let id_err = "keyring 删除失败：key device-42 not found";
        assert_eq!(
            redact_log_text(id_err),
            "keyring 删除失败：key device-42 not found"
        );
    }
}
