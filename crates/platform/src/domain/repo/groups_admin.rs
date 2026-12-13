//! 薄入口：`groups_admin` 的实现已迁入 `groups_admin/core.rs`；
//! 本文件只声明子模块并再导出，保持入口路径与公开导出面不变。
mod core;

// 显式再导出 repo 层 domain 可见项（裸 glob 在 `-D warnings` 下会被判 unused）。
pub(in crate::domain) use core::{
    all_muted, announcement, delete_member_mute, group_mentions_for_user, insert_group_mention,
    insert_invite, insert_member_direct, invite, join_approval, join_request_status,
    join_requests, member_count, mute_until, set_all_muted, set_join_approval,
    update_join_request_status, upsert_announcement, upsert_join_request, upsert_member_mute,
    user_exists,
};
