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

/// 从 `INSERT INTO <table>` 提取目标表标识（保留 schema 限定与引号内原文；兼容多空白/换行）。
fn extract_insert_table(sql: &str) -> Option<&str> {
    let (_start, after_kw) = find_keyword_seq_ci(sql, &["INSERT", "INTO"])?;
    let rest = &sql[after_kw..];
    let start = rest.find(|c: char| !c.is_whitespace())?;
    let mut end = start;
    for (i, c) in rest[start..].char_indices() {
        if c.is_whitespace() || c == '(' {
            end = start + i;
            break;
        }
        end = start + i + c.len_utf8();
    }
    let token = rest[start..end].trim_matches('"');
    (!token.is_empty()).then_some(token)
}

/// 查找 `DO UPDATE SET` 子句的结束偏移：在顶层（非引号、非括号内）遇到 `WHERE` 或
/// `RETURNING` 关键字即截断，避免把 `WHERE` 条件误拆成 SET 赋值（#564）。
fn find_set_clause_end(sql: &str, set_start: usize) -> usize {
    let body = &sql[set_start..];
    let bytes = body.as_bytes();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
            } else if depth == 0 && is_ident_start_byte(b) {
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
        }
        i += 1;
    }
    sql.len()
}

/// 大小写不敏感匹配由任意空白符（含换行/制表符）分隔的关键字序列，返回 `(起始, 结束)` 字节偏移。
pub(super) fn find_keyword_seq_ci(haystack: &str, words: &[&str]) -> Option<(usize, usize)> {
    let bytes = haystack.as_bytes();
    let mut tokens: Vec<(usize, usize)> = Vec::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double && is_ident_start_byte(b) {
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

/// 按顶层逗号切分 SET 子句（忽略括号内与引号内的逗号）。
fn split_top_level_commas(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut start = 0;
    for (i, c) in body.char_indices() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '(' if !in_single && !in_double => depth += 1,
            ')' if !in_single && !in_double => depth -= 1,
            ',' if depth == 0 && !in_single && !in_double => {
                parts.push(&body[start..i]);
                start = i + 1;
            }
            _ => {}
        }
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
    let lhs = lhs_raw
        .trim_matches('"')
        .rsplit('.')
        .next()
        .unwrap_or(lhs_raw);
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
/// 这些词不能被限定成 `table.word`，否则会生成非法 SQL（#635 P1-2）。
const RHS_NON_COLUMN_WORDS: &[&str] = &[
    // 字面量 / 布尔
    "null",
    "true",
    "false",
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
    // 无括号的时间函数/伪列
    "current_timestamp",
    "current_date",
    "current_time",
    "localtimestamp",
    "localtime",
    "now",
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
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            out.push('"');
            i += 1;
            continue;
        }
        if !in_single && !in_double && is_ident_start_byte(b) {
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
    use super::qualify_upsert_self_refs;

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
}
