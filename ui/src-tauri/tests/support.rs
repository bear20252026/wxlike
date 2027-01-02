//! Shared harness for the UI integration tests: the real server stack.
//! `ui_commands.rs` keeps its own copy of `stack` (same shape) because each
//! test binary links its own harness.
//!
//! 入站事件走共享核心 `Session` 事件订阅，不再由桌面旧 QUIC 泵投递；旧的
//! `connected_pair`/`next_event`/TOFU pin 夹具随旧实现删除，待 Session 事件监听
//! 接线后在 mock AppHandle 上重写。

#![allow(dead_code)] // 共享测试夹具：各测试二进制只用到其中一部分
use std::sync::Arc;

use wxlike_platform::Platform;
use wxlike_ui_lib::AppState;

/// PG 测试 DSN（`WXLIKE_TEST_PG_URL`）。full-stack 启动已 PG-only：缺 DSN 时由
/// ubuntu-only PG 作业真实执行，其余 runner 显式 early-return 跳过（不 panic、不静默删覆盖）。
pub fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

/// Boots a fresh real server stack per test: platform HTTP + message storage.
pub async fn stack() -> (String, std::net::SocketAddr, Arc<Platform>) {
    let (http, quic, platform, _commerce) = stack_with_commerce().await;
    (http, quic, platform)
}

/// 同 [`stack`]，额外返回 commerce 域句柄：资金桥测试用 `sandbox_credit` 做真实注资，
/// 资金动作本身仍经桥走 `/api/v1/commerce/actions/*`。
pub async fn stack_with_commerce() -> (
    String,
    std::net::SocketAddr,
    Arc<Platform>,
    Arc<wxlike_commerce::Commerce>,
) {
    let stack = wxlike_server::start_stack(wxlike_server::StackOptions::test_in_memory())
        .await
        .unwrap();
    (
        format!("http://{}", stack.http_addr),
        stack.quic_addr,
        stack.platform.clone(),
        stack.commerce.clone(),
    )
}

/// Distinct usernames per test would matter only on a shared platform.
pub fn who_name(base: &str) -> String {
    base.to_string()
}

/// 成为好友（P3 陌生人闸门只放行好友/已接受的陌生人）。
pub async fn befriend(a: &AppState, b_id: &str, b: &AppState) {
    a.friend_request(b_id, "test").unwrap();
    let incoming = b.friend_requests_incoming().unwrap();
    let id = incoming
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|r| r["id"].as_str())
        .unwrap_or_else(|| panic!("好友请求没到对方手里：{incoming}"))
        .to_string();
    b.friend_accept(&id).unwrap();
}
