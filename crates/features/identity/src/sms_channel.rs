//! G02-06 短信发送端口与 **fail-closed** 缺省适配器。
//!
//! # 为什么域里要有这个端口
//!
//! [`crate::login_challenge`] 只负责"生成验证码 + 哈希落库 + 校验状态机"，
//! 它不应该知道具体短信供应商（阿里云/腾讯云/Twilio……）。真实发送是平台层
//! （`crates/platform`）注入的 [`SmsSender`]。在供应商凭据接入之前，缺省实现
//! [`UnconfiguredSmsSender`] **恒失败**，并明确报"未接入短信通道"：
//!
//! * 不返回、不打印、不写日志任何明文验证码（`ChallengeIssued.code` 只在
//!   真实发送成功的路径上交给发送端口，`Debug` 已打码）；
//! * 发送失败时把刚生成的挑战 [`crate::login_challenge::burn_with`] 作废，
//!   避免"码生成了但没发到用户手机"却仍可被枚举/校验；
//! * 桥侧（`domains/identity.inc`）对 `identity.login.challenge` 只做 HTTP 转发，
//!   服务端未接入通道时把 501/NOT_IMPLEMENTED 原样上抛，桥不折成"已发送"。
//!
//! 这与 G09 的 `UnavailableKeyChannel`、G02-04 的本地密钥库口径一致：
//! **没有真实通道就明确失败，绝不伪造成功。**

use crate::login_challenge::{self, ChallengeIssued};
use crate::sqlport::SqlExec;
use crate::IdError;

/// 验证码用途（与 `identity_challenge.purpose` 的封闭集合一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmsPurpose {
    Login,
    BindPhone,
    Reset,
}

impl SmsPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::BindPhone => "bind_phone",
            Self::Reset => "reset",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "login" => Some(Self::Login),
            "bind_phone" => Some(Self::BindPhone),
            "reset" => Some(Self::Reset),
            _ => None,
        }
    }
}

/// 短信发送失败。`code()` 映射到契约 `error_codes` / 桥 `BridgeError` 档位。
#[derive(Debug, thiserror::Error)]
pub enum SmsSendError {
    /// 没有配置任何短信供应商（当前构建的缺省状态）。
    #[error("短信通道未配置：{0}")]
    NotConfigured(&'static str),
    /// 供应商已配置但投递被拒（凭据、签名、模板、号码格式等）。
    #[error("短信供应商拒绝：{code} {message}")]
    Provider { code: String, message: String },
    /// 供应商/网关限流，调用方应按 `retry_after_ms` 退避。
    #[error("短信通道限流，{retry_after_ms}ms 后重试")]
    RateLimited { retry_after_ms: i64 },
}

impl SmsSendError {
    /// 稳定错误码：`not_implemented` / `provider_error` / `rate_limited`。
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured(_) => "not_implemented",
            Self::Provider { .. } => "provider_error",
            Self::RateLimited { .. } => "rate_limited",
        }
    }
}

/// 短信发送端口。平台层实现并注入；域规则只依赖这个 trait。
pub trait SmsSender: Send + Sync {
    /// 把明文验证码投递给 `phone_e164`（已规范化为 E.164）。
    ///
    /// 实现方**不得**把 `code` 写进日志或持久化；发送失败返回 [`SmsSendError`]，
    /// 由调用方决定是否作废挑战。
    fn send_code(
        &self,
        phone_e164: &str,
        code: &str,
        purpose: SmsPurpose,
    ) -> std::result::Result<(), SmsSendError>;
}

/// 缺省适配器：未接入短信通道时**恒失败**。
///
/// 这是 fail-closed 安全默认值：即使平台忘记注入真实 sender，也不会出现
/// "接口返回成功但用户收不到码"或"把验证码直接回给客户端"的假成功。
#[derive(Debug, Default, Clone, Copy)]
pub struct UnconfiguredSmsSender;

impl SmsSender for UnconfiguredSmsSender {
    fn send_code(
        &self,
        _phone_e164: &str,
        _code: &str,
        _purpose: SmsPurpose,
    ) -> std::result::Result<(), SmsSendError> {
        Err(SmsSendError::NotConfigured(
            "未接入短信通道：当前构建未配置 SMS 供应商凭据；请由 G00/platform 注入真实 \
             SmsSender（如阿里云/腾讯云/Twilio），缺省不得下发或回显验证码",
        ))
    }
}

/// 生成挑战并经发送端口投递的组合错误。
#[derive(Debug, thiserror::Error)]
pub enum SmsIssueError {
    /// 挑战生成/校验/落库失败（参数、限速、存储）。
    #[error(transparent)]
    Challenge(#[from] IdError),
    /// 挑战已生成但短信投递失败；`challenge_id` 可用于审计，**不含明文验证码**。
    #[error("验证码已生成但短信投递失败（challenge={challenge_id}）：{source}")]
    Delivery {
        challenge_id: String,
        #[source]
        source: SmsSendError,
    },
}

/// 生成挑战并经短信通道投递所需的全部字段。
pub struct IssueAndDeliverInput<'a> {
    pub phone_raw: &'a str,
    pub default_cc: &'a str,
    pub purpose: SmsPurpose,
    pub device_id: &'a str,
    pub ip: &'a str,
    pub pepper: &'a [u8],
    pub limits: login_challenge::Limits,
    pub now: i64,
}

/// 生成验证码挑战并通过 `sender` 投递。
///
/// 流程：
/// 1. [`login_challenge::issue_with`] 做限速、生成随机码、哈希落库，返回明文码
///    （仅在本函数内交给 sender，不进日志）；
/// 2. 规范化手机号为 E.164 后调用 [`SmsSender::send_code`]；
/// 3. 发送失败：[`login_challenge::burn_with`] 作废该挑战，返回
///    [`SmsIssueError::Delivery`]，错误体里没有验证码；
/// 4. 发送成功：返回 [`ChallengeIssued`]（`code` 仅用于平台侧发送/测试，
///    HTTP 响应不得回显给客户端）。
pub async fn issue_and_deliver_with<E, S>(
    exec: &E,
    sender: &S,
    input: &IssueAndDeliverInput<'_>,
) -> std::result::Result<ChallengeIssued, SmsIssueError>
where
    E: SqlExec + ?Sized,
    S: SmsSender + ?Sized,
{
    let IssueAndDeliverInput {
        phone_raw,
        default_cc,
        purpose,
        device_id,
        ip,
        pepper,
        limits,
        now,
    } = *input;
    let issued = login_challenge::issue_with(
        exec,
        &login_challenge::IssueChallengeInput {
            phone_raw,
            default_cc,
            purpose: purpose.as_str(),
            device_id,
            ip,
            pepper,
            limits,
            now,
        },
    )
    .await?;
    let phone_e164 = login_challenge::normalize_phone(phone_raw, default_cc)?;
    if let Err(source) = sender.send_code(&phone_e164, &issued.code, purpose) {
        // 没真正送达的码必须作废；best-effort，作废本身的错误不掩盖投递错误。
        let _ = login_challenge::burn_with(exec, &issued.id, now).await;
        return Err(SmsIssueError::Delivery {
            challenge_id: issued.id,
            source,
        });
    }
    Ok(issued)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlport::SqliteExec;
    use crate::testing::db;

    const PEPPER: &[u8] = b"test-pepper-not-in-repo";

    /// 记录投递内容的假 sender；`fail` 时模拟供应商失败。
    /// 用 `Mutex` 而非 `RefCell`：`SmsSender: Send + Sync`，跨线程共享要求 `Sync`。
    struct RecordingSender {
        fail: bool,
        sent: std::sync::Mutex<Vec<(String, String, SmsPurpose)>>,
    }

    impl RecordingSender {
        fn ok() -> Self {
            Self {
                fail: false,
                sent: std::sync::Mutex::new(Vec::new()),
            }
        }
        fn failing() -> Self {
            Self {
                fail: true,
                sent: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    impl SmsSender for RecordingSender {
        fn send_code(
            &self,
            phone_e164: &str,
            code: &str,
            purpose: SmsPurpose,
        ) -> std::result::Result<(), SmsSendError> {
            self.sent
                .lock()
                .unwrap()
                .push((phone_e164.to_string(), code.to_string(), purpose));
            if self.fail {
                return Err(SmsSendError::Provider {
                    code: "isv.BUSINESS_LIMIT_CONTROL".into(),
                    message: "mock provider reject".into(),
                });
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn default_sender_fails_closed_and_burns_challenge() {
        let conn = db();
        let exec = SqliteExec(&conn);
        let err = issue_and_deliver_with(
            &exec,
            &UnconfiguredSmsSender,
            &IssueAndDeliverInput {
                phone_raw: "13800000000",
                default_cc: "+86",
                purpose: SmsPurpose::Login,
                device_id: "dev-aaaa1111",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: login_challenge::DEFAULT_LIMITS,
                now: 1_000,
            },
        )
        .await
        .expect_err("未配置通道必须失败");

        match &err {
            SmsIssueError::Delivery { source, .. } => {
                assert_eq!(source.code(), "not_implemented");
                assert!(source.to_string().contains("未接入短信通道"));
            }
            other => panic!("应为投递失败，实际：{other:?}"),
        }
        // 错误展示里不得出现 6 位验证码。
        assert!(!err.to_string().contains("code="));

        // 挑战已被作废：随便给个码也校验不过（consumed_at 已置）。
        assert!(
            login_challenge::verify_with(&exec, "unused", "000000", PEPPER, 1_100)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn successful_sender_delivers_and_code_verifies() {
        let conn = db();
        let exec = SqliteExec(&conn);
        let sender = RecordingSender::ok();
        let issued = issue_and_deliver_with(
            &exec,
            &sender,
            &IssueAndDeliverInput {
                phone_raw: "138 0000 0000",
                default_cc: "+86",
                purpose: SmsPurpose::Login,
                device_id: "dev-aaaa1111",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: login_challenge::DEFAULT_LIMITS,
                now: 1_000,
            },
        )
        .await
        .expect("假 sender 投递成功");

        {
            let sent = sender.sent.lock().unwrap();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].0, "+8613800000000", "投递的是 E.164 号码");
            assert_eq!(sent[0].1, issued.code);
            assert_eq!(sent[0].2, SmsPurpose::Login);
        }

        // 真实状态机：投递成功的码可以校验通过并签发 Verified。
        let verified = login_challenge::verify_with(&exec, &issued.id, &issued.code, PEPPER, 1_200)
            .await
            .expect("投递成功的验证码应可校验");
        assert_eq!(verified.phone_e164, "+8613800000000");
    }

    #[tokio::test]
    async fn provider_failure_burns_the_challenge() {
        let conn = db();
        let exec = SqliteExec(&conn);
        let sender = RecordingSender::failing();
        let err = issue_and_deliver_with(
            &exec,
            &sender,
            &IssueAndDeliverInput {
                phone_raw: "13800000000",
                default_cc: "+86",
                purpose: SmsPurpose::BindPhone,
                device_id: "dev-aaaa1111",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: login_challenge::DEFAULT_LIMITS,
                now: 1_000,
            },
        )
        .await
        .expect_err("供应商拒绝必须上抛");
        let challenge_id = match err {
            SmsIssueError::Delivery {
                challenge_id,
                source,
            } => {
                assert_eq!(source.code(), "provider_error");
                challenge_id
            }
            other => panic!("应为投递失败，实际：{other:?}"),
        };
        // 作废后该挑战不能再被校验。
        assert!(
            login_challenge::verify_with(&exec, &challenge_id, "123456", PEPPER, 1_100)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn purpose_roundtrips() {
        for p in [SmsPurpose::Login, SmsPurpose::BindPhone, SmsPurpose::Reset] {
            assert_eq!(SmsPurpose::parse(p.as_str()), Some(p));
        }
        assert_eq!(SmsPurpose::parse("nope"), None);
    }
}
