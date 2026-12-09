# win 桌面壳 Action 映射表 × 页面真实/演示矩阵（Wave 1 代码核对版）

> 用途：`docs/win-service-contract.md` 的配套矩阵。Wave 0 只冻结 service 层与契约；
> Wave 1 曾截至 `1f7688f` 逐行核对；第一轮 `r2/docs` 以 `f79cbe5` 重盘，**第二轮 `r2/docs2`（2026-12-09）改以 `bd8ef27`（本分支 HEAD，含 0.4.1 bump 与 r2/web 合入）代码为准**，
> 本表状态列以当前代码为准，不再照抄 Wave 0 报告。旧基准 `1f7688f`/`d424a28`/`f79cbe5` 均为历史基准。
>
> 核对方法：对每个页面/交互 `grep` 实际 action 调用（`svc.*` / `getWinCoreClient().call`）、
> `isDemoMode()` 分支与失败/回滚路径；桥侧在 `ui/src-tauri/src/core_bridge/**` 复核 action 注册。
> 找不到代码证据的写"未核实"，不臆造。
>
> **r2/docs2 第二轮说明**：本分支已统一 bump 到 **0.4.1**（`ui/src-tauri/tauri.conf.json:4`、
> `tauri.macos.conf.json:4`、`apps/desktop-web/package.json:3` 及 lock 根版本），第一轮"仓库内无 0.4.1"的过期说明已删除。
> 统计口径与可复跑计数命令见 `docs/win-real-demo-inventory.md` §0。
> **r2/web 已合入**：`macos/integration.tsx`、`pages/chat.tsx`、`pages/chat/group-settings.tsx`、
> `pages/overlays.tsx` 四处为最终态，本表已按 `bd8ef27` 实读行号更新，不再标"在途待复核"。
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
> **三档计数（`bd8ef27`，由 `docs/win-real-demo-inventory.md` §0 命令实跑得到）**：§一 A 动作 **74** 条（真实 **53** / 演示 **1** / 未实现 **20**）；
> §二 B 页面 **50** 条（真实 **39** / 演示 **5** / 未实现 **6**）。
> **第一轮基准（`f79cbe5` 同口径）**：§一 73 条（52 / 1 / 20）；§二 49 条（36 / 9 / 4）。
> **更早旧基准（`1f7688f`/`d424a28`）**：§一 72 条（50 / 1 / 21）；§二 49 条（36 / 9 / 4）。
> 第二轮变化：§一 +1 真实（新增"群聊改名 `relations.group.settings.set`"行）→53/1/20（合计 74）；§二 49→50，`NotificationLayer` 演示→未实现、`MacIntegration`/`GroupSettingsModal` 演示→真实，原"聊天头部按钮"拆为语音（未实现）+设置（真实）两行，故 39/5/6。第一轮变化：§一 logout 未实现→真实、新增"列表头新建加号"本地导航行；§二 行数与档位不变（仅更新结论/行号）。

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
| 取消扫码 | `identity.qr_login.cancel` | `{challenge_id}` | 清空 qr，phase=signed_out | TIMEOUT | `identity.qr_login.cancel:${challengeId|active}` | 真实 | `use-qr-login.ts:241`；service `app-service.ts:653`（key `:656`）；桥 `identity.inc:166` |
| 锁定（锁屏快捷键 / `?state=lock` 兜底） | `security.lock` | `{}` | phase=locked,locked=true | UNAUTHENTICATED | 无（service 未生成 key） | 真实 | 快捷键 `win/main.tsx:79`（⌘⌃Q/Win+L，`:70-87`）；路由兜底 `real-login.tsx:247`；service `app-service.ts:666`；桥 `identity.inc:107`。**注意：TitleBar 无锁按钮**（`win/shell.tsx:13-70` 只有窗口 pin/min/max/close） |
| 解锁（LockScreen 密码框） | `security.unlock` | `{password}` | phase=authenticated | UNAUTHENTICATED/VALIDATION | 无（service 未生成 key） | 真实 | `win/pages/login/lock-screen.tsx:35`（失败内联报错 `:38,:74-80`）；service `app-service.ts:673`；桥 `identity.inc:124` |
| 退出登录（设置→账号 tab） | `identity.session.logout` | `{}` | 桥调用后本地 `beginSessionBoundary("logout")`，宿主闸门回 `#/login` | 桥失败被吞但本地边界始终执行（`app-service.ts:689-695`）；页面 catch toast（`settings-real.tsx:426-428`） | 无（service 未生成幂等键，`app-service.ts:691` 直调） | 真实 | **r2/docs 重盘已接真**：`AccountPaneReal.signOut()` → `service.auth.logout()`（`settings-real.tsx:418-431`，按钮 `:455-457`，`disabled={signingOut || !account}`）；service `app-service.ts:688-696`。残留：发现页弹窗退出仍 no-op（`discover/settings-modal.tsx:64`），真实入口仅设置→账号 |
| 手机端确认/提醒/成功三态 | 无桌面 action（手机端参考稿） | — | 路由态 `state=phone-*` | — | — | 演示 | 仅 `win/pages/login.tsx:342` DemoLoginContent（`isDemoMode()` 分支 `:389-390`）；真实态 `RealLoginContent` 无手机端参考稿 |

### 2. conversation / 会话列表（`service.conversation`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 会话列表（RealChatRows） | `messaging.conversations.list` | `{filter,query,limit,offset}` | `ConversationState.items/unreadTotal` | TIMEOUT/UNAUTHENTICATED | 无（读） | 真实 | `win/shell/conversation-list.tsx:95`（初次加载 `listConversations`）；service `app-service.ts:700`；桥 `dispatch.inc:205` |
| 选中会话（行点击） | 本地 `conversation.select(id)` | `conv_id` | `selectedId`（UI 态，无 action） | — | — | 真实 | `conversation-list.tsx:134-137`（行 `onClick`）；service `app-service.ts:728`（本地 UI，无 core action） |
| 列表过滤 all/unread/groups | `messaging.conversations.list` | `{filter}` | 过滤后 items | TIMEOUT | 无 | 未实现 | service 有 `setFilter`（`app-service.ts:458,1326`），但 **RealChatRows 无过滤控件、无 `setFilter` 调用**（`conversation-list.tsx:80-161` 仅搜索/全部已读/新建加号）；`grep setFilter` 仅命中 service 定义/接口 |
| 列表头"新建聊天"加号 | 本地路由 `go("/contacts")`（无 core action，选人后才 `conversation.ensure`） | — | 跳转通讯录选择器 | — | — | 真实 | **r2/docs 重盘已接真**：加号 `onClick={() => go("/contacts")}`（`conversation-list.tsx:72-79`）；选人后由 `conversation.ensure` 建/取会话（`contacts-real.tsx`）。残留：macOS 菜单 `wx:new-chat` 广播仍无监听者（`main.tsx:122-126`），见 §三 |
| 搜索会话（RealChatsListHead） | `messaging.conversations.list` | `{query}` | 匹配 items | TIMEOUT | 无 | 真实 | `conversation-list.tsx:41-49`（250ms 防抖，卸载清 timer）；service `app-service.ts:700` |
| 置顶/取消置顶（行菜单 + 群设置弹窗） | `messaging.conversation.pin` | `{conv_id,value}` | 回显 pinned（乐观+回滚） | CONFLICT/TIMEOUT | `messaging.conversation.pin:${convId}:${value}` | 真实 | 行菜单 `win/shell/conversation-actions.ts:26`；群设置弹窗 `win/pages/chat/group-settings.tsx:82-93,290-295`（`svc.conversation.setPinned`）；service `app-service.ts:751`（乐观 `:754`、失败回滚 `:762`）；桥 `dispatch.inc:210` |
| 免打扰/取消（行菜单 + 群设置弹窗） | `messaging.conversation.mute` | `{conv_id,value}` | muted（乐观+回滚） | CONFLICT/TIMEOUT | `messaging.conversation.mute:${convId}:${value}` | 真实 | 行菜单 `conversation-actions.ts:40`；群设置弹窗 `group-settings.tsx:95-105,305-310`（`svc.conversation.setMuted`）；service `app-service.ts:767`（回滚 `:778`）；桥 `dispatch.inc:211`（复用 pin handler） |
| 全部已读（列表头按钮） | `messaging.conversation.read_all` | `{}` | unreadTotal=0（乐观+失败精确回滚） | TIMEOUT | `messaging.conversation.read_all:all` | 真实 | `conversation-actions.ts:52`；service `app-service.ts:783`（保存 prevItems/prevUnread，失败 `:800` 回滚）；桥 `dispatch.inc:213` |
| 草稿读取（进入会话） | `messaging.draft.get` | `{conv_id}` | `drafts[convId]` | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实 | `win/shell/conversation-draft.ts:64-65`；service `app-service.ts:805`；桥 `messaging.inc` draft.get 臂 |
| 草稿保存（离开/切会话） | `messaging.draft.save` | `{conv_id,text}` | `drafts[convId]` | VALIDATION/TIMEOUT | `messaging.draft.save:${convId}:${text}` | 真实 | `conversation-draft.ts:83`（失败 toast 且不清空输入 `:84`）；service `app-service.ts:812`；桥 `messaging.inc` draft.save 臂 |
| 草稿清除（发送成功后） | `messaging.draft.clear` | `{conv_id}` | 删除 drafts 键 | TIMEOUT | `messaging.draft.clear:${convId}` | 未实现 | service 已封装 `app-service.ts:820`，但 **`win/pages/**` 无调用点**；`composer.tsx:155-156` 发送成功仅 `setText("")`，未调 clearDraft |
| 发起/确保会话（通讯录详情发消息） | `messaging.conversation.ensure` | `{user_id}` | 新建/已有 conversation | UNAUTHENTICATED/TIMEOUT | service 未生成 key（`app-service.ts:832` 直接 call） | 真实 | `win/pages/contacts/contacts-real.tsx:443`；service `app-service.ts:832`；桥 `dispatch.inc:215` |

### 3. message / 消息（`service.message`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 历史分页（上拉/进入） | `messaging.messages.page` | `{conv_id,limit,before}` | `byConv[convId]`、nextCursor/hasMore | TIMEOUT/UNAUTHENTICATED | 无（读） | 真实 | `win/pages/chat/messages.tsx:235`（首屏）、`:292`（before 游标分页）；service `app-service.ts:850`；桥 `dispatch.inc:206` |
| 发送文本（RealComposer） | `messaging.send` | `{conv_id,body,client_msg_id}` | 乐观 PENDING→SENT/LOCAL_QUEUED | CONFLICT/VALIDATION/TIMEOUT | 前端 `messaging.send:${convId}:${clientMsgId}`；桥去重 token 优先 `idempotency_key` 否则 `client_msg_id` | 真实 | `win/pages/chat/composer.tsx:155`；service `app-service.ts:882`（PENDING `:891`，SENT/FAILED `:925-938`）；桥 `dispatch.inc:207`。**r2/docs2 修正（第一轮误判）**：幂等去重在 **Rust 桥进程内**已实现——`core_bridge/support_state.inc:202-208,326-466,578-582`（key=`(conv_id,token)`、TTL 10min、CAP 1024、InFlight+Condvar 合并等待 120s、只缓存成功/LOCAL_QUEUED、错误 abort），`core_bridge/messaging.inc:643-656` 接入；e2e `win_shell_e2e.rs:908` 已去 ignore（CI run 48255714533 desktop 10 passed/0 ignored，任务方提供）。**边界**：服务端自身幂等未保证（跨设备/不同 token 不受保护）；落盘持久化+进程间互斥为在途分支，口径"进程内已实现；落盘同批合并后复核"，不得写成已持久化。前端确定性键 + 重试复用（`:890,:951,:962`）与桥去重互补 |
| 失败消息重试（气泡"重试"） | `messaging.send`（复用）/ `messaging.retry` | 同 send；或 `{msg_id}` | FAILED→PENDING→SENT | CONFLICT/TIMEOUT | **复用原 send key**；retryServer 用 `messaging.retry:${msgId}` | 真实 | `messages.tsx:323` retrySend；service `app-service.ts:944`（从 `idempotency_key` 复用 `:951`）；`retryServerMessage` `:959` 已封装但无页面调用；桥 `dispatch.inc:208` |
| 撤回（自己消息气泡按钮） | `messaging.recall` | `{conv_id,msg_id}` | 消息 state=RECALLED | FORBIDDEN/CONFLICT/TIMEOUT | `messaging.recall:${convId}:${msgId}` | 真实 | `messages.tsx:338`；service `app-service.ts:966`（**await 成功后才置 RECALLED `:971-979`，失败不改态**）；桥 `messaging.inc:61` |
| 转发（消息菜单→选目标） | `messaging.forward` | `{from_conv_id,msg_ids,target_conv_ids}` | `created` 计数 | VALIDATION/TIMEOUT | `messaging.forward:${from}:${msgIds}:${targets}` | 未实现 | service 已封装 `app-service.ts:982`（暴露 `:475`），但 **无页面调用**；macOS 右键菜单"转发"仍是 demo toast（`win/macos/context-menu.tsx:113`） |
| 已读上报（进入/可见/聚焦） | `messaging.read` | `{conv_id}` | 会话 unread=0、unreadTotal 扣减 | TIMEOUT | `messaging.read:${convId}` | 真实 | `messages.tsx:178`（1s 节流 `:175`，失败 1.2s 静默重试一次 `:182-184`）；service `app-service.ts:994`；桥 `messaging.inc:143` |
| 发送图片/文件（Composer 附件） | `media.upload.begin`→`media.upload.part`→`media.upload.complete` + `messaging.send`(body.image/file) | 512KiB 分片，完成后 `{conv_id,body:{kind,media_id}}` | 附件消息 SENT | TIMEOUT/VALIDATION | send key 同文本规则 | 真实 | `composer.tsx:184-193`（先上传拿 media_id，失败不调 send `:183`）；`win/pages/chat/media-api.ts:30`（512KiB）、`:50/:70/:81`；桥 `media.inc:1` |
| 图片预览/大图（历史消息） | `media.blob.get` | `{media_id}` | 字节分片 base64 | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实 | `win/pages/chat/image-preview.tsx:83` fetchMediaBlob；桥 `media.inc:284`、`dispatch.inc:262`。注意：`win/pages/overlays.tsx:167` 全局 `ImagePreview` 仍是占位导出 |
| 表情/截图/语音输入/按住说话 | 无独立 action（本地面板/录音） | — | 本地 UI；语音消息走 media.upload+send | — | — | 未实现 | 真实态显式"暂未接入"toast：`composer.tsx:250,268,273,276,283`；演示态为"演示态"toast：`composer.tsx:89-107` |

### 4. contact / 通讯录（`service.contact`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 联系人列表（RealContactsListBody） | `relations.list` | `{query,star,tag}` | `ContactState.items/tags` | TIMEOUT/UNAUTHENTICATED | 无 | 真实 | `contacts-real.tsx:203,320`；service `app-service.ts:1027`；桥 `relations.inc:1` |
| 字母索引（ContactsIndexBar） | 本地过滤/滚动 | letter | 滚动定位（无 action） | — | — | 真实 | `win/pages/contacts/contacts-view.tsx:25-39`（DOM 滚动，本地 UI）；挂载 `contacts.tsx:36` |
| 星标朋友（星标筛选 / 星标写） | 读：`relations.list`(star=true)；写：`relations.star.set` | `{star}` / `{user_id,star}` | 星标分组 | TIMEOUT | `relations.star.set:${userId}:${star}`（契约 §4.2 未列，service 未生成） | 未实现 | 真实态"星标朋友"仅切换 `starOnly` 过滤（`contacts-real.tsx:196,203,300-309`）；**service 无 star 写方法、页面无写入口**；桥有 `relations.star.set`（`dispatch.inc:282`）但未接 |
| 好友请求列表（RequestsPanel） | `relations.requests.incoming` | `{}` | `ContactState.requests` | TIMEOUT | 无 | 真实 | `contacts-real.tsx:211`；service `app-service.ts:1049`；桥 `relations.inc:12` |
| 发起好友请求（请求表单） | `relations.request.send` | `{user_id,message}` | 请求已发 | CONFLICT/VALIDATION | `relations.request.send:${userId}` | 真实 | `contacts-real.tsx:105`；service `app-service.ts:1067`；桥 `relations.inc:55` |
| 接受请求（请求卡片） | `relations.request.accept` | `{request_id}` | 移出 requests | CONFLICT/TIMEOUT | `relations.request.accept:${requestId}` | 真实 | `contacts-real.tsx:70`（失败 toast 且列表不变 `:74`）；service `app-service.ts:1074`；桥 `relations.inc:79` |
| 拒绝请求（请求卡片） | `relations.request.decline` | `{request_id}` | 移出 requests | CONFLICT/TIMEOUT | `relations.request.decline:${requestId}` | 真实 | `contacts-real.tsx:83`（失败 `:86`）；service `app-service.ts:1082`；桥 `dispatch.inc:278` |
| 拉黑（详情页确认弹窗） | `relations.block` | `{user_id,blocked:true}` | contact.blocked=true，列表派生过滤 | FORBIDDEN/CONFLICT | `relations.block:${userId}` | 真实 | `contacts-real.tsx:454`（成功 `:456`、失败列表不变 `:461`）；service `app-service.ts:1090`（**必须显式 `blocked:true` `:1097`**）；桥 `relations.inc:104,120-124` |
| 群聊改名（群设置弹窗） | `relations.group.settings.set` | `{group_id,name}` | 群名称更新 + 会话列表投影刷新 | VALIDATION/TIMEOUT | `relations.group.settings.set:${chatId}:${name}`（`group-settings.tsx:124`，typed core client 按逻辑操作生成） | 真实 | `win/pages/chat/group-settings.tsx:107-138,313-352`（`getWinCoreClient().call`，成功 toast + `conversation.list()` 刷新，失败内联 `renameError` 不改名）；桥 `ui/src-tauri/src/core_bridge/relations.inc:362`（`act_relations_group_settings_set`） |
| 联系人资料/备注/共同群 | `relations.profile` / `relations.note.set` / `relations.common_groups` | `{user_id}` / `{user_id,note}` | 资料/备注/群 | NOT_IMPLEMENTED/TIMEOUT | note: `relations.note.set:${userId}` | 未实现 | service 未封装这三个方法（`core-contract.ts:231-235` 仅有 ACTIONS 常量）；详情页备注只读，显示"未设置（桌面 service 暂未返回备注字段）"（`contacts-real.tsx:513-514`）；无编辑入口 |
| 发起会话（详情页"发消息"） | `messaging.conversation.ensure` | `{user_id}` | 进入会话 | UNAUTHENTICATED/TIMEOUT | service 未生成 key | 真实 | `contacts-real.tsx:443`（失败 toast `:446`）；service `app-service.ts:832` |
| 音视频通话（详情页/聊天头部） | `call.*` / `video.*`（Wave 后续域） | — | 通话 | NOT_IMPLEMENTED | — | 未实现 | 通讯录详情显式 toast"当前版本未实现：音视频通话（call.* 未在桌面 service 暴露）"（`contacts-real.tsx:486`）；聊天头部"语音通话"真实态**禁用** + title"当前版本未接入"（`chat.tsx:161-169`，`win/service` 未暴露任何 `call.*`） |

### 5. settings / 设置（`service.settings`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 读取偏好（设置弹窗挂载） | `preferences.get` | `{}` | `SettingsState.preferences` | TIMEOUT | 无 | 真实 | `win/pages/settings.tsx:423`；`settings/use-preferences.ts:15`；service `app-service.ts:1109`；桥 `prefs.inc:1` |
| 通用-外观主题（AppearanceControl） | `preferences.set` | `{patch:{theme}}` | 乐观合并+失败回滚 | VALIDATION/TIMEOUT | `preferences.set:${sortedKv}` | 真实 | `win/theme.tsx:123`（失败 `setModeState(prev)` 回滚 `:127`）；service `app-service.ts:1126`（乐观 `:1130`、回滚 `:1141`）；桥 `prefs.inc:11` |
| 通用-字体/语言/翻译/自动翻译/只读文件/网络历史 | `preferences.set` | `{patch:{font_size,language,translate_target,auto_translate,read_only_files,web_history}}` | preferences 合并 | VALIDATION | 同上 | 真实 | `settings-real.tsx:105,126,139,149,162,173` 均经 `usePrefAction`（`:32-43`，失败 toast"已回滚" `:41`）；service `app-service.ts:1126` |
| 快捷键-键位持久化/清除/恢复默认/控制范围 | `preferences.set` | `{patch:{shortcuts,shortcut_scope}}` | 键位持久化 | VALIDATION | `preferences.set:${sortedKv}` | 真实 | `settings-real.tsx:210-224`（clear/restore）、`:313`（scope）；service `app-service.ts:1126` |
| 快捷键-全局注册 | `platform.shortcut.register` | `{action,accelerator}` | 注册结果 | NOT_IMPLEMENTED | — | 未实现 | **`win/pages/**` 无 `platform.shortcut.register` 调用**（grep 仅命中契约文档）；"发送消息"键固定只读（`settings-real.tsx:236-241`）；当前仅偏好持久化，不注册系统全局快捷键 |
| 通知-新消息/提示音/桌面弹层/震动/免打扰 | `preferences.set` | `{patch:{notify_*,dnd_*}}` | preferences 合并 | VALIDATION | 同上 | 真实 | `settings-real.tsx:500-543`（NotifyPaneReal `:489` 起）；系统通知 `platform.notification.show` **未接**（见下一行） |
| 系统桌面通知弹层 | `platform.notification.show` | `{title,body}` | 系统通知 | NOT_IMPLEMENTED | — | 未实现 | 页面零调用；真实态 `NotificationLayer` 渲染"通知中心当前版本未接入"空态（`win/pages/overlays.tsx:52-103`，`data-testid="notification-empty"`），仅 demo+mac 经 `hostNotify` 发演示通知（`:44`），非 core action |
| 账号与存储-存储状态 | `storage.status` | `{}` | 用量/路径 | TIMEOUT | 无 | 未实现 | `settings-real.tsx:469` UnavailableNote"storage.status 未在桌面 service 暴露，不展示虚构用量"；service 无方法 |
| 账号与存储-清除缓存 | `storage.cache.clear` | `{}` | 清理结果 | TIMEOUT | `storage.cache.clear:${scope}` | 未实现 | `settings-real.tsx:471` UnavailableButton；service 无方法 |
| 更改存储位置 | 无专用 action（桥无存储位置迁移） | — | — | — | — | 未实现 | `settings-real.tsx:472`"桥无存储位置迁移 action（storage.location.set 缺失）" |
| 插件-开关 | `preferences.set` | `{patch:{plugins:{name:bool}}}` | preferences 合并 | VALIDATION | 同上 | 真实 | `settings-real.tsx:567-590`（PluginsPaneReal `:567` 起）；插件安装/卸载未接（无 mini 安装/插件域） |
| 关于-版本号 | 本地 `import.meta.env.VITE_APP_VERSION` | — | 版本展示 | — | — | 真实 | `settings-real.tsx:599`（本地构建常量，非 core action） |
| 关于-检查更新 | `app.info` / 更新 action | `{}` | 版本/平台 | TIMEOUT | 无 | 未实现 | `settings-real.tsx:613` UnavailableButton"应用内更新检查（app.info / 更新 action）未接入" |
| 服务器配置（账号 tab） | `app.server.config.get` / `app.server.config.set` | `{}` / `{base_url}` | serverConfig | VALIDATION/TIMEOUT | `app.server.config.set:${baseUrl}` | 真实 | `settings-real.tsx:345`（get）、`:367`（set，成功提示需重连 `:369`）；service `app-service.ts:1146,1163`；桥 `server.inc:10,24` |
| 开机自启 | `platform.autostart.get` / `platform.autostart.set` | `{}` / `{enabled}` | 自启状态 | NOT_IMPLEMENTED | `platform.autostart.set:${enabled}` | 未实现 | `settings-real.tsx:476-482` UnavailableNote/Button"platform.autostart.set 桥返回 NOT_IMPLEMENTED，当前版本未接入"；service 无方法 |

### 6. discover / favorites / moments / mini / articles（Wave 1 二级页）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|---|---|---|
| 发现菜单-服务目录 | `discover.services` | `{}` | 服务目录（只读投影） | TIMEOUT | 无（读） | 真实 | `win/pages/discover/menu.tsx:55`；`discover/discover-api.ts:36`；桥 `discover.inc:25`、`dispatch.inc:462` |
| 朋友圈-动态流 | `moment.feed` | `{limit}`（页面未传 cursor） | 动态列表 | TIMEOUT | 无（读） | 真实 | `win/pages/moments/moments-api.ts:87`；`moments/moments-real.tsx:45`；桥 `content.inc:32`、`dispatch.inc:396` |
| 朋友圈-发布 | `moment.publish` | `{text,media_ids:[],visibility:"public"}` | `moment_id` | VALIDATION/TIMEOUT | `moment.publish:${text}` | 真实 | `moments-api.ts:92-99`（key `:96`；**当前仅文字，media_ids 恒为空 `:95`**）；`moments-real.tsx:62`；桥 `dispatch.inc:395` |
| 朋友圈-点赞/取消 | `moment.like` / `moment.unlike` | `{moment_id}` | 点赞态（乐观翻转+失败回滚） | CONFLICT/TIMEOUT | `moment.like:${momentId}` / `moment.unlike:${momentId}` | 真实 | `moments-api.ts:102,110`；`moments-real.tsx:69-93`（乐观 `:73-83`、失败回滚 `:88`）；桥 `dispatch.inc:399-400` |
| 朋友圈-评论 | `moment.comment` | `{moment_id,text}` | 评论（乐观追加+失败回滚） | VALIDATION/TIMEOUT | `moment.comment:${momentId}:${text}` | 真实 | `moments-api.ts:118`；`moments-real.tsx:96-110`（回滚 `:105`）；桥 `dispatch.inc:401` |
| 朋友圈-刷新 | `moment.feed` | `{limit}` | 重新加载 | TIMEOUT | 无 | 真实 | `moments-real.tsx:158`（onRefresh=reload，`:58`） |
| 朋友圈-通知铃铛 | 无桌面 action（通知中心） | — | — | — | — | 未实现 | `moments-real.tsx:161-170` 按钮 `disabled` + title"当前版本未实现通知中心" |
| 收藏-列表（分类本地过滤） | `favorite.list` | `{}`（桥无分类参数，页面侧过滤） | 收藏列表 | TIMEOUT | 无（读） | 真实 | `win/pages/favorites/favorites-api.ts:70`；`favorites/favorites-real.tsx:70`；桥 `content.inc:136`、`dispatch.inc:404` |
| 收藏-写笔记 | `favorite.add` | `{body:{title,snapshot_label,content,kind:"note"}}` | 新收藏 | VALIDATION/TIMEOUT | `favorite.add:${title}:${content}` | 真实 | `favorites-api.ts:88-99`；`favorites-real.tsx:266`（失败 InlineError `:274`）；桥 `content.inc:166`、`dispatch.inc:407` |
| 收藏-删除 | `favorite.remove` | `{id}` | 乐观移除+失败回滚 | NOT_IMPLEMENTED/CONFLICT | `favorite.remove:${id}` | 真实 | `favorites-api.ts:77-82`；`favorites-real.tsx:87-95`（乐观过滤 `:87`、失败 `setItems(prev)` 回滚 `:95`）；桥 `content.inc:155`、`dispatch.inc:406` |
| 收藏-详情/更新 | `favorite.one` / `favorite.update` | `{id}` / `{id,snapshot_label}` | 详情/更新 | NOT_IMPLEMENTED | favorite.update key（未实现） | 未实现 | 页面无调用：`favorite.one` 桥有分支（`dispatch.inc:405`）但 `favorites-api.ts` 未封装；`favorite.update` 仅在注释出现（`favorites-api.ts:13`），无实现 |
| 小程序-列表 | `mini.list` | `{}` | 小程序目录 | TIMEOUT | 无（读） | 真实 | `win/pages/miniapps.tsx:136`；`discover/discover-api.ts:54`；桥 `mini.inc:24`、`dispatch.inc:483` |
| 小程序-安装 | **无 `mini.install`** | — | — | NOT_IMPLEMENTED | — | 未实现 | `miniapps.tsx:169` 常驻 NotImplemented；安装按钮 `aria-disabled`+点击提示（`:185-205,:211-215`）；桥 `mini.inc:14` 注释：安装依赖包体下载+sha256 校验，当前未实现 |
| 公众号/文章列表与详情 | **无文章域 action**（`content_router` 无 articles/publishers） | — | — | NOT_IMPLEMENTED | — | 未实现 | `win/pages/articles.tsx:29`（列表列占位）、`:146`（内容页占位）；桥 `dispatch.inc:387` 注释"articles/publishers 在消费侧显式阻塞" |
| 发现-搜索入口 | `search.query` | `{q,scope,cursor}` | 结果集 | VALIDATION/TIMEOUT | 无（读） | 未实现 | `discover/menu.tsx:41` ENTRY_BLOCKED_NOTE.search，点击 `setBlocked` 显示 NotImplemented（`:101-105,:141-145`）；全 win 无 `search.query` 调用 |
| 短视频/游戏/视频号入口 | 无对应 action（`discover.services` 仅目录） | — | — | — | — | 未实现 | `menu.tsx:38-42`（channels/games/search 禁用+未实现标签 `:90-96`） |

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
| 列表列头 | `ChatsListHead` | 真实态 `RealChatsListHead`：250ms 防抖搜索、全部已读（未读为 0 禁用）；**"新建聊天"加号已接真：`go("/contacts")`（`conversation-list.tsx:72-79`），选人后 `conversation.ensure` 建会话** | 真实 | `win/shell/conversation-list.tsx:33-80`（加号 `:72-79`）；分流 `shell.tsx:143-154` |
| 聊天列表 | `ChatRows` | 真实态 `RealChatRows`：list、骨架/错误(code+重试)/空态（区分未登录与无会话）、行菜单 pin/mute；demo 态读 `CHATS`；行头像按 `conv.kind/title` 派生（`:236-244`） | 真实 | `conversation-list.tsx:80-161,244-334`；分流 `shell.tsx:156-201` |
| 通知浮层 | `NotificationLayer` | **真实态显式"通知中心当前版本未接入"空态**（`data-testid="notification-empty"`，不调 `hostNotify`、不伪造条目）；未接 `platform.notification.show`；仅 demo+mac 保留 `hostNotify` 演示卡片 | 未实现 | `win/pages/overlays.tsx:32-103`（空态 `:52-103`、demo `hostNotify` `:44`）；测试 `overlays.test.tsx:41,50` |
| 图片浮层 | `ImagePreview`（overlays） | 全局占位导出（"由聊天组实现"）；真实大图在 `chat/image-preview.tsx` | 未实现 | `win/pages/overlays.tsx:167`；对照 `chat/image-preview.tsx:66` |
| 悬浮窗 | `FloatingWindow` | 真实态 `FloatingWindowReal`：`conversation.list` 投影 + 选中 `conversation.select`；demo 态 fixture | 真实 | `win/pages/overlays.tsx:195-197,378,385,481` |
| macOS 集成 | `MacIntegration` | **r2/web 已接真**：Dock badge 真实态读 `conversation.unreadTotal`（`integration.tsx:94-101,119`，demo 仍 fixture 求和 `:80-87`）；通知点击按 payload 真实会话 id 跳转、取不到回 `/chats`（`:40-58,135-143`）；mac 菜单 `new_chat` 跳 `/contacts`（`:69-77,146-153`）；右键委托/滑动/拖拽为本地能力。残留：右键菜单写操作仍 demo（`context-menu.tsx:77-116`）；原生菜单无法在 WebView 动态禁用（`integration.tsx:65-67`）；与 `main.tsx:110-149` 旧 `mac:menu` 监听者并存（见 inventory §4#15） | 真实 | `win/macos/integration.tsx:40-153,205-210`；右键菜单 `win/macos/context-menu.tsx:77-116` |

### 2. 聊天域（`win/pages/chat.tsx`、`chat/*`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/chats`（无 id，宽屏/紧凑） | `ChatContent` 空态 | 宽屏真实态显式"选择一个会话开始聊天"（`chat.tsx:72-81`），demo 仅水印（`:64-70`）；紧凑/mini 真实态头部标题为中性"会话"（`:90`），设置按钮禁用并提示先选会话（`:98-103`） | 真实 | `win/pages/chat.tsx:62-113` |
| `/chats/:id` | `ChatContent` 编排壳 | 真实态群判定取 `conv.kind === "group"`、标题取 `conv.title`（`chat.tsx:118-120`）；`baseMsgs` 仅 demo 分支构造（`:122`），真实态传 `undefined` 由 `MessageList` 自拉（`:205`）；`Composer` 仍收 demo 本地 `onSend`（`:207-215`），真实态被 `Composer` 内部分流忽略；群设置弹窗 `GroupSettingsModal`（`:224-229`）、成员面板门控（`:220`） | 真实 | `chat.tsx:116-122,205-229`；`chat/messages.tsx:475-476`；`chat/composer.tsx:298-302` |
| 消息列表 | `MessageList` / `RealMessageList` | `messages.page`、分页锚点、乐观 PENDING→SENT/FAILED、重试复用幂等键、撤回失败不改态、已读节流；demo 分支读 props | 真实 | `messages.tsx:206,235,292,317-325,337-341,164-204,475-476` |
| 水印 | `Watermark` | 纯静态 SVG，未接 auth.account | 演示 | `messages.tsx:483-501`（本地静态，无 action） |
| 输入框 | `Composer` / `RealComposer` | `message.send` 文本、附件 `media.upload.*`+send；草稿生命周期在 `shell/conversation-draft.ts`；表情/截图/语音/按住说话真实态显式"暂未接入" | 真实 | `composer.tsx:135,155,184-193,250-283,298-302`；`shell/conversation-draft.ts:34-89` |
| 群设置弹窗 | `GroupSettingsModal` | **r2/web 已接真**：置顶 `svc.conversation.setPinned`（`group-settings.tsx:82-93,290-295`）、免打扰 `setMuted`（`:95-105,305-310`）、群改名 typed `relations.group.settings.set`（`:107-138,313-352`，桥 `relations.inc:362`）、"查看群成员"开右侧面板（`:359-375`）；外观/字体/语言/翻译/自动翻译/只读文件/搜索历史写控件禁用并标注未实现（`:24-25,379-492`）；demo 分支保留本地基线（`:177-278`） | 真实 | `chat/group-settings.tsx:24-25,82-138,177-498`；`chat.tsx:224-229` |
| 群成员栏 | `MembersPanel` / `RealMembersPanel` | 成员列表经 typed CoreClient 调 `relations.group.members`；**添加成员显式"暂未实现"**；群公告/群二维码等为 toast 占位 | 真实 | `chat/members.tsx:133,149-151,226,257,273`；分流 `:290` |
| 待发图片预览 | `ImagePreviewLayer` | 真实态是**历史消息大图只读查看**（`media.blob.get`），不是"待发预览/上传"；上传发生在 Composer | 真实 | `chat/image-preview.tsx:66,83,145-159`；上传链 `composer.tsx:184` |
| 聊天头部·语音通话 | `ChatContent` 头部 | 真实态按钮 `disabled` + title"当前版本未接入"（`win/service` 未暴露任何 `call.*`）；demo 态保留 toast | 未实现 | `chat.tsx:161-169` |
| 聊天头部·聊天设置（群/单聊） | `ChatContent` 头部 | 真实态打开 `GroupSettingsModal`（群 `chat.tsx:174-176`、单聊 `:179-187`），弹窗内 pin/mute/改名/成员接真；群公告条仅 demo 渲染、真实态隐藏（`:193-203`） | 真实 | `chat.tsx:170-188,193-203,224-229` |

### 3. 通讯录（`win/pages/contacts.tsx`、`contacts/*`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/contacts` | `ContactsList` + `RealContactsListBody` | `relations.list` + `relations.requests.incoming`；搜索/星标/标签过滤走 list；demo 态 fixture | 真实 | `contacts.tsx:16-36`；`contacts-real.tsx:191,203,211` |
| 字母索引 | `ContactsIndexBar` | 本地 DOM 滚动定位，无 action | 真实 | `contacts-view.tsx:25-39` |
| 紧凑列表 | `ContactsCompactList` / `RealContactsCompactList` | 真实态 `relations.list` 投影 | 真实 | `contacts.tsx:50`；`contacts-real.tsx:364` |
| 联系人详情 | `ContactsDetail` / `RealContactsDetail` | `conversation.ensure` 发消息、`relations.block` 拉黑（确认弹窗）；备注只读、资料/共同群未接；音视频显式未实现 | 真实 | `contacts.tsx:55`；`contacts-real.tsx:381,443,454,486,513-514,526-539` |
| 通讯录水印 | `ContactsWatermark` | 静态 SVG（demo 详情空态使用） | 演示 | `contacts-view.tsx:147,169` |
| 通讯录管理/群聊/内容号入口 | `RealContactsListBody` 快捷入口 | 均显式 toast"当前版本未实现" | 未实现 | `contacts-real.tsx:239,256,282` |

### 4. 收藏（`win/pages/favorites.tsx`、`favorites/*`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/favorites` | `FavoritesList` + `FavoritesNavBody` | `favorite.list` 全量投影 + 页面侧分类过滤；demo 态 fixture | 真实 | `favorites.tsx:18`；`favorites-view.tsx:47,187`；`favorites-api.ts:69` |
| 收藏分类内容 | `FavoritesCategory` / `RealFavoritesCategory` | 列表、删除（乐观回滚）、写笔记（`favorite.add`）；外链/无关联会话给中性提示 | 真实 | `favorites-real.tsx:168,189,192,202-206,250-274` |
| 收藏存储条 | `FavoritesStorage` / `FavoritesStorageReal` | 真实态仅静态文案"收藏内容保存在服务端"，无容量读取；demo 态假容量 | 演示 | `favorites-real.tsx:328-329`；分流 `favorites-view.tsx:64-67` |
| 紧凑导航 | `FavoritesCompactNav` | 复用 NavHead/Category/Storage 分流 | 真实 | `favorites-view.tsx:74-86` |

### 5. 发现（`win/pages/discover.tsx`、`discover/*`、`moments.tsx`、`moments/*`、`miniapps.tsx`、`articles.tsx`）

| 路由 | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `/discover` | `DiscoverList` + `DiscoverMenuRows` | `discover.services` 只读目录；moments/mini 可跳转；短视频/游戏/搜索禁用并提示未实现 | 真实 | `discover/menu.tsx:44-148`；`discover.tsx:16-24` |
| 发现设置弹窗 | `DiscoverSettingsModal` | **纯本地 state，退出/管理/更改/清空按钮均 no-op；真实态也渲染，未接 preferences.set** | 演示 | `discover/settings-modal.tsx:9-14,64,76,83,109,115` |
| `/discover/moments` | `MomentsContent` / `MomentsReal` | `moment.feed/publish/like/unlike/comment`，乐观更新失败回滚；通知铃铛禁用；发布仅文字 | 真实 | `moments-view.tsx:177-181`；`moments-real.tsx:377-412`；`moments-api.ts:86-123` |
| `/discover/mini` | `MiniAppsContent` / `MiniAppsReal` | `mini.list` 投影 + 名称筛选；`mini.install` 桥无，安装按钮禁用 + 常驻说明 | 真实 | `miniapps.tsx:59-63,123-219` |
| `/discover/articles` | `ArticlesListColumn` + `ArticlesContent` | 桥无文章域，列表列与内容页均为 NotImplemented 占位，头部按钮禁用 | 未实现 | `articles.tsx:15-33,127-150` |
| 发现-搜索 | `DiscoverContent`(sub=search) | 无搜索结果面板，入口禁用提示 | 未实现 | `discover/menu.tsx:41`；`discover.tsx:26-50` |

### 6. 设置（`win/pages/settings.tsx`、`settings/*`）

| tab | 组件 | Wave 1 核对结论 | 状态 | 证据（文件:行 / 符号） |
|---|---|---|---|---|
| `account` 账号与存储 | `AccountPaneReal` + `ServerConfigSection` | 服务器配置 get/set 真实；**退出登录已接真**（`signOut → service.auth.logout`，`:418-431,455-457`）；编辑资料/存储状态/清缓存/更改位置/开机自启均显式禁用说明 | 真实 | `settings-real.tsx:336-408`（ServerConfig）、`:410-485`（AccountPane，含退出 `:446-458`） |
| `general` 通用 | `GeneralPaneReal` | 主题/字体/语言/翻译/自动翻译/只读文件/网络历史均 `preferences.set`，失败回滚 toast | 真实 | `settings-real.tsx:71-181`；`theme.tsx:116-131` |
| `shortcuts` 快捷键 | `ShortcutsPaneReal` | 键位清除/恢复/范围经 `preferences.set` 持久化；**全局注册未接**，发送键只读 | 真实 | `settings-real.tsx:195-314`；注册缺失见 §一第 5 节 |
| `notify` 通知 | `NotifyPaneReal` | 5 个开关经 `preferences.set`；系统通知 action 未接 | 真实 | `settings-real.tsx:489-565` |
| `plugins` 插件 | `PluginsPaneReal` | 4 个内置插件开关经 `preferences.set`；插件安装/卸载未接 | 真实 | `settings-real.tsx:567-596` |
| `about` 关于 | `AboutPaneReal` | 版本号读构建常量（`:599`）；检查更新显式未接入（`:613`） | 真实 | `settings-real.tsx:598-617` |
| 弹窗壳 | `SettingsContent` | 真实态挂载即读 `preferences.get` + `server.config.get`；demo 态不发请求 | 真实 | `settings.tsx:412-429` |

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

1. `identity.qr_login.poll`：**桥已实现**（`ui/src-tauri/src/core_bridge/domains/identity.inc:714` → `act_g02_identity_qr_poll`）；`shell/core-contract.ts` ACTIONS 常量仍未收录，service 用字面量 `QR_LOGIN_POLL_ACTION`（`app-service.ts:28`），待 shell 补常量。
2. `mini.install`：**桥无**（`mini.inc:14` 注释：依赖包体下载 + sha256 校验，当前未实现）；页面禁用 + NotImplemented（`miniapps.tsx:169,185-215`）。
3. 公众号/文章 `articles`/`publishers`：**桥无**（`dispatch.inc:387` 显式阻塞注释）；`/discover/articles` 整页占位（`articles.tsx:29,146`）。
4. 群成员添加 `relations.group.member.add`：**桥无**（`relations.inc` 仅有 `group.members:270` / kick / settings.set）；按钮显式 toast（`members.tsx:226`）。
5. 短视频/游戏/视频号：`discover.services` 仅只读目录，无播放/游戏 action；入口禁用（`menu.tsx:38-42`）。
6. 存储位置迁移：无 `storage.location.set`；按钮禁用说明（`settings-real.tsx:472`）。
7. `platform.autostart.set`：桥返回 NOT_IMPLEMENTED（页面文案 `settings-real.tsx:478`）；service 未封装。
8. `platform.shortcut.register` / `platform.notification.show`：桥侧能力 Wave 0 已登记，但 **页面零调用**；快捷键仅偏好持久化，通知真实态为"通知中心当前版本未接入"空态（`overlays.tsx:52-103`），仅 demo+mac 保留 `hostNotify` 演示（`:44`）。
9. **service 已封装但页面零调用（r2/docs2 复核，详见 `win-real-demo-inventory.md`）**：`messaging.draft.clear`（`app-service.ts:820`）、`messaging.forward`（`:982`）、`conversation.setFilter`（`:458,1326`）、`message.retryServer`（`:959`）。`identity.session.logout` 已由设置→账号 tab 接真（`settings-real.tsx:424`），移出本清单；发现页弹窗退出仍 no-op（`discover/settings-modal.tsx:64`）。群设置弹窗的置顶/免打扰/改名/成员已在 `bd8ef27` 接真（见 §一 conversation/contact 与 §二）。
10. 音视频 `call.*`、钱包 `wallet.*`、直播 `live.*` 等不在本轮范围；触及需另开 service 域并补契约。

---

## 四、Wave 1 落地索引（原 A–E 分工已完成）

- **A 登录/会话**：`win/pages/login/real-login.tsx` + `login/use-qr-login.ts` + `password-form.tsx` + `lock-screen.tsx`；`win/shell.tsx` + `win/shell/conversation-{list,actions,draft,format}.tsx`。
- **B 消息流**：`win/pages/chat.tsx` + `chat/{messages,composer,members,group-settings,image-preview,media-api}.tsx`。
- **C 通讯录/设置**：`win/pages/contacts*`、`win/pages/settings*`、`win/theme.tsx`。
- **D 二级页**：`win/pages/favorites*`、`win/pages/moments*`、`win/pages/discover/*`、`win/pages/miniapps.tsx`、`win/pages/articles.tsx`。
- **E 宿主/浮层**：`win/main.tsx`（事件流/闸门/锁屏/快捷键）、`win/pages/overlays.tsx`、`win/demo.ts`。
- 遗留与限制（macOS 右键菜单写操作 demo、群设置外观偏好写禁用、转发/草稿清除/列表过滤未接、`main.tsx` 旧 `wx:new-chat` 广播与重复 `mac:menu` 订阅、原生菜单不可动态禁用等）统一登记在 **`docs/win-real-demo-inventory.md`**。退出登录、列表头新建聊天加号、macOS Dock/通知点击/new_chat、群设置核心写（pin/mute/改名/成员）已在 `bd8ef27` 接真（见 §一/§二）。

> 后续迁移规则不变：只允许从 `win/service` barrel 导入（二级页可在页面目录内建薄 `*-api.ts`，仅取 `getWinCoreClient`/`stableIdempotencyKey`）；
> 迁移一个组件就把本表对应行状态改为"真实"并补证据；Wave 1 真实化任务要求只改 `docs/**` 与 `src/win/**`（不得改 `src/features/**`、`index.html`、`vite.config.ts`、`win.html`）。**r2/docs 分支例外**：为完成旧 UI 债务标记，本分支另改了 `apps/desktop-web/index.html`（顶部 `@deprecated-old-ui` 注释）并新增 `apps/desktop-web/src/features/DEPRECATED.md`，详见 `docs/old-ui-retirement.md`；第一轮未改任何 `src/win/**` 的 `.ts/.tsx`。**r2/docs2 第二轮**：基线 `bd8ef27`，仅改 `docs/**`（`win-real-demo-inventory.md`、本文件，并同步 `old-ui-retirement.md` 基准说明），未改任何 `.ts/.tsx`、未动 `.github/workflows/**`。
