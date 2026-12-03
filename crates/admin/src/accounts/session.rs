//! 账号存储的职责子模块（由 `accounts.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl AccountStore {
    // -----------------------------------------------------------------------
    // 登录与会话
    // -----------------------------------------------------------------------

    /// 登录。**只有验过码的会话才 `mfa=true`**；没开 MFA 的账号能登录看数据，
    /// 但拿到的会话写不了任何东西（D3 的验收面）。
    pub fn login(
        &self,
        name: &str,
        password: &str,
        totp: Option<&str>,
        ttl_ms: u64,
        ip: &str,
    ) -> Result<(Session, String)> {
        let now = crate::read::now_ms();
        let keys = throttle_keys(name, ip);
        // M-06：先看退避再验密——否则每次尝试都白烧一次 argon2id。
        if let Some(remaining) = self.throttle.blocked_for(&keys, now) {
            self.note_attempt(name, ip, "blocked", now);
            return Err(AdminError::RateLimited(format!(
                "登录尝试过于频繁，请 {} 秒后再试",
                (remaining + 999) / 1000
            )));
        }
        let Some(row) = self.row_by_name(name)? else {
            // 账号不存在与口令错给同一个响应：否则可以枚举账号名。
            self.fail_login(&keys, name, ip, "unknown_account", now);
            return Err(AdminError::Unauthorized);
        };
        if row.disabled {
            self.fail_login(&keys, name, ip, "disabled", now);
            return Err(AdminError::Forbidden(format!("账号 {} 已停用", row.name)));
        }
        if !wxlike_platform::verify_argon2id(password, &row.pw_hash) {
            self.fail_login(&keys, name, ip, "bad_password", now);
            return Err(AdminError::Unauthorized);
        }
        let role = row.role()?;
        let mfa = match self.check_mfa(&row, totp) {
            Ok(mfa) => mfa,
            Err(err) => {
                self.fail_login(&keys, name, ip, "mfa_failed", now);
                return Err(err);
            }
        };
        let token = self.insert_session(&row, mfa, ttl_ms, ip, now)?;
        self.throttle.record_success(&keys);
        self.note_attempt(name, ip, "ok", now);
        Ok((
            Session {
                account_id: row.id.clone(),
                actor: row.name.clone(),
                role,
                mfa,
                expires_at: now + ttl_ms as i64,
            },
            token,
        ))
    }

    /// 最近的登录尝试（新 → 旧）：`(name, ip, outcome, at_ms)`。
    /// 审计与测试共用；不返回任何凭据材料。
    pub fn recent_login_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<(String, String, String, i64)>> {
        let c = self.lock();
        let mut stmt = c.prepare(
            "SELECT name, ip, outcome, at_ms FROM admin_login_attempts \
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        rows.collect::<std::result::Result<_, _>>()
            .map_err(Into::into)
    }

    fn fail_login(&self, keys: &[String], name: &str, ip: &str, outcome: &str, now: i64) {
        self.throttle.record_failure(keys, now);
        self.note_attempt(name, ip, outcome, now);
    }

    /// 留痕一次登录尝试（成功/失败/被退避挡下）。审计要看"谁试过"，
    /// 所以失败也落库；写失败只记日志，不能把认证错误替换成 500。
    fn note_attempt(&self, name: &str, ip: &str, outcome: &str, now: i64) {
        if let Err(err) = self.insert_login_attempt(name, ip, outcome, now) {
            tracing::warn!(%err, outcome, "登录尝试留痕写入失败");
        }
    }

    fn insert_login_attempt(&self, name: &str, ip: &str, outcome: &str, now: i64) -> Result<()> {
        let c = self.lock();
        c.execute(
            "INSERT INTO admin_login_attempts(name, ip, outcome, at_ms) VALUES(?1, ?2, ?3, ?4)",
            params![name, ip, outcome, now],
        )?;
        // 30 天窗口足够了；表不随攻击次数无限长。
        c.execute(
            "DELETE FROM admin_login_attempts WHERE at_ms < ?1",
            params![now.saturating_sub(LOGIN_ATTEMPT_TTL_MS)],
        )?;
        Ok(())
    }

    /// 开了 TOTP 就必须验码；没开的账号可以登录，但 `mfa=false`（只读会话）。
    fn check_mfa(&self, row: &AccountRow, totp: Option<&str>) -> Result<bool> {
        if !row.totp_enabled {
            // 没开 MFA 也接受登录，但会话没有写权限。多余的码忽略：
            // 一个还没绑码的账号不该因为多填字段而登不进去。
            return Ok(false);
        }
        let Some(code) = totp.map(str::trim).filter(|c| !c.is_empty()) else {
            return Err(AdminError::MfaRequired(format!(
                "账号 {} 已开 TOTP，登录必须带 6 位动态码",
                row.name
            )));
        };
        let secret = self.totp_secret(row)?.ok_or_else(|| {
            AdminError::bad_input(format!("账号 {} 开了 TOTP 但没有密钥", row.name))
        })?;
        if !wxlike_platform::totp_verify(&secret, code) {
            return Err(AdminError::MfaRequired("动态码不对".into()));
        }
        Ok(true)
    }

    /// 落一条会话行并返回令牌。
    fn insert_session(
        &self,
        row: &AccountRow,
        mfa: bool,
        ttl_ms: u64,
        ip: &str,
        now: i64,
    ) -> Result<String> {
        let token = wxlike_platform::random_hex(32);
        let token_hash = self.secrets.session_token_hash(&token)?;
        self.lock().execute(
            "INSERT INTO admin_sessions(token, account_id, created_at, expires_at, mfa, ip) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                token_hash,
                row.id,
                now,
                now.saturating_add(ttl_ms as i64),
                mfa as i64,
                ip
            ],
        )?;
        Ok(token)
    }

    /// 会话校验：过期就删行并返回 `None`（与平台 `lookup_token` 同一做法）。
    /// 账号被停用同样立刻失效——停用必须当场生效，不能等令牌自然过期。
    pub fn session(&self, token: &str) -> Result<Option<Session>> {
        let token_hash = self.secrets.session_token_hash(token)?;
        let now = crate::read::now_ms();
        let found = {
            let c = self.lock();
            let mut stmt = c.prepare(
                "SELECT s.account_id, s.expires_at, s.mfa, a.name, a.role, a.disabled \
                 FROM admin_sessions s JOIN admin_accounts a ON a.id = s.account_id \
                 WHERE s.token = ?1",
            )?;
            let mut rows = stmt.query_map(params![token_hash], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)? != 0,
                ))
            })?;
            rows.next().transpose()?
        };
        let Some((account_id, expires_at, mfa, actor, role, disabled)) = found else {
            return Ok(None);
        };
        if expires_at <= now || disabled {
            self.lock().execute(
                "DELETE FROM admin_sessions WHERE token = ?1",
                params![token],
            )?;
            return Ok(None);
        }
        let role = Role::parse(&role).ok_or_else(|| {
            AdminError::bad_input(format!(
                "账号 {account_id} 的角色 {role:?} 无法识别（可选 viewer|moderator|superadmin）"
            ))
        })?;
        Ok(Some(Session {
            account_id,
            actor,
            role,
            mfa,
            expires_at,
        }))
    }

    pub fn logout(&self, token: &str) -> Result<()> {
        let token_hash = self.secrets.session_token_hash(token)?;
        self.lock().execute(
            "DELETE FROM admin_sessions WHERE token = ?1",
            params![token_hash],
        )?;
        Ok(())
    }

    /// 吊销某账号全部会话（停口令/停用时内部使用，也供运维手工调）。
    pub fn revoke_sessions(&self, account_id: &str) -> Result<usize> {
        Ok(self.lock().execute(
            "DELETE FROM admin_sessions WHERE account_id = ?1",
            params![account_id],
        )?)
    }
}
