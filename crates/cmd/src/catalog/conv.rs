//! 会话域的命令声明（#329 起按域拆分；装配顺序在 `super` 的 CATALOG）。
//!
//! 本文件只有数据：每条命令一个 `spec(...)` / `read_no_args(...)` 调用，模板在
//! `super` 里只存在一份。逐条的标注理由写在各自上方的注释里，
//! 与拆分前 `catalog.rs` 中的原文一致。

use super::{
    read_no_args, spec, Capability, CommandSpec, Confirmation, Idempotency, Param, ParamType,
    ScopeClass, SpecInput,
};

pub(super) const CONV_LIST: CommandSpec = read_no_args(
    "conv.list",
    "列出我参与的会话（含未读数）",
    ScopeClass::Conversation,
);

pub(super) const CONV_UNREAD: CommandSpec = spec(&SpecInput {
    id: "conv.unread",
    summary: "某个会话的未读快照：head_seq / read_seq / unread",
    params: "{conv: string}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("conv", ParamType::Str, "会话 id")],
});

pub(super) const CONV_HISTORY: CommandSpec = spec(&SpecInput {
    id: "conv.history",
    summary: "翻历史消息，按会话内序列号倒序分页",
    params: "{conv: string, before_seq?: number, limit?: number}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::opt("before_seq", ParamType::NonNegativeInt, "只取 seq 小于它的"),
        Param::opt("limit", ParamType::NonNegativeInt, "条数上限"),
    ],
});

pub(super) const CONV_SYNC: CommandSpec = spec(&SpecInput {
    id: "conv.sync",
    summary: "五层差分指令：客户端该全量拉还是增量拉",
    params: "{conv: string, version: number}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::req("version", ParamType::NonNegativeInt, "客户端持有的版本号"),
    ],
});

pub(super) const CONV_ACK: CommandSpec = spec(&SpecInput {
    id: "conv.ack",
    summary: "把已读游标推到指定 seq（缺省=最新）",
    params: "{conv: string, seq?: number}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::opt("seq", ParamType::NonNegativeInt, "推到哪个 seq"),
    ],
});
