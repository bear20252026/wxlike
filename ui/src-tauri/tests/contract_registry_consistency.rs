//! Task 1（p3/s1-contract-errors）：动作契约单一源一致性测试。
//!
//! 单一真值是 `contracts/actions/registry.yaml`；`scripts/gen-contract.py` 从它生成：
//!   1. `apps/desktop-web/src/shell/core-contract.ts` 的 `ActionId` 联合；
//!   2. `ui/desktop-core/src/core_bridge/action_ids.rs` 的 `ALL_ACTION_IDS`；
//!   3. `support_state.inc` 的 `IMPLEMENTED_ACTIONS` / `STUBBED_ACTIONS`。
//!
//! 本测试在**编译后的活符号**与**磁盘生成段**两个层面比对 registry ↔ 三处产物，
//! 任何人手改生成物或让 registry 与生成结果漂移都会红。`--check` 模式负责提交前的
//! 快速幂等校验，本测试负责运行时/编译期兜底（二者互补，不互相替代）。
//!
//! #685 起 registry.yaml 是全量动作唯一权威源，按 `surfaces` 分面：本测试只对账
//! bridge 面（桌面 dispatch 产物）；cmd 面（CLI/MCP 的 wxlike_cmd::CATALOG）由
//! `tools/codegen/generate.py` 生成并由 `crates/cmd/tests/contract_v1_baseline.rs` 对账。

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_repo(rel: &str) -> String {
    fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("读取 {rel} 失败：{e}"))
}

/// 取两个标记之间的文本（标记行本身不包含在内）。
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

/// 扫描一段文本里所有符合动作/错误码字符集的双引号字面量。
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
        let ok = !lit.is_empty()
            && lit
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
        if ok {
            out.insert(lit.to_string());
        }
        i = j + 1;
    }
    out
}

#[derive(Debug)]
struct RegistryEntry {
    id: String,
    status: String,
    message_key: Option<String>,
    /// `surfaces:` 列表（bridge / cmd）；缺省视为 bridge（向后兼容 444 条）。
    surfaces: Vec<String>,
}

impl RegistryEntry {
    /// 桌面 core_bridge dispatch 面：无 surfaces 字段的旧条目默认属于 bridge。
    fn is_bridge(&self) -> bool {
        self.surfaces.is_empty() || self.surfaces.iter().any(|s| s == "bridge")
    }
}

/// 极简 YAML 解析：registry 由生成器按固定缩进写出（`- id:` 顶格、`status:`/
/// `message_key:`/`surfaces:` 两空格、`message_key:` 四空格），测试只需要这几个
/// 字段，不引入 yaml 依赖。
fn parse_registry(yaml: &str) -> Vec<RegistryEntry> {
    let mut entries = Vec::new();
    let mut cur: Option<RegistryEntry> = None;
    for line in yaml.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("- id:") {
            if let Some(e) = cur.take() {
                entries.push(e);
            }
            let id = rest.trim().trim_matches('"').to_string();
            cur = Some(RegistryEntry {
                id,
                status: String::new(),
                message_key: None,
                surfaces: Vec::new(),
            });
        } else if let Some(e) = cur.as_mut() {
            if let Some(v) = trimmed.strip_prefix("status:") {
                e.status = v.trim().trim_matches('"').to_string();
            } else if let Some(v) = trimmed.strip_prefix("message_key:") {
                e.message_key = Some(v.trim().trim_matches('"').to_string());
            } else if let Some(v) = trimmed.strip_prefix("surfaces:") {
                // 形如 `[bridge, cmd]` 或 `[cmd]`；去掉方括号后按逗号切分。
                let inner = v.trim().trim_start_matches('[').trim_end_matches(']');
                e.surfaces = inner
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
    }
    if let Some(e) = cur.take() {
        entries.push(e);
    }
    entries
}

#[test]
fn registry_matches_all_three_generated_artifacts_and_live_symbols() {
    let yaml = read_repo("contracts/actions/registry.yaml");
    let entries = parse_registry(&yaml);
    assert!(!entries.is_empty(), "registry.yaml 不能为空");

    // 1) registry 自身：id 唯一、status 合法、非 implemented 必带 reason 文案键。
    let mut seen = BTreeSet::new();
    for e in &entries {
        assert!(
            seen.insert(e.id.clone()),
            "registry 出现重复 action id：{}",
            e.id
        );
        assert!(
            matches!(
                e.status.as_str(),
                "implemented" | "stubbed" | "unavailable" | "not_implemented"
            ),
            "{} 的 status 非法：{}",
            e.id,
            e.status
        );
        if e.status != "implemented" {
            let key = e.message_key.as_ref().unwrap_or_else(|| {
                panic!(
                    "{} 非 implemented 但缺 unavailable_reason.message_key",
                    e.id
                )
            });
            assert!(!key.trim().is_empty(), "{} 的 message_key 为空", e.id);
        }
    }

    // 桌面 core_bridge 三处产物只覆盖 bridge 面；cmd 面（CLI/MCP）由
    // tools/codegen 生成 wxlike_cmd::CATALOG，不进 dispatch 常量表。
    let bridge: Vec<&RegistryEntry> = entries.iter().filter(|e| e.is_bridge()).collect();
    let all: BTreeSet<String> = bridge.iter().map(|e| e.id.clone()).collect();
    let implemented: BTreeSet<String> = bridge
        .iter()
        .filter(|e| e.status == "implemented")
        .map(|e| e.id.clone())
        .collect();
    let stubbed: BTreeSet<String> = bridge
        .iter()
        .filter(|e| e.status != "implemented")
        .map(|e| e.id.clone())
        .collect();

    // 2) 生成物①：action_ids.rs 的 ALL_ACTION_IDS。
    let action_ids_inc = include_str!("../../desktop-core/src/core_bridge/action_ids.rs");
    let all_inc = quoted_tokens(&region(action_ids_inc, "pub const ALL_ACTION_IDS", "];"));
    assert_eq!(
        all_inc, all,
        "action_ids.rs ALL_ACTION_IDS 与 registry 不一致；请运行 python3 scripts/gen-contract.py"
    );

    // 3) 生成物②：support_state.inc 的 IMPLEMENTED / STUBBED 两表。
    let support_state = include_str!("../../desktop-core/src/core_bridge/support/state.rs");
    let impl_inc = quoted_tokens(&region(
        support_state,
        "@@gen:implemented-actions BEGIN",
        "@@gen:implemented-actions END",
    ));
    let stub_inc = quoted_tokens(&region(
        support_state,
        "@@gen:stubbed-actions BEGIN",
        "@@gen:stubbed-actions END",
    ));
    assert_eq!(
        impl_inc, implemented,
        "IMPLEMENTED_ACTIONS 与 registry implemented 不一致"
    );
    assert_eq!(
        stub_inc, stubbed,
        "STUBBED_ACTIONS 与 registry 非 implemented 不一致"
    );

    // 4) 生成物③：TS ActionId 联合类型。
    let core_contract_ts = read_repo("apps/desktop-web/src/shell/core-contract.ts");
    let ts_ids = quoted_tokens(&region(
        &core_contract_ts,
        "@@gen:action-id BEGIN",
        "@@gen:action-id END",
    ));
    assert_eq!(
        ts_ids, all,
        "TS ActionId 联合与 registry 不一致；请重跑生成器"
    );

    // 5) 编译进二进制的活符号（运行时最强对账，防止 include 链漏挂/旧常量残留）。
    let live_impl: BTreeSet<String> = wxlike_ui_lib::core_bridge::IMPLEMENTED_ACTIONS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let live_stub: BTreeSet<String> = wxlike_ui_lib::core_bridge::STUBBED_ACTIONS
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        live_impl, implemented,
        "活符号 IMPLEMENTED_ACTIONS 与 registry 不一致"
    );
    assert_eq!(
        live_stub, stubbed,
        "活符号 STUBBED_ACTIONS 与 registry 不一致"
    );
}

#[test]
fn ten_fake_mini_capabilities_are_downgraded_to_stubbed_with_reasons() {
    // 历史假能力：登记在 IMPLEMENTED，处理器却无条件 Err(NotImpl)。
    // Task 1 必须把它们降级到 STUBBED 并带用户可见 reason，不许继续撒谎。
    let fake = [
        "mini.host.request",
        "mini.host.launch",
        "mini.host.pause",
        "mini.host.resume",
        "mini.host.terminate",
        "mini.host.status",
        "mini.release.verify",
        "mini.release.install",
        "mini.release.update",
        "mini.release.rollback",
    ];

    let yaml = read_repo("contracts/actions/registry.yaml");
    let entries = parse_registry(&yaml);
    let by_id: std::collections::BTreeMap<&str, &RegistryEntry> =
        entries.iter().map(|e| (e.id.as_str(), e)).collect();

    for id in fake {
        let entry = by_id
            .get(id)
            .unwrap_or_else(|| panic!("{id} 必须登记在 registry.yaml"));
        assert_eq!(
            entry.status, "stubbed",
            "{id} 必须降级为 stubbed，实际 status={}",
            entry.status
        );
        let key = entry
            .message_key
            .as_ref()
            .unwrap_or_else(|| panic!("{id} 必须带 unavailable_reason.message_key"));
        assert!(!key.trim().is_empty(), "{id} 的 message_key 为空");
    }

    let live_impl: BTreeSet<&str> = wxlike_ui_lib::core_bridge::IMPLEMENTED_ACTIONS
        .iter()
        .map(|s| s.as_ref())
        .collect();
    for id in fake {
        assert!(
            !live_impl.contains(id),
            "{id} 不许继续出现在活符号 IMPLEMENTED_ACTIONS"
        );
    }
}

#[test]
fn deferred_capabilities_are_downgraded_to_stubbed_with_reasons() {
    // 第二批假能力（catalog_drift 假能力探针第二轮抓到）：登记在 IMPLEMENTED，
    // 处理器却无条件 Err(NotImpl)。0.6.0 明确延后音视频通话（rtc.*/call.track.*）、
    // 本地历史清理/统计与隐私评估通道也未接通，统一降级 STUBBED 并带用户可见
    // reason，不许继续在 capabilities 里谎报可用。
    // 2026-12-26：secret.session.agree/enable 已真实接线（secret_enable 返回
    // prekey_bundle 指纹、secret_configure 启用并校验服务端 enabled、写入本地策略缓存），
    // 因此从 deferred 移除，见下方 promoted_secret_session_actions_are_real。
    let deferred = [
        "call.track.list",
        "messaging.history.clear",
        "messaging.history.purge",
        "messaging.history.stats",
        "messaging.session.delete_everywhere",
        "rtc.device.list",
        "rtc.e2ee.status",
        "security.privacy.evaluate",
    ];

    let yaml = read_repo("contracts/actions/registry.yaml");
    let entries = parse_registry(&yaml);
    let by_id: std::collections::BTreeMap<&str, &RegistryEntry> =
        entries.iter().map(|e| (e.id.as_str(), e)).collect();

    for id in deferred {
        let entry = by_id
            .get(id)
            .unwrap_or_else(|| panic!("{id} 必须登记在 registry.yaml"));
        assert_eq!(
            entry.status, "stubbed",
            "{id} 必须降级为 stubbed，实际 status={}",
            entry.status
        );
        let key = entry
            .message_key
            .as_ref()
            .unwrap_or_else(|| panic!("{id} 必须带 unavailable_reason.message_key"));
        assert!(!key.trim().is_empty(), "{id} 的 message_key 为空");
    }

    let live_impl: BTreeSet<&str> = wxlike_ui_lib::core_bridge::IMPLEMENTED_ACTIONS
        .iter()
        .map(|s| s.as_ref())
        .collect();
    let live_stub: BTreeSet<&str> = wxlike_ui_lib::core_bridge::STUBBED_ACTIONS
        .iter()
        .map(|s| s.as_ref())
        .collect();
    for id in deferred {
        assert!(
            !live_impl.contains(id),
            "{id} 不许继续出现在活符号 IMPLEMENTED_ACTIONS"
        );
        assert!(
            live_stub.contains(id),
            "{id} 必须出现在活符号 STUBBED_ACTIONS（降级后仍要有路由臂并如实拒绝）"
        );
    }
}

#[test]
fn promoted_secret_session_actions_are_real() {
    let promoted = ["secret.session.agree", "secret.session.enable"];
    let yaml = read_repo("contracts/actions/registry.yaml");
    let entries = parse_registry(&yaml);
    let by_id: std::collections::BTreeMap<&str, &RegistryEntry> =
        entries.iter().map(|e| (e.id.as_str(), e)).collect();
    let live_impl: BTreeSet<&str> = wxlike_ui_lib::core_bridge::IMPLEMENTED_ACTIONS
        .iter()
        .map(|s| s.as_ref())
        .collect();
    let live_stub: BTreeSet<&str> = wxlike_ui_lib::core_bridge::STUBBED_ACTIONS
        .iter()
        .map(|s| s.as_ref())
        .collect();
    for id in promoted {
        let entry = by_id
            .get(id)
            .unwrap_or_else(|| panic!("{id} 必须登记在 registry.yaml"));
        assert_eq!(
            entry.status, "implemented",
            "{id} 已真实接线，status 必须为 implemented"
        );
        assert!(
            live_impl.contains(id),
            "{id} 必须出现在 IMPLEMENTED_ACTIONS"
        );
        assert!(!live_stub.contains(id), "{id} 不许同时留在 STUBBED_ACTIONS");
    }
}
