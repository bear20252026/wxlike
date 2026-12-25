# G03 桌面壳三块补缺：秘密聊天 / 本地历史 / 会话管理 —— 落地计划与实现说明

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围：把旧 UI 独占、新桌面壳（`apps/desktop-web` + `core_bridge`）仍缺的三块在
> **不恢复旧 UI** 的前提下落成真实代码。
> 所有权：仅写 `crates/message/**`、`crates/features/messaging/**`（新建 crate）、
> `apps/desktop-web/src/features/chat/**`、`apps/desktop-web/src/features/contacts/**`、
> `integration-requests/G03/**`、`docs/plan/chat.md`，以及**新建**
> `ui/src-tauri/src/core_bridge/domains/chat.inc`。
> 未改：`dispatch.inc`、`support_state.inc`、`apps/desktop-web/src/shell/**`、根 `Cargo.toml`、
> `server/src/lib.rs`、`crates/api/**`、`server/src/*_mount.rs`、`contracts/lock-policy*`、
> `scripts/**`、其他组 crate。未 commit / 未 push / 未 reset，工作树原有他人未提交改动原样保留。
>
> 说明：任务指定先读的 `contracts/domains/messaging/` 目录在本仓库**不存在**（`contracts/domains/`
> 下无 messaging 子目录），非遗漏；action 形状以 `desktop-bridge-contract.md` 第七节注册协议、
> 既有 `ui/src-tauri/src/core_bridge/messaging.inc` 与 `crates/message` 域实现为准。

## 1. 三块各自实现了什么

### 1.1 会话管理（置顶 / 免打扰 / 归档 / 标记未读 / 归档 / 删除 / 批量 / 未读一致性 / 排序 / 恢复窗口）

**域层 `crates/message`（workspace 成员 `wxlike-message`，`cargo check -p wxlike-message` 通过）**

- `src/session_manage.rs`（新建）：
  - `session_mark_unread(user, conv_id)`：把本机手动基线压到 `head-1`，保证未读至少 +1；
    写 `session_unread_flag`，**不回写共享 `read_cursor`**，避免一台设备标记未读把其他设备已读游标回退。
  - `session_clear_unread_flag` / `session_mark_read(user, device, conv_id, seq)`：后者先 `read_ack`
    推进账号读游标（单调不回退），再清本机手动标记；失败如实返回，不伪装已读。
  - `session_delete_local(user, conv_id)`：**本机删除**，写 `session_local_delete` 墓碑，
    进入 `DELETE_RECOVER_WINDOW_MS = 7 天` 恢复窗口；窗口内重复删除**幂等返回原墓碑、不延长窗口、
    不重复发事件**；`session_restore_local` 恢复（窗口内/已恢复返回 true，从未删除返回 false，幂等 no-op）；
    `session_list_deleted`（回收站）、`session_purge_expired_local_deletes`（过期物理清墓碑）。
  - `session_batch_pref` / `session_batch_mark_read` / `session_batch_delete_local` /
    `session_batch_restore_local`：逐条执行，返回 `BatchReport { total, succeeded, failed, results[] }`，
    单条失败进 `results[].error`，**部分失败不伪装整批成功**。
- `src/conversations.rs`（修改）：`ConversationRow` 增加 `manual_unread`、`local_delete_status`、
  `recover_until_ms` 等字段；`conversations_managed(...)` 在既有列表 SQL 上叠加：
  手动未读（`session_unread_flag`）、本机删除过滤（默认列表隐藏 `status='deleted'`，
  `include_deleted=true` 时回收站可见）、归档/置顶/免打扰偏好；排序固定 **置顶 → 最后消息时间倒序**。
- `src/store/mod.rs`（修改）：`SCHEMA_SQL` 追加 `session_local_delete`、`session_unread_flag`
  两张本机表与索引（`CREATE TABLE IF NOT EXISTS`，客户端 SQLite，不需要 G00 服务端迁移编号）。
- 与**服务端语义分开**：本机删除（7 天可恢复墓碑，消息仍在服务端信箱与本地历史库）与
  全端删除 `delete_conversation`（G03-03 既有，软删投影 + `conversation.deleted` /
  `search.index.remove` / `attachment.release` 域事件）是不同命令、不同事件；本模块不重复实现全端删除。

**桥碎片 `ui/src-tauri/src/core_bridge/domains/chat.inc`（新建，未被 include，见第 4 节）**

- `messaging.session.list/pin/mute/archive/mark_unread/mark_read/delete_local/restore/
  delete_everywhere/batch/recover_window` 共 12 个处理器 + `chat_router`。
- 置顶/免打扰复用既有 `core_kv` 键 `conv_flags:{conv_id}`（与 `messaging.inc` 列表/菜单同源，真实落盘、幂等）；
  归档标志同键追加 `archived`；手动未读用 `chat:unread_mark:{conv_id}`；本机删除墓碑用
  `chat:local_delete:{conv_id}`。写成功后 `emit_core("conversation.upsert" | "conversation.deleted_local" |
  "conversation.restored_local", ...)`。
- `mark_read` 清本机标记并调 `state.http().mark_conv_read(&id)`，服务端失败如实报错。
- `batch` 逐条调 `chat_session_op`，汇总 `{total,succeeded,failed,results}`。
- `delete_everywhere` 当前显式 `BridgeError::NotImpl`（服务端全端删除路由缺失，见第 3 节），
  **不把本地删除伪装成全端删除**。

**前端 `apps/desktop-web/src/features/chat`（自有 `actions.ts`，未改 shell ACTIONS）**

- `session-menu.tsx`（新建）`SessionRowMenu`：置顶/免打扰沿用已登记 `ACTIONS.conversationPin/Mute`
  （保留 `row-menu-pin/mute/read` testid 与既有测试），归档/标记未读/本地删除/恢复走 `CHAT_ACTIONS`；
  本地删除两步确认（"7 天内可恢复"）；**仅在 dispatch 返回 ok 后才 toast + `onChanged` 重取 + 关闭菜单**，
  失败保持菜单打开并显示内联错误，无前端假乐观/先删后回滚。
- `session-batch-bar.tsx`（新建）`SessionBatchBar`：批量置顶/免打扰/归档/标已读/删除，
  逐条 op 交 `messaging.session.batch`，按 `succeeded/failed` 如实提示，失败项列错误。
- `conversation-list.tsx`（修改）：旧 `RowMenu` 删除并替换为 `SessionRowMenu`；头部新增
  历史搜索入口（`conv-history-search`）与批量模式开关（`conv-batch-toggle`）；批量模式下行内复选框、
  点击行改为勾选；底部渲染 `SessionBatchBar`；列表底栏文案改为"置顶优先 · 时间倒序"；
  保留 `conv-virtual-window`、`conv-conv-spring`、`conv-conv-lin`、`conv-${id}` 等既有 testid。

### 1.2 本地历史（本地消息库 / 分页 / 跳转定位 / 搜索 / 保留期容量清理 / 与游标 journal 关系）

**域层 `crates/message/src/local_history.rs`（新建）**

- 表 `local_history_message`（`msg_id` 唯一，`INSERT OR IGNORE` 去重）、`local_history_cursor`
  （按会话记 `last_sync_seq` 水位，单调 `MAX` 推进）、`local_history_retention`（会话/全局保留策略）。
- `local_history_merge(rows)`：同一事务内按 `msg_id` 去重合并 + 逐会话 upsert 同步水位，
  重复补发/重放不产生第二行、事务中断无半批；返回 `MergeReport { inserted, duplicated, cursor_seq }`。
- `local_history_page(conv_id, before_seq, limit)`：keyset 分页（`seq < before_seq`，`before_seq=0`
  表示最新一页），SQL `ORDER BY seq DESC LIMIT n+1` 后反转为**升序**返回，`next_before_seq` 为本页最旧 seq。
- `local_history_jump(conv_id, target_seq, before, after)`：取目标前后窗口（升序）与 `target_index`，
  目标不在库中返回最近窗口（不伪造定位）。
- `local_history_search(conv_id, query, after_id, limit)`：本机 `LIKE` 检索（不依赖 FTS5），
  `escape_like` 转义 `%/_/\`，命中片段 `make_snippet` 按字符边界切片；keyset 按内部行 id 翻页。
- `local_history_retention_get/set`：会话行 > 全局 `*` 行 > 代码默认（180 天 / 10000 条）；
  `local_history_purge(now_ms)` 先按保留期年龄 DELETE、再按每会话容量保留最新 N 条（真实 DELETE，
  不是界面隐藏），返回 `PurgeReport { deleted_by_age, deleted_by_capacity, remaining }`；
  `local_history_clear(conv_id)` 只清本机消息副本与同步水位（**不动服务端信箱**）；
  `local_history_stats(conv_id)` 返回 `(count, min_sent_at, max_sent_at)`。
- 与持久游标/journal 的分工：本地库只记"已合并最大 seq"水位用于去重与离线可读；**事件流补发由
  core_bridge 的 journal/持久游标（G03-02 设备持久化确认）负责**，二者不重复补发；端到端联调待 G03-02。
- 离线可读：全部读本机 SQLite；在线增量合并走 `local_history_merge`，与服务端 `mailbox` 读扩散信箱分开存储。

**桥碎片 `chat.inc`**

- `messaging.history.page`：走既有 `with_local` + `LocalStore.page`（真实本机分页，升序）。
- `messaging.history.search`：在线代理既有 `GET /api/search/messages?q=&conv_id=&limit=`
  （`authed_json`，离线/未挂载如实折错，不返回假结果）。
- `messaging.history.jump`：`LocalStore.page` 取目标前向窗口并算 `target_index`。
- `messaging.history.retention.get/set`：策略落 `core_kv`（`chat:retention:{conv_id}`，真实持久化、幂等）。
- `messaging.history.purge/clear/stats`：当前显式 `BridgeError::NotImpl`（`[WIRING]`，
  权威实现已在 `wxlike-message::local_history_*`，待 R1 登记 `wxlike-features-messaging` 后接 `ChatService`，
  桥内不做假删除/假统计）。

**前端**

- `history-search.tsx`（新建）`HistorySearchDialog`：关键词搜索、loading/error/empty/结果态；
  NOT_IMPLEMENTED 时展示"尚未在桌面桥接通"的真实文案；点击命中调 `onJump(conv_id, seq)`。
- `chat-view.tsx`（修改）：接收 `jumpSeq/onJumpConsumed`，在已载消息内按 `data-msg-seq`
  `scrollIntoView` 居中并高亮 2.4s；目标不在当前分页时调 `messaging.history.jump` 记录定位并 toast
  提示向上加载，**不伪造滚动**。
- `chat-page.tsx`（修改）：提升 `jump {convId,seq}` 状态，跨会话跳转先 `navigate` 再把 seq 传给新 `ChatView`，
  消费后清除。

### 1.3 秘密聊天（会话密钥协商 / 阅后即焚 / 截图转发禁用标记 / 退出即清 / 密钥明文不落盘）

**域层 `crates/message/src/secret_chat.rs`（新建）**

- `SecretKeyAgreementPort` trait（`propose/agree/rotate` 等）+ 缺省 `NotImplementedAgreement`：
  无真实 E2EE 传输适配器时所有协商方法返回 `SecretError::NotImplemented`，**绝不返回伪造 proposal_id/密钥或 active**。
- `SecretChatService::enable(conv_id, peer_user_id)` fail-closed：协商未接通即 `NotImplemented`；
  `status` 返回 `agreement="unavailable"`、`enabled=false` 与本机策略；`disable_conv` 清该会话内存计时器。
- `SecretBurnRegistry`：进程内 `Mutex<HashMap<key,(conv_id,burn_at,ttl)>>`，`arm/tick/confirm_destroyed/
  clear_conv/exit_clear/active_count`；只存 id 与时间，**不存明文/密钥**。
- `EphemeralSecretStore`：阅后即焚明文库（内存），`put/get/arm_read/expire/clear_conv/exit_clear`，
  到期物理移除；`SecretChatService::exit_clear` 清全部计时器与明文库。
- `SecretPolicy`：`screenshot_blocked/forward_disabled/copy_disabled/exit_clear/burn_after_read`
  标记 + `enforcement="ui_only_until_native_channel"`（UI 级标记，原生强制待平台接入，不谎称已拦截）。
- 秘密消息**不写入** `local_history_message`（见 `local_history.rs` 模块头约束）。

**桥碎片 `chat.inc`**

- `secret.session.agree/enable`：显式 `BridgeError::NotImpl`（无真实 E2EE 通道，不伪造密钥/启用成功）。
- `secret.session.status`：返回 `enabled=false, agreement="unavailable", reason, policy`；
  `secret.session.disable` 清该会话 `static CHAT_SECRET_BURNS` 内存计时器并发事件；
  `secret.session.exit_clear` 清空全部进程内计时器（`emit_core("secret.session.exit_cleared")`）。
- `secret.message.burn`：校验 `ttl_ms ∈ [1000, 604800000]`，写进程内 `static Mutex`（`persisted:false`）；
  `secret.message.tick` 到期返回 `destroyed[]`；`secret.policy.get` 返回策略标记。
  计时器仅内存，退出应用即清空，密钥/明文不落盘。

**前端**

- `secret-chat.tsx`（新建）：
  - `SecretChatButton`：会话头部盾牌入口（`chat-secret-entry`，带 `data-conv-id`）。
  - `SecretChatDialog`：打开即拉 `secret.session.status`；"尝试启用"点击后若桥回 NOT_IMPLEMENTED，
    内联展示"真实 E2EE 密钥协商通道尚未接入，不会伪造加密成功"；策略清单如实标注 UI 级；
    阅后即焚计时可选 10/30/60 秒武装，成功后渲染 `SecretCountdownBubble`（本地 250ms 倒计时，
    到期调 `secret.message.tick` 并提示销毁）；"退出即清"调 `secret.session.exit_clear`。
  - `SecretCountdownBubble`：纯展示 + 本地计时，到期回调，不代表服务端已销毁。
- `chat-view.tsx`（修改）：头部接入 `SecretChatButton` + `SecretChatDialog`。
- `features/contacts/contact-detail.tsx`（修改）：好友操作区新增"秘密聊天"按钮（`contact-secret`），
  先 `conversationEnsure` 取得 `conv_id` 再开对话框；会话建立失败如实 toast，不伪造入口可用。

### 1.4 桌面 feature crate `crates/features/messaging`（新建，未进根 workspace）

- `Cargo.toml`：包名 `wxlike-features-messaging`，依赖 `wxlike-message`（path）、serde/serde_json/thiserror。
  为在**未登记根 members** 时仍可独立 `cargo check --manifest-path`，末尾临时加了空 `[workspace]` 表；
  **R1 登记根 members 后必须删除该表**（见第 4 节）。
- `src/actions.rs`：`CHAT_ACTIONS` 27 个 action id 常量 + params/data serde 类型（与桥、前端三处一致）。
- `src/service.rs`：`ChatService` 门面，薄封装 `wxlike-message::MessageStore` 的本地历史/会话管理/秘密聊天方法，
  统一 `FeatureError`；`src/lib.rs` 导出。独立 `cargo check --manifest-path` exit 0。

## 2. 明确的 adapter / NOT_IMPLEMENTED / 未做

| 能力 | 位置 | 状态 |
| --- | --- | --- |
| 真实 E2EE 会话密钥协商/传输 | `secret_chat::SecretKeyAgreementPort` + `NotImplementedAgreement`；桥 `secret.session.agree/enable` | **NOT_IMPLEMENTED**，fail-closed，禁止伪造密钥/`enabled=true`；待 G00 服务端路由 + 原生 E2EE 通道 |
| 阅后即焚的服务端销毁/跨端同步 | `secret_chat::SecretBurnRegistry`、桥 `secret.message.burn/tick` | 仅**本机进程内存**计时与销毁状态；`persisted=false`，不代表服务端/对端已销毁 |
| 截图/转发/复制的原生强制拦截 | `SecretPolicy`（`enforcement=ui_only_until_native_channel`） | 仅 UI 标记；原生平台强制待 G10-04/G10-05 |
| 全端删除会话（服务端语义） | 桥 `messaging.session.delete_everywhere` | **NOT_IMPLEMENTED**（`server/src/history/mod.rs` 无全端删除路由）；本机删除请用 `delete_local` |
| 本地历史 purge/clear/stats 的桥接线 | 桥 `[WIRING]` 处理器 | 域实现已在 `wxlike-message` 并测试通过；桥当前回 NOT_IMPLEMENTED，待 R1 接 `ChatService` |
| 本地历史离线检索的桥接线 | `wxlike-message::local_history_search` | 域实现已就绪；桥 `history.search` 当前在线代理 `/api/search/messages`，离线本机检索待 `ChatService` 接线 |
| 桥碎片注册 | `ui/src-tauri/src/core_bridge/domains/chat.inc` | 文件已建、`rustfmt --check` 通过，**尚未被 include/路由**（R1），故当前不参与 cargo 编译 |
| 前端 action 登记 shell 能力目录 | `features/chat/actions.ts` | id 由 feature 自持；**未改 shell ACTIONS**，待 W1 登记 |
| 秘密聊天/批量/历史搜索的 shell 路由挂载 | `features/chat/**`、`features/contacts/**` | 已接入既有 `ChatView`/`ConversationList`/`ContactDetail`/`ChatsPage`，无需新路由；W1 负责能力目录与事件类型合并 |
| 与 G03-02 持久游标/journal 的端到端补发联调 | `local_history_cursor` vs 设备 journal | 本地去重/水位已实现；事件流补发与不重复补发待 G03-02 合入后联调 |

## 3. 待注册清单（交给 R1 / W1 / workspace / G00）

> 完整机器可读清单见 `integration-requests/G03/G03-desktop-chat-blocks.yaml`（含每个 action 的
> params/data 形状）。本节为摘要。

### 3.1 R1：桥 include + 路由臂 + IMPLEMENTED 目录（`dispatch.inc`/`support_state.inc` 由 R1 改，本任务只读）

1. `core_bridge.rs` 在 `dispatch.inc`/`messaging.inc` 之后 `include!("domains/chat.inc");`
   （与 `domains/calls.inc`、`domains/commerce.inc` 同范式；chat.inc 只定义 `chat_router`/`act_*`，不自我注册）。
2. `dispatch.inc` 的 `route_for` 加 `("secret", _) => chat_router`（当前无 `secret` 前缀臂）；
   `messaging_router` 的 match 加 `messaging.history.*` 与 `messaging.session.*` 臂并委托 `chat_router`
   （这些前缀仍属 messaging 域，必须进 `messaging_router`）。
3. 把 27 个 action id 登记进 `support_state.inc` 的 `IMPLEMENTED_ACTIONS`（或先 `STUBBED_ACTIONS`）；
   注意 `history.purge/clear/stats`、`session.delete_everywhere`、`secret.session.agree/enable`
   返回的是显式 `BridgeError::NotImpl` 而非 stub 成功，目录语义应保留"可达但未完整实现"。
4. 可选：登记 `wxlike-features-messaging` 依赖后，把 chat.inc 中 `// [WIRING]` 处理器改调 `ChatService`。
5. 锁策略：`messaging.*`/`secret.*` 属业务动作，默认 `LockPolicy::Locked`；若产品要求锁定时可查历史，
   由 lock-policy 所有者（非本任务）在 `contracts/lock-policy*` 调整。

### 3.2 W1：shell ACTIONS 登记与类型合并（`shell/core-contract.ts` 由 W1 改，本任务未改）

- 把 `CHAT_ACTIONS` 的 27 个 id 加入 shell `ACTIONS` 映射及 params/data 类型。
- 合并 shell `Conversation` 类型与前端本地扩展 `SessionConversation`（`archived/manual_unread/local_delete`），
  以及 `core_subscribe` 事件 `conversation.upsert/deleted_local/restored_local`、`secret.session.*`。
- 组件已挂在既有路由，W1 只需确保能力目录/事件订阅接通。

### 3.3 workspace member（R1 改根 `Cargo.toml`，本任务禁止改）

- 根 `Cargo.toml` members 增加 `crates/features/messaging`（包名 `wxlike-features-messaging`）。
- 登记后删除 `crates/features/messaging/Cargo.toml` 末尾临时空 `[workspace]` 表，即可 `cargo check -p wxlike-features-messaging`。

### 3.4 G00：服务端路由（当前缺失，桥不做假代理成功）

- `POST /api/secret/session/agree|enable|disable`、`/api/secret/keys` 轮换 + 真实 E2EE 传输适配器。
- 全端删除会话路由（服务端语义：删投影 + 发域事件，区别于本机 `delete_local` 与 G03-03 的 `conversation.clear`）。
- 本地历史保留期/容量清理与服务端持久游标/journal 的关系确认（本机 purge/clear 不触发服务端补发）。

## 4. 自检真实结果（2026-12-06，本机 vm 云主机）

> 工具链：`~/.cargo/bin`（stable）、Node v22.23.4（`/opt/nodejs/22/bin`）、`apps/desktop-web/node_modules/.bin/tsc`。

- `cargo check -p wxlike-message`：**exit 0**。仅既有 warning：根 workspace 依赖 `x25519-dalek`
  未使用（`unused_workspace_dependencies`，非本轮错误）。
- `cargo check --manifest-path crates/features/messaging/Cargo.toml`：**exit 0**（独立 manifest，
  连带编译 `wxlike-message`）。
- `cargo test -p wxlike-message`：**exit 0**，全部通过：
  单元 5 + `g03_01_submit` 16 + `g03_02_delivery` 12 + `g03_03_conversations` 15 +
  `g03_05_push_sync` 17 + `g03_desktop_blocks` 9 + `mailbox_contract` 24 = **98 passed / 0 failed**。
  既有红线 `g03_03_conversations`（含 `delete_conversation` 二次调用 `BadOwner`）未改且通过。
- 前端 `npx tsc --noEmit`（在 `apps/desktop-web`）：**最终 exit 0，0 error**。
  首轮 exit 2 共 3 个错误，均在本任务自有文件并已修复：`conversation-list.tsx` 误删仍在使用的
  `Pin/BellOff` 导入（TS2304）、`secret-chat.tsx` `SecretChatButton` 的 `convId` 未使用（TS6133，
  改为写入 `data-conv-id` 与 aria-label）。最终轮无并行 agent 错误。
- 前端既有测试（定向）：`vitest run src/features/chat/chat.test.tsx src/features/contacts/contacts.test.tsx`
  **exit 0，8 passed**（chat 5 + contacts 3）；`conv-virtual-window`/`conv-conv-spring`/`conv-conv-lin`/
  `composer-input`/`message-scroller` 等 testid 保留，contacts 用例未破坏。
- 桥碎片 `domains/chat.inc`：`rustfmt --edition 2021 --check` **exit 0**（已格式化）。
  **注意：该文件未被 `core_bridge.rs` include，cargo 不编译它**；R1 include 后需在 `wxlike-ui` crate
  再 `cargo check` 一次，可能暴露宏/可见性/签名问题（已主动修正 `opt_str` 返回 `Option<String>` 传给
  `&str` 形参的三处，但无法在未 include 状态下保证全部类型正确）。
- 禁用项 grep：自有前端文件无 `invoke(`/`@tauri-apps/api`/`ipcRenderer`/`fetch(`（无 raw IPC）；
  `secret_chat.rs`/`chat.inc` 无伪造加密成功标记。

### 自检中发现并修复的真实缺陷

1. **死锁（导致后台测试挂起 22 分钟）**：`local_history_retention_set` 持有 `self.c()` 返回的
   `MutexGuard<Connection>` 时又调用 `self.local_history_retention_get`（内部再次 `self.c()` 锁同一
   `std::sync::Mutex`，不可重入）→ futex 永久等待。修复：写库块结束先 `drop(guard)` 再读回。
   修复后 `g03_desktop_blocks` 9 个测试 0.04s 全部通过。
2. **测试契约对齐**：初版集成测试把 `local_history_page(before_seq=0)` 误断言为"最旧一页"，
   与实现/文档的"最新一页、升序返回、游标为本页最旧 seq"契约不符；该测试是本任务新建文件（非既有红线），
   已按正确 keyset 契约修正并补 `before=2` 翻页与 `before=1` 严格小于用例。

## 5. 还剩的具体缺口

1. R1 注册：include chat.inc、`route_for` 的 `secret` 臂、`messaging_router` 的 history/session 臂、
   `support_state.inc` 目录；include 后在 `wxlike-ui` 编译并修类型。
2. W1：把 27 个 id 登记进 shell `ACTIONS`，合并 `Conversation` 扩展字段与 `core_subscribe` 事件类型。
3. R1/G00：根 `Cargo.toml` 登记 `crates/features/messaging` 并删除该 crate 临时空 `[workspace]` 表；
   给 `ui/src-tauri` 加依赖后把 `[WIRING]` 处理器切到 `ChatService`（purge/clear/stats、全端删除、秘密协商）。
4. G00：真实 E2EE 密钥协商/传输路由与适配器；全端删除会话路由；本地历史清理与服务端 journal/游标关系确认。
5. 原生强制：截图/转发/复制禁用目前仅 UI 标记，需 G10-04/G10-05 平台能力落地。
6. 秘密聊天阅后即焚的服务端/对端销毁语义、跨端同步与退出即清的持久化保证（当前仅本机内存）。
7. 本地历史离线检索在桥层的接线（域实现已就绪，桥 `history.search` 目前仅在线代理）。
8. 本轮按任务要求未跑全仓 `cargo test --all-targets` 与全量 `vitest`（并行 agent 正在改 ui/媒体等文件，
   避免越权与相互干扰）；`crates/features/messaging` 内未写 `#[cfg(test)]`（门面薄封装，权威逻辑在 wxlike-message 已测）。
