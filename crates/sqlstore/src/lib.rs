//! Parameterized SQL execution port shared by transitional feature crates.
//!
//! Production paths use a pinned connection from the process-wide
//! [`wxlike_platform::storage::PostgresPool`] and native `sqlx::PgPool`; the
//! optional `sqlite-tests` feature keeps the existing in-memory/file SQLite
//! fixtures executable in unit/integration tests without making SQLite the
//! production backend.

use std::fmt;
use std::sync::Mutex;

use sqlx::pool::PoolConnection;
use sqlx::{PgConnection, Postgres};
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

pub struct PgConn {
    pool: PostgresPool,
    conn: Mutex<Option<PoolConnection<Postgres>>>,
}

pub enum Connection {
    Pg(PgConn),
    #[cfg(feature = "sqlite-tests")]
    Sqlite(rusqlite::Connection),
}

impl Connection {
    pub fn is_postgres(&self) -> bool {
        matches!(self, Connection::Pg(_))
    }

    pub fn from_postgres_pool_read_only(
        pool: PostgresPool,
        schema: Option<&str>,
    ) -> Result<Self, Error> {
        let pool_for_acquire = pool.clone();
        let mut conn = pool
            .shared()
            .block_on(async move { pool_for_acquire.pool().acquire().await })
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
        for sql in [
            format!("SET search_path TO {search_path}"),
            "SET default_transaction_read_only = on".to_string(),
        ] {
            pool.shared()
                .block_on(sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&mut *conn))
                .map_err(|e| Error::Pg(e.to_string()))?;
        }
        Ok(Self::Pg(PgConn {
            pool,
            conn: Mutex::new(Some(conn)),
        }))
    }

    pub fn pragma_update<V: ToSql>(
        &self,
        _schema: Option<&str>,
        pragma: &str,
        value: V,
    ) -> Result<(), Error> {
        match self {
            Connection::Pg(_) => {
                if pragma.eq_ignore_ascii_case("query_only")
                    && matches!(value.to_sql(), Value::Text(ref s) if s.eq_ignore_ascii_case("on"))
                {
                    self.execute_batch("SET default_transaction_read_only = on")?;
                }
                Ok(())
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(conn) => {
                let v = match value.to_sql() {
                    Value::Text(s) => s,
                    Value::Integer(i) => i.to_string(),
                    Value::Real(f) => f.to_string(),
                    _ => String::new(),
                };
                conn.pragma_update(_schema, pragma, v).map_err(Error::from)
            }
        }
    }

    #[cfg(feature = "sqlite-tests")]
    pub fn open(path: &std::path::Path) -> Result<Self, Error> {
        sqlite::open_sqlite(path)
    }

    #[cfg(not(feature = "sqlite-tests"))]
    pub fn open(_path: &std::path::Path) -> Result<Self, Error> {
        Err(Error::Sqlite(
            "SQLite backend disabled in this build; use from_postgres_pool".into(),
        ))
    }

    #[cfg(feature = "sqlite-tests")]
    pub fn open_in_memory() -> Result<Self, Error> {
        sqlite::open_sqlite_in_memory()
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
            sqlite::open_sqlite_with_flags(path, true)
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
            sqlite::open_sqlite_with_flags(path, false)
        }
        #[cfg(not(feature = "sqlite-tests"))]
        {
            let _ = path;
            Err(Error::Sqlite(
                "SQLite backend disabled in this build; use from_postgres_pool".into(),
            ))
        }
    }

    pub fn from_postgres_pool(pool: PostgresPool, schema: Option<&str>) -> Result<Self, Error> {
        let pool_for_acquire = pool.clone();
        let mut conn = pool
            .shared()
            .block_on(async move { pool_for_acquire.pool().acquire().await })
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
        pool.shared()
            .block_on(
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "SET search_path TO {search_path}"
                )))
                .execute(&mut *conn),
            )
            .map_err(|e| Error::Pg(e.to_string()))?;
        Ok(Self::Pg(PgConn {
            pool,
            conn: Mutex::new(Some(conn)),
        }))
    }

    #[cfg(feature = "sqlite-tests")]
    pub fn open_sqlite(path: &std::path::Path) -> Result<Self, Error> {
        sqlite::open_sqlite(path)
    }

    #[cfg(feature = "sqlite-tests")]
    pub fn open_sqlite_in_memory() -> Result<Self, Error> {
        sqlite::open_sqlite_in_memory()
    }

    pub fn execute<P: IntoParams>(&self, sql: &str, params: P) -> Result<usize, Error> {
        let values = params.into_params();
        match self {
            Connection::Pg(pg) => pg.execute(sql, &values),
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(conn) => sqlite::execute(conn, sql, &values),
        }
    }

    pub fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        match self {
            Connection::Pg(pg) => pg.execute_batch(sql),
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(conn) => conn.execute_batch(sql).map_err(Error::from),
        }
    }

    pub fn query_row<P, F, T>(&self, sql: &str, params: P, map: F) -> Result<T, Error>
    where
        P: IntoParams,
        F: FnOnce(&Row) -> Result<T, Error>,
    {
        let values = params.into_params();
        let row = match self {
            Connection::Pg(pg) => pg.fetch_optional(sql, &values)?,
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(conn) => sqlite::fetch_optional(conn, sql, &values)?,
        };
        let Some(row) = row else {
            return Err(Error::QueryReturnedNoRows);
        };
        map(&row)
    }

    pub fn prepare(&self, sql: &str) -> Result<Statement<'_>, Error> {
        Ok(Statement {
            conn: self,
            sql: sql.to_string(),
        })
    }

    pub fn transaction(&self) -> Result<Transaction<'_>, Error> {
        self.transaction_with_behavior(TransactionBehavior::Immediate)
    }

    pub fn transaction_with_behavior(
        &self,
        _behavior: TransactionBehavior,
    ) -> Result<Transaction<'_>, Error> {
        // PG 下写路径依赖唯一约束/ON CONFLICT/条件更新保证幂等；IMMEDIATE 在 PG
        // 中无对应语义，忽略 `_behavior`。多副本时 READ COMMITTED 的串行化由
        // 这些冲突守卫承担，而非 BEGIN IMMEDIATE。
        self.execute_batch("BEGIN")?;
        Ok(Transaction {
            conn: self,
            open: std::cell::Cell::new(true),
        })
    }

    pub fn unchecked_transaction(&self) -> Result<Transaction<'_>, Error> {
        self.transaction()
    }

    pub fn last_insert_rowid(&self) -> i64 {
        match self {
            Connection::Pg(_) => 0,
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(conn) => conn.last_insert_rowid(),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        match self {
            Connection::Pg(pg) => {
                let conn = pg.conn.lock().ok().and_then(|mut g| g.take());
                if let Some(conn) = conn {
                    pg.pool.shared().block_on(async move { drop(conn) });
                }
            }
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(_) => {}
        }
    }
}

impl PgConn {
    fn with_conn<T>(
        &self,
        f: impl FnOnce(&mut PgConnection) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut guard = self.conn.lock().map_err(|_| Error::Poisoned)?;
        let conn = guard
            .as_mut()
            .ok_or_else(|| Error::Pg("connection closed".into()))?;
        f(conn)
    }

    fn execute(&self, sql: &str, values: &[Value]) -> Result<usize, Error> {
        let sql = translate_sql(sql);
        self.with_conn(|conn| {
            let query = bind_all(&sql, values);
            let done = self
                .pool
                .shared()
                .block_on(query.execute(&mut *conn))
                .map_err(pg_error)?;
            Ok(done.rows_affected() as usize)
        })
    }

    fn execute_batch(&self, sql: &str) -> Result<(), Error> {
        let sql = translate_sql(sql);
        self.with_conn(|conn| {
            self.pool
                .shared()
                .block_on(sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&mut *conn))
                .map(|_| ())
                .map_err(pg_error)
        })
    }

    fn fetch_optional(&self, sql: &str, values: &[Value]) -> Result<Option<Row>, Error> {
        let sql = translate_sql(sql);
        self.with_conn(|conn| {
            let query = bind_all(&sql, values);
            let row = self
                .pool
                .shared()
                .block_on(query.fetch_optional(&mut *conn))
                .map_err(pg_error)?;
            row.as_ref().map(Row::from_pg).transpose()
        })
    }

    fn fetch_all(&self, sql: &str, values: &[Value]) -> Result<Vec<Row>, Error> {
        let sql = translate_sql(sql);
        self.with_conn(|conn| {
            let query = bind_all(&sql, values);
            let rows = self
                .pool
                .shared()
                .block_on(query.fetch_all(&mut *conn))
                .map_err(pg_error)?;
            rows.iter().map(Row::from_pg).collect()
        })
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

pub struct Statement<'a> {
    conn: &'a Connection,
    sql: String,
}

impl Statement<'_> {
    pub fn query_map<P, F, T>(
        &mut self,
        params: P,
        map: F,
    ) -> Result<std::vec::IntoIter<Result<T, Error>>, Error>
    where
        P: IntoParams,
        F: FnMut(&Row) -> Result<T, Error>,
    {
        let values = params.into_params();
        let rows = match self.conn {
            Connection::Pg(pg) => pg.fetch_all(&self.sql, &values)?,
            #[cfg(feature = "sqlite-tests")]
            Connection::Sqlite(conn) => sqlite::fetch_all(conn, &self.sql, &values)?,
        };
        let mut map = map;
        let mut out: Vec<Result<T, Error>> = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(map(row));
        }
        Ok(out.into_iter())
    }

    pub fn query_row<P, F, T>(&mut self, params: P, map: F) -> Result<T, Error>
    where
        P: IntoParams,
        F: FnOnce(&Row) -> Result<T, Error>,
    {
        self.conn.query_row(&self.sql, params, map)
    }
}

pub struct Transaction<'a> {
    conn: &'a Connection,
    open: std::cell::Cell<bool>,
}

impl Transaction<'_> {
    pub fn commit(self) -> Result<(), Error> {
        self.open.set(false);
        self.conn.execute_batch("COMMIT")
    }

    pub fn rollback(self) -> Result<(), Error> {
        self.open.set(false);
        self.conn.execute_batch("ROLLBACK")
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if self.open.get() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

impl std::ops::Deref for Transaction<'_> {
    type Target = Connection;
    fn deref(&self) -> &Self::Target {
        self.conn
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
