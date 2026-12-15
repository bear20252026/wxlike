//! G02-06 手机号验证码挑战。
//!
//! 设计要点（每条都对应一条验收）：
//!
//! * **E.164 规范化**：`+` 号、`00` 前缀、分隔符、国家码统一，库里只存规范形式；
//! * **哈希存储**：验证码用 HMAC-SHA256(服务端 pepper) 存，库被拖走也不能
//!   直接读出验证码；明文只在交给短信网关的那一瞬间存在；
//! * **绑定**：摘要里带上 `phone + purpose + device_id`，换个用途/设备对不上；
//! * **限速**：每号 + 每 IP 各一桶；重发有真实倒计时，重发后旧码立刻失效；
//! * **并发**：消费用条件 UPDATE，只有一个请求能把 `consumed_at` 从 NULL 改掉；
//! * **枚举防护**：验证失败一律同一个错误，不区分"号码没注册"与"码错了"。

use std::fmt;

use hmac::Mac as _;
use rusqlite::Connection;

use crate::sqlport::{ColKind, SqlExec, SqlParam, SqliteExec};
use crate::{random_hex, IdError, Result};

/// 挑战 id 的随机字节数。
pub const CHALLENGE_ID_BYTES: usize = 16;
/// 验证码位数。
pub const CODE_DIGITS: u32 = 6;
/// 验证码取值空间（10^6）。
pub const CODE_SPACE: u32 = 1_000_000;
/// 挑战默认有效期：5 分钟。
pub const DEFAULT_TTL_MS: i64 = 5 * 60 * 1000;
/// 默认最大尝试次数。
pub const DEFAULT_MAX_ATTEMPTS: i64 = 5;
/// 默认重发间隔：60 秒。
pub const DEFAULT_RESEND_MS: i64 = 60 * 1000;
/// E.164 数字位数范围（不含 `+`）。
pub const E164_MIN_DIGITS: usize = 8;
pub const E164_MAX_DIGITS: usize = 15;
/// 允许的用途。
pub const PURPOSES: [&str; 3] = ["login", "bind_phone", "reset"];

/// 挑战参数（可在配置里按端调整）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub ttl_ms: i64,
    pub max_attempts: i64,
    pub resend_ms: i64,
}

pub const DEFAULT_LIMITS: Limits = Limits {
    ttl_ms: DEFAULT_TTL_MS,
    max_attempts: DEFAULT_MAX_ATTEMPTS,
    resend_ms: DEFAULT_RESEND_MS,
};

/// 下发结果。`code` 是**交给短信网关的明文**，`Debug` 里永远打码。
#[derive(Clone, PartialEq, Eq)]
pub struct ChallengeIssued {
    pub id: String,
    pub code: String,
    pub expires_at: i64,
    pub resend_after: i64,
}

impl fmt::Debug for ChallengeIssued {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChallengeIssued")
            .field("id", &self.id)
            .field("code", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("resend_after", &self.resend_after)
            .finish()
    }
}

/// 验证通过后的最小信息（不含验证码、不含完整号码）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub challenge_id: String,
    pub phone_e164: String,
}

/// E.164 规范化。`default_cc` 形如 `+86`，仅在输入没带国家码时使用。
pub fn normalize_phone(raw: &str, default_cc: &str) -> Result<String> {
    let mut digits = String::new();
    let mut explicit_plus = false;
    for (i, ch) in raw.chars().enumerate() {
        match ch {
            '+' if i == 0 => explicit_plus = true,
            '+' => return Err(IdError::BadInput("phone")),
            '0'..='9' => digits.push(ch),
            ' ' | '-' | '(' | ')' | '.' => {}
            _ => return Err(IdError::BadInput("phone")),
        }
    }
    let digits = if explicit_plus {
        digits
    } else if let Some(rest) = digits.strip_prefix("00") {
        rest.to_string()
    } else {
        let cc = check_cc(default_cc)?;
        format!("{}{digits}", &cc[1..])
    };
    let n = digits.len();
    if !(E164_MIN_DIGITS..=E164_MAX_DIGITS).contains(&n) {
        return Err(IdError::BadInput("phone"));
    }
    if digits.starts_with('0') {
        return Err(IdError::BadInput("phone"));
    }
    Ok(format!("+{digits}"))
}

fn check_cc(default_cc: &str) -> Result<&str> {
    let ok = default_cc.starts_with('+')
        && default_cc.len() > 1
        && default_cc[1..].bytes().all(|b| b.is_ascii_digit());
    if ok {
        Ok(default_cc)
    } else {
        Err(IdError::BadInput("default country code"))
    }
}

fn code_hash(
    pepper: &[u8],
    id: &str,
    phone: &str,
    purpose: &str,
    device_id: &str,
    code: &str,
) -> Result<String> {
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(pepper)
        .map_err(|_| IdError::BadInput("pepper"))?;
    for field in [id, phone, purpose, device_id, code] {
        mac.update(&(field.len() as u64).to_be_bytes());
        mac.update(field.as_bytes());
    }
    Ok(hex::encode(mac.finalize().into_bytes()))
}

fn random_code() -> String {
    use rand::Rng as _;
    let n: u32 = rand::thread_rng().gen_range(0..CODE_SPACE);
    format!("{n:0width$}", width = CODE_DIGITS as usize)
}

/// 清掉库里已经过期或已消费太久的挑战行（`sweep` 的挑战表版本）。
///
/// 只做"过期且没被消费"这一类：`consumed_at` 有值的行**留着**，
/// 它是重放检测的证据（`verify` 靠它把"用过的码再用一次"判成失败）。
fn purge_expired_rows_with<E: SqlExec + ?Sized>(exec: &E, now: i64) -> Result<usize> {
    exec.exec(
        "DELETE FROM identity_challenge WHERE expires_at <= ?1 AND consumed_at IS NULL",
        &[SqlParam::Int(now)],
    )
}

/// 生成好的挑战材料（id/code/摘要/两个时间点）。
struct Prepared {
    id: String,
    code: String,
    hash: String,
    expires_at: i64,
    resend_after: i64,
}

fn prepare(
    phone: &str,
    purpose: &str,
    device_id: &str,
    pepper: &[u8],
    limits: Limits,
    now: i64,
) -> Result<Prepared> {
    let id = random_hex(CHALLENGE_ID_BYTES);
    let code = random_code();
    Ok(Prepared {
        hash: code_hash(pepper, &id, phone, purpose, device_id, &code)?,
        id,
        code,
        expires_at: now.saturating_add(limits.ttl_ms),
        resend_after: now.saturating_add(limits.resend_ms),
    })
}

fn insert_row_with<E: SqlExec + ?Sized>(
    exec: &E,
    prepared: &Prepared,
    phone: &str,
    purpose: &str,
    device_id: &str,
    max_attempts: i64,
    now: i64,
) -> Result<()> {
    exec.exec(
        "INSERT INTO identity_challenge(id, phone_e164, phone_hash, purpose, device_id,          code_hash, created_at, expires_at, resend_after, attempts, max_attempts, consumed_at)          VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10, NULL)",
        &[
            SqlParam::Text(prepared.id.clone()),
            SqlParam::Text(phone.to_string()),
            SqlParam::Text(crate::digest(phone)),
            SqlParam::Text(purpose.to_string()),
            SqlParam::Text(device_id.to_string()),
            SqlParam::Text(prepared.hash.clone()),
            SqlParam::Int(now),
            SqlParam::Int(prepared.expires_at),
            SqlParam::Int(prepared.resend_after),
            SqlParam::Int(max_attempts),
        ],
    )?;
    Ok(())
}

fn issued(prepared: Prepared) -> ChallengeIssued {
    ChallengeIssued {
        id: prepared.id,
        code: prepared.code,
        expires_at: prepared.expires_at,
        resend_after: prepared.resend_after,
    }
}

/// 签发登录挑战所需的全部字段。
pub struct IssueChallengeInput<'a> {
    pub phone_raw: &'a str,
    pub default_cc: &'a str,
    pub purpose: &'a str,
    pub device_id: &'a str,
    pub ip: &'a str,
    pub pepper: &'a [u8],
    pub limits: Limits,
    pub now: i64,
}

/// 端口版 `issue`。限速桶、过期清扫与挑战行写入都走同一个 `SqlExec`；
/// 调用方负责把 `issue_with` 放进事务（需要和发短信的副作用一起回滚时）。
pub fn issue_with<E: SqlExec + ?Sized>(
    exec: &E,
    input: &IssueChallengeInput<'_>,
) -> Result<ChallengeIssued> {
    let IssueChallengeInput {
        phone_raw,
        default_cc,
        purpose,
        device_id,
        ip,
        pepper,
        limits,
        now,
    } = *input;
    if !PURPOSES.contains(&purpose) {
        return Err(IdError::BadInput("purpose"));
    }
    let phone = normalize_phone(phone_raw, default_cc)?;
    let phone_bucket = crate::throttle::key_phone(&phone);
    crate::throttle::check_with(exec, &phone_bucket, crate::throttle::SMS_PHONE, now)?;
    let ip_bucket = crate::throttle::key_ip(ip);
    crate::throttle::check_with(exec, &ip_bucket, crate::throttle::SMS_IP, now)?;

    // 上游 `GenSecret` 第一件事就是 `PCache.Expire(prefix, now - lifetime)`：
    // **在发新码的时候顺手扫垃圾**，不另起定时任务。本平台照抄这个位置——
    // 过期挑战行与过期预算行如果只能靠后台任务清，测试环境与新部署的库里
    // 就会一直留着早该失效的凭据。
    crate::throttle::sweep_with(exec, now, crate::throttle::SWEEP_LIMIT)?;
    purge_expired_rows_with(exec, now)?;
    let prepared = prepare(&phone, purpose, device_id, pepper, limits, now)?;
    insert_row_with(
        exec,
        &prepared,
        &phone,
        purpose,
        device_id,
        limits.max_attempts,
        now,
    )?;
    // 预算上弦：有行只续期不清零（与上游的 `":0:"` 是不同的，理由见 arm_budget）。
    crate::throttle::arm_budget_with(
        exec,
        &crate::throttle::key_credential("phone", &phone),
        crate::throttle::CODE_BUDGET,
        now,
    )?;
    crate::throttle::record_failure_with(exec, &phone_bucket, crate::throttle::SMS_PHONE, now)?;
    crate::throttle::record_failure_with(exec, &ip_bucket, crate::throttle::SMS_IP, now)?;
    Ok(issued(prepared))
}

/// 校验时读出的一行（具名字段，避免 9 元组）。
struct ChallengeRow {
    phone: String,
    purpose: String,
    device_id: String,
    code_hash: String,
    id: String,
    expires_at: i64,
    attempts: i64,
    max_attempts: i64,
    consumed_at: Option<i64>,
}

const CH_T: ColKind = ColKind::Text;
const CH_I: ColKind = ColKind::Int;
const CH_O: ColKind = ColKind::OptInt;

const CHALLENGE_KINDS: [ColKind; 9] = [CH_T, CH_T, CH_T, CH_T, CH_T, CH_I, CH_I, CH_I, CH_O];

fn challenge_from_values(row: Vec<crate::sqlport::SqlValue>) -> Result<ChallengeRow> {
    let mut it = row.into_iter();
    let phone = challenge_text(it.next())?;
    let purpose = challenge_text(it.next())?;
    let device_id = challenge_text(it.next())?;
    let code_hash = challenge_text(it.next())?;
    let id = challenge_text(it.next())?;
    let expires_at = challenge_int(it.next())?;
    let attempts = challenge_int(it.next())?;
    let max_attempts = challenge_int(it.next())?;
    let consumed_at = match it.next() {
        Some(crate::sqlport::SqlValue::Int(v)) => Some(v),
        Some(crate::sqlport::SqlValue::Null) => None,
        _ => return Err(IdError::Corrupt("challenge consumed_at column")),
    };
    Ok(ChallengeRow {
        phone,
        purpose,
        device_id,
        code_hash,
        id,
        expires_at,
        attempts,
        max_attempts,
        consumed_at,
    })
}

fn challenge_text(value: Option<crate::sqlport::SqlValue>) -> Result<String> {
    match value {
        Some(crate::sqlport::SqlValue::Text(v)) => Ok(v),
        _ => Err(IdError::Corrupt("challenge row column")),
    }
}

fn challenge_int(value: Option<crate::sqlport::SqlValue>) -> Result<i64> {
    match value {
        Some(crate::sqlport::SqlValue::Int(v)) => Ok(v),
        _ => Err(IdError::Corrupt("challenge row column")),
    }
}

/// 端口版 `verify`。调用方可以把它包进事务；不包时消费仍是条件 UPDATE，
/// 并发验证只有一个请求能把 `consumed_at` 从 NULL 改掉。
pub fn verify_with<E: SqlExec + ?Sized>(
    exec: &E,
    challenge_id: &str,
    code: &str,
    pepper: &[u8],
    now: i64,
) -> Result<Verified> {
    let Some(row) = fetch_challenge_with(exec, challenge_id)? else {
        return Err(IdError::Unauthorized("invalid or expired code"));
    };
    let ChallengeRow {
        phone,
        purpose,
        device_id,
        code_hash: stored_hash,
        id,
        expires_at,
        attempts,
        max_attempts,
        consumed_at: consumed,
    } = row;
    check_open(consumed, expires_at, attempts, max_attempts, now)?;

    // 第二层：跨重发累计的预算桶（见 `throttle::CODE_BUDGET`）。同样在比对之前判。
    let budget_bucket = crate::throttle::key_credential("phone", &phone);
    crate::throttle::check_budget_with(exec, &budget_bucket, crate::throttle::CODE_BUDGET, now)?;
    let candidate = code_hash(pepper, &id, &phone, &purpose, &device_id, code)?;
    if !crate::ct_eq(candidate.as_bytes(), stored_hash.as_bytes()) {
        // 只有**失败**才计数（上游 `parts[0] != code` 才 `count+1`）。
        // 原实现是"进来先 bump 再比对"，差别不只在美观：一次正确验证也会
        // 白白吃掉一格配额，用户输对了却被告知"尝试次数超限"。
        bump_attempts_with(exec, &id)?;
        crate::throttle::spend_failure_with(
            exec,
            &budget_bucket,
            crate::throttle::CODE_BUDGET,
            now,
        )?;
        return Err(IdError::Unauthorized("invalid or expired code"));
    }
    if !consume_challenge_with(exec, &id, now)? {
        // 并发验证：另一个请求已经把这枚码用掉了。
        return Err(IdError::Unauthorized("invalid or expired code"));
    }
    // 上游一个凭据只有一个键（`code_<method>:<value>`），验证成功即 `Delete`。
    // 本平台把同一手机号+用途下**其它仍在有效期内的挑战一并作废**：
    // 否则"下发 20 枚、猜中任意一枚"就成了免费的多次尝试，
    // 而 `identity_retry` 的预算也拦不住这种横向铺开。
    retire_siblings_with(exec, &phone, &purpose, &id, now)?;
    crate::throttle::clear_budget_with(exec, &budget_bucket)?;
    crate::throttle::reset_with(exec, &crate::throttle::key_phone(&phone))?;
    Ok(Verified {
        challenge_id: id,
        phone_e164: phone,
    })
}

fn fetch_challenge_with<E: SqlExec + ?Sized>(
    exec: &E,
    challenge_id: &str,
) -> Result<Option<ChallengeRow>> {
    let Some(row) = exec.query(
        "SELECT phone_e164, purpose, device_id, code_hash, id, expires_at, attempts,              max_attempts, consumed_at FROM identity_challenge WHERE id = ?1",
        &[SqlParam::Text(challenge_id.to_string())],
        &CHALLENGE_KINDS,
    )? else {
        return Ok(None);
    };
    challenge_from_values(row).map(Some)
}

/// 三态闸门：已消费 / 已过期 / 尝试次数到顶。顺序照抄上游 `auth_code.Authenticate`：
/// `count >= maxRetries → ErrFailed`，连比对都不做。反过来（先比对再判上限）会让
/// "已锁"与"码错"的耗时不同，计时差异就此变成一根探针：能测出这枚挑战是不是已经锁死了。
fn check_open(
    consumed: Option<i64>,
    expires_at: i64,
    attempts: i64,
    max_attempts: i64,
    now: i64,
) -> Result<()> {
    if consumed.is_some() {
        return Err(IdError::Unauthorized("invalid or expired code"));
    }
    if expires_at <= now {
        return Err(IdError::Expired);
    }
    if attempts >= max_attempts {
        return Err(IdError::Unauthorized("too many attempts"));
    }
    Ok(())
}

/// 标记消费；返回 false 表示已被并发请求抢先消费。
fn consume_challenge_with<E: SqlExec + ?Sized>(exec: &E, id: &str, now: i64) -> Result<bool> {
    let n = exec.exec(
        "UPDATE identity_challenge SET consumed_at = ?2 WHERE id = ?1 AND consumed_at IS NULL",
        &[SqlParam::Text(id.to_string()), SqlParam::Int(now)],
    )?;
    Ok(n == 1)
}

/// 作废一枚**尚未投递成功**的挑战（短信供应商发送失败时调用）。
///
/// 与验证成功走的 `consume_challenge_with` 是同一条条件 UPDATE：把
/// `consumed_at` 置上，使"已生成但没真正发到用户手机"的验证码无法再被校验。
/// 幂等：挑战不存在、已消费或已过期都不报错（作废是 best-effort，真正的
/// 投递错误由调用方原样上抛，不能被作废失败掩盖）。
pub fn burn_with<E: SqlExec + ?Sized>(exec: &E, challenge_id: &str, now: i64) -> Result<()> {
    let _ = consume_challenge_with(exec, challenge_id, now)?;
    Ok(())
}

/// 作废同一 `phone + purpose` 下除 `keep` 以外的所有未消费挑战。
fn retire_siblings_with<E: SqlExec + ?Sized>(
    exec: &E,
    phone: &str,
    purpose: &str,
    keep: &str,
    now: i64,
) -> Result<()> {
    exec.exec(
        "UPDATE identity_challenge SET consumed_at = ?3 WHERE phone_e164 = ?1 AND purpose = ?2 AND id <> ?4 AND consumed_at IS NULL",
        &[
            SqlParam::Text(phone.to_string()),
            SqlParam::Text(purpose.to_string()),
            SqlParam::Int(now),
            SqlParam::Text(keep.to_string()),
        ],
    )?;
    Ok(())
}

fn bump_attempts_with<E: SqlExec + ?Sized>(exec: &E, id: &str) -> Result<()> {
    exec.exec(
        "UPDATE identity_challenge SET attempts = attempts + 1 WHERE id = ?1",
        &[SqlParam::Text(id.to_string())],
    )?;
    Ok(())
}

struct ResendTarget {
    phone: String,
    purpose: String,
    device_id: String,
    resend_after: i64,
    consumed: Option<i64>,
}

fn resend_target_with<E: SqlExec + ?Sized>(
    exec: &E,
    challenge_id: &str,
) -> Result<Option<ResendTarget>> {
    let Some(row) = exec.query(
        "SELECT phone_e164, purpose, device_id, resend_after, consumed_at FROM identity_challenge WHERE id = ?1",
        &[SqlParam::Text(challenge_id.to_string())],
        &[
            ColKind::Text,
            ColKind::Text,
            ColKind::Text,
            ColKind::Int,
            ColKind::OptInt,
        ],
    )?
    else {
        return Ok(None);
    };
    let mut it = row.into_iter();
    let phone = challenge_text(it.next())?;
    let purpose = challenge_text(it.next())?;
    let device_id = challenge_text(it.next())?;
    let resend_after = challenge_int(it.next())?;
    let consumed = match it.next() {
        Some(crate::sqlport::SqlValue::Int(v)) => Some(v),
        Some(crate::sqlport::SqlValue::Null) => None,
        _ => return Err(IdError::Corrupt("challenge consumed_at column")),
    };
    Ok(Some(ResendTarget {
        phone,
        purpose,
        device_id,
        resend_after,
        consumed,
    }))
}

/// 重发：旧码立即作废，新码绑定同一手机号/用途/设备。
/// **SQLite 事务适配层（非端口双入口）。** 本函数直接接收 `&Connection`，在内部
/// 开启事务、调用端口核心 `resend_with`（旧码作废 + 新码插入同事务）后提交；
/// 多语句与提交回滚边界在本层，属于 SQLite 装配适配，不是可替换存储的端口面。
/// 端口核心（`SqlExec`/内存实现可注入，事务由调用方持有）是 `resend_with`；
/// 跨存储或生产装配应走 `resend_with`，本函数仅在 SQLite 适配处调用。
pub fn resend(
    conn: &Connection,
    challenge_id: &str,
    pepper: &[u8],
    limits: Limits,
    now: i64,
) -> Result<ChallengeIssued> {
    let tx = conn.unchecked_transaction()?;
    let issued = resend_with(&SqliteExec(&tx), challenge_id, pepper, limits, now)?;
    tx.commit()?;
    Ok(issued)
}

/// 端口版 `resend`：调用方负责事务（旧码作废 + 新码插入必须一起成功）。
pub fn resend_with<E: SqlExec + ?Sized>(
    exec: &E,
    challenge_id: &str,
    pepper: &[u8],
    limits: Limits,
    now: i64,
) -> Result<ChallengeIssued> {
    let Some(row) = resend_target_with(exec, challenge_id)? else {
        return Err(IdError::NotFound("challenge"));
    };
    let ResendTarget {
        phone,
        purpose,
        device_id,
        resend_after,
        consumed,
    } = row;
    if consumed.is_some() {
        return Err(IdError::Unauthorized("challenge already used"));
    }
    if now < resend_after {
        return Err(IdError::RateLimited {
            retry_after_ms: resend_after - now,
        });
    }
    let prepared = prepare(&phone, &purpose, &device_id, pepper, limits, now)?;
    // 重发**不重置**重试预算：重置就等于"再换一枚码又能从头试"。
    crate::throttle::arm_budget_with(
        exec,
        &crate::throttle::key_credential("phone", &phone),
        crate::throttle::CODE_BUDGET,
        now,
    )?;
    exec.exec(
        "UPDATE identity_challenge SET consumed_at = ?2 WHERE id = ?1",
        &[SqlParam::Text(challenge_id.to_string()), SqlParam::Int(now)],
    )?;
    insert_row_with(
        exec,
        &prepared,
        &phone,
        &purpose,
        &device_id,
        limits.max_attempts,
        now,
    )?;
    Ok(issued(prepared))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;
    use rusqlite::params;

    const PEPPER: &[u8] = b"test-pepper-not-in-repo";

    fn issue_one(conn: &Connection, now: i64) -> ChallengeIssued {
        issue_with(
            &crate::sqlport::SqliteExec(conn),
            &IssueChallengeInput {
                phone_raw: "138 0000 0000",
                default_cc: "+86",
                purpose: "login",
                device_id: "dev-aaaa1111",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now,
            },
        )
        .unwrap()
    }

    #[test]
    fn normalizes_e164() {
        assert_eq!(
            normalize_phone("13800000000", "+86").unwrap(),
            "+8613800000000"
        );
        assert_eq!(
            normalize_phone("+86 138-0000-0000", "+1").unwrap(),
            "+8613800000000"
        );
        assert_eq!(
            normalize_phone("008613800000000", "+1").unwrap(),
            "+8613800000000"
        );
        assert_eq!(
            normalize_phone("(415) 555-0100", "+1").unwrap(),
            "+14155550100"
        );
        assert!(matches!(
            normalize_phone("12345", "+86"),
            Err(IdError::BadInput(_))
        ));
        assert!(matches!(
            normalize_phone("+86abc", "+86"),
            Err(IdError::BadInput(_))
        ));
        assert!(matches!(
            normalize_phone("13800000000", "86"),
            Err(IdError::BadInput(_))
        ));
    }

    #[test]
    fn happy_path_consumes_once() {
        let conn = db();
        let c = issue_one(&conn, 1_000);
        assert!(!format!("{c:?}").contains(&c.code), "Debug 不得打印验证码");
        let v = verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &c.id,
            &c.code,
            PEPPER,
            1_100,
        )
        .unwrap();
        assert_eq!(v.phone_e164, "+8613800000000");
        assert!(
            matches!(
                verify_with(
                    &crate::sqlport::SqliteExec(&conn),
                    &c.id,
                    &c.code,
                    PEPPER,
                    1_200
                ),
                Err(IdError::Unauthorized(_))
            ),
            "重放必须失败"
        );
    }

    #[test]
    fn wrong_code_expiry_and_attempt_cap() {
        let conn = db();
        let c = issue_one(&conn, 1_000);
        assert!(matches!(
            verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &c.id,
                "000000",
                PEPPER,
                1_100
            ),
            Err(IdError::Unauthorized(_))
        ));
        // 用另一枚挑战测过期，避免被尝试次数影响。
        let stale = issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "+14155550100",
                default_cc: "+1",
                purpose: "login",
                device_id: "dev-aaaa1111",
                ip: "10.0.0.2",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 2_000,
            },
        )
        .unwrap();
        assert!(matches!(
            verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &stale.id,
                &stale.code,
                PEPPER,
                2_000 + DEFAULT_TTL_MS + 1
            ),
            Err(IdError::Expired)
        ));
        let capped = issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "+14155550101",
                default_cc: "+1",
                purpose: "login",
                device_id: "dev-aaaa1111",
                ip: "10.0.0.3",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 3_000,
            },
        )
        .unwrap();
        for _ in 0..DEFAULT_MAX_ATTEMPTS {
            let _ = verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &capped.id,
                "999999",
                PEPPER,
                3_100,
            );
        }
        assert!(matches!(
            verify_with(&crate::sqlport::SqliteExec(&conn),  &capped.id, &capped.code, PEPPER, 3_200),
            Err(IdError::Unauthorized(m)) if m.contains("too many")
        ));
    }

    #[test]
    fn attempts_are_counted_only_on_failure() {
        // 上游只在比对失配时 `count+1`。原实现是"进门先加"，输对了也扣一格。
        let conn = db();
        let c = issue_one(&conn, 1_000);
        for _ in 0..2 {
            assert!(verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &c.id,
                "000000",
                PEPPER,
                1_100
            )
            .is_err());
        }
        let attempts: i64 = conn
            .query_row(
                "SELECT attempts FROM identity_challenge WHERE id = ?1",
                params![c.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(attempts, 2, "两次错 = 2，不是 3");
        // 正确那次不该再吃掉配额（这枚码本身仍是单次可用的）。
        verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &c.id,
            &c.code,
            PEPPER,
            1_200,
        )
        .unwrap();
    }

    #[test]
    fn budget_locks_the_credential_across_codes() {
        // 单枚挑战 5 次就到顶；预算拦的是"换一枚码继续试"。
        // 3 枚 × 5 次 = 15 次正好撞到 CODE_BUDGET.max_retries（SMS 每号每小时 5 条
        // 的下发上限在 3 枚这一档还没到，测试因此不会被另一层限速提前挡下）。
        let conn = db();
        let budget = crate::throttle::key_credential("phone", "+8613800000000");
        for round in 0..3 {
            let c = issue_with(
                &crate::sqlport::SqliteExec(&conn),
                &IssueChallengeInput {
                    phone_raw: "138 0000 0000",
                    default_cc: "+86",
                    purpose: "login",
                    device_id: "dev-aaaa1111",
                    ip: "10.0.0.1",
                    pepper: PEPPER,
                    limits: DEFAULT_LIMITS,
                    now: 1_000 + round,
                },
            )
            .unwrap();
            for _ in 0..5 {
                assert!(verify_with(
                    &crate::sqlport::SqliteExec(&conn),
                    &c.id,
                    "000000",
                    PEPPER,
                    1_000 + round
                )
                .is_err());
            }
        }
        assert_eq!(
            crate::throttle::budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &budget)
                .unwrap(),
            15,
            "重发不得清零预算（与上游 :0: 的分歧点）"
        );
        let last = issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "138 0000 0000",
                default_cc: "+86",
                purpose: "login",
                device_id: "dev-aaaa1111",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 2_000,
            },
        )
        .unwrap();
        // 预算见底之后：**连码都不比**（顺序与上游一致），且正确的码也一样失败。
        assert!(matches!(
            verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &last.id,
                &last.code,
                PEPPER,
                2_001
            ),
            Err(IdError::RateLimited { .. })
        ));
    }

    #[test]
    fn success_retires_sibling_codes_of_the_same_credential() {
        let conn = db();
        let a = issue_one(&conn, 1_000);
        let b = issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "138 0000 0000",
                default_cc: "+86",
                purpose: "login",
                device_id: "dev-aaaa1111",
                ip: "10.0.0.2",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 1_001,
            },
        )
        .unwrap();
        verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &a.id,
            &a.code,
            PEPPER,
            1_100,
        )
        .unwrap();
        // 同一手机号+用途下的另一枚码即便自己没被用过，也不能再换会话。
        assert!(matches!(
            verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &b.id,
                &b.code,
                PEPPER,
                1_101
            ),
            Err(IdError::Unauthorized(_))
        ));
    }

    #[test]
    fn issuing_sweeps_expired_rows() {
        let conn = db();
        let stale = issue_one(&conn, 1_000);
        let horizon = 1_000 + DEFAULT_TTL_MS + 1;
        let before: i64 = conn
            .query_row("SELECT COUNT(*) FROM identity_challenge", [], |r| r.get(0))
            .unwrap();
        assert_eq!(before, 1);
        issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "139 0000 0001",
                default_cc: "+86",
                purpose: "login",
                device_id: "dev-bbbb2222",
                ip: "10.0.0.5",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: horizon,
            },
        )
        .unwrap();
        let left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM identity_challenge WHERE id = ?1",
                params![stale.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "过期未消费的旧挑战必须在下发时被扫掉");
    }

    #[test]
    fn code_is_bound_to_device_and_purpose() {
        let conn = db();
        let c = issue_one(&conn, 1_000);
        // 同一个码换设备：摘要输入不同，必须对不上。
        let other = issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "+8613900000000",
                default_cc: "+86",
                purpose: "reset",
                device_id: "dev-bbbb2222",
                ip: "10.0.0.9",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 1_000,
            },
        )
        .unwrap();
        assert!(verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &other.id,
            &c.code,
            PEPPER,
            1_100
        )
        .is_err());
    }

    #[test]
    fn resend_invalidates_old_code() {
        let conn = db();
        let c = issue_one(&conn, 1_000);
        assert!(matches!(
            resend(&conn, &c.id, PEPPER, DEFAULT_LIMITS, 1_100),
            Err(IdError::RateLimited { .. })
        ));
        let c2 = resend(
            &conn,
            &c.id,
            PEPPER,
            DEFAULT_LIMITS,
            1_000 + DEFAULT_RESEND_MS,
        )
        .unwrap();
        assert_ne!(c2.id, c.id);
        assert!(verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &c.id,
            &c.code,
            PEPPER,
            1_000 + DEFAULT_RESEND_MS + 1
        )
        .is_err());
        verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &c2.id,
            &c2.code,
            PEPPER,
            1_000 + DEFAULT_RESEND_MS + 2,
        )
        .unwrap();
    }

    #[test]
    fn per_phone_rate_limit_blocks_sixth_sms() {
        let conn = db();
        for i in 0..crate::throttle::SMS_PHONE.max_attempts {
            issue_one(&conn, 1_000 + i);
        }
        assert!(matches!(
            issue_with(
                &crate::sqlport::SqliteExec(&conn),
                &IssueChallengeInput {
                    phone_raw: "138 0000 0000",
                    default_cc: "+86",
                    purpose: "login",
                    device_id: "dev-aaaa1111",
                    ip: "10.0.0.1",
                    pepper: PEPPER,
                    limits: DEFAULT_LIMITS,
                    now: 2_000,
                },
            ),
            Err(IdError::RateLimited { .. })
        ));
    }

    #[test]
    fn unknown_challenge_is_generic() {
        let conn = db();
        let err = verify_with(
            &crate::sqlport::SqliteExec(&conn),
            "nope",
            "123456",
            PEPPER,
            1_000,
        )
        .unwrap_err();
        assert!(matches!(
            err,
            IdError::Unauthorized("invalid or expired code")
        ));
    }

    #[test]
    fn bad_purpose_rejected() {
        let conn = db();
        assert!(matches!(
            issue_with(
                &crate::sqlport::SqliteExec(&conn),
                &IssueChallengeInput {
                    phone_raw: "13800000000",
                    default_cc: "+86",
                    purpose: "admin_override",
                    device_id: "",
                    ip: "10.0.0.1",
                    pepper: PEPPER,
                    limits: DEFAULT_LIMITS,
                    now: 1_000,
                },
            ),
            Err(IdError::BadInput("purpose"))
        ));
    }
}
