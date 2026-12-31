//! Task 2 目标③守卫：`call://rtc` 死事件收口后，禁止再引入「0 订阅方的孤儿事件发射点」。
//!
//! 背景：0.6.0 范围冻结，WebRTC 媒体面延后、服务端通话保持 501 `Unavailable`。
//! 原 `src/callrtc/event_loop.rs` 有 3 处 `app.emit("call://rtc", …)` 但全仓 0 订阅
//! （仅 commands.rs 注释与 docs 提及）。本测试：
//! 1. 用**手写静态扫描器**（不依赖 regex/Cargo.toml 改动）抽取后端 `emit("name")`
//!    与前后端 `listen("name")` / 前端包装订阅 `onHostEvent("name")`；
//! 2. 用合成源码证明扫描器真能识别孤儿发射点（防止测试自身假绿）；
//! 3. 硬断言冻结面：`call://` 命名空间零发射、`callrtc/` 模块已删除且不得回流、
//!    且 `call://rtc` 字面量在 `src/` 下不再作为 emit 出现。
//!
//! 范围说明：`call://` 通话面在 0.6.0 冻结（媒体延后、服务端 501）；
//! Task6 双轨清理已删除旧 `im-in`/`im-down`/`im-outbox` 零订阅旁路事件，
//! 入站统一走 `core://event`（`forward_inbound`）。本守卫对两类孤儿发射都硬失败。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// 一个发射点。
#[derive(Debug, Clone, PartialEq, Eq)]
struct EmitSite {
    file: String,
    line: usize,
    event: String,
}

/// 从源码文本逐行抽取 `emit("event"`（方法调用与 `Emitter::emit` 关联形式都覆盖）。
/// 注意 `emit_core(` 不会被误匹配：`emit` 后必须紧跟 `(`。
fn extract_emits(content: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (line_idx, line) in content.lines().enumerate() {
        let mut search = 0;
        while let Some(rel) = line[search..].find("emit(") {
            let after_paren = search + rel + "emit(".len();
            if let Some(quote_rel) = line[after_paren..].find('"') {
                let name_start = after_paren + quote_rel + 1;
                if let Some(end_rel) = line[name_start..].find('"') {
                    let name = line[name_start..name_start + end_rel].to_string();
                    out.push((line_idx + 1, name));
                }
            }
            search = after_paren;
        }
    }
    out
}

/// 抽取订阅方事件名：后端 `.listen("x")` 与前端 `listen("x")`、
/// 以及前端经适配层包装的 `onHostEvent("x", …)`（mac:menu 走此路径）。
fn extract_listeners(content: &str) -> HashSet<String> {
    const PATTERNS: [&str; 2] = ["listen(", "onHostEvent("];
    let mut out = HashSet::new();
    for line in content.lines() {
        for pat in PATTERNS {
            let mut search = 0;
            while let Some(rel) = line[search..].find(pat) {
                let after = search + rel + pat.len();
                if let Some(q) = line[after..].find('"') {
                    let start = after + q + 1;
                    if let Some(end) = line[start..].find('"') {
                        out.insert(line[start..start + end].to_string());
                    }
                }
                search = after;
            }
        }
    }
    out
}

/// 递归收集目录下指定扩展名的源文件（跳过 target/node_modules）。
fn collect_files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name == "target" || name == "node_modules" || name.starts_with('.') {
                continue;
            }
            collect_files(&path, exts, out);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| exts.contains(&e))
        {
            out.push(path);
        }
    }
}

fn read_utf8(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("读取源码失败 {}: {e}", path.display()))
}

fn repo_root() -> PathBuf {
    // CARGO_MANIFEST_DIR = <root>/ui/src-tauri
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn backend_src() -> Vec<PathBuf> {
    // #686：桌面业务/core_bridge 已迁到 ui/desktop-core，孤儿发射守卫必须同时
    // 扫描薄壳与桌面核心两个 crate，避免迁移后守卫空转变为 fail-open。
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    vec![manifest.join("src"), manifest.join("../desktop-core/src")]
}

/// 合成源码证明扫描器有效：孤儿发射被检出、有订阅的不被误报。
#[test]
fn scanner_detects_orphan_emit_and_keeps_subscribed() {
    let emit_src = r#"
        fn f() {
            app.emit("orphan://gone", &1);
            app.emit("sub://ok", &2);
            Emitter::emit(app, "sub://ok", &3);
        }
    "#;
    let listener_src = r#"
        listen("sub://ok", |_| {});
        onHostEvent("sub://ok", |_| {});
    "#;
    let emits = extract_emits(emit_src);
    let listeners = extract_listeners(listener_src);
    let orphan: Vec<&String> = emits
        .iter()
        .map(|(_, e)| e)
        .filter(|e| !listeners.contains(*e))
        .collect();
    assert!(
        orphan.contains(&&"orphan://gone".to_string()),
        "扫描器必须检出无订阅的 orphan://gone，实际: {orphan:?}"
    );
    assert!(
        !orphan.contains(&&"sub://ok".to_string()),
        "有订阅的 sub://ok 不得误报为孤儿"
    );
    assert!(listeners.contains("sub://ok"));
}

/// 真实仓库：冻结的 call:// 通话面不得存在任何孤儿发射点。
#[test]
fn no_orphan_emit_in_frozen_call_namespace() {
    let root = repo_root();
    let src = backend_src();

    let mut rs_files = Vec::new();
    for dir in &src {
        collect_files(dir, &["rs"], &mut rs_files);
    }
    let mut frontend_files = Vec::new();
    collect_files(
        &root.join("apps/desktop-web/src"),
        &["ts", "tsx", "js", "jsx", "vue"],
        &mut frontend_files,
    );

    let mut listeners = HashSet::new();
    for f in &rs_files {
        listeners.extend(extract_listeners(&read_utf8(f)));
    }
    for f in &frontend_files {
        listeners.extend(extract_listeners(&read_utf8(f)));
    }

    let mut all_emits: Vec<EmitSite> = Vec::new();
    for f in &rs_files {
        let content = read_utf8(f);
        for (line, event) in extract_emits(&content) {
            all_emits.push(EmitSite {
                file: f.display().to_string(),
                line,
                event,
            });
        }
    }

    // 全仓孤儿清单打印（im-* 旧通道已由 no_orphan_legacy_im_channel_events 硬断言）。
    let orphan_inventory: Vec<&EmitSite> = all_emits
        .iter()
        .filter(|s| !listeners.contains(&s.event))
        .collect();
    for site in &orphan_inventory {
        eprintln!(
            "[orphan-inventory] {}:{} emit {} 无静态订阅方",
            site.file, site.line, site.event
        );
    }

    // 硬断言 1：call:// 命名空间零发射（冻结面：媒体延后、服务端 501）。
    let call_emits: Vec<&EmitSite> = all_emits
        .iter()
        .filter(|s| s.event.starts_with("call://"))
        .collect();
    assert!(
        call_emits.is_empty(),
        "冻结的 call:// 命名空间不得有发射点（应显式降级为 501/内部状态），实际: {:?}",
        call_emits
            .iter()
            .map(|s| format!("{}:{} {}", s.file, s.line, s.event))
            .collect::<Vec<_>>()
    );

    // 硬断言 2：已删除的桌面 callrtc 引擎（专用 OS 线程 + 300ms 信令轮询）不得回流。
    for dir in &src {
        assert!(
            !dir.join("callrtc").exists(),
            "已删除的桌面 callrtc 引擎不得重新引入: {}",
            dir.join("callrtc").display()
        );
    }

    // 硬断言 3：被清理的死事件字面量不得再作为 emit 出现。
    assert!(
        !all_emits.iter().any(|s| s.event == "call://rtc"),
        "call://rtc 死事件必须已删除/显式降级，不得重新发射"
    );
}

/// Task6 双轨清理守卫：旧 `im-in`/`im-down`/`im-outbox` 旁路事件必须零发射、
/// 零订阅；入站唯一通道是 `core_bridge::forward_inbound`（`core://event`），
/// 断流离线状态记账与 outbox 真实刷盘必须保留（不能把状态/发送路径一起删掉）。
#[test]
fn no_orphan_legacy_im_channel_events() {
    let root = repo_root();
    let src = backend_src();

    let mut rs_files = Vec::new();
    for dir in &src {
        collect_files(dir, &["rs"], &mut rs_files);
    }
    let mut frontend_files = Vec::new();
    collect_files(
        &root.join("apps/desktop-web/src"),
        &["ts", "tsx", "js", "jsx", "vue"],
        &mut frontend_files,
    );

    let mut listeners = HashSet::new();
    for f in &rs_files {
        listeners.extend(extract_listeners(&read_utf8(f)));
    }
    for f in &frontend_files {
        listeners.extend(extract_listeners(&read_utf8(f)));
    }

    const LEGACY: [&str; 3] = ["im-in", "im-down", "im-outbox"];
    for f in &rs_files {
        let content = read_utf8(f);
        for (line, event) in extract_emits(&content) {
            assert!(
                !LEGACY.iter().any(|name| event == *name),
                "legacy orphan event `{event}` emitted at {}:{line}; route inbound via core://event",
                f.display()
            );
        }
    }
    for name in LEGACY {
        assert!(
            !listeners.contains(name),
            "legacy event `{name}` must have zero subscribers after Task6 cleanup"
        );
    }

    let core_src = src
        .iter()
        .find(|p| p.join("app_state/events.rs").is_file())
        .expect("desktop-core src 根应含 app_state/events.rs");
    let events_rs = read_utf8(&core_src.join("app_state/events.rs"));
    assert!(
        events_rs.contains("forward_inbound("),
        "recv pump must forward inbound envelopes through forward_inbound"
    );
    assert!(
        !events_rs.contains("emit(\"im-in\""),
        "im-in raw emit must be removed from events.rs"
    );
    // B2 单路径：入站只经共享核心 Session 订阅流（`session.subscribe` + `sub.next()`），
    // 旧桌面 QUIC 接收泵/outbox 泵已删除，不得回流。
    assert!(
        events_rs.contains("session.subscribe(") && events_rs.contains("sub.next().await"),
        "inbound must come from the shared client-core Session subscription stream"
    );
    assert!(
        !events_rs.contains("recv_pump_loop") && !events_rs.contains("next_event("),
        "legacy desktop recv pump must stay deleted"
    );

    let hub_rs = read_utf8(&core_src.join("app_state/hub.rs"));
    assert!(
        hub_rs.contains("fn set_server(") && !hub_rs.contains("start_outbox_pump"),
        "server switch must stay on the Session path without reviving the desktop outbox pump"
    );
}
