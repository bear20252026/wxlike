//! Plan B B1A-DDL（#738/#668/#657）后的根迁移完整性守卫。
//!
//! 历史背景：G00-04 阶段本测试对比“SQLite 快照”与 `schema/proposals/**/*.sql`，
//! 防止“新表只加进 SQLite、忘了写 PG 迁移”。B1A-DDL 已把旧 proposals 轨道全部
//! 收拢进根目录 `migrations/NNNN_*.sql`（由 `scripts/pg_apply_root_migrations.sh`
//! 串行化版本门控应用），SQLite 快照断言随 `schema_snapshot.rs` 一并退役。
//!
//! 本守卫现在只做离线可跑的根迁移自检（不替代 PG 实跑：列类型/约束/触发器/
//! 行为仍由 `pg-migration` / `pg-integration` 作业的 `pg_migration_asserts*.sql`
//! 与真实 PG17 容器验收）：
//!
//!   1. 根 `migrations/` 下能解析出一批 `CREATE TABLE` / `CREATE VIEW` 对象；
//!   2. 必须留在 SQLite / 运行期、不得泄漏进 PG 迁移的对象（引擎账本、服务端
//!      运行期状态表、设备本地历史表）确实不在根迁移 DDL 里；
//!   3. 解析器仍正确处理 `IF NOT EXISTS` / `OR REPLACE` / `UNLOGGED`。
//!
//! `users` / `sessions` 是 M011 折叠进根迁移 0011 的兼容视图，解析器同样接受
//! `CREATE OR REPLACE VIEW`。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// 必须留在 SQLite / 运行期、根 PG 迁移不得创建的对象清单。
use wxlike_platform::storage::{ENGINE_BOOKKEEPING_TABLES, SERVER_RUNTIME_TABLES};

/// 设备本地历史表（SQLite 设备本机态，不批量导入、不建 PG 物理表）。
const DEVICE_LOCAL_HISTORY_TABLES: &[&str] = &[
    "local_history_cursor",
    "local_history_message",
    "local_history_retention",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn collect_sql(dir: &Path, out: &mut String) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|err| panic!("读不到 {}：{err}", dir.display()));
    for entry in entries {
        let entry = entry.expect("目录项");
        let path = entry.path();
        if path.is_dir() {
            collect_sql(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("sql") {
            out.push_str(
                &std::fs::read_to_string(&path)
                    .unwrap_or_else(|err| panic!("读不到 {}：{err}", path.display())),
            );
            out.push('\n');
        }
    }
}

/// 去掉语句开头连续的 `--` 注释行，避免把注释里的 `CREATE` 当成对象。
fn strip_leading_comments(mut sql: &str) -> &str {
    loop {
        let trimmed = sql.trim_start();
        if let Some(rest) = trimmed.strip_prefix("--") {
            sql = rest.split_once('\n').map_or("", |(_, rest)| rest);
        } else {
            return trimmed;
        }
    }
}

fn object_name(token: &str) -> Option<String> {
    let name = token
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`')
        .trim_end_matches('(');
    if name.is_empty() {
        return None;
    }
    Some(name.rsplit('.').next().unwrap_or(name).to_ascii_lowercase())
}

fn collect_pg_objects(sql: &str) -> BTreeSet<String> {
    let mut objects = BTreeSet::new();
    for raw in sql.split(';') {
        let statement = strip_leading_comments(raw);
        let mut words = statement.split_whitespace();
        if !words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("create"))
        {
            continue;
        }
        let mut kind = None;
        for word in words.by_ref() {
            let lower = word.to_ascii_lowercase();
            match lower.as_str() {
                "or" | "replace" | "unlogged" | "materialized" => continue,
                "table" | "view" => {
                    kind = Some(lower);
                    break;
                }
                _ => break,
            }
        }
        if kind.is_none() {
            continue;
        }
        let mut saw_if = false;
        for word in words.by_ref() {
            let lower = word.to_ascii_lowercase();
            if !saw_if && lower == "if" {
                saw_if = true;
                continue;
            }
            if saw_if && (lower == "not" || lower == "exists") {
                continue;
            }
            if let Some(name) = object_name(word) {
                objects.insert(name);
            }
            break;
        }
    }
    objects
}

#[test]
fn root_migrations_declare_a_real_pg_schema() {
    let root = repo_root();
    let mut sql = String::new();
    collect_sql(&root.join("migrations"), &mut sql);
    let pg = collect_pg_objects(&sql);
    assert!(
        pg.len() > 100,
        "根 migrations/ 只解析出 {} 个 PG 对象，解析器可能漏了 CREATE 语句",
        pg.len()
    );
}

#[test]
fn sqlite_only_objects_are_not_leaked_into_pg_migrations() {
    let root = repo_root();
    let mut sql = String::new();
    collect_sql(&root.join("migrations"), &mut sql);
    let pg = collect_pg_objects(&sql);

    let forbidden: Vec<&str> = ENGINE_BOOKKEEPING_TABLES
        .iter()
        .chain(SERVER_RUNTIME_TABLES)
        .chain(DEVICE_LOCAL_HISTORY_TABLES.iter())
        .copied()
        .collect();
    for table in forbidden {
        assert!(
            !pg.contains(table),
            "对象 {table} 必须留在 SQLite/运行期，不应出现在根 PG 迁移里"
        );
    }
}

#[test]
fn the_parser_understands_if_not_exists_and_or_replace() {
    let objects = collect_pg_objects(
        "-- 注释里的 CREATE TABLE 不算\n\
         CREATE TABLE IF NOT EXISTS plain_table (id TEXT);\n\
         CREATE OR REPLACE VIEW plain_view AS SELECT 1;\n\
         CREATE UNLOGGED TABLE unlogged_table (id TEXT);\n",
    );
    assert!(objects.contains("plain_table"));
    assert!(objects.contains("plain_view"));
    assert!(objects.contains("unlogged_table"));
}
