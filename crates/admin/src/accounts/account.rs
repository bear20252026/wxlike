//! 账号存储的职责子模块（由 `accounts.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl AccountStore {
    // -----------------------------------------------------------------------
    // 账号
    // -----------------------------------------------------------------------

    /// 用户名规则与平台同源且**更严：只收 ASCII**。这个名字会当作
    /// `x-admin-actor` 头发给平台——头值里出现换行就是请求走私，
    /// 出现不可见字符就是审计造假。
    pub fn check_name(name: &str) -> Result<()> {
        if name.trim().is_empty() || name != name.trim() {
            return Err(AdminError::bad_input("用户名不能为空或带首尾空白"));
        }
        let count = name.chars().count();
        if count > NAME_MAX_CHARS {
            return Err(AdminError::bad_input(format!(
                "用户名长度需在 1..={NAME_MAX_CHARS}"
            )));
        }
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
        {
            return Err(AdminError::bad_input(
                "用户名只允许 ASCII 字母数字与 - _ . @（这个名字会进 HTTP 头与审计）",
            ));
        }
        Ok(())
    }

    pub fn check_password(pw: &str) -> Result<()> {
        let n = pw.chars().count();
        if n < 10 {
            return Err(AdminError::bad_input(
                "管理员口令至少 10 个字符（后台能处置工单、能改审核模式）",
            ));
        }
        if n > 256 {
            return Err(AdminError::bad_input("管理员口令过长"));
        }
        Ok(())
    }

    pub async fn add(&self, name: &str, password: &str, role: Role) -> Result<Account> {
        Self::check_name(name)?;
        Self::check_password(password)?;
        let now = crate::read::now_ms();
        let id = wxlike_platform::random_hex(8);
        let hash = wxlike_platform::hash_argon2id(password)?;
        let inserted = self
            .conn()
            .execute(
                "INSERT INTO admin_accounts(id, name, pw_hash, role, created_at, updated_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?5)",
                params![id, name, hash, role.as_str(), now],
            )
            .await;
        if let Err(err) = inserted {
            if err.to_string().contains("UNIQUE constraint failed") {
                return Err(AdminError::AccountExists);
            }
            return Err(AdminError::from(err));
        }
        Ok(Account {
            id,
            name: name.to_string(),
            role,
            disabled: false,
            mfa_enabled: false,
            totp_provisioned: false,
            created_at: now,
            updated_at: now,
        })
    }

    /// 一个账号都没有 = 写面全部不可用（CLI 与 `/health` 都要提示这件事）。
    pub async fn has_any_account(&self) -> Result<bool> {
        let n: i64 = self
            .conn()
            .query_row("SELECT COUNT(*) FROM admin_accounts", [], |r| r.get(0))
            .await?;
        Ok(n > 0)
    }

    pub async fn list(&self) -> Result<Vec<Account>> {
        let c = self.conn();
        let sql = format!("SELECT {ACCOUNT_COLS} FROM admin_accounts ORDER BY name");
        let mut stmt = c.prepare(&sql)?;
        let rows = stmt.query_map([], AccountRow::from_row).await?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?.public()?);
        }
        Ok(out)
    }

    pub(super) async fn row_by_name(&self, name: &str) -> Result<Option<AccountRow>> {
        let c = self.conn();
        let sql = format!("SELECT {ACCOUNT_COLS} FROM admin_accounts WHERE name = ?1");
        let mut stmt = c.prepare(&sql)?;
        let mut rows = stmt.query_map(params![name], AccountRow::from_row).await?;
        // 只取第一行：name 上有 UNIQUE 索引，多行意味着库被手工改坏
        match rows.next() {
            None => Ok(None),
            Some(r) => Ok(Some(r?)),
        }
    }

    pub(super) fn totp_secret(&self, row: &AccountRow) -> Result<Option<String>> {
        row.totp_secret
            .as_deref()
            .map(|sealed| self.secrets.open_totp(sealed))
            .transpose()
    }

    pub async fn account(&self, name: &str) -> Result<Option<Account>> {
        Ok(match self.row_by_name(name).await? {
            Some(r) => Some(r.public()?),
            None => None,
        })
    }

    /// 换口令同时吊销全部会话：否则旧令牌还能继续用——与平台的
    /// "重置密码即下线"是同一条要求。
    pub async fn set_password(&self, name: &str, password: &str) -> Result<Account> {
        Self::check_password(password)?;
        let row = self
            .row_by_name(name)
            .await?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let hash = wxlike_platform::hash_argon2id(password)?;
        let now = crate::read::now_ms();
        let c = self.conn();
        c.execute(
            "UPDATE admin_accounts SET pw_hash = ?2, updated_at = ?3 WHERE id = ?1",
            params![row.id, hash, now],
        )
        .await?;
        c.execute(
            "DELETE FROM admin_sessions WHERE account_id = ?1",
            params![row.id],
        )
        .await?;
        Ok(Account {
            updated_at: now,
            ..row.public()?
        })
    }

    pub async fn set_disabled(&self, name: &str, disabled: bool) -> Result<Account> {
        let row = self
            .row_by_name(name)
            .await?
            .ok_or_else(|| AdminError::bad_input("没有这个管理员账号"))?;
        let now = crate::read::now_ms();
        let c = self.conn();
        c.execute(
            "UPDATE admin_accounts SET disabled = ?2, updated_at = ?3 WHERE id = ?1",
            params![row.id, disabled as i64, now],
        )
        .await?;
        if disabled {
            c.execute(
                "DELETE FROM admin_sessions WHERE account_id = ?1",
                params![row.id],
            )
            .await?;
        }
        Ok(Account {
            disabled,
            updated_at: now,
            ..row.public()?
        })
    }

    /// H-14：MFA 边界变化时，同一事务里撤销全部会话和 step-up。
    /// `g14_stepup` 是 G14 迁移建的表；AccountStore 单独打开时可能还没有它，
    /// 所以先看表是否存在，避免把“没有 step-up 表”误报成删除失败。
    pub(super) async fn revoke_mfa_bound_state(tx: &Connection, account_id: &str) -> Result<()> {
        tx.execute(
            "DELETE FROM admin_sessions WHERE account_id = ?1",
            params![account_id],
        )
        .await?;
        let exists_sql = if tx.is_postgres() {
            "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = 'admin' AND table_name = 'g14_stepup'"
        } else {
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'g14_stepup'"
        };
        let has_stepup: i64 = tx.query_row(exists_sql, [], |r| r.get(0)).await?;
        if has_stepup > 0 {
            tx.execute(
                "DELETE FROM g14_stepup WHERE account_id = ?1",
                params![account_id],
            )
            .await?;
        }
        Ok(())
    }
}
