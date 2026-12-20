//! G08-02 acceptance: host lifecycle, isolation policy and budgets.

use std::collections::BTreeMap;

use wxlike_container::host::budget::BudgetLimits;
use wxlike_container::host::profile::{wasm_decision, DeviceTarget, WasmDecision};
use wxlike_container::host::{HostError, HostState, MiniHost};
use wxlike_dpage::{Manifest, Page};

fn page(script: &str) -> Page {
    let manifest = Manifest {
        name: "demo".into(),
        main_js: "index.js".into(),
        title: String::new(),
    };
    let files = BTreeMap::from([("index.js".to_string(), script.as_bytes().to_vec())]);
    Page {
        id: 1,
        manifest,
        files,
    }
}

#[test]
fn runs_a_page_and_returns_the_guest_title() {
    let mut host = MiniHost::launch_default(DeviceTarget::Desktop, "com.wxlike.notes").unwrap();
    let script = "globalThis.onLoad = function(){ wxhost.setTitle('Notes'); }; \
                  globalThis.onShow = function(){};";
    assert_eq!(host.run(&page(script), "{}").unwrap(), "Notes");
    assert_eq!(host.state(), HostState::Running);
}

#[test]
fn infinite_loop_is_terminated_as_a_cpu_budget_failure() {
    let mut host = MiniHost::launch_default(DeviceTarget::Desktop, "com.wxlike.loop").unwrap();
    let err = host
        .run(&page("let x = 0; while (true) { x += 1; }"), "{}")
        .unwrap_err();
    assert_eq!(err, HostError::BudgetExceeded("cpu"));
    assert_eq!(host.state(), HostState::Terminated);
}

#[test]
fn oversized_payload_is_refused_before_evaluation() {
    let mut limits = BudgetLimits::desktop();
    limits.memory_bytes = 8;
    let mut host = MiniHost::launch(DeviceTarget::Desktop, "com.wxlike.big", limits).unwrap();
    let err = host.run(&page("wxhost.log('hello');"), "{}").unwrap_err();
    assert_eq!(err, HostError::BudgetExceeded("memory"));
    assert_eq!(host.state(), HostState::Terminated);
}

#[test]
fn cpu_budget_terminates_after_the_call() {
    let mut limits = BudgetLimits::desktop();
    limits.cpu_millis = 0;
    let mut host = MiniHost::launch(DeviceTarget::Desktop, "com.wxlike.cpu", limits).unwrap();
    let err = host.run(&page("wxhost.log('x');"), "{}").unwrap_err();
    assert_eq!(err, HostError::BudgetExceeded("cpu"));
    assert_eq!(host.state(), HostState::Terminated);
}

#[test]
fn guest_script_errors_do_not_kill_the_host() {
    let mut host = MiniHost::launch_default(DeviceTarget::Desktop, "com.wxlike.syntax").unwrap();
    let err = host.run(&page("this is not javascript"), "{}").unwrap_err();
    assert!(matches!(err, HostError::Guest(_)));
    assert_eq!(host.state(), HostState::Running);
}

#[test]
fn paused_or_terminated_hosts_refuse_to_run() {
    let mut host = MiniHost::launch_default(DeviceTarget::Web, "com.wxlike.pause").unwrap();
    host.pause().unwrap();
    assert_eq!(
        host.run(&page("wxhost.log('x');"), "{}").unwrap_err(),
        HostError::InvalidState("paused", "running")
    );
    host.resume().unwrap();
    host.terminate().unwrap();
    assert_eq!(
        host.run(&page("wxhost.log('x');"), "{}").unwrap_err(),
        HostError::InvalidState("terminated", "running")
    );
}

#[test]
fn wasm_policy_is_target_and_allowlist_driven() {
    assert!(matches!(
        wasm_decision(DeviceTarget::Ios, Some("24.0.4"), &["24.0.4"]).unwrap(),
        WasmDecision::Disabled("ios")
    ));
    assert!(matches!(
        wasm_decision(DeviceTarget::Android, Some("24.0.4"), &["24.0.4"]).unwrap(),
        WasmDecision::Allowed
    ));
    assert!(matches!(
        wasm_decision(DeviceTarget::Desktop, Some("22.0.0"), &["24.0.4"]),
        Err(HostError::WasmVersionNotAllowed(_))
    ));
}

#[test]
fn deep_recursion_is_rejected_and_host_stays_usable() {
    let mut host = MiniHost::launch_default(DeviceTarget::Desktop, "com.wxlike.rec").unwrap();
    let err = host
        .run(&page("function f(){ return f(); } f();"), "{}")
        .unwrap_err();
    assert!(
        matches!(err, HostError::Guest(_)),
        "deep recursion: {err:?}"
    );
    assert_eq!(host.state(), HostState::Running, "guest 错误不应终止宿主");
    // 宿主未被拖垮：后续正常页面仍可运行。
    let ok = host
        .run(
            &page(
                "globalThis.onLoad = function(){ wxhost.setTitle('ok'); }; \
                 globalThis.onShow = function(){};",
            ),
            "{}",
        )
        .unwrap();
    assert_eq!(ok, "ok");
}

#[test]
fn bridge_call_budget_terminates_host_during_execution() {
    let mut limits = BudgetLimits::desktop();
    limits.bridge_calls = 2;
    let mut host = MiniHost::launch(DeviceTarget::Desktop, "com.wxlike.bridge", limits).unwrap();
    let err = host
        .run(
            &page("for (let i = 0; i < 100; i++) { wxhost.log(i); }"),
            "{}",
        )
        .unwrap_err();
    assert_eq!(err, HostError::BudgetExceeded("bridge calls"));
    assert_eq!(host.state(), HostState::Terminated);
}

#[test]
fn payload_bytes_count_toward_memory_reserve() {
    let mut limits = BudgetLimits::desktop();
    limits.memory_bytes = 16;
    let mut host = MiniHost::launch(DeviceTarget::Desktop, "com.wxlike.payload", limits).unwrap();
    // 页面脚本很小，但 payload 远超 16 字节：执行前 memory 拒绝，不进入 JS 引擎。
    let payload = "y".repeat(1024);
    let err = host.run(&page("wxhost.log('x');"), &payload).unwrap_err();
    assert_eq!(err, HostError::BudgetExceeded("memory"));
    assert_eq!(host.state(), HostState::Terminated);
}

#[test]
fn profiles_keep_each_target_isolated() {
    let desktop = MiniHost::launch_default(DeviceTarget::Desktop, "app.one").unwrap();
    let web = MiniHost::launch_default(DeviceTarget::Web, "app.one").unwrap();
    let ios = MiniHost::launch_default(DeviceTarget::Ios, "app.one").unwrap();

    assert!(!desktop.profile().allow_main_ipc);
    assert!(!desktop.profile().bridge_allowed("tauri.invoke"));
    assert_ne!(
        desktop.profile().storage_partition,
        web.profile().storage_partition
    );
    assert!(desktop.profile().webview_data_dir().is_some());
    assert!(ios.profile().webview_data_dir().is_some());
    assert!(web.profile().webview_data_dir().is_none());
    assert!(web.profile().iframe_sandbox.is_some());
    assert!(!ios.profile().cookie_visible("wxlike.app"));
}
