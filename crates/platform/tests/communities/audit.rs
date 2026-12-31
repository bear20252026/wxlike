//! audit：由 crates/platform/tests/communities.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：审计日志与运行日志分离/自读。

use super::*;

#[tokio::test]
async fn audit_log_separates_from_run_logs_and_self_reads() {
    let p = platform();
    let app = app(p.clone());
    let (alice, alice_tok) = signup(&app, "alice").await;
    let (bob, bob_tok) = signup(&app, "bob").await;

    // 审计动作：注册端点内部记录 + 钱包操作审计
    p.audit(&alice, "wallet.transfer", &bob, "100").await;
    p.audit(&bob, "redpacket.create", "", "50").await;

    // 自查：actor 只看到自己的审计条目（运行日志在 tracing/Loki，不在此）
    let (st, body) = call(&app, req("GET", "/api/audit/self", None, Some(&alice_tok))).await;
    assert_eq!(st, StatusCode::OK);
    let entries = body["entries"].as_array().unwrap();
    // signup 里 register 已写一条 user.register 审计 + 手动 transfer 一条
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["action"], "wallet.transfer", "最新在前");
    assert_eq!(entries[0]["target"], bob);
    assert_eq!(entries[1]["action"], "user.register");

    let (st, body) = call(&app, req("GET", "/api/audit/self", None, Some(&bob_tok))).await;
    assert_eq!(st, StatusCode::OK);
    let bob_entries = body["entries"].as_array().unwrap();
    assert_eq!(bob_entries.len(), 2, "register + redpacket.create");
    assert_eq!(bob_entries[0]["action"], "redpacket.create");
}

// ---------------------------------------------------------------------------
// Zone C（C1–C4）
// ---------------------------------------------------------------------------
