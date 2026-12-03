//! 只读看板的数据行、过滤器与查询参数（由 `read.rs` 按职责拆出）。
//! 公开类型由 `read/mod.rs` 再导出，`crate::read::*` 路径不变。
use super::*;

#[derive(Clone, Debug, Serialize)]
pub struct ReconcileRow {
    pub at_ms: i64,
    pub users_checked: i64,
    pub mismatches: i64,
    pub ok: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Stats {
    pub at_ms: i64,
    pub users_total: i64,
    pub users_created_24h: i64,
    pub active_sessions: i64,
    pub groups_total: i64,
    pub communities_total: i64,
    /// 有信箱的会话数（`owner_seq` 行数）。
    pub conversations: i64,
    /// 已分配序列号之和（各属主 head 相加）。精确的消息行数要全表扫信箱，
    /// 看板故意不做——见 `docs/adminx.md` 的性能口径。
    pub message_seqs: i64,
    pub reports_open: i64,
    pub reports_over_24h: i64,
    pub moderation_held: i64,
    pub friend_requests_pending: i64,
    /// 全平台余额，整数分（永不浮点）。
    pub wallet_sum_minor: i64,
    pub audit_sample_rows: i64,
    pub audit_in_sample_24h: i64,
    pub last_reconcile: Option<ReconcileRow>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserRow {
    pub id: String,
    pub name: String,
    pub avatar: String,
    pub created_at: i64,
    pub friends: i64,
    /// 账本流水净额。与 `wallet_balance` 不等 = 这个用户被绕过账本改过余额，
    /// 对账页看总体，这里看单个。
    pub ledger_net: i64,
    pub wallet_balance: Option<i64>,
    pub last_seen: Option<i64>,
}

impl UserRow {
    pub(super) fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            avatar: r.get(2)?,
            created_at: r.get(3)?,
            friends: r.get(4)?,
            ledger_net: r.get(5)?,
            wallet_balance: r.get(6)?,
            last_seen: r.get(7)?,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct GroupRow {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub created_at: i64,
    pub approval: bool,
    pub all_muted: bool,
    pub members: i64,
}

impl GroupRow {
    pub(super) fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            owner_uid: r.get(2)?,
            created_at: r.get(3)?,
            approval: r.get::<_, i64>(4)? != 0,
            all_muted: r.get::<_, i64>(5)? != 0,
            members: r.get(6)?,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AuditRow {
    pub id: i64,
    pub at_ms: i64,
    pub actor: String,
    pub action: String,
    pub target: String,
    pub detail: String,
}

impl AuditRow {
    pub(super) fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            at_ms: r.get(1)?,
            actor: r.get(2)?,
            action: r.get(3)?,
            target: r.get(4)?,
            detail: r.get(5)?,
        })
    }
}

/// 审核挂起的一行。`decision` 原样透出（面板只展示，不重新解释平台的判定）。
#[derive(Clone, Debug, Serialize)]
pub struct HeldRow {
    pub id: String,
    pub conv_id: String,
    pub sender: String,
    pub text: String,
    pub labels: Vec<String>,
    pub decision: String,
    pub created_at: i64,
}

/// 工单视图。**状态用 `wxlike-report` 的真类型**，看板不自造一套词汇——
/// 否则会出现"面板显示 open、平台里其实是 triaged"这种最难查的偏差。
#[derive(Clone, Debug, Serialize)]
pub struct TicketRow {
    pub id: String,
    pub ticket: Ticket,
    /// 由 `GET /api/reports` 按配置 SLA 现算。
    pub overdue: bool,
}

/// `reports` 一行的读取形状：列序与 `TicketColumns` 对齐，解释交给 report crate。
pub(super) fn ticket_load_from_row(r: &Row<'_>) -> rusqlite::Result<TicketRecord> {
    wxlike_core::row_tuple!(r; 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, wxlike_report::LAST_TICKET_COLUMN)
        .map(TicketRecord::from)
}

/// 库里的字符串必须是目前状态机认得的值；认不得就报错。
///
/// 为什么不降级成"未知状态原样显示"：工单状态决定按钮能不能点，
/// 一个错的状态会让运维在非法流转上浪费一整轮操作，还会让人以为平台坏了。
pub(super) fn build_ticket(load: TicketRecord) -> Result<Ticket> {
    load.into_ticket()
        .map_err(|err| AdminError::bad_input(err.to_string()))
}

/// `?limit=&offset=&q=` 的统一形状。`q` 只对支持搜索的资源生效。
#[derive(Clone, Debug)]
pub struct ListFilter {
    pub q: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

impl ListFilter {
    pub fn new(q: Option<String>, limit: Option<usize>, offset: Option<i64>) -> Self {
        Self {
            q: clean(q),
            limit: page_limit(limit),
            offset: offset.unwrap_or(0).max(0),
        }
    }
}

/// 审计检索条件（D2 的验收面）。
#[derive(Clone, Debug, Default)]
pub struct AuditFilter {
    pub actor: Option<String>,
    /// 命令 id（`group.create`）→ `action = "cmd.group.create"`。
    pub command: Option<String>,
    /// 原始 action 精确匹配（`user.login` / `report.action` …）。
    pub action: Option<String>,
    pub target: Option<String>,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub limit: i64,
    pub offset: i64,
}

/// 审计 `action` 的命令前缀。唯一真相在平台的 `audit_mw.rs`，这里只是消费方。
pub const COMMAND_ACTION_PREFIX: &str = "cmd.";

impl AuditFilter {
    pub fn new(q: AuditQuery) -> Result<Self> {
        let f = Self {
            actor: clean(q.actor),
            command: clean(q.command),
            action: clean(q.action),
            target: clean(q.target),
            from_ms: q.from.filter(|v| *v >= 0),
            to_ms: q.to.filter(|v| *v >= 0),
            limit: page_limit(q.limit),
            offset: q.offset.unwrap_or(0).max(0),
        };
        for (name, v) in [
            ("actor", &f.actor),
            ("command", &f.command),
            ("action", &f.action),
            ("target", &f.target),
        ] {
            if let Some(s) = v {
                if s.chars().count() > FILTER_MAX_CHARS {
                    return Err(AdminError::bad_input(format!(
                        "参数 {name} 超过 {FILTER_MAX_CHARS} 字符（这些值都是系统生成的短串）"
                    )));
                }
            }
        }
        if let (Some(from), Some(to)) = (f.from_ms, f.to_ms) {
            if from > to {
                // 明确报错，而不是回一个空列表：区间写反是用法错误，静默空会让人
                // 以为"没有记录"，那是本项目禁止的降级。
                return Err(AdminError::bad_input(format!(
                    "from({from}) 晚于 to({to})：时间区间是反的"
                )));
            }
        }
        Ok(f)
    }

    pub(super) fn clause(&self) -> Clause {
        let mut c = Clause::new();
        if let Some(actor) = &self.actor {
            c.add(" actor = ?", Bind::Text(actor.clone()));
        }
        if let Some(command) = &self.command {
            c.add(
                " action = ?",
                Bind::Text(format!("{COMMAND_ACTION_PREFIX}{command}")),
            );
        }
        if let Some(action) = &self.action {
            c.add(" action = ?", Bind::Text(action.clone()));
        }
        if let Some(target) = &self.target {
            c.add(" target = ?", Bind::Text(target.clone()));
        }
        if let Some(from) = self.from_ms {
            c.add(" at_ms >= ?", Bind::Int(from));
        }
        if let Some(to) = self.to_ms {
            c.add(" at_ms <= ?", Bind::Int(to));
        }
        c
    }
}

/// 工单过滤：状态、处理人、被举报对象、举报人、只看未终结。
#[derive(Clone, Debug, Default)]
pub struct ReportFilter {
    pub state: Option<String>,
    pub handler: Option<String>,
    pub target_id: Option<String>,
    pub reporter: Option<String>,
    pub open_only: bool,
    pub limit: i64,
    pub offset: i64,
}

pub const TICKET_STATES: [&str; 5] = ["open", "triaged", "actioned", "closed", "rejected"];
const OPEN_STATES: &str = " state IN ('open','triaged','actioned')";

impl ReportFilter {
    pub fn new(q: ReportQuery) -> Result<Self> {
        let state = clean(q.state);
        if let Some(s) = state.as_deref() {
            if !TICKET_STATES.contains(&s) {
                return Err(AdminError::bad_input(format!(
                    "未知工单状态 {s:?}，可选：{}",
                    TICKET_STATES.join(" | ")
                )));
            }
        }
        Ok(Self {
            state,
            handler: clean(q.handler),
            target_id: clean(q.target_id),
            reporter: clean(q.reporter),
            open_only: q.open_only.unwrap_or(false),
            limit: page_limit(q.limit),
            offset: q.offset.unwrap_or(0).max(0),
        })
    }

    pub(super) fn clause(&self) -> Clause {
        let mut c = Clause::new();
        if let Some(s) = &self.state {
            c.add(" state = ?", Bind::Text(s.clone()));
        }
        if let Some(h) = &self.handler {
            c.add(" handler = ?", Bind::Text(h.clone()));
        }
        if let Some(t) = &self.target_id {
            c.add(" target_id = ?", Bind::Text(t.clone()));
        }
        if let Some(r) = &self.reporter {
            c.add(" reporter = ?", Bind::Text(r.clone()));
        }
        if self.open_only {
            c.add_raw(OPEN_STATES);
        }
        c
    }
}

/// `GET /api/audit` 的查询参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AuditQuery {
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    /// epoch 毫秒（含）。
    #[serde(default)]
    pub from: Option<i64>,
    /// epoch 毫秒（含）。
    #[serde(default)]
    pub to: Option<i64>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<i64>,
}

/// `GET /api/reports` 的查询参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReportQuery {
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub handler: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub reporter: Option<String>,
    #[serde(default)]
    pub open_only: Option<bool>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<i64>,
}

/// `GET /api/{users,groups,moderation}` 的查询参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<i64>,
}
