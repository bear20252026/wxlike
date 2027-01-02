//! 账号存储的职责子模块（由 `accounts.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl AccountStore {
    // -----------------------------------------------------------------------
    // 操作留痕
    // -----------------------------------------------------------------------

    pub async fn log_op(&self, rec: &OpRecord) -> Result<()> {
        if rec.detail.chars().count() > DETAIL_MAX_CHARS {
            return Err(AdminError::bad_input(format!(
                "留痕内容超过 {DETAIL_MAX_CHARS} 字符"
            )));
        }
        self.conn().execute(
            "INSERT INTO admin_oplog(at_ms, account_id, actor, op, capability, target, upstream, status, detail, mfa) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                crate::read::now_ms(),
                rec.account_id,
                rec.actor,
                rec.op,
                rec.capability,
                rec.target,
                rec.upstream,
                rec.status.as_str(),
                rec.detail,
                rec.mfa as i64
            ],
        )
        .await?;
        Ok(())
    }

    pub async fn ops(&self, q: &OpLogQuery) -> Result<crate::read::Paged<OpLogRow>> {
        let limit = q
            .limit
            .unwrap_or(crate::read::DEFAULT_PAGE)
            .clamp(1, crate::read::MAX_PAGE) as i64;
        let offset = q.offset.unwrap_or(0).max(0);
        let mut clause = crate::read::Clause::new();
        if let Some(v) = clean(q.actor.clone()) {
            clause.add(" actor = ?", crate::read::Bind::Text(v));
        }
        if let Some(v) = clean(q.op.clone()) {
            clause.add(" op = ?", crate::read::Bind::Text(v));
        }
        if let Some(v) = clean(q.status.clone()) {
            clause.add(" status = ?", crate::read::Bind::Text(v));
        }
        if let Some(from) = q.from.filter(|v| *v >= 0) {
            clause.add(" at_ms >= ?", crate::read::Bind::Int(from));
        }
        let c = self.conn();
        crate::read::Paged::query(
            &c,
            &mut clause,
            "admin_oplog",
            "at_ms, actor, op, capability, target, upstream, status, detail, mfa",
            " ORDER BY id DESC",
            limit,
            offset,
            |r| {
                Ok(OpLogRow {
                    at_ms: r.get(0)?,
                    actor: r.get(1)?,
                    op: r.get(2)?,
                    capability: r.get(3)?,
                    target: r.get(4)?,
                    upstream: r.get(5)?,
                    status: r.get(6)?,
                    detail: r.get(7)?,
                    mfa: r.get::<_, i64>(8)? != 0,
                })
            },
        )
        .await
    }
}

fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[derive(Clone, Debug, Serialize)]
pub struct OpLogRow {
    pub at_ms: i64,
    pub actor: String,
    pub op: String,
    pub capability: String,
    pub target: String,
    pub upstream: String,
    pub status: String,
    pub detail: String,
    pub mfa: bool,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct OpLogQuery {
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub op: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<i64>,
}

/// 处置动作的解析。`wxlike_report::Action` 是**内部标签**枚举
/// （`tag = "action"`），所以平铺写法 `{"action":"mute","duration_ms":60000}`
/// 就是它的原生形状；另外也接 `{"action":{"action":"ban"}}` 这种嵌套写法。
/// 两种都**不许猜默认值**：缺 `duration_ms` 的 mute 会被 serde 直接拒。
pub fn parse_action(body: &serde_json::Value) -> Result<Action> {
    const HELP: &str = "可选 warn / mute{\"duration_ms\":N} / ban / remove_content / none";
    match serde_json::from_value::<Action>(body.clone()) {
        Ok(action) => Ok(action),
        Err(flat_err) => match body.get("action") {
            Some(inner) => serde_json::from_value::<Action>(inner.clone()).map_err(|nested_err| {
                AdminError::bad_input(format!(
                    "action 不合法: flat={flat_err} nested={nested_err}（{HELP}）"
                ))
            }),
            None => Err(AdminError::bad_input(format!(
                "缺少 action: {flat_err}（{HELP}）"
            ))),
        },
    }
}

/// 备注（工单流转的依据）。空备注一律拒。
pub fn parse_note(body: &serde_json::Value) -> Result<String> {
    let note = body
        .get("note")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if note.is_empty() {
        return Err(AdminError::bad_input("note 必填：处置结论要能说清依据"));
    }
    if note.chars().count() > 512 {
        return Err(AdminError::bad_input("note 超过 512 字符"));
    }
    Ok(note)
}
