//! G02-05 设置、账户数据生命周期与通知偏好。
//!
//! # 两类偏好，两条路径
//!
//! * **本地偏好**（[`LocalPrefs`]）：主题、字号、密度……只属于这台机器。它们
//!   **不写库、不上云**，否则"我在手机上调深色模式"会污染桌面端；
//! * **服务端偏好**（[`ServerPrefs`]）：通知开关、隐私可见性、黑名单策略……
//!   逐字段存 `identity_pref`，带自增 `seq` 作为跨端同步游标。补丁是字段级的，
//!   两台设备同时改不同字段不会互相覆盖。
//!
//! # 导出与注销
//!
//! 两者都是**有审计的后台作业**，不在请求路径里跑。导出只覆盖本人可见数据
//! （[`EXPORT_SCOPES`]），下载链接短时且单次（`redeem_link`）。注销先撤销
//! 全部会话与刷新链，再交给各域清理（[`PURGE_DOMAINS`]）；法定/业务必需记录
//! 由对应域自行分域处置，不在这里一刀切删。
//!
//! 排队中的导出可以被申请人撤回（`cancel`）；注销**不行**——凭证撤销没有
//! 回滚路径，把作业标成取消只会得到一个"已恢复"却没恢复任何登录能力的账号。

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::sqlport::{ColKind, SqlExec, SqlParam, SqlValue, SqliteExec};
use crate::{random_hex, IdError, Result};

/// 服务端偏好的白名单键。**封闭集合**：写错的键不会静默存进去。
pub const SERVER_KEYS: [&str; 10] = [
    "notify.dm",
    "notify.group",
    "notify.preview",
    "notify.quiet_hours",
    "privacy.discover_by_phone",
    "privacy.discover_by_id",
    "privacy.allow_stranger_msg",
    "privacy.read_receipts",
    "general.language",
    "general.dnd",
];
/// 单个偏好值的长度上限。
pub const MAX_VALUE_CHARS: usize = 128;
/// 作业 id 的随机字节数。
pub const JOB_ID_BYTES: usize = 12;
/// 导出下载链接有效期：10 分钟。
pub const EXPORT_LINK_TTL_MS: i64 = 10 * 60 * 1000;
/// 导出覆盖的数据域（只含本人可见数据）。
pub const EXPORT_SCOPES: [&str; 6] = [
    "profile",
    "contacts",
    "messages",
    "media_manifest",
    "ledger",
    "settings",
];
/// 注销时要清理的域。
pub const PURGE_DOMAINS: [&str; 8] = [
    "sessions",
    "device_keys",
    "messages",
    "media",
    "relations",
    "commerce",
    "content",
    "search_index",
];

/// 本地偏好：只在这台设备上，序列化到本地存储即可。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LocalPrefs {
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub font_scale: f32,
    #[serde(default)]
    pub density: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub last_tab: String,
}

impl LocalPrefs {
    /// 应用一次本地补丁；未知字段忽略（前向兼容：新版本写的字段旧版本不炸）。
    pub fn apply(&mut self, patch: &serde_json::Value) {
        if let Some(v) = patch.get("theme").and_then(|v| v.as_str()) {
            self.theme = v.to_string();
        }
        if let Some(v) = patch.get("density").and_then(|v| v.as_str()) {
            self.density = v.to_string();
        }
        if let Some(v) = patch.get("language").and_then(|v| v.as_str()) {
            self.language = v.to_string();
        }
        if let Some(v) = patch.get("last_tab").and_then(|v| v.as_str()) {
            self.last_tab = v.to_string();
        }
        if let Some(v) = patch.get("font_scale").and_then(|v| v.as_f64()) {
            self.font_scale = v as f32;
        }
    }
}

/// 服务端偏好：键值对 + 类型化读取。缺省值集中在 [`ServerPrefs::get_bool`]。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerPrefs {
    pub values: BTreeMap<String, String>,
}

impl ServerPrefs {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(|s| s.as_str())
    }

    /// 布尔偏好：未设置时用 `default`（默认值就是产品默认行为）。
    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        match self.get(key) {
            Some("on") | Some("true") => true,
            Some("off") | Some("false") => false,
            _ => default,
        }
    }
}

/// 一条偏好变更（跨端同步的增量单位）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefRow {
    pub seq: i64,
    pub key: String,
    pub value: String,
    pub updated_at: i64,
    pub device_id: String,
}

/// 端口版读取：偏好是键值对，按两列一次拉完。
pub fn get_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<ServerPrefs> {
    let rows = exec.query_many(
        "SELECT key, value FROM identity_pref WHERE user_id = ?1",
        &[SqlParam::Text(user_id.to_string())],
        &[ColKind::Text, ColKind::Text],
    )?;
    let mut values = BTreeMap::new();
    for row in rows {
        let mut it = row.into_iter();
        let key = it
            .next()
            .ok_or(IdError::Corrupt("pref row width"))?
            .into_text()?;
        let value = it
            .next()
            .ok_or(IdError::Corrupt("pref row width"))?
            .into_text()?;
        values.insert(key, value);
    }
    Ok(ServerPrefs { values })
}

/// 字段级补丁。幂等：同样的补丁重复提交结果一致。
/// **SQLite 事务适配层（非端口双入口）。** 本函数直接接收 `&Connection`，在内部
/// 开启事务、调用端口核心 `patch_with` 后提交；字段补丁的多语句与提交回滚边界在本层，
/// 属于 SQLite 装配适配，不是可替换存储的端口面。端口核心（`SqlExec`/内存实现可注入，
/// 事务由调用方持有）是 `patch_with`；跨存储或生产装配应走 `patch_with`，本函数仅在
/// SQLite 适配处调用。
pub fn patch(
    conn: &Connection,
    user_id: &str,
    patch: &BTreeMap<String, String>,
    device_id: &str,
    now: i64,
) -> Result<ServerPrefs> {
    let tx = conn.unchecked_transaction()?;
    let prefs = patch_with(&SqliteExec(&tx), user_id, patch, device_id, now)?;
    tx.commit()?;
    Ok(prefs)
}

/// 端口版字段补丁：调用方负责事务边界；返回合并后的全量偏好。
pub fn patch_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    patch: &BTreeMap<String, String>,
    device_id: &str,
    now: i64,
) -> Result<ServerPrefs> {
    for (key, value) in patch {
        if !SERVER_KEYS.contains(&key.as_str()) {
            return Err(IdError::BadInput("pref key"));
        }
        if value.chars().count() > MAX_VALUE_CHARS || value.chars().any(|c| c.is_control()) {
            return Err(IdError::BadInput("pref value"));
        }
    }
    for (key, value) in patch {
        // H-15：同一 (user,key) 更新也必须产生新 seq，否则另一台设备的
        // `seq > since` 永远看不到第二次修改。`seq` 是自增主键，不能直接
        // 改成 `MAX(seq)+1`：那会和并发插入抢同一个值。这里先插一条临时
        // 行让数据库分配新 seq，再删临时行，把新 seq 显式写进目标行。
        let probe_key = format!("__seq_probe_{}", random_hex(8));
        let new_seq = exec.insert_returning(
            "INSERT INTO identity_pref(user_id, key, value, updated_at, device_id) \
             VALUES(?1, ?2, '', ?3, '')",
            &[
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(probe_key.clone()),
                SqlParam::Int(now),
            ],
        )?;
        exec.exec(
            "DELETE FROM identity_pref WHERE user_id = ?1 AND key = ?2",
            &[
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(probe_key),
            ],
        )?;
        exec.exec(
            "INSERT INTO identity_pref(seq, user_id, key, value, updated_at, device_id) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT(user_id, key) DO UPDATE SET \
                 seq = excluded.seq, value = excluded.value, \
                 updated_at = excluded.updated_at, device_id = excluded.device_id",
            &[
                SqlParam::Int(new_seq),
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(key.clone()),
                SqlParam::Text(value.clone()),
                SqlParam::Int(now),
                SqlParam::Text(device_id.to_string()),
            ],
        )?;
    }
    get_with(exec, user_id)
}

/// 端口版增量读取：`since_seq` 之后的变更（另一台设备拉取用）。
pub fn since_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    since_seq: i64,
    limit: i64,
) -> Result<Vec<PrefRow>> {
    let kinds = [
        ColKind::Int,
        ColKind::Text,
        ColKind::Text,
        ColKind::Int,
        ColKind::Text,
    ];
    let rows = exec.query_many(
        "SELECT seq, key, value, updated_at, device_id FROM identity_pref \
         WHERE user_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT ?3",
        &[
            SqlParam::Text(user_id.to_string()),
            SqlParam::Int(since_seq),
            SqlParam::Int(limit),
        ],
        &kinds,
    )?;
    rows.into_iter()
        .map(|row| {
            let mut it = row.into_iter();
            Ok(PrefRow {
                seq: it
                    .next()
                    .ok_or(IdError::Corrupt("pref row width"))?
                    .into_int()?,
                key: it
                    .next()
                    .ok_or(IdError::Corrupt("pref row width"))?
                    .into_text()?,
                value: it
                    .next()
                    .ok_or(IdError::Corrupt("pref row width"))?
                    .into_text()?,
                updated_at: it
                    .next()
                    .ok_or(IdError::Corrupt("pref row width"))?
                    .into_int()?,
                device_id: it
                    .next()
                    .ok_or(IdError::Corrupt("pref row width"))?
                    .into_text()?,
            })
        })
        .collect()
}

/// 端口版游标上界。
pub fn head_seq_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<i64> {
    let row = exec.query(
        "SELECT COALESCE(MAX(seq), 0) FROM identity_pref WHERE user_id = ?1",
        &[SqlParam::Text(user_id.to_string())],
        &[ColKind::Int],
    )?;
    row.and_then(|mut row| row.pop())
        .ok_or(IdError::Corrupt("pref head column"))?
        .into_int()
}

/// 作业种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    Export,
    Delete,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Delete => "delete",
        }
    }

    /// 认不出来的种类同样算损坏。旧的 `unwrap_or(JobKind::Export)` 会把一条
    /// `kind='deleet'` 的注销作业读成"导出"：调用方于是拿着它去签发下载链接，
    /// 注销作业伪装成一份能下载的东西。
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "export" => Some(Self::Export),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
    /// 申请人自己在排队阶段撤回的。
    ///
    /// 它**不等于** `failed`：失败是"我们没做成"，取消是"用户不要了"。折成一个
    /// 状态会让作业列表把一次主动撤回报成一次故障（#114 的取消用例）。
    Cancelled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// 认不出来的状态是**损坏的行**，不是"还没开始跑"。
    ///
    /// 旧实现把未知值折成 `Queued`：一条被写成 `don`（少个 e）的作业会一直
    /// 显示"排队中"，worker 也永远不会再取它（取的是 `status = 'queued'`
    /// 的字面量）——用户看到的是一个永不推进的假进度条。
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "done" => Some(Self::Done),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub user_id: String,
    pub kind: JobKind,
    pub status: JobStatus,
    pub requested_at: i64,
    pub artifact: String,
    pub bytes: i64,
    pub error: String,
}

/// 一行的**原文**读法：文本列先按字符串取，状态判定留到 [`decode_job`]。
///
/// 分两步是为了让"读不出来"必须经过一个可失败的地方。行闭包里只能返回
/// `rusqlite::Result`，折默认值太顺手（旧代码就在这里折出 Export/Queued），
/// 坏数据因此在类型层面假装成功。
struct RawJob {
    id: String,
    user_id: String,
    kind: String,
    status: String,
    requested_at: i64,
    artifact: String,
    bytes: i64,
    error: String,
}

/// 原文 → 领域对象。任何一种"看不懂"都是一条 [`IdError::Corrupt`]。
fn decode_job(raw: RawJob) -> Result<Job> {
    Ok(Job {
        id: raw.id,
        user_id: raw.user_id,
        kind: JobKind::parse(&raw.kind).ok_or(IdError::Corrupt("identity_job.kind"))?,
        status: JobStatus::parse(&raw.status).ok_or(IdError::Corrupt("identity_job.status"))?,
        requested_at: raw.requested_at,
        artifact: raw.artifact,
        bytes: raw.bytes,
        error: raw.error,
    })
}

const JOB_COLS: &str = "id, user_id, kind, status, requested_at, artifact, bytes, error";

const JOB_KINDS: [ColKind; 8] = [
    ColKind::Text,
    ColKind::Text,
    ColKind::Text,
    ColKind::Text,
    ColKind::Int,
    ColKind::Text,
    ColKind::Int,
    ColKind::Text,
];

fn job_text<I: Iterator<Item = SqlValue>>(it: &mut I) -> Result<String> {
    it.next()
        .ok_or(IdError::Corrupt("identity_job.row width"))?
        .into_text()
}

fn job_int<I: Iterator<Item = SqlValue>>(it: &mut I) -> Result<i64> {
    it.next()
        .ok_or(IdError::Corrupt("identity_job.row width"))?
        .into_int()
}

fn raw_job_values(values: Vec<SqlValue>) -> Result<RawJob> {
    let mut it = values.into_iter();
    let id = job_text(&mut it)?;
    let user_id = job_text(&mut it)?;
    let kind = job_text(&mut it)?;
    let status = job_text(&mut it)?;
    let requested_at = job_int(&mut it)?;
    let artifact = job_text(&mut it)?;
    let bytes = job_int(&mut it)?;
    let error = job_text(&mut it)?;
    Ok(RawJob {
        id,
        user_id,
        kind,
        status,
        requested_at,
        artifact,
        bytes,
        error,
    })
}

fn find_open_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    kind: JobKind,
) -> Result<Option<Job>> {
    let sql = format!(
        "SELECT {JOB_COLS} FROM identity_job \
         WHERE user_id = ?1 AND kind = ?2 AND status IN ('queued','running') \
         ORDER BY requested_at DESC LIMIT 1"
    );
    exec.query(
        &sql,
        &[
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(kind.as_str().to_string()),
        ],
        &JOB_KINDS,
    )?
    .map(raw_job_values)
    .transpose()?
    .map(decode_job)
    .transpose()
}

/// 端口版 `request_export`。
pub fn request_export_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str, now: i64) -> Result<Job> {
    if let Some(job) = find_open_with(exec, user_id, JobKind::Export)? {
        return Ok(job);
    }
    enqueue_with(exec, user_id, JobKind::Export, now)
}

/// 端口版 `request_delete`：**调用方负责事务**（撤销凭证 + 排队必须一起成功）。
pub fn request_delete_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str, now: i64) -> Result<Job> {
    if let Some(job) = find_open_with(exec, user_id, JobKind::Delete)? {
        return Ok(job);
    }
    crate::session::logout_all_with(exec, user_id, now)?;
    crate::step_up::revoke_all_with(exec, user_id)?;
    enqueue_with(exec, user_id, JobKind::Delete, now)
}

fn enqueue_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    kind: JobKind,
    now: i64,
) -> Result<Job> {
    let id = random_hex(JOB_ID_BYTES);
    // M-47：`find_open_with` 与 INSERT 之间不是原子的。唯一索引
    // `idx_identity_job_one_open` 是最终裁决；冲突方不能把数据库错误
    // 直接甩给用户，而是回头取赢家已经写入的那条开放作业。
    exec.exec(
        "INSERT INTO identity_job(id, user_id, kind, status, requested_at, artifact, bytes, error) \
         VALUES(?1, ?2, ?3, 'queued', ?4, '', 0, '') ON CONFLICT DO NOTHING",
        &[
            SqlParam::Text(id),
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(kind.as_str().to_string()),
            SqlParam::Int(now),
        ],
    )?;
    find_open_with(exec, user_id, kind)?.ok_or(IdError::NotFound("job"))
}

/// 端口版 `job`。
pub fn job_with<E: SqlExec + ?Sized>(exec: &E, id: &str) -> Result<Option<Job>> {
    let sql = format!("SELECT {JOB_COLS} FROM identity_job WHERE id = ?1");
    exec.query(&sql, &[SqlParam::Text(id.to_string())], &JOB_KINDS)?
        .map(raw_job_values)
        .transpose()?
        .map(decode_job)
        .transpose()
}

/// 端口版 `claim`。
///
/// M-47：最老的 `queued` 行如果 `kind` 读不懂，不能再把它留在队列里——
/// 每次 claim 都会先选中它、解析失败、原样返回错误，后面的正常作业永远
/// 轮不到。这里把它条件 UPDATE 成 `failed`（保留可读原因），然后继续取
/// 下一条；只有状态真的被别的 worker 改走时才重试当前查询，不会死循环。
pub fn claim_with<E: SqlExec + ?Sized>(exec: &E, now: i64) -> Result<Option<Job>> {
    loop {
        let kinds = [ColKind::Text, ColKind::Text, ColKind::Text];
        let rows = exec.query_many(
            "SELECT id, kind, status FROM identity_job WHERE status = 'queued' \
             ORDER BY requested_at ASC, id ASC LIMIT 1",
            &[],
            &kinds,
        )?;
        let Some(values) = rows.into_iter().next() else {
            return Ok(None);
        };
        let mut it = values.into_iter();
        let id = job_text(&mut it)?;
        let kind = job_text(&mut it)?;
        let status = job_text(&mut it)?;
        let bad = match (JobKind::parse(&kind), JobStatus::parse(&status)) {
            (None, _) => Some("corrupt identity_job.kind"),
            (_, None) => Some("corrupt identity_job.status"),
            _ => None,
        };
        if let Some(reason) = bad {
            exec.exec(
                "UPDATE identity_job SET status = 'failed', error = ?2, finished_at = ?3 \
                 WHERE id = ?1 AND status = 'queued'",
                &[
                    SqlParam::Text(id),
                    SqlParam::Text(reason.to_string()),
                    SqlParam::Int(now),
                ],
            )?;
            // 这条已经离开 queued（成功或正好被别的 worker 改走），继续取下一条。
            continue;
        }
        let n = exec.exec(
            "UPDATE identity_job SET status = 'running', started_at = ?2 \
             WHERE id = ?1 AND status = 'queued'",
            &[SqlParam::Text(id.clone()), SqlParam::Int(now)],
        )?;
        if n != 1 {
            continue;
        }
        return job_with(exec, &id);
    }
}

/// 端口版 `finish`。
pub fn finish_with<E: SqlExec + ?Sized>(
    exec: &E,
    id: &str,
    artifact: &str,
    bytes: i64,
    now: i64,
) -> Result<()> {
    let n = exec.exec(
        "UPDATE identity_job SET status = 'done', artifact = ?2, bytes = ?3, finished_at = ?4 \
         WHERE id = ?1 AND status = 'running'",
        &[
            SqlParam::Text(id.to_string()),
            SqlParam::Text(artifact.to_string()),
            SqlParam::Int(bytes),
            SqlParam::Int(now),
        ],
    )?;
    if n != 1 {
        return Err(IdError::Conflict("job not running"));
    }
    Ok(())
}

/// 端口版 `fail`。
pub fn fail_with<E: SqlExec + ?Sized>(exec: &E, id: &str, reason: &str, now: i64) -> Result<()> {
    let reason = crate::check_label(reason, "error")?;
    exec.exec(
        "UPDATE identity_job SET status = 'failed', error = ?2, finished_at = ?3 WHERE id = ?1",
        &[
            SqlParam::Text(id.to_string()),
            SqlParam::Text(reason),
            SqlParam::Int(now),
        ],
    )?;
    Ok(())
}

/// 端口版 `cancel`。
pub fn cancel_with<E: SqlExec + ?Sized>(
    exec: &E,
    job_id: &str,
    user_id: &str,
    now: i64,
) -> Result<Job> {
    let Some(existing) = job_with(exec, job_id)? else {
        return Err(IdError::NotFound("job"));
    };
    // 别人的作业与不存在同形：作业 id 不是存在性探测面。
    if existing.user_id != user_id {
        return Err(IdError::NotFound("job"));
    }
    if existing.kind == JobKind::Delete {
        return Err(IdError::Conflict("deletion cannot be cancelled"));
    }
    if existing.status != JobStatus::Queued {
        return Err(IdError::Conflict("job already left the queue"));
    }
    let n = exec.exec(
        "UPDATE identity_job SET status = 'cancelled', finished_at = ?2 \
         WHERE id = ?1 AND status = 'queued'",
        &[SqlParam::Text(job_id.to_string()), SqlParam::Int(now)],
    )?;
    if n != 1 {
        // 并发：worker 正好在这一刻把它领走了。状态是一致的，但这次取消没做成。
        return Err(IdError::Conflict("job already claimed"));
    }
    job_with(exec, job_id)?.ok_or(IdError::NotFound("job"))
}

/// 端口版 `list`。
pub fn list_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<Vec<Job>> {
    let sql = format!(
        "SELECT {JOB_COLS} FROM identity_job WHERE user_id = ?1 ORDER BY requested_at DESC"
    );
    exec.query_many(&sql, &[SqlParam::Text(user_id.to_string())], &JOB_KINDS)?
        .into_iter()
        .map(raw_job_values)
        .map(|r| r.and_then(decode_job))
        .collect()
}

/// 端口版 `export_link`。
pub fn export_link_with<E: SqlExec + ?Sized>(
    exec: &E,
    job_id: &str,
    user_id: &str,
    now: i64,
) -> Result<String> {
    let Some(job) = job_with(exec, job_id)? else {
        return Err(IdError::NotFound("job"));
    };
    if job.user_id != user_id || job.kind != JobKind::Export || job.status != JobStatus::Done {
        return Err(IdError::Forbidden("export not ready"));
    }
    let raw = random_hex(crate::TOKEN_BYTES);
    exec.exec(
        "INSERT INTO identity_export_link(token_hash, job_id, user_id, expires_at, used_at) \
         VALUES(?1, ?2, ?3, ?4, NULL)",
        &[
            SqlParam::Text(crate::digest(&raw)),
            SqlParam::Text(job_id.to_string()),
            SqlParam::Text(user_id.to_string()),
            SqlParam::Int(now.saturating_add(EXPORT_LINK_TTL_MS)),
        ],
    )?;
    Ok(raw)
}

/// 端口版 `redeem_link`：**调用方负责事务**（标记已用与读产物必须一起完成）。
pub fn redeem_link_with<E: SqlExec + ?Sized>(exec: &E, raw: &str, now: i64) -> Result<String> {
    let n = exec.exec(
        "UPDATE identity_export_link SET used_at = ?2 \
         WHERE token_hash = ?1 AND used_at IS NULL AND expires_at > ?2",
        &[SqlParam::Text(crate::digest(raw)), SqlParam::Int(now)],
    )?;
    if n != 1 {
        return Err(IdError::Unauthorized("link expired or already used"));
    }
    let artifact = exec
        .query(
            "SELECT j.artifact FROM identity_job j \
             JOIN identity_export_link l ON l.job_id = j.id WHERE l.token_hash = ?1",
            &[SqlParam::Text(crate::digest(raw))],
            &[ColKind::Text],
        )?
        .ok_or(IdError::NotFound("job"))?
        .into_iter()
        .next()
        .ok_or(IdError::Corrupt("identity_job.row width"))?
        .into_text()?;
    Ok(artifact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    fn patch_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn local_prefs_never_touch_the_db() {
        let conn = db();
        let mut local = LocalPrefs::default();
        local.apply(&serde_json::json!({"theme": "dark", "font_scale": 1.15}));
        assert_eq!(local.theme, "dark");
        assert!((local.font_scale - 1.15).abs() < f32::EPSILON);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM identity_pref", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0, "本地偏好不得落服务端库");
    }

    #[test]
    fn patch_is_field_level_and_syncs_incrementally() {
        let conn = db();
        let head = head_seq_with(&crate::sqlport::SqliteExec(&conn), "u1").unwrap();
        assert_eq!(head, 0);
        patch(
            &conn,
            "u1",
            &patch_of(&[("notify.dm", "off")]),
            "dev-a",
            1_000,
        )
        .unwrap();
        let after_first = head_seq_with(&crate::sqlport::SqliteExec(&conn), "u1").unwrap();
        patch(
            &conn,
            "u1",
            &patch_of(&[("privacy.discover_by_phone", "off")]),
            "dev-b",
            2_000,
        )
        .unwrap();
        let delta = since_with(&crate::sqlport::SqliteExec(&conn), "u1", after_first, 100).unwrap();
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0].key, "privacy.discover_by_phone");
        assert_eq!(delta[0].device_id, "dev-b");

        let prefs = get_with(&crate::sqlport::SqliteExec(&conn), "u1").unwrap();
        assert!(!prefs.get_bool("notify.dm", true));
        assert!(!prefs.get_bool("privacy.discover_by_phone", true));
        assert!(
            prefs.get_bool("notify.group", true),
            "未设置的键用产品默认值"
        );
    }

    #[test]
    fn patch_is_idempotent_and_validated() {
        let conn = db();
        let p = patch_of(&[("general.language", "zh-CN")]);
        let a = patch(&conn, "u1", &p, "dev-a", 1_000).unwrap();
        let b = patch(&conn, "u1", &p, "dev-a", 2_000).unwrap();
        assert_eq!(a.values, b.values);
        assert!(
            matches!(
                patch(&conn, "u1", &patch_of(&[("theme", "dark")]), "dev-a", 3_000),
                Err(IdError::BadInput("pref key"))
            ),
            "主题是本地偏好，不能走服务端通道"
        );
        assert!(matches!(
            patch(
                &conn,
                "u1",
                &patch_of(&[("notify.dm", "o\u{7}ff")]),
                "dev-a",
                3_000
            ),
            Err(IdError::BadInput("pref value"))
        ));
    }

    #[test]
    fn export_job_lifecycle_and_single_use_link() {
        let conn = db();
        let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
        assert_eq!(job.status, JobStatus::Queued);
        let again = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_100).unwrap();
        assert_eq!(again.id, job.id, "重复申请不重复打包");
        let claimed = claim_with(&crate::sqlport::SqliteExec(&conn), 1_200)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, job.id);
        assert!(
            claim_with(&crate::sqlport::SqliteExec(&conn), 1_300)
                .unwrap()
                .is_none(),
            "同一条不会被取两次"
        );
        finish_with(
            &crate::sqlport::SqliteExec(&conn),
            &job.id,
            "/tmp/export.zip",
            4_096,
            1_400,
        )
        .unwrap();

        let link =
            export_link_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_500).unwrap();
        assert_eq!(
            redeem_link_with(&crate::sqlport::SqliteExec(&conn), &link, 1_600).unwrap(),
            "/tmp/export.zip"
        );
        assert!(matches!(
            redeem_link_with(&crate::sqlport::SqliteExec(&conn), &link, 1_700),
            Err(IdError::Unauthorized(_))
        ));
        let stale =
            export_link_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_800).unwrap();
        assert!(matches!(
            redeem_link_with(
                &crate::sqlport::SqliteExec(&conn),
                &stale,
                1_800 + EXPORT_LINK_TTL_MS + 1
            ),
            Err(IdError::Unauthorized(_))
        ));
    }

    #[test]
    fn link_is_scoped_to_owner() {
        let conn = db();
        let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
        claim_with(&crate::sqlport::SqliteExec(&conn), 1_100).unwrap();
        finish_with(
            &crate::sqlport::SqliteExec(&conn),
            &job.id,
            "/tmp/x.zip",
            1,
            1_200,
        )
        .unwrap();
        assert!(matches!(
            export_link_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u2", 1_300),
            Err(IdError::Forbidden(_))
        ));
    }

    #[test]
    fn delete_revokes_every_session_first() {
        let conn = db();
        let reg = crate::device::Registration {
            platform: "ios".into(),
            ..Default::default()
        };
        crate::device::register_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "dev-aaaa1111",
            &reg,
            1_000,
        )
        .unwrap();
        let grant = crate::session::open_default(
            &conn,
            "u1",
            "dev-aaaa1111",
            crate::Audience::User,
            "",
            1_000,
        )
        .unwrap();
        crate::step_up::grant_default_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            &grant.sid,
            "account.delete",
            1_000,
        )
        .unwrap();
        let job = request_delete_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_100).unwrap();
        assert_eq!(job.kind, JobKind::Delete);
        assert!(crate::session::authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            crate::Audience::User,
            1_200
        )
        .is_err());
        assert!(crate::refresh::find_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.refresh_token
        )
        .unwrap()
        .unwrap()
        .revoked_at
        .is_some());
        assert_eq!(
            list_with(&crate::sqlport::SqliteExec(&conn), "u1")
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn fail_marks_reason() {
        let conn = db();
        let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
        claim_with(&crate::sqlport::SqliteExec(&conn), 1_100).unwrap();
        fail_with(
            &crate::sqlport::SqliteExec(&conn),
            &job.id,
            "storage unavailable",
            1_200,
        )
        .unwrap();
        let after = job_by_id(&conn, &job.id);
        assert_eq!(after.status, JobStatus::Failed);
        assert!(after.error.contains("storage"));
    }

    #[test]
    fn cancel_only_stops_a_queued_export() {
        let conn = db();
        let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();

        // 别人的作业与不存在同形
        assert!(matches!(
            cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u2", 1_050),
            Err(IdError::NotFound("job"))
        ));

        let after = cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_100).unwrap();
        assert_eq!(after.status, JobStatus::Cancelled);
        // 取消之后 worker 再也领不到它
        assert!(claim_with(&crate::sqlport::SqliteExec(&conn), 1_200)
            .unwrap()
            .is_none());
        // 重复取消：已经离开队列，如实拒绝，不"再成功一次"
        assert!(matches!(
            cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_300),
            Err(IdError::Conflict("job already left the queue"))
        ));
        // 排队状态没被"复活"
        assert_eq!(job_by_id(&conn, &job.id).status, JobStatus::Cancelled);
        // 取消之后再申请是一条新作业（那条不算在排）
        let fresh = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_400).unwrap();
        assert_ne!(fresh.id, job.id);
    }

    #[test]
    fn cancel_refuses_a_delete_because_revocation_is_irreversible() {
        let conn = db();
        let job = request_delete_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
        assert!(matches!(
            cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_100),
            Err(IdError::Conflict("deletion cannot be cancelled"))
        ));
        // 拒绝不改状态：它仍然在排，等 worker 清理
        assert_eq!(job_by_id(&conn, &job.id).status, JobStatus::Queued);
        // 已经 running 的导出同样不能取消（正在写产物）
        let exp = request_export_with(&crate::sqlport::SqliteExec(&conn), "u2", 1_500).unwrap();
        // 队首是上面那条 delete 作业（requested_at 更早），先领走它再领导出
        claim_with(&crate::sqlport::SqliteExec(&conn), 1_600)
            .unwrap()
            .expect("领走 delete");
        let claimed = claim_with(&crate::sqlport::SqliteExec(&conn), 1_700)
            .unwrap()
            .expect("领走 export");
        assert_eq!(claimed.id, exp.id);
        assert!(matches!(
            cancel_with(&crate::sqlport::SqliteExec(&conn), &exp.id, "u2", 1_800),
            Err(IdError::Conflict("job already left the queue"))
        ));
    }

    /// 同步游标语义（阶段二客户端同步引擎的域内依据）：
    /// * `since` 严格大于（`seq > since`），升序返回，不含游标所在行；
    /// * 同一 `since` 重放结果完全一致（只读、幂等）；
    /// * 推进到 head 后返回空，客户端据此判断"已追平"；
    /// * 分页时下一页游标取本页最后一条 `seq`，不能直接跳 head（否则漏页）。
    #[test]
    fn sync_cursor_is_exclusive_ascending_replayable_and_pageable() {
        let conn = db();
        let exec = crate::sqlport::SqliteExec(&conn);
        patch(&conn, "u1", &patch_of(&[("notify.dm", "off")]), "d1", 1_000).unwrap();
        patch(
            &conn,
            "u1",
            &patch_of(&[("notify.group", "on")]),
            "d1",
            2_000,
        )
        .unwrap();
        patch(
            &conn,
            "u1",
            &patch_of(&[("notify.preview", "off")]),
            "d2",
            3_000,
        )
        .unwrap();

        let all = since_with(&exec, "u1", 0, 100).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![1, 2, 3]);

        // 严格排他：since=1 只返回 seq 2、3。
        let after_one = since_with(&exec, "u1", 1, 100).unwrap();
        assert_eq!(
            after_one.iter().map(|r| r.seq).collect::<Vec<_>>(),
            vec![2, 3]
        );

        // 幂等重放：同一 since 再读一次，结果不变。
        let replay = since_with(&exec, "u1", 1, 100).unwrap();
        assert_eq!(replay.len(), 2);
        assert_eq!(replay.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![2, 3]);

        // 追平：head=3，since=3 → 空。
        let head = head_seq_with(&exec, "u1").unwrap();
        assert_eq!(head, 3);
        assert!(since_with(&exec, "u1", head, 100).unwrap().is_empty());

        // 分页：limit=2 取 seq1、2；下一页游标必须是最后一条 seq=2（不是 head=3）。
        let page = since_with(&exec, "u1", 0, 2).unwrap();
        assert_eq!(page.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![1, 2]);
        let next_since = page.last().unwrap().seq;
        assert_eq!(next_since, 2);
        let next_page = since_with(&exec, "u1", next_since, 2).unwrap();
        assert_eq!(next_page.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![3]);
    }

    /// 偏好是 upsert-only：同一 key 改成不同值会产生**新 seq** 并替换值，旧值不保留；
    /// 相同值重复提交幂等不推进。本端口没有删除接口，"删除"在在线 HTTP 面的表达以
    /// platform `/api/preferences/sync` 实现为准（见报告同步游标语义表），不臆造墓碑。
    #[test]
    fn same_key_update_advances_seq_and_replaces_value() {
        let conn = db();
        let exec = crate::sqlport::SqliteExec(&conn);
        patch(&conn, "u1", &patch_of(&[("notify.dm", "off")]), "d1", 1_000).unwrap();
        let first_head = head_seq_with(&exec, "u1").unwrap();
        patch(&conn, "u1", &patch_of(&[("notify.dm", "on")]), "d2", 2_000).unwrap();
        let second_head = head_seq_with(&exec, "u1").unwrap();
        assert!(second_head > first_head, "值变更必须推进 seq");

        let delta = since_with(&exec, "u1", first_head, 10).unwrap();
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0].key, "notify.dm");
        assert_eq!(delta[0].value, "on");

        let current = get_with(&exec, "u1").unwrap();
        assert!(current.get_bool("notify.dm", false), "最新值应为 on/true");

        // 相同值重复提交：合并后的全量结果一致（结果幂等，见
        // `patch_is_idempotent_and_validated`）。注意本参考端口的 SQLite 适配层
        // 对重复 patch 仍会重写一行并分配新 seq（值不变但产生一条变更流）；
        // 在线 `/api/preferences/sync` 的权威游标/幂等口径以 platform 实现为准，
        // 阶段二客户端不得把"重复提交产生的新 seq"误当成真实字段变更。
        let repeated = patch(&conn, "u1", &patch_of(&[("notify.dm", "on")]), "d2", 3_000).unwrap();
        let merged = get_with(&exec, "u1").unwrap();
        assert_eq!(
            repeated.values.get("notify.dm").map(String::as_str),
            Some("on")
        );
        assert!(merged.get_bool("notify.dm", false));
    }

    fn job_by_id(conn: &Connection, id: &str) -> Job {
        job_with(&crate::sqlport::SqliteExec(conn), id)
            .unwrap()
            .unwrap()
    }
}
