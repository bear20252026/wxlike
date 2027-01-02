//! adminx **自己的** SQLite：管理员账号、会话、操作留痕（D3）。
//!
//! 为什么是单独一个库文件而不是往平台库里加表：
//! * 平台库的 schema 归串行轨道管（`docs/parallel-tracks.md` §三"任何 schema
//!   迁移"），adminx 无权也不该去 `ALTER` 它；
//! * 后台账号是**运维面**的身份，与平台用户是两套凭据。把它们塞进 `users`
//!   表会让"运营账号"变成一个能登录 IM 的普通用户，那是权限泄露；
//! * 备份边界清楚：独立 `admin` schema（生产 PG）/测试夹具 SQLite 里只有账号与留痕，平台库里只有业务数据。
//!
//! 凭据原语不重写：argon2id 与 TOTP 都调 `wxlike-platform` 的公开函数——
//! 参数与容差只该有一份真相。

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use wxlike_report::Action;
use wxlike_sqlstore::{params, Connection, Row};

use crate::auth::Role;
use crate::error::{AdminError, Result};
use crate::secrets::SecretBox;

/// 用户名长度上限。比平台的 64 短是有意的：这个串会进 `x-admin-actor` 头，
/// 也会出现在审计与留痕里，短一点更好读。
pub const NAME_MAX_CHARS: usize = 32;

/// 留痕 detail 的上限。留痕是给追责看的，截断反而误导，所以超长直接拒。
pub const DETAIL_MAX_CHARS: usize = 2_048;

const ACCOUNT_COLS: &str = "id, name, pw_hash, role, totp_secret, totp_enabled, disabled, \
     created_at, updated_at";

/// M-06：登录尝试留痕的保留窗口（30 天）。表不随攻击次数无限长。
const LOGIN_ATTEMPT_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// 退避键：账号名做小写归一（否则 `Admin` / `admin` 可绕过），
/// 来源地址非空时再加一个。空/unknown 不加 IP 键，避免所有人共用一个桶。
fn throttle_keys(name: &str, ip: &str) -> Vec<String> {
    let mut keys = vec![format!("user:{}", name.trim().to_lowercase())];
    let ip = ip.trim();
    if !ip.is_empty() && ip != "unknown" {
        keys.push(format!("ip:{ip}"));
    }
    keys
}

/// 一次写操作的留痕（谁做的 + 做了什么 + 结果）。
#[derive(Clone, Debug)]
pub struct OpRecord {
    pub account_id: String,
    pub actor: String,
    pub op: String,
    pub capability: String,
    pub target: String,
    pub upstream: String,
    pub status: OpStatus,
    pub detail: String,
    pub mfa: bool,
}

/// 留痕的状态结论。`Denied` 也记录：运维想知道的常常是"谁试过但没成"。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpStatus {
    /// 平台确认执行成功。
    Ok,
    /// 被 adminx 的准入闸门挡下（角色不足 / 没 MFA / 参数非法）。
    Denied,
    /// 平台返回了非 2xx。
    UpstreamError,
    /// 根本没连上平台（进程没起 / 超时）。
    TransportError,
}

impl OpStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            OpStatus::Ok => "ok",
            OpStatus::Denied => "denied",
            OpStatus::UpstreamError => "upstream_error",
            OpStatus::TransportError => "transport_error",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub disabled: bool,
    /// 这次登录是否必须带动态码（= 账号已确认激活 TOTP）。
    pub mfa_enabled: bool,
    /// 只说"有没有生成过密钥"，永不透出密钥本身。
    pub totp_provisioned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

struct AccountRow {
    id: String,
    name: String,
    pw_hash: String,
    role: String,
    totp_secret: Option<String>,
    totp_enabled: bool,
    disabled: bool,
    created_at: i64,
    updated_at: i64,
}

impl AccountRow {
    fn from_row(r: &Row) -> std::result::Result<Self, wxlike_sqlstore::Error> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            pw_hash: r.get(2)?,
            role: r.get(3)?,
            totp_secret: r.get(4)?,
            totp_enabled: r.get::<_, i64>(5)? != 0,
            disabled: r.get::<_, i64>(6)? != 0,
            created_at: r.get(7)?,
            updated_at: r.get(8)?,
        })
    }

    /// 角色解析失败 = 库里的值和目前的枚举对不上。**必须报错**，
    /// 不许"认不出就按最小权限处理"——那会让一个提了权的账号突然只读，
    /// 运维会去查平台，而问题在后台自己的库里。
    fn role(&self) -> Result<Role> {
        Role::parse(&self.role).ok_or_else(|| {
            AdminError::bad_input(format!(
                "账号 {} 的角色 {:?} 无法识别（可选 viewer|moderator|superadmin）",
                self.id, self.role
            ))
        })
    }

    fn public(&self) -> Result<Account> {
        Ok(Account {
            id: self.id.clone(),
            name: self.name.clone(),
            role: self.role()?,
            disabled: self.disabled,
            mfa_enabled: self.totp_enabled,
            totp_provisioned: self.totp_secret.is_some(),
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Session {
    pub account_id: String,
    pub actor: String,
    pub role: Role,
    /// 这次登录有没有真的验过动态码。写操作的闸门看这个字段。
    pub mfa: bool,
    pub expires_at: i64,
    /// 平台会话 sid（仅平台签发的 admin 会话有；本地回退会话为 `None`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    /// 平台 `users.id`（平台会话归属；仅平台签发会话有）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_user_id: Option<String>,
    /// 是否为平台签发的 admin 会话（`true`）；本地 dev/回退会话为 `false`。
    pub platform: bool,
}

#[derive(Clone)]
pub struct AccountStore {
    conn: Connection,
    secrets: Arc<SecretBox>,
    /// M-06：按账号 + 来源的失败退避。进程内记账，见 `crate::throttle`。
    throttle: Arc<crate::throttle::LoginThrottle>,
}

/// adminx 自己的库结构；只允许写这张库。
const ADMIN_SCHEMA_SQL: &str = r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            -- H-13：删除/覆盖旧凭据时用零覆盖，避免明文残留在空闲页。
            PRAGMA secure_delete = ON;

            CREATE TABLE IF NOT EXISTS admin_accounts (
                id           TEXT PRIMARY KEY,
                name         TEXT NOT NULL UNIQUE,
                pw_hash      TEXT NOT NULL,
                role         TEXT NOT NULL DEFAULT 'viewer',
                -- H-13: `v1:<hex(nonce||ciphertext)>`；明文只存在于内存/二维码响应。
                totp_secret  TEXT,
                totp_enabled INTEGER NOT NULL DEFAULT 0,
                -- #654 HIGH 7：已消费的最大 TOTP 时间步，用于同一 30s 步重放防护。
                totp_last_step INTEGER,
                disabled     INTEGER NOT NULL DEFAULT 0,
                created_at   INTEGER NOT NULL,
                updated_at   INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS admin_sessions (
                -- H-13: 只存 `hmac-sha256:<hex>` 带密钥摘要；原始 bearer 不落库。
                token      TEXT PRIMARY KEY,
                account_id TEXT NOT NULL REFERENCES admin_accounts(id) ON DELETE CASCADE,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                mfa        INTEGER NOT NULL DEFAULT 0,
                ip         TEXT NOT NULL DEFAULT '',
                -- 第 4 轮：平台签发的 admin 会话桥接字段。
                -- sid 对应平台 sessions/identity_refresh 的归组 id；platform_user_id 是
                -- 平台 users.id；refresh_hash 存 refresh token 的带密钥摘要（不存明文）；
                -- platform=1 表示该本地行由平台会话桥接而来，0 为本地回退/旧会话。
                sid                TEXT,
                platform_user_id   TEXT,
                refresh_hash       TEXT,
                platform           INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_as_account ON admin_sessions(account_id, expires_at);
            CREATE INDEX IF NOT EXISTS idx_as_sid ON admin_sessions(sid);

            -- 吊销幂等台账：同一 sid 首次吊销执行平台/本地清理，重复调用回 200 幂等；
            -- 从未出现过的 sid 仍回 404（见 http/session.rs revoke）。
            CREATE TABLE IF NOT EXISTS admin_revoked_sids (
                sid        TEXT PRIMARY KEY,
                revoked_at INTEGER NOT NULL,
                by_account TEXT NOT NULL DEFAULT ''
            );

            -- 留痕：每次"试图写"都落一行（含被拒的）。这是 D3 的验收面。
            CREATE TABLE IF NOT EXISTS admin_oplog (
                id         INTEGER PRIMARY KEY AUTOINCREMENT,
                at_ms      INTEGER NOT NULL,
                account_id TEXT NOT NULL,
                actor      TEXT NOT NULL,
                op         TEXT NOT NULL,
                capability TEXT NOT NULL,
                target     TEXT NOT NULL DEFAULT '',
                upstream   TEXT NOT NULL DEFAULT '',
                status     TEXT NOT NULL,
                detail     TEXT NOT NULL DEFAULT '',
                mfa        INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_ol_actor ON admin_oplog(account_id, at_ms);
            CREATE INDEX IF NOT EXISTS idx_ol_op ON admin_oplog(op, at_ms);

            -- M-06：登录尝试留痕。失败也记账，审计要能看到"谁试过"。
            CREATE TABLE IF NOT EXISTS admin_login_attempts (
                id      INTEGER PRIMARY KEY AUTOINCREMENT,
                name    TEXT NOT NULL,
                ip      TEXT NOT NULL DEFAULT '',
                outcome TEXT NOT NULL,
                at_ms   INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_la_at ON admin_login_attempts(at_ms);
"#;

// 职责子模块：账号 CRUD、TOTP、登录会话、操作留痕。
mod account;
mod oplog;
mod session;
mod totp;
pub use oplog::{parse_action, parse_note, OpLogQuery, OpLogRow};
pub(crate) use session::BindPlatformSessionInput;

/// 旧库幂等补列：`admin_sessions` 第 4 轮新增 sid / platform_user_id /
/// refresh_hash / platform。列已存在时跳过，不报错、不覆盖数据。
async fn migrate_session_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(admin_sessions)")?;
    let existing: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .await?
        .collect::<std::result::Result<_, _>>()?;
    let add: [(&str, &str); 4] = [
        ("sid", "TEXT"),
        ("platform_user_id", "TEXT"),
        ("refresh_hash", "TEXT"),
        ("platform", "INTEGER NOT NULL DEFAULT 0"),
    ];
    for (col, decl) in add {
        if !existing.iter().any(|c| c == col) {
            conn.execute_batch(&format!(
                "ALTER TABLE admin_sessions ADD COLUMN {col} {decl};"
            ))
            .await?;
        }
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_as_sid ON admin_sessions(sid);")
        .await?;
    Ok(())
}

/// 旧库幂等补列：`admin_accounts.totp_last_step`（TOTP 重放防护）。
async fn migrate_totp_columns(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA table_info(admin_accounts)")?;
    let existing: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .await?
        .collect::<std::result::Result<_, _>>()?;
    if !existing.iter().any(|c| c == "totp_last_step") {
        conn.execute_batch("ALTER TABLE admin_accounts ADD COLUMN totp_last_step INTEGER;")
            .await?;
    }
    Ok(())
}

impl AccountStore {
    /// 打开（必要时创建）adminx 自己的库。这张库是 adminx 唯一允许写的地方。
    pub async fn open(path: &Path) -> Result<Self> {
        let secrets = SecretBox::load(path)?;
        Self::open_with_secrets(path, secrets).await
    }

    /// PostgreSQL 运行时：复用主进程共享 PgPool，search_path 固定 `admin`。
    /// 表由根迁移 `migrations/0002_admin_native.sql` 建好；跳过 SQLite schema/pragma。
    pub async fn open_pg(pool: wxlike_sqlstore::PostgresPool) -> Result<Self> {
        let secrets = SecretBox::load_required()?;
        let conn = Connection::from_postgres_pool(pool, Some("admin")).await?;
        Self::validate_totp_at_rest(&conn, &secrets).await?;
        let store = Self {
            conn,
            secrets: Arc::new(secrets),
            throttle: Arc::new(crate::throttle::LoginThrottle::new()),
        };
        store.migrate_legacy_at_rest().await?;
        Ok(store)
    }

    async fn validate_totp_at_rest(conn: &Connection, secrets: &SecretBox) -> Result<()> {
        let mut stmt = conn.prepare(
            "SELECT totp_secret FROM admin_accounts
             WHERE totp_secret IS NOT NULL AND totp_secret LIKE 'v1:%'",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0)).await?;
        let encrypted: Vec<String> = rows.collect::<std::result::Result<_, _>>()?;
        for sealed in encrypted {
            if let Err(err) = secrets.open_totp(&sealed) {
                tracing::error!(
                    "管理员 TOTP 密文无法用当前 master key 解密；请恢复正确的 key 文件/环境变量"
                );
                return Err(err);
            }
        }
        Ok(())
    }

    async fn open_with_secrets(path: &Path, secrets: SecretBox) -> Result<Self> {
        crate::ensure_parent(path)?;
        let conn = Connection::open(path)?;
        conn.execute_batch(ADMIN_SCHEMA_SQL).await?;
        // 旧库 admin_sessions 没有第 4 轮新增的桥接列；CREATE TABLE IF NOT EXISTS
        // 不会改已有表，这里按 pragma 逐列幂等补齐（SQLite 不支持 ADD COLUMN IF NOT EXISTS）。
        migrate_session_columns(&conn).await?;
        // 旧库 admin_accounts 没有 totp_last_step（TOTP 重放防护），同样幂等补齐。
        migrate_totp_columns(&conn).await?;
        // H-13：启动时就把所有已加密 TOTP 解一遍。key 丢失/拿错/密文损坏
        // 必须在这里失败，而不是等管理员登录到一半再 500；也避免“换了新
        // key 还照常启动”把旧 seed 永久锁死却不自知。
        Self::validate_totp_at_rest(&conn, &secrets).await?;
        let store = Self {
            conn,
            secrets: Arc::new(secrets),
            throttle: Arc::new(crate::throttle::LoginThrottle::new()),
        };
        store.migrate_legacy_at_rest().await?;
        Ok(store)
    }

    /// 旧库兼容：明文 TOTP 加密后写回；旧原始会话令牌直接丢弃（哈希无法从
    /// 原始串反推，保留它们只会让升级后的校验永远失败）。迁移是幂等的。
    async fn migrate_legacy_at_rest(&self) -> Result<()> {
        let (deleted, migrated) = self
            .conn
            .with_tx(|tx| async move {
                let deleted = tx
                    .execute(
                        "DELETE FROM admin_sessions WHERE token NOT LIKE 'hmac-sha256:%'",
                        [],
                    )
                    .await?;
                let mut stmt = tx.prepare(
                    "SELECT id, totp_secret FROM admin_accounts
                     WHERE totp_secret IS NOT NULL AND totp_secret NOT LIKE 'v1:%'",
                )?;
                let legacy: Vec<(String, String)> = stmt
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                    .await?
                    .collect::<std::result::Result<_, _>>()?;
                let migrated = !legacy.is_empty();
                for (id, plaintext) in legacy {
                    let sealed = self.secrets.seal_totp(&plaintext)?;
                    tx.execute(
                        "UPDATE admin_accounts SET totp_secret = ?2 WHERE id = ?1",
                        params![id, sealed],
                    )
                    .await?;
                }
                Ok::<(usize, bool), AdminError>((deleted, migrated))
            })
            .await?;
        if (deleted > 0 || migrated) && !self.conn.is_postgres() {
            // 旧 raw bearer/明文 seed 已经不在表里；再把 WAL 里可能残留的旧页
            // 截断，迁移后的库不带着可读的旧值继续跑。
            self.conn
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .await?;
        }
        Ok(())
    }

    /// 取一份连接克隆（测试手工改库用）。
    pub(crate) fn conn(&self) -> Connection {
        self.conn.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmp::TmpDir;

    /// 生成当前动态码。参数必须与平台 `totp_verify` 完全一致
    /// （SHA1 / 6 位 / skew 1 / 30 秒），否则测出来的"通过"是假通过。
    fn current_code(secret_b32: &str) -> String {
        totp_for(secret_b32).generate_current().unwrap()
    }

    /// 生成相对当前 30s 步偏移 `offset` 的码（offset=0 当前步，1 下一步，…）。
    /// 用于在 confirm/login/stepup/disable 之间分配严格递增的步码，避免同码
    /// 被原子消费后误判重放（#669 #3）。
    fn code_offset(secret_b32: &str, offset: i64) -> String {
        let totp = totp_for(secret_b32);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let step = (now / 30) as i64 + offset;
        totp.generate(step.saturating_mul(30) as u64)
    }

    /// 生成**下一 30s 步**的码：confirm 已消费当前步后，disable/stepup 必须用
    /// 新步码，否则会被重放防护拒绝（同一码不得跨 confirm→disable 复用）。
    fn next_code(secret_b32: &str) -> String {
        code_offset(secret_b32, 1)
    }

    fn totp_for(secret_b32: &str) -> totp_rs::TOTP {
        totp_rs::TOTP::new(
            totp_rs::Algorithm::SHA1,
            6,
            1,
            30,
            totp_rs::Secret::Encoded(secret_b32.to_string())
                .to_bytes()
                .unwrap(),
        )
        .unwrap()
    }

    async fn store(tag: &str) -> (TmpDir, AccountStore) {
        let dir = TmpDir::create(tag);
        let s = AccountStore::open(&dir.join("adminx.db")).await.unwrap();
        (dir, s)
    }

    #[tokio::test]
    async fn name_rules_block_header_injection_shapes() {
        assert!(AccountStore::check_name("ops-alice").is_ok());
        assert!(AccountStore::check_name("ops\r\nX-Evil: 1").is_err());
        assert!(AccountStore::check_name("ops alice").is_err());
        assert!(AccountStore::check_name("运维").is_err());
        assert!(AccountStore::check_name("").is_err());
        assert!(AccountStore::check_name(" lead").is_err());
        assert!(AccountStore::check_name(&"a".repeat(33)).is_err());
        assert!(AccountStore::check_password("short").is_err());
        assert!(AccountStore::check_password("a-fairly-long-pass").is_ok());
    }

    #[tokio::test]
    async fn login_without_mfa_works_but_grants_no_write_power() {
        let (_dir, s) = store("login-basic").await;
        let acc = s
            .add("ops1", "a-fairly-long-pass", Role::Moderator)
            .await
            .unwrap();
        assert_eq!(acc.role, Role::Moderator);
        assert!(!acc.mfa_enabled);
        assert!(s.account("nope").await.unwrap().is_none());
        assert!(s.has_any_account().await.unwrap());

        let (sess, token) = s
            .login("ops1", "a-fairly-long-pass", None, 60_000, "")
            .await
            .unwrap();
        assert!(!sess.mfa, "没绑 MFA 的会话 mfa 必须为 false");
        assert_eq!(sess.role, Role::Moderator);
        assert_eq!(s.session(&token).await.unwrap().unwrap().account_id, acc.id);
        // 错口令与不存在的账号给出同一个错误（不能被枚举）
        assert!(matches!(
            s.login("ops1", "wrong-password-here", None, 60_000, "")
                .await
                .unwrap_err(),
            AdminError::Unauthorized
        ));
        assert!(matches!(
            s.login("ghost", "whatever-pass-here", None, 60_000, "")
                .await
                .unwrap_err(),
            AdminError::Unauthorized
        ));
        s.logout(&token).await.unwrap();
        assert!(s.session(&token).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn expiry_and_disable_revokes_sessions_immediately() {
        let (_dir, s) = store("session-expiry").await;
        s.add("ops2", "a-fairly-long-pass", Role::Viewer)
            .await
            .unwrap();
        let (_, token) = s
            .login("ops2", "a-fairly-long-pass", None, 0, "")
            .await
            .unwrap();
        assert!(
            s.session(&token).await.unwrap().is_none(),
            "ttl=0 就是立刻过期"
        );
        let (_, token2) = s
            .login("ops2", "a-fairly-long-pass", None, 60_000, "")
            .await
            .unwrap();
        s.set_disabled("ops2", true).await.unwrap();
        assert!(
            s.session(&token2).await.unwrap().is_none(),
            "停用后已发出的会话必须当场失效"
        );
        assert!(s
            .login("ops2", "a-fairly-long-pass", None, 60_000, "")
            .await
            .is_err());
        s.set_disabled("ops2", false).await.unwrap();
        assert!(s
            .login("ops2", "a-fairly-long-pass", None, 60_000, "")
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn totp_gate_requires_a_real_code_and_marks_the_session() {
        let (_dir, s) = store("totp").await;
        s.add("ops3", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret = s.totp_enroll("ops3").await.unwrap();
        // 没确认前不算开了 MFA
        assert!(!s.account("ops3").await.unwrap().unwrap().mfa_enabled);
        assert!(s.account("ops3").await.unwrap().unwrap().totp_provisioned);
        assert!(s.totp_confirm("ops3", "000000").await.is_err());
        // 一个 30s 窗口内 skew 只覆盖 S-1/S/S+1；confirm/login/disable 三次消费
        // 必须分配严格递增的 -1/0/+1 步码（#669 #3 原子消费）。
        let code = code_offset(&secret, -1);
        s.totp_confirm("ops3", &code).await.unwrap();
        assert!(s.account("ops3").await.unwrap().unwrap().mfa_enabled);

        // 激活后：缺码 = 明确告诉调用方要码；错码 = 拒；对码 = 有写权限的会话
        let err = s
            .login("ops3", "a-fairly-long-pass", None, 60_000, "")
            .await
            .unwrap_err();
        assert!(matches!(err, AdminError::MfaRequired(_)), "{err}");
        assert!(err.to_string().contains("动态码"), "{err}");
        assert!(s
            .login("ops3", "a-fairly-long-pass", Some("999999"), 60_000, "")
            .await
            .is_err());
        // confirm 消费 S-1；登录用当前步 S。
        let login_code = code_offset(&secret, 0);
        let (sess, _) = s
            .login("ops3", "a-fairly-long-pass", Some(&login_code), 60_000, "")
            .await
            .unwrap();
        assert!(sess.mfa, "验过码的会话才能写");
        // 关 MFA 必须用当前码；未验码的降级路径要堵死
        assert!(s.totp_disable("ops3", "999999").await.is_err());
        // confirm 已消费 S-1，同一码重放用于 disable 必须被拒。
        assert!(
            s.totp_disable("ops3", &code).await.is_err(),
            "同一 TOTP 步不得重放用于 disable"
        );
        // 登录消费 S，disable 用 S+1。
        s.totp_disable("ops3", &code_offset(&secret, 1))
            .await
            .unwrap();
        assert!(!s.account("ops3").await.unwrap().unwrap().mfa_enabled);
    }

    #[tokio::test]
    async fn totp_enroll_overwrite_requires_password_or_old_code() {
        let (_dir, s) = store("enroll-cred").await;
        s.add("ops", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        // 首次绑定：尚无 secret，认证会话可直接 enroll。
        let secret1 = s.totp_enroll("ops").await.unwrap();
        s.totp_confirm("ops", &current_code(&secret1))
            .await
            .unwrap();
        assert!(s.account("ops").await.unwrap().unwrap().mfa_enabled);

        // 已绑定后，无凭据覆盖必须被拒（不可无凭据降级 MFA）。
        let err = s.totp_enroll_verified("ops", None, None).await.unwrap_err();
        assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
        // 错误密码 / 错误旧码均被拒。
        assert!(s
            .totp_enroll_verified("ops", Some("wrong-password"), None)
            .await
            .is_err());
        assert!(s
            .totp_enroll_verified("ops", None, Some("000000"))
            .await
            .is_err());
        // 正确登录密码可覆盖；新 seed 与旧 seed 不同，且 MFA 被重置为未激活。
        let secret2 = s
            .totp_enroll_verified("ops", Some("a-fairly-long-pass"), None)
            .await
            .unwrap();
        assert_ne!(secret2, secret1);
        assert!(!s.account("ops").await.unwrap().unwrap().mfa_enabled);
    }

    #[tokio::test]
    async fn totp_confirm_rejects_replayed_step_code() {
        let (_dir, s) = store("totp-replay").await;
        s.add("ops", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret = s.totp_enroll("ops").await.unwrap();
        let code = current_code(&secret);
        s.totp_confirm("ops", &code).await.unwrap();
        // 同一 30s 步的码再次 confirm：重放必须拒绝（事务内原子消费 last_step）。
        let err = s.totp_confirm("ops", &code).await.unwrap_err();
        assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
        // 新步码仍可用于 disable，证明不是把账号锁死。
        s.totp_disable("ops", &next_code(&secret)).await.unwrap();
    }

    #[tokio::test]
    async fn totp_confirm_failure_throttle_locks_after_threshold() {
        let (_dir, s) = store("totp-throttle").await;
        s.add("ops", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret = s.totp_enroll("ops").await.unwrap();
        // 连续错误码达到 FREE_FAILURES 后进入退避。
        for _ in 0..crate::throttle::FREE_FAILURES {
            assert!(s.totp_confirm("ops", "000000").await.is_err());
        }
        // 第 6 次即使码正确也先被限流挡住。
        let err = s
            .totp_confirm("ops", &current_code(&secret))
            .await
            .unwrap_err();
        assert!(matches!(err, AdminError::RateLimited(_)), "{err:?}");
    }

    #[tokio::test]
    async fn stepup_verify_rejects_replay_and_locks_on_failures() {
        let (_dir, s) = store("stepup-lock").await;
        s.add("ops", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret = s.totp_enroll("ops").await.unwrap();
        s.totp_confirm("ops", &current_code(&secret)).await.unwrap();

        // 正确 stepup 码通过并消费该步；同一码重放被拒。
        let step_code = next_code(&secret);
        s.verify_second_factor("ops", &step_code).await.unwrap();
        let replay = s.verify_second_factor("ops", &step_code).await.unwrap_err();
        assert!(
            matches!(replay, AdminError::Forbidden(_)),
            "stepup 码不得重放: {replay:?}"
        );

        // 连续错误 stepup 码触发失败锁定。
        for _ in 0..crate::throttle::FREE_FAILURES {
            assert!(s.verify_second_factor("ops", "000000").await.is_err());
        }
        let locked = s
            .verify_second_factor("ops", &next_code(&secret))
            .await
            .unwrap_err();
        assert!(matches!(locked, AdminError::RateLimited(_)), "{locked:?}");
    }

    /// #669 #3 回归：Admin 登录 `check_mfa` 必须原子消费 `totp_last_step`，
    /// 同一时间窗动态码第二次登录被拒（修复前只做 `totp_verify`，同码可重复登录）。
    #[tokio::test]
    async fn login_totp_replay_same_step_is_rejected() {
        let (_dir, s) = store("login-totp-replay").await;
        s.add("ops", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret = s.totp_enroll("ops").await.unwrap();
        s.totp_confirm("ops", &current_code(&secret)).await.unwrap();

        // confirm 消费 S；首次登录用 S+1 成功。
        let login_code = code_offset(&secret, 1);
        let (sess, _) = s
            .login("ops", "a-fairly-long-pass", Some(&login_code), 60_000, "")
            .await
            .unwrap();
        assert!(sess.mfa, "验过码的会话必须 mfa=true");

        // 同一登录步码再次登录：原子消费失败 → MfaRequired（重放被拒）。
        let err = s
            .login("ops", "a-fairly-long-pass", Some(&login_code), 60_000, "")
            .await
            .unwrap_err();
        assert!(matches!(err, AdminError::MfaRequired(_)), "{err:?}");
    }

    /// #669 #3：覆盖已绑定 MFA 时，旧动态码凭据分支必须走统一入口——
    /// 合法旧码可证明身份并轮换 seed（正例）。
    #[tokio::test]
    async fn totp_enroll_verified_accepts_valid_old_code_and_rotates_seed() {
        let (_dir, s) = store("enroll-oldcode-ok").await;
        s.add("ops", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret1 = s.totp_enroll("ops").await.unwrap();
        s.totp_confirm("ops", &current_code(&secret1))
            .await
            .unwrap();

        // confirm 已消费当前步 S，用 S+1 作为覆盖校验的旧码（±1 容差内）。
        let old_code = next_code(&secret1);
        let secret2 = s
            .totp_enroll_verified("ops", None, Some(&old_code))
            .await
            .unwrap();
        assert_ne!(secret2, secret1, "覆盖后必须轮换 seed");
        assert!(
            !s.account("ops").await.unwrap().unwrap().mfa_enabled,
            "轮换后 MFA 重置为未激活，需重新 confirm"
        );
    }

    /// #669 #3 回归：`totp_enroll_verified` 旧码分支此前完全没有失败限流，
    /// 连续错码后即使码正确也必须被 `totp:` 退避挡住（修复前会直接放行轮换）。
    #[tokio::test]
    async fn totp_enroll_verified_old_code_throttle_locks_after_threshold() {
        let (_dir, s) = store("enroll-oldcode-throttle").await;
        s.add("ops", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret = s.totp_enroll("ops").await.unwrap();
        s.totp_confirm("ops", &current_code(&secret)).await.unwrap();

        for _ in 0..crate::throttle::FREE_FAILURES {
            assert!(s
                .totp_enroll_verified("ops", None, Some("000000"))
                .await
                .is_err());
        }
        // 第 FREE_FAILURES+1 次即使给正确新步码，也先被限流挡住。
        let err = s
            .totp_enroll_verified("ops", None, Some(&next_code(&secret)))
            .await
            .unwrap_err();
        assert!(matches!(err, AdminError::RateLimited(_)), "{err:?}");
    }

    #[tokio::test]
    async fn mfa_boundary_changes_revoke_sessions_and_stepups_atomically() {
        let (_dir, s) = store("mfa-revoke").await;
        s.add("ops5", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let account_id = s.account("ops5").await.unwrap().unwrap().id;
        let (_, token) = s
            .login("ops5", "a-fairly-long-pass", None, 60_000, "")
            .await
            .unwrap();
        s.conn()
            .execute_batch(
                "CREATE TABLE g14_stepup (account_id TEXT PRIMARY KEY, verified_at_ms INTEGER NOT NULL);",
            ).await
            .unwrap();
        s.conn()
            .execute(
                "INSERT INTO g14_stepup(account_id, verified_at_ms) VALUES(?1, 1)",
                params![account_id],
            )
            .await
            .unwrap();

        // 重生成 seed：旧 bearer 与旧 step-up 都必须失效。
        s.totp_enroll("ops5").await.unwrap();
        assert!(
            s.session(&token).await.unwrap().is_none(),
            "re-enroll 后旧会话必须失效"
        );
        let stepups: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM g14_stepup", [], |r| r.get(0))
            .await
            .unwrap();
        assert_eq!(stepups, 0, "re-enroll 后旧 step-up 必须清空");

        let secret = s.totp_enroll("ops5").await.unwrap();
        // confirm/login/disable 三次消费分配 -1/0/+1 步（同窗口 skew 内）。
        let code = code_offset(&secret, -1);
        s.totp_confirm("ops5", &code).await.unwrap();
        let login_code = code_offset(&secret, 0);
        let (_, token2) = s
            .login("ops5", "a-fairly-long-pass", Some(&login_code), 60_000, "")
            .await
            .unwrap();
        s.conn()
            .execute(
                "INSERT INTO g14_stepup(account_id, verified_at_ms) VALUES(?1, 2) ON CONFLICT(account_id) DO UPDATE SET verified_at_ms = excluded.verified_at_ms",
                params![account_id],
            ).await
            .unwrap();

        // 关闭 MFA：降级后旧会话/旧 step-up 也立即失效。
        // confirm(S-1) + login(S) 已消费两步，disable 用 S+1（防重放）。
        s.totp_disable("ops5", &code_offset(&secret, 1))
            .await
            .unwrap();
        assert!(
            s.session(&token2).await.unwrap().is_none(),
            "disable 后旧会话必须失效"
        );
        let stepups: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM g14_stepup", [], |r| r.get(0))
            .await
            .unwrap();
        assert_eq!(stepups, 0, "disable 后旧 step-up 必须清空");
    }

    #[tokio::test]
    async fn password_change_revokes_sessions_and_keeps_the_account() {
        let (_dir, s) = store("passwd").await;
        s.add("ops4", "a-fairly-long-pass", Role::Viewer)
            .await
            .unwrap();
        let (_, token) = s
            .login("ops4", "a-fairly-long-pass", None, 60_000, "")
            .await
            .unwrap();
        s.set_password("ops4", "another-fairly-long-pass")
            .await
            .unwrap();
        assert!(
            s.session(&token).await.unwrap().is_none(),
            "改口令必须下线全部会话"
        );
        assert!(s
            .login("ops4", "a-fairly-long-pass", None, 60_000, "")
            .await
            .is_err());
        assert!(s
            .login("ops4", "another-fairly-long-pass", None, 60_000, "")
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn duplicate_name_is_conflict_not_silent_overwrite() {
        let (_dir, s) = store("dup").await;
        s.add("ops5", "a-fairly-long-pass", Role::Viewer)
            .await
            .unwrap();
        let err = s
            .add("ops5", "another-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap_err();
        assert!(matches!(err, AdminError::AccountExists), "{err:?}");
        assert_eq!(s.list().await.unwrap().len(), 1);
        // 原来的角色没有被覆盖成 superadmin
        assert_eq!(s.list().await.unwrap()[0].role, Role::Viewer);
    }

    #[tokio::test]
    async fn unknown_role_is_an_error_not_silent_viewer() {
        let (_dir, s) = store("bad-role").await;
        s.add("ops6", "a-fairly-long-pass", Role::Viewer)
            .await
            .unwrap();
        s.conn()
            .execute("UPDATE admin_accounts SET role = 'root'", [])
            .await
            .unwrap();
        let err = s.list().await.unwrap_err();
        assert!(err.to_string().contains("root"), "{err}");
        assert!(s.account("ops6").await.is_err());
        // 登录也过不去：认不出的角色既不能当 viewer，也不能当 superadmin
        assert!(s
            .login("ops6", "a-fairly-long-pass", None, 60_000, "")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn oplog_keeps_denied_attempts_and_filters() {
        let (_dir, s) = store("oplog").await;
        let acc = s
            .add("ops7", "a-fairly-long-pass", Role::Viewer)
            .await
            .unwrap();
        s.log_op(&OpRecord {
            account_id: acc.id.clone(),
            actor: acc.name.clone(),
            op: "report.act".into(),
            capability: "destructive".into(),
            target: "abc".into(),
            upstream: "".into(),
            status: OpStatus::Denied,
            detail: "not permitted".into(),
            mfa: false,
        })
        .await
        .unwrap();
        s.log_op(&OpRecord {
            account_id: acc.id.clone(),
            actor: acc.name.clone(),
            op: "report.triage".into(),
            capability: "write".into(),
            target: "abc".into(),
            upstream: "POST ReportDesk::triage_report/abc".into(),
            status: OpStatus::Ok,
            detail: "{\"state\":\"triaged\"}".into(),
            mfa: true,
        })
        .await
        .unwrap();
        let all = s.ops(&OpLogQuery::default()).await.unwrap();
        assert_eq!(all.total, 2);
        assert_eq!(all.rows[0].op, "report.triage", "新的在前");
        let denied = s
            .ops(&OpLogQuery {
                status: Some("denied".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(denied.total, 1);
        assert_eq!(denied.rows[0].op, "report.act");
        let combo = s
            .ops(&OpLogQuery {
                actor: Some("ops7".into()),
                op: Some("report.triage".into()),
                from: Some(1),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(combo.total, 1);
        assert!(combo.rows[0].mfa);
        assert_eq!(
            s.ops(&OpLogQuery {
                actor: Some("ghost".into()),
                ..Default::default()
            })
            .await
            .unwrap()
            .total,
            0
        );
    }

    #[tokio::test]
    async fn oplog_rejects_absurdly_long_detail() {
        let (_dir, s) = store("oplog-detail").await;
        let acc = s
            .add("ops8", "a-fairly-long-pass", Role::Viewer)
            .await
            .unwrap();
        let err = s
            .log_op(&OpRecord {
                account_id: acc.id.clone(),
                actor: acc.name.clone(),
                op: "x".into(),
                capability: "read".into(),
                target: "".into(),
                upstream: "".into(),
                status: OpStatus::Ok,
                detail: "y".repeat(DETAIL_MAX_CHARS + 1),
                mfa: false,
            })
            .await
            .unwrap_err();
        assert!(err.to_string().contains("2048"), "{err}");
        assert_eq!(s.ops(&OpLogQuery::default()).await.unwrap().total, 0);
    }

    #[tokio::test]
    async fn session_tokens_are_hashed_at_rest_but_still_work() {
        let (_dir, s) = store("session-hash").await;
        s.add("ops-hash", "a-fairly-long-pass", Role::Viewer)
            .await
            .unwrap();
        let (_, token) = s
            .login("ops-hash", "a-fairly-long-pass", None, 60_000, "")
            .await
            .unwrap();
        let stored: String = s
            .conn()
            .query_row("SELECT token FROM admin_sessions", [], |r| r.get(0))
            .await
            .unwrap();
        assert!(
            stored.starts_with("hmac-sha256:"),
            "库里必须是带密钥摘要，不是 bearer: {stored}"
        );
        assert_ne!(stored, token, "原始 bearer 不能落库");
        assert_eq!(
            s.session(&token).await.unwrap().unwrap().account_id,
            s.account("ops-hash").await.unwrap().unwrap().id
        );
        s.logout(&token).await.unwrap();
        assert!(s.session(&token).await.unwrap().is_none());
        // 拿库里的摘要当 bearer 用也不能通过：session() 会再哈希一次。
        assert!(s.session(&stored).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn totp_secret_is_sealed_at_rest_and_survives_restart() {
        let dir = TmpDir::create("totp-sealed");
        let path = dir.join("adminx.db");
        let s1 = AccountStore::open(&path).await.unwrap();
        s1.add("ops-sealed", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let secret = s1.totp_enroll("ops-sealed").await.unwrap();
        let stored: String = s1
            .conn()
            .query_row(
                "SELECT totp_secret FROM admin_accounts WHERE name = 'ops-sealed'",
                [],
                |r| r.get(0),
            )
            .await
            .unwrap();
        assert!(stored.starts_with("v1:"), "TOTP 必须信封加密: {stored}");
        assert!(!stored.contains(&secret), "密文里不能出现明文 seed");
        drop(s1);

        let s2 = AccountStore::open(&path).await.unwrap();
        let confirm_code = current_code(&secret);
        s2.totp_confirm("ops-sealed", &confirm_code).await.unwrap();
        assert!(s2.account("ops-sealed").await.unwrap().unwrap().mfa_enabled);
        // confirm 已消费当前步（#669 #3 防重放），login 必须用下一严格递增步码。
        let login_code = next_code(&secret);
        let (sess, token) = s2
            .login(
                "ops-sealed",
                "a-fairly-long-pass",
                Some(&login_code),
                60_000,
                "",
            )
            .await
            .unwrap();
        assert!(sess.mfa, "重启后仍能用同一 seed 验码");
        drop(s2);
        let s3 = AccountStore::open(&path).await.unwrap();
        assert!(
            s3.session(&token).await.unwrap().is_some(),
            "同一 master key 下会话摘要必须跨重启可校验"
        );
    }

    #[tokio::test]
    async fn legacy_plaintext_totp_is_encrypted_and_raw_sessions_dropped_on_open() {
        let dir = TmpDir::create("legacy-secrets");
        let path = dir.join("adminx.db");
        let s1 = AccountStore::open(&path).await.unwrap();
        let acc = s1
            .add("ops-legacy", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        let legacy_secret = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
        s1.conn()
            .execute(
                "UPDATE admin_accounts SET totp_secret = ?2, totp_enabled = 1 WHERE id = ?1",
                params![acc.id, legacy_secret],
            )
            .await
            .unwrap();
        s1.conn()
            .execute(
                "INSERT INTO admin_sessions(token, account_id, created_at, expires_at, mfa, ip)
                 VALUES('legacy-raw-token', ?1, 1, 99999999999999, 0, '')",
                params![acc.id],
            )
            .await
            .unwrap();
        drop(s1);

        let s2 = AccountStore::open(&path).await.unwrap();
        let stored: String = s2
            .conn()
            .query_row(
                "SELECT totp_secret FROM admin_accounts WHERE name = 'ops-legacy'",
                [],
                |r| r.get(0),
            )
            .await
            .unwrap();
        assert!(
            stored.starts_with("v1:"),
            "旧明文 seed 必须在 open 时加密: {stored}"
        );
        let legacy_sessions: i64 = s2
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM admin_sessions WHERE token = 'legacy-raw-token'",
                [],
                |r| r.get(0),
            )
            .await
            .unwrap();
        assert_eq!(legacy_sessions, 0, "旧 raw session 必须清掉");
        let code = current_code(legacy_secret);
        s2.totp_disable("ops-legacy", &code).await.unwrap();
        assert!(!s2.account("ops-legacy").await.unwrap().unwrap().mfa_enabled);
    }

    #[tokio::test]
    async fn missing_master_key_for_encrypted_totp_refuses_to_open() {
        let dir = TmpDir::create("missing-master-key");
        let path = dir.join("adminx.db");
        let s1 = AccountStore::open(&path).await.unwrap();
        s1.add("ops-no-key", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        s1.totp_enroll("ops-no-key").await.unwrap();
        drop(s1);
        let key_path = path.with_file_name("adminx.db.master.key");
        std::fs::remove_file(&key_path).unwrap();
        let err = AccountStore::open(&path)
            .await
            .err()
            .expect("missing key must fail");
        assert!(matches!(err, AdminError::SecretProtection), "{err}");
    }

    #[tokio::test]
    async fn tampered_totp_ciphertext_fails_closed() {
        let (_dir, s) = store("totp-tampered").await;
        let acc = s
            .add("ops-tampered", "a-fairly-long-pass", Role::Superadmin)
            .await
            .unwrap();
        s.conn()
            .execute(
                "UPDATE admin_accounts SET totp_secret = 'v1:not-a-valid-ciphertext', totp_enabled = 1 WHERE id = ?1",
                params![acc.id],
            ).await
            .unwrap();
        let err = s
            .login(
                "ops-tampered",
                "a-fairly-long-pass",
                Some("000000"),
                60_000,
                "",
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AdminError::SecretProtection), "{err}");
    }

    #[tokio::test]
    async fn action_parser_accepts_both_shapes_and_rejects_garbage() {
        assert_eq!(
            parse_action(&serde_json::json!({"action": "warn"})).unwrap(),
            Action::Warn
        );
        assert_eq!(
            parse_action(&serde_json::json!({"action": {"action": "ban"}})).unwrap(),
            Action::Ban
        );
        assert_eq!(
            parse_action(&serde_json::json!({"action": "mute", "duration_ms": 60_000})).unwrap(),
            Action::Mute {
                duration_ms: 60_000
            }
        );
        // 平铺的 mute 缺时长：不许猜
        assert!(parse_action(&serde_json::json!({"action": "mute"})).is_err());
        assert!(parse_action(&serde_json::json!({"note": "只有备注"})).is_err());
        assert!(parse_action(&serde_json::json!({"action": "shoot"})).is_err());
        assert_eq!(
            parse_note(&serde_json::json!({"note": "  有依据 "})).unwrap(),
            "有依据"
        );
        assert!(parse_note(&serde_json::json!({"note": "   "})).is_err());
        assert!(parse_note(&serde_json::json!({})).is_err());
    }
}
