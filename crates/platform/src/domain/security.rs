//! P4 账号安全（ADR-3 / 合同 §3.1）：argon2id 密码升级 + TOTP 2FA。
//!
//! **argon2id 透明升级**：存量用户仍是 PBKDF2 哈希（`pw_algo='pbkdf2'`）；
//! 登录成功后即时重哈希为 argon2id（`pw_algo='argon2id'`）——用户无感，下次
//! 登录走新算法。新注册一律 argon2id。`verify_credentials` 按 `pw_algo`
//! 分派，两代算法共存。
//!
//! **TOTP 2FA**：`enable` 生成 base32 密钥返回（客户端录进验证器），
//! `confirm` 用首个验证码确认激活；激活后 `verify_credentials` 要求验证码。
//! 备用恢复码属 P6（与恢复码找回一起）。
//!
//! **领域层**：本模块含 `impl Platform`（口令透明升级、TOTP 开关）与纯算法
//! 函数（argon2id 哈希/校验、TOTP 生成/校验）。它原来住在 crate 根——那是
//! handler 层的位置，于是「handler 不碰 SQL」这条编译期保证对它无效：
//! `impl Platform` 里的 SQL 也只能经 `self.db().acquire()` 异步端口访问。
//! 搬进 `domain` 后，handler 只能调方法，看不到 SQL。

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use argon2::PasswordHash;

use crate::domain::repo::users::{
    confirm_totp_step, consume_totp_step, disable_totp_step, BackendUsersRepo,
};
use crate::error::{PlatformError, Result};
use crate::Platform;

/// argon2id 参数（默认 OWASP 配置：m=19MiB, t=2, p=1 由 crate 默认给出）。
fn argon2() -> Argon2<'static> {
    Argon2::default()
}

/// argon2id 哈希（PHC 字符串格式，自带盐与参数）。
pub fn hash_argon2id(password: &str) -> Result<String> {
    // argon2 0.6 / password-hash 0.6：`hash_password` 不再接收 `SaltString`，
    // 由库用系统安全随机源自动生成推荐长度盐并写入 PHC 字符串；PHC 格式与
    // `verify_argon2id` 校验行为不变，失败仍映射为公开的 BadInput("hash failure")。
    argon2()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|_| PlatformError::BadInput("hash failure"))
}

pub fn verify_argon2id(password: &str, phc: &str) -> bool {
    PasswordHash::new(phc)
        .map(|parsed| {
            argon2()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

/// TOTP 密钥生成：base32（标准验证器 App 兼容）。
pub fn totp_generate_secret() -> String {
    totp_rs::Secret::generate_secret().to_encoded().to_string()
}

/// 校验 6 位验证码（±1 步时钟容差，标准做法）。
pub fn totp_verify(secret_base32: &str, code: &str) -> bool {
    totp_verify_step(secret_base32, code).is_some()
}

/// 校验验证码并返回**命中的时间步**（`unix_seconds / 30`），不匹配返回 `None`。
///
/// 与 [`totp_verify`] 同一套 ±1 步容差，但把命中步暴露给调用方做**一次性/重放
/// 防护**：服务端记录已消费的最大步，`matched_step <= last_consumed_step` 即判重放
/// （#654 HIGH 7：旧实现只返回 bool，同一 30s 步内的码可被反复提交）。
pub fn totp_verify_step(secret_base32: &str, code: &str) -> Option<u64> {
    // 构造失败一律 fail-closed 返回 None（视为验证码不匹配），不用 `.ok()` 吞错。
    let secret = match totp_rs::Secret::Encoded(secret_base32.to_string()).to_bytes() {
        Ok(secret) => secret,
        Err(_) => return None,
    };
    let totp = match totp_rs::TOTP::new(totp_rs::Algorithm::SHA1, 6, 1, 30, secret) {
        Ok(totp) => totp,
        Err(_) => return None,
    };
    let code = code.trim();
    let now_secs = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration.as_secs(),
        Err(_) => return None,
    };
    let current_step = now_secs / 30;
    // 与 check_current(skew=1) 等价：当前步 ±1。逐一生成比对，返回命中步。
    [
        current_step.saturating_sub(1),
        current_step,
        current_step.saturating_add(1),
    ]
    .into_iter()
    .find(|&step| totp.generate(step.saturating_mul(30)) == code)
}

/// 统一 TOTP 核验 + 原子防重放消费的错误分流（#669 #3/#11）。
///
/// Admin 与平台普通用户共用同一套语义：验证码本身错误、命中步已被消费
/// （同时间窗重放/并发双花）、消费写库失败三者明确区分，调用方据此计失败
/// 限流、审计与回滚。
#[derive(Debug)]
pub enum TotpConsumeError<E> {
    /// 验证码不匹配（调用方应计失败限流/审计）。
    InvalidCode,
    /// 命中时间步已被消费（条件 UPDATE 影响 0 行）：重放或并发同码双花。
    Replayed,
    /// 消费写库失败（调用方事务应回滚）。
    Consume(E),
}

/// 统一 TOTP 核验 + 原子消费入口（Admin `accounts` 与平台 `security` 共用）。
///
/// 调用方在自己的写事务/连接里提供 `consume(step)`：执行条件 UPDATE
/// `... SET totp_last_step = ?step WHERE id = ? AND (totp_last_step IS NULL OR
/// totp_last_step < ?step)` 并返回是否赢得消费权（影响行数 == 1）。本函数负责：
/// 1. 用平台统一的 ±1 步容差核验验证码并取出命中步（[`totp_verify_step`]）；
/// 2. 调 `consume(step)` 做原子条件写（SQLite/PG 同构，见
///    `crate::domain::repo::users::consume_totp_step`）；
/// 3. 把"码错"与"重放/并发双花"分流，避免两套语义各自复制。
pub async fn verify_and_consume_totp_step<F, Fut, E>(
    secret_base32: &str,
    code: &str,
    consume: F,
) -> std::result::Result<u64, TotpConsumeError<E>>
where
    F: FnOnce(u64) -> Fut,
    Fut: std::future::Future<Output = std::result::Result<bool, E>>,
{
    let Some(step) = totp_verify_step(secret_base32, code) else {
        return Err(TotpConsumeError::InvalidCode);
    };
    match consume(step).await {
        Ok(true) => Ok(step),
        Ok(false) => Err(TotpConsumeError::Replayed),
        Err(e) => Err(TotpConsumeError::Consume(e)),
    }
}

const TOTP_SECRET_MAX: usize = 128;

impl Platform {
    /// 登录成功的透明升级：PBKDF2 → argon2id。
    pub(crate) async fn upgrade_password_to_argon2id(
        &self,
        user_id: &str,
        password: &str,
    ) -> Result<()> {
        let phc = hash_argon2id(password)?;
        let c = self.db().acquire();
        BackendUsersRepo::new(&c)
            .update_password_hash(user_id, &phc)
            .await?;
        Ok(())
    }

    pub(crate) async fn totp_secret_of(&self, user_id: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        BackendUsersRepo::new(&c).totp_secret(user_id).await
    }

    pub(crate) async fn totp_enabled(&self, user_id: &str) -> Result<bool> {
        let c = self.db().acquire();
        BackendUsersRepo::new(&c).totp_enabled(user_id).await
    }

    /// 生成（或重生成）TOTP 密钥；未确认前不改变 `totp_enabled`。
    pub(crate) async fn totp_enable(&self, user_id: &str) -> Result<String> {
        let user_id = crate::validate::id(user_id)?;
        let secret = totp_generate_secret();
        if secret.len() > TOTP_SECRET_MAX {
            return Err(PlatformError::BadInput("secret too long"));
        }
        let c = self.db().acquire();
        BackendUsersRepo::new(&c)
            .set_totp_secret(user_id, &secret)
            .await?;
        Ok(secret)
    }

    /// 首码确认激活：核验 + 原子消费时间步 + 置 `totp_enabled=1` 在同一条
    /// 条件 UPDATE 内完成（#669 #11），同一步码不能重复确认。
    pub(crate) async fn totp_confirm(&self, user_id: &str, code: &str) -> Result<()> {
        let secret = self
            .totp_secret_of(user_id)
            .await?
            .ok_or(PlatformError::NotFound)?;
        let c = self.db().acquire();
        match verify_and_consume_totp_step(&secret, code, |step| {
            confirm_totp_step(&c, user_id, step)
        })
        .await
        {
            Ok(_) => Ok(()),
            Err(TotpConsumeError::InvalidCode) => Err(PlatformError::BadInput("invalid code")),
            Err(TotpConsumeError::Replayed) => {
                Err(PlatformError::Conflict("totp code already used".into()))
            }
            Err(TotpConsumeError::Consume(e)) => Err(e),
        }
    }

    /// 关闭 2FA：核验 + 原子消费时间步 + 清空密钥/复位在同一条条件 UPDATE 内
    /// 完成（#669 #11）；同一步码重放被拒。
    pub(crate) async fn totp_disable(&self, user_id: &str, code: &str) -> Result<()> {
        let secret = self
            .totp_secret_of(user_id)
            .await?
            .ok_or(PlatformError::NotFound)?;
        let c = self.db().acquire();
        match verify_and_consume_totp_step(&secret, code, |step| {
            disable_totp_step(&c, user_id, step)
        })
        .await
        {
            Ok(_) => Ok(()),
            Err(TotpConsumeError::InvalidCode) => Err(PlatformError::Forbidden),
            Err(TotpConsumeError::Replayed) => {
                Err(PlatformError::Conflict("totp code already used".into()))
            }
            Err(TotpConsumeError::Consume(e)) => Err(e),
        }
    }

    /// 敏感操作的**身份确认**：当前第二因子或密码，任一通过即可（issue #5）。
    ///
    /// 用途是"已启用 2FA 之后重新 enroll"。没有这一步，持有 Bearer 的人可以直接
    /// 调 `/api/2fa/enable` —— 它会把 `totp_secret` 换成新的并把
    /// `totp_enabled` 清成 0，二次认证就被悄悄关掉了，接着生成恢复码、重置密码、
    /// 踢掉原用户的所有会话。
    ///
    /// 两个都为空的调用返回 `false`（不是"通过"）：不能因为调用方忘了带凭据
    /// 就当成验证成功。
    pub(crate) async fn confirm_identity(
        &self,
        user_id: &str,
        code: &str,
        password: &str,
    ) -> Result<bool> {
        if !code.is_empty() {
            if let Some(secret) = self.totp_secret_of(user_id).await? {
                // 身份确认同样原子消费时间步（#669 #11）：同一动态码不得跨
                // 确认/重 enroll 复用；码错或重放都落到密码因子继续判定。
                let c = self.db().acquire();
                if verify_and_consume_totp_step(&secret, code, |step| {
                    consume_totp_step(&c, user_id, step)
                })
                .await
                .is_ok()
                {
                    return Ok(true);
                }
            }
        }
        if !password.is_empty() {
            let name = self.profile_of(user_id).await?.name;
            if let Some(uid) = self.verify_credentials(&name, password).await? {
                return Ok(uid == user_id);
            }
        }
        Ok(false)
    }

    /// 2FA 校验（登录路径调用）：未启用 → Ok(())；启用 → 验证码必须正确且
    /// 时间步未被消费过（#669 #11 防重放）。核验与原子消费走共享原语
    /// [`verify_and_consume_totp_step`]，与 Admin 登录同一套语义。
    pub(crate) async fn totp_check_login(&self, user_id: &str, code: Option<&str>) -> Result<()> {
        if !self.totp_enabled(user_id).await? {
            return Ok(());
        }
        let Some(code) = code else {
            return Err(PlatformError::BadInput("totp code required"));
        };
        let secret = self
            .totp_secret_of(user_id)
            .await?
            .ok_or(PlatformError::NotFound)?;
        let outcome = {
            let c = self.db().acquire();
            verify_and_consume_totp_step(&secret, code, |step| consume_totp_step(&c, user_id, step))
                .await
        };
        match outcome {
            Ok(_) => Ok(()),
            Err(TotpConsumeError::InvalidCode) => {
                self.audit(user_id, "user.login", user_id, "2fa failed")
                    .await;
                Err(PlatformError::BadInput("invalid totp code"))
            }
            Err(TotpConsumeError::Replayed) => {
                self.audit(user_id, "user.login", user_id, "2fa replay rejected")
                    .await;
                Err(PlatformError::BadInput("totp code already used"))
            }
            Err(TotpConsumeError::Consume(e)) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params;
    use crate::Platform;

    /// P4 透明升级 + AR-3/H-3：注册即 argon2id（不再有 PBKDF2 窗口期）；
    /// 人造一行**遗留** pbkdf2 用户，首次登录仍透明升级、旧密码继续可用。
    #[tokio::test]
    async fn argon2_transparent_upgrade_on_login() {
        let p = Platform::in_memory().unwrap();
        let _uid = p.register("alice", "pw").await.unwrap();

        async fn algo(p: &Platform, name: &str) -> String {
            p.db()
                .acquire()
                .query_row(
                    "SELECT pw_algo FROM users WHERE name = ?1",
                    params![name],
                    |r| r.get::<_, String>(0),
                )
                .await
                .unwrap()
        }
        // AR-3/H-3（第四轮审计）：注册是最后一个还在写 PBKDF2 的口令产生点，
        // 现在与文档声明一致——"新注册一律 argon2id"
        assert_eq!(algo(&p, "alice").await, "argon2id", "注册即 argon2id");

        // 遗留路径：老库里 pbkdf2 行的透明升级仍要工作
        let (salt, hash) =
            crate::auth::hash_password("legacy-pw", crate::auth::DEFAULT_ROUNDS).unwrap();
        p.db()
            .acquire()
            .execute(
                "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, pw_algo, created_at)
                 VALUES('legacy01', 'bob', ?1, ?2, ?3, 'pbkdf2', 0)",
                params![salt, hash, crate::auth::DEFAULT_ROUNDS as i64],
            )
            .await
            .unwrap();
        assert_eq!(algo(&p, "bob").await, "pbkdf2", "人造遗留行");
        assert_eq!(
            p.verify_credentials("bob", "legacy-pw")
                .await
                .unwrap()
                .unwrap(),
            "legacy01"
        );
        assert_eq!(algo(&p, "bob").await, "argon2id", "首次登录成功即透明升级");
        assert_eq!(
            p.verify_credentials("bob", "legacy-pw")
                .await
                .unwrap()
                .unwrap(),
            "legacy01",
            "升级后旧密码仍可登录"
        );
        assert_eq!(p.verify_credentials("alice", "wrong").await.unwrap(), None);
    }

    #[tokio::test]
    async fn totp_login_gate_full_db_path() {
        let p = Platform::in_memory().unwrap();
        let uid = p.register("bob", "pw").await.unwrap();

        // 未启用：登录门直接放行
        p.verify_credentials("bob", "pw").await.unwrap().unwrap();
        p.totp_check_login(&uid, None).await.unwrap();

        // enable：生成密钥，未确认前不激活
        let secret = p.totp_enable(&uid).await.unwrap();
        assert!(!p.totp_enabled(&uid).await.unwrap());

        // 错误码无法确认激活
        assert!(
            p.totp_confirm(&uid, "000000").await.is_err() || {
                // 000000 恰为当前码的几率极低；若偶合则换下一步重试语义不符
                // ——这里直接用正确码继续
                false
            }
        );

        let totp = totp_rs::TOTP::new(
            totp_rs::Algorithm::SHA1,
            6,
            1,
            30,
            totp_rs::Secret::Encoded(secret.clone()).to_bytes().unwrap(),
        )
        .unwrap();
        // 防重放要求各路径消费严格递增的时间步；同一 30s 窗口内用 -1/0/+1 步
        // 三个合法码依次走 confirm -> login -> disable（±1 容差内）。
        let code_at_offset = |offset: i64| {
            let now_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let step = (now_secs / 30) as i64 + offset;
            totp.generate(step.saturating_mul(30) as u64)
        };
        let code_prev = code_at_offset(-1);
        let code_cur = code_at_offset(0);
        let code_next = code_at_offset(1);

        // confirm 消费 -1 步
        p.totp_confirm(&uid, &code_prev).await.unwrap();
        assert!(p.totp_enabled(&uid).await.unwrap());

        // 登录门：无码拒绝，确定错码拒绝
        assert!(p.totp_check_login(&uid, None).await.is_err());
        assert!(p.totp_check_login(&uid, Some("abcdef")).await.is_err());
        // confirm 已消费 -1 步：同一码登录必须被防重放拒绝
        assert!(p.totp_check_login(&uid, Some(&code_prev)).await.is_err());
        // 当前步码登录成功（消费 0 步）
        p.totp_check_login(&uid, Some(&code_cur)).await.unwrap();
        // 同一步码再次登录 = 重放，必须拒绝
        assert!(p.totp_check_login(&uid, Some(&code_cur)).await.is_err());

        // disable 需更新的 +1 步码；之后无码放行
        p.totp_disable(&uid, &code_next).await.unwrap();
        assert!(!p.totp_enabled(&uid).await.unwrap());
        p.totp_check_login(&uid, None).await.unwrap();
    }

    /// #669 #11 回归：普通用户登录 2FA 必须原子消费 `totp_last_step`，
    /// 同一时间窗码第二次登录被拒；仓储条件写顺序证明并发同码只成功一次。
    #[tokio::test]
    async fn totp_login_replay_same_step_rejected_and_consume_is_atomic() {
        use crate::domain::repo::users::consume_totp_step;

        let p = Platform::in_memory().unwrap();
        let uid = p.register("replay", "pw").await.unwrap();
        let secret = p.totp_enable(&uid).await.unwrap();
        let totp = totp_rs::TOTP::new(
            totp_rs::Algorithm::SHA1,
            6,
            1,
            30,
            totp_rs::Secret::Encoded(secret.clone()).to_bytes().unwrap(),
        )
        .unwrap();
        // confirm 与 login 必须消费严格递增的时间步：同一 30s 窗口内用 -1/0。
        let code_at_offset = |offset: i64| {
            let now_step = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 30;
            let step = now_step as i64 + offset;
            (step as u64, totp.generate(step.saturating_mul(30) as u64))
        };
        let (_, code_confirm) = code_at_offset(-1);
        p.totp_confirm(&uid, &code_confirm).await.unwrap();

        // 第一次登录消费 0 步成功，第二次同码重放被拒。
        let (login_step, code_login) = code_at_offset(0);
        p.totp_check_login(&uid, Some(&code_login)).await.unwrap();
        let err = p
            .totp_check_login(&uid, Some(&code_login))
            .await
            .unwrap_err();
        assert!(matches!(err, PlatformError::BadInput(_)), "{err:?}");

        // 仓储层条件写：已消费步第二次影响 0 行（SQLite 顺序证明；PG 由
        // postgres_totp_step_consume_is_atomic_and_rejects_replay 覆盖）。
        let c = p.db().acquire();
        assert!(
            !consume_totp_step(&c, &uid, login_step).await.unwrap(),
            "已消费步不得再次赢得消费权"
        );
    }

    #[tokio::test]
    async fn totp_skew_rejects_old_step_codes() {
        // ±1 步容差：90s 前（3 步外）的码必须被拒
        let secret = totp_generate_secret();
        let totp = totp_rs::TOTP::new(
            totp_rs::Algorithm::SHA1,
            6,
            1,
            30,
            totp_rs::Secret::Encoded(secret.clone()).to_bytes().unwrap(),
        )
        .unwrap();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        // 90 秒前 = 3 步外（skew=1 只容 ±30s），必须被拒
        let old_code = totp.generate(u64::try_from(now - 90).unwrap());
        let cur_code = totp.generate_current().unwrap();
        assert!(!totp_verify(&secret, &old_code), "3 步外必须拒绝");
        assert!(totp_verify(&secret, &cur_code));

        // **真正的回归点**：±1 步（±30s）必须被接受。
        // 修复前用的是不带容差的比较，"90s 前被拒 + 当前通过"在修复前后都成立，
        // 所以只断言那两条的测试拦不住这个 bug 回归。
        let prev_code = totp.generate(u64::try_from(now - 30).unwrap());
        let next_code = totp.generate(u64::try_from(now + 30).unwrap());
        assert!(
            totp_verify(&secret, &prev_code),
            "-1 步必须接受（时钟慢一步）"
        );
        assert!(
            totp_verify(&secret, &next_code),
            "+1 步必须接受（时钟快一步）"
        );
    }

    #[tokio::test]
    async fn argon2id_roundtrip_and_rejection() {
        let phc = hash_argon2id("s3cret").unwrap();
        assert!(phc.starts_with("$argon2id$"), "PHC format: {phc}");
        assert!(verify_argon2id("s3cret", &phc));
        assert!(!verify_argon2id("s3cretX", &phc));
        // PHC 自带随机盐：同密码两次哈希不同
        assert_ne!(hash_argon2id("s3cret").unwrap(), phc);
    }

    #[tokio::test]
    async fn totp_roundtrip_and_bad_code() {
        let secret = totp_generate_secret();
        assert!(!secret.is_empty());
        // 当前码可验证（时间窗口内生成即校验）
        let totp = totp_rs::TOTP::new(
            totp_rs::Algorithm::SHA1,
            6,
            1,
            30,
            totp_rs::Secret::Encoded(secret.clone()).to_bytes().unwrap(),
        )
        .unwrap();
        let code = totp.generate_current().unwrap();
        assert!(totp_verify(&secret, &code));
        assert!(!totp_verify(&secret, "000000") || code == "000000");
        assert!(!totp_verify(&secret, "abc"));
    }

    #[tokio::test]
    async fn totp_verify_step_reports_matched_step_and_rejects_garbage() {
        let secret = totp_generate_secret();
        let totp = totp_rs::TOTP::new(
            totp_rs::Algorithm::SHA1,
            6,
            1,
            30,
            totp_rs::Secret::Encoded(secret.clone()).to_bytes().unwrap(),
        )
        .unwrap();
        let code = totp.generate_current().unwrap();
        let step = totp_verify_step(&secret, &code).expect("当前码必须命中某一步");
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(
            step == now_secs / 30 || step == now_secs / 30 - 1 || step == now_secs / 30 + 1,
            "命中步应在当前步 ±1：{step}"
        );
        assert!(totp_verify_step(&secret, "000000").is_none() || code == "000000");
        assert!(totp_verify_step(&secret, "abc").is_none());
    }
}
