// Q-27 桌面半边：壳侧失败日志 PII 掩码。
//
// 单字段值脱敏的规则与实现已收敛到共享权威源 `wxlike_core::redact::redact_value`
// （服务端 `server/src/redact.rs` 也走同一实现）：同前缀/后缀保留位数、同 token
// 阈值，桌面侧不再重复维护谓词/掩码器。
//
// 与服务端不同：壳侧日志多为整句错误文本（keyring / Windows ACL 的 `{e}` Display），
// 故额外提供 [`redact_log_text`]——按非敏感字符切 token 后逐段分派给
// [`redact_log_value`]，分隔符原样保留。
// 本文件只做日志输出脱敏，不改变任何业务数据；禁止在调用点手写 `replace`。

use std::borrow::Cow;

/// 单个字段值脱敏：委托共享权威实现（邮箱 / 手机号 / 长密钥），不匹配则原样返回。
pub(crate) fn redact_log_value(value: &str) -> Cow<'_, str> {
    wxlike_core::redact::redact_value(value)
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
