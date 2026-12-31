//! 身份域（G02）：账号会话、设备生命周期、验证码登录、扫码登录、设置与偏好。
//!
//! # 分层约定
//!
//! `crates/platform` 保留 HTTP 传输与路由；**规则**只在这里实现一次。表结构
//! 以 `schema/proposals/G02/identity.sql` 为准，迁移由 G00 串行合入（见
//! `integration-requests/G02/`）。
//!
//! # 公共约束
//!
//! * 所有写命令幂等（重复提交返回同一结果，不产生第二行）；
//! * 错误与日志不出现 token、密码、验证码、手机号明文；
//! * 失败封闭：任何"看起来像授权"的中间态（已扫码、已同意）都不等于会话。

// 内联单测与 `tests/common/pg.rs`（被 src 模块经 `#[path]` 引入 lib test crate）按
// 包名引用自身；Rust 2018 需显式自别名才能在 crate 内解析 `wxlike_identity::…`。
extern crate self as wxlike_identity;

use rand::RngCore as _;

pub mod consent;
pub mod device;
pub mod governance;
pub mod login_challenge;
pub mod preferences;
pub mod sms_channel;
pub mod sms_cooldown;
pub mod sqlport;

pub mod qr_login;
pub mod qr_rate;
pub mod recovery;
pub mod refresh;
pub(crate) mod refresh_grace;
pub mod session;
pub mod step_up;
pub mod throttle;

/// 令牌随机字节数（32B = 256 bit，与平台 `auth::TOKEN_BYTES` 同口径）。
pub const TOKEN_BYTES: usize = 32;
/// 访问令牌默认有效期：2 小时。
pub const ACCESS_TTL_MS: i64 = 2 * 60 * 60 * 1000;
/// 刷新令牌默认有效期：30 天。
pub const REFRESH_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// step-up 授权有效期：5 分钟。
pub const STEP_UP_TTL_MS: i64 = 5 * 60 * 1000;
/// 设备标签/机型等自由文本上限。
pub const MAX_LABEL_CHARS: usize = 64;

/// 身份域错误。**不含**任何凭据值：`Display` 只描述类别，便于直接进日志。
#[derive(Debug, thiserror::Error)]
pub enum IdError {
    #[error("bad input: {0}")]
    BadInput(&'static str),
    #[error("unauthorized: {0}")]
    Unauthorized(&'static str),
    #[error("forbidden: {0}")]
    Forbidden(&'static str),
    #[error("not found: {0}")]
    NotFound(&'static str),
    #[error("conflict: {0}")]
    Conflict(&'static str),
    #[error("expired")]
    Expired,
    #[error("rate limited, retry after {retry_after_ms} ms")]
    RateLimited { retry_after_ms: i64 },
    /// 库里的一行读不出合法状态：这是**数据损坏**，不是客户端错误。
    ///
    /// 只有这一条会走到 500。以前的做法是把无法识别的值折成一个"看着还行"
    /// 的默认值（作业种类折成 export、游标折成 0），坏数据就此伪装成功能正常。
    /// 宁可让请求失败，也不给用户/评审一个假象。
    #[error("corrupt stored row: {0}")]
    Corrupt(&'static str),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    /// 跨后端存储错误（PG 端口）。identity 不依赖平台类型，只存文本。
    #[error("storage error: {0}")]
    Storage(String),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, IdError>;

// 让存储层的共享错误可以 `?` 自动转换到 `IdError`；映射形状由
// `wxlike_core::storage_error_from!` 统一生成（新增变体会在此处编译失败）。
wxlike_core::storage_error_from!(IdError);

/// 令牌/凭据的受众。管理面与用户面**不共用**令牌。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    User,
    Admin,
}

impl Audience {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Admin => "admin",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "user" => Some(Self::User),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// 当前毫秒时间戳（与平台同源，测试可注入固定时钟）。
pub fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

/// `n` 字节熵的十六进制串。
pub fn random_hex(n: usize) -> String {
    let mut buf = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// 令牌落库前的摘要：库里只有摘要，泄露库文件不等于泄露可用凭据。
pub fn digest(token: &str) -> String {
    wxlike_core::msgmeta::sha256_hex(token.as_bytes())
}

/// 定长比较，避免把匹配位置泄漏给本地计时观察。
///
/// #671：委托 `wxlike_core::secure::constant_time_eq`（全仓唯一实现），
/// 不再在长度不同时提前短路；保留 `pub` 签名以兼容既有调用方。
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    wxlike_core::secure::constant_time_eq(a, b)
}

/// 自由文本字段的长度与字符检查（设备名、备注等用户输入）。
pub fn check_label(raw: &str, what: &'static str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > MAX_LABEL_CHARS {
        return Err(IdError::BadInput(what));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(IdError::BadInput(what));
    }
    Ok(trimmed.to_string())
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS identity_device (
    device_id     TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL,
    platform      TEXT NOT NULL,
    label         TEXT NOT NULL DEFAULT '',
    os_version    TEXT NOT NULL DEFAULT '',
    app_version   TEXT NOT NULL DEFAULT '',
    identity_key  TEXT NOT NULL DEFAULT '',
    trust         TEXT NOT NULL DEFAULT 'unverified',
    created_at    INTEGER NOT NULL,
    last_seen     INTEGER NOT NULL,
    revoked_at    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_identity_device_user
    ON identity_device(user_id, revoked_at);

CREATE TABLE IF NOT EXISTS identity_refresh (
    token_hash  TEXT PRIMARY KEY,
    sid         TEXT NOT NULL,
    user_id     TEXT NOT NULL,
    device_id   TEXT NOT NULL,
    audience    TEXT NOT NULL DEFAULT 'user',
    generation  INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    used_at     INTEGER,
    revoked_at  INTEGER,
    grace_at    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_identity_refresh_sid ON identity_refresh(sid);
CREATE INDEX IF NOT EXISTS idx_identity_refresh_device
    ON identity_refresh(user_id, device_id);

CREATE TABLE IF NOT EXISTS identity_step_up (
    user_id     TEXT NOT NULL,
    sid         TEXT NOT NULL,
    purpose     TEXT NOT NULL,
    granted_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    consumed_at INTEGER,
    PRIMARY KEY (user_id, sid, purpose)
);

CREATE TABLE IF NOT EXISTS identity_throttle (
    bucket        TEXT PRIMARY KEY,
    window_start  INTEGER NOT NULL,
    attempts      INTEGER NOT NULL,
    blocked_until INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS identity_challenge (
    id            TEXT PRIMARY KEY,
    phone_e164    TEXT NOT NULL,
    phone_hash    TEXT NOT NULL,
    purpose       TEXT NOT NULL,
    device_id     TEXT NOT NULL DEFAULT '',
    code_hash     TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    expires_at    INTEGER NOT NULL,
    resend_after  INTEGER NOT NULL,
    attempts      INTEGER NOT NULL DEFAULT 0,
    max_attempts  INTEGER NOT NULL,
    consumed_at   INTEGER
);
CREATE INDEX IF NOT EXISTS idx_identity_challenge_phone
    ON identity_challenge(phone_hash, purpose, created_at);

CREATE TABLE IF NOT EXISTS identity_consent (
    id        TEXT PRIMARY KEY,
    user_id   TEXT NOT NULL,
    doc       TEXT NOT NULL,
    version   TEXT NOT NULL,
    purpose   TEXT NOT NULL,
    locale    TEXT NOT NULL DEFAULT '',
    agreed_at INTEGER NOT NULL,
    ip_hash   TEXT NOT NULL DEFAULT '',
    UNIQUE(user_id, doc, version)
);

CREATE TABLE IF NOT EXISTS identity_qr (
    id          TEXT PRIMARY KEY,
    secret_hash TEXT NOT NULL,
    state       TEXT NOT NULL DEFAULT 'pending',
    pkce_hash   TEXT NOT NULL DEFAULT '',
    device_id   TEXT NOT NULL DEFAULT '',
    platform    TEXT NOT NULL DEFAULT '',
    label       TEXT NOT NULL DEFAULT '',
    ip_hint     TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    scanned_by  TEXT NOT NULL DEFAULT '',
    scanned_at  INTEGER,
    decided_at  INTEGER,
    consumed_at INTEGER
);

CREATE TABLE IF NOT EXISTS identity_pref (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id    TEXT NOT NULL,
    key        TEXT NOT NULL,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    device_id  TEXT NOT NULL DEFAULT '',
    UNIQUE(user_id, key)
);

CREATE TABLE IF NOT EXISTS identity_job (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL,
    kind         TEXT NOT NULL,
    status       TEXT NOT NULL DEFAULT 'queued',
    requested_at INTEGER NOT NULL,
    started_at   INTEGER,
    finished_at  INTEGER,
    artifact     TEXT NOT NULL DEFAULT '',
    bytes        INTEGER NOT NULL DEFAULT 0,
    error        TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_identity_job_user ON identity_job(user_id, requested_at);
-- M-47：同一 user/kind 只允许一条 queued/running。旧库可能已有重复行，
-- 因此唯一索引由 `ensure_job_open_unique` 先收敛再创建，不能直接写在这里：
-- `CREATE UNIQUE INDEX` 撞到历史重复行会让整个 migrate 失败。

CREATE TABLE IF NOT EXISTS identity_export_link (
    token_hash TEXT PRIMARY KEY,
    job_id     TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    used_at    INTEGER
);

CREATE TABLE IF NOT EXISTS identity_reset_token (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    used_at    INTEGER
);

-- G02 新增（借 Tinode auth/token/auth_token.go 的 tokenLayout）：
-- 一次会话的"令牌载荷"侧车：认证级别、特性位、序列号。
-- 之所以单独一张表而不是往平台的 sessions 上加列：sessions 由平台建，
-- 加列等于改别人的合同；这里的三列全部由本 crate 写、本 crate 读。
CREATE TABLE IF NOT EXISTS identity_session_token (
    sid        TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL,
    auth_level TEXT NOT NULL DEFAULT 'auth',
    features   TEXT NOT NULL DEFAULT '',
    serial     INTEGER NOT NULL DEFAULT 0,
    issued_at  INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

-- M017：侧车表与平台访问表分家。`identity_session_token` 在 PG 上是
-- platform 的访问会话表（token 主键），无法同时承载 sid 主键的侧车；
-- 新代码统一读写 `identity_session_meta`，旧表仅保留作历史兼容/回填来源。
CREATE TABLE IF NOT EXISTS identity_session_meta (
    sid        TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL,
    auth_level TEXT NOT NULL DEFAULT 'auth',
    features   TEXT NOT NULL DEFAULT '',
    serial     INTEGER NOT NULL DEFAULT 0,
    issued_at  INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_identity_session_meta_user
    ON identity_session_meta(user_id);
CREATE INDEX IF NOT EXISTS idx_identity_session_meta_expiry
    ON identity_session_meta(expires_at);
INSERT OR IGNORE INTO identity_session_meta(
    sid, user_id, auth_level, features, serial, issued_at, expires_at
)
SELECT sid, user_id, auth_level, features, serial, issued_at, expires_at
FROM identity_session_token;

-- M018 的 SQLite 对应：删掉访问会话行后，如果同一 sid 已没有任何
-- `sessions` 行，就清掉侧车。platform repo 的 delete_by_token /
-- delete_by_user / delete_expired_batch 只碰 `sessions`，这里兜底。
CREATE TRIGGER IF NOT EXISTS identity_session_meta_cleanup
AFTER DELETE ON sessions
FOR EACH ROW WHEN OLD.sid IS NOT NULL
BEGIN
  DELETE FROM identity_session_meta
  WHERE sid = OLD.sid
    AND NOT EXISTS (SELECT 1 FROM sessions WHERE sid = OLD.sid);
END;

-- 全局令牌序列号（上游 config 里的 serial_num：一次性作废所有已签发令牌）。
-- 单行表，id 恒为 1，避免"取最新一行"这种靠 ORDER BY 兜底的读法。
CREATE TABLE IF NOT EXISTS identity_token_serial (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    serial     INTEGER NOT NULL,
    rotated_at INTEGER NOT NULL
);

-- G02 新增（借 Tinode auth/code 与 validate/email 的重试语义）：
-- 与 identity_throttle 的固定窗口不同，这一张是**跟着凭据本身走**的计数器：
-- 窗口过期不重置，只有验证成功或重新下发才清零。
CREATE TABLE IF NOT EXISTS identity_retry (
    bucket     TEXT PRIMARY KEY,
    attempts   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);
"#;

/// 访问会话表的**规范形状**（平台 `sessions` + G02 新增 `audience` 列）。
///
/// 真实库里这张表由平台建；这里只在缺失时建出来（测试与新建库），
/// 已存在时只补列——迁移编号与正式执行归 G00。
const SESSIONS: &str = r#"
CREATE TABLE IF NOT EXISTS sessions (
    token       TEXT PRIMARY KEY,
    user_id     TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    sid         TEXT,
    device_id   TEXT NOT NULL DEFAULT '',
    device_name TEXT NOT NULL DEFAULT '',
    ip          TEXT NOT NULL DEFAULT '',
    last_seen   INTEGER NOT NULL DEFAULT 0,
    audience    TEXT NOT NULL DEFAULT 'user'
);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);
"#;

/// 建表 + 补列。可重复执行（幂等），失败不改动已有数据。
pub fn migrate(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch(SESSIONS)?;
    conn.execute_batch(SCHEMA)?;
    qr_rate::migrate(conn)?;
    sms_cooldown::migrate(conn)?;
    ensure_job_open_unique(conn)?;
    governance::migrate(conn)?;
    ensure_sessions_audience(conn)?;
    ensure_refresh_grace(conn)
}

/// 老库补 `grace_at` 列（轮换宽限补发用）：存在才补，缺表就跳过。
fn ensure_refresh_grace(conn: &rusqlite::Connection) -> Result<()> {
    let mut have = Vec::new();
    {
        let Ok(mut stmt) = conn.prepare("PRAGMA table_info(identity_refresh)") else {
            return Ok(());
        };
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for name in rows {
            have.push(name?);
        }
    }
    if have.is_empty() {
        return Ok(());
    }
    if !have.iter().any(|name| name == "grace_at") {
        conn.execute_batch("ALTER TABLE identity_refresh ADD COLUMN grace_at INTEGER;")?;
    }
    Ok(())
}

/// M-47：收敛历史重复的开放作业，再建部分唯一索引。
///
/// 同一 `(user_id, kind)` 只保留一条 `queued/running`：优先保留 `running`
/// 行（正在执行的工作不能被较新的排队行顶掉），同类状态再保留最新请求。
/// 更老的重复行标成 `failed` 并留下原因。这样旧库升级不会因为唯一索引
/// 创建失败而卡死，也不会让 worker 永远先撞到一条坏行。整个过程可重入：
/// 索引已存在时 UPDATE 不再命中，`IF NOT EXISTS` 也不报错。
fn ensure_job_open_unique(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch(
        "UPDATE identity_job \
         SET status = 'failed', \
             error = 'superseded open job', \
             finished_at = COALESCE(finished_at, requested_at) \
         WHERE status IN ('queued', 'running') \
           AND EXISTS ( \
             SELECT 1 FROM identity_job newer \
             WHERE newer.user_id = identity_job.user_id \
               AND newer.kind = identity_job.kind \
               AND newer.status IN ('queued', 'running') \
               AND ( \
                 (identity_job.status = 'queued' AND newer.status = 'running') \
                 OR ( \
                   newer.status = identity_job.status \
                   AND (newer.requested_at > identity_job.requested_at \
                        OR (newer.requested_at = identity_job.requested_at \
                            AND newer.id > identity_job.id)) \
                 ) \
               ) \
           ); \
         CREATE UNIQUE INDEX IF NOT EXISTS idx_identity_job_one_open \
           ON identity_job(user_id, kind) \
           WHERE status IN ('queued', 'running');",
    )?;
    Ok(())
}

/// 老库补 `audience` 列：存在才补，缺表就跳过（由平台建表时自带）。
fn ensure_sessions_audience(conn: &rusqlite::Connection) -> Result<()> {
    let mut have = Vec::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(sessions)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for name in rows {
            have.push(name?);
        }
    }
    if !have.iter().any(|name| name == "audience") {
        conn.execute_batch(
            "ALTER TABLE sessions ADD COLUMN audience TEXT NOT NULL DEFAULT 'user';",
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use rusqlite::Connection;

    /// 每个测试一份真实 SQLite（内存库）：跑真实 DDL、真实 SQL，不用假存储。
    pub fn db() -> Connection {
        wxlike_core::test_support::memory_db(|conn| super::migrate(conn).expect("migrate"))
            .expect("in-memory db")
    }
}

#[cfg(test)]
mod ct_eq_tests {
    use super::ct_eq;

    #[tokio::test]
    async fn equal_bytes_match() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(ct_eq(b"", b""));
    }

    #[tokio::test]
    async fn unequal_bytes_or_lengths_do_not_match() {
        assert!(!ct_eq(b"abc", b"ab0"));
        // 长度不同必须返回 false；委托 constant_time_eq 跑满较长一侧，
        // 不再因 `a.len() == b.len()` 短路提前返回（#671）。
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"ab", b"abc"));
        assert!(!ct_eq(b"", b"a"));
    }
}

#[cfg(test)]
pub(crate) fn test_block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(f)
}
