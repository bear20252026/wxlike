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
    let Some(set_kw) = find_ci(sql, "DO UPDATE SET") else {
        return sql.to_string();
    };
    let set_start = set_kw + "DO UPDATE SET".len();
    let set_end = find_ci(&sql[set_start..], "RETURNING")
        .map(|i| set_start + i)
        .unwrap_or(sql.len());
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
    out.push(' ');
    out.push_str(suffix);
    out
}

/// 从 `INSERT INTO <table>` 提取目标表标识（保留 schema 限定与引号内原文）。
fn extract_insert_table(sql: &str) -> Option<&str> {
    let kw = find_ci(sql, "INSERT INTO")?;
    let rest = &sql[kw + "INSERT INTO".len()..];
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

/// 大小写不敏感子串查找，返回字节偏移。
fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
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
    let new_rhs = qualify_rhs(rhs, lhs, table);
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

/// 扫描 RHS，把与 `lhs` 同名且未被 `.` 限定的标识符替换为 `table.lhs`。
fn qualify_rhs(rhs: &str, lhs: &str, table: &str) -> String {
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
            if word.eq_ignore_ascii_case(lhs) && prev != b'.' {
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
