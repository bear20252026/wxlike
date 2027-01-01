//! 会话与消息面（conv.*/msg.*）路由表（从 `runtime/router.rs` 按协议族拆分；条目文本与顺序保持等价）。
//!
//! 路由匹配只按 `id` 查找，族内顺序不影响行为；`ROUTES` 由 `mod.rs` 汇总。

use super::Route;
use crate::ports::HttpMethod;

pub(super) const MESSAGING_ROUTES: &[Route] = &[
    Route {
        id: "conv.unread",
        method: HttpMethod::Get,
        path: "/api/conv/{conv}/unread",
        body: &[],
    },
    Route {
        id: "conv.history",
        method: HttpMethod::Get,
        path: "/api/history/{conv}?before_seq={before_seq}&limit={limit}",
        body: &[],
    },
    Route {
        id: "conv.sync",
        method: HttpMethod::Get,
        path: "/api/conv/{conv}/sync?version={version}",
        body: &[],
    },
    Route {
        id: "msg.search",
        method: HttpMethod::Get,
        path: "/api/search/messages?q={q}&limit={limit}",
        body: &[],
    },
    Route {
        id: "msg.get",
        method: HttpMethod::Get,
        path: "/api/conv/{conv}/msg/{msg_id}",
        body: &[],
    },
    Route {
        id: "msg.send",
        method: HttpMethod::Post,
        path: "/api/conv/{conv}/send",
        // 命令面叫 reply_to，HTTP 面叫 quote_of（服务端 SendBody）。
        // kind/media_id 透传图片消息（kind:"image" + media_id）；缺 media_id
        // 的图片在 route() 里被前置拒绝（MEDIA_ID_REQUIRED），不会静默退化成文本。
        body: &[
            "text",
            "quote_of",
            "idempotency_key",
            "kind",
            "media_id",
            "duration_ms",
            "waveform",
            "name",
            "size",
            "sha256",
            "pack",
            "sticker",
        ],
    },
    Route {
        id: "msg.forward",
        method: HttpMethod::Post,
        path: "/api/conv/{to_conv}/forward",
        body: &["from_conv", "to_conv", "msg_id", "idempotency_key"],
    },
    Route {
        id: "msg.recall",
        method: HttpMethod::Post,
        path: "/api/conv/{conv}/recall",
        body: &["msg_id"],
    },
    Route {
        id: "msg.secret.send",
        method: HttpMethod::Post,
        path: "/api/conv/{conv}/secret/send",
        body: &[
            "peer",
            "sender_device",
            "pre_key",
            "body",
            "idempotency_key",
        ],
    },
    Route {
        id: "msg.typing",
        method: HttpMethod::Post,
        path: "/api/conv/{conv}/typing",
        body: &[],
    },
    Route {
        id: "msg.receipt.read",
        method: HttpMethod::Post,
        path: "/api/conv/{conv}/receipt/read",
        body: &["msg_id"],
    },
    Route {
        id: "msg.forward.merge",
        method: HttpMethod::Post,
        path: "/api/conv/{to_conv}/forward/merge",
        body: &["to_conv", "msg_ids", "idempotency_key"],
    },
];
