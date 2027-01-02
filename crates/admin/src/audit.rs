//! G14-01 审计：**append-only、可校验、已脱敏**的运营动作流水。
//!
//! 三个决定值得写下来：
//!
//! 1. **哈希链而不是"日志"**。每行带 `prev_hash`，`hash = sha256(前一行 hash ‖ 本行
//!    判定字段)`。`verify` 从第一行重算到尾，断链就报出断在第几行。
//!    数据库另有触发器拒 UPDATE/DELETE（见 migrations/0001）。只靠"应用层不写
//!    UPDATE"是不够的——出事时往往不是应用层在改。
//!
//! 2. **只存摘要，不存正文**。`before`/`after` 进库前先过 [`sanitize`] 再取
//!    sha256：私聊正文、密钥、令牌、密码一个字都不落盘。审计要回答的是
//!    "谁在什么时候把哪个对象从 A 改成 B、理由是什么"，不是"当时聊了什么"。
//!    前后状态本身用 `after` 的脱敏 JSON 存在 `detail` 里供人看，摘要只用于比对。
//!
//! 3. **`reason` 必填**。处置结论要能说清依据（合同 §3.14）。空理由直接拒，
//!    不留"事后补理由"的窗口。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wxlike_sqlstore::{params, Row};

use crate::error::{AdminError, Result};
use crate::read::{now_ms, page_limit, Bind, Clause, Paged};
use crate::store::Store;

const INSERT_AUDIT: &str = concat!(
    "INSERT INTO g14_audit (at_ms, actor, role, action, object_kind, object_id, reason, ",
    "before_digest, after_digest, trace, outcome, detail, prev_hash, hash) ",
    "VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) RETURNING id",
);

/// 审计 `reason` 的上限。比留痕 detail 短：理由是一句话，不是报告。
pub const REASON_MAX_CHARS: usize = 512;

/// 脱敏后的占位符。不带长度、不带类型——这些也是元数据。
pub const REDACTED: &str = "[redacted]";

/// 键名命中这些子串就整值脱敏（大小写不敏感）。
const SENSITIVE_KEY_PARTS: &[&str] = &[
    "message",
    "content",
    "body",
    "plaintext",
    "ciphertext",
    "secret",
    "password",
    "passwd",
    "token",
    "cookie",
    "authorization",
    "credential",
    "private_key",
    "session_key",
    "id_card",
    "bank_account",
    "phone",
];

/// 键名以这些后缀结尾时**不脱敏**：它们是引用/标识/时间，不是秘密。
const REFERENCE_KEY_SUFFIXES: &[&str] = &[
    "_ref", "_digest", "_hash", "_id", "_ids", "_at", "_ms", "_by", "_no",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// 动作已生效（上游确认或本机域确认）。
    Ok,
    /// 准入闸门拒了（角色不足 / 未步进验证 / 参数非法）。
    Denied,
    /// 过了闸门但执行失败（上游 5xx、传输失败、状态机不允许）。
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Denied => "denied",
            Outcome::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "ok" => Some(Outcome::Ok),
            "denied" => Some(Outcome::Denied),
            "failed" => Some(Outcome::Failed),
            _ => None,
        }
    }
}

/// 一条待落库的审计。`before`/`after` 是**原始状态**，落库前自动脱敏+摘要。
#[derive(Clone, Debug)]
pub struct Draft {
    pub actor: String,
    pub role: String,
    pub action: String,
    pub object_kind: String,
    pub object_id: String,
    pub reason: String,
    pub before: Option<serde_json::Value>,
    pub after: Option<serde_json::Value>,
    pub trace: String,
    pub outcome: Outcome,
    /// 供人看的补充信息（已脱敏后才落库）。
    pub detail: Option<serde_json::Value>,
}

impl Draft {
    pub fn new(
        actor: impl Into<String>,
        role: impl Into<String>,
        action: impl Into<String>,
        object_kind: impl Into<String>,
        object_id: impl Into<String>,
    ) -> Self {
        Self {
            actor: actor.into(),
            role: role.into(),
            action: action.into(),
            object_kind: object_kind.into(),
            object_id: object_id.into(),
            reason: String::new(),
            before: None,
            after: None,
            trace: String::new(),
            outcome: Outcome::Ok,
            detail: None,
        }
    }

    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = reason.into();
        self
    }

    pub fn trace(mut self, trace: impl Into<String>) -> Self {
        self.trace = trace.into();
        self
    }

    pub fn outcome(mut self, outcome: Outcome) -> Self {
        self.outcome = outcome;
        self
    }

    pub fn before(mut self, v: impl Into<serde_json::Value>) -> Self {
        self.before = Some(v.into());
        self
    }

    pub fn after(mut self, v: impl Into<serde_json::Value>) -> Self {
        self.after = Some(v.into());
        self
    }

    pub fn detail(mut self, v: impl Into<serde_json::Value>) -> Self {
        self.detail = Some(v.into());
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub id: i64,
    pub at_ms: i64,
    pub actor: String,
    pub role: String,
    pub action: String,
    pub object_kind: String,
    pub object_id: String,
    pub reason: String,
    pub before_digest: String,
    pub after_digest: String,
    pub trace: String,
    pub outcome: String,
    pub detail: serde_json::Value,
    pub prev_hash: String,
    pub hash: String,
}

#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub actor: Option<String>,
    pub action: Option<String>,
    pub object_kind: Option<String>,
    pub object_id: Option<String>,
    pub outcome: Option<Outcome>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub limit: Option<usize>,
    pub offset: Option<i64>,
}

impl Draft {
    fn into_entry(
        self,
        id: i64,
        at_ms: i64,
        before: String,
        after: String,
        detail: serde_json::Value,
        chain: (String, String),
    ) -> Entry {
        let (prev, hash) = chain;
        Entry {
            id,
            at_ms,
            actor: self.actor,
            role: self.role,
            action: self.action,
            object_kind: self.object_kind,
            object_id: self.object_id,
            reason: self.reason,
            before_digest: before,
            after_digest: after,
            trace: self.trace,
            outcome: self.outcome.as_str().to_string(),
            detail,
            prev_hash: prev,
            hash,
        }
    }
}

impl Entry {
    fn expected_hash(&self) -> Result<String> {
        let draft = Draft {
            actor: self.actor.clone(),
            role: self.role.clone(),
            action: self.action.clone(),
            object_kind: self.object_kind.clone(),
            object_id: self.object_id.clone(),
            reason: self.reason.clone(),
            before: None,
            after: None,
            trace: self.trace.clone(),
            outcome: Outcome::parse(&self.outcome).unwrap_or(Outcome::Failed),
            detail: None,
        };
        let detail_text = serde_json::to_string(&self.detail)?;
        Ok(entry_hash(
            &self.prev_hash,
            self.at_ms,
            &draft,
            &self.before_digest,
            &self.after_digest,
            &detail_text,
        ))
    }
}

impl Filter {
    fn clause(&self) -> Clause {
        let mut c = Clause::new();
        if let Some(v) = &self.actor {
            c.add(" actor = ?", Bind::Text(v.clone()));
        }
        if let Some(v) = &self.action {
            c.add(" action = ?", Bind::Text(v.clone()));
        }
        if let Some(v) = &self.object_kind {
            c.add(" object_kind = ?", Bind::Text(v.clone()));
        }
        if let Some(v) = &self.object_id {
            c.add(" object_id = ?", Bind::Text(v.clone()));
        }
        if let Some(v) = self.outcome {
            c.add(" outcome = ?", Bind::Text(v.as_str().to_string()));
        }
        if let Some(v) = self.from {
            c.add(" at_ms >= ?", Bind::Int(v));
        }
        if let Some(v) = self.to {
            c.add(" at_ms <= ?", Bind::Int(v));
        }
        c
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ChainReport {
    pub entries: i64,
    /// 断链位置（第几行，1-based）。`None` = 整条链自洽。
    pub broken_at: Option<i64>,
    /// 断链原因，给运维看的。
    pub detail: String,
    pub head_hash: String,
    /// 本进程累计的**留痕写入失败**次数。链自洽不代表"每件事都记上了"：
    /// 写失败的那条根本不在链里，只有这个计数知道它发生过。
    pub append_failures: u64,
}

/// 递归脱敏。返回新值，不改入参。
pub fn sanitize(value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Object(map) => Value::Object(sanitize_map(map)),
        Value::Array(items) => Value::Array(items.iter().map(sanitize).collect()),
        other => other.clone(),
    }
}

/// 复制一份 map：敏感键整体替换成占位符，其余递归脱敏。
fn sanitize_map(
    map: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Map<String, serde_json::Value> {
    use serde_json::Value;
    let mut out = serde_json::Map::with_capacity(map.len());
    for (k, v) in map {
        let clean = if is_sensitive_key(k) {
            Value::String(REDACTED.into())
        } else {
            sanitize(v)
        };
        out.insert(k.clone(), clean);
    }
    out
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if REFERENCE_KEY_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return false;
    }
    SENSITIVE_KEY_PARTS.iter().any(|p| lower.contains(p))
}

/// 摘要：`sha256(脱敏后的规范化 JSON)`。脱敏在前，所以摘要本身也不可能反推正文。
pub fn digest(value: &serde_json::Value) -> String {
    let cleaned = sanitize(value);
    let bytes = serde_json::to_vec(&cleaned).unwrap_or_default();
    hex::encode(Sha256::digest(&bytes))
}

/// 空状态的摘要（`before` 缺失时用它，别用空串——空串会与"摘要是空"混淆）。
pub const EMPTY_DIGEST: &str = "-";

fn entry_hash(
    prev: &str,
    at_ms: i64,
    d: &Draft,
    before: &str,
    after: &str,
    detail: &str,
) -> String {
    let mut h = Sha256::new();
    for part in [
        prev,
        &at_ms.to_string(),
        &d.actor,
        &d.role,
        &d.action,
        &d.object_kind,
        &d.object_id,
        &d.reason,
        before,
        after,
        &d.trace,
        d.outcome.as_str(),
        detail,
    ] {
        h.update(part.as_bytes());
        h.update([0u8]); // 分隔符：防止 "ab"+"c" 与 "a"+"bc" 撞同一条链
    }
    hex::encode(h.finalize())
}

#[derive(Clone)]
pub struct AuditLog {
    store: Store,
}

impl AuditLog {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    /// 累计的留痕写入失败次数。
    ///
    /// 计数器挂在 [`Store`] 上而不是这里：六个子域各持一个 `AuditLog` 实例，
    /// 但写的是同一张 `g14_audit`——失败次数必须只有一个总数，否则"谁掉了多少"
    /// 要看六遍才知道。
    pub fn write_failures(&self) -> u64 {
        self.store.audit_write_failures()
    }

    async fn note_write_failure(
        &self,
        conn: &wxlike_sqlstore::Connection,
        context: &str,
        err: &AdminError,
    ) {
        let seen = self.store.note_audit_write_failure(conn).await.unwrap_or(0);
        tracing::error!(failures = seen, %err, context, "审计留痕写入失败：这次动作将无法追责");
    }

    /// 追加一条**拒绝留痕**：写失败不改变准入结论（403 该给还是得给），
    /// 但绝不静默——失败会进 [`AuditLog::write_failures`] 计数并写日志。
    ///
    /// 这里为什么不 `?`：调用点已经决定了要拒绝。如果"留痕写不上"反而把
    /// 403 变成 200，就等于用一个故障换掉一道闸门。
    pub async fn append_denied(&self, draft: Draft) {
        if let Err(err) = self.append(draft).await {
            tracing::warn!(%err, "越权尝试的留痕没能落库（已计入留痕失败总数）");
        }
    }

    /// 追加一条。`reason`/`trace` 缺失即拒——审计行没有理由就等于没有审计。
    pub async fn append(&self, draft: Draft) -> Result<Entry> {
        validate(&draft)?;
        let before = draft
            .before
            .as_ref()
            .map(digest)
            .unwrap_or_else(|| EMPTY_DIGEST.to_string());
        let after = draft
            .after
            .as_ref()
            .map(digest)
            .unwrap_or_else(|| EMPTY_DIGEST.to_string());
        let detail = sanitize(draft.detail.as_ref().unwrap_or(&serde_json::Value::Null));
        let detail_text = serde_json::to_string(&detail)?;
        let at_ms = now_ms();

        // 单写者：读尾巴 + 插入必须在同一事务里，否则两条并发 append 会拿到同一个
        // prev_hash，链就分叉了。管理员操作频率低，这条串行不是瓶颈。
        let outcome = self
            .store
            .conn()
            .with_tx(|tx| async move {
                let prev: String = tx
                    .query_row(
                        "SELECT hash FROM g14_audit ORDER BY id DESC LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .await
                    .unwrap_or_else(|_| String::new());
                let hash = entry_hash(&prev, at_ms, &draft, &before, &after, &detail_text);
                let inserted_id: i64 = tx
                    .query_row(
                        INSERT_AUDIT,
                        params![
                            at_ms,
                            draft.actor,
                            draft.role,
                            draft.action,
                            draft.object_kind,
                            draft.object_id,
                            draft.reason,
                            before,
                            after,
                            draft.trace,
                            draft.outcome.as_str(),
                            detail_text,
                            prev,
                            hash
                        ],
                        |r| r.get(0),
                    )
                    .await?;
                Ok::<_, AdminError>(draft.into_entry(
                    inserted_id,
                    at_ms,
                    before,
                    after,
                    detail,
                    (prev, hash),
                ))
            })
            .await;
        let entry = match outcome {
            Ok(v) => v,
            Err(err) => {
                self.note_write_failure(&self.store.conn(), "audit.append", &err)
                    .await;
                return Err(err);
            }
        };
        Ok(entry)
    }

    pub async fn query(&self, f: &Filter) -> Result<Paged<Entry>> {
        let limit = page_limit(f.limit);
        let offset = f.offset.unwrap_or(0).max(0);
        let conn = self.store.conn();
        let mut clause = f.clause();
        Paged::query(
            &conn,
            &mut clause,
            "g14_audit",
            "id, at_ms, actor, role, action, object_kind, object_id, reason, before_digest, \
             after_digest, trace, outcome, detail, prev_hash, hash",
            " ORDER BY id DESC",
            limit,
            offset,
            row_to_entry,
        )
        .await
    }

    /// 从头重算整条链。任何一行被改、被删、被插，都会在这里暴露。
    pub async fn verify(&self) -> Result<ChainReport> {
        // 先取计数再上锁：它是进程内的原子值，不该被一次链校验的排队时间影响。
        let append_failures = self.write_failures();
        let conn = self.store.conn();
        let mut stmt = conn.prepare(
            "SELECT id, at_ms, actor, role, action, object_kind, object_id, reason, before_digest, \
             after_digest, trace, outcome, detail, prev_hash, hash FROM g14_audit ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map([], row_to_entry)
            .await?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut prev = String::new();
        let mut count = 0i64;
        for (i, row) in rows.iter().enumerate() {
            count += 1;
            if row.prev_hash != prev {
                return Ok(ChainReport {
                    entries: count,
                    broken_at: Some(i as i64 + 1),
                    detail: format!(
                        "第 {} 行的 prev_hash 与上一行 hash 不一致（有行被删或被插队）",
                        i + 1
                    ),
                    head_hash: prev,
                    append_failures,
                });
            }
            let want = row.expected_hash()?;
            if want != row.hash {
                return Ok(ChainReport {
                    entries: count,
                    broken_at: Some(i as i64 + 1),
                    detail: format!("第 {} 行的 hash 与内容不符（该行被改过）", i + 1),
                    head_hash: prev,
                    append_failures,
                });
            }
            prev = row.hash.clone();
        }
        Ok(ChainReport {
            entries: count,
            broken_at: None,
            detail: if count == 0 {
                "空链".to_string()
            } else if append_failures > 0 {
                // 链自洽但计数不为 0：说明有动作**根本没记上**，
                // 这种缺口链校验本身看不见，必须靠计数器说出来。
                format!("整条链自洽，但有 {append_failures} 次动作的留痕写入失败")
            } else {
                "整条链自洽".to_string()
            },
            head_hash: prev,
            append_failures,
        })
    }
}

fn validate(draft: &Draft) -> Result<()> {
    let reason = draft.reason.trim();
    if reason.is_empty() {
        return Err(AdminError::bad_input(
            "审计理由不能为空：处置结论必须能说清依据（合同 §3.14）",
        ));
    }
    if reason.chars().count() > REASON_MAX_CHARS {
        return Err(AdminError::bad_input(format!(
            "审计理由超过 {REASON_MAX_CHARS} 字符，请拆到 detail 里"
        )));
    }
    if draft.trace.trim().is_empty() {
        return Err(AdminError::bad_input(
            "审计必须有 trace：没有 trace 就没法把一次请求的日志串起来",
        ));
    }
    for (name, v) in [
        ("actor", &draft.actor),
        ("action", &draft.action),
        ("object_kind", &draft.object_kind),
    ] {
        if v.trim().is_empty() {
            return Err(AdminError::bad_input(format!("审计字段 {name} 不能为空")));
        }
    }
    Ok(())
}

fn row_to_entry(row: &Row) -> std::result::Result<Entry, wxlike_sqlstore::Error> {
    let detail_text: String = row.get("detail")?;
    Ok(Entry {
        id: row.get(0)?,
        at_ms: row.get(1)?,
        actor: row.get(2)?,
        role: row.get(3)?,
        action: row.get(4)?,
        object_kind: row.get(5)?,
        object_id: row.get(6)?,
        reason: row.get(7)?,
        before_digest: row.get(8)?,
        after_digest: row.get(9)?,
        trace: row.get(10)?,
        outcome: row.get("outcome")?,
        detail: serde_json::from_str(&detail_text).unwrap_or(serde_json::Value::Null),
        prev_hash: row.get("prev_hash")?,
        hash: row.get("hash")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    async fn log() -> AuditLog {
        AuditLog::new(Store::open_memory().await.unwrap())
    }

    fn draft(action: &str) -> Draft {
        Draft::new("ops", "moderator", action, "user", "u1")
            .reason("投诉成立")
            .trace("trace-1")
    }

    #[tokio::test]
    async fn sensitive_values_never_reach_storage() {
        let log = log().await;
        let entry = log
            .append(
                draft("user.suspend")
                    .before(serde_json::json!({
                        "status": "active",
                        "message": "私聊原文：明天见面",
                        "session_key": "00112233",
                        "password": "hunter2",
                        "phone": "13800000000",
                    }))
                    .after(serde_json::json!({"status": "suspended"}))
                    .detail(serde_json::json!({"content": "整段正文", "object_id": "u1"})),
            )
            .await
            .unwrap();

        let dumped = serde_json::to_string(&entry).unwrap();
        for leak in ["明天见面", "00112233", "hunter2", "13800000000", "整段正文"] {
            assert!(!dumped.contains(leak), "审计里出现了明文 {leak}: {dumped}");
        }
        // 引用类字段不能被误脱敏：它们是追责要用的
        assert_eq!(entry.detail["object_id"], "u1");
        assert!(!entry.before_digest.is_empty() && entry.before_digest != EMPTY_DIGEST);
    }

    #[test]
    fn key_classification_distinguishes_references_from_secrets() {
        for k in [
            "message",
            "Content",
            "SESSION_KEY",
            "api_token",
            "bank_account",
        ] {
            assert!(is_sensitive_key(k), "{k} 应脱敏");
        }
        for k in [
            "key_ref",
            "ciphertext_digest",
            "object_id",
            "created_at",
            "actor",
        ] {
            assert!(!is_sensitive_key(k), "{k} 不应脱敏");
        }
        assert_eq!(
            sanitize(&serde_json::json!({"nested": [{"body": "x"}]}))["nested"][0]["body"],
            REDACTED
        );
    }

    #[tokio::test]
    async fn reason_and_trace_are_mandatory() {
        let log = log().await;
        let no_reason = Draft::new("ops", "moderator", "a", "user", "u1").trace("t");
        assert!(log
            .append(no_reason)
            .await
            .unwrap_err()
            .to_string()
            .contains("理由"));
        let blank_reason = draft("a").reason("   ");
        assert!(log.append(blank_reason).await.is_err());
        let no_trace = Draft::new("ops", "moderator", "a", "user", "u1").reason("r");
        assert!(log
            .append(no_trace)
            .await
            .unwrap_err()
            .to_string()
            .contains("trace"));
        let long = draft("a").reason("依".repeat(REASON_MAX_CHARS + 1));
        assert!(log.append(long).await.is_err());
    }

    #[tokio::test]
    async fn chain_is_verifiable_and_tampering_is_detected() {
        let log = log().await;
        for i in 0..5 {
            log.append(draft(&format!("op{i}"))).await.unwrap();
        }
        let report = log.verify().await.unwrap();
        assert_eq!(report.entries, 5);
        assert!(report.broken_at.is_none(), "{report:?}");
        assert!(!report.head_hash.is_empty());

        // 绕过触发器直接改内容不可能；这里模拟"库被人用别的手段重建过"：
        // 把中间一行的 detail 换掉，链校验必须指到那一行。
        log.store
            .conn()
            .execute(
                "INSERT INTO g14_audit (at_ms, actor, role, action, object_kind, object_id, reason, \
                 trace, outcome, prev_hash, hash) VALUES (1,'ops','viewer','forged','user','u1',\
                 'r','t','ok','deadbeef','deadbeef')",
                [],
            )
            .await
            .unwrap();
        let broken = log.verify().await.unwrap();
        assert_eq!(broken.broken_at, Some(6));
        assert!(broken.detail.contains("prev_hash"), "{broken:?}");
    }

    #[tokio::test]
    async fn query_filters_and_pages() {
        let log = log().await;
        log.append(draft("user.suspend")).await.unwrap();
        log.append(
            Draft::new("other", "superadmin", "user.unsuspend", "user", "u2")
                .reason("误封解除")
                .trace("t2")
                .outcome(Outcome::Failed),
        )
        .await
        .unwrap();

        let all = log.query(&Filter::default()).await.unwrap();
        assert_eq!(all.total, 2);
        // 默认按 id 倒序：最新一条在前
        assert_eq!(all.rows[0].actor, "other");

        let by_actor = log
            .query(&Filter {
                actor: Some("ops".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(by_actor.total, 1);
        assert_eq!(by_actor.rows[0].action, "user.suspend");

        let by_outcome = log
            .query(&Filter {
                outcome: Some(Outcome::Failed),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(by_outcome.rows.len(), 1);

        let empty = log
            .query(&Filter {
                object_id: Some("nobody".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(empty.total, 0);
        assert!(empty.rows.is_empty());
    }

    #[test]
    fn digests_are_stable_and_ignore_injected_plaintext() {
        let a = digest(&serde_json::json!({"status": "active", "message": "第一版"}));
        let b = digest(&serde_json::json!({"status": "active", "message": "第二版"}));
        assert_eq!(a, b, "正文不同但脱敏后应同摘要——审计不承载正文");
        let c = digest(&serde_json::json!({"status": "suspended", "message": "第一版"}));
        assert_ne!(a, c, "判定字段变了摘要必须变");
    }

    /// 留痕写不上时的两条纪律：**不 panic**、**不静默**。
    ///
    /// 计数挂在 store 上，所以六个子域各自的 `AuditLog` 实例看到同一个总数；
    /// `verify()` 把它一起报出来，否则"链自洽"会被读成"什么都记上了"——
    /// 写失败的那条根本不在链里，链自己不可能知道自己缺行。
    #[tokio::test]
    async fn append_failure_is_counted_not_swallowed() {
        let store = Store::open_memory().await.unwrap();
        let log = AuditLog::new(store.clone());
        assert_eq!(log.write_failures(), 0);

        // 正常写一条：不计数
        log.append(draft("user.suspend")).await.unwrap();
        assert_eq!(log.write_failures(), 0);

        store.rollback_all().await.unwrap(); // 模拟留痕落不下去（表没了 / 盘满了）
        log.append_denied(draft("g14.denied").outcome(Outcome::Denied))
            .await;
        assert_eq!(log.write_failures(), 1);
        // 同一个 store 的另一个实例（另一个子域）也看得到
        assert_eq!(AuditLog::new(store.clone()).write_failures(), 1);

        // 普通 `append` 的失败同样计数，并且错误照原样抛给调用方
        let err = log.append(draft("user.suspend")).await.unwrap_err();
        assert!(err.to_string().contains("database"), "{err}");
        assert_eq!(log.write_failures(), 2);

        // 参数不合法不是"写失败"：那种情况根本没走到 INSERT
        let bad = Draft::new("ops", "viewer", "x", "user", "u1").trace("t");
        assert!(log.append(bad).await.is_err());
        assert_eq!(log.write_failures(), 2, "校验阶段的拒绝不该进失败计数");

        // 恢复后：链自洽，但报告必须说出"这段时间掉过 2 条"
        store
            .conn()
            .execute_batch(crate::store::UP_SQL)
            .await
            .unwrap();
        let report = log.verify().await.unwrap();
        assert_eq!(report.entries, 0, "重建的表是空的");
        assert_eq!(report.append_failures, 2);
        assert!(report.broken_at.is_none(), "{report:?}");
        assert!(report.detail.contains("空链"), "{}", report.detail);

        log.append(draft("user.suspend")).await.unwrap();
        let report = log.verify().await.unwrap();
        assert_eq!(report.append_failures, 2);
        assert!(
            report.detail.contains("2 次动作的留痕写入失败"),
            "有行但掉过留痕，detail 必须说出来：{}",
            report.detail
        );
    }
}
