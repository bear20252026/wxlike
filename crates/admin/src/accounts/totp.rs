//! 账号存储的职责子模块（由 `accounts.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl AccountStore {
    /// 生成（或重生成）TOTP 密钥。未确认前不改变 `totp_enabled`——与平台的
    /// `totp_enable` 同一语义，避免"扫了码就以为开了"。
    pub fn totp_enroll(&self, name: &str) -> Result<String> {
        let row = self
            .row_by_name(name)?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let secret = wxlike_platform::totp_generate_secret();
        let sealed = self.secrets.seal_totp(&secret)?;
        let c = self.lock();
        let tx = c.unchecked_transaction()?;
        tx.execute(
            "UPDATE admin_accounts SET totp_secret = ?2, totp_enabled = 0, \
             totp_last_step = NULL, updated_at = ?3 WHERE id = ?1",
            params![row.id, sealed, crate::read::now_ms()],
        )?;
        // H-14：换 seed 等于换身份，旧会话和旧 step-up 必须一起失效。
        Self::revoke_mfa_bound_state(&tx, &row.id)?;
        tx.commit()?;
        Ok(secret)
    }

    /// HTTP 入口的 enroll：**覆盖既有 MFA 必须先证明持有当前凭据**（旧 TOTP 或
    /// 登录密码，任一通过）；首次绑定（尚无 secret）不要求额外凭据——调用方已是
    /// 认证后台会话。#654 HIGH 7：旧实现 `totp_enroll` 无任何凭据，持有会话的人
    /// 可直接覆盖管理员 MFA seed 并把 `totp_enabled` 清 0，等于无凭据降级。
    pub fn totp_enroll_verified(
        &self,
        name: &str,
        password: Option<&str>,
        old_code: Option<&str>,
    ) -> Result<String> {
        let row = self
            .row_by_name(name)?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let has_existing_mfa = row.totp_secret.is_some() || row.totp_enabled;
        if has_existing_mfa {
            let mut credential_ok = false;
            if let Some(code) = old_code.map(str::trim).filter(|c| !c.is_empty()) {
                if let Some(secret) = self.totp_secret(&row)? {
                    if wxlike_platform::totp_verify(&secret, code) {
                        credential_ok = true;
                    }
                }
            }
            if !credential_ok {
                if let Some(pw) = password.map(str::trim).filter(|p| !p.is_empty()) {
                    if wxlike_platform::verify_argon2id(pw, &row.pw_hash) {
                        credential_ok = true;
                    }
                }
            }
            if !credential_ok {
                return Err(AdminError::Forbidden(
                    "覆盖已绑定的 MFA 必须提供当前动态码或登录密码（不可无凭据覆盖）".into(),
                ));
            }
        }
        // 凭据通过（或首次绑定）后走统一轮换。
        self.totp_enroll(name)
    }

    /// TOTP 失败退避键（与登录的 `user:`/`ip:` 键区分，互不污染）。
    fn totp_throttle_key(name: &str) -> String {
        format!("totp:{}", name.trim().to_lowercase())
    }

    fn check_totp_throttle(&self, name: &str, now: i64) -> Result<()> {
        let key = Self::totp_throttle_key(name);
        if let Some(remaining) = self.throttle.blocked_for(&[key], now) {
            return Err(AdminError::RateLimited(format!(
                "动态码尝试过于频繁，请 {} 秒后再试",
                (remaining + 999) / 1000
            )));
        }
        Ok(())
    }

    fn record_totp_failure(&self, name: &str, now: i64) {
        let key = Self::totp_throttle_key(name);
        self.throttle.record_failure(&[key], now);
    }

    fn record_totp_success(&self, name: &str) {
        let key = Self::totp_throttle_key(name);
        self.throttle.record_success(&[key]);
    }

    /// 首码确认激活。之后所有高于 Read 的操作都要求登录时带码。
    ///
    /// 失败限流（#654 HIGH 7）；命中步在同一写事务里原子消费（`totp_last_step`），
    /// 同一 30s 步的码不能重复确认（防重放/并发双花）。
    pub fn totp_confirm(&self, name: &str, code: &str) -> Result<()> {
        let now = crate::read::now_ms();
        self.check_totp_throttle(name, now)?;
        let row = self
            .row_by_name(name)?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let secret = self
            .totp_secret(&row)?
            .ok_or_else(|| AdminError::bad_input("还没生成 TOTP 密钥，先调 enroll"))?;
        let Some(step) = wxlike_platform::totp_verify_step(&secret, code.trim()) else {
            self.record_totp_failure(name, now);
            return Err(AdminError::bad_input(
                "动态码不对（时钟偏差 30 秒内可接受）",
            ));
        };
        let c = self.lock();
        let tx = c.unchecked_transaction()?;
        // 条件 UPDATE 原子占用该步：last_step 为空或严格小于命中步才放行。
        let n = tx.execute(
            "UPDATE admin_accounts SET totp_enabled = 1, totp_last_step = ?2, updated_at = ?3 \
             WHERE id = ?1 AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            params![row.id, step as i64, now],
        )?;
        if n == 0 {
            tx.rollback()?;
            self.record_totp_failure(name, now);
            return Err(AdminError::Forbidden(
                "动态码已使用过（防重放），请使用新的动态码".into(),
            ));
        }
        // 确认 MFA 也是安全边界变化：确认前拿到的会话不能自动升级成 MFA 会话。
        Self::revoke_mfa_bound_state(&tx, &row.id)?;
        tx.commit()?;
        self.record_totp_success(name);
        Ok(())
    }

    /// 只验码、不改 MFA 开关状态。G14-01 的步进验证（step-up）用它：
    /// 敏感操作前要求"当场再验一次码"，验完只延长一个很短的窗口，
    /// 不给会话本身加永久权限。
    ///
    /// 失败计入 TOTP 退避（连续错误码会锁定 step-up，#654 HIGH 7）；命中步原子
    /// 消费，同一动态码不能在多个 step-up 窗口里重放。
    pub fn verify_second_factor(&self, name: &str, code: &str) -> Result<()> {
        let now = crate::read::now_ms();
        self.check_totp_throttle(name, now)?;
        let row = self
            .row_by_name(name)?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        if !row.totp_enabled {
            return Err(AdminError::Forbidden(
                "这个账号没开 TOTP：敏感操作要求二次验证，先 POST /api/me/totp/enroll 再 confirm"
                    .into(),
            ));
        }
        let secret = self
            .totp_secret(&row)?
            .ok_or_else(|| AdminError::bad_input("TOTP 已启用但密钥缺失，重新 enroll"))?;
        let Some(step) = wxlike_platform::totp_verify_step(&secret, code.trim()) else {
            self.record_totp_failure(name, now);
            return Err(AdminError::Forbidden(
                "动态码不对（时钟偏差 30 秒内可接受）".into(),
            ));
        };
        let c = self.lock();
        let tx = c.unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE admin_accounts SET totp_last_step = ?2 WHERE id = ?1 \
             AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            params![row.id, step as i64],
        )?;
        if n == 0 {
            tx.rollback()?;
            self.record_totp_failure(name, now);
            return Err(AdminError::Forbidden(
                "动态码已使用过（防重放），请使用新的动态码".into(),
            ));
        }
        tx.commit()?;
        self.record_totp_success(name);
        Ok(())
    }

    /// 关闭 MFA 需要当前码。理由：关 MFA 等于降低防护，未验码的会话发起它
    /// 就是现成的降级路径（"手机丢了 → 用还没验码的会话把 MFA 关掉"）。
    ///
    /// 失败限流；命中步原子消费防重放（#654 HIGH 7）。
    pub fn totp_disable(&self, name: &str, code: &str) -> Result<()> {
        let now = crate::read::now_ms();
        self.check_totp_throttle(name, now)?;
        let row = self
            .row_by_name(name)?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let secret = self
            .totp_secret(&row)?
            .ok_or_else(|| AdminError::bad_input("这个账号没有绑定 TOTP"))?;
        let Some(step) = wxlike_platform::totp_verify_step(&secret, code.trim()) else {
            self.record_totp_failure(name, now);
            return Err(AdminError::Forbidden("动态码不对".into()));
        };
        let c = self.lock();
        let tx = c.unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE admin_accounts SET totp_enabled = 0, totp_secret = NULL, \
             totp_last_step = NULL, updated_at = ?3 \
             WHERE id = ?1 AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            params![row.id, step as i64, now],
        )?;
        if n == 0 {
            tx.rollback()?;
            self.record_totp_failure(name, now);
            return Err(AdminError::Forbidden(
                "动态码已使用过（防重放），请使用新的动态码".into(),
            ));
        }
        // H-14：关闭 MFA 是降级，旧会话/旧 step-up 不能跨过这次降级继续用。
        Self::revoke_mfa_bound_state(&tx, &row.id)?;
        tx.commit()?;
        self.record_totp_success(name);
        Ok(())
    }
}
