//! 启动期集中密钥加载与校验（#680 PR-B）。
//!
//! 取代散落在 `server/src/main.rs::check_secrets` 的分散 `std::env::var` 清单：
//! 生产启动走 [`AppSecrets::from_env`] **严格 fail-closed**（缺失/过短即 Err，
//! 错误只列变量名与原因，**绝不回显值**）；显式开发/CI 分支走
//! [`AppSecrets::from_env_dev_allow_missing`]，由 binary 在 `WXLIKE_DEV_INSECURE=1`
//! 时调用，mount 层保留既有的随机/内置开发兜底。
//!
//! `Debug` 手工实现为全字段 `<redacted>`，避免 `{:?}` / `tracing` 意外打印密钥。

use std::fmt;

/// media 签名密钥最小字节数。必须与 `server/src/media_mount.rs::MIN_SECRET_BYTES`
/// 保持一致（media 域装配处另有一道同值长度闸）。
pub const MIN_MEDIA_SECRET_BYTES: usize = 32;

/// 密钥加载/校验错误。只携带变量名与长度等非敏感信息，**绝不包含密钥值**。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretsError {
    /// 必填变量缺失或为纯空白。
    Missing { key: &'static str },
    /// 密钥长度不足（只报要求/实际字节数，不报内容）。
    TooShort {
        key: &'static str,
        min_bytes: usize,
        actual_bytes: usize,
    },
}

impl fmt::Display for SecretsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecretsError::Missing { key } => write!(
                f,
                "必填密钥环境变量 {key} 缺失或为空白：拒绝启动（错误信息不回显密钥值）"
            ),
            SecretsError::TooShort {
                key,
                min_bytes,
                actual_bytes,
            } => write!(
                f,
                "密钥 {key} 长度不足：至少 {min_bytes} 字节，当前 {actual_bytes} 字节"
            ),
        }
    }
}

impl std::error::Error for SecretsError {}

/// 启动期一次性加载的服务端密钥集合。
///
/// 六个必填项为 `String`（[`AppSecrets::from_env`] 成功后必非空）；两个可选项为
/// `Option<String>`。生产 binary 在 `run()` 严格加载后经
/// `start_stack_with_secrets` 一次注入，组合根把它传给 platform options、
/// media/identity/commerce/discovery 各 mount 消费；mount 不再各自 `std::env::var`
/// 读取这些密钥（`assemble` 兼容包装仅供测试/直接装配使用）。
#[derive(Clone)]
pub struct AppSecrets {
    pub live_ingest_secret: String,
    pub media_secret: String,
    pub payment_webhook_secret: String,
    pub identity_pepper: String,
    pub qr_signing_key: String,
    pub payment_confirm_key: String,
    pub admin_token: Option<String>,
    pub video_callback_token: Option<String>,
}

impl fmt::Debug for AppSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 任何字段都不得打印真实值；可选字段也只标 redacted，避免泄漏。
        f.debug_struct("AppSecrets")
            .field("live_ingest_secret", &"<redacted>")
            .field("media_secret", &"<redacted>")
            .field("payment_webhook_secret", &"<redacted>")
            .field("identity_pepper", &"<redacted>")
            .field("qr_signing_key", &"<redacted>")
            .field("payment_confirm_key", &"<redacted>")
            .field("admin_token", &"<redacted>")
            .field("video_callback_token", &"<redacted>")
            .finish()
    }
}

impl AppSecrets {
    /// 生产启动：从进程环境严格加载并校验全部必填密钥。
    pub fn from_env() -> Result<Self, SecretsError> {
        Self::load(&|key| std::env::var(key).ok(), true)
    }

    /// 显式开发/CI 分支（`WXLIKE_DEV_INSECURE=1`）：缺失必填项不报错，缺失项以空串
    /// 占位（**不得**作为生产密钥来源）；但"配了却过短"等畸形配置仍报错，避免静默
    /// 忽略明显笔误。生产启动必须走 [`Self::from_env`]。
    pub fn from_env_dev_allow_missing() -> Result<Self, SecretsError> {
        Self::load(&|key| std::env::var(key).ok(), false)
    }

    /// 纯加载逻辑：`get` 读取器可在单测中替换为 HashMap，避免并行测试竞争进程 env。
    /// `strict=true` 时缺失必填项即 [`SecretsError::Missing`]；`false` 时填空串占位。
    fn load<F>(get: &F, strict: bool) -> Result<Self, SecretsError>
    where
        F: Fn(&str) -> Option<String>,
    {
        // (变量名, 最小字节数)；0 表示仅要求非空。
        const REQUIRED: &[(&str, usize)] = &[
            ("WXLIKE_LIVE_INGEST_SECRET", 0),
            ("WXLIKE_MEDIA_SECRET", MIN_MEDIA_SECRET_BYTES),
            ("WXLIKE_PAYMENT_WEBHOOK_SECRET", 0),
            ("WXLIKE_IDENTITY_PEPPER", 0),
            ("WXLIKE_QR_SIGNING_KEY", 0),
            ("WXLIKE_PAYMENT_CONFIRM_KEY", 0),
        ];

        let mut values = Vec::with_capacity(REQUIRED.len());
        for (key, min_bytes) in REQUIRED {
            let raw = get(key);
            let trimmed = raw
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            match trimmed {
                Some(value) => {
                    if *min_bytes > 0 && value.len() < *min_bytes {
                        return Err(SecretsError::TooShort {
                            key,
                            min_bytes: *min_bytes,
                            actual_bytes: value.len(),
                        });
                    }
                    values.push(value.to_string());
                }
                None => {
                    if strict {
                        return Err(SecretsError::Missing { key });
                    }
                    // 开发分支占位：空串明确表示"未配置"，mount 层走随机/内置兜底。
                    values.push(String::new());
                }
            }
        }

        Ok(Self {
            live_ingest_secret: values[0].clone(),
            media_secret: values[1].clone(),
            payment_webhook_secret: values[2].clone(),
            identity_pepper: values[3].clone(),
            qr_signing_key: values[4].clone(),
            payment_confirm_key: values[5].clone(),
            admin_token: optional_secret(get("WXLIKE_ADMIN_TOKEN")),
            video_callback_token: optional_secret(get("WXLIKE_VIDEO_CALLBACK_TOKEN")),
        })
    }
}

/// 可选密钥：空白视为未配置（`None`），否则 trim 后保留。
fn optional_secret(raw: Option<String>) -> Option<String> {
    raw.map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 测试读取器：不触碰进程全局 env，避免并行测试互相污染。
    fn reader<'a>(
        map: &'a HashMap<&'static str, &'static str>,
    ) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| map.get(key).map(|value| (*value).to_string())
    }

    fn valid_map() -> HashMap<&'static str, &'static str> {
        let mut map = HashMap::new();
        map.insert("WXLIKE_LIVE_INGEST_SECRET", "live-secret-value-0001");
        map.insert(
            "WXLIKE_MEDIA_SECRET",
            "0123456789abcdef0123456789abcdef", // 32 字节
        );
        map.insert("WXLIKE_PAYMENT_WEBHOOK_SECRET", "pay-webhook-value-0002");
        map.insert("WXLIKE_IDENTITY_PEPPER", "identity-pepper-value-0003");
        map.insert("WXLIKE_QR_SIGNING_KEY", "qr-signing-key-value-0004");
        map.insert("WXLIKE_PAYMENT_CONFIRM_KEY", "payment-confirm-key-0005");
        map
    }

    #[test]
    fn valid_all_required_loads_with_optional_none() {
        let map = valid_map();
        let secrets = AppSecrets::load(&reader(&map), true).unwrap();
        assert_eq!(secrets.media_secret.len(), MIN_MEDIA_SECRET_BYTES);
        assert_eq!(secrets.live_ingest_secret, "live-secret-value-0001");
        assert!(secrets.admin_token.is_none());
        assert!(secrets.video_callback_token.is_none());
    }

    #[test]
    fn missing_each_required_errors_and_never_echoes_value() {
        for key in [
            "WXLIKE_LIVE_INGEST_SECRET",
            "WXLIKE_MEDIA_SECRET",
            "WXLIKE_PAYMENT_WEBHOOK_SECRET",
            "WXLIKE_IDENTITY_PEPPER",
            "WXLIKE_QR_SIGNING_KEY",
            "WXLIKE_PAYMENT_CONFIRM_KEY",
        ] {
            let mut map = valid_map();
            map.remove(key);
            let err = AppSecrets::load(&reader(&map), true).unwrap_err();
            assert_eq!(err, SecretsError::Missing { key });
            let rendered = err.to_string();
            assert!(rendered.contains(key));
            // 错误文本绝不能包含任何真实密钥值。
            for secret in [
                "live-secret-value-0001",
                "0123456789abcdef0123456789abcdef",
                "pay-webhook-value-0002",
                "identity-pepper-value-0003",
                "qr-signing-key-value-0004",
                "payment-confirm-key-0005",
            ] {
                assert!(!rendered.contains(secret), "错误不得回显密钥值: {secret}");
            }
        }
    }

    #[test]
    fn blank_value_treated_as_missing() {
        let mut map = valid_map();
        map.insert("WXLIKE_IDENTITY_PEPPER", "   ");
        let err = AppSecrets::load(&reader(&map), true).unwrap_err();
        assert_eq!(
            err,
            SecretsError::Missing {
                key: "WXLIKE_IDENTITY_PEPPER"
            }
        );
    }

    #[test]
    fn media_secret_too_short_errors_with_length_only() {
        let mut map = valid_map();
        map.insert("WXLIKE_MEDIA_SECRET", "short");
        let err = AppSecrets::load(&reader(&map), true).unwrap_err();
        assert_eq!(
            err,
            SecretsError::TooShort {
                key: "WXLIKE_MEDIA_SECRET",
                min_bytes: MIN_MEDIA_SECRET_BYTES,
                actual_bytes: 5,
            }
        );
        assert!(!err.to_string().contains("short"));
    }

    #[test]
    fn optional_tokens_load_when_present() {
        let mut map = valid_map();
        map.insert("WXLIKE_ADMIN_TOKEN", "  admin-token-value  ");
        map.insert("WXLIKE_VIDEO_CALLBACK_TOKEN", "video-callback-value");
        let secrets = AppSecrets::load(&reader(&map), true).unwrap();
        assert_eq!(secrets.admin_token.as_deref(), Some("admin-token-value"));
        assert_eq!(
            secrets.video_callback_token.as_deref(),
            Some("video-callback-value")
        );
    }

    #[test]
    fn debug_never_contains_secret_values() {
        let map = valid_map();
        let secrets = AppSecrets::load(&reader(&map), true).unwrap();
        let debug = format!("{secrets:?}");
        assert!(debug.contains("redacted"));
        assert!(!debug.contains("live-secret-value-0001"));
        assert!(!debug.contains("identity-pepper-value-0003"));
        assert!(!debug.contains("0123456789abcdef0123456789abcdef"));
    }

    #[test]
    fn dev_allow_missing_loads_empty_placeholders() {
        let empty: HashMap<&'static str, &'static str> = HashMap::new();
        let secrets = AppSecrets::load(&reader(&empty), false).unwrap();
        assert!(secrets.live_ingest_secret.is_empty());
        assert!(secrets.media_secret.is_empty());
        assert!(secrets.admin_token.is_none());
    }

    #[test]
    fn dev_branch_still_rejects_short_media_secret() {
        let mut map = valid_map();
        map.insert("WXLIKE_MEDIA_SECRET", "too-short");
        let err = AppSecrets::load(&reader(&map), false).unwrap_err();
        assert!(matches!(err, SecretsError::TooShort { .. }));
    }
}
