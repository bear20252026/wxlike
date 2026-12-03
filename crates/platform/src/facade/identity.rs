//! 账号身份与会话：凭据换 token、会话吊销/签发、推送设备目录、密码找回。

use crate::error::Result;
use crate::Platform;

/// Account 门面的会话切片：凭据换身份、退出登录。
pub trait AccountSessions {
    /// 凭据 → 用户 id。`None` 表示凭据无效、过期或已吊销。
    fn lookup_token(&self, token: &str) -> Result<Option<String>>;

    /// 吊销一条会话（按原始 token）。
    fn revoke_session(&self, token: &str) -> Result<()>;

    /// 列出该用户的会话；`current_token` 标出“当前会话”。
    fn sessions_of(&self, user_id: &str, current_token: &str) -> Result<Vec<crate::SessionRow>>;

    /// 按 `sid` 吊销一条会话；`false` = 本来就不存在/已吊销。
    fn revoke_session_by_sid(&self, user_id: &str, sid: &str) -> Result<bool>;

    /// 吊销除当前 token 外的全部会话，返回吊销条数。
    fn revoke_other_sessions(&self, user_id: &str, keep_token: &str) -> Result<usize>;

    /// 签发一条会话（登录/内部签发共用），返回原始 token。
    fn create_session(&self, user_id: &str, ttl_ms: u64) -> Result<String>;

    /// 带设备信息的会话签发：设备目录与「当前设备」标记由这一层落。
    fn create_session_for_device(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device_id: &str,
        device_name: &str,
        ip: &str,
    ) -> Result<String>;
}

impl AccountSessions for Platform {
    fn lookup_token(&self, token: &str) -> Result<Option<String>> {
        Platform::lookup_token(self, token)
    }

    fn revoke_session(&self, token: &str) -> Result<()> {
        Platform::revoke_session(self, token)
    }

    fn sessions_of(&self, user_id: &str, current_token: &str) -> Result<Vec<crate::SessionRow>> {
        Platform::sessions_of(self, user_id, current_token)
    }

    fn revoke_session_by_sid(&self, user_id: &str, sid: &str) -> Result<bool> {
        Platform::revoke_session_by_sid(self, user_id, sid)
    }

    fn revoke_other_sessions(&self, user_id: &str, keep_token: &str) -> Result<usize> {
        Platform::revoke_other_sessions(self, user_id, keep_token)
    }

    fn create_session(&self, user_id: &str, ttl_ms: u64) -> Result<String> {
        Platform::create_session(self, user_id, ttl_ms)
    }

    fn create_session_for_device(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device_id: &str,
        device_name: &str,
        ip: &str,
    ) -> Result<String> {
        Platform::create_session_for_device(self, user_id, ttl_ms, device_id, device_name, ip)
    }
}

/// Account 门面的设备目录切片：推送面要知道"这个人有哪些设备"。
pub trait AccountDevices {
    fn devices_of(&self, user_id: &str) -> Result<Vec<crate::DeviceRow>>;

    /// 注册/刷新一台推送设备；`true` 表示替换了同 id 的旧记录。
    fn register_device(&self, user_id: &str, reg: &crate::DeviceReg) -> Result<bool>;
}

impl AccountDevices for Platform {
    fn devices_of(&self, user_id: &str) -> Result<Vec<crate::DeviceRow>> {
        Platform::devices_of(self, user_id)
    }

    fn register_device(&self, user_id: &str, reg: &crate::DeviceReg) -> Result<bool> {
        Platform::register_device(self, user_id, reg)
    }
}

/// Account 门面的找回切片：图形验证码、恢复码、凭恢复码重置密码。
///
/// 这五条都是"账号丢了怎么回来"的路径，和登录后的 TOTP 管理分开：
/// 找回面必须能在未登录状态调用，TOTP 面必须在已登录状态调用。
pub trait AccountRecovery {
    /// 发一道算术验证码，返回 `(id, question)`；答案只存服务端。
    fn issue_captcha(&self) -> Result<(String, String)>;

    /// 核销验证码；一次性，过期或已用都报 `BadInput`。
    fn solve_captcha(&self, id: &str, answer: &str) -> Result<()>;

    /// 生成一组一次性恢复码，返回本次新增的那一条（旧码继续有效）。
    fn issue_recovery_code(&self, user_id: &str) -> Result<String>;

    /// 该用户是否还有未使用的恢复码。
    fn has_recovery_code(&self, user_id: &str) -> Result<bool>;

    /// 用恢复码重置密码，返回新会话 token（旧会话全部吊销）。
    fn reset_password_with_code(
        &self,
        name: &str,
        code: &str,
        new_password: &str,
    ) -> Result<String>;
}

impl AccountRecovery for Platform {
    fn issue_captcha(&self) -> Result<(String, String)> {
        Platform::issue_captcha(self)
    }

    fn solve_captcha(&self, id: &str, answer: &str) -> Result<()> {
        Platform::solve_captcha(self, id, answer)
    }

    fn issue_recovery_code(&self, user_id: &str) -> Result<String> {
        Platform::issue_recovery_code(self, user_id)
    }

    fn has_recovery_code(&self, user_id: &str) -> Result<bool> {
        Platform::has_recovery_code(self, user_id)
    }

    fn reset_password_with_code(
        &self,
        name: &str,
        code: &str,
        new_password: &str,
    ) -> Result<String> {
        Platform::reset_password_with_code(self, name, code, new_password)
    }
}
