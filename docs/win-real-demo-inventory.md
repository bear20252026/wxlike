# win 桌面壳 真实链路 / 演示态 / 未实现清单（Wave 1）

> 核对基准：`main` = `1f7688f`（2026-12-08）。事实全部来自 `apps/desktop-web/src/win/**` 与
> `ui/src-tauri/src/core_bridge/**` 代码；证据列给"仓库相对路径:行号（符号）"。
> 状态三档定义同 `docs/win-action-matrix.md` 文首：**真实 / 演示 / 未实现**。
> 本文只登记 `docs/**` 交付物，未改任何代码。

---

## 1. 总表：域 × 页面 × 真实链路 × 演示态 × 未实现项

| 域 | 页面/组件 | 真实链路（action / 调用点） | 演示态（`isDemoMode()` 或本地占位） | 未实现项 | 证据 |
|---|---|---|---|---|---|
| 宿主 | `main.tsx` 闸门/事件流/锁屏 | `identity.session.restore`（:52）、`startEvents`（:32）、`security.lock` 快捷键（:79）、`LockScreen` 覆盖（:171） | demo 不订阅事件、不 restore、不注册快捷键（:31,:51,:56,:73） | TitleBar 锁按钮不存在；`wx:new-chat` 广播无监听者 | `win/main.tsx:28-87,110-150,152-221`；`win/shell.tsx:13-70`；`conversation-list.tsx:52-58,72` |
| 会话列表 | `RealChatRows` / `RealChatsListHead` | `messaging.conversations.list`（:88）、`conversation.pin/mute/read_all`（actions :26/:40/:52）、250ms 防抖搜索（:43-48） | demo 读 `CHATS` fixture（`shell.tsx:158`） | 列表过滤 all/unread/groups（service `setFilter` 无 UI）；新建聊天按钮 no-op | `conversation-list.tsx:33-159,241-327`；`conversation-actions.ts:19-56`；`app-service.ts:732` |
| 会话草稿 | `useConversationDraftLifecycle` | `messaging.draft.get/save`（:64/:83），切会话/离开/隐藏保存 | demo 不发请求（hook 内 `isDemoMode()` 早退） | `messaging.draft.clear` 已封装但发送成功后未调用 | `shell/conversation-draft.ts:34-89`；`app-service.ts:805,812,820`；`composer.tsx:155-156` |
| 消息流 | `RealMessageList` | `messaging.messages.page`（:235/:292）、`messaging.send`（composer :155）、`messaging.retry` 复用 key（:323）、`messaging.recall`（:338）、`messaging.read` 节流（:178）、`media.blob.get`（image-preview :83） | demo 读 props fixture（`messages.tsx:476`）；`Watermark` 静态 SVG（:483） | 转发（service 有、页面无入口）；表情/截图/语音/按住说话；消息菜单转发 | `chat/messages.tsx:164-204,206-470`；`chat/composer.tsx:135-200,250-283`；`app-service.ts:850-994` |
| 附件 | `RealComposer` 附件 + `ImagePreviewLayer` | `media.upload.begin/part/complete`（media-api :50/:70/:81，512KiB :30）→ `messaging.send`；历史大图 `media.blob.get` | demo 附件走本地假发送（`composer.tsx:89-107`） | 视频/语音消息、断点续传/取消 UI；`overlays.tsx:110` 全局 ImagePreview 占位 | `chat/media-api.ts:30,43-95`；`chat/image-preview.tsx:66-97`；`overlays.tsx:110` |
| 群 | `RealMembersPanel` / `GroupSettingsModal` | `relations.group.members`（typed CoreClient，members :149） | `GroupSettingsModal` 纯本地 state+toast（group-settings :70/:106/:123） | 群成员添加（:226）；群公告/备注/二维码（:257/:262/:267/:273）；群设置写 | `chat/members.tsx:133-285`；`chat/group-settings.tsx:16-157`；桥 `relations.inc:270` |
| 通讯录 | `RealContactsListBody` / `RealContactsDetail` | `relations.list`（:203/:320）、`requests.incoming`（:211）、`request.send/accept/decline`（:105/:70/:83）、`relations.block`（:454）、`conversation.ensure`（:443） | demo 读 `CONTACTS`/`REQUESTS`（`contacts.tsx:18`）；`ContactsWatermark` 静态（contacts-view :147） | 星标写（仅过滤）；资料/备注/共同群；通讯录管理/群聊/内容号；音视频通话 | `contacts/contacts-real.tsx:49-539`；`contacts.tsx:16-55`；`app-service.ts:1027-1104` |
| 设置 | `General/Shortcuts/Notify/Plugins/About/Account` 面板 | `preferences.get/set`（use-preferences :15/:21；各面板 save）、`app.server.config.get/set`（:345/:367）、主题 `preferences.set`+回滚（theme :123） | demo 面板为 fixture 开关（`settings.tsx:393-408` 分流） | 全局快捷键注册；系统通知；存储状态/清缓存/改位置；开机自启；检查更新；编辑资料；退出登录 | `settings/settings-real.tsx:32-585`；`settings/use-preferences.ts:10-34`；`theme.tsx:116-131`；`settings.tsx:412-429` |
| 收藏 | `FavoritesNavBody` / `RealFavoritesCategory` | `favorite.list`（favorites-api :70）、`favorite.add`（:88）、`favorite.remove`（:77，乐观回滚） | demo 读 `FAVORITES`（`favorites-view.tsx:47`）；存储条假容量（demo 分支 :64-67） | `favorite.one/update` 页面未接；真实存储用量（静态文案 :329） | `favorites/favorites-real.tsx:60-329`；`favorites/favorites-api.ts:69-100` |
| 朋友圈 | `MomentsReal` | `moment.feed/publish/like/unlike/comment`（moments-api :87-123），乐观回滚 | demo 读 `MOMENTS`（`moments-view.tsx:179`） | 通知中心铃铛禁用（:161-170）；图片动态发布（media_ids 恒空）；cursor 分页 UI | `moments/moments-real.tsx:35-412`；`moments/moments-api.ts:86-123` |
| 发现 | `RealMenu` / `DiscoverSettingsModal` | `discover.services`（menu :55） | `DiscoverSettingsModal` 真实态也渲染但纯本地、按钮 no-op（settings-modal :64/:76/:83/:109） | 短视频/游戏/搜索（menu :38-42）；发现设置写 `preferences.set` 未接 | `discover/menu.tsx:38-148`；`discover/settings-modal.tsx:9-115`；`discover/discover-api.ts:35-50` |
| 小程序 | `MiniAppsReal` | `mini.list`（miniapps :136） | demo 读 `MINI_APPS`（`miniapps.tsx:59-63`） | `mini.install` 桥无，按钮禁用+NotImplemented（:169,:185-215） | `miniapps.tsx:123-219`；`discover/discover-api.ts:53-70`；桥 `mini.inc:14` |
| 公众号文章 | `ArticlesListColumn` / `ArticlesContent` | 无（桥无 articles/publishers） | demo 读 `ARTICLES`（`articles.tsx:35-60,152-173`） | 整域未实现：列表列+内容页均占位（:29,:146） | `articles.tsx:15-150`；桥 `dispatch.inc:387` |
| 登录 | `RealLoginContent` / `useQrLogin` / `PasswordForm` / `LockScreen` | `identity.session.restore/login`、`qr_login.create/poll/cancel`、`security.lock/unlock` | `DemoLoginContent` 手机三态（`login.tsx:342`） | 手机端确认/提醒/成功仅演示稿；`identity.session.logout` 无页面入口 | `login/real-login.tsx:225-261`；`login/use-qr-login.ts:36-270`；`login/password-form.tsx:40`；`login/lock-screen.tsx:17-80` |
| 浮层 | `FloatingWindowReal` / `NotificationLayer` | 悬浮窗 `conversation.list/select`（overlays :328/:424） | 通知层本地卡片 + mac `hostNotify` 演示文案（:42,:102） | `platform.notification.show` 未接；全局 ImagePreview 占位（:110） | `overlays.tsx:32-142,321-424` |
| macOS 壳 | `MacIntegration` / `context-menu` | 右键菜单仅"复制文本/保存文件"等宿主本地能力 | 会话/联系人/收藏/消息写操作全部 demo toast（context-menu :77-116） | 右键菜单写操作未接 core；Dock badge 用 fixture（integration :44）；通知点击硬跳 `/chats/c1`（:64） | `macos/context-menu.tsx:77-158`；`macos/integration.tsx:37-77` |

---

## 2. 写操作清单（action_id → 幂等键 → 失败 UI → "无假成功"保证）

> 幂等键生成：`stableIdempotencyKey(actionId, body)`（`win/service/errors.ts:157-162`，清洗后截断 180 字符）；
> core-client 透传 `idempotency_key`（契约 §2.1）。下表"失败 UI"均为代码实际行为。

| 写操作 | action_id | 幂等键（service 实际） | 失败时 UI 行为 | "无假成功"保证（代码位置） |
|---|---|---|---|---|
| 密码登录 | `identity.session.login` | `identity.session.login:${username}`（`app-service.ts:593`） | 密码框内联 `ServiceError`，不跳转（`password-form.tsx:40` catch） | service `await client.call` 成功才写 `auth.account`（`app-service.ts:590-607`）；页面 catch 不做成功态 |
| 扫码创建 | `identity.qr_login.create` | `identity.qr_login.create:start`（`:613`） | 二维码区错误态 + 重试（`use-qr-login.ts:204` catch → setError） | 成功才 setQr（`:617-624`）；失败不渲染假二维码 |
| 扫码取消 | `identity.qr_login.cancel` | `identity.qr_login.cancel:${challengeId|active}`（`:656`） | 失败 toast/错误态，challenge 保留（`use-qr-login.ts:241`） | service 成功后才 `beginSessionBoundary` 清本地（`:659-663`） |
| 锁定 | `security.lock` | 无（service 未生成） | 快捷键 catch 仅记录，不阻断（`main.tsx:79-81`）；锁状态由事件/restore 投影 | 桥成功才返回 locked（`app-service.ts:666-671`）；闸门只认 `phase=locked`（`main.tsx:59-63,171`） |
| 解锁 | `security.unlock` | 无 | 锁屏内联错误、密码保留、不跳转（`lock-screen.tsx:35-44,74-80`） | `await unlock` 成功后宿主闸门才切 `authenticated`（`main.tsx:59-63`） |
| 置顶/取消置顶 | `messaging.conversation.pin` | `messaging.conversation.pin:${convId}:${value}`（`:755`） | toast 真实 code，行内 pinned 回滚（`conversation-actions.ts:27-29`） | service 先存快照、成功才提交、失败 `setConversations(prev)` 回滚（`app-service.ts:754-763`） |
| 免打扰/取消 | `messaging.conversation.mute` | `messaging.conversation.mute:${convId}:${value}`（`:771`） | toast + muted 回滚（`conversation-actions.ts:41-43`） | 乐观更新后 await，失败回滚（`app-service.ts:768-779`） |
| 全部已读 | `messaging.conversation.read_all` | `messaging.conversation.read_all:all`（`:786`） | toast + 列表/未读精确回滚（`conversation-actions.ts:53-55`） | 保存 `prevItems/prevUnread`，失败整体还原（`app-service.ts:784-801`） |
| 草稿保存 | `messaging.draft.save` | `messaging.draft.save:${convId}:${text}`（`:815`） | toast 失败且**不清空输入**（`conversation-draft.ts:83-85`） | 文本框为唯一数据源，service 失败不回写本地；无"已保存"假态 |
| 发起会话 | `messaging.conversation.ensure` | 无（`app-service.ts:832` 直调） | toast 错误，不跳转（`contacts-real.tsx:443-446`） | 成功返回 conv_id 后才 `go(/chats/:id)`（`:444`） |
| 发送文本 | `messaging.send` | `messaging.send:${convId}:${clientMsgId}`（`:890`） | 消息保留 FAILED + 重试入口；toast 错误（`composer.tsx:157-159`）；**失败不清空输入**（`:156` 仅成功 setText("")） | 乐观 PENDING，`executeSend` 成功置 SENT/LOCAL_QUEUED、失败置 FAILED（`app-service.ts:891,925-938`）；FAILED 不被当作已发送 |
| 发送图片/文件 | `media.upload.begin/part/complete` + `messaging.send` | send key 同文本 | 上传失败：附件 chip 报错、**不调用 send**（`composer.tsx:183-198`）；send 失败落 FAILED | 先完成上传拿 `media_id`（`media-api.ts:50-90`），再 send；任一步失败无假消息 |
| 失败重试 | `messaging.send`（复用）/ `messaging.retry` | **复用原 `idempotency_key`**（`app-service.ts:951`）；retryServer 用 `messaging.retry:${msgId}`（`:962`） | toast 错误，消息保持 FAILED（`messages.tsx:323-325`） | 重试前把 FAILED→PENDING，成功才 SENT（`app-service.ts:944-957`）；幂等键复用避免重复落库 |
| 撤回 | `messaging.recall` | `messaging.recall:${convId}:${msgId}`（`:969`） | toast 错误，**消息状态不变**（`messages.tsx:338-340`） | service `await client.call` 成功后才置 RECALLED（`app-service.ts:966-980`），失败无本地改写 |
| 已读上报 | `messaging.read` | `messaging.read:${convId}`（`:997`） | 1s 节流；失败 1.2s 静默重试一次，仍失败放弃（`messages.tsx:175-184`） | 不本地伪造 unread=0；未读徽标以服务端投影为准（`shell.tsx:92`） |
| 发起好友请求 | `relations.request.send` | `relations.request.send:${userId}`（`:1070`） | toast 错误，不乐观插入列表（`contacts-real.tsx:105-111`） | 成功才刷新 `incomingRequests`/contacts（`app-service.ts:1067-1072`） |
| 接受请求 | `relations.request.accept` | `relations.request.accept:${requestId}`（`:1077`） | toast 错误，请求卡片保留（`contacts-real.tsx:70-74`） | service 成功后才从 requests 移除（`app-service.ts:1074-1079`） |
| 拒绝请求 | `relations.request.decline` | `relations.request.decline:${requestId}`（`:1085`） | toast 错误，卡片保留（`contacts-real.tsx:83-86`） | 成功后才移除（`app-service.ts:1082-1087`） |
| 拉黑 | `relations.block` | `relations.block:${userId}`（`:1094`） | toast 错误，详情/列表不变（`contacts-real.tsx:454-461`） | **显式 `blocked:true`**（`app-service.ts:1097`；桥 `relations.inc:120-124` 缺省 false 会走成取消拉黑）；成功才标记（`:1101-1104`） |
| 偏好设置 | `preferences.set` | `preferences.set:${sortedKv}`（`:1133`） | 控件随快照回滚 + toast"已回滚"（`settings-real.tsx:40-41`） | service 保存 `prev` 快照，失败 `setPreferences(prev)`（`app-service.ts:1130-1141`）；主题同理（`theme.tsx:123-128`） |
| 服务器配置 | `app.server.config.set` | `app.server.config.set:${baseUrl}`（`:1166`） | InlineError，本地 baseUrl 不更新（`settings-real.tsx:367-372`） | 成功才写 `serverConfig` 并提示重连（`app-service.ts:1163-1171`；`settings-real.tsx:369`） |
| 收藏新增 | `favorite.add` | `favorite.add:${title}:${content}`（`favorites-api.ts:98`） | InlineError，弹窗不关闭、不追加（`favorites-real.tsx:266-274`） | 成功返回 item 才 `setItems(prev=>[item,...])`（`favorites-real.tsx:270-273`） |
| 收藏删除 | `favorite.remove` | `favorite.remove:${id}`（`favorites-api.ts:80`） | 乐观移除失败时回滚 + toast（`favorites-real.tsx:87-95,206`） | 先存 `prev`，catch 中 `setItems(prev)` 还原（`:95`） |
| 朋友圈发布 | `moment.publish` | `moment.publish:${text}`（`moments-api.ts:96`） | InlineError，编辑框保留、不追加（`moments-real.tsx:135-141`） | 成功返回 moment 才 prepend（`moments-real.tsx:128-133`） |
| 点赞/取消点赞 | `moment.like` / `moment.unlike` | `moment.like:${momentId}` / `moment.unlike:${momentId}`（`moments-api.ts:104,112`） | 乐观翻转失败回滚 + toast（`moments-real.tsx:87-90,247`） | 保存 `prev`，catch 还原 `liked/like_count`（`moments-real.tsx:73-90`） |
| 朋友圈评论 | `moment.comment` | `moment.comment:${momentId}:${text}`（`moments-api.ts:120`） | 乐观追加失败回滚 + toast（`moments-real.tsx:104-107,262`） | 保存 `prev`，catch 移除临时评论（`:105`） |
| 小程序安装 | 无 action（桥无 `mini.install`） | — | 按钮 `aria-disabled`，点击弹 NotImplemented（`miniapps.tsx:185-205,211-215`） | **不发任何请求**；`discover-api.ts:7` 注释明确刻意不提供 install |

**"无假成功"总机制（四层）**

1. **service 层**：所有写操作 `await client.call(...)` 成功后才改内存快照；失败抛 `ServiceError` 并执行回滚（pin/mute/readAll/preferences/favorite/moment 乐观更新均有 prev 还原，见上表）；消息发送失败落 `FAILED` 而非 `SENT`（`app-service.ts:929,938`）；撤回/拉黑/接受/拒绝均为成功后才改态（`app-service.ts:971,1101,1079,1087`）。
2. **页面层**：catch 后只做 toast / InlineError / 保留 FAILED 重试；不清空输入、不关闭弹窗、不乐观追加（`composer.tsx:156-159`、`favorites-real.tsx:266-274`、`moments-real.tsx:135-141`、`contacts-real.tsx:74,86,111,461`）。
3. **幂等层**：写操作带稳定幂等键（`errors.ts:157-162`），消息重试复用原键（`app-service.ts:951`），core-client 透传（契约 §2.1）。
4. **演示隔离层**：`isDemoMode()` 下页面只渲染 fixture，不发真实请求（`demo.ts:20` 铁律；`main.tsx:31,51,56,73` 早退；`settings.tsx:422`、`use-preferences.ts:12` 早退）；未实现能力用 `NotImplemented`/禁用态（`discover/secondary-ui.tsx:16-52`），不回退假数据。

---

## 3. 未实现清单（能力 → 原因分类 → 页面表现 → 证据）

原因分类：**A 桥无 action**；**B 桥有但 service 未封装/页面未接**；**C 本轮范围外/仅最小闭环**；**D 页面未接（service 已封装）**。

| 能力 | 分类 | 页面表现 | 证据 |
|---|---|---|---|
| 小程序安装 `mini.install` | A 桥无 | 安装按钮禁用 + NotImplemented 弹窗（"当前版本未实现"） | `miniapps.tsx:169,185-215`；桥 `mini.inc:14` |
| 公众号/文章域 `articles`/`publishers` | A 桥无 | `/discover/articles` 列表列与内容页均占位，头部按钮禁用 | `articles.tsx:29,146`；桥 `dispatch.inc:387` |
| 群成员添加 `relations.group.member.add` | A 桥无 | 成员栏底部按钮 toast"添加成员暂未实现（桥无 relations.group.member.add）" | `chat/members.tsx:226`；桥 `relations.inc:270`（仅 members/kick/settings） |
| 存储位置迁移 `storage.location.set` | A 桥无 | 设置项 UnavailableButton，文案"桥无存储位置迁移 action" | `settings-real.tsx:440` |
| 开机自启 `platform.autostart.set` | A 桥返回 NOT_IMPLEMENTED | UnavailableNote/Button，文案明示桥未实现 | `settings-real.tsx:446-448` |
| 音视频通话 `call.*`/`video.*` | C 本轮范围外 | 通讯录详情 toast"当前版本未实现"；聊天头部语音按钮 demo toast | `contacts-real.tsx:486`；`chat.tsx:133` |
| 短视频/游戏/视频号 | C 本轮范围外 | 发现菜单禁用 + 未实现标签，点击 NotImplemented | `discover/menu.tsx:38-42,90-96,141-145` |
| 表情/截图/语音输入/按住说话 | C 本轮范围外 | 真实态 toast"暂未接入"；演示态"演示态" | `chat/composer.tsx:250,268,273,276,283` |
| 群公告/群备注/群二维码/群设置写 | C 本轮范围外 | 成员栏 toast 占位；`GroupSettingsModal` 纯本地 state+demo toast | `chat/members.tsx:257,262,267,273`；`chat/group-settings.tsx:70,106,123` |
| 朋友圈图片动态 | C 仅文字闭环 | 发布恒传 `media_ids:[]`，无图片选择入口 | `moments/moments-api.ts:95`；`moments-real.tsx:171-222` |
| 附件视频/语音/断点续传 | C 最小闭环 | 仅图片/文件分片上传（512KiB），无取消/续传 UI | `chat/media-api.ts:30,43-95`；`composer.tsx:184-193` |
| 星标朋友写 `relations.star.set` | B 桥有（`dispatch.inc:282`）但 service 未封装、页面仅过滤 | "星标朋友"切换 `starOnly` 过滤，无星标写入口 | `contacts-real.tsx:196,203,300-309`；`app-service.ts` 无 star 方法 |
| 联系人资料/备注/共同群 `relations.profile/note.set/common_groups` | B service 未封装 | 详情只读；备注显示"未设置（桌面 service 暂未返回备注字段）"，无编辑 | `contacts-real.tsx:513-514`；`shell/core-contract.ts:231-235`（仅常量） |
| 全局快捷键注册 `platform.shortcut.register` | B 页面零调用 | 键位仅 `preferences.set` 持久化；发送键固定只读，不注册系统热键 | `settings-real.tsx:210-241`；全 win grep 无 register 调用 |
| 系统桌面通知 `platform.notification.show` | B 页面零调用 | `NotificationLayer` 为本地演示卡片；mac 仅 hostNotify 演示文案 | `overlays.tsx:32-42,102` |
| 存储状态/清缓存 `storage.status/cache.clear` | B service 未封装 | UnavailableNote/Button，不展示虚构容量 | `settings-real.tsx:437-439` |
| 检查更新 `app.info`/更新 action | B 页面未接 | About tab UnavailableButton"应用内更新检查未接入" | `settings-real.tsx:581` |
| 收藏详情/更新 `favorite.one/update` | B 桥有 `favorite.one`（`dispatch.inc:405`）但页面未接 | 列表点击仅本地展开/提示，无详情拉取；无编辑 | `favorites/favorites-api.ts:13,69-100`（无 one/update） |
| 发现搜索 `search.query` | B 页面未接 | 搜索入口禁用并提示未实现 | `discover/menu.tsx:41` |
| 退出登录 `identity.session.logout` | D service 已封装（`app-service.ts:688`） | 设置账号 tab 无退出按钮；发现设置弹窗退出按钮 no-op | `settings-real.tsx:410-425`；`discover/settings-modal.tsx:64` |
| 转发 `messaging.forward` | D service 已封装（`:982`） | 消息菜单无转发入口；mac 右键菜单转发为 demo toast | `chat/messages.tsx`（无调用）；`macos/context-menu.tsx:113` |
| 草稿清除 `messaging.draft.clear` | D service 已封装（`:820`） | 发送成功后未清服务端草稿（仅清空输入框） | `composer.tsx:155-156` |
| 会话列表过滤 `conversation.setFilter` | D service 已封装（`:732`） | 列表无 all/unread/groups 过滤控件 | `conversation-list.tsx:79-159` |
| 服务端重试 `message.retryServer` | D service 已封装（`:959`） | 页面重试走本地 `retrySend`（复用 key），未调 retryServer | `messages.tsx:323` |
| 新建聊天 `conversation.ensure/new_chat` 入口 | D 按钮无动作/事件无监听 | 列表头加号 `onClick={() => undefined}`；`wx:new-chat` 仅 main.tsx 广播 | `conversation-list.tsx:72`；`main.tsx:125` |
| 朋友圈通知中心 | C 范围外 | 铃铛按钮 disabled + title 提示 | `moments-real.tsx:161-170` |
| 收藏存储用量 | B 无 storage 读取 | 真实态静态文案"收藏内容保存在服务端" | `favorites-real.tsx:328-329` |
| 发现设置弹窗写偏好 | D 弹窗纯本地 | 真实态也渲染，但退出/管理/更改/清空均 no-op，未接 `preferences.set` | `discover/settings-modal.tsx:9-14,64,76,83,109` |
| 群设置弹窗写偏好/群设置 | D 弹窗纯本地 | 开关仅本地 state，操作 toast"演示态" | `chat/group-settings.tsx:16-21,70,106,123` |
| 聊天头部语音/设置/群公告按钮 | D 无条件 demo toast | 真实态点击仍弹"演示态"toast，不调 action | `chat.tsx:133,141,151` |
| macOS 右键菜单写操作 | C 仍 demo | 会话置顶/免打扰、联系人星标、收藏取消、消息引用/转发/撤回均 demo toast | `macos/context-menu.tsx:77-116` |
| Rail 头像 | D 未接 `auth.account` | 硬编码 `<Avatar name="Bear">`；未读徽标已真实 | `shell.tsx:88,92` |
| macOS Dock badge / 通知点击跳转 | C 宿主演示数据 | badge 用 fixture `CHATS` 求和；通知点击硬跳 `/chats/c1` | `macos/integration.tsx:44,62-65` |
| 聊天页群判定 | D 硬编码 fixture id | `isGroup` 仅认 `c7/c3`（`chat.tsx:24`），真实群 id 不触发群头部 | `chat.tsx:24,113-156` |

---

## 4. 已知限制

1. **真机截图 TCC 缺口 / 截图台无真服务端**：演示开关为 `?demo=1` / `window.__WXLIKE_DEMO=1` / localStorage（`win/demo.ts:27-37`），`?demo=1` 截图只覆盖 fixture 预览；真实态在无服务端时呈现列表错误态/空态是**预期行为**（`conversation-list.tsx:96-115`；`discover/secondary-ui.tsx:72-122`），截图门禁不得把"无服务端错误态"误判为回归。
2. **浏览器无 Tauri 时真实态为错误态（预期）**：`selectCore()` 失败后 core-client 抛 `ServiceError`，页面渲染错误态 + 重试（如 `conversation-list.tsx:96-107`、`settings-real.tsx:75-82`），**不回退 fixture**；这是 Wave 1 明确的"真实态优先"策略。
3. **附件仅最小闭环**：512KiB 分片上传（`media-api.ts:30`）+ 图片/文件发送（`composer.tsx:184-193`）；无视频/语音消息、无分片断点续传与取消 UI（`media.upload.cancel` 未接）；历史大图走 `media.blob.get` 只读查看（`image-preview.tsx:83`）。
4. **右键菜单仍 demo**：Windows/Web 列表内行菜单已接 pin/mute（`conversation-list.tsx:135-156`）；macOS 委托菜单的写操作仍是 demo toast（`macos/context-menu.tsx:77-116`），宿主安装点 `macos/integration.tsx:37`。
5. **群成员添加未实现**：成员列表已接 `relations.group.members`（typed CoreClient，`members.tsx:149`），添加/群公告/备注/二维码/群设置均为占位（`members.tsx:226,257-273`；`group-settings.tsx`）。
6. **登录/会话遗留**：`identity.session.logout` 无页面入口；`messaging.draft.clear`、`messaging.forward`、`conversation.setFilter`、`message.retryServer` service 已封装但页面未接；列表头"新建聊天"按钮 no-op，`wx:new-chat` 事件无监听者（`main.tsx:125`）。
7. **设置遗留**：全局快捷键注册、系统通知、存储状态/清缓存/改位置、开机自启、检查更新、编辑资料均未接（见第 3 节）；快捷键键位与通知开关仅 `preferences.set` 持久化。
8. **二级页遗留**：朋友圈仅文字发布、通知中心禁用；收藏无详情/更新与真实容量；小程序安装、公众号文章整域未实现；发现设置弹窗与群设置弹窗在真实态仍为本地占位。
9. **macOS 宿主演示数据**：Dock badge 取 fixture `CHATS`（`macos/integration.tsx:44`），通知点击硬跳 `/chats/c1`（`:64`）；`NotificationLayer` 的 mac 通知为演示文案（`overlays.tsx:42,102`）。
10. **草稿生命周期为 DOM 事件委托桥接**：`shell/conversation-draft.ts:9-14` 注释说明在 Composer 支持 draft props 前，用 `wx:draft-save`/`wx:draft-get` 自定义事件 + 隐藏 textarea 桥接，属过渡实现。
11. **群成员直调 typed CoreClient**：`members.tsx:149` 经 `getWinCoreClient()` 直调 `relations.group.members`（任务允许的两种真实路径之一），但未走 domain service；后续应补 `service.group` 域并收敛。
12. **壳层残留演示 props**：`chat.tsx` 仍向子组件传 fixture `msgs` 与本地 `onSend`（`chat.tsx:100,159,161-169`），真实态由 `MessageList`/`Composer` 子组件自分流忽略；后续清理时需同步删 props。

---

## 5. 与 Wave 0 报告/旧矩阵不符之处（以代码为准）

> 以下逐条列出旧矩阵（`docs/win-action-matrix.md` Wave 0 版）或主控转述中与代码不一致处；结论均以本次核对代码为准。

1. **"退出登录已接 `identity.session.logout`（设置账号 tab）"——不符**。service 有封装（`app-service.ts:688`），但 `win/pages/**` 零调用；`AccountPaneReal` 无退出按钮（`settings-real.tsx:410-425`），发现设置弹窗退出按钮 no-op（`discover/settings-modal.tsx:64`）。**结论：未实现（页面未接）**。
2. **"TitleBar 锁按钮接 `security.lock`"——不符**。`shell.tsx:13-70` TitleBar 只有窗口控制，无锁按钮；实际锁屏入口为快捷键（`main.tsx:79`）与 `?state=lock` 路由兜底（`real-login.tsx:247`）。**结论：锁能力真实，但无 TitleBar 按钮**。
3. **"Rail 头像/未读接 service"——部分不符**。未读徽标真实（`shell.tsx:92` 取 `conv.unreadTotal`）；头像仍硬编码 `Avatar name="Bear"`（`shell.tsx:88`），未接 `auth.account`。
4. **"列表过滤 all/unread/groups（ListColumn）真实"——不符**。service 有 `setFilter`（`app-service.ts:732`），但页面无过滤控件、无调用。**结论：未实现（页面未接）**。
5. **"草稿清除（发送成功后）`messaging.draft.clear` 真实"——不符**。service 有方法（`app-service.ts:820`），页面零调用；发送成功仅清空输入框（`composer.tsx:156`）。**结论：未实现（页面未接）**。
6. **"转发（消息菜单→选目标）`messaging.forward` 真实"——不符**。service 有方法（`app-service.ts:982`），无页面入口；macOS 右键菜单转发仍是 demo toast（`context-menu.tsx:113`）。**结论：未实现（页面未接）**。
7. **"星标朋友 `relations.star.set` 真实（待补）"——不符**。`app-service.ts` 无 star 写方法；真实态"星标朋友"仅做 `star=true` 过滤（`contacts-real.tsx:203,300-309`）。桥侧虽有 `relations.star.set` 分支（`dispatch.inc:282`），但未接。**结论：未实现（写）**。
8. **"联系人资料/备注/共同群 `profile/note.set/common_groups` 真实（待补）"——不符**。service 未封装，详情页备注只读并明示未返回（`contacts-real.tsx:513-514`）。**结论：未实现**。
9. **"快捷键 `platform.shortcut.register` Wave 1 接"——不符**。全 `win/` 无 register 调用；仅键位经 `preferences.set` 持久化（`settings-real.tsx:210-224`），发送键只读（`:240`）。**结论：全局注册未实现**。
10. **"通知浮层接 `platform.notification.show`"——不符**。页面零调用；`NotificationLayer` 是本地演示卡片，mac 仅 `hostNotify` 演示文案（`overlays.tsx:42,102`）。**结论：演示（真实态未接系统通知）**。
11. **"`storage.status`/`cache.clear`/`app.info` 真实（待补）"——不符**。页面为显式禁用/未接入提示（`settings-real.tsx:437-439,581`），service 无方法。**结论：未实现**。
12. **"开机自启 `platform.autostart.set` 待核实"——已核实**：桥返回 NOT_IMPLEMENTED，页面禁用说明（`settings-real.tsx:446-448`）。**结论：未实现**。
13. **"收藏 `favorite.one/update` 真实（待补）"——不符**。仅 `favorite.list/add/remove` 接真；`favorite.one` 桥有分支（`dispatch.inc:405`）但无页面调用，`favorite.update` 无实现。**结论：未实现**。
14. **"朋友圈 `moment.feed` cursor 分页"——不符**。页面仅 `limit=20` 首屏（`moments-api.ts:86-87`），无 cursor/加载更多 UI。
15. **"待发图片预览 `ImagePreviewLayer` 走 `media.upload.*`+send"——表述不符**。上传发生在 Composer（`composer.tsx:184-193`）；`ImagePreviewLayer` 真实态是历史消息 `media.blob.get` 只读查看（`image-preview.tsx:66-97`）；`overlays.tsx:110` 的全局 ImagePreview 仍是占位。
16. **"群设置弹窗接 `relations.group.settings.set`/`preferences.set`"——不符**。`GroupSettingsModal` 纯本地 state + demo toast（`group-settings.tsx:16-21,70,106,123`），未调任何 action。**结论：演示**。
17. **"发现设置弹窗接 `preferences.set`"——不符**。`DiscoverSettingsModal` 纯本地 state，退出/管理/更改/清空均 no-op（`discover/settings-modal.tsx:64,76,83,109`），且真实态也渲染。**结论：演示（真实态仍为本地占位）**。
18. **"新建会话→`conversation.ensure/new_chat`"——部分不符**。列表头加号 no-op（`conversation-list.tsx:72`）；`wx:new-chat` 仅 `main.tsx:125` 广播、无监听；`conversation.ensure` 实际只用于通讯录详情"发消息"（`contacts-real.tsx:443`）。
19. **"悬浮窗 `conversation.list` 真实"——属实**。`FloatingWindowReal` 调 `conversation.list` 与 `conversation.select`（`overlays.tsx:328,424`）。
20. **"群成员 `relations.group.members` 真实"——属实但路径特殊**。页面经 typed `getWinCoreClient()` 直调（`members.tsx:149`），属任务认可的两种真实路径之一；未走 domain service，已在限制 11 登记。
21. **"扫码轮询 `identity.qr_login.poll` 桥已实现、ACTIONS 待补"——已核实**。桥在 `domains/identity.inc:714`；`shell/core-contract.ts` ACTIONS 常量仍缺，service 用字面量（`app-service.ts:28`），待补常量。
22. **"聊天页头部语音/设置/群公告按钮已接"——不符**。三者为无条件 demo toast（`chat.tsx:133,141,151`），真实态也不调 action。**结论：演示**。

---

## 6. 证据索引（关键符号速查）

- 宿主：`win/main.tsx`（`useEventStream` :28、`useAuthGate` :44、`useLockShortcut` :70、`useMacMenu` :110、`Shell` :152）；`win/demo.ts`（`isDemoMode` :57）。
- service：`win/service/app-service.ts`（auth :563-695、conversation :700-845、message :850-1023、contact :1027-1104、settings :1109-1171、events :1176）；`win/service/errors.ts:157`（`stableIdempotencyKey`）；`win/service/index.ts`（barrel）。
- 桥：`ui/src-tauri/src/core_bridge/dispatch.inc`（messaging :205-221、media :262、relations :278-285、moment/favorite :395-407、discover/mini :462/:483、articles 阻塞 :387）；`domains/identity.inc:714`（qr poll）；`relations.inc:104,120-124,270`；`media.inc:1,284`；`mini.inc:14`。
