//! admin 本地库通用查询辅助与平台只读面的再导出。
//!
//! #683：原先这里自带一套 SQLite/PG 双栈 `PlatformRead` 与过滤器实现；
//! 平台只读查询面已下沉为 `wxlike_platform::AdminRead`，本模块只保留
//! admin 自有账号/操作日志库使用的动态分页工具，并保持 `crate::read::*`
//! 的既有公开路径不变。

use serde::Serialize;
use wxlike_sqlstore::{Row, Value};

use crate::error::{AdminError, Result};

pub use wxlike_platform::{
    AdminAuditFilter as AuditFilter, AdminAuditQuery as AuditQuery, AdminListFilter as ListFilter,
    AdminListQuery as ListQuery, AdminPaged as PlatformPaged, AdminRead as PlatformRead,
    AdminReadError, AdminReportFilter as ReportFilter, AdminReportQuery as ReportQuery,
    AdminStats as Stats, AdminTicketRow as TicketRow, AdminUserRow as UserRow, AuditRow,
    ADMIN_AUDIT_SAMPLE_ROWS as AUDIT_SAMPLE_ROWS,
    ADMIN_COMMAND_ACTION_PREFIX as COMMAND_ACTION_PREFIX, ADMIN_DEFAULT_PAGE as DEFAULT_PAGE,
    ADMIN_FILTER_MAX_CHARS as FILTER_MAX_CHARS, ADMIN_MAX_PAGE as MAX_PAGE,
    ADMIN_REQUIRED_TABLES as REQUIRED_TABLES, ADMIN_TICKET_STATES as TICKET_STATES,
};
pub use wxlike_platform::{GroupRow, HeldRow};

impl From<AdminReadError> for AdminError {
    fn from(e: AdminReadError) -> Self {
        match e {
            AdminReadError::BadInput(msg) => Self::BadInput(msg),
            AdminReadError::NotFound => Self::NotFound,
            AdminReadError::Sqlite(e) => {
                Self::Sqlite(wxlike_sqlstore::Error::Sqlite(e.to_string()))
            }
            AdminReadError::Storage(_) | AdminReadError::Codec(_) => Self::Admission,
        }
    }
}

pub fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

pub fn page_limit(limit: Option<usize>) -> i64 {
    limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64
}

pub(crate) fn paging(limit: Option<usize>, offset: Option<i64>) -> (i64, i64) {
    (page_limit(limit), offset.unwrap_or(0).max(0))
}

pub(crate) fn kind_state_clause(kind: Option<&str>, state: Option<&str>) -> Clause {
    let mut clause = Clause::new();
    if let Some(kind) = kind {
        clause.add(" kind = ?", Bind::Text(kind.to_string()));
    }
    if let Some(state) = state {
        clause.add(" state = ?", Bind::Text(state.to_string()));
    }
    clause
}

pub(crate) enum Bind {
    Text(String),
    Int(i64),
}

pub(crate) struct Clause {
    sql: String,
    binds: Vec<Bind>,
    next: usize,
    used: bool,
}

impl Clause {
    pub(crate) fn new() -> Self {
        Self {
            sql: String::new(),
            binds: Vec::new(),
            next: 1,
            used: false,
        }
    }

    pub(crate) fn add(&mut self, fragment: &str, bind: Bind) {
        self.sep();
        self.sql.push_str(fragment);
        self.sql.push_str(&self.next.to_string());
        self.binds.push(bind);
        self.next += 1;
    }

    fn sep(&mut self) {
        self.sql.push_str(if self.used { " AND" } else { " WHERE" });
        self.used = true;
    }

    fn finish(&mut self, order: &str, limit: i64, offset: i64) -> String {
        let mut sql = std::mem::take(&mut self.sql);
        sql.push_str(order);
        sql.push_str(" LIMIT ?");
        sql.push_str(&self.next.to_string());
        sql.push_str(" OFFSET ?");
        sql.push_str(&(self.next + 1).to_string());
        self.sql = sql.clone();
        self.binds.push(Bind::Int(limit));
        self.binds.push(Bind::Int(offset));
        sql
    }

    /// Owned bound values for the async SQL port. Borrowed `&dyn ToSql`
    /// handles are not `Send`/`Sync`, and must not live across `.await` inside
    /// axum handler futures.
    fn values(&self) -> Vec<Value> {
        self.binds
            .iter()
            .map(|b| match b {
                Bind::Text(s) => Value::Text(s.clone()),
                Bind::Int(i) => Value::Integer(*i),
            })
            .collect()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Paged<T> {
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    pub rows: Vec<T>,
}

impl<T> Paged<T> {
    pub(crate) async fn query<F>(
        conn: &wxlike_sqlstore::Connection,
        clause: &mut Clause,
        table: &str,
        cols: &str,
        order: &str,
        limit: i64,
        offset: i64,
        row: F,
    ) -> Result<Self>
    where
        F: FnMut(&Row) -> std::result::Result<T, wxlike_sqlstore::Error> + Send,
        T: Send,
    {
        let total = {
            let sql = format!("SELECT count(*) FROM {table}{}", clause.sql);
            conn.query_row(&sql, clause.values(), |r| r.get(0)).await?
        };
        let sql = format!(
            "SELECT {cols} FROM {table}{}",
            clause.finish(order, limit, offset)
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(clause.values(), row)
            .await?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Self::new(total, limit, offset, rows))
    }

    pub(crate) fn new(total: i64, limit: i64, offset: i64, rows: Vec<T>) -> Self {
        Self {
            total,
            limit,
            offset,
            rows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmp::TmpDir;
    use wxlike_platform::{AuditTrail, Platform, ReportDesk};
    use wxlike_report::{Action, Reason, State as TicketState};
    use wxlike_sqlstore::Connection;

    /// 建一个**真的**平台库（跑平台自己的迁移），再只读打开。全程没有 mock。
    /// `hold` = 保留平台实例（WAL 的 `-shm` 还在），否则干净关闭后再读。
    async fn seeded_db(tag: &str, hold: bool) -> (TmpDir, PlatformRead, Option<Platform>) {
        let dir = TmpDir::create(tag);
        let path = dir.join("wxlike.db");
        let p = Platform::open(Some(path.to_str().unwrap())).unwrap();
        let alice = p.register("alice", "pw").await.unwrap();
        let bob = p.register("bob_x", "pw").await.unwrap();
        let bobby = p.register("bobby", "pw").await.unwrap();
        assert_ne!(bob, bobby);
        p.audit(
            &alice,
            "cmd.group.create",
            "/api/groups",
            "status=200 method=POST",
        )
        .await;
        p.audit(&alice, "user.login", &alice, "ok").await;
        p.audit(
            &bob,
            "cmd.msg.send",
            "/api/conv/g-1/send",
            "status=200 method=POST",
        )
        .await;
        let read = PlatformRead::open(&path).unwrap();
        if hold {
            (dir, read, Some(p))
        } else {
            drop(p);
            (dir, read, None)
        }
    }

    #[tokio::test]
    async fn fallback_path_also_blocks_writes() {
        // 回退路径的等价性：读写标志 + query_only=ON 仍然写不进去。
        let dir = TmpDir::create("fallback-write");
        let path = dir.join("wxlike.db");
        drop(Platform::open(Some(path.to_str().unwrap())).unwrap());
        let conn = Connection::open_sqlite_read_write(&path).unwrap();
        conn.pragma_update(None, "query_only", "ON").await.unwrap();
        let err = conn.execute("DELETE FROM audit_log", []).await.unwrap_err();
        assert!(
            err.to_string().to_lowercase().contains("readonly")
                || err.to_string().to_lowercase().contains("read only"),
            "query_only 必须挡住写，实际: {err}"
        );
    }

    #[tokio::test]
    async fn missing_table_is_named_not_ignored() {
        // 空库必须被点名：静默返回全 0 看板是本项目明令禁止的降级。
        let dir = TmpDir::create("empty-db");
        let path = dir.join("bare.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute("CREATE TABLE users(id TEXT)", []).await.unwrap();
        }
        let read = PlatformRead::open(&path).unwrap();
        let missing = read.missing_tables().await.unwrap();
        assert!(missing.contains(&"audit_log".to_string()), "{missing:?}");
        assert!(!missing.contains(&"users".to_string()));
        assert!(read.stats().await.is_err(), "缺表时统计必须报错");
    }

    #[tokio::test]
    async fn nonexistent_db_file_does_not_create_one() {
        let dir = TmpDir::create("no-file");
        let path = dir.join("does-not-exist.db");
        assert!(PlatformRead::open(&path).is_err());
        assert!(!path.exists(), "只读打开不能顺手建库");
    }

    #[tokio::test]
    async fn stats_come_from_the_same_db() {
        let (_dir, read, _p) = seeded_db("stats", true).await;
        let s = read.stats().await.unwrap();
        assert_eq!(s.users_total, 3);
        // 3 次 register（平台自己落的）+ 3 次手工 audit()
        assert_eq!(s.audit_in_sample_24h, 6);
        assert_eq!(s.audit_sample_rows, AUDIT_SAMPLE_ROWS);
        assert_eq!(s.reports_open, 0);
        assert_eq!(s.groups_total, 0);
    }

    #[tokio::test]
    async fn like_underscore_is_escaped_but_prefix_search_still_works() {
        let (_dir, read, _p) = seeded_db("like", true).await;
        // "bob_" 里的 _ 是单字符通配：不转义就会同时命中 bobby
        let hit = read
            .users(&ListFilter::new(Some("bob_".into()), Some(10), Some(0)))
            .await
            .unwrap();
        assert_eq!(hit.total, 1, "_ 不能当通配用: {:?}", hit.rows);
        assert_eq!(hit.rows[0].name, "bob_x");
        // 真正的前缀搜索仍然有效
        let prefix = read
            .users(&ListFilter::new(Some("bob".into()), Some(10), Some(0)))
            .await
            .unwrap();
        assert_eq!(prefix.total, 2, "bob_x + bobby: {:?}", prefix.rows);
        let all = read
            .users(&ListFilter::new(None, None, None))
            .await
            .unwrap();
        assert_eq!(all.total, 3);
    }

    #[tokio::test]
    async fn audit_search_by_command_finds_agent_write_ops() {
        let (_dir, read, _p) = seeded_db("audit-cmd", true).await;
        let hits = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    command: Some("group.create".into()),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(hits.total, 1);
        assert_eq!(hits.rows[0].action, "cmd.group.create");
        assert_eq!(hits.rows[0].target, "/api/groups");
        assert_eq!(hits.rows[0].detail, "status=200 method=POST");

        // command + actor 组合：alice 没发过 msg.send
        let alice = read
            .users(&ListFilter::new(Some("alice".into()), None, None))
            .await
            .unwrap();
        let uid = alice.rows[0].id.clone();
        let none = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    command: Some("msg.send".into()),
                    actor: Some(uid.clone()),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(none.total, 0);
        // alice 的三条：register（平台落的）+ cmd.group.create + user.login
        let alice_rows = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    actor: Some(uid),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(alice_rows.total, 3);
        let alice_cmds = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    actor: Some(alice.rows[0].id.clone()),
                    action: Some("cmd.group.create".into()),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(alice_cmds.total, 1);
        let by_target = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    target: Some("/api/groups".into()),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(by_target.total, 1);
    }

    #[tokio::test]
    async fn audit_window_is_inclusive_and_rejects_a_reversed_range() {
        let (_dir, read, _p) = seeded_db("audit-window", true).await;
        let now = now_ms();
        let all = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    from: Some(0),
                    to: Some(now + 1_000),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(all.total, 6);
        let future = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    from: Some(now + 10_000),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(future.total, 0, "未来窗口就该是空");
        let reversed = AuditQuery {
            from: Some(now),
            to: Some(1),
            ..Default::default()
        };
        assert!(
            AuditFilter::new(reversed).is_err(),
            "区间反了要报错，不能静默返回空"
        );
    }

    #[tokio::test]
    async fn audit_rows_newest_first_and_paged() {
        let (_dir, read, _p) = seeded_db("audit-page", true).await;
        let page = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    limit: Some(2),
                    offset: Some(0),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(page.total, 6);
        assert_eq!(page.rows.len(), 2);
        assert!(page.rows[0].id > page.rows[1].id, "新的在前");
        let rest = read
            .audit(
                &AuditFilter::new(AuditQuery {
                    limit: Some(2),
                    offset: Some(2),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rest.rows.len(), 2);
        assert_eq!(rest.total, 6);
        // 翻页不重不漏：第二页最老的一条必须严格小于第一页最老的一条
        assert!(rest.rows[1].id < page.rows[1].id);
    }

    #[tokio::test]
    async fn unknown_ticket_state_in_query_is_rejected_with_the_menu() {
        let err = ReportFilter::new(ReportQuery {
            state: Some("pending".into()),
            ..Default::default()
        })
        .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("open") && msg.contains("rejected"), "{msg}");
    }

    #[tokio::test]
    async fn reports_read_through_the_real_state_machine_types() {
        // 用 wxlike-report 的 Ticket 类型读：状态、处置、历史必须原样还原，
        // 否则看板显示的状态在平台里根本不存在。
        let dir = TmpDir::create("reports");
        let path = dir.join("wxlike.db");
        let ticket_id = {
            let p = Platform::open(Some(path.to_str().unwrap())).unwrap();
            let alice = p.register("alice", "pw").await.unwrap();
            let t = p
                .create_report(&alice, "user", "bob", Reason::Spam, "广告轰炸")
                .await
                .unwrap();
            p.triage_report(&t.id, "ops", "先看").await.unwrap();
            p.act_on_report(&t.id, "ops", Action::Warn, "警告一次")
                .await
                .unwrap();
            t.id
        };
        let read = PlatformRead::open(&path).unwrap();
        let page = read
            .reports(&ReportFilter::new(ReportQuery::default()).unwrap())
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        let t = &page.rows[0].ticket;
        assert_eq!(t.id, ticket_id);
        assert_eq!(t.state, TicketState::Actioned);
        assert_eq!(t.action, Some(Action::Warn));
        assert_eq!(t.history.len(), 2, "两次流转都要在");
        assert_eq!(t.reason, Reason::Spam);
        assert_eq!(t.detail, "广告轰炸");
        assert_eq!(t.handler.as_deref(), Some("ops"));
        // 单张读取 + 过滤
        let one = read.report(&ticket_id).await.unwrap().expect("在库里");
        assert_eq!(one.state, TicketState::Actioned);
        assert!(read.report("deadbeef").await.unwrap().is_none());
        let closed = read
            .reports(
                &ReportFilter::new(ReportQuery {
                    state: Some("closed".into()),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(closed.total, 0);
        let open_only = read
            .reports(
                &ReportFilter::new(ReportQuery {
                    open_only: Some(true),
                    ..Default::default()
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(open_only.total, 1, "actioned 也是未终结");
    }

    #[tokio::test]
    async fn corrupt_state_string_is_an_error_not_a_default() {
        // 直接往库里塞一个状态机认不得的值（模拟版本漂移/手工改库）
        let dir = TmpDir::create("corrupt-report");
        let path = dir.join("wxlike.db");
        {
            let p = Platform::open(Some(path.to_str().unwrap())).unwrap();
            let alice = p.register("alice", "pw").await.unwrap();
            let t = p
                .create_report(&alice, "user", "bob", Reason::Spam, "x")
                .await
                .unwrap();
            // 用平台自己的连接改坏（adminx 只读，改坏它也没用——这正是设计）
            let report_id = t.id.clone();
            p.db()
                .blocking(move |conn| {
                    conn.execute(
                        "UPDATE reports SET state = 'under_review' WHERE id = ?1",
                        rusqlite::params![report_id],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
        }
        let read = PlatformRead::open(&path).unwrap();
        let err = read
            .reports(&ReportFilter::new(ReportQuery::default()).unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("state"), "{err}");
    }

    #[tokio::test]
    async fn long_filter_values_are_refused() {
        let err = AuditFilter::new(AuditQuery {
            actor: Some("x".repeat(200)),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err.to_string().contains("128"), "{err}");
    }
}
