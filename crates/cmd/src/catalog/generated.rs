// 由 tools/codegen/generate.py 从 contracts/actions/registry.yaml 的 cmd 面生成，**不要手改**。
// 改命令元数据：编辑 registry.yaml 对应条目的 `cmd:` 块，然后重跑 `python3 tools/codegen/generate.py`。

/// 命令目录（`wxlike_cmd::CATALOG`）。唯一权威源：`contracts/actions/registry.yaml`（cmd 面）。
pub const CATALOG: &[CommandSpec] = &[
    CONV_LIST,
    CONV_UNREAD,
    CONV_HISTORY,
    CONV_SYNC,
    MSG_LIST,
    MSG_SEARCH,
    MSG_GET,
    GROUP_MEMBERS,
    GROUP_INFO,
    GROUP_ANNOUNCEMENT_GET,
    GROUP_MUTE_ALL_GET,
    COMMUNITY_THREADS,
    CHANNEL_ROLES,
    ME_INFO,
    ME_SESSIONS,
    FRIEND_LIST,
    FRIEND_REQUESTS_INCOMING,
    FRIEND_REQUESTS_OUTGOING,
    MSG_SEND,
    CONV_ACK,
    MSG_FORWARD,
    GROUP_CREATE,
    GROUP_ADD_MEMBER,
    GROUP_ANNOUNCEMENT_SET,
    GROUP_MUTE_ALL_SET,
    FRIEND_REQUEST_CREATE,
    FRIEND_REQUEST_ACCEPT,
    FRIEND_REQUEST_DECLINE,
    FRIEND_REMARK_SET,
    FRIEND_REMOVE,
    FRIEND_BLOCK_LIST,
    FRIEND_BLOCK_ADD,
    FRIEND_BLOCK_REMOVE,
    FRIEND_PRIVACY_GET,
    FRIEND_PRIVACY_SET,
    VIDEO_SELECT,
    VIDEO_STATS,
    VIDEO_JOB_GET,
    MEDIA_FILES_LIST,
    MEDIA_UPLOAD_GET,
    VIDEO_JOB_CREATE,
    VIDEO_JOB_RETRY,
    VIDEO_VIEW_REPORT,
    MEDIA_UPLOAD_START,
    MEDIA_UPLOAD_PART,
    MEDIA_UPLOAD_COMPLETE,
    MEDIA_UPLOAD_CANCEL,
    MEDIA_OBJECT_ACCESS,
    MEDIA_OBJECT_REVOKE,
    GROUP_KICK,
    MSG_RECALL,
    MSG_SECRET_SEND,
    MSG_TYPING,
    MSG_RECEIPT_READ,
    MSG_FORWARD_MERGE,
];

/// 列出我参与的会话（含未读数）
const CONV_LIST: CommandSpec = spec(&SpecInput {
    id: "conv.list",
    summary: "列出我参与的会话（含未读数）",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 某个会话的未读快照：head_seq / read_seq / unread
const CONV_UNREAD: CommandSpec = spec(&SpecInput {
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

/// 翻历史消息，按会话内序列号倒序分页
const CONV_HISTORY: CommandSpec = spec(&SpecInput {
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

/// 五层差分指令：客户端该全量拉还是增量拉
const CONV_SYNC: CommandSpec = spec(&SpecInput {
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

/// 按 seq 区间取消息（不翻页，给脚本用）
const MSG_LIST: CommandSpec = spec(&SpecInput {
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

/// 在可见会话内全文搜索
const MSG_SEARCH: CommandSpec = spec(&SpecInput {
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

/// 取单条消息（含撤回状态）
const MSG_GET: CommandSpec = spec(&SpecInput {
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
    ],
});

/// 群成员列表（按游标翻页；翻页目前切在客户端）
const GROUP_MEMBERS: CommandSpec = spec(&SpecInput {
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

/// 群基本信息与我的角色
const GROUP_INFO: CommandSpec = spec(&SpecInput {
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

/// 查看群公告（仅群成员，无公告时报错）
const GROUP_ANNOUNCEMENT_GET: CommandSpec = spec(&SpecInput {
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

/// 查看全员禁言状态（仅群成员）
const GROUP_MUTE_ALL_GET: CommandSpec = spec(&SpecInput {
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

/// 社区里正在讨论的话题（跨频道汇总，带回复数与我的订阅状态）
const COMMUNITY_THREADS: CommandSpec = spec(&SpecInput {
    id: "community.threads",
    summary: "社区里正在讨论的话题（跨频道汇总，带回复数与我的订阅状态）",
    params: "{community: string, limit?: number}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Content,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("community", ParamType::Str, "社区 id"),
        Param::opt("limit", ParamType::NonNegativeInt, "条数上限"),
    ],
});

/// 频道角色名单：谁在这个频道里是 owner/moderator/member/guest，含继承标记
const CHANNEL_ROLES: CommandSpec = spec(&SpecInput {
    id: "channel.roles",
    summary: "频道角色名单：谁在这个频道里是 owner/moderator/member/guest，含继承标记",
    params: "{conv: string}",
    capability: Capability::Read,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("conv", ParamType::Str, "频道 id")],
});

/// 我是谁：user_id、昵称、在线设备
const ME_INFO: CommandSpec = spec(&SpecInput {
    id: "me.info",
    summary: "我是谁：user_id、昵称、在线设备",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 我的登录会话（设备/时间），用于排查异地登录
const ME_SESSIONS: CommandSpec = spec(&SpecInput {
    id: "me.sessions",
    summary: "我的登录会话（设备/时间），用于排查异地登录",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 好友列表（我的通讯录，按加入时间排）
const FRIEND_LIST: CommandSpec = spec(&SpecInput {
    id: "friend.list",
    summary: "好友列表（我的通讯录，按加入时间排）",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 待我处理的好友申请（收件向，只含 pending）
const FRIEND_REQUESTS_INCOMING: CommandSpec = spec(&SpecInput {
    id: "friend.requests.incoming",
    summary: "待我处理的好友申请（收件向，只含 pending）",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 我发出去的好友申请（发起向，含已接受/已拒绝）
const FRIEND_REQUESTS_OUTGOING: CommandSpec = spec(&SpecInput {
    id: "friend.requests.outgoing",
    summary: "我发出去的好友申请（发起向，含已接受/已拒绝）",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 发一条文本消息（必须带 idempotency_key，重试不会重复发）
const MSG_SEND: CommandSpec = spec(&SpecInput {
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
        Param::opt("reply_to", ParamType::Str, "引用回复：被引消息的 msg_id（hex）；服务端会校验它属于本会话且未撤回"),
        Param::req("idempotency_key", ParamType::Str, "幂等键"),
        Param::opt("kind", ParamType::Str, "消息类型：text / image / voice（缺省按文本）"),
        Param::opt("media_id", ParamType::Str, "图片/语音媒体 id（kind=image/voice 时）"),
        Param::opt("duration_ms", ParamType::NonNegativeInt, "语音时长（毫秒，可选）"),
        Param::opt("waveform", ParamType::Str, "语音波形摘要（可选）"),
        Param::opt("quote_of", ParamType::Str, "引用消息 msg_id（优先于 reply_to；服务端校验归属且未撤回）"),
    ],
});

/// 把已读游标推到指定 seq（缺省=最新）
const CONV_ACK: CommandSpec = spec(&SpecInput {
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

/// 转发一条消息到另一个会话
const MSG_FORWARD: CommandSpec = spec(&SpecInput {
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

/// 建群并拉入初始成员
const GROUP_CREATE: CommandSpec = spec(&SpecInput {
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

/// 拉人进群
const GROUP_ADD_MEMBER: CommandSpec = spec(&SpecInput {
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

/// 设置/修改群公告（仅群主或管理员）
const GROUP_ANNOUNCEMENT_SET: CommandSpec = spec(&SpecInput {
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

/// 开启/关闭全员禁言（仅群主或管理员，对管理者无效）
const GROUP_MUTE_ALL_SET: CommandSpec = spec(&SpecInput {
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

/// 发起好友申请（同一对象重复提交回 409，不会排第二队）
const FRIEND_REQUEST_CREATE: CommandSpec = spec(&SpecInput {
    id: "friend.request.create",
    summary: "发起好友申请（同一对象重复提交回 409，不会排第二队）",
    params: "{to_user_id?: string, to_handle?: string, to_phone?: string, message?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::opt("to_user_id", ParamType::Str, "要添加的那个人 user_id"),
        Param::opt(
            "to_handle",
            ParamType::Str,
            "目标用户 handle（与 to_user_id/to_phone 三选一）",
        ),
        Param::opt(
            "to_phone",
            ParamType::Str,
            "目标用户手机号（与 to_user_id/to_handle 三选一）",
        ),
        Param::opt(
            "message",
            ParamType::Str,
            "申请附言；不给=只发空附言，服务端限长",
        ),
    ],
});

/// 同意一条好友申请（只有 pending 能被改，重复同意回 409）
const FRIEND_REQUEST_ACCEPT: CommandSpec = spec(&SpecInput {
    id: "friend.request.accept",
    summary: "同意一条好友申请（只有 pending 能被改，重复同意回 409）",
    params: "{req_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "req_id",
        ParamType::Str,
        "申请 id（incoming 列表里的 id 字段）",
    )],
});

/// 拒绝一条好友申请（只有 pending 能被改，重复拒绝回 409）
const FRIEND_REQUEST_DECLINE: CommandSpec = spec(&SpecInput {
    id: "friend.request.decline",
    summary: "拒绝一条好友申请（只有 pending 能被改，重复拒绝回 409）",
    params: "{req_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "req_id",
        ParamType::Str,
        "申请 id（incoming 列表里的 id 字段）",
    )],
});

/// 给好友设置/修改备注（只有自己可见，随时可改）
const FRIEND_REMARK_SET: CommandSpec = spec(&SpecInput {
    id: "friend.remark.set",
    summary: "给好友设置/修改备注（只有自己可见，随时可改）",
    params: "{user_id: string, remark: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("user_id", ParamType::Str, "好友的 user_id"),
        Param::req("remark", ParamType::Str, "备注名（服务端校验长度）"),
    ],
});

/// 删除好友（双向移除、不可撤销，需确认令牌）
const FRIEND_REMOVE: CommandSpec = spec(&SpecInput {
    id: "friend.remove",
    summary: "删除好友（双向移除、不可撤销，需确认令牌）",
    params: "{user_id: string, confirmation_token?: string}",
    capability: Capability::Destructive,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::Required,
    idempotency: Idempotency::None,
    args: &[
        Param::req("user_id", ParamType::Str, "要删除的好友 user_id"),
        Param::opt(
            "confirmation_token",
            ParamType::Str,
            "确认令牌：先 prepare，再把令牌带回来",
        ),
    ],
});

/// 列出我的黑名单（只有自己看得到）
const FRIEND_BLOCK_LIST: CommandSpec = spec(&SpecInput {
    id: "friend.block.list",
    summary: "列出我的黑名单（只有自己看得到）",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 拉黑一个用户（其申请与陌生人消息将被拒绝，需确认令牌）
const FRIEND_BLOCK_ADD: CommandSpec = spec(&SpecInput {
    id: "friend.block.add",
    summary: "拉黑一个用户（其申请与陌生人消息将被拒绝，需确认令牌）",
    params: "{user_id: string, confirmation_token?: string}",
    capability: Capability::Destructive,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::Required,
    idempotency: Idempotency::None,
    args: &[
        Param::req("user_id", ParamType::Str, "要拉黑的 user_id"),
        Param::opt(
            "confirmation_token",
            ParamType::Str,
            "确认令牌：先 prepare，再把令牌带回来",
        ),
    ],
});

/// 解除拉黑（恢复对方发申请与陌生人消息的通道）
const FRIEND_BLOCK_REMOVE: CommandSpec = spec(&SpecInput {
    id: "friend.block.remove",
    summary: "解除拉黑（恢复对方发申请与陌生人消息的通道）",
    params: "{user_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "user_id",
        ParamType::Str,
        "要解除拉黑的 user_id",
    )],
});

/// 查看我的隐私规则（当前：是否允许陌生人发消息请求）
const FRIEND_PRIVACY_GET: CommandSpec = spec(&SpecInput {
    id: "friend.privacy.get",
    summary: "查看我的隐私规则（当前：是否允许陌生人发消息请求）",
    params: "无",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[],
});

/// 设置我的隐私规则（是否允许陌生人发消息请求）
const FRIEND_PRIVACY_SET: CommandSpec = spec(&SpecInput {
    id: "friend.privacy.set",
    summary: "设置我的隐私规则（是否允许陌生人发消息请求）",
    params: "{allow: boolean}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Account,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "allow",
        ParamType::Bool,
        "true = 允许陌生人发消息请求（默认）；false = 直接拒绝",
    )],
});

/// 按实测带宽选一档码率（服务端留余量，三端选到同一档）
const VIDEO_SELECT: CommandSpec = spec(&SpecInput {
    id: "video.select",
    summary: "按实测带宽选一档码率（服务端留余量，三端选到同一档）",
    params: "{video_id: string, kbps: number}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("video_id", ParamType::Str, "视频 id"),
        Param::req(
            "kbps",
            ParamType::NonNegativeInt,
            "实测可用带宽（千比特/秒）",
        ),
    ],
});

/// 点播观看统计：条数 / 独立观众 / 总时长 / 人均时长
const VIDEO_STATS: CommandSpec = spec(&SpecInput {
    id: "video.stats",
    summary: "点播观看统计：条数 / 独立观众 / 总时长 / 人均时长",
    params: "{video_id: string}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("video_id", ParamType::Str, "视频 id")],
});

/// 查一个转码作业的状态与失败原因
const VIDEO_JOB_GET: CommandSpec = spec(&SpecInput {
    id: "video.job.get",
    summary: "查一个转码作业的状态与失败原因",
    params: "{job_id: string}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("job_id", ParamType::Str, "作业 id")],
});

/// 文件中心：按分类/文件夹翻页列出我能看到的文件与附件
const MEDIA_FILES_LIST: CommandSpec = spec(&SpecInput {
    id: "media.files.list",
    summary: "文件中心：按分类/文件夹翻页列出我能看到的文件与附件",
    params: "{category?: string, folder?: string, sort?: string, cursor?: string, limit?: number}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::opt(
            "category",
            ParamType::Str,
            "分类（如 file/image/video/voice，服务端定义）",
        ),
        Param::opt("folder", ParamType::Str, "文件夹（服务端定义）"),
        Param::opt("sort", ParamType::Str, "排序：recent（默认）/ name / size"),
        Param::opt("cursor", ParamType::Str, "上一页给的续页游标"),
        Param::opt(
            "limit",
            ParamType::NonNegativeInt,
            "本页条数（服务端有上限）",
        ),
    ],
});

/// 查一个上传会话的状态（进度、是否秒传完成、过期时间）
const MEDIA_UPLOAD_GET: CommandSpec = spec(&SpecInput {
    id: "media.upload.get",
    summary: "查一个上传会话的状态（进度、是否秒传完成、过期时间）",
    params: "{upload_id: string}",
    capability: Capability::Read,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "upload_id",
        ParamType::Str,
        "上传会话 id（up_ 前缀）",
    )],
});

/// 提交一个本地视频文件转码（读本地路径，上传后入队）
const VIDEO_JOB_CREATE: CommandSpec = with_host(
    spec(&SpecInput {
        id: "video.job.create",
        summary: "提交一个本地视频文件转码（读本地路径，上传后入队）",
        params: "{path: string, callback_url?: string}",
        capability: Capability::Write,
        needs_conv: false,
        scope: ScopeClass::Media,
        confirmation: Confirmation::None,
        idempotency: Idempotency::None,
        args: &[
            Param::req("path", ParamType::Str, "本地文件路径"),
            Param::opt("callback_url", ParamType::Str, "完成后回调地址"),
        ],
    }),
    HostCapability::FilePicker,
);

/// 重试一个失败的转码作业（同一条作业，不新建）
const VIDEO_JOB_RETRY: CommandSpec = spec(&SpecInput {
    id: "video.job.retry",
    summary: "重试一个失败的转码作业（同一条作业，不新建）",
    params: "{job_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("job_id", ParamType::Str, "作业 id")],
});

/// 上报一次观看心跳（本次新增时长必须为正）
const VIDEO_VIEW_REPORT: CommandSpec = spec(&SpecInput {
    id: "video.view.report",
    summary: "上报一次观看心跳（本次新增时长必须为正）",
    params: "{video_id: string, viewer: string, watched_ms: number, position_ms?: number, completed?: boolean, session_id?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("video_id", ParamType::Str, "视频 id"),
        Param::req("viewer", ParamType::Str, "观众 user_id"),
        Param::req("watched_ms", ParamType::NonNegativeInt, "本次新增观看时长"),
        Param::opt("position_ms", ParamType::NonNegativeInt, "当前播放位置"),
        Param::opt("completed", ParamType::Bool, "是否看完"),
        Param::opt("session_id", ParamType::Str, "播放会话 id"),
    ],
});

/// 开一个上传会话（声明 digest 命中已有对象时秒传完成）
const MEDIA_UPLOAD_START: CommandSpec = spec(&SpecInput {
    id: "media.upload.start",
    summary: "开一个上传会话（声明 digest 命中已有对象时秒传完成）",
    params: "{purpose: string, name: string, size: number, mime: string, digest?: string, duration_ms?: number, waveform?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("purpose", ParamType::Str, "用途：attachment / avatar / sticker / voice / video / file / backup / derived（服务端校验）"),
        Param::req("name", ParamType::Str, "文件名"),
        Param::req("size", ParamType::NonNegativeInt, "声明大小（字节）"),
        Param::req("mime", ParamType::Str, "MIME 类型"),
        Param::opt("digest", ParamType::Str, "内容 SHA-256（hex）：填了才有秒传快路径，服务端会核对"),
        Param::opt("duration_ms", ParamType::NonNegativeInt, "语音/视频时长（毫秒，可选）：purpose=voice/video 时随 UploadStart 一并提交"),
        Param::opt("waveform", ParamType::Str, "语音波形采样（服务端只存摘要，用于气泡占位宽度；可选）"),
    ],
});

/// 上传一个分片（v1 可续传：PUT /api/v1/uploads/{id}/chunks?offset=N，原始字节 body + 可选 x-chunk-sha256）
const MEDIA_UPLOAD_PART: CommandSpec = spec(&SpecInput {
    id: "media.upload.part",
    summary: "上传一个分片（v1 可续传：PUT /api/v1/uploads/{id}/chunks?offset=N，原始字节 body + 可选 x-chunk-sha256）",
    params: "{upload_id: string, offset: number, sha256?: string, data_base64?: string, file?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("upload_id", ParamType::Str, "上传会话 id（up_ 前缀，来自 media.upload.start）"),
        Param::req("offset", ParamType::NonNegativeInt, "本片在整文件中的字节偏移；服务端按 offset 顺序写入，重复 offset 且摘要一致时幂等重放"),
        Param::opt("sha256", ParamType::Str, "本片 SHA-256 hex（可选）；非空时执行器带 x-chunk-sha256 头，服务端校验不符返回 400"),
        Param::opt("data_base64", ParamType::Str, "分片原始字节的 base64（JSON/CLI 传参惯例；与 file 二选一）"),
        Param::opt("file", ParamType::Str, "本地分片文件路径（CLI 可用 --file <path> 传入，--file - 表示从 stdin 读；执行器读取原始字节；与 data_base64 二选一）"),
    ],
});

/// 确认上传完成（分片传齐后落对象；未完成前对象不可引用）
const MEDIA_UPLOAD_COMPLETE: CommandSpec = spec(&SpecInput {
    id: "media.upload.complete",
    summary: "确认上传完成（分片传齐后落对象；未完成前对象不可引用）",
    params: "{upload_id: string, digest?: string, duration_ms?: number, waveform?: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("upload_id", ParamType::Str, "上传会话 id（up_ 前缀）"),
        Param::opt(
            "digest",
            ParamType::Str,
            "期望的内容 SHA-256（hex，可选，服务端核对）",
        ),
        Param::opt(
            "duration_ms",
            ParamType::NonNegativeInt,
            "语音/视频时长（毫秒，可选）：与 start 一致时随完成请求复核",
        ),
        Param::opt(
            "waveform",
            ParamType::Str,
            "语音波形采样（可选）：与 start 一致时随完成请求复核",
        ),
    ],
});

/// 取消一个未完成的上传会话（释放其分片与配额）
const MEDIA_UPLOAD_CANCEL: CommandSpec = spec(&SpecInput {
    id: "media.upload.cancel",
    summary: "取消一个未完成的上传会话（释放其分片与配额）",
    params: "{upload_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "upload_id",
        ParamType::Str,
        "上传会话 id（up_ 前缀）",
    )],
});

/// 为有权读的对象签发短期下载授权（带过期时间）
const MEDIA_OBJECT_ACCESS: CommandSpec = spec(&SpecInput {
    id: "media.object.access",
    summary: "为有权读的对象签发短期下载授权（带过期时间）",
    params: "{object_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "object_id",
        ParamType::Str,
        "对象 id（内容 digest）",
    )],
});

/// 撤销一个对象已签发的全部下载授权（旧链接立即失效）
const MEDIA_OBJECT_REVOKE: CommandSpec = spec(&SpecInput {
    id: "media.object.revoke",
    summary: "撤销一个对象已签发的全部下载授权（旧链接立即失效）",
    params: "{object_id: string}",
    capability: Capability::Write,
    needs_conv: false,
    scope: ScopeClass::Media,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req(
        "object_id",
        ParamType::Str,
        "对象 id（内容 digest）",
    )],
});

/// 把成员移出群（不可撤销）
const GROUP_KICK: CommandSpec = spec(&SpecInput {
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

/// 撤回一条消息（他人消息需管理员）
const MSG_RECALL: CommandSpec = spec(&SpecInput {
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

/// 发送秘密聊天 E2EE 密文（服务端不接触明文）
const MSG_SECRET_SEND: CommandSpec = spec(&SpecInput {
    id: "msg.secret.send",
    summary: "发送秘密聊天 E2EE 密文（服务端不接触明文）",
    params: "{conv: string, peer: string, sender_device: string, pre_key: boolean, body: string, idempotency_key: string}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::Required,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::req("peer", ParamType::Str, "接收方 user id"),
        Param::req("sender_device", ParamType::Str, "发送设备标识"),
        Param::req("pre_key", ParamType::Bool, "是否建立会话的预密钥消息"),
        Param::req("body", ParamType::Str, "密文正文"),
        Param::req("idempotency_key", ParamType::Str, "幂等键"),
    ],
});

/// 发送在线瞬态 typing 信号（不落库）
const MSG_TYPING: CommandSpec = spec(&SpecInput {
    id: "msg.typing",
    summary: "发送在线瞬态 typing 信号（不落库）",
    params: "{conv: string}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[Param::req("conv", ParamType::Str, "会话 id")],
});

/// 发送已读回执到指定消息
const MSG_RECEIPT_READ: CommandSpec = spec(&SpecInput {
    id: "msg.receipt.read",
    summary: "发送已读回执到指定消息",
    params: "{conv: string, msg_id: string}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::None,
    args: &[
        Param::req("conv", ParamType::Str, "会话 id"),
        Param::req("msg_id", ParamType::Str, "已读上界消息 id"),
    ],
});

/// 合并转发多条消息到另一个会话
const MSG_FORWARD_MERGE: CommandSpec = spec(&SpecInput {
    id: "msg.forward.merge",
    summary: "合并转发多条消息到另一个会话",
    params: "{to_conv: string, msg_ids: string[], idempotency_key: string}",
    capability: Capability::Write,
    needs_conv: true,
    scope: ScopeClass::Conversation,
    confirmation: Confirmation::None,
    idempotency: Idempotency::Required,
    args: &[
        Param::req("to_conv", ParamType::Str, "目标会话"),
        Param::req("msg_ids", ParamType::StrList, "要合并转发的消息 id 列表"),
        Param::req("idempotency_key", ParamType::Str, "幂等键"),
    ],
});
