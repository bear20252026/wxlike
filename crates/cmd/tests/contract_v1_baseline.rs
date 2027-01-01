//! **contract-v1 基线冻结**（#314）。
//!
//! 这个文件是"冻结"的**机器可读形态**：基线数字、命令 id 全集、覆盖表统计，
//! 全部写成断言。想动基线的人必须先动这里，改动会立刻在 CI 里显形。
//!
//! ## 基线数字的出处
//! issue 正文与评论都列了数字，**以评论为准**（正文是初稿）：
//! * `https://github.com/bear20252026/wxlike/issues/314#issuecomment-6459035844`
//!   的更正评论逐条对 main 核实："26 条命令、64 条覆盖表 26/33/5、元工具 4 vs 3、
//!   params-DTO 无自动比对，四条全对"；本文件就是照着这四个数写的。
//! * 最后一条评论（副作用更正）把验收口径改成
//!   "v1 基线 = 原 26 条 + 本卡纳入的 N 条，automated / blocked / host_only 按新基线重算"。
//!   **本卡的边界禁止加新命令**（钱包 / 账户 / 媒体的候选 id 由 G00-02 定名、
//!   并要先过 #315 的幂等与确认复核），所以 #314 当时 N = 0。
//!   **`#316` 是第一次把 N 抬高**：relations 第一批 6 条好友命令
//!   （`friend.list` / `friend.requests.incoming` / `friend.requests.outgoing` /
//!   `friend.request.create` / `friend.request.accept` / `friend.request.decline`），
//!   逐域数字与生成面 SHA 一起按新基线重算，理由写在
//!   `GENERATED_SURFACE_SHA256` 的注释与那次提交的信息里。
//!   扩大基线时把下面几个常量一起改，并按该评论第 4 条同步 `#322` 总览与
//!   Wiki《开发顺序清单》。
//!
//! ## 冻结后规则（写在代码里，免得只活在评论里）
//! 1. `id` 不改名、不删除（`CommandSpec` 的注释同一条：改名 = 破坏兼容）；
//! 2. 字段只增不改语义；
//! 3. 新增 id 只走 v1.x，且必须同步登记 `crates/cmd/data/domains.json`
//!    ——`domains::tests::every_command_is_mapped_exactly_once` 已经在守这一条。

use std::collections::BTreeMap;

use wxlike_cmd::catalog;
use wxlike_cmd::domains::{entries, EntryState};

/// contract-v1 冻结的命令数（评论核实的第 1 条）。
/// `#316` 扩基线：26（#314 冻结）+ 6 条 relations 好友命令 = 32；
/// `#317` 再扩：+ 7 条 relations 第二批命令 = 39；
/// `#318` 再扩：+ 3 条群管理命令 = 42；`#319` 再扩：+ 7 条媒体命令 = 49；
/// `#318` 缺口收口再扩：+ 1 条全员禁言状态查询命令 = **50**（platform 同步
/// 补 `GET /api/groups/{id}/mute-all` 读取端点，缺口不再是缺口）。
/// 媒体分片上传执行链接入：+ 1 条 `media.upload.part` = **51**（CLI `--file`
/// 切片同步契约；该命令的覆盖入口登记在 `data/entries/media.json`）。
const BASELINE_COMMANDS: usize = 55;
/// contract-v1 冻结的入口条数（评论核实的第 2 条）。
/// `#316`：64 + 新增 4 条 relations 入口（2 条 blocked 翻成 automated，
/// 另外 4 条命令各需一条自己的入口）= 68；
/// `#317`：68 + 5（`备注与删除好友`、`黑名单与隐私规则` 两条 blocked
/// 各拆成多条 automated：2 条翻转就地占 2 条，另 5 条命令各加一条）= 73；
/// `#318`：73 + 3（`群公告与全员禁言` 一条 blocked 拆成 3 条 automated
/// + 1 条 blocked——全员禁言状态查询无服务端读取端点，缺口保留）= 76；
///
/// 最后一笔是 `#319`：加 5 条（media 两条 blocked 拆成七条 automated，其中两条翻转就地、其余新加）= **81**。
/// `media.upload.part` 分片上传补登记一条 automated 入口 = **82**。
const BASELINE_ENTRIES: usize = 86;
/// 覆盖表的三态基线：automated / blocked / host_only（评论核实的第 2 条）。
/// `#316`：automated 26→32（六条新命令各登记一次）、blocked 33→31
/// （翻掉的是 `好友列表与新朋友`、`好友申请处理` 两条，G02 #108），
/// host_only 5 不变——32+31+5 = 68 = 入口总数。
/// `#317`：automated 32→39（七条新命令各登记一次）、blocked 31→29
/// （翻掉 `备注与删除好友`、`黑名单与隐私规则` 两条，同为 G02 #108）。
/// `#318`：automated 39→42（三条新命令各登记一次）、blocked 29 不变
/// （翻掉 `群公告与全员禁言` 一条、新增 `全员禁言状态查询` 缺口一条）。
/// `#319`：automated 42→49（七条新命令各登记一次）、blocked 29→27
/// （翻掉 `文件中心与消息附件`、`上传会话与对象权限` 两条，G04）。
/// `#318` 缺口收口：automated 49→50、blocked 27→26（翻掉
/// `全员禁言状态查询` 一条，入口总数不变——它本就在表里占着一条）。
/// `media.upload.part` 新增一条 automated 入口：automated 50→51（blocked/host 不变）。
const BASELINE_AUTOMATED: usize = 55;
const BASELINE_BLOCKED: usize = 26;
const BASELINE_HOST_ONLY: usize = 5;
/// 业务域个数（`domains.json` 的 domains 数组）。
const BASELINE_DOMAINS: usize = 8;

/// 命令 id 全集**与顺序**。catalog 顺序也是输出顺序（CLI 帮助、`tools/list`
/// 都按它排），所以顺序一并钉住。
const BASELINE_IDS: [&str; BASELINE_COMMANDS] = [
    "conv.list",
    "conv.unread",
    "conv.history",
    "conv.sync",
    "msg.list",
    "msg.search",
    "msg.get",
    "group.members",
    "group.info",
    "group.announcement.get",
    "group.mute_all.get",
    "community.threads",
    "channel.roles",
    "me.info",
    "me.sessions",
    "friend.list",
    "friend.requests.incoming",
    "friend.requests.outgoing",
    "msg.send",
    "conv.ack",
    "msg.forward",
    "group.create",
    "group.add_member",
    "group.announcement.set",
    "group.mute_all.set",
    "friend.request.create",
    "friend.request.accept",
    "friend.request.decline",
    "friend.remark.set",
    "friend.remove",
    "friend.block.list",
    "friend.block.add",
    "friend.block.remove",
    "friend.privacy.get",
    "friend.privacy.set",
    "video.select",
    "video.stats",
    "video.job.get",
    "media.files.list",
    "media.upload.get",
    "video.job.create",
    "video.job.retry",
    "video.view.report",
    "media.upload.start",
    "media.upload.part",
    "media.upload.complete",
    "media.upload.cancel",
    "media.object.access",
    "media.object.revoke",
    "group.kick",
    "msg.recall",
    "msg.secret.send",
    "msg.typing",
    "msg.receipt.read",
    "msg.forward.merge",
];

/// 按业务域分组的 id 清单：#316/#317/#318/#319 各自独占一组时，
/// 新增落点与"这一组现在有几条"先看这里。
fn ids_by_domain() -> BTreeMap<&'static str, Vec<&'static str>> {
    let mut map: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for spec in catalog::CATALOG {
        map.entry(spec.cli_path().0).or_default().push(spec.id);
    }
    map
}

#[test]
fn contract_v1_command_count_is_frozen() {
    assert_eq!(
        catalog::CATALOG.len(),
        BASELINE_COMMANDS,
        "基线命令数变了：加命令属 v1.x（走 #315 复核 + 同步 domains.json），\
         删/改名属 v2，都不许悄悄做"
    );
}

#[test]
fn contract_v1_ids_are_frozen_verbatim() {
    let ids: Vec<&str> = catalog::CATALOG.iter().map(|s| s.id).collect();
    assert_eq!(ids, BASELINE_IDS.to_vec(), "id 是外部契约：改名即破坏兼容");
}

/// id 的三个派生名字一起钉住：MCP 工具名、action_id、资源 URI。
/// 它们各有一处消费方（MCP 客户端缓存工具名 / 审计与契约 / 资源面），
/// 只钉 id 的话，改映射规则也能把外部契约换掉。
#[test]
fn contract_v1_derived_names_are_frozen() {
    for id in BASELINE_IDS {
        let spec = catalog::get(id).unwrap_or_else(|| panic!("catalog 少了 {id}"));
        assert_eq!(spec.action_id(), id, "{id} 的 action_id 必须就是 id");
        assert_eq!(
            spec.tool_name(),
            id.replace('.', "-"),
            "{id} 的 MCP 工具名规则：`.` → `-`"
        );
        assert_eq!(
            spec.resource_uri(),
            format!("wxlike://actions/{id}"),
            "{id} 的资源 URI"
        );
    }
    assert!(
        BASELINE_IDS.iter().all(|id| !id.contains('-')),
        "id 里出现 `-` 会让工具名映射不再单射"
    );
}

/// 类型闸门的一条 catalog 侧不变量：**钱与管理动作只能由人本人做**。
///
/// `ScopeClass::Payment` 与 `Admin` 这两类在 catalog 里至今一条命令都没有
/// （G06 的钱包、G13/G14 的后台都还挂在覆盖表的 `blocked` 上），所以这条
/// 当下**必然空跑**——它守的不是现在，是"以后有人加 `wallet.transfer` 或
/// `admin.ban` 时忘了标第三级"。空跑不等于假：能咬的部分由
/// `crates/cmd/tests/human_only_channel.rs` 用合成命令实测，那边断言的是
/// 闸门本身，不是这条数字。
#[test]
fn payment_and_admin_commands_are_human_only() {
    for spec in catalog::CATALOG {
        if matches!(
            spec.scope,
            catalog::ScopeClass::Payment | catalog::ScopeClass::Admin
        ) {
            assert_eq!(
                spec.confirmation,
                catalog::Confirmation::HumanOnly,
                "{} 是 {} 类命令：必须标 HumanOnly，不能让无人值守通道凭令牌执行",
                spec.id,
                spec.scope.as_str()
            );
        }
    }
}

/// `HumanOnly` 不许用在只读命令上。
///
/// 只读是 agent 的眼睛：把它锁起来既没有安全收益（读不到就退化成"让人截图
/// 给它看"，反而更不可控），又立刻打掉可诊断性——`wxlike policy` 的自查表
/// 会变成一整屏"通道拒绝"，人就再也不看这张表了。真需要限制读取时，
/// 走 scope，不走确认等级。
#[test]
fn human_only_is_never_a_read_command() {
    for spec in catalog::CATALOG {
        if spec.confirmation.is_human_only() {
            assert_ne!(
                spec.capability,
                catalog::Capability::Read,
                "{} 是只读命令：HumanOnly 该用在写与破坏性动作上",
                spec.id
            );
        }
    }
}

#[test]
fn contract_v1_coverage_table_is_frozen() {
    let table = wxlike_cmd::domains::table();
    assert_eq!(table.domains.len(), BASELINE_DOMAINS, "业务域个数");
    assert_eq!(entries().len(), BASELINE_ENTRIES, "入口条数");

    let mut automated = 0;
    let mut blocked = 0;
    let mut host_only = 0;
    for entry in entries() {
        match &entry.state {
            EntryState::Command(_) => automated += 1,
            EntryState::Blocked { .. } => blocked += 1,
            EntryState::Host(_) => host_only += 1,
        }
    }
    assert_eq!(automated, BASELINE_AUTOMATED, "automated 条数");
    assert_eq!(blocked, BASELINE_BLOCKED, "blocked 条数");
    assert_eq!(host_only, BASELINE_HOST_ONLY, "host_only 条数");
    assert_eq!(
        automated + blocked + host_only,
        entries().len(),
        "三态之和必须等于入口总数"
    );
}

/// `summary()` 是给 `wxlike coverage` / 自查页 / 文档读的那一份，
/// 必须与手工点数一致——评论里专门警告过"汇总数字按实际翻转重算，
/// 不得直接写 54 / 30 / 5"，所以这里把两处绑在一起。
#[test]
fn contract_v1_summary_agrees_with_the_table() {
    let s = wxlike_cmd::domains::summary();
    assert_eq!(s["commands"], BASELINE_COMMANDS, "{s}");
    assert_eq!(s["entries"], BASELINE_ENTRIES, "{s}");
    assert_eq!(s["automated"], BASELINE_AUTOMATED, "{s}");
    assert_eq!(s["blocked"], BASELINE_BLOCKED, "{s}");
    assert_eq!(s["host_only"], BASELINE_HOST_ONLY, "{s}");
    assert_eq!(s["domains"], BASELINE_DOMAINS, "{s}");
}

/// 逐域的入口分布：冻结的不只是总数，还有"哪个域有几条"。
/// 翻一条 blocked 成 automated 时这里会指出是哪个域动了。
#[test]
fn contract_v1_entries_per_domain_are_frozen() {
    let want: &[(&str, usize)] = &[
        ("admin", 5),
        ("content", 7),
        // #319：media 由 10 涨到 15（两条 blocked 拆成 7 条 automated）
        ("media", 16),
        // B2：messaging 由 22 涨到 26（秘密密文/typing/已读回执/合并转发各一条入口）
        ("messaging", 26),
        ("miniprogram", 4),
        ("payment", 5),
        // #316：relations 由 10 条入口涨到 14（6 条新命令各一条入口，
        // 其中 2 条是把原 blocked 翻成 automated）；
        // #317：再涨到 19（7 条新命令各一条入口，其中 2 条是拆分翻转）
        ("relations", 19),
        ("service", 4),
    ];
    let mut got: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in entries() {
        *got.entry(entry.domain.as_str()).or_default() += 1;
    }
    let pairs: Vec<(&str, usize)> = got.iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(pairs, want.to_vec(), "逐域入口数：{pairs:?}");
}

/// 逐域的 catalog 命令数（后续四张卡各占一域时，这是各自的落点与基数）。
/// `#316` 多出一个 `friend` 域（G00-02 若定名成别的，改这里与 catalog 一起改）。
#[test]
fn contract_v1_commands_per_domain_are_frozen() {
    let want: &[(&str, usize)] = &[
        ("channel", 1),
        ("community", 1),
        ("conv", 5),
        ("friend", 13),
        ("group", 9),
        ("me", 2),
        ("media", 8),
        ("msg", 10),
        ("video", 6),
    ];
    let pairs: Vec<(&str, usize)> = ids_by_domain().iter().map(|(k, v)| (*k, v.len())).collect();
    assert_eq!(pairs, want.to_vec(), "逐域命令数：{pairs:?}");
}

/// 元工具口径（#314 第 3 条）：以代码为准是 **4 个**，不是 3 个。
/// 证据：`crates/mcp/src/server.rs` 的
/// `const META_TOOLS: [&str; 4] = ["im_list_commands", "im_execute", "im_inspect", "im_jobs"]`，
/// 另有 `crates/mcp/tests/stdio_surface.rs` 断言 `tools/list` 的面 = 命令 + 元工具。
/// 这里守的是**命令面那 51 条**（#314 冻的 26 条 + #316 的 6 条 + #317 的 7 条 + #318 的 3 条 + #319 的 7 条 + #318 缺口收口的 1 条 + 媒体分片上传 1 条）：
/// `tools/list` = 元工具 + catalog 全量，所以 catalog 一变，
/// MCP 侧的三处数字（`stdio_surface.rs` 的面、`server.rs` 的单测、
/// `tools_list_snapshot.rs` 的逐字节基线）与 CLI 侧的四处
/// （`crates/cli/tests/cli_surface.rs`）都要跟着改。
#[test]
fn contract_v1_tool_surface_is_commands_plus_meta() {
    const META_TOOLS: [&str; 4] = ["im_list_commands", "im_execute", "im_inspect", "im_jobs"];
    let surface = META_TOOLS.len() + catalog::CATALOG.len();
    assert_eq!(surface, 59, "tools/list 的面：55 条命令 + 4 个元工具");
    assert_eq!(
        catalog::CATALOG.len(),
        BASELINE_COMMANDS,
        "命令面变了就得同步 crates/mcp/tests/stdio_surface.rs 与 tools_list_snapshot.rs"
    );
}

/// **逐字节冻结生成面**：把 26 条命令的 MCP 工具定义（含 JSON Schema）、
/// CLI 帮助、覆盖表报告串成一段文本，钉一个 SHA-256。
///
/// 为什么钉摘要而不是钉文件：这四个产物都是**运行时从 catalog 生成**的，
/// 没有落盘的快照可比。`serde_json::Map` 不带 `preserve_order`，键序按
/// 字典序排，所以同一份声明永远生成同一串字节。
///
/// 这张摘要就是 #314 第 4 条（catalog / domains 按域拆文件）的验收门：
/// **拆完必须还是这一串字节**，变了就说明拆分动了行为。
/// 真的要动基线（加命令 / 改参数 / 改说明）时，这里是唯一的改点，
/// 改它等于对外宣告 contract-v1 的表面变了——评审躲不过去。
#[test]
fn contract_v1_generated_surface_digest_is_frozen() {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    for spec in catalog::CATALOG {
        hasher.update(spec.id.as_bytes());
        hasher.update(b"\n");
        hasher.update(catalog::tool_definition(spec).to_string().as_bytes());
        hasher.update(b"\n");
        hasher.update(catalog::schema_of(spec).to_string().as_bytes());
        hasher.update(b"\n");
    }
    hasher.update(catalog::cli_help(None).as_bytes());
    hasher.update(b"\n");
    for domain in catalog::domains() {
        hasher.update(catalog::cli_help(Some(domain)).as_bytes());
        hasher.update(b"\n");
    }
    hasher.update(wxlike_cmd::domains::report().to_string().as_bytes());
    hasher.update(b"\n");
    hasher.update(wxlike_cmd::domains::render().as_bytes());
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        digest, GENERATED_SURFACE_SHA256,
        "生成面（MCP 工具定义 / JSON Schema / CLI 帮助 / 覆盖表报告）变了。\
         拆分文件不该动它；动了就是 contract-v1 的表面变了"
    );
}

/// `contract_v1_generated_surface_digest_is_frozen` 的基线摘要。
/// 来历：#314 拆分前用同一算法实测得到，拆后逐字节不变（`8a871793…`）。
/// #315 那次翻新（`af033442…`）动了 4 处，全是"声明与代码不一致"的撤销/接线，
/// 没有新增命令：
/// 1. `group.members`：`after_user`/`limit` 从装饰变成**真接线的游标翻页**
///    （执行器 `members_page` 切页），summary 与参数说明随之改口径；
/// 2. `msg.get`：撤销 `confirmation_token` 参数——读命令的令牌根本签发不出来，
///    留着等于骗调用方"要先确认"（见 catalog.rs 该条目注释）；
/// 3. `group.add_member`：撤销 `idempotency_key` 参数——执行器没发、服务端
///    `add_members` 不读头，天然幂等靠 `PRIMARY KEY (group_id, user_id)`
///    去重（见 catalog.rs 该条目注释）；
/// 4. `msg.send`：撤销 `reply_to` 参数——HTTP 面（`SendBody`）没有这个字段，
///    透传是 #315 提的 server 诉求，补上后再把声明加回来。
///
/// **本次翻新（#316，逐条理由）**——`af033442…` → `7916c7d5…`。
/// 表面变了 6 条**新增命令的声明**（#314 规则第 3 条：新增 id 走 v1.x，
/// 且必须同步登记覆盖表），原 26 条的声明**一个字节都没改**
/// （对照：`git show` 里 catalog.rs 的改动只有插入与新注释，没有改旧条目）：
/// 1. 新增 `friend.list` → `GET /api/friends`，无参数；
/// 2. 新增 `friend.requests.incoming` → `GET /api/friends/requests/incoming`，无参数；
/// 3. 新增 `friend.requests.outgoing` → `GET /api/friends/requests/outgoing`，无参数；
/// 4. 新增 `friend.request.create` → `POST /api/friends/requests`，
///    参数 `{to_user_id: string, message?: string}`；
/// 5. 新增 `friend.request.accept` → `POST /api/friends/requests/{req_id}/accept`，
///    参数 `{req_id: string}`；
/// 6. 新增 `friend.request.decline` → `POST /api/friends/requests/{req_id}/decline`，
///    参数 `{req_id: string}`。
///
/// **本次翻新（#331，逐条理由）**——`7916c7d5…` → `515ea9bb…`。
/// 只动一条命令的一个参数，是 #315 第 4 条撤销的**回接**：
/// `msg.send` 加回可选参数 `reply_to?: string`（引用回复，被引消息的
/// hex `msg_id`）。撤销时的前提「HTTP 面 `SendBody` 没有这个字段」已被
/// #331 第 1 条消除（#334 合入：`SendBody.quote_of` + 落库前校验），
/// 执行器同步接线（`reply_to` → body 的 `quote_of`）；服务端真面用例在
/// `crates/server/tests/send_quote_of.rs`，执行器透传用例
/// `msg_send_forwards_reply_to_as_quote_of`。命令数、其余命令声明、
/// 覆盖表条数都不变。
///
/// 三条派生影响都是上面六条的必然结果，不是额外改动：
/// CLI 总表多出 6 行、域名列表多出 `friend`、
/// 覆盖表报告与渲染表格多出 6 条 automated 入口（`data/entries/relations.json`
/// 由 10 条涨到 14 条：2 条 blocked 翻 automated + 4 条新入口）。
///
/// **本次翻新（#317，逐条理由）**——`515ea9bb…` → `e856d03d…`。
/// 表面变了 7 条**新增命令的声明**（relations 第二批，#314 规则第 3 条），
/// 原 32 条的声明一个字节都没改：
/// 1. 新增 `friend.remark.set` → `PUT /api/friends/{user_id}/remark`，
///    参数 `{user_id, remark}`，Write/None/None（状态赋值天然幂等）；
/// 2. 新增 `friend.remove` → `DELETE /api/friends/{user_id}`，
///    参数 `{user_id, confirmation_token?}`——删除双向不可撤销，
///    `Destructive` + `Confirmation::Required`（#317 验收口径）；
/// 3. 新增 `friend.block.list` → `GET /api/blocks`，无参数，Read；
/// 4. 新增 `friend.block.add` → `PUT /api/blocks/{user_id}`，
///    参数 `{user_id, confirmation_token?}`——拉黑是前置闸门，
///    `Destructive` + `Confirmation::Required`；
/// 5. 新增 `friend.block.remove` → `DELETE /api/blocks/{user_id}`，
///    Write/None（恢复通道不套确认）；
/// 6. 新增 `friend.privacy.get` → `GET /api/settings/strangers`，Read；
/// 7. 新增 `friend.privacy.set` → `PUT /api/settings/strangers`，
///    参数 `{allow: boolean}`（与服务端请求体同名），Write/None/None。
///
/// 派生影响：CLI 总表多出 7 行；覆盖表 relations 由 14 条涨到 19 条
/// （`备注与删除好友`、`黑名单与隐私规则` 两条 blocked 拆成 7 条
/// automated），全局 automated 32→39、blocked 31→29、entries 68→73。
///
/// **本次翻新（#318，逐条理由）**——`e856d03d…` → `a0a871f5…`。
/// 表面变了 3 条**新增命令的声明**（群管理，#314 规则第 3 条），
/// 原 39 条的声明一个字节都没改：
/// 1. 新增 `group.announcement.get` → `GET /api/groups/{conv}/announcement`，
///    参数 `{conv}`，Read（服务端成员校验）；
/// 2. 新增 `group.announcement.set` → `PUT` 同路径，参数
///    `{conv, text, media_id?}`，Write/None/None（upsert 状态赋值）；
/// 3. 新增 `group.mute_all.set` → `PUT /api/groups/{conv}/mute-all`，
///    参数 `{conv, on: boolean}`，Write/None/None（UPDATE 绝对值）。
///    注意：**没有** `group.mute_all.get`——服务端无读 `all_muted` 的
///    端点，缺口记在 #318 评论与覆盖表 `全员禁言状态查询`（blocked，G03 #121）。
///
/// 派生影响：CLI 总表多出 3 行；覆盖表 messaging 由 19 条涨到 22 条
/// （`群公告与全员禁言` 拆成 3 条 automated + 1 条 blocked），
/// 全局 automated 39→42、blocked 29 不变、entries 73→76。
/// **本次翻新（#319，逐条理由）**——`a0a871f5…` → `a625eacb…`。
/// 表面变了 7 条**新增命令的声明**（媒体对象，#314 规则第 3 条），
/// 原 42 条的声明一个字节都没改，且按清单要求与 `video.*` 分域计数：
/// 1. 新增 `media.files.list` → `GET /api/v1/files`，Read/Media；
/// 2. 新增 `media.upload.get` → `GET /api/v1/uploads/{upload_id}`，Read；
/// 3. 新增 `media.upload.start` → `POST /api/v1/uploads`，Write
///    （参数 `{purpose, name, size, mime, digest?}` 与服务端
///    `UploadStart` DTO 逐字对齐，media_surface 用例钉死）；
/// 4. 新增 `media.upload.complete` / `media.upload.cancel` →
///    `POST .../complete|cancel`，Write；
/// 5. 新增 `media.object.access` / `media.object.revoke` →
///    `POST /api/v1/objects/{object_id}/access|revoke`，Write
///    （签发带过期的授权凭据 / 以 epoch 递增撤销）。
///    注意：服务端面在 `crates/features/media`（/api/v1），不是
///    platform 的直传面（`/api/media`）——两套并存，前者才是本卡
///    对象（勘察纠正已记在 #319 评论）。分片 PUT 与下载字节流是
///    宿主数据面，不进命令面。
///
/// 派生影响：CLI 总表多出 7 行；覆盖表 media 由 10 条涨到 15 条
/// （`文件中心与消息附件`、`上传会话与对象权限` 两条 blocked 拆成
/// 7 条 automated），全局 automated 42→49、blocked 29→27、
/// entries 76→81。
/// **本次翻新（#318 缺口收口，逐条理由）**——`a625eacb…` → `593367fc…`。
/// 表面只变了 1 条**新增命令的声明**（#314 规则第 3 条），原 49 条的
/// 声明一个字节都没改：
/// 1. 新增 `group.mute_all.get` → `GET /api/groups/{id}/mute-all`，
///    Read/Conversation。服务端端点是本批与命令同批补的（platform
///    `all_muted()` 域方法 + 仅成员的 GET 处理器，与公告读取同一道
///    门）；#318 节里"没有 `group.mute_all.get`"的表述自此失效，
///    那是当时的事实、不是永久约束（原文保留作历史）。
///
/// 派生影响：CLI 总表多出 1 行；覆盖表条目总数不变（`全员禁言状态
/// 查询` 本就在表里），全局 automated 49→50、blocked 27→26。
///
/// **本次翻新（CLI `--file` 字节源 flag，逐条理由）**——`593367fc…` → `e86402c0…`。
/// 生成面变化来自两处：
/// 1. `media.upload.part` 已在执行链 WIP 中注册进 CATALOG（MCP 工具定义、
///    JSON Schema、CLI 帮助均新增该命令的生成字节；命令计数/覆盖表基线的同步
///    属该命令注册的独立契约动作，不在本卡 `--file` 切片内）；
/// 2. 本卡给 `media.upload.part` 的 `file` 参数说明补上 CLI 专属 flag
///    `--file <path>`（`--file -` 读 stdin）的用法，CLI 域帮助与 JSON Schema
///    description 随之变化。
///
/// 未新增/删除命令 id，未改任何参数名与类型。
///
/// **本次翻新（`media.upload.part` 契约收口，逐条理由）**——`e86402c0…` → `0ba65fbc…`。
/// 命令声明（MCP 工具定义 / JSON Schema / CLI 帮助）在上一笔 `--file` 切片里已随
/// CATALOG 注册进入摘要，本笔只补**覆盖表**：`data/entries/media.json` 新增一条
/// `state=automated`、`command=media.upload.part` 的入口（参数 / wxlike-client
/// handler 归属 / `MEDIA_PART_*` 错误码写进 `note`，与既有 note 惯例一致），
/// 因此 `domains::report()` 与 `domains::render()` 的字节变化，摘要随之更新。
/// 同步的冻结常量（非摘要）：命令 50→51、entries 81→82、automated 50→51、
/// media 域命令 7→8 / 入口 15→16、工具面 54→55、`BASELINE_IDS` 按 catalog
/// 顺序插入 `media.upload.part`；blocked 26 / host_only 5 / 域数 8 不变。
///
/// **本次翻新（`media.upload.start/complete` 补语音字段，逐条理由）**
/// ——`0ba65fbc…` → `0ba03446…`。表面变化只有一处：两条上传命令各新增两个
/// **可选**参数的声明 `duration_ms?: number`、`waveform?: string`。
/// 不是新需求，而是**声明追平实现**：`UploadStart` DTO 自 `f54a6a3`
/// （「sync UploadStart construction sites with duration_ms/waveform」）起
/// 就带这两个字段，执行器一直透传，catalog 没声明 → `param_dto_parity`
/// 的 `handler_reads_are_declared_in_the_catalog` 长期红（CI `test ×3` 同源）。
/// 补声明后 MCP 工具定义 / JSON Schema / CLI 帮助各多两行可选参数，
/// 命令数、命令 id、已有参数的名字与类型**一个都没动**；
/// 覆盖表条目总数与 automated/blocked 计数不变。
///
/// **本次翻新（`friend.request.create` 的 `to_user_id` 由必填改可选，逐条理由）**
/// ——`0ba03446…` → `be8d868a…`。表面变化只有一处：`to_user_id` 的 required
/// 标记由 true 变 false（MCP 工具定义 / JSON Schema / CLI 帮助同步）。
/// 不新增、不删除参数，参数名与类型不变：该命令支持 `to_user_id` / `to_handle`
/// / `to_phone` 三选一，执行器 `crates/client/src/execute/handlers.rs` 对三个目标
/// 做互斥校验（`target_count != 1` 即报错），服务端 `resolve_friend_target` 终验。
/// catalog 层若把 `to_user_id` 钉成必填，会与手写 params 串 `to_user_id?` 及
/// 三选一语义矛盾，导致 `relations_surface::params_string_and_args_agree_both_ways`
/// 红（coverage C11）。改为 `Param::opt` 后，catalog 声明、params 串、执行器读取
/// 三者一致；命令数、参数集合、其余参数 required 标记与覆盖表计数均不变。
const GENERATED_SURFACE_SHA256: &str =
    "aa906535f54b88acde277aa09e13fdc6e320966c809256b8ec200fb6a7643c8e";
