# win 桌面壳 Action 映射表 × 页面真实/演示矩阵（0.4.2 重盘）

> 用途：`docs/win-service-contract.md` 的配套矩阵。Wave 0 冻结 service 层与契约；
> 第一轮 `r2/docs` 以 `f79cbe5` 重盘，第二轮 `r2/docs2` 以 `bd8ef27`（0.4.1）重盘；
> **本轮 0.4.2（`r42/docs`，起点 `4c61355` = `r42/int` 合并 `r42/ui`+`r42/ci`+`r42/idem`+`r42/a1`..`r42/a4`，版本 commit `b51af66`）以当前工作树代码为唯一事实来源重盘**，状态列以当前代码为准，不照抄旧矩阵结论。旧基准 `1f7688f`/`d424a28`/`f79cbe5`/`bd8ef27` 均为历史基准。
>
> 核对方法：对每个页面/交互 `grep` 实际 action 调用（`svc.*` / `getWinCoreClient().call`）、
> `isDemoMode()` 分支与失败/回滚路径；桥侧在 `ui/src-tauri/src/core_bridge/**` 复核 action 注册与 handler 本体；服务端在 `server/src/**` 复核路由是否真实存在。
> 找不到代码证据的写"未核实"，不臆造；**桥/service 有但页面无调用入口，或 handler 曾恒返回假成功/恒 0，一律在证据列点名**。
>
> **0.4.2 版本**：已统一 bump 到 **0.4.2**（`ui/src-tauri/tauri.conf.json:4`、`tauri.macos.conf.json:4`、`apps/desktop-web/package.json:3`、`package-lock.json` 根 `version` 与 `packages[""].version`），`ci/jobs/tests/test_release_version.py` 四源一致性通过（218 tests / skipped=2）。
> 统计口径与可复跑计数命令见 `docs/win-real-demo-inventory.md` §0。
>
> 状态图例（三档，状态列只允许这三个词；补充说明放"证据"列）：
> - **真实**：页面经 `win/service`（或页面目录内 typed `getWinCoreClient()`）调用了桥中存在的 action；
>   写操作失败有回滚 / toast 真实错误码 / 保留 FAILED 重试入口。纯本地交互（选中态、字母索引、窗口控制）
>   也标"真实"，证据列注明"本地 UI，无 core action"。
> - **演示**：仅 `isDemoMode()` 分支渲染 fixture / 本地 toast；**或真实态下仍只做本地 state/toast、
>   未调任何桥 action**（证据列注明"真实态仍为本地占位"）。
> - **未实现**：桥无该 action；或桥/service 有但页面无调用入口；页面以禁用态 / 占位 / 显式提示呈现，
>   不做假成功。原因细分（桥无 / service 未封装 / 页面未接 / 范围外）见 `docs/win-real-demo-inventory.md`。
>
> **三档计数（0.4.2，`4c61355`+`b51af66`，由 `docs/win-real-demo-inventory.md` §0 命令实跑得到）**：§一 A 动作 **82** 条（真实 **70** / 演示 **1** / 未实现 **11**）；§二 B 页面 **50** 条（真实 **41** / 演示 **4** / 未实现 **5**）。
>
> ### 0.4.1 → 0.4.2 对比（旧版 A 74=53/1/20、B 50=39/5/6）
>
> | 表 | 0.4.1 合计（真/演/未） | 0.4.2 合计（真/演/未） | 新增行 | 修掉（未实现/演示→真实） | 回退/点名（真实→未实现或假实现） | 仍未实现 |
> |---|---|---|---|---|---|---|
> | §一 A 动作 | 74（53/1/20） | 82（70/1/11） | +8 | 12 | 1（群改名） | 11 |
> | §二 B 页面 | 50（39/5/6） | 50（41/4/5） | 0 | 2 | 0 | 5 |
>
> - **A 表新增 8 行**：群入群审批/全员禁言（真实）、群设置读取（真实）、群公告读/写（真实）、我的群备注（真实）、群成员添加（真实）、群成员移除（未实现：桥/service 有但 win UI 无入口）、群二维码（未实现）、小程序卸载（真实）。
> - **A 表修掉 12 条（→真实）**：会话过滤、草稿清除、消息转发、星标写、联系人资料/备注/共同群、系统通知自测、存储状态、清除缓存（旧标"已实现"实为恒 0 假实现，本轮真删 `cache/`）、开机自启、朋友圈通知中心、收藏详情/改标签、发现搜索。
> - **A 表回退 1 条**：群聊改名旧标"真实"，本轮核实服务端无 `PUT /api/groups/{id}` 路由、桥 handler 对 `name` 显式 NOT_IMPLEMENTED（`relations.inc:389-392`），UI 禁用（`group-settings.tsx:388-413`），改判**未实现**。
> - **B 表修掉 2 条**：发现设置弹窗（退出登录接真，演示→真实）、发现搜索面板（未实现→真实）。
> - 计数可由 `docs/win-real-demo-inventory.md` §0 脚本复核；新增/翻转均在对应行证据列标注"0.4.2"。
>
> **历史基准（仅留档）**：0.4.1 `bd8ef27` A 74（53/1/20）/B 50（39/5/6）；`f79cbe5` A 73（52/1/20）/B 49（36/9/4）；`1f7688f`/`d424a28` A 72（50/1/21）/B 49（36/9/4）。

---

## 一、Action 映射表（页面/交互 → action → 参数 → 投影 → 失败码 → 幂等键 → 状态 → 证据）

> 幂等键规则以 `docs/win-service-contract.md` §4 为准；下表"幂等键"列只列 service 实际生成的键。

### 1. auth / 登录 / 锁（`service.auth`）

| 页面/交互（组件） | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 启动恢复会话（宿主闸门） | `identity.session.restore` | `{}` | `AuthState.phase/account` | UNAUTHENTICATED→signed_out；TIMEOUT→error | 无（读） | 真实 | `win/main.tsx:52`（useAuthGate）；`win/pages/login/real-login.tsx:261`；service `app-service.ts:563` restoreAuth；桥 `identity.inc:81` |
| 登录态投影刷新 | `identity.session.projection` | `{}` | `AuthState` | UNAUTHENTICATED/TIMEOUT | 无 | 真实 | service `app-service.ts:583` refreshProjection；常量 `shell/core-contract.ts:192`；事件流 `win/main.tsx:32` startEvents（页面无手动刷新按钮，由事件/恢复驱动） |
| 账号密码登录（PasswordForm） | `identity.session.login` | `{username,password}` | phase=authenticated,account | UNAUTHENTICATED/CONFLICT/VALIDATION | `identity.session.login:${username}` | 真实 | `win/pages/login/password-form.tsx:40`；service `app-service.ts:590`（key `:593`）；桥 `identity.inc:11` |
| 扫码登录-创建二维码（useQrLogin） | `identity.qr_login.create` | `{}` | `qr{challenge_id,qr_content,expires_at_ms}` | TIMEOUT/INTERNAL | `identity.qr_login.create:start` | 真实 | `win/pages/login/use-qr-login.ts:204`；service `app-service.ts:610`；桥 `identity.inc:156` |
| 扫码登录-轮询状态 | `identity.qr_login.poll` | `{challenge_id}` | `qr.state`；CONFIRMED/SUCCESS→restore | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实 | `use-qr-login.ts:116`（2s 起指数退避封顶 15s：`:36-37,:180-183`；页面隐藏暂停 `:111-114`）；service `app-service.ts:628`（字面量 `QR_LOGIN_POLL_ACTION` `:28`）；桥 `domains/identity.inc:714` |
| 取消扫码 | `identity.qr_login.cancel` | `{challenge_id}` | 清空 qr，phase=signed_out | TIMEOUT | `identity.qr_login.cancel:${challengeId\|active}` | 真实 | `use-qr-login.ts:241`；service `app-service.ts:653`（key `:656`）；桥 `identity.inc:166` |
| 锁定（锁屏快捷键 / `?state=lock` 兜底） | `security.lock` | `{}` | phase=locked,locked=true | UNAUTHENTICATED | 无（service 未生成 key） | 真实 | 快捷键 `win/main.tsx:79`（⌘⌃Q/Win+L，`:70-87`）；路由兜底 `real-login.tsx:247`；service `app-service.ts:666`；桥 `identity.inc:107`。**注意：TitleBar 无锁按钮**（`win/shell.tsx:13-70` 只有窗口 pin/min/max/close） |
| 解锁（LockScreen 密码框） | `security.unlock` | `{password}` | phase=authenticated | UNAUTHENTICATED/VALIDATION | 无（service 未生成 key） | 真实 | `win/pages/login/lock-screen.tsx:35`（失败内联报错 `:38,:74-80`）；service `app-service.ts:673`；桥 `identity.inc:124` |
| 退出登录（设置→账号 tab） | `identity.session.logout` | `{}` | 桥调用后本地 `beginSessionBoundary("logout")`，宿主闸门回 `#/login` | 桥失败被吞但本地边界始终执行（`app-service.ts:733-736`）；页面 catch toast（`settings-real.tsx:571-584`） | 无（service 未生成幂等键，`app-service.ts:732` 直调） | 真实 | **0.4.2 复核**：`AccountPaneReal.signOut()` → `service.auth.logout()`（`settings-real.tsx:571-584`，按钮 `:608-610`，`disabled={signingOut \|\| !account}`）；service `app-service.ts:729-738`；桥 `identity.inc` logout 臂。**发现页弹窗退出本轮也已接真**（`discover/settings-modal.tsx:23-34,84-90` → `svc.auth.logout()`），不再是 no-op；残留：该弹窗其余"管理存储/更改位置/清空记录"与本地开关仍为占位（见 §二 B 表） |
| 手机端确认/提醒/成功三态 | 无桌面 action（手机端参考稿） | — | 路由态 `state=phone-*` | — | — | 演示 | 仅 `win/pages/login.tsx:342` DemoLoginContent（`isDemoMode()` 分支 `:389-390`）；真实态 `RealLoginContent` 无手机端参考稿 |

### 2. conversation / 会话列表（`service.conversation`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 会话列表（RealChatRows） | `messaging.conversations.list` | `{filter,query,limit,offset}` | `ConversationState.items/unreadTotal` | TIMEOUT/UNAUTHENTICATED | 无（读） | 真实 | `win/shell/conversation-list.tsx:162-166`（初次加载 `listConversations`）；service `app-service.ts:741-766`；桥 `messaging.inc:1`、`dispatch.inc:211` |
| 选中会话（行点击） | 本地 `conversation.select(id)` | `conv_id` | `selectedId`（UI 态，无 action） | — | — | 真实 | `conversation-list.tsx:202-205`（行 `onClick`）；service `app-service.ts:769`（本地 UI，无 core action） |
| 列表过滤 all/unread/groups | `messaging.conversations.list`（`filter` 参数） | `{filter}` | 过滤后 items | TIMEOUT | 无（读） | 真实 | **0.4.2 修掉（旧误判"未实现"）**：`ConversationFilterBar`（`conversation-list.tsx:47-93`，三档 `CONV_FILTERS` `:39-43`）；`changeFilter` `:51-58` 先 `svc.conversation.setFilter(filter)` 再 `svc.conversation.list(filter, conv.query)` `:55`。**真实过滤在 list 的 `filter` 参数**（service `app-service.ts:748` 透传；桥 `messaging.inc:407-434` 支持 unread/groups）；`conversation.setFilter`（`app-service.ts:773-777`）只是本地 store 门面，不发请求 |
| 列表头"新建聊天"加号 | 本地路由 `go("/contacts")`（无 core action，选人后才 `conversation.ensure`） | — | 跳转通讯录选择器 | — | — | 真实 | 加号 `onClick={() => go("/contacts")}`（`conversation-list.tsx:138-145`）；选人后由 `conversation.ensure` 建/取会话（`contacts-real.tsx:553-564`）。残留：macOS 菜单 `wx:new-chat` 广播仍无监听者（`main.tsx:122-126`），见 §三 |
| 搜索会话（RealChatsListHead） | `messaging.conversations.list` | `{query}` | 匹配 items | TIMEOUT | 无 | 真实 | `conversation-list.tsx:103-111`（防抖，卸载清 timer）；service `app-service.ts:741` |
| 置顶/取消置顶（行菜单 + 群设置弹窗） | `messaging.conversation.pin` | `{conv_id,value}` | 回显 pinned（乐观+回滚） | CONFLICT/TIMEOUT | `messaging.conversation.pin:${convId}:${value}` | 真实 | 行菜单 `win/shell/conversation-actions.ts:26`；群设置弹窗 `win/pages/chat/group-settings.tsx:113-124`（`svc.conversation.setPinned`，开关 `:361-366`）；桥 `dispatch.inc:212` |
| 免打扰/取消（行菜单 + 群设置弹窗） | `messaging.conversation.mute` | `{conv_id,value}` | muted（乐观+回滚） | CONFLICT/TIMEOUT | `messaging.conversation.mute:${convId}:${value}` | 真实 | 行菜单 `conversation-actions.ts:40`；群设置弹窗 `group-settings.tsx:126-136`（开关 `:376-381`）；桥 `dispatch.inc:213`（复用 pin handler） |
| 全部已读（列表头按钮） | `messaging.conversation.read_all` | `{}` | unreadTotal=0（乐观+失败精确回滚） | TIMEOUT | `messaging.conversation.read_all:all` | 真实 | `conversation-actions.ts:52`；service `app-service.ts:824`；桥 `dispatch.inc:214` |
| 草稿读取（进入会话） | `messaging.draft.get` | `{conv_id}` | `drafts[convId]` | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实 | `win/shell/conversation-draft.ts:65`；桥 `messaging.inc` draft.get 臂 |
| 草稿保存（离开/切会话） | `messaging.draft.save` | `{conv_id,text}` | `drafts[convId]` | VALIDATION/TIMEOUT | `messaging.draft.save:${convId}:${text}` | 真实 | `conversation-draft.ts:83`（失败 toast 且不清空输入）；桥 `messaging.inc` draft.save 臂 |
| 草稿清除（发送成功后） | `messaging.draft.clear` | `{conv_id}` | 删除本地 drafts 键 | TIMEOUT | `messaging.draft.clear:${convId}` | 真实 | **0.4.2 修掉（旧误判"页面零调用"）**：发送成功后 `composer.tsx:160` 调 `svc.conversation.clearDraft(convId)`（在 `setText("")` `:156` 之后，失败仅 toast `:161-163`）；service `app-service.ts:861-871`；桥 `messaging.inc:337-345`（`kv_delete draft:{conv_id}`） |
| 发起/确保会话（通讯录详情发消息） | `messaging.conversation.ensure` | `{user_id}` | 新建/已有 conversation | UNAUTHENTICATED/TIMEOUT | service 未生成 key | 真实 | `win/pages/contacts/contacts-real.tsx:553-564`（失败 toast）；桥 `dispatch.inc:216` |

### 3. message / 消息（`service.message`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 历史分页（上拉/进入） | `messaging.messages.page` | `{conv_id,limit,before}` | `byConv[convId]`、nextCursor/hasMore | TIMEOUT/UNAUTHENTICATED | 无（读） | 真实 | `win/pages/chat/messages.tsx:260-290`（首屏/分页 effect）；service `app-service.ts` message 域；桥 `dispatch.inc:212` |
| 发送文本（RealComposer） | `messaging.send` | `{conv_id,body,client_msg_id,idempotency_key}` | 乐观 PENDING→SENT/LOCAL_QUEUED | CONFLICT/VALIDATION/TIMEOUT | 前端 `messaging.send:${convId}:${clientMsgId}`（`errors.ts` stableIdempotencyKey）；桥去重 token 优先 `idempotency_key` 否则 `client_msg_id`；服务端按 `(user,conv,key)` 派生 msg_id | 真实 | **0.4.2 幂等结论重写（旧"服务端不保证"已过期）**：① 前端确定性键 + 重试复用——`composer.tsx:146-170`（`svc.message.send` `:155`）、service `app-service.ts:923-945`（生成 key `:931`，`executeSend` `:952-982` 透传 `:963`）、FAILED 重试复用 `:992`；② 桥进程内三层——`messaging.inc:634-664`（`send_dedupe`，key=`(conv_id,token)` `:645-651`，TTL/CAP/InFlight 合并），文本/图片带 key 走 HTTP body `messaging_send_wire_body` `:700-722`（key 入 body `:718-720`）、`send_body_by_kind` `:731-773`（text HTTP `:747-755`、image `:758-772`；file/voice/sticker 与无 key 仍走 QUIC `:774+`）；③ **服务端去重**——`server/src/history/model.rs:156-166` `idempotent_msg_id=SHA256(key,user,conv)[:16]`，`server/src/history/handlers.rs:257-276` 同键同参回读原 msg_id 重放（`:265-267`）、同键异参 `QuoteReplayConflict`→409（`:273-275`），转发同口径 `handlers.rs:346,439`。**剩余风险**：跨设备 key 不同、超 TTL/CAP、QUIC 分支（file/voice/sticker/无 key）、HTTP 失败回退 QUIC 的窄窗口、同键异参 409；详见 `docs/desktop-messaging-idempotency.md` |
| 失败消息重试（气泡"重试"，两条路径） | `messaging.send`（复用）/ `messaging.retry` | 同 send；或 `{msg_id}` | FAILED→PENDING→SENT；LOCAL_QUEUED→重发 | CONFLICT/TIMEOUT | FAILED 复用原 send key；LOCAL_QUEUED 用 `messaging.retry:${msgId}` | 真实 | **0.4.2 修掉 retryServer 页面缺口**：本地 FAILED 走 `retrySend`（`messages.tsx:345-359`，按钮 `:509-517`，service `app-service.ts:985-997` 复用 key `:992`）；**LOCAL_QUEUED 走 `retryServer`**（`messages.tsx:362-376`，按钮 `:494-505`，`isServerQueued` `:84-86`；service `app-service.ts:1000-1005` → `messageRetry` `:1003`；桥 `messaging.inc:56-81` `outbox.requeue` `:78`）。两条路径不混用 |
| 撤回（自己消息气泡按钮） | `messaging.recall` | `{conv_id,msg_id}` | 消息 state=RECALLED | FORBIDDEN/CONFLICT/TIMEOUT | `messaging.recall:${convId}:${msgId}` | 真实 | `messages.tsx:390-401`（按钮 `:520-530`）；桥 `messaging.inc` recall 臂 |
| 转发（消息菜单→选目标） | `messaging.forward` | `{from_conv_id,msg_ids,target_conv_ids}` | `created` 计数 | VALIDATION/TIMEOUT | `messaging.forward:${from}:${msgIds}:${targets}` | 真实 | **0.4.2 修掉（旧"无页面调用"已过期）**：消息气泡右键/按钮入口 `messages.tsx:379-388`（`openForwardMenu`）、气泡 `onContextMenu` `:479`、单条"转发" `:531-541`、右键菜单项 `:555-571`、弹窗挂载 `:572-577`；选择器 `win/pages/chat/forward-picker.tsx:36-44`（拉会话）、确认 `:59-72` → `svc.message.forward` `:63`（失败保留弹窗 `:66-69`）；service `app-service.ts:1023-1033`；桥 `messaging.inc:114-163`（循环 targets×msg_ids，返回 `created` `:150-162`）。注：macOS 原生右键菜单对 demo 消息仍是 toast（`macos/context-menu.tsx:113-123`），真实 Windows/Web 路径已通 |
| 已读上报（进入/可见/聚焦） | `messaging.read` | `{conv_id}` | 会话 unread=0、unreadTotal 扣减 | TIMEOUT | `messaging.read:${convId}` | 真实 | `messages.tsx:176-216`（1s 节流 `:180`，失败静默重试一次 `:195`）；桥 `messaging.inc` read 臂 |
| 发送图片/文件（Composer 附件） | `media.upload.begin`→`media.upload.part`→`media.upload.complete` + `messaging.send`(body.image/file) | 512KiB 分片，完成后 `{conv_id,body:{kind,media_id}}` | 附件消息 SENT | TIMEOUT/VALIDATION | send key 同文本规则 | 真实 | `composer.tsx:176-207`（`handleFiles`，先 `uploadAttachment` `:191` 拿 media_id，失败不调 send）；`win/pages/chat/media-api.ts:50/:70/:81`；桥 `media.inc:1` |
| 图片预览/大图（历史消息） | `media.blob.get` | `{media_id}` | 字节分片 base64 | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实 | `win/pages/chat/image-preview.tsx:83` fetchMediaBlob；桥 `media.inc:284`、`dispatch.inc:262`。注意：`win/pages/overlays.tsx` 全局 `ImagePreview` 仍是占位导出 |
| 表情/截图/语音输入/按住说话 | 无独立 action（本地面板/录音） | — | 本地 UI；语音消息走 media.upload+send | — | — | 未实现 | 真实态显式"暂未接入"toast：`composer.tsx:257,275,280,283,290`；演示态为"演示态"toast（`composer.tsx:34` DemoComposer 不调 onSend） |

### 4. contact / 通讯录（`service.contact`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 联系人列表（RealContactsListBody） | `relations.list` | `{query,star,tag}` | `ContactState.items/tags` | TIMEOUT/UNAUTHENTICATED | 无 | 真实 | `contacts-real.tsx:242-248`（`list(query,star,tag)` `:243-244`）；service `app-service.ts:1068`；桥 `relations.inc:1` |
| 字母索引（ContactsIndexBar） | 本地过滤/滚动 | letter | 滚动定位（无 action） | — | — | 真实 | `win/pages/contacts/contacts-view.tsx:25-39`（DOM 滚动，本地 UI）；挂载 `contacts.tsx:36` |
| 星标朋友（星标筛选 / 星标写） | 读：`relations.list`(star=true)；写：`relations.star.set` | `{star}` / `{user_id,star}` | 星标分组 | TIMEOUT | `relations.star.set:${userId}:${star}`（service `setContactStar` 生成） | 真实 | **0.4.2 修掉（旧"service 无写方法"已过期）**：筛选 `contacts-real.tsx:345-357`（starOnly）；写 `toggleStar` `:228-239`（`svc.contact.setStar` `:232`）、列表行星标按钮 `:405-419`、详情页星标 `:581-592`；service `app-service.ts:1152`；桥 `dispatch.inc:282`（`relations.star.set` 复用 `act_relations_tag_set`） |
| 好友请求列表（RequestsPanel） | `relations.requests.incoming` | `{}` | `ContactState.requests` | TIMEOUT | 无 | 真实 | `contacts-real.tsx:251-255`；桥 `relations.inc` requests 臂 |
| 发起好友请求（请求表单） | `relations.request.send` | `{user_id,message}` | 请求已发 | CONFLICT/VALIDATION | `relations.request.send:${userId}` | 真实 | `contacts-real.tsx:118-141`（`sendRequest` `:131`）；service `app-service.ts:1108`；桥 `relations.inc:55` |
| 接受请求（请求卡片） | `relations.request.accept` | `{request_id}` | 移出 requests | CONFLICT/TIMEOUT | `relations.request.accept:${requestId}` | 真实 | `contacts-real.tsx:93-104`（`acceptRequest` `:96`，失败 toast 且列表不变）；桥 `relations.inc:79` |
| 拒绝请求（请求卡片） | `relations.request.decline` | `{request_id}` | 移出 requests | CONFLICT/TIMEOUT | `relations.request.decline:${requestId}` | 真实 | `contacts-real.tsx:106-116`（`declineRequest` `:109`）；桥 `dispatch.inc:278` |
| 拉黑（详情页确认弹窗） | `relations.block` | `{user_id,blocked:true}` | contact.blocked=true，列表派生过滤 | FORBIDDEN/CONFLICT | `relations.block:${userId}` | 真实 | `contacts-real.tsx:566-578`（`blockContact` `:568`）；service `app-service.ts:1131`；桥 `relations.inc:104,120-124`（必须显式 `blocked:true`） |
| 群聊改名（群设置弹窗） | `relations.group.settings.set`（仅 `name` 入参时） | `{group_id,name}` | 期望群名称更新 | NOT_IMPLEMENTED（桥显式拒绝，不打 405） | — | 未实现 | **0.4.2 回退（旧标"真实"错误）**：服务端 `crates/platform/src/groups.rs` 只挂 `GET /api/groups/{id}`，**无 `PUT /api/groups/{id}` 改名路由**；桥 `relations.inc:389-392` 见 `name` 即返回 `BridgeError::NotImpl`（"服务端未提供群改名接口"），不做部分写入；UI 输入框禁用 + 原因 `group-settings.tsx:388-413`（`title` `:401`）。**缺层：服务端群改名路由（PUT /api/groups/{id}）**；桥与 UI 已 fail-closed |
| 群入群审批 / 全员禁言（群设置弹窗开关） | `relations.group.settings.set` | `{group_id,join_approval}` / `{all_muted}` | 开关回显 + `group.updated` 事件 | VALIDATION/TIMEOUT | `relations.group.settings.set:${chatId}:${key}` | 真实 | `group-settings.tsx:138-155`（`onToggleGroupSetting` → `groupSettingsSet` `:145`，失败回滚 `:149`），开关 `:470-489`（按 `groupSettings.writable` 禁用 `:474,:488`）；桥 `relations.inc:395-416,441-464`（分别 `PUT /api/groups/{id}/approval`、`/mute-all`）；service `app-service.ts:1701-1710`。**边界**：`visibility`（public/private）桥已支持（`relations.inc:417-431`）但 win UI 无控件，属"桥有/页面未接"；`join_approval` 服务端无 GET 读接口，`settings.get` 回 `join_approval_readable=false`（`relations.inc:676-678`） |
| 群设置读取（打开群设置弹窗） | `relations.group.settings.get` | `{group_id}` | name/owner/my_role/visibility/announcement/all_muted/writable | TIMEOUT | 无（读） | 真实 | `group-settings.tsx:88-111`（`groupSettingsGet` `:93-94`，回填 `:99-100`）；桥 `relations.inc:631-680`（聚合 GET 群信息 + 公告 + 禁言，公告 404 投影为空）；service `app-service.ts:1693-1699` |
| 群公告读取/设置（群设置弹窗） | `relations.group.announcement.get` / `.set` | `{group_id}` / `{group_id,text,media_id?}` | 公告文本/`exists` | TIMEOUT/VALIDATION | set: `relations.group.announcement.set:${chatId}` | 真实 | `group-settings.tsx:157-175`（`groupAnnouncementSet` `:167`）、文本域 `:426-444`、保存 `:446-453`；桥 `relations.inc:526-546`（GET，404→`exists:false`）、`:568-590`（PUT `/announcement`，管理员鉴权）；service `app-service.ts:1663-1672`。注：成员面板内"群公告"行仍是演示/占位（`members.tsx:71,255-258`），真实编辑入口在群设置弹窗 |
| 我的群备注（群设置弹窗） | `relations.group.remark.set` | `{group_id,remark}`（允许空串清空） | 备注回显 | VALIDATION/TIMEOUT | `relations.group.remark.set:${chatId}` | 真实 | `group-settings.tsx:177-190`（`groupRemarkSet` `:182`）、输入框 `:499-516`、保存 `:517-524`；桥 `relations.inc:594-609`（`PUT /api/groups/{id}/remark-mine`）；service `app-service.ts:1680-1686`。注：成员面板"备注"行只读占位（`members.tsx:260-263`） |
| 群成员添加（群设置弹窗输入 user_id） | `relations.group.member.add` | `{group_id,user_ids[]}` | `added` 计数 + `group.members.updated` | VALIDATION/TIMEOUT | `relations.group.member.add:${chatId}` | 真实 | `group-settings.tsx:192-211`（`groupMemberAdd` `:203`）、输入框 `:534-562`、按钮 `:563-570`；桥 `relations.inc:467-492`（`POST /api/groups/{id}/members`）；service `app-service.ts:1646-1653`。**矛盾点**：成员面板底部"+"按钮仍 toast"桥无 relations.group.member.add"（`members.tsx:226`），与桥 `dispatch.inc:289` 及弹窗入口不一致（见 §四 矛盾清单） |
| 群成员移除 | `relations.group.member.remove` | `{group_id,user_id}` | `removed` + 事件 | TIMEOUT | `relations.group.member.remove:${chatId}:${userId}` | 未实现 | **桥/service 有但 win UI 无入口**：桥 `relations.inc:501-522`（`DELETE /api/groups/{id}/members/{user_id}`，`dispatch.inc:290`）、service `app-service.ts:1655-1661`；全 `win/` 无 `groupMemberRemove` 页面调用（成员面板 `members.tsx` 仅列表 + 占位按钮）。**缺层：页面入口（成员行移除操作）** |
| 群二维码（群设置弹窗） | `relations.group.qr.get` | `{group_id}` | 期望二维码载荷 | NOT_IMPLEMENTED | — | 未实现 | UI 禁用 + 原因 `group-settings.tsx:588-604`；桥 `relations.inc:613-626` 显式 NOT_IMPLEMENTED（服务端仅有管理员邀请 token `POST /api/groups/{id}/invites`，不返回二维码图片）。**缺层：服务端群二维码内容接口（或前端基于邀请 token 生成二维码）** |
| 联系人资料/备注/共同群 | `relations.profile` / `relations.note.set` / `relations.common_groups` | `{user_id}` / `{user_id,note}` | 资料/备注/共同群 | NOT_IMPLEMENTED/TIMEOUT | note: `relations.note.set:${userId}` | 真实 | **0.4.2 修掉（旧"service 未封装"已过期）**：详情页资料 `contacts-real.tsx:476-487`（`getProfile` `:480`）、备注编辑弹窗 `:600-616`（`setNote` `:605`，弹窗 `:776-809`）、共同群 `:489-500`（`commonGroups` `:493`，列表 `:724-757`）；service `app-service.ts:1190/1204/1231`；桥 `dispatch.inc:283-285`。**边界（服务端）**：`PublicProfile` 仅返回 user_id/name/avatar，**signature 恒空**，UI 显示"未设置签名"（`contacts-real.tsx:685-696`）；`relations.note.set` 写的是联系人备注，非"我自己的账号资料"（设置→账号"编辑资料"仍禁用，见 §一.5） |
| 发起会话（详情页"发消息"） | `messaging.conversation.ensure` | `{user_id}` | 进入会话 | UNAUTHENTICATED/TIMEOUT | service 未生成 key | 真实 | `contacts-real.tsx:553-564`（失败 toast）；桥 `dispatch.inc:216` |
| 音视频通话（详情页/聊天头部） | `call.*` / `video.*`（Wave 后续域） | — | 通话 | NOT_IMPLEMENTED | — | 未实现 | 通讯录详情显式禁用"音视频通话"（`contacts-real.tsx:659-668`）；聊天头部"语音通话"真实态**禁用** + title"当前版本未接入"（`chat.tsx:161-169`，`win/service` 未暴露任何 `call.*`）。**缺层：通话域桥 + 服务端媒体平面（`server/src/calls_mount.rs` 现诚实 501）** |

### 5. settings / 设置（`service.settings`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 读取偏好（设置弹窗挂载） | `preferences.get` | `{}` | `SettingsState.preferences` | TIMEOUT | 无 | 真实 | `win/pages/settings.tsx:414-421`（挂载即 getPreferences + getServerConfig）；`settings/use-preferences.ts:15`；service `app-service.ts:1240`；桥 `prefs.inc:1` |
| 通用-外观主题（AppearanceControl） | `preferences.set` | `{patch:{theme}}` | 乐观合并+失败回滚 | VALIDATION/TIMEOUT | `preferences.set:${sortedKv}` | 真实 | `win/theme.tsx:86-119`（真实态初值/外部变更接 preferences，`setMode` `:116`，失败回滚）；service `app-service.ts:1257`；桥 `prefs.inc:11` |
| 通用-字体/语言/翻译/自动翻译/只读文件/网络历史 | `preferences.set` | `{patch:{font_size,language,translate_target,auto_translate,read_only_files,web_history}}` | preferences 合并 | VALIDATION | 同上 | 真实 | `settings-real.tsx:87-197`（GeneralPaneReal，各控件经 `usePrefAction`，失败 toast"已回滚"）；service `app-service.ts:1257` |
| 快捷键-键位持久化/清除/恢复默认/控制范围 | `preferences.set` | `{patch:{shortcuts,shortcut_scope}}` | 键位持久化 | VALIDATION | `preferences.set:${sortedKv}` | 真实 | `settings-real.tsx:211-339`（ShortcutsPaneReal，clear/restore/scope）；service `app-service.ts:1257` |
| 快捷键-全局注册 | `platform.shortcut.register` | `{action,accelerator}` | 注册结果 | NOT_IMPLEMENTED（运行时插件未就绪时） | — | 未实现 | **桥已真实、页面未接**：桥 `platform.inc:211-228`（`tauri-plugin-global-shortcut` 真插件，`lib.rs:78` init，触发发 `platform.shortcut` 事件），`dispatch.inc:122` 路由；但全 `win/` 无 `platform.shortcut.register` 调用（WinBridgeApi 也未封装该方法），"发送消息"键固定只读（`settings-real.tsx:252-260`）。**缺层：页面入口 + service 封装**（非桥/依赖缺失） |
| 通知-新消息/提示音/桌面弹层/震动/免打扰 | `preferences.set` | `{patch:{notify_*,dnd_*}}` | preferences 合并 | VALIDATION | 同上 | 真实 | `settings-real.tsx:652-729`（NotifyPaneReal，5 个开关 `:659-711`）；系统通知自测见下一行 |
| 系统桌面通知弹层（设置内"发送测试通知"） | `platform.notification.show` | `{title,body}` | 系统通知 | NOT_IMPLEMENTED（运行时插件未就绪） | — | 真实 | **0.4.2 修掉（旧"页面零调用"已过期）**：`NotifyTestButton`（`settings-real.tsx:630-650`）点击调 `notificationShow("WxLike 测试通知",...)` `:637`；桥 `platform.inc:151-169`（`tauri-plugin-notification` 真插件，`lib.rs:73` init，`capabilities/default.json:9` 授 `notification:default`）；service `app-service.ts:1757`。**边界**：这是手动自测通道，不是"收到新消息自动弹通知"的入站管线；全局 `NotificationLayer` 真实态仍为空态（见 §二 B 表），入站通知中心走 `notification.list/read`（见 §一.6 朋友圈通知） |
| 账号与存储-存储状态 | `storage.status` | `{}` | 用量/路径/可写 | TIMEOUT | 无（读） | 真实 | **0.4.2 修掉（旧"service 无方法"已过期）**：`StorageSection`（`settings-real.tsx:427-448`）挂载并行 `storageStatus()`+`storageLocation()` `:440`，展示 cache_bytes/总量/路径；桥 `storage.inc:173`（`act_storage_status`）；service `app-service.ts:1714` |
| 账号与存储-清除缓存 | `storage.cache.clear` | `{}` | `{freed_bytes,cleared,cache_dir,kept,note}` | TIMEOUT | `storage.cache.clear:${scope}` | 真实 | **0.4.2 修掉并点名假实现**：旧版桥 handler 恒返回 0（"已实现"但不删文件），本轮改为真删 `<data_dir>/cache/` 内容——`settings-real.tsx:454-466`（`storageCacheClear()` `:458`，成功 toast 释放字节）；桥 `storage.inc:235-258`（`clear_cache_dir_contents(&cache_dir)` `:241`，保留 messages.db/outbox/drafts/secrets/keys，cache 目录不存在时如实返回 0 并说明）；service `app-service.ts:1722` |
| 更改存储位置 | 只读 `storage.location`（无迁移/写入 action） | `{}` | 当前 data_dir/cache_dir/db_path/exists/writable | TIMEOUT | 无（读） | 未实现 | 桥 `storage.inc:209-234` 仅**只读**返回当前路径与可写探测（`storage.location`，`dispatch.inc:526`），设置页 `StorageSection` 用它展示路径（`settings-real.tsx:440`）；"更改存储位置"按钮仍禁用（`settings-real.tsx:500-501`，reason 明示"storage.location.set 缺失，当前仅支持查看真实路径与清理 cache/"）。**缺层：存储位置迁移/写入 action（搬移 db/outbox/drafts 并切换数据目录）** |
| 开机自启（设置-通用/账号区） | `platform.autostart.get` / `.set` | `{}` / `{enabled}` | `{enabled,mechanism,artifact}` | NOT_IMPLEMENTED（运行时插件未就绪） | `platform.autostart.set:${enabled}` | 真实 | **0.4.2 修掉（旧"桥 NOT_IMPLEMENTED、页面禁用"已过期）**：`AutostartSection`（`settings-real.tsx:510-560`）挂载 `autostartGet()` `:518`、开关 `autostartSet(value)` `:527`（机制/工件说明 `:546,:556`）；桥 `platform.inc:174-208`（`tauri-plugin-autostart` 真插件，`lib.rs:74-77` init：macOS LaunchAgent / Windows 注册表 Run / Linux XDG .desktop）；service `app-service.ts:1745-1753`。插件本就在依赖与 `lib.rs` init，本轮主要是 UI 接线 |
| 插件-开关 | `preferences.set` | `{patch:{plugins:{name:bool}}}` | preferences 合并 | VALIDATION | 同上 | 真实 | `settings-real.tsx:731-758`（PluginsPaneReal，4 个开关）；service `app-service.ts:1257`。插件安装/卸载未接（`mini.install` 缺包体分发，见 §一.6） |
| 关于-版本号 | 本地 `import.meta.env.VITE_APP_VERSION` | — | 版本展示 | — | — | 真实 | `settings-real.tsx:762-763`（AboutPaneReal，本地构建常量，0.4.2，非 core action）。**注意**：桥 `app.info` 取 `CARGO_PKG_VERSION`（`storage.inc:760`），而 `ui/src-tauri/Cargo.toml` 包版本仍为 `0.1.0`，与 UI 展示的 0.4.2 不同源，见 §四 矛盾清单 |
| 关于-检查更新 | `app.update.check`（桥显式 NOT_IMPLEMENTED） | `{}` | 期望 `{current,latest,available,download_url}` | NOT_IMPLEMENTED | 无 | 未实现 | UI 按钮禁用 + 原因 `settings-real.tsx:777-780`；桥 `app.update.check` `storage.inc:786-799` 恒 NOT_IMPLEMENTED（无发布清单 URL、无 updater 插件），`dispatch.inc:543`。**缺层：`tauri-plugin-updater` 依赖 + 服务端发布源/清单（如 `/api/releases`）**；`app.info` 桥（`storage.inc:774-781`）真实但 win UI 未调用 |
| 服务器配置（账号 tab） | `app.server.config.get` / `app.server.config.set` | `{}` / `{base_url}` | serverConfig | VALIDATION/TIMEOUT | `app.server.config.set:${baseUrl}` | 真实 | `settings-real.tsx:352-424`（ServerConfigSection，get `:361`、set `:383`，成功提示需重连 `:385`）；service `app-service.ts:1277/1294`；桥 `server.inc` |

### 6. discover / favorites / moments / mini / articles（Wave 1 二级页）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 发现菜单-服务目录 | `discover.services` | `{}` | 服务目录（只读投影） | TIMEOUT | 无（读） | 真实 | `win/pages/discover/menu.tsx:44-148`（`listDiscoverServices()` `:65`，只读投影 `:119-138`，无下单面板不伪造操作）；`discover/discover-api.ts:39-41`；桥 `discover.inc`、`dispatch.inc` |
| 朋友圈-动态流（cursor 分页） | `moment.feed` | `{limit,cursor}` | 动态列表 + next_cursor/has_more | TIMEOUT | 无（读） | 真实 | **0.4.2 修掉 cursor 分页缺口**：`moments-api.ts:144-161`（`listMomentsPage` 透传 cursor，以服务端 `has_more` 为准）；`moments-real.tsx:66`（首屏 null）、`:84-97`（loadMore 追加，`:91` 传 nextCursor）、加载更多按钮 `:652`；桥 `content.inc` moment 臂、`dispatch.inc` |
| 朋友圈-发布（文字 + 图片动态） | `moment.publish` | `{text,media_ids:[],visibility:"public"}` | `moment_id` | VALIDATION/TIMEOUT | `moment.publish:${text}` | 真实 | **0.4.2 补图片动态**：`moments-real.tsx:106-115`（先 `uploadMomentImage` `:112` 三步上传拿 media_id，再 `publishMoment` `:115`）；`moments-api.ts:168-175`（publish）、`:195-239`（`media.upload.begin/part/complete` 三步）、`:242-245`（签名 URL 回显）；桥 `dispatch.inc` moment 臂 |
| 朋友圈-点赞/取消 | `moment.like` / `moment.unlike` | `{moment_id}` | 点赞态（乐观翻转+失败回滚） | CONFLICT/TIMEOUT | `moment.like:${momentId}` / `moment.unlike:${momentId}` | 真实 | `moments-api.ts:247-261`；`moments-real.tsx:139-140`（乐观翻转+失败回滚）；桥 `dispatch.inc` moment 臂 |
| 朋友圈-评论 | `moment.comment` | `{moment_id,text}` | 评论（乐观追加+失败回滚） | VALIDATION/TIMEOUT | `moment.comment:${momentId}:${text}` | 真实 | `moments-api.ts:263-269`；`moments-real.tsx:157`（乐观追加+失败回滚）；桥 `dispatch.inc` moment 臂 |
| 朋友圈-刷新/加载更多 | `moment.feed` | `{limit,cursor}` | 重新加载/追加 | TIMEOUT | 无 | 真实 | `moments-real.tsx:84-97`（loadMore）、首屏 `:66`；`moments-api.ts:144-161` |
| 朋友圈-通知铃铛（通知中心） | `notification.list` / `notification.read` | `{limit,cursor}` / `{latest_seq}` | 通知列表 + 全部已读 | TIMEOUT/UNAUTHENTICATED | 无（读）；read 带 latest_seq | 真实 | **0.4.2 修掉（旧"按钮 disabled"已过期）**：铃铛 `moments-real.tsx:298-299` 打开 `NotificationCenter`（挂载 `:665`）；`moments/moments-notifications.tsx:48-210`（加载 `:70-104`、加载更多 `:113-121`、全部已读 `:123-136`）；API `moments-api.ts:273-302`（list `:278-283`、read `:296-300`）；桥 `dispatch.inc:134`（`("notification",_)`→g05 content 路由）、`domains/content.inc:168` 白名单；服务端 `server/src/content_mount.rs:115`（`POST /api/v1/content/actions/{action}`）。注：这是应用内通知中心，与全局 `NotificationLayer` 入站浮层（仍未实现）不同 |
| 收藏-列表（分类本地过滤） | `favorite.list` | `{}`（桥无分类参数，页面侧过滤） | 收藏列表 | TIMEOUT | 无（读） | 真实 | `favorites-api.ts:131-135`（listFavorites）；`favorites-real.tsx:68-79`（useFavoriteList）；桥 `content.inc` favorite.list、`dispatch.inc` |
| 收藏-写笔记（独立笔记） | `favorite.add` | `{body:{title,snapshot_label,content,kind:"note"}}` | 新收藏 | VALIDATION/TIMEOUT/400 | `favorite.add:${title}:${content}` | 真实 | `favorites-api.ts:147-162`（addFavoriteNote）；`favorites-real.tsx:443-518`（FavoritesNavHeadReal，提交 `:451-471`，失败 InlineError）；桥 `content.inc` favorite.add、`dispatch.inc`。**服务端边界（既有问题未改）**：独立写笔记缺 `source_conv/source_msg_id`，服务端可能 400；从聊天消息"收藏"走的是带源消息的链路，二者不同 |
| 收藏-删除 | `favorite.remove` | `{id}` | 乐观移除+失败回滚 | NOT_IMPLEMENTED/CONFLICT | `favorite.remove:${id}` | 真实 | `favorites-api.ts:138-144`（removeFavorite）；`favorites-real.tsx:86-104`（乐观过滤、失败 `setItems(prev)` 回滚）；桥 `content.inc` favorite.remove、`dispatch.inc` |
| 收藏-详情/改标签 | `favorite.one` / `favorite.update` | `{id}` / `{id,snapshot_label}` | 详情/更新 | NOT_IMPLEMENTED/VALIDATION | favorite.update key（service 生成） | 真实 | **0.4.2 修掉（旧"页面无调用"已过期）**：详情 `favorites-api.ts:109-114`（getFavorite→`favorite.one`）、改标签 `:120-128`（updateFavoriteLabel→`favorite.update`）；UI `favorites-real.tsx:176-359`（FavoriteDetailModal，加载 `:195-207`、保存标签 `:219-242`、撤销态 `:286-290`）；桥 `content.inc:145-175`（one）、`:177-187`（update 仅透传 `snapshot_label`）、`dispatch.inc:412/415`。**边界**：`favorite.update` 只能改 `snapshot_label/sort_order`，**收藏正文不可改**（桥 `content.inc:183-185` 只发 label） |
| 小程序-列表 | `mini.list` | `{}` | 小程序目录（含 installed_version） | TIMEOUT | 无（读） | 真实 | `win/pages/miniapps.tsx` 真实分支；`discover/discover-api.ts:57-65`（listMiniApps）；桥 `mini.inc` act_mini_list（GET `/api/miniapps`）、`dispatch.inc` |
| 小程序-安装 | **无 `mini.install`（桥未注册该 action）** | — | — | NOT_IMPLEMENTED（服务端诚实 501） | — | 未实现 | `miniapps.tsx:208-210` 安装按钮点击 `setBlocked`、详情弹窗安装 `:290`；桥 `mini.inc` 头部注释明确 install 未注册（仅 list/releases/grants/grant/revoke/uninstall）；服务端 `POST /api/mini-installs` 经 `server/src/feature_apps.rs:89` 挂载但走通用 POST 501（`calls_mount.rs`）。**缺层：包体二进制下载 + sha256 校验分发层（JSON 流式核心不覆盖二进制包体）** |
| 小程序-卸载 | `mini.uninstall` | `{app_id}` | 204→`{}`，列表移除 | TIMEOUT/NOT_FOUND | `mini.uninstall:${appId}` | 真实 | **0.4.2 新增**：`miniapps.tsx:167-184`（doUninstall → `uninstallMiniApp` `:173`，失败不做本地假移除）、卡片卸载按钮 `:239-258`（`data-testid="mini-uninstall"` `:243`）、详情弹窗 `:301-312`；`discover-api.ts:78-85`；桥 `mini.inc` act_mini_uninstall（DELETE `/api/mini-installs/{app_id}`）、`dispatch.inc:495` |
| 公众号/文章列表与详情 | **无文章域 action**（`server/src` 无 official/publisher 路由） | — | — | NOT_IMPLEMENTED | — | 未实现 | `win/pages/articles.tsx:15-33` 真实态整列 NotImplemented 空态（列表头加号禁用 `:24`）；桥 `support_state.inc:1065-1077` 阻塞项、`dispatch.inc:387` 注明服务端未对齐；`server/src/**` grep 无任何 official/publisher/articles 路由。**缺层：服务端公众号/文章域（路由 + 数据 + 凭据），属真阻塞在服务端，非桌面桥问题** |
| 发现-搜索入口/搜索面板 | `search.query` | `{q,scope,cursor}` | 消息/联系人/群结果 | VALIDATION/TIMEOUT | 无（读） | 真实 | **0.4.2 修掉（旧"入口禁用、无调用"已过期）**：`menu.tsx:37` 注释搜索已接，`ENTRY_BLOCKED_NOTE` 仅余 channels/games（`:39-42`）；`discover.tsx:35-36` 渲染 `DiscoverSearchPanel`；`search-api.ts:37-67`（`search.query` `:43-46`）；`search-panel.tsx` 300ms 防抖 + seq 竞态守卫（`:124-145`，过期响应丢弃）、消息跳转 `:64-70`/联系人 `:71-77`；桥 `search.inc:1-35`、`dispatch.inc:507` |
| 短视频/游戏/视频号入口 | 无对应 action（`discover.services` 仅只读目录） | — | — | — | — | 未实现 | `menu.tsx:39-42` `ENTRY_BLOCKED_NOTE` 仅 channels/games（搜索已移出），点击 `setBlocked` 显示 NotImplemented（`:80-84,:143`）；无播放/游戏 action。**缺层：视频号/小游戏服务端与媒体平面** |

---

## 二、页面 × 真实/演示矩阵（全量组件清单，Wave 1 核对）

> "状态"列三档同 §一；"证据"列给文件:行/符号。Wave 0 的"当前演示态 / Wave 1 目标"两列已合并为"Wave 1 核对结论"。

### 1. 应用骨架与导航（`win/shell.tsx`、`win/main.tsx`、`win/router.ts`、`win/overlays.tsx`）

| 路由/位置 | 组件 | Wave 1 核对结论（真实链路 / 演示 / 未实现） | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| 全窗口 | `AppShell`（Rail+列表列+内容列） | 宿主层接线：事件流、restore、鉴权闸门、锁屏覆盖均在 main.tsx；AppShell 仅布局 | 真实 | `win/main.tsx:152-221`；`win/shell.tsx:204-231` |
| 事件流 | `useEventStream` | 非 demo 才 `startEvents()`，卸载 `stopEvents()`；demo 不订阅 | 真实 | `win/main.tsx:28-35`；service `app-service.ts:1176` |
| 鉴权闸门 | `useAuthGate` | loading→restore；signed_out/error→`#/login`；authenticated 停 login→`#/chats`；float/login 例外 | 真实 | `win/main.tsx:44-67` |
| 锁屏覆盖 | `Shell` 内联 | `auth.locked/phase=locked` 时全屏 `LockScreen`，不渲染上个账号数据 | 真实 | `win/main.tsx:171-173`；`login/lock-screen.tsx:17` |
| 顶栏 | `TitleBar` | 仅窗口 pin/min/max/close（`winControl` 宿主通道，非 core_dispatch）；**无锁按钮** | 真实 | `win/shell.tsx:13-70`（窗口控制 `:52,:57,:60,:63`） |
| 左侧导航 | `Rail` | 聊天未读徽标取真实 `conv.unreadTotal`（demo 态保留 fixture 2）；**头像仍硬编码 `<Avatar name="Bear">`，未接 auth.account** | 真实 | `win/shell.tsx:92`（徽标）、`:88`（硬编码头像）、`:104`（badge 渲染） |
| 列表列头 | `ChatsListHead` | 真实态 `RealChatsListHead`：250ms 防抖搜索（`conversation-list.tsx:103-111`）、全部已读（`:131-137`）、**过滤条 all/unread/groups 已接真**（`ConversationFilterBar` `:47-93`，经 list `filter` 参数，非本地门面）；"新建聊天"加号 `go("/contacts")`（`:138-145`），选人后 `conversation.ensure` 建会话 | 真实 | `win/shell/conversation-list.tsx:39-150`；分流 `shell.tsx:142-154` |
| 聊天列表 | `ChatRows` | 真实态 `RealChatRows`：list、骨架/错误(code+重试)/空态（区分未登录与无会话）、行菜单 pin/mute；demo 态读 `CHATS`；行头像按 `conv.kind/title` 派生（`:236-244`） | 真实 | `conversation-list.tsx:80-161,244-334`；分流 `shell.tsx:156-201` |
| 通知浮层 | `NotificationLayer` | **真实态显式"通知中心当前版本未接入"空态**（`data-testid="notification-empty"`，不调 `hostNotify`、不伪造条目）；该浮层是 `?notify=1` 截图/宿主通知卡，**未接 `platform.notification.show` 入站管线**；仅 demo+mac 保留 `hostNotify` 演示卡片（`:44`）。注意：应用内"朋友圈通知中心"（`moments-notifications.tsx`，走 `notification.list/read`）是另一真实表面，见 §二.5 | 未实现 | `win/pages/overlays.tsx:32-103`（空态 `:52-103`、demo `hostNotify` `:44`）；测试 `overlays.test.tsx` |
| 图片浮层 | `ImagePreview`（overlays） | 全局占位导出（"由聊天组实现"）；真实大图在 `chat/image-preview.tsx` | 未实现 | `win/pages/overlays.tsx:167`；对照 `chat/image-preview.tsx:66` |
| 悬浮窗 | `FloatingWindow` | 真实态 `FloatingWindowReal`：`conversation.list` 投影 + 选中 `conversation.select`；demo 态 fixture | 真实 | `win/pages/overlays.tsx:197`（demo/真实分流）、`:378`（组件）、`:499`（预览投影） |
| macOS 集成 | `MacIntegration` | 已接真：Dock badge 真实态读 `conversation.unreadTotal`（`integration.tsx:94-101,116-120`，demo 仍 fixture 求和）；通知点击按 payload 真实会话 id 跳转、取不到回 `/chats`（`:40-58,139-143`）；mac 菜单 `new_chat` 跳 `/contacts`（`:72-77,149-153`）；右键委托/滑动/拖拽为本地能力。残留：右键菜单写操作在 demo 消息上仍 toast（`context-menu.tsx:80-132`）；原生菜单无法在 WebView 动态禁用；与 `main.tsx:110-149` 旧 `mac:menu` 监听者并存（见 inventory §4#15） | 真实 | `win/macos/integration.tsx:40-153`；右键菜单 `win/macos/context-menu.tsx:80-132` |

### 2. 聊天域（`win/pages/chat.tsx`、`chat/*`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/chats`（无 id，宽屏/紧凑） | `ChatContent` 空态 | 宽屏真实态显式"选择一个会话开始聊天"（`chat.tsx:72-81`），demo 仅水印（`:64-70`）；紧凑/mini 真实态头部标题为中性"会话"（`:90`），设置按钮禁用并提示先选会话（`:98-103`） | 真实 | `win/pages/chat.tsx:62-113` |
| `/chats/:id` | `ChatContent` 编排壳 | 真实态群判定取 `conv.kind === "group"`、标题取 `conv.title`（`chat.tsx:118-120`）；`baseMsgs` 仅 demo 分支构造（`:122`），真实态传 `undefined` 由 `MessageList` 自拉（`:205`）；`Composer` 仍收 demo 本地 `onSend`（`:207-215`），真实态被 `Composer` 内部分流忽略；群设置弹窗 `GroupSettingsModal`（`:224-229`）、成员面板门控（`:220`） | 真实 | `chat.tsx:116-122,205-229`；`chat/messages.tsx:475-476`；`chat/composer.tsx:298-302` |
| 消息列表 | `MessageList` / `RealMessageList` | `messages.page`、分页锚点、乐观 PENDING→SENT/FAILED、FAILED 重试复用幂等键、**LOCAL_QUEUED 经 `messaging.retry` 重发**、撤回失败不改态、已读节流、**右键/按钮转发到选择器**；demo 分支读 props | 真实 | `messages.tsx:176-216`（已读）、`:345-359`（retrySend）、`:362-376`（retryServer）、`:390-401`（撤回）、`:379-388,531-577`（转发）；`forward-picker.tsx:59-72` |
| 水印 | `Watermark` | 纯静态 SVG，未接 auth.account | 演示 | `messages.tsx:483-501`（本地静态，无 action） |
| 输入框 | `Composer` / `RealComposer` | `message.send` 文本、附件 `media.upload.*`+send；发送成功后 `messaging.draft.clear` 清草稿（`composer.tsx:160`）；草稿生命周期在 `shell/conversation-draft.ts`；表情/截图/语音/按住说话真实态显式"暂未接入" | 真实 | `composer.tsx:146-170`（发送+清草稿）、`:176-207`（附件）、`:257-290`（未接入项）；`shell/conversation-draft.ts:34-89` |
| 群设置弹窗 | `GroupSettingsModal` | 已接真：置顶（`group-settings.tsx:113-124`）、免打扰（`:126-136`）、入群审批/全员禁言（`:138-155,470-489`）、群公告读/写（`:157-175,426-453`）、我的群备注（`:177-190,499-524`）、添加成员（`:192-211,534-570`）、打开即 `settings.get` 回填（`:88-111`）、"查看群成员"开右侧面板（`:606-623`）。**群改名本轮改判未实现**：服务端无 `PUT /api/groups/{id}`，输入框禁用 + 原因（`:388-413`，桥 `relations.inc:389-392`）；群二维码禁用（`:588-604`，桥 NOT_IMPLEMENTED）；外观/字体等偏好写控件仍禁用（`:640-753`）；demo 分支保留本地基线（`:248-349`） | 真实 | `chat/group-settings.tsx:88-211,361-623`；`chat.tsx:224-228` |
| 群成员栏 | `MembersPanel` / `RealMembersPanel` | 成员列表经 typed CoreClient 调 `relations.group.members`（`members.tsx:150`）；**面板底部"+"按钮仍 toast"桥无 member.add"（`:226`）——与桥 `dispatch.inc:289` 及群设置弹窗内可用的添加入口（`group-settings.tsx:192-211`）自相矛盾**；群公告/备注/二维码在本面板为占位行（`:255-273`），真实编辑在群设置弹窗 | 真实 | `chat/members.tsx:136-280`（列表 `:150`、旧 toast `:226`、二维码 `:273`）；分流 `:290` |
| 待发图片预览 | `ImagePreviewLayer` | 真实态是**历史消息大图只读查看**（`media.blob.get`），不是"待发预览/上传"；上传发生在 Composer | 真实 | `chat/image-preview.tsx:66,83,145-159`；上传链 `composer.tsx:184` |
| 聊天头部·语音通话 | `ChatContent` 头部 | 真实态按钮 `disabled` + title"当前版本未接入"（`win/service` 未暴露任何 `call.*`）；demo 态保留 toast | 未实现 | `chat.tsx:161-169` |
| 聊天头部·聊天设置（群/单聊） | `ChatContent` 头部 | 真实态打开 `GroupSettingsModal`（群 `chat.tsx:170-178`、单聊 `:179-188`），弹窗内 pin/mute/审批/公告/备注/加人接真、改名/二维码禁用；群公告条仅 demo 渲染、真实态隐藏（`:193-203`） | 真实 | `chat.tsx:170-203,224-228` |

### 3. 通讯录（`win/pages/contacts.tsx`、`contacts/*`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/contacts` | `ContactsList` + `RealContactsListBody` | `relations.list` + `relations.requests.incoming`；搜索/星标/标签过滤走 list；demo 态 fixture | 真实 | `contacts.tsx:16-36`；`contacts-real.tsx:191,203,211` |
| 字母索引 | `ContactsIndexBar` | 本地 DOM 滚动定位，无 action | 真实 | `contacts-view.tsx:25-39` |
| 紧凑列表 | `ContactsCompactList` / `RealContactsCompactList` | 真实态 `relations.list` 投影 | 真实 | `contacts.tsx:50`；`contacts-real.tsx:364` |
| 联系人详情 | `ContactsDetail` / `RealContactsDetail` | `conversation.ensure` 发消息、`relations.block` 拉黑、**星标写（`relations.star.set`）、资料（`relations.profile`）、备注编辑（`relations.note.set`）、共同群（`relations.common_groups`）均已接真**；签名服务端恒空显示"未设置签名"；音视频显式禁用 | 真实 | `contacts.tsx:55`；`contacts-real.tsx:476-625`（资料/备注/共同群/星标）、`:659-668`（音视频禁用）、`:685-696`（签名空态） |
| 通讯录水印 | `ContactsWatermark` | 静态 SVG（demo 详情空态使用） | 演示 | `contacts-view.tsx:147,169` |
| 通讯录管理/群聊/内容号入口 | `RealContactsListBody` 快捷入口 | 均显式 toast"当前版本未实现" | 未实现 | `contacts-real.tsx:239,256,282` |

### 4. 收藏（`win/pages/favorites.tsx`、`favorites/*`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/favorites` | `FavoritesList` + `FavoritesNavBody` | `favorite.list` 全量投影 + 页面侧分类过滤；demo 态 fixture | 真实 | `favorites.tsx:18`；`favorites-view.tsx:47,187`；`favorites-api.ts:69` |
| 收藏分类内容 | `FavoritesCategory` / `RealFavoritesCategory` | 列表、删除（乐观回滚）、写笔记（`favorite.add`，独立笔记服务端可能 400）、**详情弹窗 + 改标签（`favorite.one`/`favorite.update`，仅 snapshot_label）**；外链/无关联会话给中性提示 | 真实 | `favorites-real.tsx:176-359`（详情/改标签）、`:362-440`（分类）、`:443-518`（写笔记）；`favorites-api.ts:109-162` |
| 收藏存储条 | `FavoritesStorage` / `FavoritesStorageReal` | 真实态仅静态文案"收藏内容保存在服务端"，无容量读取；demo 态假容量 | 演示 | `favorites-real.tsx:328-329`；分流 `favorites-view.tsx:64-67` |
| 紧凑导航 | `FavoritesCompactNav` | 复用 NavHead/Category/Storage 分流 | 真实 | `favorites-view.tsx:74-86` |

### 5. 发现（`win/pages/discover.tsx`、`discover/*`、`moments.tsx`、`moments/*`、`miniapps.tsx`、`articles.tsx`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/discover` | `DiscoverList` + `DiscoverMenuRows` | `discover.services` 只读目录；moments/mini/search 可跳转；仅短视频/游戏（channels/games）禁用并提示未实现 | 真实 | `discover/menu.tsx:39-148`；`discover.tsx:21-52` |
| 发现设置弹窗 | `DiscoverSettingsModal` | **0.4.2 翻转演示→真实**：退出登录已接真（`settings-modal.tsx:23-34` → `svc.auth.logout()`，按钮 `:84-90`）；但"管理存储/更改存储位置/清空全部聊天记录"仍为本地占位（`:102,:109,:135`），保留开关为本地 state（`:94,:125,:132`），真实态也渲染 | 真实 | `discover/settings-modal.tsx:23-34,84-90,94-135` |
| `/discover/moments` | `MomentsContent` / `MomentsReal` | `moment.feed` cursor 分页、`publish`（含图片三步上传）、`like/unlike/comment` 乐观更新失败回滚；通知中心 `notification.list/read` 真实；图片走签名 URL | 真实 | `moments-view.tsx:177-181`；`moments-real.tsx:66-157,298-299,665`；`moments-api.ts:144-302`；`moments-notifications.tsx:48-210` |
| `/discover/mini` | `MiniAppsContent` / `MiniAppsReal` | `mini.list` 投影 + 名称筛选；**`mini.uninstall` 已接真**（`miniapps.tsx:167-184,239-258`）；`mini.install` 桥无 + 服务端 501，安装按钮禁用 + 常驻说明（`:208-210,260-280`） | 真实 | `miniapps.tsx:167-312`；`discover-api.ts:57-85` |
| `/discover/articles` | `ArticlesListColumn` + `ArticlesContent` | 桥无文章域、`server/src` 无 official/publisher 路由，列表列与内容页均为 NotImplemented 占位，头部按钮禁用 | 未实现 | `articles.tsx:15-33`（列表列）；桥 `support_state.inc:1065-1077`、`dispatch.inc:387` |
| 发现-搜索 | `DiscoverContent`(sub=search) / `DiscoverSearchPanel` | **0.4.2 翻转未实现→真实**：`search.query` 防抖 + 竞态守卫，结果分消息/联系人/群，点击跳转；入口不再禁用 | 真实 | `discover.tsx:35-36`；`discover/search-panel.tsx:18-208`；`discover/search-api.ts:37-67`；桥 `search.inc:1-35` |

### 6. 设置（`win/pages/settings.tsx`、`settings/*`）

| tab | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `account` 账号与存储 | `AccountPaneReal` + `ServerConfigSection` + `StorageSection` + `AutostartSection` | 服务器配置 get/set 真实；退出登录真实（`settings-real.tsx:571-610`）；**存储状态/清缓存（真删 cache）/开机自启本轮接真**（`:427-560`）；"更改存储位置"仍禁用（只读 `storage.location`，无迁移）；"编辑资料"仍禁用（`relations.profile/note.set` 是联系人资料，非自己账号资料） | 真实 | `settings-real.tsx:352-424`（ServerConfig）、`:427-560`（Storage/Autostart）、`:563-628`（AccountPane） |
| `general` 通用 | `GeneralPaneReal` | 主题/字体/语言/翻译/自动翻译/只读文件/网络历史均 `preferences.set`，失败回滚 toast | 真实 | `settings-real.tsx:87-197`；`theme.tsx:86-119` |
| `shortcuts` 快捷键 | `ShortcutsPaneReal` | 键位清除/恢复/范围经 `preferences.set` 持久化；**全局注册桥已真（`platform.shortcut.register`）但页面未接**，发送键只读 | 真实 | `settings-real.tsx:211-339`；注册缺口见 §一第 5 节 |
| `notify` 通知 | `NotifyPaneReal` + `NotifyTestButton` | 5 个开关经 `preferences.set`；**"发送测试通知"接 `platform.notification.show` 真插件**（手动自测，非入站消息通知） | 真实 | `settings-real.tsx:630-729`（测试按钮 `:630-650`、开关 `:652-729`） |
| `plugins` 插件 | `PluginsPaneReal` | 4 个内置插件开关经 `preferences.set`；插件安装/卸载未接（`mini.install` 缺包体分发） | 真实 | `settings-real.tsx:731-758` |
| `about` 关于 | `AboutPaneReal` | 版本号读构建常量 `VITE_APP_VERSION`（`:763`，0.4.2）；检查更新显式未接入（桥 `app.update.check` NOT_IMPLEMENTED，`:777-780`） | 真实 | `settings-real.tsx:762-784` |
| 弹窗壳 | `SettingsContent` | 真实态挂载即读 `preferences.get` + `server.config.get`；demo 态不发请求 | 真实 | `settings.tsx:409-421` |

### 7. 登录五态（`win/pages/login.tsx`、`login/*`）

| 路由 state | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `waiting` | `RealLoginContent` + `useQrLogin` | `qr_login.create` + 退避轮询 + `cancel`；demo 态为 `DemoLoginContent` | 真实 | `real-login.tsx:225`；`use-qr-login.ts:40,204,241`；分流 `login.tsx:388-393` |
| `confirm` | 扫码成功视觉 | CONFIRMED/SUCCESS 后先落 success 视觉，**必须 `restore()` 成功且 phase=authenticated 才跳转** | 真实 | `use-qr-login.ts:124-141` |
| `phone-confirm/reminder/success` | `DemoLoginContent` 内参考稿 | 桌面无对应 action，仅演示视觉 | 演示 | `login.tsx:342`（demo 分支 `:389`） |
| 未登录访问主壳 | `useAuthGate` | restore→signed_out 跳 `#/login`；未登录列表空态为正确行为，不塞 fixture | 真实 | `main.tsx:44-67`；`conversation-list.tsx:302-316` |
| 锁屏 | `LockScreen` | `security.unlock` 真实，密码错误内联报错；宿主层全屏覆盖 | 真实 | `lock-screen.tsx:17-80`；`main.tsx:171-173` |

---

## 三、桥缺失 / 未接 action 复核结论（Wave 1 代码核实）

> 0.4.2 复核（`4c61355`+`b51af66`）：下列"缺层"按 **桥 / 服务端 / 依赖 / 凭据 / 页面入口** 标注；本轮已接真的项移到末尾"本轮已修掉（留档）"，不再算作缺口。

**A. 仍未实现（明确缺层）**

1. `mini.install`：**桥无该 action**（`mini.inc` 仅注册 list/releases/grants/grant/revoke/uninstall）；服务端 `POST /api/mini-installs` 经 `server/src/feature_apps.rs:89` 挂载但走通用 POST 501（`server/src/calls_mount.rs`）。**缺层：包体二进制下载 + sha256 校验分发层**（JSON 流式核心不覆盖二进制）；页面安装按钮禁用（`miniapps.tsx:208-210,260-280`）。
2. 公众号/文章 `official.*`/`publisher`/`articles`：**服务端真阻塞**——`server/src/**` grep 无任何 official/publisher/articles 路由；桥 `support_state.inc:1065-1077` 列为阻塞项、`dispatch.inc:387` 注明服务端未对齐；`/discover/articles` 真实态整列占位（`articles.tsx:15-33`）。**缺层：服务端公众号/文章域（路由+数据+凭据）**。
3. 群聊改名：服务端 `crates/platform/src/groups.rs` 只有 `GET /api/groups/{id}`，**无 `PUT /api/groups/{id}`**；桥 `relations.inc:389-392` 对 `name` 显式 NOT_IMPLEMENTED；UI 禁用（`group-settings.tsx:388-413`）。**缺层：服务端群改名路由**。
4. 群二维码 `relations.group.qr.get`：桥 `relations.inc:613-626` 显式 NOT_IMPLEMENTED（服务端仅有管理员邀请 token `POST /api/groups/{id}/invites`，不返回二维码图片）；UI 禁用（`group-settings.tsx:588-604`）。**缺层：服务端二维码内容接口（或前端基于邀请 token 生成）**。
5. 音视频 `call.*`/`video.*`：桌面 service 无该域，聊天头部与通讯录详情均禁用（`chat.tsx:161-169`、`contacts-real.tsx:659-668`）；服务端 `server/src/calls_mount.rs` 现诚实 501。**缺层：通话域桥 + 服务端媒体平面/凭据**。
6. 应用内更新 `app.update.check`：桥 `storage.inc:786-799` 恒 NOT_IMPLEMENTED（无发布清单 URL、无 updater 插件），`dispatch.inc:543`；UI 禁用（`settings-real.tsx:777-780`）。**缺层：`tauri-plugin-updater` 依赖 + 服务端发布源/清单**。
7. 存储位置迁移：仅有只读 `storage.location`（`storage.inc:209-234`，返回当前路径/可写探测），无迁移/写入 action；"更改存储位置"按钮禁用（`settings-real.tsx:500-501`）。**缺层：搬移 db/outbox/drafts 并切换数据目录的写入 action**。
8. 全局通知浮层 `NotificationLayer`（入站新消息自动弹通知）：真实态仍为空态（`overlays.tsx:52-103`），与已接真的应用内通知中心（`notification.list/read`，见 §一.6）不是同一表面。**缺层：入站消息→系统通知的事件管线**（`platform.notification.show` 通道本身已真，见 C 组）。
9. 短视频/游戏/视频号：`discover.services` 仅只读目录，无播放/游戏 action；入口禁用（`menu.tsx:39-42`）。**缺层：视频号/小游戏服务端与媒体平面**。
10. 钱包 `wallet.*`、直播 `live.*` 等不在本轮范围；触及需另开 service 域并补契约。

**B. 桥/service 有但 win 页面未接（缺页面入口或 service 封装）**

11. 群成员移除 `relations.group.member.remove`：桥 `relations.inc:501-522`（`dispatch.inc:290`）+ service `app-service.ts:1655-1661` 已就绪，但全 `win/` 无页面调用（成员面板 `members.tsx` 仅列表）。**缺层：成员行移除 UI**。
12. 全局快捷键 `platform.shortcut.register`：桥 `platform.inc:211-228` 真插件（`lib.rs:78` init，`dispatch.inc:122` 路由），但 WinBridgeApi 未封装、`win/` 无调用；快捷键仅 `preferences.set` 持久化（`settings-real.tsx:211-339`）。**缺层：service 封装 + 页面注册入口**。
13. `app.info`：桥 `storage.inc:774-781` 真实（`dispatch.inc:542`），但 win UI 未调用（关于页用 `VITE_APP_VERSION`）。**注意版本口径矛盾**：`app.info` 取 `CARGO_PKG_VERSION`，而 `ui/src-tauri/Cargo.toml` 包版本仍为 `0.1.0`，与 UI 展示的 0.4.2 不同源（见 §四 矛盾清单）。
14. 群可见性 `visibility`（public/private）：桥 `relations.inc:417-431` 已支持，但群设置弹窗只有审批/全员禁言开关，无 visibility 控件。**缺层：页面控件**。

**C. 本轮已修掉（0.4.2 接真，留档避免旧结论回潮）**

15. `relations.group.member.add`：桥 `relations.inc:467-492`（`dispatch.inc:289`）+ 群设置弹窗 `group-settings.tsx:192-211,534-570` 已接真；**残留矛盾**：成员面板底部"+"按钮仍 toast"桥无 member.add"（`members.tsx:226`），与桥/弹窗不一致（见 §四）。
16. `platform.autostart.get/set`：桥 `platform.inc:174-208` 真插件 + 设置页 `AutostartSection`（`settings-real.tsx:510-560`）已接真（旧文档"桥 NOT_IMPLEMENTED"过期）。
17. `platform.notification.show`：桥 `platform.inc:151-169` + 设置页"发送测试通知"（`settings-real.tsx:630-650`）已接真（手动自测通道）。
18. `messaging.draft.clear`、`messaging.forward`、`conversation.setFilter`（真实过滤在 list `filter` 参数）、`message.retryServer`（LOCAL_QUEUED 重发）、`relations.star.set`、`relations.profile/note.set/common_groups`、`favorite.one/update`、`search.query`、`mini.uninstall`、`notification.list/read`、`storage.status/cache.clear`、`relations.group.announcement/remark/settings.get` 均已在本轮接真，证据见 §一/§二 对应行。
19. `identity.session.logout`：设置→账号（`settings-real.tsx:571-610`）与发现设置弹窗（`discover/settings-modal.tsx:23-34,84-90`）两个入口均已接真。
20. `identity.qr_login.poll`：桥已实现（`domains/identity.inc:714`）；`shell/core-contract.ts` ACTIONS 常量仍未收录，service 用字面量 `QR_LOGIN_POLL_ACTION`（`app-service.ts:28`），待补常量（不影响功能）。

**D. 服务端边界（客户端已接、但服务端行为受限，非桌面缺口）**

21. 联系人签名：服务端 `PublicProfile` 仅返回 user_id/name/avatar，`signature` 恒空，UI 显示"未设置签名"（`contacts-real.tsx:685-696`）。
22. 收藏正文不可改：`favorite.update` 仅接受 `snapshot_label/sort_order`（桥 `content.inc:177-187`）；独立写笔记 `favorite.add` 缺 `source_conv/source_msg_id` 时服务端可能 400（既有问题，本轮未改）。
23. 幂等剩余风险：跨设备 key 不同、超 TTL/CAP、file/voice/sticker 与无 key 仍走 QUIC、HTTP 失败回退 QUIC 窄窗口、同键异参 409；详见 `docs/desktop-messaging-idempotency.md`。

---

## 四、Wave 1 落地索引（原 A–E 分工已完成）

- **A 登录/会话**：`win/pages/login/real-login.tsx` + `login/use-qr-login.ts` + `password-form.tsx` + `lock-screen.tsx`；`win/shell.tsx` + `win/shell/conversation-{list,actions,draft,format}.tsx`。
- **B 消息流**：`win/pages/chat.tsx` + `chat/{messages,composer,members,group-settings,image-preview,media-api}.tsx`。
- **C 通讯录/设置**：`win/pages/contacts*`、`win/pages/settings*`、`win/theme.tsx`。
- **D 二级页**：`win/pages/favorites*`、`win/pages/moments*`、`win/pages/discover/*`、`win/pages/miniapps.tsx`、`win/pages/articles.tsx`。
- **E 宿主/浮层**：`win/main.tsx`（事件流/闸门/锁屏/快捷键）、`win/pages/overlays.tsx`、`win/demo.ts`。
- 遗留与限制（macOS 右键菜单写操作在 demo 消息上仍 toast、群设置外观偏好写禁用、`main.tsx` 旧 `wx:new-chat` 广播与重复 `mac:menu` 订阅、原生菜单不可动态禁用、成员面板"+"按钮旧 toast 与群设置弹窗入口矛盾等）统一登记在 **`docs/win-real-demo-inventory.md`**。退出登录（设置+发现弹窗两入口）、列表头新建聊天加号、macOS Dock/通知点击/new_chat、群设置核心写（pin/mute/审批/禁言/公告/备注/加人）、转发/草稿清除/会话过滤/重试/星标/资料/收藏详情/搜索/小程序卸载/通知中心/存储清理/开机自启/通知自测已在 0.4.2（`4c61355`）接真；**群改名本轮改判未实现**（服务端缺路由），见 §一/§二/§三。

> 后续迁移规则不变：只允许从 `win/service` barrel 导入（二级页可在页面目录内建薄 `*-api.ts`，仅取 `getWinCoreClient`/`stableIdempotencyKey`）；
> 迁移一个组件就把本表对应行状态改为"真实"并补证据；Wave 1 真实化任务要求只改 `docs/**` 与 `src/win/**`（不得改 `src/features/**`、`index.html`、`vite.config.ts`、`win.html`）。**r2/docs 分支例外**：为完成旧 UI 债务标记，本分支另改了 `apps/desktop-web/index.html`（顶部 `@deprecated-old-ui` 注释）并新增 `apps/desktop-web/src/features/DEPRECATED.md`，详见 `docs/old-ui-retirement.md`；第一轮未改任何 `src/win/**` 的 `.ts/.tsx`。**r2/docs2 第二轮**：基线 `bd8ef27`，仅改 `docs/**`（`win-real-demo-inventory.md`、本文件，并同步 `old-ui-retirement.md` 基准说明），未改任何 `.ts/.tsx`、未动 `.github/workflows/**`。**r42/docs 0.4.2 第三轮**：基线 `4c61355`（`r42/int` 合并 r42/ui+ci+idem+a1..a4），仅改 `docs/**` 与版本源（两份 tauri conf、`apps/desktop-web/package.json`+lock），未改任何 `src/win/**` 的 `.ts/.tsx`、未跑 cargo、未动 `.github/workflows/**`；所有"真实"行均按当前工作树实读行号填写，计数由 `docs/win-real-demo-inventory.md` §0 脚本复跑。
