//! 消息域的命令声明（#329 起按域拆分；装配顺序在 `super` 的 CATALOG）。
//!
//! 本文件只有数据：每条命令一个 `spec(...)` 调用，模板在
//! `super` 里只存在一份。逐条的标注理由写在各自上方的注释里，
//! 与拆分前 `catalog.rs` 中的原文一致。

use super::{
    spec, Capability, CommandSpec, Confirmation, Idempotency, Param, ParamType, ScopeClass,
    SpecInput,
};

pub(super) const MSG_LIST: CommandSpec = spec(&SpecInput {
    id: "msg.list",
    summary: "按 seq 区间取消息（不翻页，给脚本用）",
    params: "{conv: string, from_seq: number, to_seq?: number}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::req("from_seq", ParamType::NonNegativeInt, "起始 seq（含）"),
        Param::opt("to_seq", ParamType::NonNegativeInt, "结束 seq（含）"),
    ],
});

pub(super) const MSG_SEARCH: CommandSpec = spec(&SpecInput {
    id: "msg.search",
    summary: "在可见会话内全文搜索",
    params: "{q: string, limit?: number}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Content,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("q", ParamType::Str, "搜索词"),
        Param::opt("limit", ParamType::NonNegativeInt, "条数上限"),
    ],
});

pub(super) const MSG_GET: CommandSpec = spec(&SpecInput {
    id: "msg.get",
    summary: "取单条消息（含撤回状态）",
    params: "{conv: string, msg_id: string}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::req("msg_id", ParamType::Str, "消息 id"),
        // #315 撤销声明：这里原本挂着 `confirmation_token?`，但本条是
        // `Confirmation::None` 的读命令——`ConfirmationStore::prepare` 对
        // 非 Required 的命令直接回 `NotRequired`（`crate::confirmation::prepare`），
        // 令牌**根本签发不出来**，MCP 的 `confirm_step` 也只在
        // `spec.confirmation.is_required()` 时才走（`crates/mcp/src/server.rs:275-283`）。
        // 留着它等于让 AI 以为"读一条消息要先确认"。
        // 同一条不变式由 `crates/cmd/tests/idempotency_annotations.rs` 守着：
        // 声明 `confirmation_token` ⇔ `Confirmation::Required`。
    ],
});

pub(super) const MSG_SEND: CommandSpec = spec(&SpecInput {
    id: "msg.send",
    summary: "发一条文本消息（必须带 idempotency_key，重试不会重复发）",
    params: "{conv: string, text: string, reply_to?: string, idempotency_key: string, kind?: string, media_id?: string, duration_ms?: number, waveform?: string, quote_of?: string}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::Required,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::req("text", ParamType::Str, "消息正文"),
        Param::opt(
            "reply_to",
            ParamType::Str,
            "引用回复：被引消息的 msg_id（hex）；服务端会校验它属于本会话且未撤回",
        ),
        Param::req("idempotency_key", ParamType::Str, "幂等键"),
        Param::opt("kind", ParamType::Str, "消息类型：text / image / voice（缺省按文本）"),
        Param::opt("media_id", ParamType::Str, "图片/语音媒体 id（kind=image/voice 时）"),
        Param::opt("duration_ms", ParamType::NonNegativeInt, "语音时长（毫秒，可选）"),
        Param::opt("waveform", ParamType::Str, "语音波形摘要（可选）"),
        Param::opt(
            "quote_of",
            ParamType::Str,
            "引用消息 msg_id（优先于 reply_to；服务端校验归属且未撤回）",
        ),
    ],
});

pub(super) const MSG_FORWARD: CommandSpec = spec(&SpecInput {
    id: "msg.forward",
    summary: "转发一条消息到另一个会话",
    params: "{from_conv: string, to_conv: string, msg_id: string, idempotency_key: string}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::Required,
    args: &[
        Param::req("from_conv", ParamType::Str, "来源会话"),
        Param::req("to_conv", ParamType::Str, "目标会话"),
        Param::req("msg_id", ParamType::Str, "消息 id"),
        Param::req("idempotency_key", ParamType::Str, "幂等键"),
    ],
});

pub(super) const MSG_RECALL: CommandSpec = spec(&SpecInput {
    id: "msg.recall",
    summary: "撤回一条消息（他人消息需管理员）",
    params: "{conv: string, msg_id: string, confirmation_token?: string}",
    capability: Capability::Destructive,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::Required,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::req("msg_id", ParamType::Str, "消息 id"),
        Param::opt(
            "confirmation_token",
            ParamType::Str,
            "确认令牌：先 prepare，再把令牌带回来",
        ),
    ],
});
