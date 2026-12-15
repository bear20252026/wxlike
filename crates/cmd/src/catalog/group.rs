//! 群域的命令声明（#329 起按域拆分；装配顺序在 `super` 的 CATALOG）。
//!
//! 本文件只有数据：每条命令一个 `spec(...)` 调用，模板在
//! `super` 里只存在一份。逐条的标注理由写在各自上方的注释里，
//! 与拆分前 `catalog.rs` 中的原文一致。

use super::{
    spec, Capability, CommandSpec, Confirmation, Idempotency, Param, ParamType, ScopeClass,
    SpecInput,
};

pub(super) const GROUP_MEMBERS: CommandSpec = spec(&SpecInput {
    id: "group.members",
    summary: "群成员列表（按游标翻页；翻页目前切在客户端）",
    params: "{conv: string, after_user?: string, limit?: number}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "群 id"),
        Param::opt(
            "after_user",
            ParamType::Str,
            "游标：上一页最后一个 user_id，从它之后继续；它已不在名单里就给空页",
        ),
        Param::opt(
            "limit",
            ParamType::NonNegativeInt,
            "这一页最多几条（缺省=剩下的全给）",
        ),
    ],
});

pub(super) const GROUP_INFO: CommandSpec = spec(&SpecInput {
    id: "group.info",
    summary: "群基本信息与我的角色",
    params: "{conv: string}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("conv", ParamType::Str, "群 id")],
});

pub(super) const GROUP_ANNOUNCEMENT_GET: CommandSpec = spec(&SpecInput {
    id: "group.announcement.get",
    summary: "查看群公告（仅群成员，无公告时报错）",
    params: "{conv: string}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("conv", ParamType::Str, "群 id")],
});

pub(super) const GROUP_MUTE_ALL_GET: CommandSpec = spec(&SpecInput {
    id: "group.mute_all.get",
    summary: "查看全员禁言状态（仅群成员）",
    params: "{conv: string}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("conv", ParamType::Str, "群 id")],
});

pub(super) const GROUP_CREATE: CommandSpec = spec(&SpecInput {
    id: "group.create",
    summary: "建群并拉入初始成员",
    params: "{name: string, member_ids: [string], idempotency_key: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::Required,
    args: &[
        Param::req("name", ParamType::Str, "群名"),
        Param::opt("member_ids", ParamType::StrList, "初始成员 user_id 列表"),
        Param::req("idempotency_key", ParamType::Str, "幂等键"),
    ],
});

pub(super) const GROUP_ADD_MEMBER: CommandSpec = spec(&SpecInput {
    id: "group.add_member",
    summary: "拉人进群",
    params: "{conv: string, user_ids: [string]}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "群 id"),
        Param::req("user_ids", ParamType::StrList, "要拉进来的 user_id 列表"),
    ],
});

pub(super) const GROUP_ANNOUNCEMENT_SET: CommandSpec = spec(&SpecInput {
    id: "group.announcement.set",
    summary: "设置/修改群公告（仅群主或管理员）",
    params: "{conv: string, text: string, media_id?: string}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "群 id"),
        Param::req(
            "text",
            ParamType::Str,
            "公告全文（上限 2000 字，服务端校验）",
        ),
        Param::opt(
            "media_id",
            ParamType::Str,
            "附带媒体 id（可选，服务端默认空）",
        ),
    ],
});

pub(super) const GROUP_MUTE_ALL_SET: CommandSpec = spec(&SpecInput {
    id: "group.mute_all.set",
    summary: "开启/关闭全员禁言（仅群主或管理员，对管理者无效）",
    params: "{conv: string, on: boolean}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "群 id"),
        Param::req("on", ParamType::Bool, "true = 开启全员禁言；false = 关闭"),
    ],
});

pub(super) const GROUP_KICK: CommandSpec = spec(&SpecInput {
    id: "group.kick",
    summary: "把成员移出群（不可撤销）",
    params: "{conv: string, user_id: string, confirmation_token?: string}",
    capability: Capability::Destructive,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::Required,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "群 id"),
        Param::req("user_id", ParamType::Str, "被移出的 user_id"),
        Param::opt(
            "confirmation_token",
            ParamType::Str,
            "确认令牌：先 prepare，再把令牌带回来",
        ),
    ],
});
