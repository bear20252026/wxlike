//! Native async parameterized SQL execution port shared by feature crates.
//!
//! One owned, `Clone`, `Send + Sync` [`Connection`] handle executes the same
//! SQL against SQLite (tests/local fixtures, `sqlite-tests` feature) or a
//! pinned native PostgreSQL connection from the process-wide
//! [`wxlike_platform::storage::PostgresPool`] (production). Every statement is
//! genuinely asynchronous: PostgreSQL uses sqlx `.await` directly; SQLite
//! work is moved to the blocking pool behind an async gate. There is no
//! `block_on`, no separate runtime and no synchronous connection bridge.

use std::fmt;
use std::sync::Arc;
#[cfg(feature = "sqlite-tests")]
use std::sync::{Mutex, PoisonError};

use sqlx::pool::PoolConnection;
use sqlx::Postgres;
pub use wxlike_platform::storage::PostgresPool;

mod params;
mod row;
pub use params::*;
pub use row::*;

#[cfg(feature = "sqlite-tests")]
mod sqlite;

#[derive(Debug)]
pub enum Error {
    Sqlite(String),
    Pg(String),
    QueryReturnedNoRows,
    Conversion(String),
    Poisoned,
}

impl Error {
    pub fn is_unique_violation(&self) -> bool {
        match self {
            Error::Pg(msg) => msg.contains("23505") || msg.contains("UNIQUE constraint failed"),
            Error::Sqlite(msg) => msg.contains("UNIQUE constraint failed"),
            _ => false,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Sqlite(m) | Error::Pg(m) | Error::Conversion(m) => f.write_str(m),
            Error::QueryReturnedNoRows => f.write_str("Query returned no rows"),
            Error::Poisoned => f.write_str("database connection poisoned"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(feature = "sqlite-tests")]
impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransactionBehavior {
    Immediate,
}

#[derive(Clone)]
pub struct PgConn {
    _pool: PostgresPool,
    conn: Arc<tokio::sync::Mutex<Option<PoolConnection<Postgres>>>>,
}

impl Drop for PgConn {
    /// Drop must never block. Inside a Tokio context `PoolConnection::drop`
    /// schedules its return on the current runtime; outside any runtime we
    /// detach the raw connection instead of panicking or calling `block_on`.
    fn drop(&mut self) {
        // `Connection` is Clone: only the last owner may release the pinned
        // pooled connection. Clone drops must leave the shared slot intact.
        if Arc::strong_count(&self.conn) > 1 {
            return;
        }
        if let Ok(mut guard) = self.conn.try_lock() {
            if let Some(conn) = guard.take() {
                if tokio::runtime::Handle::try_current().is_ok() {
                    drop(conn);
                } else {
                    let raw = conn.detach();
                    drop(raw);
                }
            }
        }
    }
}

#[cfg(feature = "sqlite-tests")]
#[derive(Clone)]
pub struct SqliteConn {
    conn: Arc<Mutex<rusqlite::Connection>>,
    gate: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Clone)]
pub enum Connection {
    Pg(PgConn),
    #[cfg(feature = "sqlite-tests")]
    Sqlite(SqliteConn),
    #[cfg(feature = "sqlite-tests")]
    SqliteTx(Arc<Mutex<rusqlite::Connection>>),
}

impl Connection {
    pub fn is_postgres(&self) -> bool {
        matches!(self, Connection::Pg(_))
    }

    pub async fn from_postgres_pool_read_only(
        pool: PostgresPool,
        schema: Option<&str>,
    ) -> Result<Self, Error> {
        Self::from_postgres_pool_inner(pool, schema, true).await
    }

    pub async fn from_postgres_pool(
        pool: PostgresPool,
        schema: Option<&str>,
    ) -> Result<Self, Error> {
        Self::from_postgres_pool_inner(pool, schema, false).await
    }

    async fn from_postgres_pool_inner(
        pool: PostgresPool,
        schema: Option<&str>,
        read_only: bool,
    ) -> Result<Self, Error> {
        let mut conn = pool
            .pool()
            .acquire()
            .await
            .map_err(|e| Error::Pg(e.to_string()))?;
        let search_path = match schema {
            Some(schema)
                if !schema.is_empty()
                    && schema
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                format!("{schema}, public")
            }
            _ => "public".to_string(),
        };
        let mut sqls = vec![format!("SET search_path TO {search_path}")];
        if read_only {
            sqls.push("SET default_transaction_read_only = on".to_string());
        }
        for sql in sqls {
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&mut *conn)
                .await
                .map_err(|e| Error::Pg(e.to_string()))?;
        }
        Ok(Self::Pg(PgConn {
            _pool: pool,
            conn: Arc::new(tokio::sync::Mutex::new(Some(conn))),
        }))
    }

    pub async fn pragma_update<V: ToSql>(
        &self,
        schema: Option<&str>,
        pragma: &str,
        value: V,
    ) -> Result<(), Error> {
        match self {
            Connection::Pg(_) => {
                let _ = schema;
                if pragma.eq_ignore_ascii_case("query_only")
                    && matches!(value.to_sql(), Value::Text(ref s) if s.eq_ignore_ascii_case("on"))
                {
                    self.execute_batch("SET default_transaction_read_only = on")
                        .await?;
                }
                Ok(())
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(s) => {
                let schema = schema.map(str::to_owned);
                let pragma = pragma.to_owned();
                let v = match value.to_sql() {
                    Value::Text(s) => s,
                    Value::Integer(i) => i.to_string(),
                    Value::Real(f) => f.to_string(),
                    _ => String::new(),
                };
                let conn = Arc::clone(&s.conn);
                let gate = Arc::clone(&s.gate);
                let _g = gate.lock_owned().await;
                blocking_sqlite(conn, move |conn| {
                    conn.pragma_update(schema.as_deref(), pragma.as_str(), v)
                        .map_err(Error::from)
                })
                .await
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::SqliteTx(conn) => {
                let conn = Arc::clone(conn);
                let schema = schema.map(str::to_owned);
                let pragma = pragma.to_owned();
                let v = match value.to_sql() {
                    Value::Text(s) => s,
                    Value::Integer(i) => i.to_string(),
                    Value::Real(f) => f.to_string(),
                    _ => String::new(),
                };
                blocking_sqlite(conn, move |conn| {
                    conn.pragma_update(schema.as_deref(), pragma.as_str(), v)
                        .map_err(Error::from)
                })
                .await
            }
        }
    }

    #[cfg(feature = "sqlite-tests")]
    pub fn open(path: &std::path::Path) -> Result<Self, Error> {
        Ok(Self::sqlite(sqlite::open_sqlite(path)?))
    }

    #[cfg(not(feature = "sqlite-tests"))]
    pub fn open(_path: &std::path::Path) -> Result<Self, Error> {
        Err(Error::Sqlite(
            "SQLite backend disabled in this build; use from_postgres_pool".into(),
        ))
    }

    #[cfg(feature = "sqlite-tests")]
    pub fn open_in_memory() -> Result<Self, Error> {
        Ok(Self::sqlite(sqlite::open_sqlite_in_memory()?))
    }

    #[cfg(not(feature = "sqlite-tests"))]
    pub fn open_in_memory() -> Result<Self, Error> {
        Err(Error::Sqlite(
            "SQLite backend disabled in this build; use from_postgres_pool".into(),
        ))
    }

    pub fn open_sqlite_read_only(path: &std::path::Path) -> Result<Self, Error> {
        #[cfg(feature = "sqlite-tests")]
        {
            Ok(Self::sqlite(sqlite::open_sqlite_with_flags(path, true)?))
        }
        #[cfg(not(feature = "sqlite-tests"))]
        {
            let _ = path;
            Err(Error::Sqlite(
                "SQLite backend disabled in this build; use from_postgres_pool".into(),
            ))
        }
    }

    pub fn open_sqlite_read_write(path: &std::path::Path) -> Result<Self, Error> {
        #[cfg(feature = "sqlite-tests")]
        {
            Ok(Self::sqlite(sqlite::open_sqlite_with_flags(path, false)?))
        }
        #[cfg(not(feature = "sqlite-tests"))]
        {
            let _ = path;
            Err(Error::Sqlite(
                "SQLite backend disabled in this build; use from_postgres_pool".into(),
            ))
        }
    }

    #[cfg(feature = "sqlite-tests")]
    fn sqlite(conn: rusqlite::Connection) -> Self {
        Self::Sqlite(SqliteConn {
            conn: Arc::new(Mutex::new(conn)),
            gate: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    pub async fn execute<P: IntoParams>(&self, sql: &str, params: P) -> Result<usize, Error> {
        let values = params.into_params();
        match self {
            Connection::Pg(pg) => pg.execute(sql, &values).await,
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(s) => {
                let conn = Arc::clone(&s.conn);
                let gate = Arc::clone(&s.gate);
                let sql = sql.to_owned();
                let _g = gate.lock_owned().await;
                blocking_sqlite(conn, move |conn| sqlite::execute(conn, &sql, &values)).await
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::SqliteTx(conn) => {
                let conn = Arc::clone(conn);
                let sql = sql.to_owned();
                blocking_sqlite(conn, move |conn| sqlite::execute(conn, &sql, &values)).await
            }
        }
    }

    pub async fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        match self {
            Connection::Pg(pg) => pg.execute_batch(sql).await,
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(s) => {
                let conn = Arc::clone(&s.conn);
                let gate = Arc::clone(&s.gate);
                let sql = sql.to_owned();
                let _g = gate.lock_owned().await;
                blocking_sqlite(conn, move |conn| {
                    conn.execute_batch(&sql).map_err(Error::from)
                })
                .await
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::SqliteTx(conn) => {
                let conn = Arc::clone(conn);
                let sql = sql.to_owned();
                blocking_sqlite(conn, move |conn| {
                    conn.execute_batch(&sql).map_err(Error::from)
                })
                .await
            }
        }
    }

    pub async fn query_row<P, F, T>(&self, sql: &str, params: P, map: F) -> Result<T, Error>
    where
        P: IntoParams,
        F: FnOnce(&Row) -> Result<T, Error> + Send,
    {
        let values = params.into_params();
        let row = match self {
            Connection::Pg(pg) => pg.fetch_optional(sql, &values).await?,
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(s) => {
                let conn = Arc::clone(&s.conn);
                let gate = Arc::clone(&s.gate);
                let sql = sql.to_owned();
                let _g = gate.lock_owned().await;
                blocking_sqlite(conn, move |conn| {
                    sqlite::fetch_optional(conn, &sql, &values)
                })
                .await?
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::SqliteTx(conn) => {
                let conn = Arc::clone(conn);
                let sql = sql.to_owned();
                blocking_sqlite(conn, move |conn| {
                    sqlite::fetch_optional(conn, &sql, &values)
                })
                .await?
            }
        };
        let Some(row) = row else {
            return Err(Error::QueryReturnedNoRows);
        };
        map(&row)
    }

    pub fn prepare(&self, sql: &str) -> Result<Statement, Error> {
        Ok(Statement {
            conn: self.clone(),
            sql: sql.to_string(),
        })
    }

    /// Native async transaction. SQLite holds the async gate for the whole
    /// transaction and runs BEGIN/COMMIT/ROLLBACK in the blocking pool on the
    /// same connection; PostgreSQL issues BEGIN/COMMIT/ROLLBACK on its pinned
    /// native connection without blocking any runtime.
    pub async fn with_tx<T, E, F, Fut>(&self, body: F) -> Result<T, E>
    where
        F: FnOnce(Connection) -> Fut,
        Fut: std::future::Future<Output = Result<T, E>>,
        E: From<Error>,
    {
        match self {
            Connection::Pg(_) => {
                self.execute_batch("BEGIN").await.map_err(E::from)?;
                let outcome = body(self.clone()).await;
                match &outcome {
                    Ok(_) => {
                        if let Err(e) = self.execute_batch("COMMIT").await {
                            let _ = self.execute_batch("ROLLBACK").await;
                            return Err(E::from(e));
                        }
                    }
                    Err(_) => {
                        let _ = self.execute_batch("ROLLBACK").await;
                    }
                }
                outcome
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(s) => {
                let gate = Arc::clone(&s.gate);
                let conn = Arc::clone(&s.conn);
                let _guard = gate.lock_owned().await;
                blocking_sqlite(Arc::clone(&conn), |c| {
                    c.execute_batch("BEGIN IMMEDIATE").map_err(Error::from)
                })
                .await
                .map_err(E::from)?;
                let outcome = body(Connection::SqliteTx(conn.clone())).await;
                let commit = outcome.is_ok();
                let end = blocking_sqlite(conn, move |c| {
                    if commit {
                        c.execute_batch("COMMIT")
                    } else {
                        c.execute_batch("ROLLBACK")
                    }
                    .map_err(Error::from)
                })
                .await;
                if outcome.is_ok() {
                    end.map_err(E::from)?;
                }
                outcome
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::SqliteTx(_) => Err(E::from(Error::Sqlite(
                "nested sqlstore transaction is not supported".into(),
            ))),
        }
    }

    #[cfg(feature = "sqlite-tests")]
    pub async fn last_insert_rowid(&self) -> i64 {
        match self {
            Connection::Pg(_) => 0,
            Connection::Sqlite(s) => {
                let conn = Arc::clone(&s.conn);
                let gate = Arc::clone(&s.gate);
                let _g = gate.lock_owned().await;
                blocking_sqlite(conn, |c| Ok(c.last_insert_rowid()))
                    .await
                    .unwrap_or(0)
            }
            Connection::SqliteTx(conn) => {
                let conn = Arc::clone(conn);
                blocking_sqlite(conn, |c| Ok(c.last_insert_rowid()))
                    .await
                    .unwrap_or(0)
            }
        }
    }
}

#[cfg(feature = "sqlite-tests")]
async fn blocking_sqlite<T, F>(conn: Arc<Mutex<rusqlite::Connection>>, f: F) -> Result<T, Error>
where
    F: FnOnce(&rusqlite::Connection) -> Result<T, Error> + Send + 'static,
    T: Send + 'static,
{
    let ran = tokio::task::spawn_blocking(move || {
        let guard = conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&guard)
    })
    .await;
    match ran {
        Ok(result) => result,
        Err(err) => Err(Error::Sqlite(format!("sqlite blocking task failed: {err}"))),
    }
}

impl PgConn {
    async fn execute(&self, sql: &str, values: &[Value]) -> Result<usize, Error> {
        let sql = translate_sql(sql);
        let mut guard = self.conn.lock().await;
        let conn = guard
            .as_mut()
            .ok_or_else(|| Error::Pg("connection closed".into()))?;
        let query = bind_all(&sql, values);
        let done = query.execute(&mut **conn).await.map_err(pg_error)?;
        Ok(done.rows_affected() as usize)
    }

    async fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        let sql = translate_sql(sql);
        let mut guard = self.conn.lock().await;
        let conn = guard
            .as_mut()
            .ok_or_else(|| Error::Pg("connection closed".into()))?;
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&mut **conn)
            .await
            .map(|_| ())
            .map_err(pg_error)
    }

    async fn fetch_optional(&self, sql: &str, values: &[Value]) -> Result<Option<Row>, Error> {
        let sql = translate_sql(sql);
        let mut guard = self.conn.lock().await;
        let conn = guard
            .as_mut()
            .ok_or_else(|| Error::Pg("connection closed".into()))?;
        let query = bind_all(&sql, values);
        let row = query.fetch_optional(&mut **conn).await.map_err(pg_error)?;
        row.as_ref().map(Row::from_pg).transpose()
    }

    async fn fetch_all(&self, sql: &str, values: &[Value]) -> Result<Vec<Row>, Error> {
        let sql = translate_sql(sql);
        let mut guard = self.conn.lock().await;
        let conn = guard
            .as_mut()
            .ok_or_else(|| Error::Pg("connection closed".into()))?;
        let query = bind_all(&sql, values);
        let rows = query.fetch_all(&mut **conn).await.map_err(pg_error)?;
        rows.iter().map(Row::from_pg).collect()
    }
}

fn pg_error(e: sqlx::Error) -> Error {
    if let Some(db) = e.as_database_error() {
        if db.code().as_deref() == Some("23505") {
            return Error::Pg(format!("UNIQUE constraint failed: {}", db.message()));
        }
        return Error::Pg(format!(
            "{} ({})",
            db.message(),
            db.code().as_deref().unwrap_or("db")
        ));
    }
    Error::Pg(e.to_string())
}

fn bind_all<'q>(
    sql: &'q str,
    values: &[Value],
) -> sqlx::query::Query<'q, Postgres, sqlx::postgres::PgArguments> {
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for p in values {
        query = match p {
            Value::Null | Value::NullText => query.bind(Option::<String>::None),
            Value::NullInt => query.bind(Option::<i64>::None),
            Value::NullReal => query.bind(Option::<f64>::None),
            Value::NullBlob => query.bind(Option::<Vec<u8>>::None),
            Value::Text(v) => query.bind(v.clone()),
            Value::Integer(v) => query.bind(*v),
            Value::Real(v) => query.bind(*v),
            Value::Blob(v) => query.bind(v.clone()),
        };
    }
    query
}

pub struct Statement {
    conn: Connection,
    sql: String,
}

impl Statement {
    pub async fn query_map<P, F, T>(
        &mut self,
        params: P,
        map: F,
    ) -> Result<std::vec::IntoIter<Result<T, Error>>, Error>
    where
        P: IntoParams,
        F: FnMut(&Row) -> Result<T, Error> + Send,
    {
        let values = params.into_params();
        let rows = match &self.conn {
            Connection::Pg(pg) => pg.fetch_all(&self.sql, &values).await?,
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(s) => {
                let conn = Arc::clone(&s.conn);
                let gate = Arc::clone(&s.gate);
                let sql = self.sql.clone();
                let _g = gate.lock_owned().await;
                blocking_sqlite(conn, move |conn| sqlite::fetch_all(conn, &sql, &values)).await?
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::SqliteTx(conn) => {
                let conn = Arc::clone(conn);
                let sql = self.sql.clone();
                blocking_sqlite(conn, move |conn| sqlite::fetch_all(conn, &sql, &values)).await?
            }
        };
        let mut map = map;
        let mut out: Vec<Result<T, Error>> = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(map(row));
        }
        Ok(out.into_iter())
    }

    pub async fn query_row<P, F, T>(&mut self, params: P, map: F) -> Result<T, Error>
    where
        P: IntoParams,
        F: FnOnce(&Row) -> Result<T, Error> + Send,
    {
        self.conn.query_row(&self.sql, params, map).await
    }
}

fn pg_sql(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len() + 16);
    let mut chars = sql.chars().peekable();
    let mut next_index = 1usize;
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                out.push(c);
                copy_quoted(&mut chars, '\'', &mut out);
            }
            '"' => {
                out.push(c);
                copy_quoted(&mut chars, '"', &mut out);
            }
            '-' if chars.peek() == Some(&'-') => {
                out.push(c);
                copy_line_comment(&mut chars, &mut out);
            }
            '/' if chars.peek() == Some(&'*') => {
                out.push(c);
                copy_block_comment(&mut chars, &mut out);
            }
            '?' => {
                let mut digits = String::new();
                while let Some(d) = chars.peek().copied().filter(|d| d.is_ascii_digit()) {
                    digits.push(d);
                    chars.next();
                }
                if digits.is_empty() {
                    out.push('$');
                    out.push_str(&next_index.to_string());
                    next_index += 1;
                } else {
                    let parsed = digits.parse::<usize>().unwrap_or(next_index);
                    next_index = next_index.max(parsed + 1);
                    out.push('$');
                    out.push_str(&digits);
                }
            }
            _ => out.push(c),
        }
    }
    rewrite_insert_or_ignore(&out)
}

fn copy_quoted(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    quote: char,
    out: &mut String,
) {
    while let Some(d) = chars.next() {
        out.push(d);
        if d == quote {
            if chars.peek() == Some(&quote) {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            } else {
                break;
            }
        }
    }
}

fn copy_line_comment(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    if let Some(dash) = chars.next() {
        out.push(dash);
    }
    for c in chars.by_ref() {
        out.push(c);
        if c == '\n' {
            break;
        }
    }
}

fn copy_block_comment(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    if let Some(star) = chars.next() {
        out.push(star);
    }
    let mut depth = 1i32;
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '/' && chars.peek() == Some(&'*') {
            if let Some(star) = chars.next() {
                out.push(star);
            }
            depth += 1;
        } else if c == '*' && chars.peek() == Some(&'/') {
            if let Some(slash) = chars.next() {
                out.push(slash);
            }
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
    }
}

fn translate_sql(sql: &str) -> String {
    let converted = pg_sql(sql);
    let trimmed = converted.trim_start();
    const PREFIX: &str = "insert or ignore";
    if trimmed.len() >= PREFIX.len() && trimmed[..PREFIX.len()].eq_ignore_ascii_case(PREFIX) {
        let lead = converted.len() - trimmed.len();
        let mut fixed = String::with_capacity(converted.len() + 24);
        fixed.push_str(&converted[..lead]);
        fixed.push_str("INSERT");
        fixed.push_str(&trimmed[PREFIX.len()..]);
        let lower = fixed.to_ascii_lowercase();
        if lower.contains("on conflict") {
            return fixed;
        }
        let insert_at = fixed
            .to_ascii_uppercase()
            .find("RETURNING")
            .or_else(|| {
                let end = fixed.trim_end().len();
                if fixed[..end].ends_with(';') {
                    Some(end - 1)
                } else {
                    None
                }
            })
            .unwrap_or(fixed.len());
        let mut out = String::with_capacity(fixed.len() + 24);
        out.push_str(&fixed[..insert_at]);
        if !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str("ON CONFLICT DO NOTHING ");
        out.push_str(&fixed[insert_at..]);
        return out;
    }
    converted
}

fn rewrite_insert_or_ignore(sql: &str) -> String {
    sql.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_convert_numbered_and_bare() {
        assert_eq!(pg_sql("SELECT ?1, ?2"), "SELECT $1, $2");
        assert_eq!(pg_sql("SELECT ?, ?"), "SELECT $1, $2");
        assert_eq!(pg_sql("SELECT '?1' AS lit, ?2"), "SELECT '?1' AS lit, $2");
    }

    #[test]
    fn insert_or_ignore_rewrites_to_on_conflict() {
        let out = translate_sql("INSERT OR IGNORE INTO t(a) VALUES(?1)");
        assert!(out.contains("ON CONFLICT DO NOTHING"));
        assert!(out.contains("$1"));
    }
}
