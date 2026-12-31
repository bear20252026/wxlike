//! 仓储层：SQL 助手按 feature 分文件。
//!
//! 本层所有函数都是 `pub(in crate::domain)`——**handler 层编译不过**。
//! 新增 SQL 助手时不要图省事写成 `pub(crate)`，那等于把闸门拆了。
//!
//! 参数一律走绑定（`params!` / `?N`），本层不拼用户输入进 SQL。

pub(in crate::domain) mod account_jobs;
pub(in crate::domain) mod preferences;

crate::domain::repo_modules! {
    account,
    audit,
    call,
    call_signaling,
    communities,
    // #684 3B-2f：friends/groups/groups_admin/relations 仓储随域迁入 server
    // `relations_mount::repo`，platform 不再保留对应 repo 模块。
    governance,
    inbox,
    live,
    notification,
    perms,
    read,
    report,
    secret,
    security,
    sessions,
    status,
    trust,
    users,
    video_refs,
    wallet_idem,
}
