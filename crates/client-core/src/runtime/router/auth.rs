//! 身份/会话面（me.*）路由表（从 `runtime/router.rs` 按协议族拆分；条目文本与顺序保持等价）。
//!
//! 路由匹配只按 `id` 查找，族内顺序不影响行为；`ROUTES` 由 `mod.rs` 汇总。

use super::Route;
use crate::ports::HttpMethod;

pub(super) const AUTH_ROUTES: &[Route] = &[
    Route {
        id: "me.info",
        method: HttpMethod::Get,
        path: "/api/me",
        body: &[],
    },
    Route {
        id: "me.sessions",
        method: HttpMethod::Get,
        path: "/api/sessions",
        body: &[],
    },
];
