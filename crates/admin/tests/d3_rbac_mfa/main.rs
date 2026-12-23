//! D3 验收：RBAC + MFA + 每次写都留痕。
//!
//! 卡的验收栏：**"没有 MFA 的管理员不能执行任何写操作；每次写都留痕"**。
//! 这两句各有一个"看起来能过"的假实现，所以都做了反向证明：
//!
//! * 闸门不是"adminx 返回了错误"就算过——还要证明**平台根本没被碰到**
//!   （旧 wallet.reconcile 已随钱包栈退场；被拒写操作的上游副作用由工单状态与 oplog 证明）；
//! * 留痕不是"有一行"就算过——要看 actor / op / capability / target /
//!   上游路径 / 结果，被拒的尝试也得在。
//!
//! 还有一个只有"独立进程"才需要操心的问题，这里也钉死了：**内存态**。
//! 审核模式活在平台进程的 `Mutex<Pipeline>` 里。如果 adminx 绕过 HTTP 直接写库，
//! 库里根本没有这一列，面板会显示"已切换"而服务其实没切——正是本项目禁止的
//! 静默降级。`mode_switch_reaches_the_running_process` 就是这条的锚。

// 根文件位于 tests/d3_rbac_mfa/main.rs；由 crates/admin/tests/d3_rbac_mfa.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

#[path = "../common/mod.rs"]
mod common;

use wxlike_platform::ReportDesk;

use axum::http::StatusCode;

use serde_json::json;

use common::{
    call, code_at_offset, current_totp_code, live, login, login_mfa, req, ADMIN_TOKEN,
    PLATFORM_TOKEN, PW,
};

use wxlike_admin::auth::{Capability, Role, OPS};

// ---------------------------------------------------------------------------
// MFA 门（D3 的验收面）
// ---------------------------------------------------------------------------

fn op_body(op_id: &str) -> serde_json::Value {
    let op = common::rbac_get(op_id);
    let mut body = json!({"target": "abc123"});
    if op.needs_note {
        body["note"] = json!("测试依据");
    }
    if op.payload == "action+note" {
        body["action"] = json!("warn");
    }
    if op.payload == "mode" {
        body["mode"] = json!("post_review");
    }
    if !op.needs_target {
        body.as_object_mut().unwrap().remove("target");
    }
    body
}

mod auth_self_service;
mod platform_ops;
mod rbac_matrix;
