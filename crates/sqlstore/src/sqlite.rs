//! Test-only SQLite backend for the shared execution port.

use rusqlite::types::{ToSqlOutput, ValueRef};
use rusqlite::{Connection as SqliteConnection, Row as SqliteRow};

use crate::{Error, Row, Value};

impl rusqlite::ToSql for Value {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self {
            Value::Null | Value::NullInt | Value::NullText | Value::NullReal | Value::NullBlob => {
                ToSqlOutput::Borrowed(ValueRef::Null)
            }
            Value::Integer(v) => ToSqlOutput::Borrowed(ValueRef::Integer(*v)),
            Value::Real(v) => ToSqlOutput::Borrowed(ValueRef::Real(*v)),
            Value::Text(v) => ToSqlOutput::Borrowed(ValueRef::Text(v.as_bytes())),
            Value::Blob(v) => ToSqlOutput::Borrowed(ValueRef::Blob(v)),
        })
    }
}

pub(crate) fn open_sqlite(path: &std::path::Path) -> Result<crate::Connection, Error> {
    let conn = SqliteConnection::open(path).map_err(Error::from)?;
    Ok(crate::Connection::Sqlite(conn))
}

pub(crate) fn open_sqlite_with_flags(
    path: &std::path::Path,
    read_only: bool,
) -> Result<crate::Connection, Error> {
    let flags = if read_only {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn = SqliteConnection::open_with_flags(
        path,
        flags | rusqlite::OpenFlags::SQLITE_OPEN_URI | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(Error::from)?;
    Ok(crate::Connection::Sqlite(conn))
}

pub(crate) fn open_sqlite_in_memory() -> Result<crate::Connection, Error> {
    let conn = SqliteConnection::open_in_memory().map_err(Error::from)?;
    Ok(crate::Connection::Sqlite(conn))
}

fn as_refs(values: &[Value]) -> Vec<&dyn rusqlite::ToSql> {
    values.iter().map(|v| v as &dyn rusqlite::ToSql).collect()
}

pub(crate) fn execute(
    conn: &SqliteConnection,
    sql: &str,
    values: &[Value],
) -> Result<usize, Error> {
    let refs = as_refs(values);
    conn.execute(sql, refs.as_slice()).map_err(Error::from)
}

pub(crate) fn fetch_all(
    conn: &SqliteConnection,
    sql: &str,
    values: &[Value],
) -> Result<Vec<Row>, Error> {
    let mut stmt = conn.prepare(sql).map_err(Error::from)?;
    let columns: Vec<String> = stmt.column_names().map(str::to_string).collect();
    let refs = as_refs(values);
    let mut rows = stmt.query(refs.as_slice()).map_err(Error::from)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().map_err(Error::from)? {
        out.push(row_from_sqlite(row, &columns)?);
    }
    Ok(out)
}

pub(crate) fn fetch_optional(
    conn: &SqliteConnection,
    sql: &str,
    values: &[Value],
) -> Result<Option<Row>, Error> {
    let mut rows = fetch_all(conn, sql, values)?;
    if rows.is_empty() {
        Ok(None)
    } else {
        Ok(Some(rows.remove(0)))
    }
}

fn row_from_sqlite(row: &SqliteRow<'_>, columns: &[String]) -> Result<Row, Error> {
    let mut values = Vec::new();
    let mut idx = 0usize;
    loop {
        let raw = match row.get_ref(idx) {
            Ok(v) => v,
            Err(rusqlite::Error::InvalidColumnIndex(_)) => break,
            Err(e) => return Err(Error::from(e)),
        };
        values.push(match raw {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(Value::Integer(i)),
            ValueRef::Real(f) => Some(Value::Real(f)),
            ValueRef::Text(b) => Some(Value::Text(String::from_utf8_lossy(b).into_owned())),
            ValueRef::Blob(b) => Some(Value::Blob(b.to_vec())),
        });
        idx += 1;
    }
    Ok(Row {
        values,
        columns: columns.to_vec(),
    })
}
