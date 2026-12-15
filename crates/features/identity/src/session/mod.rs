//! G02-01 账号会话：签发、鉴权、登出。
//!
//! 与平台既有 `sessions` 表同形（`token` 存摘要、`sid` 供设备页寻址），本模块
//! 补的是**规则**：设备必须活跃、受众必须匹配（管理面与用户面令牌不通用）、
//! 登出要连带作废刷新链并给出缓存清理事件。
//!
//! 令牌是 32 字节随机数，库里只有 `sha256` 摘要；`Display`/日志里永远不出现
//! 明文令牌。

use rusqlite::Connection;

use crate::sqlport::{ColKind, SqlExec, SqlParam, SqliteExec};
use crate::{digest, random_hex, Audience, IdError, Result, ACCESS_TTL_MS, TOKEN_BYTES};

/// `sid` 字节数（12B → 24 hex，够用且能进 URL）。
pub const SID_BYTES: usize = 12;
/// 过期清扫批量上限，避免一次登出把整个表扫穿。
pub const PURGE_LIMIT: i64 = 500;
/// 过期判定的提前量：**只适用于秒粒度的签名令牌**（见 `refresh::verify_ticket`）。
///
/// 上游 `auth_token.Authenticate` 的 `expires.Before(now.Add(1s))` 是
/// `tokenLayout.Expires` 用 **unix 秒** 编码的直接后果：一枚"还剩 0.4 秒"的令牌
/// 在下一秒的任何一次比对里都会翻转结论，所以干脆把判定点前移一秒。
/// 本平台的会话/刷新行存的是毫秒，不存在这个舍入问题，**所以 `session::authenticate`
/// 不套用这个提前量**——套了只会让临期会话凭空少一秒寿命（`tests/
/// session_device_lifecycle.rs` 的边界断言就是被它抓出来的）。
pub const EXPIRY_SKEW_SECS: i64 = 1;

/// 认证级别（借 `server/auth/auth.go` 的 `Level`）。
///
/// 顺序即强弱，对应上游 `iota * 10` 的 0/10/20/30：判定一律用 `>=`，
/// 不要用 `==`——上游 `token.Authenticate` 检查的就是
/// `auth.Level(tl.AuthLevel) > auth.LevelRoot` 这种范围式合法性判定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AuthLevel {
    /// 未认证。
    None,
    /// 匿名/轻认证（临时凭据）。
    Anon,
    /// 完整认证用户。
    Auth,
    /// 超管（本平台用于管理面受众）。
    Root,
}

wxlike_core::auth_level_ops!(AuthLevel);

impl AuthLevel {
    /// 受众要求的最低认证级别：管理面要 `Root`，用户面要 `Auth`。
    ///
    /// `Anon` 与 `None` 因此都进不了任何一面——上游 `selectAccessMode` 的
    /// `LevelNone → ModeNone` 是同一条纪律（认不出来的级别一律无权）。
    pub fn required_for(audience: crate::Audience) -> Self {
        match audience {
            crate::Audience::User => Self::Auth,
            crate::Audience::Admin => Self::Root,
        }
    }

    /// 签发时按受众写定的级别（与 [`AuthLevel::required_for`] 同表，
    /// 分成两个函数是为了让"要求"与"授予"以后能各自收紧而互不影响）。
    pub fn granted_for(audience: crate::Audience) -> Self {
        Self::required_for(audience)
    }
}

/// 令牌特性位（借 `server/auth/auth.go` 的 `Feature`：`V` = 凭据已验证，
/// `L` = **不得用于永久认证一个会话**）。
///
/// `L` 是这次移植里唯一有真实安全后果的一格：上游用它承载"临时认证"
/// （重置密码流程里凭一封邮件拿到的短期凭据），特点是**能问、不能坐**——
/// 拿它开出来的会话不许轮换出刷新链，也不许长期留在会话表里。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Features(u16);

impl Features {
    /// `FeatureValidated`。
    pub const VALIDATED: u16 = 1;
    /// `FeatureNoLogin`。
    pub const NO_LOGIN: u16 = 1 << 1;
    const ALPHABET: [(u16, char); 2] = [(Self::VALIDATED, 'V'), (Self::NO_LOGIN, 'L')];

    pub const fn from_bits(bits: u16) -> Self {
        Features(bits)
    }

    pub const fn bits(self) -> u16 {
        self.0
    }

    pub const fn empty() -> Self {
        Features(0)
    }

    pub fn contains(self, flag: u16) -> bool {
        self.0 & flag != 0
    }

    pub fn with(self, flag: u16) -> Self {
        Features(self.0 | flag)
    }

    /// `MarshalText`：按 `V`、`L` 的顺序拼字母，空集是空串。
    pub fn to_flags(self) -> String {
        Self::ALPHABET
            .iter()
            .filter(|(bit, _)| self.0 & bit != 0)
            .map(|(_, c)| *c)
            .collect()
    }

    /// `UnmarshalText`：上游对未知字符**也**是报错的（与 `Feature` 的 Loop 分支
    /// 不同，那边只覆盖 V/L 两个字母）；这里同样拒绝任何表外字符，
    /// 宁可让一行读不出来，也不把"看不懂的特性"当成"没有特性"。
    pub fn parse(raw: &str) -> Result<Self> {
        let mut acc = 0u16;
        for ch in raw.chars() {
            match Self::ALPHABET.iter().find(|(_, c)| *c == ch) {
                Some((bit, _)) => acc |= bit,
                None => return Err(IdError::Corrupt("features")),
            }
        }
        Ok(Features(acc))
    }
}

/// 一次登录的产物。**只在这里**出现明文令牌，调用方负责送达客户端。
#[derive(Clone, PartialEq, Eq)]
pub struct SessionGrant {
    pub sid: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    pub audience: Audience,
}

impl std::fmt::Debug for SessionGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionGrant")
            .field("sid", &self.sid)
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("audience", &self.audience)
            .finish()
    }
}

impl SessionGrant {
    /// 日志/审计用的脱敏描述：不含任何凭据。
    pub fn audit_label(&self) -> String {
        format!("sid={} audience={}", self.sid, self.audience.as_str())
    }

    /// 剩余寿命（上游 `auth.Rec.Lifetime = auth.Duration(time.Until(expires))`）。
    ///
    /// 已过期的算 0，不给负数：负寿命在上游是"这枚令牌压根不该签"的信号
    /// （`GenSecret` 里 `rec.Lifetime < 0 → ErrExpired`），本平台在签发时就拦掉了，
    /// 读侧再出现负数只能是时钟回拨，按"没有剩余"处理最安全。
    pub fn time_left(&self, now: i64) -> i64 {
        self.expires_at.saturating_sub(now).max(0)
    }
}

/// 鉴权通过后的调用者上下文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthContext {
    pub sid: String,
    pub user_id: String,
    pub device_id: String,
    pub audience: Audience,
}

/// 设备管理页的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub sid: String,
    pub device_id: String,
    pub device_name: String,
    pub ip: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_seen: i64,
    pub audience: Audience,
}

/// 登出后要清掉的缓存域（由调用方投递到事件总线，本 crate 不发 IO）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheEvent {
    pub scope: &'static str,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogoutOutcome {
    pub sid: String,
    pub user_id: String,
    pub device_id: String,
    pub refresh_revoked: usize,
    pub cache_events: Vec<CacheEvent>,
}

/// 签发会话：先确认设备活跃，再落会话与刷新链。
/// **SQLite 便捷适配入口（非端口双入口）。** 本函数直接接收 `&Connection`，以默认
/// `Features::empty()` 委托给持事务的 `open_with`，事务边界由 `open_with` 负责；
/// 它本身不是可替换存储的端口面。端口核心（`SqlExec`/内存实现可注入，事务由调用方
/// 持有）是 `open_tx_with`；跨存储或生产装配应走 `open_tx_with`。
pub fn open(
    conn: &Connection,
    user_id: &str,
    device_id: &str,
    audience: Audience,
    ttl_ms: i64,
    ip: &str,
    now: i64,
) -> Result<SessionGrant> {
    open_with(
        conn,
        &SessionOpenInput {
            user_id,
            device_id,
            audience,
            ttl_ms,
            ip,
            now,
            features: Features::empty(),
        },
    )
}

/// 令牌侧车的一行（借 `tokenLayout` 的字段：级别、特性位、序列号）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenRecord {
    pub sid: String,
    pub user_id: String,
    pub auth_level: AuthLevel,
    pub features: Features,
    pub serial: i64,
    pub issued_at: i64,
    pub expires_at: i64,
}

/// 端口版：同一份 SQL 在 SQLite / PG 上执行。
pub fn current_serial_with<E: SqlExec + ?Sized>(exec: &E) -> Result<i64> {
    let row = exec.query(
        "SELECT serial FROM identity_token_serial WHERE id = 1",
        &[],
        &[crate::sqlport::ColKind::Int],
    )?;
    match row.and_then(|mut row| row.pop()) {
        Some(crate::sqlport::SqlValue::Int(v)) => Ok(v),
        Some(_) => Err(IdError::Corrupt("token serial column")),
        None => Ok(0),
    }
}

/// 端口版轮转。调用方负责事务；单条 UPSERT 在 SQLite / PG 上原子递增，
/// `RETURNING serial` 把本次真正分配到的序列号带回来。
///
/// M-48：旧实现先读 `serial` 再写 `serial+1`，两个并发轮转会读到同一个旧值，
/// 写出同一个新值——等于少作废一轮令牌。现在数据库行锁/UPSERT 决定顺序，
/// 不再有 read-modify-write 窗口。
pub fn rotate_serial_with<E: SqlExec + ?Sized>(exec: &E, now: i64) -> Result<i64> {
    let row = exec.query(
        "INSERT INTO identity_token_serial(id, serial, rotated_at) VALUES(1, 1, ?1) \
         ON CONFLICT(id) DO UPDATE SET \
           serial = identity_token_serial.serial + 1, rotated_at = excluded.rotated_at \
         RETURNING serial",
        &[SqlParam::Int(now)],
        &[ColKind::Int],
    )?;
    match row.and_then(|mut row| row.pop()) {
        Some(crate::sqlport::SqlValue::Int(v)) => Ok(v),
        Some(_) => Err(IdError::Corrupt("token serial column")),
        None => Err(IdError::Corrupt("token serial upsert")),
    }
}

/// 端口版：会话侧车行。
pub fn token_record_with<E: SqlExec + ?Sized>(exec: &E, sid: &str) -> Result<Option<TokenRecord>> {
    if sid.is_empty() {
        return Ok(None);
    }
    use crate::sqlport::{ColKind, SqlParam};
    let Some(row) = exec.query(
        "SELECT sid, user_id, auth_level, features, serial, issued_at, expires_at \
         FROM identity_session_meta WHERE sid = ?1",
        &[SqlParam::Text(sid.to_string())],
        &[
            ColKind::Text,
            ColKind::Text,
            ColKind::Text,
            ColKind::Text,
            ColKind::Int,
            ColKind::Int,
            ColKind::Int,
        ],
    )?
    else {
        return Ok(None);
    };
    let mut it = row.into_iter();
    let sid = text(it.next())?;
    let user_id = text(it.next())?;
    let level = text(it.next())?;
    let features = text(it.next())?;
    let serial = int(it.next())?;
    let issued_at = int(it.next())?;
    let expires_at = int(it.next())?;
    Ok(Some(TokenRecord {
        sid,
        user_id,
        auth_level: parse_level(&level)?,
        features: Features::parse(&features)?,
        serial,
        issued_at,
        expires_at,
    }))
}

pub(super) fn text(value: Option<crate::sqlport::SqlValue>) -> Result<String> {
    match value {
        Some(crate::sqlport::SqlValue::Text(v)) => Ok(v),
        _ => Err(IdError::Corrupt("session row column")),
    }
}

pub(super) fn int(value: Option<crate::sqlport::SqlValue>) -> Result<i64> {
    match value {
        Some(crate::sqlport::SqlValue::Int(v)) => Ok(v),
        _ => Err(IdError::Corrupt("session row column")),
    }
}

/// `ParseAuthLevel` 的严格版：表外值报错而不是回 `LevelNone`。
///
/// 上游可以宽松，因为它只拿这个函数解析配置文件里写死的三个词；
/// 这里解析的是**库里的一行**，`"roo"` 折成 `None` 与折成 `Root` 之间的差别
/// 就是"少一个字母的拼写错误能不能提权"。空串是 `None`（上游 `MarshalText` 的
/// 逆运算），不是错误。
fn parse_level(raw: &str) -> Result<AuthLevel> {
    match raw {
        "" => Ok(AuthLevel::None),
        "anon" | "ANON" | "auth" | "AUTH" | "root" | "ROOT" => Ok(AuthLevel::parse(raw)),
        _ => Err(IdError::Corrupt("auth_level")),
    }
}

/// 签发会话所需的全部字段（`open_with` / `open_tx_with` 共用）。
pub struct SessionOpenInput<'a> {
    pub user_id: &'a str,
    pub device_id: &'a str,
    pub audience: Audience,
    pub ttl_ms: i64,
    pub ip: &'a str,
    pub now: i64,
    pub features: Features,
}

/// 带特性位的签发入口（`Features::NO_LOGIN` 造"临时认证"会话，见 [`Features`]）。
///
/// **SQLite 事务适配层（非端口双入口；注意命名）。** 名字虽带 `_with`，但本函数直接
/// 接收 `&Connection`，在内部 `unchecked_transaction` + 调用 `open_tx_with` + `commit`，
/// 负责会话/侧车/刷新链多语句的事务边界，是 SQLite 装配适配，**不是**可注入 `SqlExec`
/// 的端口核心。真正的端口面（`SqlExec`/内存实现可注入，事务由调用方持有）是
/// `open_tx_with`；跨存储或生产装配应走 `open_tx_with`，本函数仅在 SQLite 适配处调用。
pub fn open_with(conn: &Connection, input: &SessionOpenInput<'_>) -> Result<SessionGrant> {
    let tx = conn.unchecked_transaction()?;
    let grant = open_tx_with(&SqliteExec(&tx), input)?;
    tx.commit()?;
    Ok(grant)
}

/// 端口版 `open_with`：**调用方负责事务**。平台 `Db::with_tx` 把
/// SQLite/PG 的 `sessions` 访问行与 `identity_session_meta` 侧车行放在
/// 同一个事务里，任一失败整体回滚。
pub fn open_tx_with<E: SqlExec + ?Sized>(
    exec: &E,
    input: &SessionOpenInput<'_>,
) -> Result<SessionGrant> {
    let SessionOpenInput {
        user_id,
        device_id,
        audience,
        ttl_ms,
        ip,
        now,
        features,
    } = *input;
    require_active_device_with(exec, user_id, device_id)?;
    let ttl_ms = normalize_ttl(ttl_ms)?;
    let sid = random_hex(SID_BYTES);
    let access = random_hex(TOKEN_BYTES);
    let expires_at = now.saturating_add(ttl_ms);
    write_session_rows_with(
        exec,
        &SessionRowsInput {
            user_id,
            device_id,
            ip,
            now,
            expires_at,
            sid: &sid,
            access: &access,
            audience,
            features,
        },
    )?;
    let refresh =
        crate::refresh::issue_default_with(exec, user_id, &sid, device_id, audience, now)?;
    Ok(SessionGrant {
        sid,
        access_token: access,
        refresh_token: refresh,
        expires_at,
        audience,
    })
}

/// `ttl_ms` 的两条上游规则：`0` 用缺省，负数视为已过期。
fn normalize_ttl(ttl_ms: i64) -> Result<i64> {
    match ttl_ms {
        0 => Ok(ACCESS_TTL_MS),
        n if n < 0 => Err(IdError::Expired),
        n => Ok(n),
    }
}

/// 写入会话行与侧车行所需的全部字段。
struct SessionRowsInput<'a> {
    pub user_id: &'a str,
    pub device_id: &'a str,
    pub ip: &'a str,
    pub now: i64,
    pub expires_at: i64,
    pub sid: &'a str,
    pub access: &'a str,
    pub audience: Audience,
    pub features: Features,
}

fn write_session_rows_with<E: SqlExec + ?Sized>(
    exec: &E,
    input: &SessionRowsInput<'_>,
) -> Result<()> {
    let SessionRowsInput {
        user_id,
        device_id,
        ip,
        now,
        expires_at,
        sid,
        access,
        audience,
        features,
    } = *input;
    exec.exec(
        "INSERT INTO sessions(token, user_id, created_at, expires_at, sid, device_id, \
         device_name, ip, last_seen, audience) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, '', ?7, ?3, ?8)",
        &[
            SqlParam::Text(digest(access)),
            SqlParam::Text(user_id.to_string()),
            SqlParam::Int(now),
            SqlParam::Int(expires_at),
            SqlParam::Text(sid.to_string()),
            SqlParam::Text(device_id.to_string()),
            SqlParam::Text(ip.to_string()),
            SqlParam::Text(audience.as_str().to_string()),
        ],
    )?;
    let serial = current_serial_with(exec)?;
    exec.exec(
        "INSERT INTO identity_session_meta(sid, user_id, auth_level, features, serial, \
         issued_at, expires_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        &[
            SqlParam::Text(sid.to_string()),
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(AuthLevel::granted_for(audience).as_str().to_string()),
            SqlParam::Text(features.to_flags()),
            SqlParam::Int(serial),
            SqlParam::Int(now),
            SqlParam::Int(expires_at),
        ],
    )?;
    Ok(())
}

/// 临时认证会话（`L` 位）：能过鉴权，**不许**拿去换刷新链。
///
/// 上游用它承载"凭一封邮件/一条短信短暂证明你是谁"的那一步：
/// `FeatureNoLogin` 的注释就是 *"the token should not be used to permanently
/// authenticate a session"*。本平台同款用途是重置密码/改绑手机后的确认页。
/// **SQLite 事务适配层（非端口双入口）。** 本函数直接接收 `&Connection`，在内部开启
/// 事务、调用 `open_temp_with` 后提交；临时会话的多语句与提交回滚边界在本层，属于
/// SQLite 装配适配。端口核心（`SqlExec`/内存实现可注入，事务由调用方持有）是
/// `open_temp_with`（其内部再走 `open_tx_with`）；跨存储或生产装配应走端口核心。
pub fn open_temp(
    conn: &Connection,
    user_id: &str,
    device_id: &str,
    audience: Audience,
    ttl_ms: i64,
    ip: &str,
    now: i64,
) -> Result<SessionGrant> {
    let tx = conn.unchecked_transaction()?;
    let grant = open_temp_with(
        &SqliteExec(&tx),
        user_id,
        device_id,
        audience,
        ttl_ms,
        ip,
        now,
    )?;
    tx.commit()?;
    Ok(grant)
}

/// 端口版临时会话：调用方负责事务。
pub fn open_temp_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    device_id: &str,
    audience: Audience,
    ttl_ms: i64,
    ip: &str,
    now: i64,
) -> Result<SessionGrant> {
    open_tx_with(
        exec,
        &SessionOpenInput {
            user_id,
            device_id,
            audience,
            ttl_ms,
            ip,
            now,
            features: Features::empty().with(Features::NO_LOGIN),
        },
    )
}

/// 默认 2 小时有效期的便捷入口。
/// **SQLite 便捷适配入口（非端口双入口）。** 本函数直接接收 `&Connection`，以
/// `ACCESS_TTL_MS` 默认有效期委托给 `open`（后者经 `open_with` 持有事务）；它本身
/// 不是端口面。端口核心（`SqlExec`/内存实现可注入，事务由调用方持有）是
/// `open_default_with`（内部走 `open_tx_with`）；跨存储或生产装配应走端口核心。
pub fn open_default(
    conn: &Connection,
    user_id: &str,
    device_id: &str,
    audience: Audience,
    ip: &str,
    now: i64,
) -> Result<SessionGrant> {
    open(conn, user_id, device_id, audience, ACCESS_TTL_MS, ip, now)
}

/// 端口版默认签发：调用方负责事务，适合扫码兑换这类"开会话 + 改其它表"的流程。
pub fn open_default_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    device_id: &str,
    audience: Audience,
    ip: &str,
    now: i64,
) -> Result<SessionGrant> {
    open_tx_with(
        exec,
        &SessionOpenInput {
            user_id,
            device_id,
            audience,
            ttl_ms: ACCESS_TTL_MS,
            ip,
            now,
            features: Features::empty(),
        },
    )
}

/// 端口版鉴权：同一组规则在 SQLite / PG 上执行。
pub fn authenticate_with<E: SqlExec + ?Sized>(
    exec: &E,
    access_token: &str,
    audience: Audience,
    now: i64,
) -> Result<AuthContext> {
    use crate::sqlport::{ColKind, SqlParam};
    let Some(row) = exec.query(
        "SELECT user_id, sid, device_id, expires_at, audience FROM sessions WHERE token = ?1",
        &[SqlParam::Text(digest(access_token))],
        &[
            ColKind::Text,
            ColKind::OptText,
            ColKind::Text,
            ColKind::Int,
            ColKind::Text,
        ],
    )?
    else {
        return Err(IdError::Unauthorized("invalid or expired token"));
    };
    let mut it = row.into_iter();
    let user_id = text(it.next())?;
    let sid = match it.next() {
        Some(crate::sqlport::SqlValue::Text(v)) => Some(v),
        Some(crate::sqlport::SqlValue::Null) => None,
        _ => return Err(IdError::Corrupt("session sid column")),
    };
    let device_id = text(it.next())?;
    let expires_at = int(it.next())?;
    let stored_audience = text(it.next())?;
    if expires_at <= now {
        exec.exec(
            "DELETE FROM sessions WHERE token = ?1",
            &[SqlParam::Text(digest(access_token))],
        )?;
        return Err(IdError::Unauthorized("invalid or expired token"));
    }
    let stored = Audience::parse(&stored_audience).ok_or(IdError::Unauthorized("bad audience"))?;
    if stored != audience {
        return Err(IdError::Unauthorized("wrong audience"));
    }
    // H-34: legacy sessions without a sidecar used to skip serial/auth-level
    // checks entirely. A missing or empty sid means we cannot prove the token's
    // revocation state, so it must fail closed like any other invalid token.
    let sid = match sid {
        Some(sid) if !sid.is_empty() => sid,
        _ => return Err(IdError::Unauthorized("invalid or expired token")),
    };
    check_token_sidecar(exec, &sid, &user_id, audience)?;
    if !device_id.is_empty() {
        require_active_device_with(exec, &user_id, &device_id)?;
    }
    Ok(AuthContext {
        sid,
        user_id,
        device_id,
        audience,
    })
}

/// 令牌侧车三查：归属、序列号与认证级别。缺失一律拒绝，不能再走
/// "平台历史数据没有额外约束"的 fail-open 兼容路径（H-34）。
fn check_token_sidecar<E: SqlExec + ?Sized>(
    exec: &E,
    sid: &str,
    user_id: &str,
    audience: Audience,
) -> Result<()> {
    let Some(record) = token_record_with(exec, sid)? else {
        return Err(IdError::Unauthorized("invalid or expired token"));
    };
    if record.user_id != user_id {
        return Err(IdError::Unauthorized("invalid or expired token"));
    }
    if record.serial != current_serial_with(exec)? {
        return Err(IdError::Unauthorized("invalid or expired token"));
    }
    if record.auth_level < AuthLevel::required_for(audience) {
        return Err(IdError::Unauthorized("wrong audience"));
    }
    Ok(())
}

/// 端口版设备闸门：设备行不存在是 NotFound，存在但已撤销/不属于该用户是
/// Forbidden——三种结果与 `device::get` + `is_active` 的旧判定逐条对应。
fn require_active_device_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    device_id: &str,
) -> Result<()> {
    use crate::sqlport::{ColKind, SqlParam};
    let Some(row) = exec.query(
        "SELECT user_id, revoked_at FROM identity_device WHERE device_id = ?1",
        &[SqlParam::Text(device_id.to_string())],
        &[ColKind::Text, ColKind::OptInt],
    )?
    else {
        return Err(IdError::NotFound("device"));
    };
    let mut it = row.into_iter();
    let stored_user = text(it.next())?;
    let revoked = match it.next() {
        Some(crate::sqlport::SqlValue::Int(v)) => Some(v),
        Some(crate::sqlport::SqlValue::Null) => None,
        _ => return Err(IdError::Corrupt("device revoked_at column")),
    };
    if stored_user != user_id || revoked.is_some() {
        return Err(IdError::Forbidden("device revoked"));
    }
    Ok(())
}

mod lifecycle;

/// 会话生命周期（查询 / 登出 / 过期清扫）的端口实现；公开路径经 `pub use`
/// 汇总，`wxlike_identity::session::logout_with` 等路径逐字不变。
pub use lifecycle::{list_with, logout_all_with, logout_with, purge_expired_with, touch_with};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;
    use rusqlite::params;

    fn device(conn: &Connection, user: &str, id: &str, now: i64) {
        let reg = crate::device::Registration {
            platform: "android".into(),
            ..Default::default()
        };
        crate::device::register_with(&crate::sqlport::SqliteExec(conn), user, id, &reg, now)
            .unwrap();
    }

    #[test]
    fn open_authenticate_logout_roundtrip() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let grant = open_default(
            &conn,
            "u1",
            "dev-aaaa1111",
            Audience::User,
            "1.2.3.4",
            1_000,
        )
        .expect("grant");
        assert_eq!(grant.audience, Audience::User);
        assert!(!grant.audit_label().contains(&grant.access_token));

        let ctx = authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            1_100,
        )
        .unwrap();
        assert_eq!(ctx.user_id, "u1");
        assert_eq!(ctx.sid, grant.sid);
        assert_eq!(ctx.device_id, "dev-aaaa1111");

        let out = logout_with(&crate::sqlport::SqliteExec(&conn), "u1", &grant.sid, 1_200).unwrap();
        assert_eq!(out.refresh_revoked, 1);
        assert!(out.cache_events.iter().any(|e| e.scope == "session"));
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &grant.access_token,
                Audience::User,
                1_300
            ),
            Err(IdError::Unauthorized(_))
        ));
    }

    #[test]
    fn audience_is_not_interchangeable() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let user_grant =
            open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &user_grant.access_token,
                Audience::Admin,
                1_100
            ),
            Err(IdError::Unauthorized("wrong audience"))
        ));
        let admin_grant =
            open_default(&conn, "u1", "dev-aaaa1111", Audience::Admin, "", 1_000).unwrap();
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &admin_grant.access_token,
                Audience::User,
                1_100
            ),
            Err(IdError::Unauthorized("wrong audience"))
        ));
    }

    #[test]
    fn expired_token_is_rejected_and_purged() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let grant = open(&conn, "u1", "dev-aaaa1111", Audience::User, 10, "", 1_000).unwrap();
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &grant.access_token,
                Audience::User,
                2_000
            ),
            Err(IdError::Unauthorized(_))
        ));
        assert!(list_with(&crate::sqlport::SqliteExec(&conn), "u1", 2_000)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn revoked_device_loses_api_access() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let grant = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
        let out = crate::device::revoke(&conn, "u1", "dev-aaaa1111", 1_100).unwrap();
        assert_eq!(out.sessions, 1);
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &grant.access_token,
                Audience::User,
                1_200
            ),
            Err(IdError::Unauthorized(_))
        ));
    }

    #[test]
    fn unknown_device_cannot_open() {
        let conn = db();
        assert!(matches!(
            open_default(&conn, "u1", "dev-missing0", Audience::User, "", 1_000),
            Err(IdError::NotFound(_))
        ));
    }

    #[test]
    fn serial_rotation_invalidates_every_issued_token() {
        // 上游 `serial_num`：换一次序列号 = 作废之前签发的**全部**令牌。
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let a = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
        let b = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_001).unwrap();
        assert_eq!(
            current_serial_with(&crate::sqlport::SqliteExec(&conn)).unwrap(),
            0
        );
        assert_eq!(
            rotate_serial_with(&crate::sqlport::SqliteExec(&conn), 1_002).unwrap(),
            1
        );
        for grant in [a, b] {
            assert!(matches!(
                authenticate_with(
                    &crate::sqlport::SqliteExec(&conn),
                    &grant.access_token,
                    Audience::User,
                    1_100
                ),
                // 与"令牌不存在"完全同形：轮转状态不可被探测。
                Err(IdError::Unauthorized("invalid or expired token"))
            ));
        }
        let fresh = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_100).unwrap();
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &fresh.access_token,
            Audience::User,
            1_101,
        )
        .unwrap();
        let _ = logout_with(&crate::sqlport::SqliteExec(&conn), "u1", &fresh.sid, 1_102);
    }

    #[test]
    fn concurrent_serial_rotations_return_each_distinct_serial() {
        // M-48：文件库 + 两个真实连接，让 SQLite 写锁真正裁决顺序；
        // 旧实现会在 read-modify-write 窗口里返回重复 serial。
        let file = wxlike_core::test_support::FileDb::new("identity-serial-race");
        {
            let conn = file.connect().unwrap();
            crate::migrate(&conn).unwrap();
        }

        let mut values = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..2 {
                handles.push(scope.spawn(|| {
                    let conn = file.connect().unwrap();
                    let mut out = Vec::new();
                    for i in 0..10 {
                        out.push(
                            rotate_serial_with(&crate::sqlport::SqliteExec(&conn), 1_000 + i)
                                .unwrap(),
                        );
                    }
                    out
                }));
            }
            for handle in handles {
                values.extend(handle.join().unwrap());
            }
        });

        values.sort_unstable();
        assert_eq!(
            values,
            (1..=20).collect::<Vec<_>>(),
            "20 次并发轮转必须拿到 1..=20，不允许重复/丢号"
        );
        let conn = file.connect().unwrap();
        assert_eq!(
            current_serial_with(&crate::sqlport::SqliteExec(&conn)).unwrap(),
            20
        );
    }

    #[test]
    fn admin_audience_needs_root_level_and_is_not_reachable_with_user_token() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let user = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
        let rec = token_record_with(&crate::sqlport::SqliteExec(&conn), &user.sid)
            .unwrap()
            .expect("sidecar row");
        assert_eq!(rec.auth_level, AuthLevel::Auth);
        // 手工把级别降到 anon（模拟一行被写坏/被降级签发的会话）。
        conn.execute(
            "UPDATE identity_session_meta SET auth_level = 'anon' WHERE sid = ?1",
            params![user.sid],
        )
        .unwrap();
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &user.access_token,
                Audience::Admin,
                1_100
            ),
            Err(IdError::Unauthorized("wrong audience"))
        ));
        // 用户面同样要求 Auth：anon 侧车一律挡在门外。
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &user.access_token,
                Audience::User,
                1_100
            ),
            Err(IdError::Unauthorized(_))
        ));
        let admin = open_default(&conn, "u1", "dev-aaaa1111", Audience::Admin, "", 1_100).unwrap();
        let rec = token_record_with(&crate::sqlport::SqliteExec(&conn), &admin.sid)
            .unwrap()
            .expect("sidecar row");
        assert_eq!(rec.auth_level, AuthLevel::Root);
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &admin.access_token,
            Audience::Admin,
            1_101,
        )
        .unwrap();
    }

    #[test]
    fn lifetime_zero_falls_back_and_negative_is_refused() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        // 0 = 没表态 → 用 ACCESS_TTL_MS（上游 GenSecret 的同一条）。
        let dflt = open(&conn, "u1", "dev-aaaa1111", Audience::User, 0, "", 1_000).unwrap();
        assert_eq!(dflt.expires_at, 1_000 + ACCESS_TTL_MS);
        // 负数 = 签一枚已经死的令牌 → 直接拒。
        assert!(matches!(
            open(&conn, "u1", "dev-aaaa1111", Audience::User, -1, "", 1_000),
            Err(IdError::Expired)
        ));
    }

    #[test]
    fn temp_session_carries_no_login_flag_and_cannot_rotate() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let temp = open_temp(
            &conn,
            "u1",
            "dev-aaaa1111",
            Audience::User,
            60_000,
            "",
            1_000,
        )
        .unwrap();
        let rec = token_record_with(&crate::sqlport::SqliteExec(&conn), &temp.sid)
            .unwrap()
            .expect("sidecar row");
        assert!(rec.features.contains(Features::NO_LOGIN));
        assert_eq!(rec.features.to_flags(), "L");
        // 临时认证能过鉴权（它得撑住确认页），但换不出新会话。
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &temp.access_token,
            Audience::User,
            1_100,
        )
        .unwrap();
        let rotate_outcome = crate::refresh::rotate_outcome_with(
            &crate::sqlport::SqliteExec(&conn),
            &temp.refresh_token,
            1_100,
        )
        .unwrap();
        assert!(matches!(
            rotate_outcome.into_result(),
            Err(IdError::Unauthorized(_))
        ));
    }

    #[test]
    fn corrupt_sidecar_fields_fail_closed() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let grant = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
        conn.execute(
            "UPDATE identity_session_meta SET auth_level = 'roo' WHERE sid = ?1",
            params![grant.sid],
        )
        .unwrap();
        assert!(matches!(
            token_record_with(&crate::sqlport::SqliteExec(&conn), &grant.sid),
            Err(IdError::Corrupt("auth_level"))
        ));
        conn.execute(
            "UPDATE identity_session_meta SET auth_level = 'auth', features = 'VLX' WHERE sid = ?1",
            params![grant.sid],
        )
        .unwrap();
        assert!(matches!(
            token_record_with(&crate::sqlport::SqliteExec(&conn), &grant.sid),
            Err(IdError::Corrupt("features"))
        ));
    }

    #[test]
    fn missing_token_sidecar_fails_closed() {
        // H-34: an access token whose sidecar row disappeared must not
        // authenticate just because the legacy table has no extra constraint.
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        let grant = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
        conn.execute(
            "DELETE FROM identity_session_meta WHERE sid = ?1",
            params![grant.sid],
        )
        .unwrap();
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &grant.access_token,
                Audience::User,
                1_100
            ),
            Err(IdError::Unauthorized("invalid or expired token"))
        ));
    }

    #[test]
    fn token_sidecar_must_belong_to_the_same_user() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        device(&conn, "u2", "dev-bbbb2222", 1_000);
        let grant = open_default(&conn, "u2", "dev-bbbb2222", Audience::User, "", 1_000).unwrap();
        conn.execute(
            "UPDATE identity_session_meta SET user_id = 'u1' WHERE sid = ?1",
            params![grant.sid],
        )
        .unwrap();
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &grant.access_token,
                Audience::User,
                1_100
            ),
            Err(IdError::Unauthorized("invalid or expired token"))
        ));
    }

    #[test]
    fn feature_flags_round_trip_and_reject_unknown_letters() {
        assert_eq!(Features::empty().to_flags(), "");
        assert_eq!(Features::parse("").unwrap(), Features::empty());
        let both = Features::empty()
            .with(Features::VALIDATED)
            .with(Features::NO_LOGIN);
        assert_eq!(both.to_flags(), "VL");
        assert_eq!(Features::parse("LV").unwrap(), both, "字母顺序不表示优先级");
        assert!(matches!(
            Features::parse("V?"),
            Err(IdError::Corrupt("features"))
        ));
        assert!(!Features::empty().contains(Features::NO_LOGIN));
    }

    #[test]
    fn debug_output_redacts_tokens() {
        let grant = SessionGrant {
            sid: "s-1".into(),
            access_token: "access-secret-value".into(),
            refresh_token: "refresh-secret-value".into(),
            expires_at: 42,
            audience: Audience::User,
        };
        let shown = format!("{grant:?}");
        assert!(shown.contains("s-1"));
        assert!(!shown.contains("access-secret-value"), "{shown}");
        assert!(!shown.contains("refresh-secret-value"), "{shown}");
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn logout_all_revokes_every_session() {
        let conn = db();
        device(&conn, "u1", "dev-aaaa1111", 1_000);
        device(&conn, "u1", "dev-bbbb2222", 1_000);
        let a = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
        let b = open_default(&conn, "u1", "dev-bbbb2222", Audience::User, "", 1_000).unwrap();
        assert_eq!(
            logout_all_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_100).unwrap(),
            2
        );
        assert!(authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &a.access_token,
            Audience::User,
            1_200
        )
        .is_err());
        assert!(authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &b.access_token,
            Audience::User,
            1_200
        )
        .is_err());
    }
}
