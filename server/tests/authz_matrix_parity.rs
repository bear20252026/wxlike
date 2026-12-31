//! 关系域挂载路由 ↔ 授权矩阵一致性回归（#684 3B-2f）。
//!
//! 全局「源码路由 ↔ authz-matrix.json ↔ 测试用例」双向核对由
//! `tools/source-audit` 的 `authz check` 承担（CI `security` workflow）。
//! 本测试在 `cargo test` 侧锁定迁入 `server/src/relations_mount/http/` 的
//! friends/groups/groups_admin/relations 四个路由面：任何一条 `.route(...)`
//! 没在矩阵登记（路由有、矩阵无）立即失败，不依赖 Python 工具链，也不把其他
//! 模块的存量缺口误算进本切片。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("CARGO_MANIFEST_DIR 指向 server/，其父目录即仓库根")
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// 取 `.route(` 之后、配对右括号之前的实参文本（括号配平，支持链式方法）。
fn balanced_args(src: &str, open_idx: usize) -> Option<&str> {
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut j = open_idx;
    while j < bytes.len() {
        match bytes[j] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&src[open_idx + 1..j]);
                }
            }
            _ => {}
        }
        j += 1;
    }
    None
}

fn first_string_literal(inner: &str) -> Option<String> {
    let start = inner.find('"')? + 1;
    let end = inner[start..].find('"')? + start;
    Some(inner[start..end].to_string())
}

const METHODS: &[&str] = &[
    "delete", "patch", "post", "put", "head", "options", "get", "any",
];

/// 从一条 `.route(...)` 实参里抽出方法名（`get(h)` / `post(h).put(h2)` 均可）。
fn methods_in(inner: &str) -> Vec<String> {
    let bytes = inner.as_bytes();
    let mut found = Vec::new();
    for method in METHODS {
        let mut from = 0;
        while from + method.len() <= inner.len() {
            let Some(rel) = inner[from..].find(method) else {
                break;
            };
            let start = from + rel;
            let before_ok = start == 0 || !is_ident_byte(bytes[start - 1]);
            let after = start + method.len();
            let mut k = after;
            while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            let after_ok = k < bytes.len() && bytes[k] == b'(';
            if before_ok && after_ok {
                found.push(method.to_ascii_uppercase());
            }
            from = after;
        }
    }
    found.sort();
    found.dedup();
    found
}

/// 解析一个 Rust 源文件里全部 `.route("PATH", ...)` 声明为 `(METHOD, PATH)`。
fn parse_routes(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let needle = ".route(";
    let mut from = 0;
    while let Some(rel) = src[from..].find(needle) {
        let idx = from + rel;
        let open = idx + needle.len() - 1; // '(' 的位置
        if let Some(inner) = balanced_args(src, open) {
            if let Some(path) = first_string_literal(inner) {
                for method in methods_in(inner) {
                    out.push((method, path.clone()));
                }
            }
            from = open + 1;
        } else {
            from = idx + needle.len();
        }
    }
    out
}

fn load_matrix(root: &Path) -> Value {
    let text = std::fs::read_to_string(root.join("security/threat-model/authz-matrix.json"))
        .expect("authz-matrix.json 可读");
    serde_json::from_str(&text).expect("authz-matrix.json 是合法 JSON")
}

fn matrix_keys(matrix: &Value) -> HashSet<(String, String)> {
    matrix["routes"]
        .as_array()
        .expect("matrix.routes 是数组")
        .iter()
        .filter_map(|row| {
            Some((
                row["method"].as_str()?.to_string(),
                row["path"].as_str()?.to_string(),
            ))
        })
        .collect()
}

/// #684 3B-2f：关系域四个 HTTP 挂载文件与其在 authz-matrix 中的 module 路径。
/// 迁移后源码与矩阵 module 统一指向 `server/src/relations_mount/http/`。
const RELATIONS_MOUNT_MODULES: &[&str] = &[
    "server/src/relations_mount/http/friends.rs",
    "server/src/relations_mount/http/groups.rs",
    "server/src/relations_mount/http/groups_admin.rs",
    "server/src/relations_mount/http/relations.rs",
];

#[tokio::test]
async fn relations_mount_routes_are_registered_in_authz_matrix() {
    let root = repo_root();
    let matrix = load_matrix(&root);
    let registered = matrix_keys(&matrix);
    let routes = matrix["routes"].as_array().expect("routes 是数组");

    for module in RELATIONS_MOUNT_MODULES {
        let src = std::fs::read_to_string(root.join(module))
            .unwrap_or_else(|e| panic!("{module} 可读: {e}"));
        let source = parse_routes(&src);
        assert!(!source.is_empty(), "解析器必须能看到 {module} 的路由");

        // 路由有、矩阵无 → 失败（关系域挂载的硬不变量）。
        for (method, path) in &source {
            assert!(
                registered.contains(&(method.clone(), path.clone())),
                "{module} 路由 {method} {path} 未登记 authz-matrix.json"
            );
        }

        // 反向：矩阵里 module=本文件的条目必须仍对应源码路由，防止矩阵过期。
        for row in routes {
            if row["module"].as_str() == Some(*module) {
                let key = (
                    row["method"].as_str().expect("method").to_string(),
                    row["path"].as_str().expect("path").to_string(),
                );
                assert!(
                    source.contains(&key),
                    "矩阵条目 {key:?} 在 {module} 源码中已不存在（矩阵过期）"
                );
            }
        }
    }
}

#[tokio::test]
async fn group_rename_put_row_is_registered_with_manager_scope() {
    let root = repo_root();
    let matrix = load_matrix(&root);
    let row = matrix["routes"]
        .as_array()
        .expect("routes")
        .iter()
        .find(|row| row["method"] == "PUT" && row["path"] == "/api/groups/{group_id}")
        .expect("PUT /api/groups/{group_id} 必须登记到授权矩阵");

    assert_eq!(row["handler"], "rename_group");
    assert_eq!(row["module"], "server/src/relations_mount/http/groups.rs");
    assert_eq!(row["auth"], "user", "群改名必须登录");
    assert_eq!(row["object"], "group");
    // 域层仅 owner/admin 可改，矩阵用既有 manager 词表表达 owner+admin。
    assert_eq!(row["scope"], "manager");
    let tests = row["tests"].as_array().expect("tests 必须是非空数组");
    assert!(!tests.is_empty(), "私有端点必须挂负向回归用例");
}
