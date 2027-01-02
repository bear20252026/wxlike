//! 账号存储的职责子模块（由 `accounts.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

/// 把平台签发的 access token 桥接成一条本地会话行所需的全部字段。
pub(crate) struct BindPlatformSessionInput<'a> {
    pub account_id: &'a str,
    pub mfa: bool,
    pub expires_at: i64,
    pub ip: &'a str,
    pub access_token: &'a str,
    pub sid: &'a str,
    pub platform_user_id: &'a str,
    pub refresh_token: &'a str,
}

impl AccountStore {
    // -----------------------------------------------------------------------
    // 登录与会话
    // -----------------------------------------------------------------------

    /// 登录。**只有验过码的会话才 `mfa=true`**；没开 MFA 的账号能登录看数据，
    /// 但拿到的会话写不了任何东西（D3 的验收面）。
    pub async fn login(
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
            self.note_attempt(name, ip, "blocked", now).await;
            return Err(AdminError::RateLimited(format!(
                "登录尝试过于频繁，请 {} 秒后再试",
                (remaining + 999) / 1000
            )));
        }
        let Some(row) = self.row_by_name(name).await? else {
            // 账号不存在与口令错给同一个响应：否则可以枚举账号名。
            self.fail_login(&keys, name, ip, "unknown_account", now)
                .await;
            return Err(AdminError::Unauthorized);
        };
        if row.disabled {
            self.fail_login(&keys, name, ip, "disabled", now).await;
            return Err(AdminError::Forbidden(format!("账号 {} 已停用", row.name)));
        }
        if !wxlike_platform::verify_argon2id(password, &row.pw_hash) {
            self.fail_login(&keys, name, ip, "bad_password", now).await;
            return Err(AdminError::Unauthorized);
        }
        let role = row.role()?;
        let mfa = match self.check_mfa(&row, totp).await {
            Ok(mfa) => mfa,
            Err(err) => {
                self.fail_login(&keys, name, ip, "mfa_failed", now).await;
                return Err(err);
            }
        };
        let token = self.insert_session(&row, mfa, ttl_ms, ip, now).await?;
        self.throttle.record_success(&keys);
        self.note_attempt(name, ip, "ok", now).await;
        Ok((
            Session {
                account_id: row.id.clone(),
                actor: row.name.clone(),
                role,
                mfa,
                expires_at: now + ttl_ms as i64,
                // 本地登录先建一条本地会话；HTTP handler 若成功签发平台对，
                // 会用平台 access token 再桥接一行并删掉这条临时行。
                sid: None,
                platform_user_id: None,
                platform: false,
            },
            token,
        ))
    }

    /// 最近的登录尝试（新 → 旧）：`(name, ip, outcome, at_ms)`。
    /// 审计与测试共用；不返回任何凭据材料。
    pub async fn recent_login_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<(String, String, String, i64)>> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT name, ip, outcome, at_ms FROM admin_login_attempts \
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([limit as i64], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .await?;
        rows.collect::<std::result::Result<_, _>>()
            .map_err(Into::into)
    }

    async fn fail_login(&self, keys: &[String], name: &str, ip: &str, outcome: &str, now: i64) {
        self.throttle.record_failure(keys, now);
        self.note_attempt(name, ip, outcome, now).await;
    }

    /// 留痕一次登录尝试（成功/失败/被退避挡下）。审计要看"谁试过"，
    /// 所以失败也落库；写失败只记日志，不能把认证错误替换成 500。
    async fn note_attempt(&self, name: &str, ip: &str, outcome: &str, now: i64) {
        if let Err(err) = self.insert_login_attempt(name, ip, outcome, now).await {
            tracing::warn!(%err, outcome, "登录尝试留痕写入失败");
        }
    }

    async fn insert_login_attempt(
        &self,
        name: &str,
        ip: &str,
        outcome: &str,
        now: i64,
    ) -> Result<()> {
        let c = self.conn();
        c.execute(
            "INSERT INTO admin_login_attempts(name, ip, outcome, at_ms) VALUES(?1, ?2, ?3, ?4)",
            params![name, ip, outcome, now],
        )
        .await?;
        // 30 天窗口足够了；表不随攻击次数无限长。
        c.execute(
            "DELETE FROM admin_login_attempts WHERE at_ms < ?1",
            params![now.saturating_sub(LOGIN_ATTEMPT_TTL_MS)],
        )
        .await?;
        Ok(())
    }

    /// 开了 TOTP 就必须验码；没开的账号可以登录，但 `mfa=false`（只读会话）。
    async fn check_mfa(&self, row: &AccountRow, totp: Option<&str>) -> Result<bool> {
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
        // #669 #3：登录验码走统一入口（限流 + 共享核验原语 + 原子消费
        // `totp_last_step`），同一动态码不能在多次登录间重放；码错/重放都按
        // MfaRequired 交登录流程计失败留痕。
        let now = crate::read::now_ms();
        self.consume_totp_code(
            &row.name,
            code,
            now,
            false,
            AdminError::MfaRequired("动态码不对".into()),
            AdminError::MfaRequired("动态码已使用过（防重放），请使用新的动态码".into()),
            |tx, step| async move {
                let n = tx
                    .execute(
                        "UPDATE admin_accounts SET totp_last_step = ?2 WHERE id = ?1 \
                     AND (totp_last_step IS NULL OR totp_last_step < ?2)",
                        params![row.id, step],
                    )
                    .await?;
                Ok(n)
            },
        )
        .await?;
        Ok(true)
    }

    /// 落一条会话行并返回令牌。
    async fn insert_session(
        &self,
        row: &AccountRow,
        mfa: bool,
        ttl_ms: u64,
        ip: &str,
        now: i64,
    ) -> Result<String> {
        let token = wxlike_platform::random_hex(32);
        let token_hash = self.secrets.session_token_hash(&token)?;
        self.conn()
            .execute(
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
            )
            .await?;
        Ok(token)
    }

    /// 会话校验：过期就删行并返回 `None`（与平台 `lookup_token` 同一做法）。
    /// 账号被停用同样立刻失效——停用必须当场生效，不能等令牌自然过期。
    pub async fn session(&self, token: &str) -> Result<Option<Session>> {
        let token_hash = self.secrets.session_token_hash(token)?;
        let now = crate::read::now_ms();
        let found = {
            let c = self.conn();
            let mut stmt = c.prepare(
                "SELECT s.account_id, s.expires_at, s.mfa, a.name, a.role, a.disabled, \
                        s.sid, s.platform_user_id, s.platform \
                 FROM admin_sessions s JOIN admin_accounts a ON a.id = s.account_id \
                 WHERE s.token = ?1",
            )?;
            let mut rows = stmt
                .query_map(params![token_hash], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)? != 0,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)? != 0,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, i64>(8)? != 0,
                    ))
                })
                .await?;
            rows.next().transpose()?
        };
        let Some((
            account_id,
            expires_at,
            mfa,
            actor,
            role,
            disabled,
            sid,
            platform_user_id,
            platform,
        )) = found
        else {
            return Ok(None);
        };
        if expires_at <= now || disabled {
            self.conn()
                .execute(
                    "DELETE FROM admin_sessions WHERE token = ?1",
                    params![token_hash],
                )
                .await?;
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
            sid,
            platform_user_id,
            platform,
        }))
    }

    /// 按平台 sid 查本地桥接会话（吊销他人会话时做归属与权限判定）。
    pub async fn session_by_sid(&self, sid: &str) -> Result<Option<Session>> {
        let now = crate::read::now_ms();
        let found = {
            let c = self.conn();
            let mut stmt = c.prepare(
                "SELECT s.account_id, s.expires_at, s.mfa, a.name, a.role, a.disabled, \
                        s.sid, s.platform_user_id, s.platform \
                 FROM admin_sessions s JOIN admin_accounts a ON a.id = s.account_id \
                 WHERE s.sid = ?1 AND s.platform = 1 ORDER BY s.expires_at DESC LIMIT 1",
            )?;
            let mut rows = stmt
                .query_map(params![sid], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)? != 0,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)? != 0,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, i64>(8)? != 0,
                    ))
                })
                .await?;
            rows.next().transpose()?
        };
        let Some((
            account_id,
            expires_at,
            mfa,
            actor,
            role,
            disabled,
            sid,
            platform_user_id,
            platform,
        )) = found
        else {
            return Ok(None);
        };
        if expires_at <= now || disabled {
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
            sid,
            platform_user_id,
            platform,
        }))
    }

    /// 把平台签发的 access token 桥接成一条本地会话行：门内 `accounts.session()`
    /// 据此识别 Bearer，无需改动既有 gate。refresh token 只存带密钥摘要，不存明文。
    pub(crate) async fn bind_platform_session(
        &self,
        input: &BindPlatformSessionInput<'_>,
    ) -> Result<()> {
        let BindPlatformSessionInput {
            account_id,
            mfa,
            expires_at,
            ip,
            access_token,
            sid,
            platform_user_id,
            refresh_token,
        } = *input;
        let access_hash = self.secrets.session_token_hash(access_token)?;
        let refresh_hash = self.secrets.session_token_hash(refresh_token)?;
        let now = crate::read::now_ms();
        self.conn()
            .execute(
                "INSERT INTO admin_sessions(token, account_id, created_at, expires_at, mfa, ip, \
             sid, platform_user_id, refresh_hash, platform) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1) \
             ON CONFLICT(token) DO UPDATE SET expires_at=excluded.expires_at, mfa=excluded.mfa, \
             sid=excluded.sid, platform_user_id=excluded.platform_user_id, \
             refresh_hash=excluded.refresh_hash, platform=1",
                params![
                    access_hash,
                    account_id,
                    now,
                    expires_at,
                    mfa as i64,
                    ip,
                    sid,
                    platform_user_id,
                    refresh_hash,
                ],
            )
            .await?;
        Ok(())
    }

    /// 删除某 sid 的全部本地桥接会话，返回删除行数。
    pub async fn delete_sessions_by_sid(&self, sid: &str) -> Result<usize> {
        Ok(self
            .conn()
            .execute("DELETE FROM admin_sessions WHERE sid = ?1", params![sid])
            .await?)
    }

    /// 记录一次已执行的 sid 吊销（幂等台账）。重复调用不报错。
    pub async fn record_revoked_sid(&self, sid: &str, by_account: &str) -> Result<()> {
        let now = crate::read::now_ms();
        self.conn()
            .execute(
                "INSERT OR IGNORE INTO admin_revoked_sids(sid, revoked_at, by_account) \
             VALUES(?1, ?2, ?3)",
                params![sid, now, by_account],
            )
            .await?;
        Ok(())
    }

    /// 该 sid 是否已经吊销过（用于重复吊销幂等 200）。
    pub async fn was_revoked_sid(&self, sid: &str) -> Result<bool> {
        let n: i64 = self
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM admin_revoked_sids WHERE sid = ?1",
                params![sid],
                |r| r.get(0),
            )
            .await?;
        Ok(n > 0)
    }

    pub async fn logout(&self, token: &str) -> Result<()> {
        let token_hash = self.secrets.session_token_hash(token)?;
        self.conn()
            .execute(
                "DELETE FROM admin_sessions WHERE token = ?1",
                params![token_hash],
            )
            .await?;
        Ok(())
    }

    /// 吊销某账号全部会话（停口令/停用时内部使用，也供运维手工调）。
    pub async fn revoke_sessions(&self, account_id: &str) -> Result<usize> {
        Ok(self
            .conn()
            .execute(
                "DELETE FROM admin_sessions WHERE account_id = ?1",
                params![account_id],
            )
            .await?)
    }
}
