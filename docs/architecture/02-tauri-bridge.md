# 02 · Tauri/Rust 宿主与 core bridge 只读架构审计

- **审计基线**：`origin/main` = `9fe3a6d`（0.4.3）；审计树 `wt/audit-044`（只读，未改代码、未 commit、未跑 cargo/构建）。
- **审计范围**：`ui/src-tauri/src/**`（约 65 个 `.rs`/`.inc`，src 约 14k 行）、`ui/src-tauri/tests/**`（19 个集成测试文件）、`ui/src-tauri/capabilities/default.json`、`tauri.conf.json`、`ci/jobs/desktop/tauri.release.override.json`、`contracts/lock-policy.json`；跨域事实引用 `server/src/**` 与 `apps/desktop-web/src/**`。
- **方法**：全量源码阅读 + `grep`/`wc` 静态取证；每条结论带 `文件:行`。运行时行为未执行，凡未逐行证实者标注 **未验证+原因**。
- **严重度**：P0=数据/安全/崩溃；P1=功能不可用或架构级根因；P2=体验与维护性；P3=整洁度。
- **状态标记**：**[已修复]** 表示代码中已见修复且覆盖到位；**[仍存在]** 表示当前基线仍可复现/未覆盖。

> 结论摘要：桥的**主干工程质量较高**——单一路由表、编译期锁策略 codegen、结构化错误信封、事件游标补发、跨进程发送去重、备份加密与原子替换、生产代码零 `unwrap/expect/panic`。主要债务集中在五处：① 消息去重只在应用层、DB 无唯一约束（R-01）；② 窗口控制存在**第二命令面绕过锁策略**且 restore 无越界/多 DPI 处理（R-05/R-06）；③ 校验层与错误分类层双轨并存、`IMPLEMENTED_ACTIONS` 名实不符（R-12/R-13/R-22）；④ 存储无版本化迁移、消息表无保留策略（R-17/R-18）；⑤ `platform.file.read_chunk` 任意路径读原语不受 capabilities 约束（R-04）。

---

## 1. 现状架构图

### 1.1 调用链与真值来源

```mermaid
flowchart TD
    FE["前端 apps/desktop-web<br/>invoke('core_dispatch',{request})<br/>仅 3 个 core 命令"] --> CMD["commands.rs:15 core_dispatch<br/>async 命令 → dispatch.inc:1"]
    FE2["前端 win/platform.ts:93<br/>invoke('win_control'/'win_state')"] --> WC["win.rs:127 win_control<br/>第二命令面（不经 dispatch/锁/目录）"]
    FE3["前端 tauri-core.ts:72<br/>listen('core://event')"] --> SUB["commands.rs:35 core_subscribe<br/>support_subscribe.inc:114"]
    FE4["前端 invoke('core_capabilities')"] --> CAP["commands.rs:49<br/>dispatch.inc:563 capabilities()"]

    CMD --> D["dispatch.inc:15 dispatch_inner<br/>① 锁闸门 :21-34 ② route_for :90-140 ③ 域 handler"]
    D -->|锁定| LOCK["lock_policy() :68-84<br/>build.rs 编译期 codegen<br/>contracts/lock-policy.json"]
    D -->|未注册 action| UNR["unrouted() :144-149<br/>BridgeError::NotImpl"]
    D --> R1["session_router :151<br/>identity/security/sync"]
    D --> R2["messaging_router :200<br/>messaging.inc"]
    D --> R3["relations_router :270<br/>relations.inc"]
    D --> R4["media/wallet/call/video/content/<br/>files/discover/mini/search/settings/info"]
    D --> R5["platform_router<br/>platform.inc:94"]
    D --> R6["domains/*.inc 子路由<br/>g05/g09/g07/g02/chat"]

    R1 & R2 & R3 & R4 & R5 & R6 --> H["域 act_* handler<br/>参数校验：support_params.inc / required_str / 手搓"]
    H --> APP["AppState app_state/mod.rs:105<br/>Http(ureq) + QUIC hub + LocalStore + Outbox"]
    H --> CORE["CoreState support_state.inc:114<br/>会话投影/锁/事件 journal/发送去重"]
    H --> LS["LocalStore store.rs<br/>messages.db（WAL，单 Mutex 连接）"]
    H --> EV["emit_core support_events.inc:21<br/>→ app.emit('core://event') :42<br/>+ 异步落盘 support_persist.inc:53"]

    APP -->|HTTP 控制面| SRV["服务端 server/<br/>/api/conv/{id}/send、/api/groups、/api/wallet…"]
    APP -->|QUIC 数据面| HUB["wxlike hub（quinn）<br/>收包泵 events.rs / 出包泵 hub.rs"]
    LS --> DB[("messages.db<br/>local_messages / core_event_journal /<br/>core_cursor_watermark / core_kv / secret_ttls")]
    APP --> OUT[("outbox 表（同库第二连接）<br/>app_state/local_store.rs:10-13")]
    CORE --> DEDUP[("send_dedupe.json + 跨进程锁<br/>send_dedupe_store.inc")]

    EV --> FE3
    HUB -->|入站| PUMP["events.rs 收包泵 → hub.rs:138 append_local_event<br/>→ store.append"]
    PUMP --> EV
```

**真值来源（单一事实源）**

| 事实 | 唯一真值来源 | 备注 |
|---|---|---|
| action 路由 | `dispatch.inc:90 route_for` 前缀表 + 各域 `match` 臂 | 总入口不再抄 action 名单（dispatch.inc:10-14 注释） |
| 锁策略 | `contracts/lock-policy.json` → `build.rs:32 generate_lock_policy` 编译期生成 `LOCK_ALLOW/DENY/DENY_PREFIXES` | dispatch.inc:51-60；非法 JSON 编译失败 |
| 已实现 action 目录 | `IMPLEMENTED_ACTIONS`（support_state.inc:717-1161，实测 428 条）+ `STUBBED_ACTIONS`（:1179-1183，3 条） | 由 `tests/catalog_drift.rs` 静态对账 |
| 窗口尺寸/位置 | `win_size.rs`（策略/换算）+ `win.rs`（持久化 `window-state.json`） | 见 §5；但 `win_control` 与 `platform.window.*` 两条面并存 |
| 消息本地去重 | `LocalStore::append`（store.rs:475）应用层判重 | DB 无唯一约束，见 R-01 |
| 发送幂等（客户端） | `CoreState::send_dedupe`（support_state.inc:350）+ `send_dedupe_store.inc` 持久层 | 仅同机/同目录/(conv,token)，文件头注释 :20-23 明示边界 |
| 发送幂等（服务端） | `server/src/history/model.rs:156 idempotent_msg_id`（key+user+conv 派生） | 仅 HTTP `/send` body 带 key，见 §10 |
| 事件游标 | `CoreState.event_seq`（support_state.inc:120）+ `core_cursor_watermark` 表 | 重启后由 `advance_event_seq_to` 抬升（:584） |

**错误出口**

1. 域 handler 返回 `Result<Value, BridgeError>`；`CoreReply::from_result`（support_state.inc:78-92）统一包成 `{ok:false,error:{code,message,retryable,retry_after_ms,request_id}}`（types.inc:33-41）。
2. `BridgeError::code()` 映射 10 个稳定码（support_state.inc:7-19）：`UNAUTHENTICATED/FORBIDDEN/VALIDATION/CONFLICT/REQUIRES_CONFIRMATION/RATE_LIMITED/NOT_IMPLEMENTED/DEPENDENCY_UNAVAILABLE/OFFLINE/CANCELLED/INTERNAL`；`retryable` 仅 `Offline/RateLimited`（:37-39）。
3. 锁闸门在 handler 之前：锁定 → `FORBIDDEN`（Deny）或 `UNAUTHENTICATED`（Locked）（dispatch.inc:21-34）。
4. 未注册 action → `NOT_IMPLEMENTED`（dispatch.inc:144-149）；子路由 `_ =>` 同一句（如 platform.inc:311-313）。
5. 旁路错误出口：`win_control` 返回 `Result<_, String>`（win.rs:127），`core_subscribe` 永不返回 Err（commands.rs:35-42），`core_capabilities` 返回 `Result<_,String>`（commands.rs:49-56）。**错误形状不统一**（R-13）。

### 1.2 旁路通道（不经 dispatch）

| 通道 | 注册点 | 入口 | 是否受锁策略/catalog 约束 |
|---|---|---|---|
| `win_control` / `win_state` | lib.rs:175-176 | win.rs:127 / :115 | **否**（R-05） |
| `mac_prefs/mac_set_appearance/mac_set_badge/mac_focus_window` | lib.rs:179-185（仅 macOS） | mac.rs | 否（原生菜单/外观，风险低但同样绕过锁） |
| `core_subscribe` | lib.rs:172 | commands.rs:35 | 否（订阅事件，只读；锁定时仍应可用） |
| `core_capabilities` | lib.rs:173 | commands.rs:49 | 否（能力上报） |
| 旧命令面 `conv_unread/call_*/login/friends…` 约 20 个 | **未注册**（lib.rs:169-186 仅 3 core + win + mac） | commands.rs:63 起 | 前端不可达，死代码（R-21） |
| 原生事件 `im-in/im-down/im-outbox/call://rtc/mac:menu` | 各发射点 | app_state/events.rs:66,105；hub.rs:184；callrtc/event_loop.rs:180,229,265；mac.rs:171 | 不经 `core://event` 信封（R-15） |

---

## 2. 命令边界清单表

### 2.1 入口形状与分层事实

- **统一业务入口存在**：前端 `invoke("core_dispatch",{request})`（apps/desktop-web/src/shell/adapters/tauri-core.ts:36），`CoreRequest{action_id,request_id,idempotency_key,params}`（types.inc:14-23）。`action_id` 为自由字符串，由 `route_for` 白名单前缀路由（dispatch.inc:90-140），**不存在**接受任意 action 执行任意逻辑的"万能命令"；未知域/臂均落 `unrouted`。
- **参数校验三层并存**：
  1. 通用助手 `support_params.inc`：`param_str:65`、`param_i64:61`、`param_amount:74`（整数分）、`opt_str:86`、`param_path_id:99`（路径 id 长度/字符校验）、`string_array_param:116`、`need_*:28-52`。
  2. 会话层 `required_str`（support_session.inc:178-188，空串/空白一律拒绝）。
  3. **手搓闭包** `params.get(k).and_then(as_str).unwrap_or_default()`：relations.inc:63-69、messaging.inc:30-38、platform.inc:152 等大量 handler 仍用此模式（R-22）。
- **错误码来源**：域 handler 直接构造 `BridgeError::*`；AppState 的 `String` 错误经 `From<String>` 启发式分类（support_state.inc:42-72，R-13）；HTTP 状态码经 `status_error`（support_http.inc:125-148）；锁策略在 dispatch 层前置（dispatch.inc:21-34）。
- **catalog 对账**：`tests/catalog_drift.rs` 静态读取全部 `*.inc`（:60-77 附近的源收集），校验 ① 每条路由臂的 handler 已登记、② 注册表每条 action 有臂、③ 共享处理器白名单 `VETTED_SHARED_HANDLERS`（catalog_drift.rs:74-84）、④ 前端契约 action 对账。**它是"防漏"（名字双向对账）+ 有限"防错"（共享处理器白名单、前端契约），但不验证 handler 运行时是否真实现**（R-12）。

### 2.2 主路由臂清单（dispatch.inc，实测 133 条；按域分组）

> 状态：**IMPL** = 在 `IMPLEMENTED_ACTIONS` 且有真实 handler；**STUB** = `STUBBED_ACTIONS`（仅 3 条）。"校验"列：`param_*`=support_params 助手；`req`=required_str；`手搓`=unwrap_or_default 闭包；`无`=无业务参数。"测试"列：`inc`=tests.inc 单测；集成文件名见 §8；`drift`=catalog_drift 静态覆盖。

#### identity / security / sync（dispatch.inc:158-166, 196-198）

| action（行） | 校验位置 | 错误码来源 | 状态 | 测试 |
|---|---|---|---|---|
| identity.session.projection (:158) | 无 | CoreState 投影 | IMPL | core_bridge_e2e.rs、bridge_no_fake_success.rs |
| identity.session.login (:159) | identity.inc 内 | BridgeError + HTTP | IMPL | bridge_no_fake_success.rs:151-264 |
| identity.session.register (:160) | identity.inc | 同上 | IMPL | core_bridge_e2e.rs |
| identity.session.logout (:161) | 无 | support_session.inc:224 撤销确证 | IMPL | bridge_no_fake_success.rs:276-395 |
| identity.session.restore (:162) | 无 | support_session.inc:134 ensure_local | IMPL | win_shell_e2e.rs:365 |
| security.lock (:163) | 无 | storage.inc:34-43 | IMPL | lock_gate.rs:66 |
| security.unlock (:164) | 口令 | storage.inc:45-77（Argon2id） | IMPL | lock_gate.rs |
| sync.range.get/set (:165-166) | sync 域 | 转发 | IMPL | drift |
| identity.qr_login.create/cancel/switch_account (:196-198) | identity.inc | qr.state 事件 | IMPL | core_bridge_e2e.rs:375、bridge_no_fake_success.rs:560 |

#### messaging（dispatch.inc:214-229；messaging.inc）

| action（行） | 校验位置 | 错误码来源 | 状态 | 测试 |
|---|---|---|---|---|
| messaging.conversations.list (:214) | 无 | AppState | IMPL | win_shell_e2e.rs:288 |
| messaging.messages.page (:215) | limit clamp messaging.inc:604-606；cursor | merge_server_history 静默 + local_history | IMPL | p2_messages.rs:193、win_shell_e2e.rs:365 |
| messaging.send (:216) | conv_id/body 在 message_send_once messaging.inc:680-683；键 :40-52 | 发送去重 + HTTP/QUIC | IMPL | tests.inc:69-287,686-830；core_bridge_e2e.rs:908 |
| messaging.retry (:217) | outbox | hub 泵 | IMPL | p2_messages.rs |
| messaging.recall (:218) | msg_id | QUIC + message.updated 事件 | IMPL | core_events_resume.rs:416 |
| messaging.forward (:219) | 目标/消息 | QUIC | IMPL | drift |
| messaging.read (:220) | conv_id | AppState | IMPL | drift |
| messaging.conversation.pin (:221) | conv_id | 共享 handler（白名单） | IMPL | shared_handlers.rs |
| messaging.conversation.mute (:222) | 复用 pin（messaging.inc:218 后缀分支） | 同上 | IMPL | shared_handlers.rs |
| messaging.conversation.read_all (:223) | 无 | messaging.inc:252 | IMPL | drift |
| messaging.conversation.ensure (:226) | conv_id | messaging.inc | IMPL | drift |
| messaging.draft.get/save/clear (:227-229) | draft 域 | kv | IMPL | drift |

#### media（dispatch.inc:258-262）

| action | 校验 | 错误来源 | 状态 | 测试 |
|---|---|---|---|---|
| media.upload.begin/part/complete/cancel (:258-261) | media.inc 分片 | authed_json | IMPL | bridge_content_auth.rs |
| media.blob.get (:262) | media_id | 转发 | IMPL | p2_messages.rs:145 |

#### relations（dispatch.inc:274-294；relations.inc）

| action（行） | 校验位置 | 错误码来源 | 状态 | 测试 |
|---|---|---|---|---|
| relations.list (:274) | query/star/tag 手搓 relations.inc:747-757 | friends() HTTP | IMPL（**N+1，R-09**） | drift |
| relations.requests.incoming (:275) | 无 | friends HTTP + 逐条 profile | IMPL | win_shell_e2e.rs:594 |
| relations.request.send (:276) | target 空判 :72-74 | friend_request | IMPL | drift |
| relations.request.accept (:277) | request_id 手搓 :94 | 共享 handler（白名单） | IMPL | shared_handlers.rs |
| relations.request.decline (:278) | 复用 accept，`ends_with("accept")` 分支 :95 | 同上 | IMPL | shared_handlers.rs |
| relations.block (:279) | user_id 手搓；blocked bool | POST/DELETE /api/blocks | IMPL | drift |
| relations.note.set (:280) | user_id/note 手搓 | PUT remark | IMPL | drift |
| relations.tag.set (:281) | user_id；tags 原样 | kv + contact.updated | IMPL | shared_handlers.rs |
| relations.star.set (:282) | 复用 tag.set，后缀分支 :183 | 同上 | IMPL | shared_handlers.rs |
| relations.profile (:283) | user_id 手搓 | GET profile；**硬编码 is_friend=true（R-10）** | IMPL | drift |
| relations.common_groups (:284) | user_id；逐群 group_info | N+1 GET | IMPL | drift |
| relations.group.members (:285) | group_id 手搓 | group_info | IMPL | drift |
| relations.group.kick (:286) | 空 id 手搓 :340-344 | DELETE 成员 | IMPL | tests.inc:844 |
| relations.group.settings.set (:287) | **param_path_id** :448；plan 校验 :385-438 | 多写序列 + group.updated | IMPL | tests.inc:853,873 |
| relations.group.settings.get (:288) | param_path_id :638 | 聚合读（404 容忍） | IMPL | tests.inc:905 |
| relations.group.member.add (:289) | param_path_id + string_array :474-477 | POST members | IMPL | tests.inc:830 |
| relations.group.member.remove (:290) | **param_path_id** :508-509 | DELETE（**复制 kick，R-11**） | IMPL | tests.inc:844 |
| relations.group.announcement.get (:291) | param_path_id :533 | 404→exists:false | IMPL | tests.inc:889 |
| relations.group.announcement.set (:292) | param_path_id + param_str :575-577 | PUT | IMPL | tests.inc:930 |
| relations.group.remark.set (:293) | param_path_id + opt_str :601-602（允许空） | PUT | IMPL | tests.inc:930 |
| relations.group.qr.get (:294) | 无 | **STUB** relations.inc:613-627 | STUB | tests.inc:922 |

#### wallet（dispatch.inc:312-318；wallet.inc + support_http.inc）

| action | 校验 | 错误来源 | 状态 | 测试 |
|---|---|---|---|---|
| wallet.balance.get (:312) | require_session support_http.inc:26 | authed_json | IMPL | bridge_wallet_auth.rs |
| wallet.ledger.page (:313) | limit clamp support_http.inc:14-15 | 同上 | IMPL | bridge_wallet_auth.rs |
| wallet.transfer (:314) | param_amount | Idempotency-Key | IMPL | bridge_wallet_auth.rs |
| wallet.redpacket.create (:315) | 金额/币种 | 同上 | IMPL | bridge_wallet_auth.rs |
| wallet.redpacket.get (:316) | path id | 同上 | IMPL | bridge_wallet_auth.rs |
| wallet.redpacket.claim (:317) | path id | 同上 | IMPL | bridge_wallet_auth.rs |
| wallet.redpacket.list (:318) | — | **STUB**（服务端无路由，support_state.inc:1179-1182 注释） | STUB | tests.inc 无（诚实桩） |

#### call / video / live（dispatch.inc:334-371）

| action | 校验 | 状态 | 测试 |
|---|---|---|---|
| call.state/start/join/leave/mute/mute_all/lock/record/hand/kick/signal.post/signal.take (:334-345) | call 域 | IMPL（callrtc/） | bridge_call_auth.rs |
| video.meta/stats/view/feed (:362-365) | video 域 | IMPL | bridge_video_auth.rs |
| live.state/start/stop/join/leave/danmaku (:366-371) | live 域 | IMPL | bridge_video_auth.rs |

#### content / favorite / file / discover / mini / search（dispatch.inc:402-507）

| action（行） | 校验/来源 | 状态 | 测试 |
|---|---|---|---|
| moment.publish/feed/detail/remove/like/unlike/comment/comment.remove (:402-409) | content 域转发 | IMPL | bridge_content_auth.rs |
| report.create (:410) | 转发 | IMPL | bridge_content_auth.rs |
| favorite.list/one/remove/add/update (:411-415) | 转发 | IMPL | win_shell_e2e.rs:786 |
| sticker.packs (:416) | 转发 | IMPL | drift |
| moment.media_url (:417) | 签名 URL | IMPL | bridge_content_auth.rs |
| `"moment"` 前缀臂 (:433) | g05_content_router 前缀兜底 | IMPL | drift |
| file.list/rename/share/remove (:450-453) | files 域 | IMPL | bridge_files_auth.rs |
| discover.services/quote/order_create/order_get/orders/order_refund (:469-474) | discover 域 | IMPL | bridge_discover_auth.rs |
| mini.list/releases/grants/grant/revoke/uninstall (:490-495) | **真实 HTTP 转发** core_bridge/mini.inc:24-95（param_str/mini_id） | IMPL | bridge_mini_auth.rs、win_shell_e2e.rs:855 |
| search.query (:507) | search 域 | IMPL | drift |

> 注：`domains/mini.inc` 另有 G08 `mini.host.*`（如 `mini.host.request`，domains/mini.inc:233-241）等 17 条臂，**登记在 IMPLEMENTED_ACTIONS（support_state.inc:944-945 等）但运行时恒 `NotImpl`**（容器 broker 未接线，domains/mini.inc:239-394 共 10 处 `Err(NotImpl)`）。这是 R-12 的实锤：catalog 测试不区分"已路由"与"已实现"。

#### settings / storage / backup / app（dispatch.inc:520-548）

| action（行） | 校验位置 | 错误码来源 | 状态 | 测试 |
|---|---|---|---|---|
| preferences.get/set (:520-521) | prefs.inc | kv + preferences.updated | IMPL | win_shell_e2e.rs:696 |
| secrets.status (:522) | 无 | platform.inc:1-32 | IMPL | lock_gate.rs |
| secrets.lock (:523) | 无 | storage.inc:34-43 | IMPL | lock_gate.rs |
| secrets.migrate (:524) | 口令/长度 storage.inc:63-70 | Argon2id | IMPL | drift |
| storage.status (:525) | 无 | storage.inc:173-206 | IMPL | tests.inc:939 |
| storage.location (:526) | 无 | storage.inc:209-233 | IMPL | tests.inc:939 |
| storage.cache.clear (:527) | 数据目录解析 storage.inc:242-244 | 真删 `<data_dir>/cache/` :119-144 | IMPL **[已修复]**（旧假实现已替换） | tests.inc:939 |
| backup.create (:528) | outbox 为空 :549-553；账号 | 加密打包 storage.inc:542-602 | IMPL | backup.rs:51 |
| backup.verify (:529) | base64/摘要 | 只读校验 :604-663 | IMPL | backup.rs |
| backup.import (:530) | confirmation=IMPORT :720-724；outbox :725-727；账号/schema | 原子替换 :665-711 | IMPL | backup.rs |
| app.info (:542) | 无 | 编译期版本 storage.inc:757-782 | IMPL | tests.inc:1010 |
| app.update.check (:543) | 无 | **STUB** storage.inc:786-808（无 updater/发布源） | STUB | tests.inc:985,993 |
| app.server.config.get/set (:544-545) | set 走 server.inc | 锁策略 deny set | IMPL | win_shell_e2e.rs:696 |
| app.connection.status/reconnect (:546-547) | 无 | server.inc | IMPL | drift |
| app.connection.watermark.clear (:548) | scope 枚举 support_persist.inc:211-266 | 持久层错误→NotImpl | IMPL | core_events_resume.rs |

#### platform（platform.inc:102-313，27 条臂）

| action | 校验 | 错误来源 | 状态 | 测试 |
|---|---|---|---|---|
| platform.window.minimize/toggle_maximize/close/fullscreen (:102-133) | fullscreen 需 enabled bool :125-129 | `platform_window_err` 统一映射 NotImpl :332-334 | IMPL | lock_gate.rs（锁定 allow） |
| platform.notification.permission/request/show (:137-171) | show 需 title :152 | 插件错误→NotImpl :336 | IMPL | drift |
| platform.autostart.get/set (:174-208) | set 需 enabled :193-197 | 插件错误 | IMPL | tests.inc:969 |
| platform.shortcut.register/unregister (:211-236) | accelerator 必填 :212,:231 | 插件错误（**重复注册误报 NotImpl，R-16**） | IMPL | drift |
| platform.tray.set_badge (:239-246) | count i64 :240-244 | 托盘不支持→NotImpl | IMPL | drift |
| platform.secrets.get/set/delete (:249-261) | key/value 必填 | keyring + AEAD 文件兜底 | IMPL | bridge_wallet_auth.rs 旁证、drift |
| platform.file.pick/read_chunk/save (:264-300) | read_chunk 需 path :278；length 上限 :284-288 | **任意路径读，R-04** | IMPL | lock_gate.rs（锁定 deny） |
| platform.clipboard.write (:303-309) | text 必填 | 插件错误 | IMPL | lock_gate.rs（锁定 deny） |

> **子路由补充**：`domains/commerce.inc`（44 臂，纯转发器，catalog_drift.rs:78-83 白名单 `act_commerce_action`）、`domains/discover.inc`（34）、`domains/chat.inc`（33，含秘密聊天 NotImpl 桩 chat.inc:328/343/358/619/776/791）、`domains/identity.inc`（32）、`domains/calls.inc`（21）、`domains/mini.inc`（17）。这些臂同样被 `catalog_drift.rs` 静态对账，但**运行时实现度需逐域核对**（R-12）。

### 2.3 命令边界结论

- **统一入口成立**：业务 action 全部经 `core_dispatch → dispatch_inner → route_for → 域 handler`；无前端可调的任意 action 万能命令；`win_control` 是闭集 match（win.rs:133-187），不接受任意动作执行。
- **边界缺口**：① `win_control`/`mac_*` 绕过 dispatch 的锁闸门、catalog 与错误信封（R-05）；② 校验三层不统一（R-22）；③ `core_dispatch` 是 async 命令但 handler 内大量阻塞 HTTP/QUIC/文件 IO（commands.rs:9-11 注释承认存量未全面 async 化），高延迟 action 占用 Tauri async 线程池。

---

## 3. 问题登记表

| ID | 现象 | 根因 | 影响 | 严重度 | 证据（文件:行） | 补丁债 | 根治方式 |
|---|---|---|---|---|---|---|---|
| R-01 | 同一 `(conv_id,msg_id)` 消息可在 DB 落多行；去重仅在进程内 Mutex 下"先 SELECT 后 INSERT" | `local_messages` 主键是 `(conv_id,seq,msg_id)`，`(conv_id,msg_id)` 仅**非唯一索引**；无跨进程锁 | 多实例/多进程同开、或 seq 不同的回显与历史合并可重复落库；消息列表重复 | **P1** | store.rs:79-95（PK :90、非唯一索引 :94-95）、store.rs:499-508（SELECT+INSERT） | 否（需迁移） | 加 `UNIQUE(conv_id,msg_id)` 部分唯一索引（`WHERE msg_id<>''`）+ 迁移去重；写入改 `INSERT ... ON CONFLICT DO NOTHING/UPDATE`；跨进程用文件锁或单实例插件 |
| R-02 | 同 msg_id 的服务端权威行（撤回/编辑/seq 修正）被"首写胜出"丢弃 | append 命中已存在即 `return Ok(())`，不合并字段 | 撤回/编辑状态在本地库不更新，重启后历史可能回显旧内容 | P2 | store.rs:493-508（注释明示保留先到回显）；messaging.inc:590-595（`let _ = s.append` 吞错） | 否 | 区分"同消息重复"与"同消息更新"：`ON CONFLICT(conv_id,msg_id) DO UPDATE` 仅更新权威字段（kind/seq/recall/updated_at），本地乐观态保留 |
| R-03 | HTTP 发送传输失败（响应丢失）回退 QUIC 后可能双发 | `send_message_http` 传输层错误返回 `Ok(None)`，调用方无条件走 QUIC；两通道 msg_id/幂等键不同 | 服务端实际已收 HTTP 消息、QUIC 再发一条 → 重复消息（服务端幂等维度不跨通道） | **P1** | messaging_http.rs:30-33；messaging.inc:747-756（Ok(None) 回退）；server/src/history/model.rs:156-165（键派生仅 HTTP） | 否 | 歧义失败（超时/连接重置）不自动回退，先以 `(user,conv,key)` 查服务端去重结果；或 QUIC 信封携带同一 idempotency_key 并在服务端统一幂等 |
| R-04 | 前端可经 `platform.file.read_chunk` 读任意路径文件（如 `~/.ssh/id_rsa`） | 自定义 `core_dispatch` 命令不受 Tauri capabilities 约束；handler 对 `path` 无白名单/沙箱/目录约束；仅锁定态拒绝 | webview 一旦被 XSS/恶意页面注入即可读本机用户可读文件（分块 8MB） | **P1** | platform.inc:277-290（参数）、platform.inc:865-890（`File::open(path)`）；capabilities/default.json:6-10（只管插件 IPC）；lock-policy.json:46-58（file/clipboard 仅锁定态 deny） | 否 | 路径规范化 + 允许根目录（app_data_dir/用户显式 pick 目录）白名单；read_chunk 只接受 `platform.file.pick` 签发的句柄/令牌；capabilities 层无法覆盖自定义命令，须在 Rust 侧鉴权 |
| R-05 | `win_control` 绕过锁策略/catalog/错误信封，与 `platform.window.*` 重复 | 窗口控制存在两条命令面：core_dispatch 内 4 臂（platform.inc:102-133，受锁闸门）与独立 `win_control`（win.rs:127，无锁检查） | 锁定态前端仍可 invoke `win_control show/restore/resize/pin`；两套错误形状（String vs BridgeError）与行为漂移 | P2 | lib.rs:175；win.rs:127-188；dispatch.inc:21-34；lock-policy.json:12-15（只覆盖 platform.window.*） | 是（复制面） | 收敛为单一 `window` 命令面：`win_control` 内部转调 dispatch 同款锁/校验/错误映射，或全部并入 `platform.window.*`；删除重复 match |
| R-06 | `restore` 不做显示器交集/越界回中，无 DPI 变化监听；`restore/show/center` 不查 pin | `apply_startup_restore` 无条件 `set_position(x,y)`；`resize_policy` 仅作用于 resize；无 `on_scale_factor_changed` | 多显示器断开/分辨率变化后窗口跑到屏外；pin 窗口可被 restore/show 改位；跨 DPI 物理尺寸语义错位 | P2 | win_size.rs:109-117（无 monitor 校验）、win_size.rs:74-88（pin 仅 resize）；win.rs:99-112,172-177；win.rs:2 注释承诺"越界自动回中"但未实现 | 否 | restore 前用 `available_monitors()` 求交集，越界回中；监听 scale_factor_changed 重算；restore/show/center 统一过 pin 策略；保存逻辑尺寸而非物理像素 |
| R-07 | `window-state.json` 非原子写，崩溃可写坏 | `fs::write(p,s)` 直接覆盖（无 tmp+rename） | 写一半崩溃 → JSON 解析失败 → 静默回退默认尺寸（win.rs:39-48） | P3 | win.rs:88；win.rs:39-48（load 失败 None） | 否 | 复用 `store::write_private` 同款 tmp+rename+sync（store.rs 密钥写入已用该模式） |
| R-08 | 窗口 `visible(false)` 启动，前端加载失败则窗口永不显示 | setup 仅建窗隐藏（lib.rs:96-103），显示完全依赖前端 auth restore → `win_control show/restore` | 白屏/JS 异常/资源缺失时用户看到"应用没启动"，无 Rust 侧兜底 | P2 | lib.rs:96-103；tauri.conf.json:17（visible:false）；win.rs:172-176（show/restore 错误被 `let _` 吞） | 否 | Rust 侧加启动超时兜底 show（如 8s 未收到 ready 则显示紧凑窗 + 错误提示）；或前端 `win.html` 内联最小错误页 |
| R-09 | `relations.list` 好友列表 N+1 HTTP 请求 | `relations_list` 先 `friends()` 一次（relations.inc:758），循环内 `base_contact` 又调 `state.friends()`（:714） | N 个好友 → 1+N 次 `GET /api/friends`，列表打开慢、服务端压力放大 | **P1** | relations.inc:758、:766、:714；app_state/social.rs:6-10（friends 裸 HTTP 无缓存） | 否 | `base_contact` 接收已取的 friends 行/缓存；或 AppState 加短 TTL 好友缓存并在变更事件失效 |
| R-10 | 联系人投影含硬编码假字段 | `relations.profile` 固定 `is_friend:true, blocked:false`（relations.inc:224-225）；`base_contact` 固定 `online:false, blocked:false`（:741-742） | 陌生人资料页显示"已是好友"；拉黑状态永远 false，UI 状态错误 | P2 | relations.inc:219-227、:736-743 | 否 | 从服务端 profile/friends 响应取真实字段；缺失则 `null` 并标 `readable:false`，不得造布尔 |
| R-11 | 补丁债：`relations.group.member.remove` 复制 `kick` handler 以避开共享处理器白名单 | 注释明言"catalog_drift 共享处理器白名单只登记一个 fn 服务多条臂"（relations.inc:498-500），开发者选择复制而非登记白名单 | 两份相同 DELETE/事件/响应逻辑已漂移：kick 手搓空参校验（:340-344），remove 用 `param_path_id`（:508-509），错误文案/严格度不一致 | P2 | relations.inc:501-522 vs :322-364；catalog_drift.rs:74-84（白名单机制本就为共享 handler 设计） | **是** | 两臂共用一个 `act_relations_group_member_remove`，在 `VETTED_SHARED_HANDLERS` 登记（参照 `act_relations_request_accept`）；校验统一为 `param_path_id` |
| R-12 | `IMPLEMENTED_ACTIONS` 名实不符：登记为已实现，运行时返回 NOT_IMPLEMENTED | catalog_drift 只做名字/臂/白名单静态对账，不执行 handler；G08 容器 broker、秘密聊天等未接线域仍入册 | 前端 `core_capabilities.actions`（dispatch.inc:603）把桩当能力广告，UI 可点到死路；"防漏"被误当"防错" | P2 | support_state.inc:717（428 条）、:944-945；domains/mini.inc:233-241,239-394；domains/chat.inc:328,343,358,619,776,791；catalog_drift.rs 全文 | 是（登记口径） | 注册表拆 `ROUTED_ACTIONS`（有臂）与 `IMPLEMENTED_ACTIONS`（handler 无 NotImpl 分支/有集成测试）；catalog_drift 增加"登记 IMPL 但 handler 含 NotImpl"扫描；能力回执按真实状态生成 |
| R-13 | 错误分类双层且启发式脆弱 | AppState `String` 错误经 `From<String>` 按中文/英文子串分类（support_state.inc:42-72），与 HTTP `status_error`（support_http.inc:125-148）并存；`anyhow` 转 String 用 `{e:#}` 丢类型链 | 含"超时/权限/401"等词的业务错误可能被误判为 OFFLINE/FORBIDDEN；错误链丢失不利于排障 | P2 | support_state.inc:42-72；support_http.inc:125-148；support_session.inc:163（`{e:#}`） | 否 | AppState 方法返回 `Result<_, BridgeError>` 或带状态码的错误类型；删除 `From<String>` 启发式；保留 `source` 链并在日志侧结构化 |
| R-14 | 错误消息回传内部 URL path/状态码，无脱敏策略 | `status_error` 把 `path → status` 拼进 message（support_http.inc:131）；path 中 user_id/conv_id 来自前端参数（如 messaging.inc:582） | 错误信封向 webview 暴露内部路由与畸形输入反射；XSS 可读（同信任边界，风险有限） | P3 | support_http.inc:131；messaging.inc:582（`/api/history/{conv_id}` 未走 param_path_id） | 否 | 对外 message 用稳定文案 + 错误码；详细 path/status 仅写本地日志；path 参数统一 `param_path_id` 消毒 |
| R-15 | 事件契约无版本化 schema；`call://rtc` 为零订阅孤儿事件 | `emit_core` 信封固定字段（support_events.inc:31-40）但 `event_type` 为散落字符串（30+ 发射点）；`call://rtc` 三发射点无前端监听 | 契约演进无编译期保护；孤儿事件浪费发射、误导排障；旁路事件通道绕过 `core://event` 游标/补发 | P2 | callrtc/event_loop.rs:180,229,265；前端全仓 grep 无 `call://rtc` 监听；support_events.inc:31-40；mac.rs:171 | 否 | 事件类型枚举 +  typed payload（serde）+ `contract_version`；孤儿通道要么接入 `core://event` 要么删除；旁路事件纳入游标/清理策略 |
| R-16 | 全局快捷键重复注册/登出无清理，重复注册错误码不当 | `on_shortcut` 每次直接注册（platform.inc:214-227），无先 unregister；插件错误统一映射 `NOT_IMPLEMENTED`（:336-338）；快捷键闭包随进程存活 | 重复注册返回"未实现"误导；锁定/登出后快捷键仍可触发并 emit；无注销全部的生命周期钩子 | P3 | platform.inc:211-236、:336-338；support_session.inc:224-260（登出未触快捷键清理） | 否 | 注册前按 accelerator 幂等替换；重复注册映射 `CONFLICT`；登出/锁定时 unregister 敏感快捷键；注册句柄纳入 CoreState 统一清理 |
| R-17 | 本地库无版本化迁移机制 | `LOCAL_SCHEMA_VERSION=1`（store.rs:16），`PRAGMA user_version` 仅 0→1（store.rs:136-143）；所有 DDL 为 `CREATE TABLE IF NOT EXISTS`（:79-133），无 ALTER/回填；备份导入强制 schema 相等（storage.inc:498-503,734-736） | 未来加列/改约束在老库上静默不生效；备份跨版本无法恢复；升级路径缺失是架构级根因 | **P1** | store.rs:16,79-143；storage.inc:498-503,734-736 | 否 | 引入 `user_version` 递增迁移链（每版一个 `migrate_vN`，事务内 ALTER/回填/建索引）；备份导入支持向前迁移或明确拒绝并提示 |
| R-18 | `local_messages` 无保留/容量清理，登出不清消息 | 仅 `secret_ttls`（store.rs:555）、事件 journal（support_persist.inc:14-19,379-387）、send_dedupe（support_state.inc:690-694）有 TTL/CAP；消息表无 DELETE；登出只清事件水位（support_session.inc:244-252） | 长期使用 messages.db 无限膨胀；换号/登出后本地消息残留（共享机器隐私） | P2 | store.rs:79-95（无清理）；support_session.inc:244-252；support_persist.inc:129-155 | 否 | 消息表加按 conv/时间/条数保留策略（可配置）；登出/换号按账号 scope 清理或加密归档；清理任务在开库维护时执行 |
| R-19 | 登出与 hub/outbox 泵的停止时序未在本次审计中逐行证实 | `sign_out_confirmed` 清 token/账号/水位（support_session.inc:240-252），但未显式 stop recv/outbox 泵；泵为独立线程 + 代次守卫（support_session.inc:92-94 注释） | 理论上存在清库后在途泵回写/旧连接继续收包的竞态；**未验证**：需读 app_state/hub.rs 泵停止与 `connect_hub` 代次逻辑确认 | P2（待证） | support_session.inc:224-260；support_session.inc:74-96；app_state/hub.rs（泵实现，本次未逐行读完） | 否 | 登出流程显式 `stop_pumps()` + 断开 QUIC + 等待在途 append 完成，再清库；补登出竞态集成测试 |
| R-20 | CSP 加固不全且 CI 配置与运行时能力矛盾 | `tauri.conf.json:33` 无 `script-src/object-src/base-uri/frame-ancestors`（script 回退 `default-src 'self'`，尚可）；`style-src 'unsafe-inline'`；`withGlobalTauri:true`（:10）；CI override 开 `createUpdaterArtifacts:true` 但无 updater 插件/发布源 | 内联样式/全局 Tauri 暴露扩大 XSS 面；CI 产出无法使用的 updater 工件，与 `app.update.check` 桩矛盾 | P3 | tauri.conf.json:10,33；ci/jobs/desktop/tauri.release.override.json:5；storage.inc:784-808；Cargo.toml 无 updater 依赖（grep 为空） | 否 | 补 `script-src 'self'`（显式）、`object-src 'none'`、`base-uri 'self'`、`frame-ancestors 'none'`；评估关闭 `withGlobalTauri`；要么接 updater 要么移除 `createUpdaterArtifacts` |
| R-21 | commands.rs 约 20 个旧 `#[tauri::command]` 未注册，属死代码 | `generate_handler!` 仅注册 3 core + win + mac（lib.rs:169-186）；commands.rs:63 起的 conv_unread/call_*/login/friends 等不在列表 | 误导维护者以为存在第二 IPC 面；编译/测试成本；与 lib.rs:170 注释"Retired raw-IPC surface"矛盾 | P3 | lib.rs:169-186；commands.rs:63-256+ | 是（整洁度） | 确认无测试直接调用后删除；若测试需要则迁到 tests 辅助模块 |
| R-22 | 参数校验双轨：通用助手与手搓闭包并存，空参可落空操作 | `support_params.inc` 提供完整助手，但 relations/messaging/platform 大量 `unwrap_or_default()`（relations.inc:63-69；messaging.inc:30-38）；历史 #293 台账第 3 条即空 id 导致 `remove("")` 假成功（support_session.inc:172-177 注释） | 新 action 易复制手搓模式，缺参时行为不一致（空串透传到 URL/HTTP）；部分域已修（kick/remove 漂移即例证 R-11） | P2 | support_params.inc:65-116；support_session.inc:172-188；relations.inc:322-344 vs :501-509 | 是 | 新 handler 强制 `param_str/param_path_id/required_str`；catalog_drift 增加"handler 内裸 `unwrap_or_default` 取参"扫描；统一错误码 VALIDATION |
| R-23 | 关键路径测试缺口（详见 §8） | 窗口异常路径、文件读沙箱、跨进程去重、QUIC 歧义双发、DB 迁移升级、事件 schema、快捷键生命周期、登出泵竞态均无自动化 | 回归风险集中在跨进程/时序/升级类缺陷 | P1/P2 | 见 §8 清单 | 否 | 按 §8 优先级补集成/E2E |
| R-24 | 自己发送成功后存在重复 `message.created` 发射面 | `notify_sent_message` 本地回显后 emit（messaging.inc:821）；QUIC 回环/服务端推送可能再经 `forward_inbound`（support_events.inc:60-89）发射；Rust 侧无按 msg_id 的事件去重，依赖前端合并 | 前端若未按 msg_id 幂等合并会出现重复气泡；事件 journal 也会记两条 | P3 | messaging.inc:815-822；support_events.inc:60-89；support_subscribe.inc:100（注释称前端按 id 合并） | 否 | emit_core 增加 `(event_type,aggregate_id,msg_id)` 短期去重，或明确契约由前端去重并在契约文档固化 |

---

## 4. `unwrap/expect/panic` 非测试代码清单

### 4.1 结论

**生产代码（`src/**` 排除 `core_bridge/tests.inc` 与 `#[cfg(test)]` 模块）中 `.unwrap()` / `.expect()` / `panic!` / `unreachable!` / `todo!()` / `unimplemented!()` 实测为 0 处。** 全量 `grep -rnE '\.unwrap\(\)|\.expect\(|panic!|unreachable!'` 命中 25 处，全部位于测试模块：

| 文件:行 | 所在测试模块 | 触发条件（仅测试） |
|---|---|---|
| src/lib.rs:212,214,216,218,220,222,224,226,228,230,244 | `#[cfg(test)] mod tests`（lib.rs:189 起） | 测试内 `App::builder`/mock 构造失败即 panic，属测试断言 |
| src/app_state/mod.rs:304,306,308,310,312,314,316,318,320,322,324,326,328,330,332,334,336,338,340,342,344,346,348,350 | `#[cfg(test)]`（app_state/mod.rs:288 起） | 本地库/游标测试的 `Option::unwrap` |
| src/callrtc/turn.rs:193,195,197,199,201,203,205,207,209,211,213,215,217,219,221,223,225,227,229,231,233,235,237 | `#[cfg(test)]`（turn.rs:187 起） | TURN 解析测试断言 |

> 注：`core_bridge/tests.inc` 内另有 39 个单测中的大量 `unwrap()`（测试代码，不计入本清单）。

### 4.2 生产代码采用的安全替代模式（正面事实）

- 锁中毒恢复：`lock().unwrap_or_else(PoisonError::into_inner)`（如 support_session.inc:161、support_persist.inc:78、app_state/local_store.rs:24-25），避免 mutex 中毒导致 panic。
- 错误传播：`?` + `BridgeError`/`anyhow`（如 support_http.inc:59、store.rs:475 起）。
- 可选值兜底：`unwrap_or_default()`/`unwrap_or_else`（注意：取参场景的 `unwrap_or_default` 是 R-22 的校验问题，而非 panic 风险）。
- 编译期 panic（设计内、非运行时）：`build.rs` 锁策略 JSON 形状非法时编译失败（dispatch.inc:53 注释；build.rs:20,32-101）；`tauri::generate_context!()`（lib.rs:113）在配置非法时编译期报错。

### 4.3 仍需人工确认的 panic 面（未验证）

- `app.state::<CoreState>()`（platform.inc:385,433,451,707,782,801）在 Tauri v2 中状态缺失会 panic；当前 `CoreState` 在 lib.rs:82 无条件 `manage`，故实际安全；若未来在 `core_capabilities` 之外的早期路径调用需注意。
- `std::process::Command::new("icacls")`（platform.inc:616-622）未 `spawn` 失败 panic，已用 `map_err` 处理；`std::fs` 操作均返回 `Result`。
- 本次未运行 `cargo clippy`/`cargo test`（只读纪律），以上为静态 grep 结论；`unsafe` 块未在本审计范围内逐行审查（如 callrtc/FFI）。

---

## 5. 窗口生命周期时序图与状态机

### 5.1 启动 → 登录 → 登出 → 关闭时序

```mermaid
sequenceDiagram
    participant OS
    participant Lib as lib.rs run()
    participant Win as win.rs/win_size.rs
    participant FE as 前端 webview
    participant Sess as support_session.inc
    participant Hub as app_state 泵

    OS->>Lib: 进程启动
    Lib->>Lib: 插件 init（lib.rs:74-81）+ manage CoreState/AppState（lib.rs:82,:121）
    Lib->>Win: setup: from_config 建窗 visible(false)（lib.rs:96-103）
    Note over Win: 此时不 restore（lib.rs:100-102 注释：等前端 auth 判定）
    Lib->>Lib: AppState::bootstrap（lib.rs:120）+ install_send_dedupe（lib.rs:124）
    Lib->>FE: 加载 win.html（tauri.conf.json:15）
    FE->>Lib: invoke core_dispatch identity.session.restore
    Lib->>Sess: ensure_local 开 messages.db（support_session.inc:134-154）
    Sess->>Sess: open_session（:9-67）：本地库/TOFU/hub/双泵
    alt 已登录
        FE->>Win: win_control restore（win.rs:99）
        Win->>Win: load window-state.json（:39）→ apply_startup_restore（win_size.rs:109）
        Win->>FE: show（win.rs:172-174）
    else 未登录
        FE->>Win: win_control resize 紧凑档（win_size.rs:34 tier_size）
        Win->>FE: show
    end
    Note over FE,Hub: 运行期：core://event 推送、win_control pin/max/fullscreen/resize
    FE->>Lib: security.lock / 登出
    Lib->>Sess: sign_out_confirmed（:224）：服务端撤销→回查→清 token/账号/水位
    Note over Sess,Hub: 泵停止时序未逐行证实（R-19）
    OS->>Lib: CloseRequested（lib.rs:129）
    Lib->>Win: win::save（lib.rs:130；win.rs:50-88 非原子写）
    alt macOS
        Lib->>Win: prevent_close + hide（lib.rs:132-138）
        OS->>Lib: Reopen → show/focus（lib.rs:144-150）
    else Windows/Linux
        Lib->>OS: 默认关闭（进程退出）
    end
```

### 5.2 窗口状态机（单 "main" 窗口假设）

```mermaid
stateDiagram-v2
    [*] --> CreatedHidden: setup visible(false) lib.rs:102
    CreatedHidden --> CompactShown: 未登录 resize+show
    CreatedHidden --> RestoredShown: 已登录 restore win.rs:99
    CompactShown --> RestoredShown: 登录后 restore/resize
    RestoredShown --> Maximized: toggle_maximize platform.inc:108 / win_control maximize
    Maximized --> RestoredShown: unmaximize（resize_policy 先还原 win_size.rs:73-88）
    RestoredShown --> Fullscreen: fullscreen platform.inc:124 / win_control
    Fullscreen --> RestoredShown: 退出全屏
    RestoredShown --> Pinned: pin=true win.rs:138（macOS 静默成功）
    Pinned --> RestoredShown: pin=false；resize 被拒 win_size.rs:79-88（rejected:"pinned"）
    RestoredShown --> Hidden: macOS 关窗 hide lib.rs:132-138
    Hidden --> RestoredShown: Reopen lib.rs:144-150 / win_control show
    RestoredShown --> Closed: Windows close → save → 退出
    note right of Pinned
        缺口：restore/show/center 不查 pin（R-06）
        win_control 绕过锁（R-05）
    end note
```

### 5.3 异常路径核对

| 异常路径 | 现状 | 证据 | 缺口 |
|---|---|---|---|
| 多显示器（拔副屏/分辨率变化） | restore 直接用保存的 x/y 调 `set_position`，无 `available_monitors()` 交集 | win_size.rs:109-117；win.rs:108 | **[仍存在]** 窗口可能在屏外；win.rs:2 注释"越界自动回中"未实现（R-06） |
| DPI 变化（跨屏拖拽/缩放改） | 仅在 resize 时取 `scale_factor()` 换算（win_size.rs:122）；无 `on_scale_factor_changed` 监听 | win_size.rs:45-58,121-123 | **[仍存在]** 物理像素保存/恢复在不同 DPI 间语义错位（R-06） |
| 崩溃恢复 | 仅在正常 CloseRequested 时 save；崩溃保留上一次成功状态；load 解析失败静默默认 | lib.rs:129-130；win.rs:39-48,88 | 写盘非原子（R-07）；崩溃时未保存最新尺寸（P3） |
| 登出竞态 | 登出清凭据/账号/事件水位，锁不清；窗口尺寸不重置（由前端驱动紧凑档） | support_session.inc:240-258；storage.inc:34-43（lock 独立） | 泵停止/在途回写未证实（R-19）；登出后窗口仍显示旧会话投影直到前端切换（P2，需前端配合） |
| pin × resize/max/fullscreen | `resize_policy`：pin 一律拒绝，max/fullscreen 先还原再 resize | win_size.rs:73-88,121-135 | **[已修复]** resize 路径正确；但 `win_control restore/show/center` 与 `platform.window.*` 不经过该策略（R-05/R-06） |
| save × maximize | 最大化时读旧 bounds 保存为还原尺寸，避免把全屏物理尺寸当 restore 值 | win.rs:50-71（maximized 分支读旧文件） | 旧文件缺失时回退当前全屏尺寸（win.rs:71），可能保存超大 restore 尺寸（P3） |
| 多窗口 | 全部硬编码 `get_webview_window("main")`，兜底取 `webview_windows().next()` | platform.inc:319-330；win.rs 全文件 | 仅支持单窗；第二窗口的 save/restore 不覆盖（当前 conf 仅一窗，P3 假设固化） |
| macOS 关窗 vs 退出 | 关窗 prevent_close+hide；Cmd+Q 走默认退出；Reopen 重显 | lib.rs:132-150 | 与 Windows 行为差异已显式处理，无明显缺口 |

---

## 6. 事件契约表

### 6.1 主通道 `core://event`（统一信封）

信封字段（support_events.inc:31-40）：`event_id`（`ev-{epoch}-{seq}`，:33）、`aggregate_id`、`aggregate_version:"1"`、`event_type`、`server_time_ms`（ISO 字符串）、`cursor:{stream_id,cursor}`、`payload`。发射统一经 `emit_core`（support_events.inc:21-46）：写内存 journal（:41）→ `app.emit`（:42）→ 异步落 SQLite（:45）。**唯一有意例外**：订阅补发重放已登记信封（support_subscribe.inc:211、support_persist.inc:335），不新增 seq。

| 事件名 | 发射点（唯一/多份） | 订阅点 | 清理 | payload 关键字段 |
|---|---|---|---|---|
| message.created | support_events.inc:75（入站）；messaging.inc:821（自己发送回显）——**两份发射源** | 前端 core://event 适配器 tauri-core.ts:72 | 适配器 unlisten tauri-core.ts:87-90 | msg_id/conv_id/seq/sender/body/direction/state/created_at_ms（support_events.inc:170-179） |
| message.updated | support_events.inc:75（recall 映射，ui_event_type :97-104）；messaging.inc:101（撤回 action） | 同上 | 同上 | 同上 + recall 语义 |
| conversation.upsert | support_events.inc:88（入站）；chat.inc:431,496,518,565,598,671,855,882；messaging.inc:231,284 | 同上 | 同上 | conv_id/kind/title/unread/pinned/muted/last_preview/last_at_ms/draft |
| unread.updated | messaging.inc:188,260 | 同上 | 同上 | `{total}` |
| group.members.updated | relations.inc:357（kick）、:485（add）、:515（remove）——**三处** | 同上 | 同上 | group_id/removed 或 added |
| group.updated | relations.inc:457（settings）、:583（announcement） | 同上 | 同上 | group_id/updated 或 announcement |
| contact.updated | relations.inc:196（tag/star） | 同上 | 同上 | 完整 contact（relations.inc:736-743） |
| session.state | support_session.inc:65（登录）、:253（登出）；identity.inc:120,152 | 同上 | 同上 | phase/account 或 `{phase:"signed_out"}` |
| qr.state | identity.inc:178,399,431 | 同上 | 同上 | ticket/challenge/状态 |
| preferences.updated | prefs.inc:59 | 同上 | 同上 | user_id/prefs |
| platform.shortcut | platform.inc:219（快捷键回调） | 同上 | 快捷键注销 platform.inc:230-236（无登出清理，R-16） | accelerator |
| search.invalidated | storage.inc:746（备份导入后） | 同上 | 同上 | `{}` |
| （chat 域其余） | chat.inc 多处（秘密聊天/会话投影） | 同上 | 同上 | 见 domains/chat.inc |
| （server/connection 域） | server.inc:57,90,113,123 | 同上 | 同上 | 连接状态/水位 |

### 6.2 旁路原生事件（不经 `core://event` 信封/游标）

| 事件名 | 发射点 | 前端订阅点 | 清理 | 备注 |
|---|---|---|---|---|
| im-in | app_state/events.rs:66 | **未在 apps/desktop-web/src 检出监听**（grep 仅命中注释/旧 UI） | Tauri 自动随窗口 | 收包泵原始帧，新 UI 走 forward_inbound → core://event；疑似旧通道残留（R-15） |
| im-down | app_state/events.rs:105 | 同上未检出 | 同上 | 仅 `{reason:"hub 连接断开"}` |
| im-outbox | app_state/hub.rs:184 | 未检出 | 同上 | 出包泵报告 sent/failed/throttled |
| call://rtc | callrtc/event_loop.rs:180,229,265 | **全仓零监听**（仅 commands.rs:783 注释提及） | 无 | 孤儿事件（R-15）；通话 UI 可能轮询 call_state |
| mac:menu | mac.rs:171 | 前端 3 处引用（grep） | 窗口级 | macOS 菜单动作 id |

### 6.3 订阅/补发/清理机制（正面事实）

- 前端**单一订阅适配器**：`tauri-core.ts:63-91`，`listen("core://event")` 后保存 `unlisten`，dispose 时 `unlisten?.()`（:87-90）；订阅回执经 `sendSubscribeAck` 通知 Rust（:86）。`win/platform.ts:93` 是通用 `listen` 包装器，调用方需自行持有返回的 unlisten（本次未全量审计其调用方清理，**未验证**）。
- Rust 侧订阅补发：`core_subscribe`（commands.rs:35）→ `subscribe`（support_subscribe.inc:114-140）；同进程环形 journal（`JOURNAL_CAP=512`，support_state.inc:686）真补发并按游标去重（:221-243）；跨重启走 SQLite 持久信封（support_persist.inc:277-346），缺口如实回 `gap/reason/refetch`（support_subscribe.inc:255-290）。
- **无 Rust 侧订阅者注册表**：Tauri `emit` 为扇出，监听器生命周期由前端管理；Rust 不持有订阅句柄，故不存在 Rust 侧泄漏，但前端多组件各自 `listen` 同一事件的风险由适配器收敛（当前仅一个适配器，正面）。
- **契约版本化**：信封有 `aggregate_version:"1"` 与 `contract_version:"1"`（dispatch.inc:601），但 `event_type` 与 payload 字段无 Rust 侧类型定义/版本迁移；契约主体在 `apps/desktop-web/src/shell/core-contract.ts`（跨域事实，§10）。

---

## 7. 存储与迁移现状

### 7.1 表结构 / 索引 / 约束（store.rs）

| 表 | DDL 行 | 主键/约束 | 索引 | 用途 |
|---|---|---|---|---|
| local_messages | store.rs:79-92 | **PK `(conv_id,seq,msg_id)`**（:90）；无 `(conv_id,msg_id)` 唯一约束 | `idx_local_messages_conv_msg` **非唯一**（:94-95，注释明示为兼容历史重复行） | 消息镜像 |
| secret_ttls | store.rs:97-103 | PK（conv_id 等） | — | 阅后即焚 TTL |
| core_kv | store.rs:105-110 | PK `key` | — | 账号/口令摘要/草稿/联系人 meta 等 |
| core_event_journal | store.rs:113-124 | PK `(scope,stream_id,seq)`（INSERT OR IGNORE 幂等） | `idx_core_event_journal_time`（:122） | 事件跨重启补发 |
| core_cursor_watermark | store.rs:126-133 | PK `(scope,stream_id)` | — | 每流持久水位（MAX 单调 upsert） |
| outbox（同库第二连接） | 由 `wxlike_client_core::outbox_kernel::Outbox::open` 建表（app_state/local_store.rs:10-13） | 见 client-core crate（本次未展开，**未验证**其唯一约束） | — | 未发送队列 |

- 连接配置：WAL + `busy_timeout=5000`（store.rs:73-76，注释与代码一致）；`LocalStore` 内部 `Mutex<Connection>` 串行化（store.rs 结构体）；`AppState.local: Arc<Mutex<Option<LocalStore>>>`（app_state/mod.rs:33），中毒用 `into_inner` 恢复。
- 数据目录：`WXLIKE_DATA_DIR` 覆盖 > `app_data_dir`（support_session.inc:24-30；support_persist.inc:35-44）；messages.db 与 outbox 同文件（app_state/local_store.rs:10-13）。

### 7.2 迁移机制

- **无版本化迁移链**：`LOCAL_SCHEMA_VERSION=1`（store.rs:16）；开库读 `PRAGMA user_version`，仅在 0 时建表并置 1（store.rs:136-143）；所有 DDL 为 `CREATE TABLE IF NOT EXISTS`（:79-133），注释明言"老库打开自动建表，无需手动迁移、不升 user_version"（:112）。
- 后果：新增**表**可自动建；新增**列/约束/索引**对老库不会生效（无 ALTER/回填），是 R-17 的根因。
- 备份导入：`validate_backup_db` 要求 `PRAGMA user_version == LOCAL_SCHEMA_VERSION`（storage.inc:495-503）且账号一致（:504-513）、含 local_messages 表（:514-523）；**跨版本备份直接拒绝，无前向迁移**（storage.inc:734-736）。
- 数据迁移（非 schema）：匿名事件 scope 登录后合并到账号 scope（support_persist.inc:162-191，幂等，失败不阻断登录）；旧版无账号 scope 一次性清理（support_persist.inc:366-374）；secrets 旧明文 map 首次读取就地加密迁移（platform.inc:700-739）。

### 7.3 并发模型

- 进程内：单连接 + Mutex（store.rs），所有 `append/kv_*/core_event_*` 串行；`AppState.local` 外层 `Arc<Mutex<Option<_>>>`，锁守卫在调用前释放以避免重入死锁（support_session.inc:156-166；app_state/local_store.rs:56-58 注释记录过死锁 R5）。
- 跨进程：**消息表无跨进程锁**（R-01）；发送去重有独立 JSON 文件 + `send_dedupe.write.lock` 跨进程文件锁（send_dedupe_store.inc:31-33,86-95,113-135），marker 租约 120s（:38）；SQLite WAL 允许多连接但写串行，`busy_timeout` 兜底。
- 事件落盘：`emit_core` 后 `std::thread::spawn` 异步写（support_persist.inc:76-106），写线程只持 `Arc<Mutex<Option<LocalStore>>>`，失败记账 `persist_health`（:99-104），订阅回执 `persisted=false`（support_subscribe.inc:266）。

### 7.4 清理策略

| 数据 | 策略 | 证据 |
|---|---|---|
| core_event_journal | 每 scope 2000 条 + 7 天，开库维护时清理（不动水位） | support_persist.inc:14-19,378-387；store.rs `core_purge_retention` |
| secret_ttls | 过期 TTL 清理（开库 + 定时 `start_ttl_purge`） | store.rs:555-568；app_state/local_store.rs:36 |
| send_dedupe | TTL 10 分钟 + CAP 1024 LRU；marker 按租约接管 | support_state.inc:690-694；send_dedupe_store.inc:188-196,264-291 |
| cache/ 目录 | 仅用户手动 `storage.cache.clear` 真删 `<data_dir>/cache/`（保留 db/outbox/drafts/secrets/keys） | storage.inc:119-144,235-264 |
| local_messages | **无保留/容量清理**；登出不清消息 | store.rs:79-95；support_session.inc:244-252（R-18） |
| 备份临时文件 | 导入/校验后删除 tmp 与 -wal/-shm | storage.inc:349-355,657-658,737-744 |

### 7.5 幂等/去重明确结论

1. **事件 journal / 水位 / kv：DB 层已保证幂等**——`core_event_journal` PK `(scope,stream_id,seq)` + `INSERT OR IGNORE`（store.rs:113-124）；水位 MAX 单调 upsert（store.rs:126-133）；`core_kv` PK key。
2. **消息表：DB 层未保证 `(conv_id,msg_id)` 唯一**——唯一约束是 `(conv_id,seq,msg_id)`（store.rs:90），`(conv_id,msg_id)` 为非唯一索引（:94-95）。去重靠 `LocalStore::append` 内"同锁先 SELECT 后 INSERT"（store.rs:499-508），**仅在单进程内有效**；跨进程、空 `msg_id`（`msg_id <> ''` 条件，:501）、同 msg_id 不同 seq 且锁外并发等场景可重复（R-01）。
3. **发送去重（客户端）**：同机/同数据目录/`(conv_id,token)` 维度，持久化 + 跨进程锁 + 并发合并（send_dedupe_store.inc:20-23 边界注释；support_state.inc:350-395）；**不覆盖跨设备/跨目录/不同 token**。
4. **发送幂等（服务端）**：HTTP `/api/conv/{conv}/send` 按 `(user_id,conv_id,idempotency_key)` 派生稳定 msg_id（server/src/history/model.rs:156-165；handlers.rs:257-264），同 key 不同参数冲突（handlers.rs:159）；QUIC 分支不携带该 key（见 §10、R-03）。

### 7.6 0.4.2 消息去重修复覆盖路径核实（[已修复] 但有残留）

修复要点：`LocalStore::append` 按 `(conv_id,msg_id)` 判重 + 非唯一索引 + 本地 `next_seq()`（store.rs:493-508；app_state/mod.rs:119-121）。逐条写入路径核实：

| 写入路径 | 调用链 | 是否经 append 判重 | 备注 |
|---|---|---|---|
| HTTP 发送回显 | messaging_http.rs:53-72 `append_http_echo` → app_state/mod.rs:197 `append_own_echo` → local_store.rs:87-94 → store.rs:475 | 是 | 本地 seq 由 `AppState::next_seq` 原子计数（mod.rs:119），非 per-conv 持久计数（见下） |
| 服务端历史合并 | messaging.inc:590-595 `merge_server_history` → `s.append(row)` | 是 | **错误被 `let _ =` 吞掉**（R-02）；同 msg_id 首写胜出不合并 |
| QUIC 发送回显 | app_state/mod.rs:197-202 → append | 是 | QUIC 成功后写本地回显 |
| 重发/outbox 泵 | app_state/hub.rs:121-135 `persist_local_echo` → append | 是 | 泵成功后落库 |
| 入站收包泵 | app_state/events.rs 收包泵 → app_state/hub.rs:138 `append_local_event` → append | 是 | typing/receipt 在 append 入口直接忽略（store.rs:477-479） |
| 备份导入 | storage.inc:745 `replace_local_db_atomically` 整库文件替换 | 不经过 append（整库替换） | 已做账号/schema/完整性校验（storage.inc:483-525），不涉及行级去重 |
| 事件迁移 | support_persist.inc:162-191 仅迁 `core_event_journal`/水位 | 不涉及消息表 | 幂等（移动 0 行） |

**残留风险**：① 判重非 DB 约束（R-01）；② 本地回显 seq 为进程内 AtomicU64（mod.rs:119-121），重启从 1 开始，与服务端 seq 共用 `seq` 列且无命名空间，不同消息可能同 seq（PK 含 msg_id 不冲突，但 `ORDER BY seq DESC` 并列顺序不确定，P2）；③ 首写胜出不合并权威更新（R-02）。

---

## 8. 测试覆盖缺口清单（按风险排序）

> 现有测试资产：`tests.inc` 39 个单测；`tests/` 19 个集成文件（catalog_drift、core_bridge_e2e、core_events_resume、lock_gate、bridge_{wallet,call,content,discover,files,mini,video}_auth、bridge_no_fake_success、p2_messages、secret_chat、shared_handlers、backup、win_shell_e2e、ui_commands、support）。

| 优先级 | 缺口 | 现状证据 | 建议测试 |
|---|---|---|---|
| P1 | 消息去重的跨进程/跨 seq/空 msg_id 场景 | 仅单进程单测（tests.inc:369-465 覆盖 send_dedupe 跨进程文件锁，但不覆盖 store.append 跨进程） | 两进程同库并发 append 同 `(conv,msg_id)`；空 msg_id 不判重；同 msg_id 不同 seq |
| P1 | DB 版本迁移链（老库升级） | 无迁移机制（R-17）；backup.rs 仅验 schema 相等 | 构造 v1 老库（缺新列/索引）→ 开库 → 断言 ALTER/回填/索引；备份跨版本拒绝/迁移 |
| P1 | HTTP→QUIC 歧义失败双发 | R-03，无测试 | mock HTTP 超时但服务端已收 → 断言不自动 QUIC 重发或服务端去重 |
| P1 | `platform.file.read_chunk` 路径沙箱 | R-04，lock_gate 仅测锁定拒绝 | 解锁态读 `../`、绝对路径、符号链接、超大文件；断言白名单/句柄令牌 |
| P2 | 窗口多显示器/DPI/崩溃恢复/登出竞态 | win_shell_e2e.rs 覆盖 login/send/restart/cursor/contacts/prefs/favorite/mini/idempotent/unauth（:288-983），**无**多屏/DPI/崩溃/登出泵竞态 | mock monitor 断开、scale_factor 变化、kill 进程后恢复、登出时泵在途 |
| P2 | `win_control` 与锁策略一致性 | lock_gate.rs:66 仅测 core_dispatch 锁闸门 | 锁定态 invoke win_control show/restore/resize/pin 应被拒/一致 |
| P2 | 事件契约 schema/重复发射/孤儿通道 | core_events_resume.rs 覆盖游标补发/recall 映射；无 payload schema 与重复 emit 测试 | 快照测试 event_type/payload；自己发送不重复 message.created；call://rtc 订阅决策 |
| P2 | 登出/换号消息与事件清理 | bridge_no_fake_success.rs 覆盖凭据撤销（:276-395），但不验 local_messages 清理（R-18/R-19） | 登出后 messages.db 内容/泵停止/水位 scope 清理 |
| P2 | relations.list N+1 与假投影 | R-09/R-10，无 HTTP 调用计数测试 | mock server 计数 `/api/friends` 调用次数；profile 非好友字段断言 |
| P2 | 快捷键重复注册/登出清理 | R-16，无测试 | 重复 register 返回 CONFLICT；登出后快捷键失效 |
| P2 | 备份导入原子性/回滚 | backup.rs:51 覆盖加密/账号/schema；未覆盖替换中途失败回滚（storage.inc:665-711） | 模拟 rename/reopen 失败 → 旧库完整恢复 |
| P3 | CSP/能力最小权限回归 | 前端有 host-config.test.ts 测双 CSP 交集（apps/desktop-web/src/host-config.test.ts，connect-src 排序等值断言）；Rust capabilities 仅 default.json | 断言 capabilities 不含 fs/shell/http；CSP 无 unsafe-eval |
| P3 | 死代码/补丁债守卫 | catalog_drift 防 action 漂移，但不防复制 handler（R-11）/名实不符（R-12） | 静态扫描重复 handler 函数体；IMPL 注册表与运行时 NotImpl 交叉 |
| P3 | 窗口状态文件原子写/损坏回退 | R-07，无测试 | 写一半截断 JSON → load 回退默认且不崩 |

**已覆盖良好的关键路径（避免重复建设）**：发送幂等缓存/并发/持久化（tests.inc:69-686）、事件游标补发与跨重启缺口（core_events_resume.rs 全文件）、锁闸门（lock_gate.rs）、钱包/各域鉴权（bridge_*_auth.rs）、登出撤销确证（bridge_no_fake_success.rs:276-395）、备份加密与账号校验（backup.rs）、共享 handler 白名单（shared_handlers.rs）、catalog 静态漂移（catalog_drift.rs）、win_shell 主链路 E2E（win_shell_e2e.rs）。

---

## 9. 本域目标架构提案

### 9.1 分层与目录结构（文件级）

```
ui/src-tauri/src/
├── main.rs / lib.rs            # 仅组合根：插件、manage、generate_handler、run 事件
├── ipc/
│   ├── commands.rs             # 仅 3 个 core 命令 + 收敛后的 window 命令（薄适配）
│   └── window_command.rs        # win_control 并入：锁/校验/错误信封与 dispatch 同源
├── bridge/
│   ├── dispatch.rs             # 路由表 + 锁闸门（现 dispatch.inc 主体）
│   ├── errors.rs               # BridgeError 分层 + 稳定 code + redact（删 From<String> 启发式）
│   ├── validation.rs           # 统一参数校验（param_str/path_id/amount/array + 类型化 Params）
│   ├── events.rs               # EventType 枚举 + typed payload + 版本号 + 去重
│   └── contract.rs             # 与 apps/desktop-web core-contract.ts 同源生成
├── domain/
│   ├── messaging/               # send/recall/forward/draft/conversation（messaging.inc 拆分）
│   ├── relations/              # 含 kick/member.remove 合并（R-11）
│   ├── storage/                # cache/backup/location（storage.inc）
│   ├── platform/               # window/notification/autostart/shortcut/secrets/file/clipboard
│   ├── identity/  wallet/  call/  content/  discover/  mini/  settings/
├── host/
│   ├── window_manager.rs       # 单一窗口真值：restore/resize/pin/max/fullscreen + 显示器/DPI
│   ├── window_state.rs         # 原子持久化（tmp+rename）
│   ├── shortcuts.rs  tray.rs  secrets.rs  autostart.rs
├── storage/
│   ├── db.rs                   # 连接/WAL/迁移链入口
│   ├── migrations/             # v1__init.sql … vN__*.sql（事务、user_version 递增）
│   ├── local_messages.rs       # append 幂等（DB 唯一约束 + ON CONFLICT）
│   ├── event_journal.rs  cursor_watermark.rs  kv.rs  dedupe.rs
└── app_state/
    ├── http.rs  hub.rs  recv_pump.rs  outbox_pump.rs  lifecycle.rs（登出停泵）
```

### 9.2 关键类型签名草案

```rust
// bridge/errors.rs —— 分层错误，稳定 code，对外 message 脱敏
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    #[error("validation: {field}: {reason}")]
    Validation { field: &'static str, reason: String },
    #[error("unauthenticated")] Unauth,
    #[error("forbidden: {0}")] Forbidden(String),
    #[error("not found: {0}")] NotFound(String),
    #[error("conflict: {0}")] Conflict(String),
    #[error("rate limited")] RateLimited { retry_after_ms: Option<u64> },
    #[error("offline: {0}")] Offline(String),
    #[error("dependency: {0}")] Dependency(String),
    #[error("not implemented: {missing}")] NotImpl { since: &'static str, missing: String },
    #[error("cancelled")] Cancelled,
    #[error("internal: {0}")] Internal(#[source] anyhow::Error),
}
impl BridgeError { pub fn code(&self) -> &'static str { /* 稳定映射 */ } pub fn redacted_message(&self) -> String { /* 不含 path/内部链 */ } }

// bridge/validation.rs —— 类型化参数，替代手搓 unwrap_or_default
pub trait Validate: Sized { fn validate(p: &Value) -> Result<Self, BridgeError>; }
pub fn required_str(p: &Value, k: &str) -> Result<String, BridgeError>;
pub fn path_id(p: &Value, k: &str) -> Result<String, BridgeError>;   // 现 param_path_id
pub fn amount_cents(p: &Value, k: &str) -> Result<i64, BridgeError>;

// bridge/dispatch.rs —— handler trait，catalog_drift 可静态/运行时双重核对
pub trait ActionHandler: Send + Sync {
    const ACTION: &'static str;
    fn handle(&self, ctx: &Ctx<'_>, req: &CoreRequest) -> Result<Value, BridgeError>;
}
pub struct Ctx<'a> { pub app: &'a AppHandle, pub state: &'a AppState, pub core: &'a CoreState, pub lock: LockView }

// bridge/events.rs —— 类型化事件 + 版本
#[derive(Serialize)]
pub struct EventEnvelope<T: Serialize> {
    pub event_id: String, pub event_type: EventType, pub aggregate_id: String,
    pub aggregate_version: u32, pub server_time_ms: String,
    pub cursor: EventCursor, pub payload: T,
}
pub trait EventBus { fn emit<T: Serialize>(&self, ty: EventType, agg: &str, payload: T); }

// storage/local_messages.rs —— DB 层幂等
pub enum AppendOutcome { Inserted, DuplicateKept, Updated }
pub trait MessageStore {
    fn append(&self, row: &MessageRow) -> Result<AppendOutcome, StoreError>; // ON CONFLICT(conv_id,msg_id)
    fn migrate(&self, from: u32, to: u32) -> Result<(), StoreError>;          // 版本链
}

// host/window_manager.rs —— 单一窗口真值，pin/显示器/DPI 策略集中
pub trait WindowManager {
    fn restore(&self, authenticated: bool) -> Result<(), WindowError>;
    fn resize(&self, w: f64, h: f64) -> Result<ResizeOutcome, WindowError>; // 内含 pin/max/fullscreen 策略
    fn set_pin(&self, on: bool) -> Result<(), WindowError>;
    fn on_monitor_changed(&self) -> Result<(), WindowError>;                  // 越界回中 + DPI 重算
}
```

### 9.3 保留 / 重写 / 删除 / 合并决策

| 决策 | 对象 | 理由 |
|---|---|---|
| **保留** | 单一路由 `dispatch` + `CoreReply` 信封；锁策略 codegen（build.rs）；事件游标补发/持久化/缺口回执；secrets keyring+AEAD 兜底；备份加密+原子替换+账号/schema 校验；send_dedupe 跨进程锁与并发合并；catalog_drift 静态对账；生产零 panic 纪律 | 主干设计正确且有测试保护 |
| **重写** | 错误模型（删 `From<String>` 启发式、分层 + redact，R-13/R-14）；校验层统一（R-22）；存储迁移版本链 + 消息唯一约束（R-01/R-17）；事件类型化契约（R-15）；窗口管理收敛 + 显示器/DPI/pin 策略（R-05/R-06）；`IMPLEMENTED_ACTIONS` 口径拆分（R-12） | 架构级根因或名实不符 |
| **删除** | commands.rs 未注册旧命令（R-21）；`relations.group.member.remove` 复制 handler（R-11，并入 kick）；`win_control` 与 `platform.window.*` 重复面（R-05，合并）；CI `createUpdaterArtifacts` 或补齐 updater（R-20）；`call://rtc`/`im-in` 等无订阅旁路事件（R-15，接入或删除） | 死代码/重复/矛盾配置 |
| **合并** | kick ↔ member.remove（共享 handler + 白名单）；win_control ↔ platform.window.*（单一 window 命令）；support_params ↔ 各域手搓校验；`im-in/im-down/im-outbox` 归入 `core://event` 或显式声明为内部通道；HTTP/QUIC 发送幂等键统一（R-03） | 消除双轨与补丁债 |

### 9.4 补丁债系统性识别方法

1. **为过测试/绕守卫而复制逻辑**：典型即 R-11（member.remove 注释明言为避开共享处理器白名单）。正确做法是把共享 fn 加入 `VETTED_SHARED_HANDLERS`（catalog_drift.rs:74-84）并在 `tests/shared_handlers.rs` 补行为测试——白名单本就是为"一条 fn 服务多臂"设计。
2. **为绕锁/绕目录而开第二命令面**：R-05（win_control）。正确做法是让第二面复用 dispatch 的锁闸门、错误信封与 catalog 登记，而非另起 `Result<_,String>`。
3. **为静态对账而把桩登记为 IMPLEMENTED**：R-12。正确做法是注册表分"已路由/已实现"，catalog_drift 增加运行时 NotImpl 扫描。
4. **复制校验而非复用助手**：R-22（kick 手搓 vs remove 用 param_path_id）。正确做法是统一 `param_path_id/required_str`，并加静态扫描防止新裸 `unwrap_or_default` 取参。

---

## 10. 跨域接口事实（影响服务端/前端契约）

1. **服务端幂等维度**：`(user_id, conv_id, idempotency_key)`，派生 `msg_id = SHA256(key || user || conv)` 前 16 字节（server/src/history/model.rs:156-165）；HTTP 发送 `POST /api/conv/{conv_id}/send` 在 body 读 `idempotency_key`（server/src/history/handlers.rs:257-264），同 key 不同参数返回冲突（handlers.rs:159）。**桌面端仅 text/image 带 key 走 HTTP**（messaging.inc:669 起 `messaging_send_wire_body`）；file/voice/sticker 与无 key 走 QUIC（messaging.inc:747-756），QUIC 分支不携带该 key——跨通道重复风险见 R-03。
2. **HTTP 控制面 vs QUIC 数据面**：控制面经 `AppState.http()`（ureq，Bearer 头由 `wxlike-client` 统一挂载，token 不入错误消息，support_http.inc:37-39）；QUIC hub 经 `AppState::connect_hub`（support_session.inc:74-96），连不上不阻断登录，消息进 outbox 由泵补发（support_session.inc:69-70 注释）。
3. **前端 invoke 面极小**：`apps/desktop-web/src` 仅 3 个命令调用——`core_dispatch`（tauri-core.ts:36，3 处封装）、`core_subscribe`、`core_capabilities`；其余业务全部走 action 字符串。契约类型在 `apps/desktop-web/src/shell/core-contract.ts`（`ErrorCode`、`ActionRequest/Response`、`EventEnvelope`），Rust 侧 `CoreRequest/CoreReply/CoreError`（types.inc:14-41）与之对应；catalog_drift 含前端契约对账（tests/catalog_drift.rs）。
4. **事件契约**：前端唯一业务订阅 `core://event`（tauri-core.ts:72），信封 `event_id/cursor/payload`；`core_subscribe` 支持游标 `null/裸序号/epoch:seq/{stream_id,cursor}`（support_subscribe.inc:85-94），gap 回执 `reason/refetch`（:282-286）。`mac:menu` 为 macOS 原生旁路（mac.rs:171）。
5. **锁策略前后端同源**：`contracts/lock-policy.json` 经 `build.rs:23-31` 调 `scripts/lock-policy/validate.mjs` 校验并 codegen 为 Rust 常量（build.rs:93-101），前端由同一 JSON 生成（dispatch.inc:572 注释）；锁定时 allow/deny/deny_prefixes 三态在 dispatch.inc:68-84 执行。**注意**：`win_control` 不经此策略（R-05）；`app.capabilities` 出现在 lock allow 列表（lock-policy.json:11）但实际能力命令是 `core_capabilities`（独立命令），该条目为无害冗余/潜在漂移（P3）。
6. **capabilities 与 CSP**：`capabilities/default.json:6-10` 仅授 `core:default`、`core:event:default`、`notification:default`，不授 fs/shell/http/opener；但 Tauri v2 中**自定义 `#[tauri::command]` 不受 capabilities ACL 约束**，故 `platform.file.read_chunk` 的文件能力须在 Rust 侧自证安全（R-04）。CSP 见 tauri.conf.json:33（无 script-src，回退 self；style unsafe-inline；connect-src 含 `ipc:` 与 `http://ipc.localhost`）；`ci/jobs/desktop/tauri.release.override.json` 仅覆盖 bundle（含 `createUpdaterArtifacts:true`），**不改 CSP**；前端 `apps/desktop-web/public/index.html:15` 仅 meta refresh 到 `/win.html`，无 meta CSP。
7. **数据目录与备份格式**：`WXLIKE_DATA_DIR` 可覆盖（便携/e2e 隔离，support_session.inc:24-30）；备份格式 `wxlike-backup-v2`（storage.inc:266-267），ChaCha20Poly1305 + 本机 `backup-device.key`（:291-320），AAD 绑定账号/版本/大小/摘要（:322-331），导入需 `confirmation:"IMPORT"` 且 outbox 为空（:720-727）。
8. **应用锁与凭据**：锁口令 Argon2id + 随机盐 PHC 落 `core_kv.lock_passcode_sha`（storage.inc:45-77；support_session.inc:108-130 兼容旧裸 SHA-256）；系统钥匙串优先、不可用时 AEAD 文件兜底（platform.inc:381-472,543-628），`data.storage` 如实报 `os_keychain/file/unknown/none`。
9. **版本与更新**：`app.info` 版本取编译期 `CARGO_PKG_VERSION`（storage.inc:757-765）；`app.update.check` 恒 `NOT_IMPLEMENTED`（storage.inc:786-808；STUBBED support_state.inc:1182），Cargo.toml 无 `tauri-plugin-updater`，但 CI override 开了 updater 工件（R-20）。
10. **窗口契约**：前端经 `win_control`（action 闭集：pin/minimize/maximize|zoom/close/fullscreen/resize/show/restore/center，win.rs:133-187）与 `win_state`（win.rs:115-123）交互；`platform.window.*` 是 core_dispatch 内的另一套（platform.inc:102-133），两者需在契约层统一（R-05）。

---

## 附：审计方法与未验证项

- **方法**：只读 `Read/Grep/Bash(wc/find/sed)`；未修改任何文件、未 commit/push、未运行 `cargo`/构建/测试。行号基于 `origin/main=9fe3a6d` 工作树 `wt/audit-044`。
- **未验证（需运行时/进一步审计）**：
  1. R-19 登出时 recv/outbox 泵停止与在途 append 时序（需读 `app_state/hub.rs` 泵循环与 `connect_hub` 代次守卫并跑竞态测试）。
  2. `app_state/hub.rs` 中 outbox 表的唯一约束/重试退避细节（属 `wxlike_client_core::outbox_kernel`，本次未展开）。
  3. 前端 `win/platform.ts:93` 通用 listen 包装器所有调用方的 unlisten 清理（仅确认适配器主路径 tauri-core.ts:87-90）。
  4. `callrtc/` FFI/unsafe 与 WebRTC 资源释放（本审计聚焦桥与宿主，未逐行审）。
  5. `catalog_drift`/全部测试在当前基线是否全绿（只读纪律未执行；按任务基线假定 0.4.3 可构建）。
  6. 服务端 QUIC 信封是否携带幂等键（仅确认桌面 QUIC 分支不发，R-03 的服务端侧需另审 `server/src` QUIC 入口）。
  7. `tauri.conf.json` 中 `plugins`/`bundle` 其余字段与 `gen/schemas` 生成产物未逐项核对。
- **本文件为唯一产出**：`docs/architecture/02-tauri-bridge.md`；未在代码树写入其他文件。
