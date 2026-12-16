//! 关系与群组面（group.*/friend.*/community.*/channel.*）路由表（从 `runtime/router.rs` 按协议族拆分；条目文本与顺序保持等价）。
//!
//! 路由匹配只按 `id` 查找，族内顺序不影响行为；`ROUTES` 由 `mod.rs` 汇总。

use super::Route;
use crate::ports::HttpMethod;

pub(super) const RELATIONS_ROUTES: &[Route] = &[
    Route {
        id: "group.members",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}/members",
        body: &[],
    },
    Route {
        id: "group.info",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}",
        body: &[],
    },
    Route {
        id: "group.announcement.get",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}/announcement",
        body: &[],
    },
    Route {
        id: "group.mute_all.get",
        method: HttpMethod::Get,
        path: "/api/groups/{conv}/mute-all",
        body: &[],
    },
    Route {
        id: "group.announcement.set",
        method: HttpMethod::Put,
        path: "/api/groups/{conv}/announcement",
        body: &["text", "media_id"],
    },
    Route {
        id: "group.mute_all.set",
        method: HttpMethod::Put,
        path: "/api/groups/{conv}/mute-all",
        body: &["on"],
    },
    Route {
        id: "community.threads",
        method: HttpMethod::Get,
        path: "/api/community/{community}/threads?limit={limit}",
        body: &[],
    },
    Route {
        id: "channel.roles",
        method: HttpMethod::Get,
        path: "/api/channel/{conv}/roles",
        body: &[],
    },
    Route {
        id: "friend.list",
        method: HttpMethod::Get,
        path: "/api/friends",
        body: &[],
    },
    Route {
        id: "friend.requests.incoming",
        method: HttpMethod::Get,
        path: "/api/friends/requests/incoming",
        body: &[],
    },
    Route {
        id: "friend.requests.outgoing",
        method: HttpMethod::Get,
        path: "/api/friends/requests/outgoing",
        body: &[],
    },
    Route {
        id: "friend.request.create",
        method: HttpMethod::Post,
        path: "/api/friends/requests",
        // `message` 缺席与空串在服务端落库/系统消息文案上不是一回事，
        // 所以只在参数里真有这个键时才进 body（`body_of` 按存在性挑字段）。
        body: &["to_user_id", "message"],
    },
    Route {
        id: "friend.request.accept",
        method: HttpMethod::Post,
        path: "/api/friends/requests/{req_id}/accept",
        body: &[],
    },
    Route {
        id: "friend.request.decline",
        method: HttpMethod::Post,
        path: "/api/friends/requests/{req_id}/decline",
        body: &[],
    },
    Route {
        id: "friend.remark.set",
        method: HttpMethod::Put,
        path: "/api/friends/{user_id}/remark",
        body: &["remark"],
    },
    Route {
        id: "friend.remove",
        method: HttpMethod::Delete,
        path: "/api/friends/{user_id}",
        body: &[],
    },
    Route {
        id: "friend.block.list",
        method: HttpMethod::Get,
        path: "/api/blocks",
        body: &[],
    },
    Route {
        id: "friend.block.add",
        method: HttpMethod::Put,
        path: "/api/blocks/{user_id}",
        body: &[],
    },
    Route {
        id: "friend.block.remove",
        method: HttpMethod::Delete,
        path: "/api/blocks/{user_id}",
        body: &[],
    },
    Route {
        id: "friend.privacy.get",
        method: HttpMethod::Get,
        path: "/api/settings/strangers",
        body: &[],
    },
    Route {
        id: "friend.privacy.set",
        method: HttpMethod::Put,
        path: "/api/settings/strangers",
        body: &["allow"],
    },
    Route {
        id: "group.create",
        method: HttpMethod::Post,
        path: "/api/groups",
        body: &["name", "member_ids"],
    },
    Route {
        id: "group.add_member",
        method: HttpMethod::Post,
        path: "/api/groups/{conv}/members",
        body: &["user_ids"],
    },
    Route {
        id: "group.kick",
        method: HttpMethod::Delete,
        path: "/api/groups/{conv}/members/{user_id}",
        body: &[],
    },
];
