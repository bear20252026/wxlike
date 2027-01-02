//! Task 1（p3/s1-contract-errors）：统一错误模型单一源一致性测试。
//!
//! `contracts/error-codes.json` 是线协议错误码的唯一真值：
//!   - 前端 `core-contract.ts` 的 `ErrorCode` 联合 / `ERROR_CODES` 由它生成；
//!   - Rust `BridgeError::code()` 的 match 臂与 `BRIDGE_ERROR_CODE_META`
//!     （retriable/http_status）由它生成。
//!
//! 本测试比对 JSON ↔ TS 生成段 ↔ Rust 生成段 ↔ 编译期活符号，防止码表漂移；
//! 四条错误路径（未知 action / unavailable / 参数非法 / 内部错误）的运行时回归
//! 见 `contract_error_paths.rs`。

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_repo(rel: &str) -> String {
    fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("读取 {rel} 失败：{e}"))
}

fn region<'a>(src: &'a str, begin: &str, end: &str) -> &'a str {
    let b = src
        .find(begin)
        .unwrap_or_else(|| panic!("缺少开始标记：{begin}"))
        + begin.len();
    let e = src[b..]
        .find(end)
        .map(|i| b + i)
        .unwrap_or_else(|| panic!("缺少结束标记：{end}"));
    &src[b..e]
}

fn quoted_tokens(src: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut j = start;
        while j < bytes.len() && bytes[j] != b'"' {
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        let lit = &src[start..j];
        if !lit.is_empty()
            && lit
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        {
            out.insert(lit.to_string());
        }
        i = j + 1;
    }
    out
}

#[test]
fn error_codes_json_matches_ts_and_rust_generated_maps() {
    let json_text = read_repo("contracts/error-codes.json");
    let root: Value = serde_json::from_str(&json_text).expect("error-codes.json 必须是合法 JSON");
    let codes_arr = root["codes"]
        .as_array()
        .expect("error-codes.json 必须含 codes 数组");

    let mut json_codes = BTreeSet::new();
    let mut meta: Vec<(String, bool, u16)> = Vec::new();
    for entry in codes_arr {
        let code = entry["code"]
            .as_str()
            .expect("每条错误码必须有 code")
            .to_string();
        assert!(json_codes.insert(code.clone()), "错误码重复：{code}");
        let retriable = entry["retriable"].as_bool().expect("必须有 retriable");
        let http_status = entry["http_status"].as_u64().expect("必须有 http_status") as u16;
        let message_key = entry["message_key"].as_str().expect("必须有 message_key");
        assert!(!message_key.trim().is_empty(), "{code} 的 message_key 为空");
        assert!(
            (100..600).contains(&http_status),
            "{code} http_status 越界：{http_status}"
        );
        meta.push((code, retriable, http_status));
    }
    assert!(!json_codes.is_empty(), "错误码表不能为空");

    // ① 前端 TS ErrorCode / ERROR_CODES 与 JSON 完全一致。
    let ts = read_repo("apps/desktop-web/src/shell/core-contract.ts");
    let ts_codes = quoted_tokens(&region(
        &ts,
        "@@gen:error-code BEGIN",
        "@@gen:error-code END",
    ));
    assert_eq!(
        ts_codes, json_codes,
        "TS ErrorCode 与 error-codes.json 不一致；请重跑生成器"
    );

    // ② Rust code() match 臂：声明了 rust_variants 的码必须有对应生成臂。
    // 错误模型已下沉到共享 client-core::bridge（#740 B2-1），生成物在 error.rs。
    let error_core = include_str!("../../../crates/client-core/src/bridge/error.rs");
    let code_region = region(
        error_core,
        "@@gen:bridge-error-code BEGIN",
        "@@gen:bridge-error-code END",
    );
    let arm_literals = quoted_tokens(code_region);
    for entry in codes_arr {
        let variants = entry["rust_variants"]
            .as_array()
            .expect("必须有 rust_variants 数组");
        if !variants.is_empty() {
            let code = entry["code"].as_str().unwrap();
            assert!(
                arm_literals.contains(code),
                "BridgeError::code() 生成段缺少 {code} 臂（rust_variants={variants:?}）"
            );
        }
    }

    // ③ Rust BRIDGE_ERROR_CODE_META 生成表（源码文本）含每个码。
    let meta_region = region(
        error_core,
        "@@gen:error-code-meta BEGIN",
        "@@gen:error-code-meta END",
    );
    let meta_src = quoted_tokens(meta_region);
    for (code, _, _) in &meta {
        assert!(
            meta_src.contains(code),
            "BRIDGE_ERROR_CODE_META 生成段缺少 {code}"
        );
    }

    // ④ 编译进二进制的活符号 META 与 JSON 逐条一致（retriable/http_status）。
    let live = wxlike_ui_lib::core_bridge::BRIDGE_ERROR_CODE_META;
    assert_eq!(
        live.len(),
        meta.len(),
        "活符号 META 条数与 error-codes.json 不符"
    );
    for (i, (code, retriable, http_status)) in meta.iter().enumerate() {
        let (live_code, live_retriable, live_http) = live[i];
        assert_eq!(live_code, code.as_str(), "META[{i}] code 不符");
        assert_eq!(
            live_retriable, *retriable,
            "META[{i}] {code} retriable 不符"
        );
        assert_eq!(live_http, *http_status, "META[{i}] {code} http_status 不符");
    }
}

#[test]
fn string_error_fallback_is_deterministic_other_without_substring_heuristic() {
    // 统一错误模型：旧的 `From<String>` 子串启发式（按 401/403/connect/timeout 猜变体）
    // 必须移除。为兼容既有 `?` 站点（含 Wave 2 并行维护的 messaging.inc），保留一个
    // **确定性**兜底：任何 String 都映射到 BridgeError::Other（INTERNAL），函数体不做
    // 任何子串猜测；需要精确码的调用方必须显式构造变体。
    // 错误模型已下沉到共享 client-core::bridge（#740 B2-1），From<String> 兜底在 error.rs。
    let support_state = include_str!("../../../crates/client-core/src/bridge/error.rs");
    let header = "impl From<String> for BridgeError";
    let start = support_state
        .find(header)
        .expect("必须保留确定性 From<String>→Other 兜底（兼容既有 ? 站点）");
    let brace = support_state[start..]
        .find('{')
        .expect("From impl 必须有函数体");
    let body_start = start + brace;
    let mut depth = 0i32;
    let mut end = body_start;
    for (i, ch) in support_state[body_start..].char_indices() {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
            if depth == 0 {
                end = body_start + i;
                break;
            }
        }
    }
    let body = &support_state[body_start..=end];
    assert!(
        body.contains("BridgeError::Other"),
        "From<String> 兜底必须确定性映射到 Other：{body}"
    );
    assert!(
        !body.contains(".contains("),
        "From<String> 兜底不得再做子串启发式分类：{body}"
    );
    let body_lc = body.to_ascii_lowercase();
    for banned in [
        "401",
        "403",
        "connect",
        "timeout",
        "unauthorized",
        "offline",
    ] {
        assert!(
            !body_lc.contains(banned),
            "From<String> 兜底函数体不得含启发式子串 {banned}：{body}"
        );
    }

    // dispatch 总入口不得用 BridgeError::from(String) 隐式分类（臂语义保持显式）。
    let dispatch = include_str!("../../desktop-core/src/core_bridge/dispatch.rs");
    assert!(
        !dispatch.contains("BridgeError::from("),
        "dispatch.rs 不得用 BridgeError::from(String) 隐式分类"
    );
}
