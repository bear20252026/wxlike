//! PG 方言翻译：`ON CONFLICT DO UPDATE SET` 裸自引用列的歧义限定。
//!
//! PostgreSQL 严格模式下，`DO UPDATE SET col = col + 1` 的 RHS 裸 `col` 会同时
//! 命中目标表与 `EXCLUDED` 而报 “column reference is ambiguous”；本模块把这类
//! 裸自引用限定为 `目标表.col`（指向冲突前旧行），使 PG 行为与 SQLite 解析为
//! 冲突前旧行的自增语义对齐。
//!
//! 纯字符串改写、不依赖 sqlx，作为 PG SQL 改写的独立模块由 `port.rs` 的 `pg_sql` 调用。

/// PG 严格模式下，`ON CONFLICT ... DO UPDATE SET col = col + 1` 中 RHS 的裸
/// `col` 同时命中目标表与 `EXCLUDED`，会报 “column reference is ambiguous”；
/// SQLite 把裸自引用解析为冲突前的旧行。这里在 PG 翻译层把 SET 赋值 RHS 中与左值
/// 同名、且未被 `.` 限定的列引用补成 `目标表.col`（指向冲突前旧行），语义与 SQLite
/// 对齐。已用 `excluded.col` / `table.col` 限定的引用保持不动；无 `DO UPDATE SET`
/// 的语句原样返回。
pub(super) fn qualify_upsert_self_refs(sql: &str) -> String {
    let Some(table) = extract_insert_table(sql) else {
        return sql.to_string();
    };
    let Some((_set_kw_start, set_start)) = find_keyword_seq_ci(sql, &["DO", "UPDATE", "SET"])
    else {
        return sql.to_string();
    };
    let set_end = find_set_clause_end(sql, set_start);
    let prefix = &sql[..set_start];
    let set_body = &sql[set_start..set_end];
    let suffix = &sql[set_end..];

    let mut out = String::with_capacity(sql.len() + table.len() * 2);
    out.push_str(prefix);
    out.push(' ');
    for (idx, assignment) in split_top_level_commas(set_body).iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&qualify_assignment(assignment, table));
    }
    if !suffix.is_empty() {
        out.push(' ');
        out.push_str(suffix);
    }
    out
}

/// 从 `INSERT INTO <table>` 提取目标表标识。
///
/// 保留 schema 限定与引号原文：`"schema"."table"`、`schema.table`、`"my table"` 都
/// 原样返回（含引号），供 [`qualify_rhs`] 拼成 `"schema"."table".col`。旧实现用
/// `trim_matches('"')` 会把 `"schema"."table"` 截成 `schema"."table`（#652 HIGH 7）。
/// 读到顶层空白或 `(` 为止；双引号内的空白/`(` 不截断，`""` 视为转义引号。
fn extract_insert_table(sql: &str) -> Option<&str> {
    let (_start, after_kw) = find_keyword_seq_ci(sql, &["INSERT", "INTO"])?;
    let rest = &sql[after_kw..];
    let start = rest.find(|c: char| !c.is_whitespace())?;
    let bytes = rest.as_bytes();
    let mut end = start;
    let mut in_double = false;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            if in_double && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                i += 2;
                end = i;
                continue;
            }
            in_double = !in_double;
            i += 1;
            end = i;
            continue;
        }
        if !in_double && (b.is_ascii_whitespace() || b == b'(') {
            break;
        }
        i += 1;
        end = i;
    }
    let token = rest[start..end].trim();
    (!token.is_empty()).then_some(token)
}

/// 若 `i` 位于字符串/引号字面量起始，返回字面量结束后的字节偏移；否则返回 `None`。
///
/// 覆盖：普通单引号字符串（`'...'`，`''` 转义）、双引号标识符（`"..."`，`""` 转义）、
/// E 转义字符串（`E'...'`，反斜杠转义）与美元引号（`$tag$...$tag$`，含空 tag `$$`）。
/// 各扫描器在顶层逐字节推进时调用本函数，命中即整段跳过，避免把字面量内部的
/// 关键字/括号/逗号误当成 SQL 结构（#652 HIGH 7）。
/// 跳过普通引号字符串（`'...'` 或 `"..."`）；`''`/`""` 为转义，未闭合扫到末尾。
fn skip_quoted(sql: &str, start: usize, quote: u8) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut j = start + 1;
    while j < bytes.len() {
        if bytes[j] == quote {
            if j + 1 < bytes.len() && bytes[j + 1] == quote {
                j += 2; // 转义引号 '' / ""
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
    Some(bytes.len()) // 未闭合：扫到末尾，不 panic
}

/// 跳过 PG `E'...'` 转义字符串：反斜杠转义下一字符，`''` 同样是转义；未闭合到末尾。
fn skip_e_quoted(sql: &str, start: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut j = start + 2; // 跳过 `E'`
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            // 反斜杠转义下一字符（`\'`、`\\` 等）；按 UTF-8 字符边界推进。
            let next_len = sql[j + 1..]
                .chars()
                .next()
                .map(|ch| ch.len_utf8())
                .unwrap_or(1);
            j += 1 + next_len;
            continue;
        }
        if bytes[j] == b'\'' {
            if j + 1 < bytes.len() && bytes[j + 1] == b'\'' {
                j += 2; // `''` 也是转义
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
    Some(bytes.len())
}

/// 跳过美元引号字符串 `$$...$$` / `$tag$...$tag$`；`$1` 等参数占位符返回 `None`。
fn skip_dollar_quoted(sql: &str, start: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut j = start + 1;
    // 空 tag：`$$...$$`
    if j < bytes.len() && bytes[j] == b'$' {
        return find_dollar_close(sql, start + 2, b"$$");
    }
    // 非空 tag：`$tag$...$tag$`，tag 以字母/下划线开头。
    if j < bytes.len() && (bytes[j].is_ascii_alphabetic() || bytes[j] == b'_') {
        let tag_start = j;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == b'$' {
            let mut close = Vec::with_capacity(j - tag_start + 2);
            close.push(b'$');
            close.extend_from_slice(&bytes[tag_start..j]);
            close.push(b'$');
            return find_dollar_close(sql, j + 1, &close);
        }
    }
    // `$1` 等 PG 参数占位符：不是美元引号，交回主循环。
    None
}

/// 若 `i` 位于字符串/引号字面量起始，返回字面量结束后的偏移；否则返回 `None`。
fn skip_string_literal(sql: &str, i: usize) -> Option<usize> {
    let b = sql.as_bytes()[i];
    match b {
        b'\'' | b'"' => skip_quoted(sql, i, b),
        b'E' | b'e' if i + 1 < sql.len() && sql.as_bytes()[i + 1] == b'\'' => skip_e_quoted(sql, i),
        b'$' => skip_dollar_quoted(sql, i),
        _ => None,
    }
}

/// 从 `from` 起查找美元引号闭合标记 `close`（如 `$tag$`），返回闭合后的偏移；
/// 找不到时返回 `sql.len()`（未闭合字面量按到末尾处理）。
fn find_dollar_close(sql: &str, from: usize, close: &[u8]) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut j = from;
    while j + close.len() <= bytes.len() {
        if &bytes[j..j + close.len()] == close {
            return Some(j + close.len());
        }
        j += 1;
    }
    Some(bytes.len())
}

/// 查找 `DO UPDATE SET` 子句的结束偏移：在顶层（非引号、非括号内）遇到 `WHERE` 或
/// `RETURNING` 关键字即截断，避免把 `WHERE` 条件误拆成 SET 赋值（#564）。
/// RETURNING 子查询内的 `WHERE`/`RETURNING` 位于括号深度 >0，不会提前截断；
/// 字符串字面量（含 E'/美元引号）整体跳过，其内部关键字不参与判定（#652 HIGH 7）。
fn find_set_clause_end(sql: &str, set_start: usize) -> usize {
    let body = &sql[set_start..];
    let bytes = body.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(end) = skip_string_literal(body, i) {
            i = end;
            continue;
        }
        let b = bytes[i];
        if b == b'(' {
            depth += 1;
            i += 1;
            continue;
        }
        if b == b')' {
            depth -= 1;
            i += 1;
            continue;
        }
        if depth == 0 && is_ident_start_byte(b) {
            let word_start = i;
            while i < bytes.len() && is_ident_part_byte(bytes[i]) {
                i += 1;
            }
            let word = &body[word_start..i];
            if word.eq_ignore_ascii_case("WHERE") || word.eq_ignore_ascii_case("RETURNING") {
                return set_start + word_start;
            }
            continue;
        }
        i += 1;
    }
    sql.len()
}

/// 大小写不敏感匹配由任意空白符（含换行/制表符）分隔的关键字序列，返回 `(起始, 结束)` 字节偏移。
/// 字符串/引号字面量（含 E'/美元引号）整体跳过，避免字面量文本里的关键字造成误匹配。
pub(super) fn find_keyword_seq_ci(haystack: &str, words: &[&str]) -> Option<(usize, usize)> {
    let bytes = haystack.as_bytes();
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(end) = skip_string_literal(haystack, i) {
            i = end;
            continue;
        }
        let b = bytes[i];
        if is_ident_start_byte(b) {
            let start = i;
            while i < bytes.len() && is_ident_part_byte(bytes[i]) {
                i += 1;
            }
            tokens.push((start, i));
            continue;
        }
        i += 1;
    }
    if words.is_empty() || tokens.len() < words.len() {
        return None;
    }
    for w in tokens.windows(words.len()) {
        let matched = w
            .iter()
            .zip(words.iter())
            .all(|(&(s, e), kw)| haystack[s..e].eq_ignore_ascii_case(kw));
        if matched {
            let gap_ok = w.windows(2).all(|pair| {
                haystack[pair[0].1..pair[1].0]
                    .chars()
                    .all(char::is_whitespace)
            });
            if gap_ok {
                return Some((w[0].0, w[words.len() - 1].1));
            }
        }
    }
    None
}

/// 按顶层逗号切分 SET 子句（忽略括号内与引号/美元引号/E 串内的逗号）。
fn split_top_level_commas(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    let mut i = 0usize;
    while i < body.len() {
        if let Some(end) = skip_string_literal(body, i) {
            i = end;
            continue;
        }
        let c = body[i..].chars().next().unwrap_or('\0');
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&body[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
        i += c.len_utf8();
    }
    parts.push(&body[start..]);
    parts
}

/// 转换单个 `lhs = rhs` 赋值：把 RHS 中裸的左值列引用限定到目标表。
fn qualify_assignment(assignment: &str, table: &str) -> String {
    let Some(eq) = find_assignment_eq(assignment) else {
        return assignment.trim().to_string();
    };
    let lhs_raw = assignment[..eq].trim();
    let rhs = assignment[eq + 1..].trim();
    let new_rhs = qualify_rhs(rhs, table);
    format!("{lhs_raw} = {new_rhs}")
}

/// 找 SET 赋值里的顶层 `=`（排除 `>=`/`<=`/`!=`/`<>`）。
fn find_assignment_eq(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    for (i, c) in s.char_indices() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '(' if !in_single && !in_double => depth += 1,
            ')' if !in_single && !in_double => depth -= 1,
            '=' if depth == 0 && !in_single && !in_double => {
                let prev = if i > 0 { bytes[i - 1] } else { 0 };
                let next = if i + 1 < bytes.len() { bytes[i + 1] } else { 0 };
                if !matches!(prev, b'!' | b'>' | b'<') && next != b'>' {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// SET RHS 表达式里出现的非列引用裸词：SQL 关键字、字面量与常见类型名。
/// 这些词不能被限定成 `table.word`，否则会生成非法 SQL（#635 P1-2、#652 HIGH 7）。
///
/// 注意：聚合/标量函数名（`count`/`sum`/`coalesce`/`cast` 等）**不**在此表——
/// 它们在 RHS 里通常以 `name(` 形式出现，由 [`qualify_rhs`] 的函数调用探测跳过；
/// 而裸 `count` 作为列名（`count = count + 1`）必须被限定，不能误加进本表。
const RHS_NON_COLUMN_WORDS: &[&str] = &[
    // 字面量 / 布尔
    "null",
    "true",
    "false",
    "default",
    // 表达式关键字
    "case",
    "when",
    "then",
    "else",
    "end",
    "and",
    "or",
    "not",
    "is",
    "in",
    "like",
    "ilike",
    "between",
    "as",
    "distinct",
    "exists",
    "collate",
    "asc",
    "desc",
    "all",
    "any",
    "some",
    // 查询子句 / 集合运算 / 连接（RHS 子查询或窗口表达式里会出现）
    "select",
    "from",
    "where",
    "group",
    "order",
    "having",
    "limit",
    "offset",
    "union",
    "intersect",
    "except",
    "with",
    "recursive",
    "by",
    "join",
    "inner",
    "left",
    "right",
    "full",
    "outer",
    "cross",
    "on",
    "using",
    "values",
    "into",
    "for",
    // 窗口 / 聚合子句
    "over",
    "partition",
    "window",
    "rows",
    "range",
    "groups",
    "filter",
    "fetch",
    "returning",
    // 类型/间隔关键字（`INTERVAL '1 day'`、`CAST(... AS type)`）
    "interval",
    // 无括号的时间函数/伪列
    "current_timestamp",
    "current_date",
    "current_time",
    "localtimestamp",
    "localtime",
    "now",
    // EXTRACT(field FROM ...) 的时间字段关键字
    "year",
    "month",
    "day",
    "hour",
    "minute",
    "second",
    "microsecond",
    "millisecond",
    "epoch",
    "quarter",
    "week",
    "decade",
    "century",
    "dow",
    "isodow",
    "doy",
    // 冲突行伪表（必须显式 `excluded.col`，裸用不应被限定）
    "excluded",
    // 常见类型名（CAST(... AS type)）
    "text",
    "varchar",
    "char",
    "bpchar",
    "integer",
    "int",
    "int2",
    "int4",
    "int8",
    "bigint",
    "smallint",
    "serial",
    "bigserial",
    "boolean",
    "bool",
    "numeric",
    "decimal",
    "float",
    "float4",
    "float8",
    "real",
    "double",
    "precision",
    "timestamp",
    "timestamptz",
    "date",
    "time",
    "timetz",
    "json",
    "jsonb",
    "bytea",
    "uuid",
    "array",
];

/// 扫描 RHS，把未被 `.` 限定、非函数调用、非 SQL 关键字的裸列引用限定为
/// `table.word`（指向冲突前旧行）。PG 的 `DO UPDATE SET` RHS 中裸列名在目标表与
/// `EXCLUDED` 同时存在时会报歧义；统一限定到目标表与 SQLite 解析为旧行的语义对齐。
/// 已限定引用（`table.col` / `excluded.col`）、函数调用（`count(...)`）、
/// 字符串/引号标识符与关键字保持不动。
fn qualify_rhs(rhs: &str, table: &str) -> String {
    let bytes = rhs.as_bytes();
    let mut out = String::with_capacity(rhs.len() + table.len() + 1);
    let mut i = 0usize;
    while i < bytes.len() {
        // 字符串/引号字面量（含 E'/美元引号）整段原样复制，绝不改写内部词。
        if let Some(end) = skip_string_literal(rhs, i) {
            out.push_str(&rhs[i..end]);
            i = end;
            continue;
        }
        let b = bytes[i];
        if is_ident_start_byte(b) {
            let start = i;
            while i < bytes.len() && is_ident_part_byte(bytes[i]) {
                i += 1;
            }
            let word = &rhs[start..i];
            let prev = if start > 0 { bytes[start - 1] } else { 0 };
            let next_byte = bytes.get(i).copied().unwrap_or(0);
            let next_non_ws = bytes[i..]
                .iter()
                .copied()
                .find(|b| !b.is_ascii_whitespace());
            let qualified_suffix = prev == b'.';
            let qualified_prefix = next_byte == b'.';
            let function_call = next_non_ws == Some(b'(');
            let non_column = RHS_NON_COLUMN_WORDS
                .iter()
                .any(|kw| word.eq_ignore_ascii_case(kw));
            if !qualified_suffix && !qualified_prefix && !function_call && !non_column {
                out.push_str(table);
                out.push('.');
                out.push_str(word);
            } else {
                out.push_str(word);
            }
            continue;
        }
        let Some(ch) = rhs[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_part_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

#[cfg(test)]
mod tests {
    use super::{extract_insert_table, find_set_clause_end, qualify_rhs, qualify_upsert_self_refs};

    #[test]
    fn qualifies_multiline_do_update_set_self_ref() {
        let sql = "INSERT  INTO qr_rate(k, count) VALUES ($1, 1)\n\
                   ON CONFLICT (k) DO UPDATE\n  SET count = count + 1 RETURNING count";
        let got = qualify_upsert_self_refs(sql);
        assert!(
            got.contains("SET count = qr_rate.count + 1 RETURNING count"),
            "{got}"
        );
    }

    #[test]
    fn truncates_before_where_clause_without_rewriting_predicate() {
        let sql = "INSERT INTO items(id, count) VALUES ($1, 1) \
                   ON CONFLICT (id) DO UPDATE SET count = count + 1 \
                   WHERE count < 10 RETURNING count";
        let got = qualify_upsert_self_refs(sql);
        assert!(
            got.contains("SET count = items.count + 1 WHERE count < 10 RETURNING count"),
            "{got}"
        );
    }

    #[test]
    fn skips_function_call_with_same_name_as_column() {
        let sql = "INSERT INTO stats(id, count) VALUES ($1, 1) \
                   ON CONFLICT (id) DO UPDATE SET count = count(1) + count";
        let got = qualify_upsert_self_refs(sql);
        assert!(got.contains("SET count = count(1) + stats.count"), "{got}");
    }

    #[test]
    fn keeps_already_qualified_excluded_or_table_refs() {
        let sql = "INSERT INTO stats(id, count) VALUES ($1, 1) \
                   ON CONFLICT (id) DO UPDATE SET count = excluded.count + stats.count";
        let got = qualify_upsert_self_refs(sql);
        assert!(
            got.contains("SET count = excluded.count + stats.count"),
            "{got}"
        );
    }

    #[test]
    fn qualifies_non_lhs_bare_column_refs_in_rhs() {
        // #635 P1-2：旧实现只限定与左值同名的引用，`a = b + 1` 中的 b 漏网，
        // PG 上若 b 同时存在于 EXCLUDED 会报歧义。
        let sql = "INSERT INTO t(id, a, b) VALUES ($1, $2, $3) \
                   ON CONFLICT (id) DO UPDATE SET a = b + 1";
        let got = qualify_upsert_self_refs(sql);
        assert!(got.contains("SET a = t.b + 1"), "{got}");
    }

    #[test]
    fn keeps_keywords_literals_and_cast_types_unqualified() {
        let sql = "INSERT INTO t(id, used_at, note, v) VALUES ($1, $2, $3, $4) \
                   ON CONFLICT (id) DO UPDATE SET \
                   used_at = NULL, note = CASE WHEN x THEN 'a' ELSE 'b' END, \
                   v = CAST($5 AS TEXT)";
        let got = qualify_upsert_self_refs(sql);
        assert!(got.contains("used_at = NULL"), "{got}");
        assert!(got.contains("CASE WHEN t.x THEN 'a' ELSE 'b' END"), "{got}");
        assert!(got.contains("v = CAST($5 AS TEXT)"), "{got}");
        assert!(!got.contains("t.NULL"), "{got}");
        assert!(!got.contains("t.TEXT"), "{got}");
    }

    #[test]
    fn qualified_where_clause_is_preserved_verbatim() {
        // 已知不兼容语句直接在 SQL 层限定表名（relations::upsert_request），
        // 重写器不得改写 WHERE 谓词。
        let sql = "INSERT INTO message_requests(id, status) VALUES ($1, 'pending') \
                   ON CONFLICT(from_uid, to_uid, status) DO UPDATE SET \
                   text = excluded.text WHERE message_requests.status = 'pending'";
        let got = qualify_upsert_self_refs(sql);
        assert!(
            got.contains("WHERE message_requests.status = 'pending'"),
            "{got}"
        );
    }

    #[test]
    fn extract_insert_table_preserves_quoted_schema_and_plain_name() {
        assert_eq!(
            extract_insert_table("INSERT INTO \"schema\".\"table\"(id) VALUES ($1)").as_deref(),
            Some("\"schema\".\"table\"")
        );
        assert_eq!(
            extract_insert_table("INSERT INTO schema.table (id) VALUES ($1)").as_deref(),
            Some("schema.table")
        );
        assert_eq!(
            extract_insert_table("INSERT INTO items(id) VALUES ($1)").as_deref(),
            Some("items")
        );
        // 引号内空格不得截断目标名。
        assert_eq!(
            extract_insert_table("INSERT INTO \"my schema\".\"my table\"(id) VALUES ($1)")
                .as_deref(),
            Some("\"my schema\".\"my table\"")
        );
    }

    #[test]
    fn qualifies_quoted_schema_table_target_in_set_rhs() {
        let sql = "INSERT INTO \"schema\".\"table\"(id, count) VALUES ($1, 1) \
                   ON CONFLICT (id) DO UPDATE SET count = count + 1 RETURNING id";
        let got = qualify_upsert_self_refs(sql);
        assert!(
            got.contains("SET count = \"schema\".\"table\".count + 1"),
            "{got}"
        );
        assert!(got.contains("RETURNING id"), "{got}");
    }

    #[test]
    fn returning_subquery_where_is_not_rewritten_or_truncated() {
        let sql = "INSERT INTO t(id, count) VALUES ($1, 1) \
                   ON CONFLICT (id) DO UPDATE SET count = count + 1 \
                   RETURNING id, (SELECT x FROM other WHERE other.id = t.id) AS sub";
        let got = qualify_upsert_self_refs(sql);
        assert!(got.contains("SET count = t.count + 1"), "{got}");
        // RETURNING 子句整体原样保留：子查询内 WHERE/限定列不得被加 t. 前缀。
        assert!(
            got.contains("(SELECT x FROM other WHERE other.id = t.id) AS sub"),
            "{got}"
        );
        assert!(!got.contains("t.other"), "{got}");
    }

    #[test]
    fn find_set_clause_end_stops_at_top_level_returning_only() {
        let end = find_set_clause_end("count = count + 1 RETURNING id", 0);
        assert_eq!(&"count = count + 1 RETURNING id"[end..], "RETURNING id");

        // 括号内子查询的 WHERE 不得提前截断。
        let sql = "count = (SELECT 1 FROM x WHERE x.id = 1) RETURNING id";
        let end = find_set_clause_end(sql, 0);
        assert_eq!(&sql[end..], "RETURNING id");

        // 字符串字面量内的 RETURNING/WHERE 不得截断。
        let sql = "note = 'RETURNING x WHERE y' RETURNING id";
        let end = find_set_clause_end(sql, 0);
        assert_eq!(&sql[end..], "RETURNING id");
    }

    #[test]
    fn qualify_rhs_skips_every_sql_keyword() {
        // #652 HIGH 7：系统性补全的非列关键字集合，每个都不得被改写成 `t.<kw>`。
        for kw in [
            "select",
            "from",
            "where",
            "group",
            "order",
            "having",
            "limit",
            "offset",
            "union",
            "intersect",
            "except",
            "join",
            "inner",
            "left",
            "right",
            "full",
            "outer",
            "cross",
            "on",
            "using",
            "values",
            "into",
            "for",
            "interval",
            "filter",
            "over",
            "partition",
            "window",
            "rows",
            "range",
            "groups",
            "fetch",
            "returning",
            "with",
            "recursive",
            "by",
            "all",
            "any",
            "some",
            "year",
            "month",
            "day",
            "hour",
            "minute",
            "second",
            "epoch",
            "quarter",
            "week",
        ] {
            assert_eq!(qualify_rhs(kw, "t"), kw, "关键字 {kw} 不应被限定");
        }
    }

    #[test]
    fn qualify_rhs_preserves_dollar_quoted_and_e_strings() {
        let rhs = "note = $$select t.x from t where t.id = 1$$ || E'it\\'s'";
        let got = qualify_rhs(rhs, "t");
        assert!(
            got.contains("$$select t.x from t where t.id = 1$$"),
            "{got}"
        );
        assert!(got.contains("E'it\\'s'"), "{got}");
        assert!(!got.contains("t.select"), "{got}");
        assert!(!got.contains("t.from"), "{got}");

        // 带 tag 的美元引号。
        let rhs = "x = $tag$select from where$tag$";
        let got = qualify_rhs(rhs, "t");
        assert!(got.contains("$tag$select from where$tag$"), "{got}");
        assert!(!got.contains("t.select"), "{got}");
    }

    #[test]
    fn qualify_rhs_keeps_bare_column_and_qualifies_it() {
        // 非关键字裸列仍要限定（自增语义），函数调用不被限定。
        assert_eq!(
            qualify_rhs("attempts + 1", "identity_retry"),
            "identity_retry.attempts + 1"
        );
        assert_eq!(qualify_rhs("count(1) + count", "t"), "count(1) + t.count");
    }
}
