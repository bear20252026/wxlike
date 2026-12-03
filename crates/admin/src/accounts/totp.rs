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
            "UPDATE admin_accounts SET totp_secret = ?2, totp_enabled = 0, updated_at = ?3 WHERE id = ?1",
            params![row.id, sealed, crate::read::now_ms()],
        )?;
        // H-14：换 seed 等于换身份，旧会话和旧 step-up 必须一起失效。
        Self::revoke_mfa_bound_state(&tx, &row.id)?;
        tx.commit()?;
        Ok(secret)
    }

    /// 首码确认激活。之后所有高于 Read 的操作都要求登录时带码。
    pub fn totp_confirm(&self, name: &str, code: &str) -> Result<()> {
        let row = self
            .row_by_name(name)?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let secret = self
            .totp_secret(&row)?
            .ok_or_else(|| AdminError::bad_input("还没生成 TOTP 密钥，先调 enroll"))?;
        if !wxlike_platform::totp_verify(&secret, code) {
            return Err(AdminError::bad_input(
                "动态码不对（时钟偏差 30 秒内可接受）",
            ));
        }
        let c = self.lock();
        let tx = c.unchecked_transaction()?;
        tx.execute(
            "UPDATE admin_accounts SET totp_enabled = 1, updated_at = ?2 WHERE id = ?1",
            params![row.id, crate::read::now_ms()],
        )?;
        // 确认 MFA 也是安全边界变化：确认前拿到的会话不能自动升级成 MFA 会话。
        Self::revoke_mfa_bound_state(&tx, &row.id)?;
        tx.commit()?;
        Ok(())
    }

    /// 只验码、不改状态。G14-01 的步进验证（step-up）用它：
    /// 敏感操作前要求"当场再验一次码"，验完只延长一个很短的窗口，
    /// 不给会话本身加永久权限。
    pub fn verify_second_factor(&self, name: &str, code: &str) -> Result<()> {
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
        if !wxlike_platform::totp_verify(&secret, code) {
            return Err(AdminError::Forbidden(
                "动态码不对（时钟偏差 30 秒内可接受）".into(),
            ));
        }
        Ok(())
    }

    /// 关闭 MFA 需要当前码。理由：关 MFA 等于降低防护，未验码的会话发起它
    /// 就是现成的降级路径（"手机丢了 → 用还没验码的会话把 MFA 关掉"）。
    pub fn totp_disable(&self, name: &str, code: &str) -> Result<()> {
        let row = self
            .row_by_name(name)?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let secret = self
            .totp_secret(&row)?
            .ok_or(AdminError::bad_input("这个账号没有绑定 TOTP"))?;
        if !wxlike_platform::totp_verify(&secret, code) {
            return Err(AdminError::Forbidden("动态码不对".into()));
        }
        let c = self.lock();
        let tx = c.unchecked_transaction()?;
        tx.execute(
            "UPDATE admin_accounts SET totp_enabled = 0, totp_secret = NULL, updated_at = ?2 WHERE id = ?1",
            params![row.id, crate::read::now_ms()],
        )?;
        // H-14：关闭 MFA 是降级，旧会话/旧 step-up 不能跨过这次降级继续用。
        Self::revoke_mfa_bound_state(&tx, &row.id)?;
        tx.commit()?;
        Ok(())
    }
}
