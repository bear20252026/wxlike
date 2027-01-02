//! 双后端 repo 执行端口：同一份 SQL 在 SQLite 与 PostgreSQL 上执行。
//!
//! 这是 G00-04 PG 线的第一块拼图。旧 repo 的 SQL 是 SQLite 方言（`?N` 占位符、
//! 少量 `INSERT OR IGNORE`），但表结构在 PG 上由 M011+ 的兼容层承接。与其把
//! 353 个函数逐条改写成 sqlx，不如把差异收在一处：
//!
//! * 占位符：PG 侧把 `?N` 转成 `$N`；
//! * `INSERT OR IGNORE`：PG 侧转成 `INSERT ... ON CONFLICT DO NOTHING`；
//! * 参数：`params!` 产出后端中立的 [`Param`]，SQLite 用 `ToSql`，PG 用 `bind`；
//! * 行：[`StorageRow`] 同时包装 SQLite 物化后的 owned 值与 `sqlx::PgRow`，repo
//!   的 `r.get(0)` 不用改。
//!
//! 事务：`Db::with_tx` 是真正的 async 事务——SQLite 在专属 gate 内复用同一连接，
//! PG 原生 sqlx `BEGIN/COMMIT/ROLLBACK` 跑在同一条池连接上。

use rusqlite::params_from_iter;
use rusqlite::types::{ToSqlOutput, ValueRef};
use sqlx::postgres::PgRow;
use sqlx::{Postgres, Row as _, ValueRef as _};

use crate::error::{PlatformError, Result};
use crate::storage::StorageConnection;

/// 一条绑定参数。类型信息要在 PG 上保留，`NULL` 不能一律当文本。
#[derive(Clone, Debug)]
pub enum Param {
    NullText,
    NullInt,
    NullReal,
    NullBlob,
    Text(String),
    Int(i64),
    Real(f64),
    Blob(Vec<u8>),
}

/// 参数集合。`params!` 产出的就是这个。
#[derive(Clone, Debug)]
pub struct Params(Vec<Param>);

impl Params {
    #[must_use]
    pub fn new(values: Vec<Param>) -> Self {
        Self(values)
    }

    pub(crate) fn as_slice(&self) -> &[Param] {
        &self.0
    }
}

/// 值 → 参数。`&T` 由 blanket impl 覆盖，所以 `params![&name]` 也能用。
pub trait ToParam {
    fn to_param(&self) -> Param;

    /// `Option<T>` 的 None 落成哪种 NULL：默认文本，整数需要覆盖。
    fn null_param() -> Param {
        Param::NullText
    }
}

impl<T: ToParam + ?Sized> ToParam for &T {
    fn to_param(&self) -> Param {
        (*self).to_param()
    }
}

impl ToParam for str {
    fn to_param(&self) -> Param {
        Param::Text(self.to_string())
    }
}

impl ToParam for String {
    fn to_param(&self) -> Param {
        Param::Text(self.clone())
    }
}

impl ToParam for i64 {
    fn to_param(&self) -> Param {
        Param::Int(*self)
    }

    fn null_param() -> Param {
        Param::NullInt
    }
}

impl ToParam for i32 {
    fn to_param(&self) -> Param {
        Param::Int(i64::from(*self))
    }

    fn null_param() -> Param {
        Param::NullInt
    }
}

impl ToParam for u64 {
    fn to_param(&self) -> Param {
        // 数据库 BIGINT 为 i64：超界时饱和到 i64::MAX 而非 `as i64` 回绕成负数
        // （负数会让 seq/时间戳的大小比较与排序反转）。正常业务值域远小于此（#635 P2）。
        Param::Int(i64::try_from(*self).unwrap_or(i64::MAX))
    }

    fn null_param() -> Param {
        Param::NullInt
    }
}

impl ToParam for bool {
    fn to_param(&self) -> Param {
        Param::Int(i64::from(*self))
    }

    fn null_param() -> Param {
        Param::NullInt
    }
}

impl ToParam for f64 {
    fn to_param(&self) -> Param {
        Param::Real(*self)
    }

    fn null_param() -> Param {
        Param::NullReal
    }
}

impl ToParam for Vec<u8> {
    fn to_param(&self) -> Param {
        Param::Blob(self.clone())
    }

    fn null_param() -> Param {
        Param::NullBlob
    }
}

impl<T: ToParam> ToParam for Option<T> {
    fn to_param(&self) -> Param {
        match self {
            Some(v) => v.to_param(),
            None => T::null_param(),
        }
    }

    fn null_param() -> Param {
        T::null_param()
    }
}

/// `params![a, b, c]`：后端中立，替代 `rusqlite::params!`。
///
/// #684 3B-2f：宏由 server `relations_mount` 等下游 crate 经
/// `wxlike_platform::storage::params` 复用，因此展开必须走 `storage` 的公开
/// 再导出路径（`port` 本身仍是 `pub(crate)`）。
#[macro_export]
macro_rules! params {
    ($($value:expr),* $(,)?) => {
        $crate::storage::Params::new(vec![
            $($crate::storage::ToParam::to_param(&$value)),*
        ])
    };
}

impl rusqlite::ToSql for Param {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self {
            Param::NullText | Param::NullInt | Param::NullReal | Param::NullBlob => {
                ToSqlOutput::Borrowed(ValueRef::Null)
            }
            Param::Text(v) => ToSqlOutput::Borrowed(ValueRef::Text(v.as_bytes())),
            Param::Int(v) => ToSqlOutput::Borrowed(ValueRef::Integer(*v)),
            Param::Real(v) => ToSqlOutput::Borrowed(ValueRef::Real(*v)),
            Param::Blob(v) => ToSqlOutput::Borrowed(ValueRef::Blob(v)),
        })
    }
}

/// `?N` → `$N`，并把 SQLite 的 `INSERT OR IGNORE` 换成 PG 的冲突忽略。
///
/// 占位符替换是词法感知的：字符串字面量（`'...'`，`''` 转义）、双引号标识符
/// （`"..."`，`""` 转义）、行注释（`--`）与块注释（`/* ... */`，支持嵌套）内的
/// `?N` 原样保留，避免误改字面量/标识符/注释（#635 P1-2）。
fn pg_sql(sql: &str) -> String {
    let converted = convert_placeholders(sql);
    let converted = rewrite_insert_or_ignore(&converted);
    super::pg_upsert::qualify_upsert_self_refs(&converted)
}

/// 复制引号包裹的字符串/标识符正文（含闭合引号）；`quote quote` 视为转义。
/// 调用前起始引号已写入 `out`。
fn copy_quoted_body(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    quote: char,
    out: &mut String,
) {
    while let Some(d) = chars.next() {
        out.push(d);
        if d != quote {
            continue;
        }
        if chars.peek() == Some(&quote) {
            if let Some(escaped) = chars.next() {
                out.push(escaped);
            }
        } else {
            break;
        }
    }
}

/// 复制 PG E 转义字符串正文（`E'...'`，起始 `E'` 已写入 `out`）。
/// 反斜杠转义下一字符（`\'`、`\\`），`''` 双写也是转义；内部 `?N` 原样保留。
fn copy_e_quoted_body(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    while let Some(d) = chars.next() {
        out.push(d);
        if d == '\\' {
            if let Some(escaped) = chars.next() {
                out.push(escaped);
            }
            continue;
        }
        if d == '\'' {
            if chars.peek() == Some(&'\'') {
                if let Some(dup) = chars.next() {
                    out.push(dup);
                }
            } else {
                break;
            }
        }
    }
}

/// 复制美元引号正文（`$tag$...$tag$`，起始 `$tag$` 已写入 `out`），直到闭合标记。
/// 未闭合时把剩余字符原样输出（不 panic、不吞字符）。
fn copy_dollar_body(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    tag: &str,
    out: &mut String,
) {
    let close = format!("${tag}$");
    let mut buf = String::new();
    // 循环体只消费当前字符 `c`、不再触碰 `chars`，用 `for ... by_ref()` 即可，
    // 避免 `while let Some(c) = chars.next()` 触发 while_let_on_iterator。
    for c in chars.by_ref() {
        buf.push(c);
        if buf.ends_with(&close) {
            out.push_str(&buf);
            return;
        }
    }
    out.push_str(&buf);
}

/// 复制行注释正文到换行前（不含换行本身）；起始的第二个 `-` 由本函数消费。
fn copy_line_comment(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    if let Some(dash) = chars.next() {
        out.push(dash);
    }
    while let Some(&d) = chars.peek() {
        if d == '\n' {
            break;
        }
        if let Some(ch) = chars.next() {
            out.push(ch);
        }
    }
}

/// 块注释内部：复制当前字符并维护嵌套深度，返回更新后的深度。
fn advance_block_comment(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    out: &mut String,
    c: char,
    depth: i32,
) -> i32 {
    out.push(c);
    if c == '/' && chars.peek() == Some(&'*') {
        if let Some(star) = chars.next() {
            out.push(star);
        }
        return depth + 1;
    }
    if c == '*' && chars.peek() == Some(&'/') {
        if let Some(slash) = chars.next() {
            out.push(slash);
        }
        return depth - 1;
    }
    depth
}

/// 块注释起始：消费第二个 `*`（起始 `/` 已由调用方写入）。
fn start_block_comment(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    if let Some(star) = chars.next() {
        out.push(star);
    }
}

/// 把 `?N` 占位符的数字部分读出并改写为 `$N`；无数字时保留裸 `?`。
fn convert_placeholder(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    let mut digits = String::new();
    while let Some(d) = chars.peek().copied().filter(char::is_ascii_digit) {
        digits.push(d);
        chars.next();
    }
    if digits.is_empty() {
        out.push('?');
    } else {
        out.push('$');
        out.push_str(&digits);
    }
}

/// 词法感知地把 `?N` 占位符转成 `$N`；非占位符的 `?`（如 PG jsonb 操作符）保留。
fn convert_placeholders(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    let mut block_depth = 0i32;
    while let Some(c) = chars.next() {
        if block_depth > 0 {
            block_depth = advance_block_comment(&mut chars, &mut out, c, block_depth);
            continue;
        }
        match c {
            // E 转义字符串：`E'...'` / `e'...'`，反斜杠转义，内部 `?N` 不转换。
            'E' | 'e' if chars.peek() == Some(&'\'') => {
                out.push(c);
                // 必须消费开引号 `'`：否则 copy_e_quoted_body 会把开引号当正文，
                // 遇下一个引号即误判闭合，导致内部 `?N` 被错误转换（#652 CI）。
                chars.next();
                out.push('\'');
                copy_e_quoted_body(&mut chars, &mut out);
            }
            // 美元引号：`$tag$...$tag$`（含空 tag `$$`）；`$1` 等参数占位符不是引号。
            '$' => {
                let mut probe = String::from("$");
                let mut tag = String::new();
                if let Some(&next) = chars.peek() {
                    if next == '$' {
                        chars.next();
                        probe.push('$');
                        out.push_str(&probe);
                        copy_dollar_body(&mut chars, "", &mut out);
                        continue;
                    }
                    if next.is_ascii_alphabetic() || next == '_' {
                        while let Some(&ch) = chars.peek() {
                            if ch.is_ascii_alphanumeric() || ch == '_' {
                                chars.next();
                                tag.push(ch);
                                probe.push(ch);
                            } else {
                                break;
                            }
                        }
                        if chars.peek() == Some(&'$') {
                            chars.next(); // 消费开引号的收尾 `$`
                            probe.push('$');
                            out.push_str(&probe);
                            copy_dollar_body(&mut chars, &tag, &mut out);
                            continue;
                        }
                    }
                }
                // 非美元引号（`$1` 参数、`$abc` 裸词等）：把探测消费的字符原样放回输出。
                out.push_str(&probe);
            }
            // 单引号字符串：复制到闭合引号，`''` 为转义引号。
            '\'' => {
                out.push(c);
                copy_quoted_body(&mut chars, '\'', &mut out);
            }
            // 双引号标识符：复制到闭合引号，`""` 为转义引号。
            '"' => {
                out.push(c);
                copy_quoted_body(&mut chars, '"', &mut out);
            }
            // 行注释：原样复制到换行（不含换行本身）。
            '-' if chars.peek() == Some(&'-') => {
                out.push(c);
                copy_line_comment(&mut chars, &mut out);
            }
            // 块注释开始：进入嵌套计数。
            '/' if chars.peek() == Some(&'*') => {
                out.push(c);
                start_block_comment(&mut chars, &mut out);
                block_depth = 1;
            }
            '?' => convert_placeholder(&mut chars, &mut out),
            _ => out.push(c),
        }
    }
    out
}

/// 把 SQLite 的 `INSERT OR IGNORE` 前缀（大小写不敏感）改写为 PG 的
/// `INSERT ... ON CONFLICT DO NOTHING`。冲突子句必须位于 `RETURNING` 之前
/// （PG 语法顺序），且不能追加到尾部分号之后（#635 P1-2）。
fn rewrite_insert_or_ignore(sql: &str) -> String {
    let lead = sql.len() - sql.trim_start().len();
    let trimmed = &sql[lead..];
    const PREFIX: &str = "insert or ignore";
    if trimmed.len() < PREFIX.len()
        || !trimmed[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
        || !trimmed[PREFIX.len()..].starts_with(char::is_whitespace)
    {
        return sql.to_string();
    }
    // 用 `INSERT` 替换 `INSERT OR IGNORE`，前缀之后的原文（含空白）保留。
    let mut fixed = String::with_capacity(sql.len() + 24);
    fixed.push_str(&sql[..lead]);
    fixed.push_str("INSERT");
    fixed.push_str(&trimmed[PREFIX.len()..]);

    // 已有 ON CONFLICT（防御性：OR IGNORE 正常不会带）则不重复插入。
    let lower = fixed.to_ascii_lowercase();
    if lower.contains("on conflict") {
        return fixed;
    }

    // 优先插在顶层 RETURNING 前；否则插在尾部分号前；都没有则追加到末尾。
    let insert_at = super::pg_upsert::find_keyword_seq_ci(&fixed, &["RETURNING"])
        .map(|(start, _)| start)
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
    out
}

fn pg_error(e: sqlx::Error) -> PlatformError {
    // 唯一约束冲突（SQLSTATE 23505）是可判别客户端冲突（409），不能一律压成
    // Storage 500 字符串——否则跨端口的唯一冲突在生产侧全部变成 500（#652 MEDIUM 8）。
    // 与 `domain/repo/users/core.rs::pg_error` 同一分类口径。
    if let Some(db) = e.as_database_error() {
        if db.code().as_deref() == Some("23505") {
            return PlatformError::Conflict(format!("postgres unique violation: {e}"));
        }
    }
    PlatformError::Storage(format!("postgres: {e}"))
}

fn bind_all<'q>(
    sql: &'q str,
    params: &[Param],
) -> sqlx::query::Query<'q, Postgres, sqlx::postgres::PgArguments> {
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for p in params {
        query = match p {
            Param::NullText => query.bind(Option::<String>::None),
            Param::NullInt => query.bind(Option::<i64>::None),
            Param::NullReal => query.bind(Option::<f64>::None),
            Param::NullBlob => query.bind(Option::<Vec<u8>>::None),
            Param::Text(v) => query.bind(v.clone()),
            Param::Int(v) => query.bind(*v),
            Param::Real(v) => query.bind(*v),
            Param::Blob(v) => query.bind(v.clone()),
        };
    }
    query
}

/// SQLite 物化后的一行值（owned，可跨线程回 async 线程）。
#[derive(Clone, Debug)]
pub enum SqliteValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

pub(crate) fn sqlite_value(v: ValueRef<'_>) -> SqliteValue {
    match v {
        ValueRef::Null => SqliteValue::Null,
        ValueRef::Integer(i) => SqliteValue::Integer(i),
        ValueRef::Real(f) => SqliteValue::Real(f),
        ValueRef::Text(t) => SqliteValue::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => SqliteValue::Blob(b.to_vec()),
    }
}

/// 物化后的一行：SQLite 列值已复制成 owned；PG 持有取回的 `PgRow`。
pub enum OwnedRow {
    Sqlite(Vec<SqliteValue>),
    Pg(PgRow),
}

/// 一行。SQLite 与 PG 的行都包在这里，`get` 的位置参数语义一致。
pub struct StorageRow(OwnedRow);

impl StorageRow {
    fn pg(row: PgRow) -> Self {
        Self(OwnedRow::Pg(row))
    }

    /// 按列序号取值。签名保留 `get::<_, T>(i)` 的两个泛型，repo 不用改。
    pub fn get<I: RowIndex, T: FromStorage>(&self, idx: I) -> Result<T> {
        T::from_row(self, idx.position())
    }

    /// 按**目标列的实际类型**取值并转成 JSON（导出面用）。
    pub fn json_value(&self, idx: usize) -> Result<serde_json::Value> {
        match &self.0 {
            OwnedRow::Sqlite(values) => sqlite_json_value(values, idx),
            OwnedRow::Pg(row) => pg_json_value(row, idx),
        }
    }
}

fn sqlite_json_value(values: &[SqliteValue], idx: usize) -> Result<serde_json::Value> {
    let Some(v) = values.get(idx) else {
        return Err(PlatformError::Storage(
            "sqlite row column out of range".into(),
        ));
    };
    Ok(match v {
        SqliteValue::Null => serde_json::Value::Null,
        SqliteValue::Integer(i) => serde_json::json!(i),
        SqliteValue::Real(f) => serde_json::json!(f),
        SqliteValue::Text(s) => serde_json::json!(s),
        SqliteValue::Blob(b) => serde_json::json!({ "binary_bytes": b.len() }),
    })
}

fn pg_json_value(row: &PgRow, idx: usize) -> Result<serde_json::Value> {
    use sqlx::{Column as _, TypeInfo};
    if row.try_get_raw(idx).map_err(pg_error)?.is_null() {
        return Ok(serde_json::Value::Null);
    }
    let name = row.columns()[idx].type_info().name();
    Ok(match name {
        "BOOL" => serde_json::json!(row.try_get::<bool, _>(idx).map_err(pg_error)?),
        "INT2" => serde_json::json!(row.try_get::<i16, _>(idx).map_err(pg_error)?),
        "INT4" => serde_json::json!(row.try_get::<i32, _>(idx).map_err(pg_error)?),
        "INT8" => serde_json::json!(row.try_get::<i64, _>(idx).map_err(pg_error)?),
        "FLOAT4" => serde_json::json!(row.try_get::<f32, _>(idx).map_err(pg_error)?),
        "FLOAT8" | "NUMERIC" => {
            serde_json::json!(row.try_get::<f64, _>(idx).map_err(pg_error)?)
        }
        "BYTEA" => {
            let bytes = row.try_get::<Vec<u8>, _>(idx).map_err(pg_error)?;
            serde_json::json!({ "binary_bytes": bytes.len() })
        }
        _ => serde_json::json!(row.try_get::<String, _>(idx).map_err(pg_error)?),
    })
}

/// 列序号。只支持位置：旧 repo 的 `r.get(0)` 全是位置取值。
pub trait RowIndex {
    fn position(&self) -> usize;
}

impl RowIndex for usize {
    fn position(&self) -> usize {
        *self
    }
}

impl RowIndex for i32 {
    fn position(&self) -> usize {
        *self as usize
    }
}

fn sqlite_type_err() -> PlatformError {
    PlatformError::Storage("sqlite column type mismatch".into())
}

fn sqlite_int(values: &[SqliteValue], idx: usize) -> Result<i64> {
    match values.get(idx) {
        Some(SqliteValue::Integer(i)) => Ok(*i),
        Some(SqliteValue::Null) => Err(sqlite_type_err()),
        _ => Err(sqlite_type_err()),
    }
}

/// 行 → 值。PG 的 INT4/INT8 都归到 i64，避免调用点关心 PG 的整数宽度。
pub trait FromStorage: Sized {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self>;
}

impl FromStorage for String {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        match &row.0 {
            OwnedRow::Sqlite(values) => match values.get(idx) {
                Some(SqliteValue::Text(v)) => Ok(v.clone()),
                _ => Err(sqlite_type_err()),
            },
            OwnedRow::Pg(r) => r.try_get(idx).map_err(pg_error),
        }
    }
}

impl FromStorage for i64 {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        match &row.0 {
            OwnedRow::Sqlite(values) => sqlite_int(values, idx),
            OwnedRow::Pg(r) => r
                .try_get::<i64, _>(idx)
                .or_else(|_| r.try_get::<i32, _>(idx).map(i64::from))
                .map_err(pg_error),
        }
    }
}

impl FromStorage for i32 {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        i64::from_row(row, idx).map(|v| v as i32)
    }
}

impl FromStorage for u64 {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        // 库内 seq/时间戳均非负；负异常值按 0 处理，避免 `as u64` 回绕成巨大值（#635 P2）。
        i64::from_row(row, idx).map(|v| v.max(0) as u64)
    }
}

impl FromStorage for bool {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        match &row.0 {
            OwnedRow::Sqlite(values) => Ok(sqlite_int(values, idx)? != 0),
            OwnedRow::Pg(r) => r
                .try_get::<bool, _>(idx)
                .or_else(|_| r.try_get::<i64, _>(idx).map(|v| v != 0))
                .map_err(pg_error),
        }
    }
}

impl FromStorage for f64 {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        match &row.0 {
            OwnedRow::Sqlite(values) => match values.get(idx) {
                Some(SqliteValue::Real(f)) => Ok(*f),
                Some(SqliteValue::Integer(i)) => Ok(*i as f64),
                _ => Err(sqlite_type_err()),
            },
            OwnedRow::Pg(r) => r.try_get(idx).map_err(pg_error),
        }
    }
}

impl FromStorage for Vec<u8> {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        match &row.0 {
            OwnedRow::Sqlite(values) => match values.get(idx) {
                Some(SqliteValue::Blob(b)) => Ok(b.clone()),
                _ => Err(sqlite_type_err()),
            },
            OwnedRow::Pg(r) => r.try_get(idx).map_err(pg_error),
        }
    }
}

impl<T: FromStorage> FromStorage for Option<T> {
    fn from_row(row: &StorageRow, idx: usize) -> Result<Self> {
        let is_null = match &row.0 {
            OwnedRow::Sqlite(values) => matches!(values.get(idx), Some(SqliteValue::Null)),
            OwnedRow::Pg(r) => r.try_get_raw(idx).map_err(pg_error)?.is_null(),
        };
        if is_null {
            Ok(None)
        } else {
            T::from_row(row, idx).map(Some)
        }
    }
}

/// `query_row` 没有命中时用 `NotFound` 表达；`.await.optional()` 把它折成 `None`。
pub trait OptionalExt<T> {
    fn optional(self) -> Result<Option<T>>;
}

impl<T> OptionalExt<T> for Result<T> {
    fn optional(self) -> Result<Option<T>> {
        match self {
            Ok(v) => Ok(Some(v)),
            Err(PlatformError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// 预编译语句的替代物。SQLite 每次调用重新 prepare；PG 直接执行。
///
/// 持有 [`StorageConnection`] 的 owned 克隆，可跨 `.await` 移动（future Send）。
pub struct StorageStatement {
    conn: StorageConnection,
    sql: String,
}

impl StorageStatement {
    pub(crate) fn new(conn: StorageConnection, sql: String) -> Self {
        Self { conn, sql }
    }

    pub async fn query_map<T, F>(
        &self,
        params: Params,
        mut map: F,
    ) -> Result<std::vec::IntoIter<Result<T>>>
    where
        F: FnMut(&StorageRow) -> Result<T>,
    {
        match &self.conn {
            StorageConnection::Sqlite { conn, gate } => {
                let owned = crate::storage::sqlite_blocking_rows(
                    conn.clone(),
                    Some(gate.clone()),
                    self.sql.clone(),
                    params,
                )
                .await?;
                let out: Vec<Result<T>> =
                    owned.into_iter().map(|row| map(&StorageRow(row))).collect();
                Ok(out.into_iter())
            }
            StorageConnection::SqliteTx { conn } => {
                let owned = crate::storage::sqlite_blocking_rows(
                    conn.clone(),
                    None,
                    self.sql.clone(),
                    params,
                )
                .await?;
                let out: Vec<Result<T>> =
                    owned.into_iter().map(|row| map(&StorageRow(row))).collect();
                Ok(out.into_iter())
            }
            StorageConnection::Postgres(pool) => {
                let sql = pg_sql(&self.sql);
                let query = bind_all(&sql, params.as_slice());
                let rows = query.fetch_all(pool.pool()).await.map_err(pg_error)?;
                let out: Vec<Result<T>> = rows
                    .into_iter()
                    .map(|row| map(&StorageRow::pg(row)))
                    .collect();
                Ok(out.into_iter())
            }
            StorageConnection::PostgresTx { conn } => {
                let mut guard = conn.lock().await;
                let sql = pg_sql(&self.sql);
                let query = bind_all(&sql, params.as_slice());
                let rows = query.fetch_all(&mut **guard).await.map_err(pg_error)?;
                let out: Vec<Result<T>> = rows
                    .into_iter()
                    .map(|row| map(&StorageRow::pg(row)))
                    .collect();
                Ok(out.into_iter())
            }
        }
    }
}

impl StorageConnection {
    /// 当前后端方言：同一份端口 SQL 遇到表名/列名差异时据此分派。
    pub fn dialect(&self) -> crate::storage::StorageDialect {
        match self {
            Self::Sqlite { .. } | Self::SqliteTx { .. } => crate::storage::StorageDialect::Sqlite,
            Self::Postgres(_) | Self::PostgresTx { .. } => crate::storage::StorageDialect::Postgres,
        }
    }

    pub async fn execute(&self, sql: &str, params: Params) -> Result<usize> {
        match self {
            Self::Sqlite { conn, gate } => {
                let sql = sql.to_string();
                crate::storage::sqlite_blocking(conn.clone(), Some(gate.clone()), move |c| {
                    c.execute(&sql, params_from_iter(params.as_slice().iter()))
                        .map_err(PlatformError::from)
                })
                .await
            }
            Self::SqliteTx { conn } => {
                let sql = sql.to_string();
                crate::storage::sqlite_blocking(conn.clone(), None, move |c| {
                    c.execute(&sql, params_from_iter(params.as_slice().iter()))
                        .map_err(PlatformError::from)
                })
                .await
            }
            Self::Postgres(pool) => {
                let sql = pg_sql(sql);
                let query = bind_all(&sql, params.as_slice());
                let done = query.execute(pool.pool()).await.map_err(pg_error)?;
                Ok(done.rows_affected() as usize)
            }
            Self::PostgresTx { conn } => {
                let mut guard = conn.lock().await;
                let sql = pg_sql(sql);
                let query = bind_all(&sql, params.as_slice());
                let done = query.execute(&mut **guard).await.map_err(pg_error)?;
                Ok(done.rows_affected() as usize)
            }
        }
    }

    /// 组合方法：SQLite 在单次 gate + blocking 任务内完成 INSERT 并取回自增主键，
    /// 避免两次取 gate 之间被插队；PG 由调用方在 SQL 里带 `RETURNING`。
    pub(crate) async fn execute_last_rowid(&self, sql: &str, params: Params) -> Result<i64> {
        match self {
            Self::Sqlite { conn, gate } => {
                let sql = sql.to_string();
                crate::storage::sqlite_blocking(conn.clone(), Some(gate.clone()), move |c| {
                    c.execute(&sql, params_from_iter(params.as_slice().iter()))
                        .map_err(PlatformError::from)?;
                    Ok(c.last_insert_rowid())
                })
                .await
            }
            Self::SqliteTx { conn } => {
                let sql = sql.to_string();
                crate::storage::sqlite_blocking(conn.clone(), None, move |c| {
                    c.execute(&sql, params_from_iter(params.as_slice().iter()))
                        .map_err(PlatformError::from)?;
                    Ok(c.last_insert_rowid())
                })
                .await
            }
            Self::Postgres(_) | Self::PostgresTx { .. } => Err(PlatformError::Storage(
                "execute_last_rowid 只用于 SQLite；PG 请走 RETURNING".into(),
            )),
        }
    }

    pub async fn query_row<T, F>(&self, sql: &str, params: Params, map: F) -> Result<T>
    where
        F: FnOnce(&StorageRow) -> Result<T>,
    {
        let owned = match self {
            Self::Sqlite { conn, gate } => {
                crate::storage::sqlite_query_row(
                    conn.clone(),
                    Some(gate.clone()),
                    sql.to_string(),
                    params,
                )
                .await?
            }
            Self::SqliteTx { conn } => {
                crate::storage::sqlite_query_row(conn.clone(), None, sql.to_string(), params)
                    .await?
            }
            Self::Postgres(pool) => {
                let sql = pg_sql(sql);
                let query = bind_all(&sql, params.as_slice());
                let row = query.fetch_optional(pool.pool()).await.map_err(pg_error)?;
                let Some(row) = row else {
                    return Err(PlatformError::NotFound);
                };
                OwnedRow::Pg(row)
            }
            Self::PostgresTx { conn } => {
                let mut guard = conn.lock().await;
                let sql = pg_sql(sql);
                let query = bind_all(&sql, params.as_slice());
                let row = query.fetch_optional(&mut **guard).await.map_err(pg_error)?;
                let Some(row) = row else {
                    return Err(PlatformError::NotFound);
                };
                OwnedRow::Pg(row)
            }
        };
        map(&StorageRow(owned))
    }

    pub fn prepare(&self, sql: &str) -> Result<StorageStatement> {
        Ok(StorageStatement::new(self.clone(), sql.to_string()))
    }
}

#[cfg(test)]
mod pg_sql_tests {
    use super::{pg_sql, Param, ToParam};

    #[tokio::test]
    async fn upsert_self_increment_is_qualified_for_pg() {
        let sql = "INSERT INTO identity_qr_create_counter(key, bucket_start, count, expires_at) \
                   VALUES(?1, ?2, 1, ?3) \
                   ON CONFLICT(key, bucket_start) DO UPDATE SET \
                   count = count + 1, expires_at = excluded.expires_at \
                   RETURNING count";
        let out = pg_sql(sql);
        assert!(
            out.contains("count = identity_qr_create_counter.count + 1"),
            "{}",
            out
        );
        assert!(out.contains("expires_at = excluded.expires_at"), "{}", out);
        assert!(out.contains("$1") && out.contains("$2") && out.contains("$3"));
        assert!(!out.contains('?'));
    }

    #[tokio::test]
    async fn upsert_other_self_increment_qualified() {
        let sql = "INSERT INTO identity_retry(bucket, attempts) VALUES(?1, 1) \
                   ON CONFLICT(bucket) DO UPDATE SET attempts = attempts + 1, updated_at = ?2";
        let out = pg_sql(sql);
        assert!(
            out.contains("attempts = identity_retry.attempts + 1"),
            "{}",
            out
        );
        assert!(out.contains("updated_at = $2"));
    }

    #[tokio::test]
    async fn excluded_qualified_assignments_untouched() {
        let sql = "INSERT INTO identity_pref(seq, user_id) VALUES(?1, ?2) \
                   ON CONFLICT(user_id, key) DO UPDATE SET \
                   seq = excluded.seq, value = excluded.value";
        let out = pg_sql(sql);
        assert!(out.contains("seq = excluded.seq"));
        assert!(out.contains("value = excluded.value"));
        assert!(!out.contains("identity_pref.seq"));
    }

    #[tokio::test]
    async fn plain_update_without_conflict_unchanged() {
        let sql = "UPDATE identity_challenge SET attempts = attempts + 1 WHERE id = ?1";
        let out = pg_sql(sql);
        assert_eq!(
            out,
            "UPDATE identity_challenge SET attempts = attempts + 1 WHERE id = $1"
        );
    }

    #[tokio::test]
    async fn insert_or_ignore_still_maps_to_do_nothing() {
        let sql = "INSERT OR IGNORE INTO identity_session_meta(id) VALUES(?1)";
        let out = pg_sql(sql);
        assert!(out.contains("ON CONFLICT DO NOTHING"));
        assert!(out.contains("$1"));
    }

    #[tokio::test]
    async fn placeholders_inside_string_literal_are_untouched() {
        let sql = "SELECT '?1' AS note, ?2 AS id";
        let out = pg_sql(sql);
        assert!(out.contains("'?1'"), "{out}");
        assert!(out.contains("$2"), "{out}");
        assert!(!out.contains("'$1'"), "{out}");
    }

    #[tokio::test]
    async fn placeholders_inside_comments_are_untouched() {
        let sql = "SELECT ?1 -- ?2\nFROM t /* ?3 */ WHERE id = ?4";
        let out = pg_sql(sql);
        assert!(out.contains("$1"), "{out}");
        assert!(out.contains("-- ?2"), "{out}");
        assert!(out.contains("/* ?3 */"), "{out}");
        assert!(out.contains("$4"), "{out}");
    }

    #[tokio::test]
    async fn insert_or_ignore_lowercase_places_conflict_before_returning() {
        let sql = "insert or ignore into t(a) values(?1) returning id";
        let out = pg_sql(sql);
        let upper = out.to_ascii_uppercase();
        let conflict = upper
            .find("ON CONFLICT DO NOTHING")
            .expect("conflict clause");
        let returning = upper.find("RETURNING").expect("returning clause");
        assert!(
            conflict < returning,
            "conflict must precede RETURNING: {out}"
        );
        assert!(out.contains("$1"), "{out}");
    }

    #[tokio::test]
    async fn insert_or_ignore_with_trailing_semicolon_inserts_before_it() {
        let sql = "INSERT OR IGNORE INTO t(a) VALUES(?1);";
        let out = pg_sql(sql);
        let conflict = out.find("ON CONFLICT DO NOTHING").expect("conflict clause");
        let semi = out.rfind(';').expect("semicolon");
        assert!(conflict < semi, "conflict must precede semicolon: {out}");
        assert!(out.trim_end().ends_with(';'), "{out}");
    }

    #[tokio::test]
    async fn option_real_and_blob_nulls_are_typed() {
        assert!(matches!(
            <Option<f64> as ToParam>::null_param(),
            Param::NullReal
        ));
        assert!(matches!(
            <Option<Vec<u8>> as ToParam>::null_param(),
            Param::NullBlob
        ));
        assert!(matches!(
            <Option<String> as ToParam>::null_param(),
            Param::NullText
        ));
        assert!(matches!(
            <Option<i64> as ToParam>::null_param(),
            Param::NullInt
        ));
    }

    #[tokio::test]
    async fn placeholders_inside_dollar_quoted_strings_are_untouched() {
        let sql = "SELECT $$?1$$ AS a, $tag$?2$tag$ AS b, $x1$?3$x1$ AS c, ?4 AS id";
        let out = pg_sql(sql);
        assert!(out.contains("$$?1$$"), "{out}");
        assert!(out.contains("$tag$?2$tag$"), "{out}");
        assert!(out.contains("$x1$?3$x1$"), "{out}");
        assert!(out.contains("$4"), "{out}");
        assert!(!out.contains("$$$1"), "{out}");
    }

    #[tokio::test]
    async fn placeholders_inside_e_escaped_string_are_untouched() {
        let sql = "SELECT E'?1 \\'?2' AS note, ?3 AS id";
        let out = pg_sql(sql);
        assert!(out.contains("E'?1 \\'?2'"), "{out}");
        assert!(out.contains("$3"), "{out}");
        assert!(!out.contains("E'$1"), "{out}");
    }

    #[tokio::test]
    async fn pg_parameter_dollar_number_is_not_treated_as_quote() {
        let sql = "SELECT $1 AS id, $$x$$ AS lit";
        let out = pg_sql(sql);
        assert!(out.contains("$1 AS id"), "{out}");
        assert!(out.contains("$$x$$"), "{out}");
    }

    #[tokio::test]
    async fn upsert_rewrite_runs_after_dollar_and_e_literals() {
        // 美元引号/E 串内的 ?N 不转换，且 upsert 自引用重写不得改写字符串内部。
        let sql = "INSERT INTO t(id, note) VALUES(?1, $$a ?2 b$$) \
                   ON CONFLICT (id) DO UPDATE SET note = note || E'?3' RETURNING id";
        let out = pg_sql(sql);
        assert!(out.contains("$1"), "{out}");
        assert!(out.contains("$$a ?2 b$$"), "{out}");
        assert!(out.contains("E'?3'"), "{out}");
        assert!(out.contains("SET note = t.note || E'?3'"), "{out}");
        assert!(out.contains("RETURNING id"), "{out}");
    }
}
