# win 桌面壳 真实链路 / 演示态 / 未实现清单（Wave 1，r2/docs2 第二轮重盘版）

> **核对基准（2026-12-09 第二轮重盘）**：分支 `r2/docs2`，代码以 **`bd8ef27`** 为准
> （集成分支 `release/0.4.1-r2` 的合并提交，已含第一轮 `r2/docs` 两提交、前端真实化 `r2/web`
> 四提交与 0.4.1 版本 bump；第一轮基准 `f79cbe5`、更早 `1f7688f`/`d424a28` 均为历史基准）。
> 事实全部来自 `apps/desktop-web/src/win/**` 与 `ui/src-tauri/src/core_bridge/**` 代码；
> 证据列给"仓库相对路径:行号（符号）"。**代码与旧文档冲突时以 `bd8ef27` 代码为准。**
>
> **版本号说明**：本分支已统一 bump 到 **0.4.1**（`ui/src-tauri/tauri.conf.json:4`、
> `ui/src-tauri/tauri.macos.conf.json:4`、`apps/desktop-web/package.json:3` 及 lock 根版本），
> 第一轮"仓库内无 0.4.1、宿主仍 0.4.0 / package 0.1.0"的过期说明已删除；本文以提交
> `bd8ef27`（= 本分支 HEAD）为权威基准。
>
> **r2/web 已合入（第二轮最终结论，不再标"在途"）**：`macos/integration.tsx`、`pages/chat.tsx`、
> `pages/chat/group-settings.tsx`、`pages/overlays.tsx` 四处已按合并后最终代码核对，详见 §1 群/浮层/macOS 行、§3、§4。
>
> ---
>
> ## 0. 统计口径与可复跑计数（防止下次再漂）
>
> **统计单元（不混算）**：
> - **A 动作条目**：`docs/win-action-matrix.md` §一「Action 映射表」每个数据行 = 1 条"页面/交互 × action"判定（含本地 UI 行）。
> - **B 页面/组件条目**：`docs/win-action-matrix.md` §二「页面 × 真实/演示矩阵」每个数据行 = 1 个路由/组件判定。
> - **C 缺口条目**：本文 §3「未实现清单」每个数据行 = 1 条能力缺口。
>
> **三档判定口径**：
> - **真实**：`isDemoMode()===false` 时走 `win/service`（`svc.*` / `service.*`）或页面目录内 typed
>   `getWinCoreClient()`，且 action 在 `ui/src-tauri/src/core_bridge/**` 有注册；纯本地 UI
>   （选中态、字母索引、窗口控制、路由跳转、`import.meta.env` 构建常量）也计"真实"，证据列注明"本地 UI，无 core action"。
> - **演示**：仅 `isDemoMode()` 分支读 `win/data.ts` / `win/pages/**/fixtures.ts` 等 fixture；
>   **或真实态下仍只做本地 state/toast、不调任何桥 action**（证据列注明"真实态仍为本地占位"）。
> - **未实现**：桥无该 action；或桥/service 有但页面无调用入口；页面以禁用态 / 占位 / 显式提示呈现，不做假成功。
>
> **复跑命令**（在仓库根执行，按行内状态单元格正则计数，兼容幂等键模板里的 `|`）：
>
> ```bash
> python3 - <<'PY'
> import re
> STATUS=re.compile(r"\|\s*(真实|演示|未实现)\s*\|")
> def scan_status(path):  # 按 ## 标题分节，只数状态单元格；不会匹配本代码块自身
>     cur=None; res={}
>     for ln in open(path,encoding="utf-8"):
>         s=ln.strip()
>         if s.startswith("## "): cur=s; continue
>         if not s.startswith("|") or "---" in s or ("状态" in s and "证据" in s): continue
>         m=STATUS.search(s)
>         if m and cur:
>             r=res.setdefault(cur,{"真实":0,"演示":0,"未实现":0}); r[m.group(1)]+=1
>     return res
> def rows(path,key,skip):  # 数无状态列的表（§1 域 / §2 写操作 / §3 缺口）
>     cur=None; n=0
>     for ln in open(path,encoding="utf-8"):
>         s=ln.strip()
>         if s.startswith("## "): cur=s; continue
>         if cur and key in cur and s.startswith("|") and "---" not in s:
>             c=[x.strip() for x in s.strip("|").split("|")]
>             if c and c[0] not in skip: n+=1
>     return n
> for h,c in scan_status("docs/win-action-matrix.md").items():
>     if h.startswith("## 一") or h.startswith("## 二"):
>         print(h.split("（")[0], c, "合计", sum(c.values()))
> print("INV §1 域行:", rows("docs/win-real-demo-inventory.md","总表",{"域"}))
> print("INV §2 写操作行:", rows("docs/win-real-demo-inventory.md","写操作清单",{"写操作"}))
> print("INV §3 缺口行:", rows("docs/win-real-demo-inventory.md","未实现清单",{"能力"}))
> PY
> ```
>
> **第二轮重盘计数（`bd8ef27`，由上面命令实跑得到）**：A 动作 **74** 条（真实 **53** / 演示 **1** / 未实现 **20**）；
> B 页面 **50** 条（真实 **39** / 演示 **5** / 未实现 **6**）；C 缺口 **31** 条；§1 域总表 **16** 行；§2 写操作清单 **29** 行。
> **第一轮基准（`f79cbe5`，同一口径）**：A 73 条（52 / 1 / 20）；B 49 条（36 / 9 / 4）；C 32 条；§1 16、§2 28。
> **更早旧基准（`1f7688f`/`d424a28`）**：A 72 条（50 / 1 / 21）；B 49 条（36 / 9 / 4）；C 34 条；§2 27。
> 第二轮变化说明（口径不变）：
> - A +1（新增"群聊改名 `relations.group.settings.set`"真实行，52→53；演示/未实现不变）。
> - B 49→50：`NotificationLayer` 演示→**未实现**（真实态显式 `notification-empty` 空态）、`MacIntegration` 演示→**真实**（badge/通知点击/new_chat）、`GroupSettingsModal` 演示→**真实**（pin/mute/改名/成员）；原"聊天头部按钮"演示行拆为"语音通话（未实现）"+"聊天设置（真实）"两行（净 +1 行）。合计 39/5/6。
> - C 32→31：删除已修复的"macOS Dock badge/通知点击"缺口行；音视频、群公告、系统通知、`wx:new-chat`、群设置外观写、聊天头部等行按 r2/web 最终态改写（行数不变）。
> - §2 28→29（新增"群聊改名"写操作行）；§1 域总表 16 行不变。
> 第一轮变化（留档）：A +1（新增"列表头新建加号"本地导航行）且 logout 由未实现转真实；C −2（删除"退出登录无入口""聊天群判定硬编码"）；§2 27→28（新增"退出登录"行）。
>
> 本文只登记 `docs/**` 交付物与标记注释，未改 `src/win/**` 任何 `.ts/.tsx` 代码。

---

## 1. 总表：域 × 页面 × 真实链路 × 演示态 × 未实现项

| 域 | 页面/组件 | 真实链路（action / 调用点） | 演示态（`isDemoMode()` 或本地占位） | 未实现项 | 证据 |
|---|---|---|---|---|---|
| 宿主 | `main.tsx` 闸门/事件流/锁屏 | `identity.session.restore`（:52）、`startEvents`（:32）、`security.lock` 快捷键（:79）、`LockScreen` 覆盖（:171） | demo 不订阅事件、不 restore、不注册快捷键（:31,:51,:56,:73） | TitleBar 锁按钮不存在；`main.tsx:122-126` 旧 `new_chat` 分支仍 `go("/chats")` 并 `dispatchEvent("wx:new-chat")`，该 DOM 事件全 `src/win` 无监听者；mac 原生菜单新入口已在 `macos/integration.tsx:72-77,146-153` 经 `onMacMenu` 走 `/contacts`，与 `main.tsx` 的 `onHostEvent("mac:menu")` 监听者并存（Tauri `listen` 多订阅），属待收敛重复处理（见 §4#15） | `win/main.tsx:28-87,110-149,152-221`；`win/shell.tsx:13-70`；`conversation-list.tsx:52-58,72`；`macos/integration.tsx:69-77,146-153` |
| 会话列表 | `RealChatRows` / `RealChatsListHead` | `messaging.conversations.list`（`conversation-list.tsx:95`）、`conversation.pin/mute/read_all`（`conversation-actions.ts:26/:40/:52`）、250ms 防抖搜索（`:41-49`）；**新建聊天加号已接真：`onClick={() => go("/contacts")}`（`:72-79`），选人后由 `conversation.ensure` 建/取会话** | demo 读 `CHATS` fixture（`shell.tsx` 分流） | 列表过滤 all/unread/groups（service `setFilter` 仅接口/实现，无 UI 控件，`app-service.ts:458,1326`）；mac 原生菜单 `new_chat` 已由 `macos/integration.tsx:74` 跳 `/contacts`，但 `main.tsx:122-126` 旧分支仍广播无监听的 `wx:new-chat`（见 §3、§4#15） | `conversation-list.tsx:33-334`；`conversation-actions.ts:19-56`；`app-service.ts:458,1326`；`macos/integration.tsx:69-77` |
| 会话草稿 | `useConversationDraftLifecycle` | `messaging.draft.get/save`（:64/:83），切会话/离开/隐藏保存 | demo 不发请求（hook 内 `isDemoMode()` 早退） | `messaging.draft.clear` 已封装但发送成功后未调用 | `shell/conversation-draft.ts:34-89`；`app-service.ts:805,812,820`；`composer.tsx:155-156` |
| 消息流 | `RealMessageList` | `messaging.messages.page`（:235/:292）、`messaging.send`（composer :155）、`messaging.retry` 复用 key（:323）、`messaging.recall`（:338）、`messaging.read` 节流（:178）、`media.blob.get`（image-preview :83） | demo 读 props fixture（`messages.tsx:476`）；`Watermark` 静态 SVG（:483） | 转发（service 有、页面无入口）；表情/截图/语音/按住说话；消息菜单转发 | `chat/messages.tsx:164-204,206-470`；`chat/composer.tsx:135-200,250-283`；`app-service.ts:850-994` |
| 附件 | `RealComposer` 附件 + `ImagePreviewLayer` | `media.upload.begin/part/complete`（media-api :50/:70/:81，512KiB :30）→ `messaging.send`；历史大图 `media.blob.get` | demo 附件走本地假发送（`composer.tsx:89-107`） | 视频/语音消息、断点续传/取消 UI；`overlays.tsx:167` 全局 ImagePreview 占位 | `chat/media-api.ts:30,43-95`；`chat/image-preview.tsx:66-97`；`overlays.tsx:167` |
| 群 | `RealMembersPanel` / `GroupSettingsModal` | 群判定真实态取 `useConversation()` 的 `conv.kind === "group"`（`chat.tsx:118-120`），标题取 `conv.title`（`:120`）；成员面板真实态仅群聊可开（`chat.tsx:220`）；`relations.group.members`（typed CoreClient，`members.tsx:149-151`）。**`r2/web` 已合入 `GroupSettingsModal` 真实态**：置顶 `svc.conversation.setPinned`（`group-settings.tsx:82-93,290-295` → `app-service.ts:751-765`，桥 `messaging.conversation.pin`）、免打扰 `setMuted`（`:95-105,305-310` → `app-service.ts:767-781`，桥 `messaging.conversation.mute`）、群改名 typed `relations.group.settings.set`（`group-settings.tsx:107-138,313-352`，桥 `relations.inc:362`，带稳定幂等键）、"查看群成员"经 `onOpenMembers` 开右侧成员面板（`:359-375` → `chat.tsx:134-138,220-222`） | demo 分支保留本地 state+toast 基线（`group-settings.tsx:177-278`）；群公告条仅 demo 渲染（`chat.tsx:193-203`） | 群成员添加（`members.tsx:226`）；群公告/备注/二维码（`members.tsx:257/:262/:267/:273`）；群设置弹窗内外观/字体/语言/翻译/自动翻译/只读文件/搜索历史等无桥字段写控件**禁用并标注未实现**（`group-settings.tsx:24-25,379-492`）；账号/快捷键/通知/插件/关于等其余 nav tab 真实态为"当前版本未接入"占位（`:494-498`） | `chat.tsx:116-120,151-188,193-203,220-229`；`chat/group-settings.tsx:24-25,82-138,279-498`；`chat/members.tsx:133-295`；桥 `relations.inc:362` |
| 通讯录 | `RealContactsListBody` / `RealContactsDetail` | `relations.list`（:203/:320）、`requests.incoming`（:211）、`request.send/accept/decline`（:105/:70/:83）、`relations.block`（:454）、`conversation.ensure`（:443） | demo 读 `CONTACTS`/`REQUESTS`（`contacts.tsx:18`）；`ContactsWatermark` 静态（contacts-view :147） | 星标写（仅过滤）；资料/备注/共同群；通讯录管理/群聊/内容号；音视频通话 | `contacts/contacts-real.tsx:49-539`；`contacts.tsx:16-55`；`app-service.ts:1027-1104` |
| 设置 | `General/Shortcuts/Notify/Plugins/About/Account` 面板 | `preferences.get/set`（`use-preferences.ts:15/:21`；各面板 save）、`app.server.config.get/set`（`settings-real.tsx:345/:367`）、主题 `preferences.set`+回滚（`theme.tsx:123`）；**退出登录已接真：`AccountPaneReal.signOut()` → `service.auth.logout()`（`settings-real.tsx:418-431,455-457`；service `app-service.ts:688-695`）** | demo 面板为 fixture 开关（`settings.tsx` 分流） | 全局快捷键注册；系统通知；存储状态/清缓存/改位置；开机自启；检查更新；编辑资料。注意：发现页弹窗 `DiscoverSettingsModal` 的退出按钮仍 `onClick={() => undefined}`（`discover/settings-modal.tsx:64`），真实退出入口目前只有"设置→账号"tab | `settings/settings-real.tsx:32-617`；`settings/use-preferences.ts:10-34`；`theme.tsx:116-131`；`settings.tsx:412-429` |
| 收藏 | `FavoritesNavBody` / `RealFavoritesCategory` | `favorite.list`（favorites-api :70）、`favorite.add`（:88）、`favorite.remove`（:77，乐观回滚） | demo 读 `FAVORITES`（`favorites-view.tsx:47`）；存储条假容量（demo 分支 :64-67） | `favorite.one/update` 页面未接；真实存储用量（静态文案 :329） | `favorites/favorites-real.tsx:60-329`；`favorites/favorites-api.ts:69-100` |
| 朋友圈 | `MomentsReal` | `moment.feed/publish/like/unlike/comment`（moments-api :87-123），乐观回滚 | demo 读 `MOMENTS`（`moments-view.tsx:179`） | 通知中心铃铛禁用（:161-170）；图片动态发布（media_ids 恒空）；cursor 分页 UI | `moments/moments-real.tsx:35-412`；`moments/moments-api.ts:86-123` |
| 发现 | `RealMenu` / `DiscoverSettingsModal` | `discover.services`（menu :55） | `DiscoverSettingsModal` 真实态也渲染但纯本地、按钮 no-op（settings-modal :64/:76/:83/:109） | 短视频/游戏/搜索（menu :38-42）；发现设置写 `preferences.set` 未接 | `discover/menu.tsx:38-148`；`discover/settings-modal.tsx:9-115`；`discover/discover-api.ts:35-50` |
| 小程序 | `MiniAppsReal` | `mini.list`（miniapps :136） | demo 读 `MINI_APPS`（`miniapps.tsx:59-63`） | `mini.install` 桥无，按钮禁用+NotImplemented（:169,:185-215） | `miniapps.tsx:123-219`；`discover/discover-api.ts:53-70`；桥 `mini.inc:14` |
| 公众号文章 | `ArticlesListColumn` / `ArticlesContent` | 无（桥无 articles/publishers） | demo 读 `ARTICLES`（`articles.tsx:35-60,152-173`） | 整域未实现：列表列+内容页均占位（:29,:146） | `articles.tsx:15-150`；桥 `dispatch.inc:387` |
| 登录 | `RealLoginContent` / `useQrLogin` / `PasswordForm` / `LockScreen` | `identity.session.restore/login`、`qr_login.create/poll/cancel`、`security.lock/unlock`；退出登录 `identity.session.logout` 由"设置→账号"tab 触发（`settings-real.tsx:424`；登录页本身无退出按钮） | `DemoLoginContent` 手机三态（`login.tsx:342`） | 手机端确认/提醒/成功仅演示稿 | `login/real-login.tsx:225-379`；`login/use-qr-login.ts:36-295`；`login/password-form.tsx:40`；`login/lock-screen.tsx:17-100`；退出 `settings-real.tsx:418-458` |
| 浮层 | `FloatingWindowReal` / `NotificationLayer` | 悬浮窗 `conversation.list/select`（`overlays.tsx:385/:481`，`FloatingWindowReal` :378）；**通知层真实态显式渲染"通知中心当前版本未接入"空态（`data-testid="notification-empty"`，`:52-103`），不调 `hostNotify`、不伪造通知条目** | 仅演示态且 macOS 才 `hostNotify` 发演示通知（`:44`），demo 卡片保留 fixture（`:106-165`） | `platform.notification.show` 未接（真实态无系统通知数据源）；全局 `ImagePreview` 仍为占位导出（`:167`） | `overlays.tsx:32-165,167,195-197,378-481`；测试 `overlays.test.tsx:41,50` |
| macOS 壳 | `MacIntegration` / `context-menu` | **`r2/web` 已合入真实态**：Dock badge 真实态读 `conversation.unreadTotal`（`integration.tsx:94-101,106-120`，`hostSetBadge` `:119`）；通知点击经 `extractNotificationConvId` 按 payload 真实会话 id 跳 `/chats/:id`、取不到回 `/chats`（`:40-58,135-143`）；mac 菜单 `new_chat` 经 `macMenuRoute` 跳真实选人页 `/contacts`（`:69-77,146-153`）；右键菜单委托/滑动返回/拖拽为宿主本地能力 | demo 态 Dock badge 保留 `CHATS` fixture 求和（`demoFixtureUnread` `:80-82`、`selectDockUnread` `:85-87`）；会话/联系人/收藏/消息写操作右键菜单仍全部 demo toast（`context-menu.tsx:77-116`） | 右键菜单写操作未接 core；**原生菜单无法从 WebView 动态禁用 `new_chat`**（`mac_*` 命令仅 `mac_prefs/mac_set_appearance/mac_set_badge/mac_focus_window`，`integration.tsx:65-67`），当前前端把动作落到可用的 `/contacts`，宿主侧禁用需另补菜单桥；`main.tsx:110-149` 旧 `mac:menu` 监听者与本模块并存（见 §4#15） | `macos/integration.tsx:40-153,205-210`；`macos/context-menu.tsx:77-278` |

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
| 退出登录 | `identity.session.logout` | 无（service 未生成幂等键，`app-service.ts:688-696`） | 桥调用失败被吞掉但**始终** `beginSessionBoundary("logout")` 清五域/游标（`app-service.ts:689-695`），宿主闸门回 `#/login` | 页面 `await service.auth.logout()` 后 toast"已退出登录"（`settings-real.tsx:424-425`）；按钮 `disabled={signingOut || !account}`（`:455`），失败走 `catch` toast（`:426-428`），不做假成功 |
| 置顶/取消置顶 | `messaging.conversation.pin` | `messaging.conversation.pin:${convId}:${value}`（`:755`） | toast 真实 code，行内 pinned 回滚（`conversation-actions.ts:27-29`） | service 先存快照、成功才提交、失败 `setConversations(prev)` 回滚（`app-service.ts:754-763`）；群设置弹窗开关走同一 `svc.conversation.setPinned`（`group-settings.tsx:82-93,290-295`） |
| 免打扰/取消 | `messaging.conversation.mute` | `messaging.conversation.mute:${convId}:${value}`（`:771`） | toast + muted 回滚（`conversation-actions.ts:41-43`） | 乐观更新后 await，失败回滚（`app-service.ts:768-779`）；群设置弹窗开关走同一 `svc.conversation.setMuted`（`group-settings.tsx:95-105,305-310`） |
| 群聊改名 | `relations.group.settings.set` | `relations.group.settings.set:${chatId}:${name}`（`group-settings.tsx:124`，typed core client 按逻辑操作生成） | 内联 `renameError` + toast 真实 message，输入框保留（`group-settings.tsx:131-135,353-357`） | 成功才 toast"群名称已更新"并刷新会话列表投影（`:126-130`）；失败不改名、不做假成功；桥 `relations.inc:362`（`act_relations_group_settings_set`，参数 `{group_id,name}`） |
| 全部已读 | `messaging.conversation.read_all` | `messaging.conversation.read_all:all`（`:786`） | toast + 列表/未读精确回滚（`conversation-actions.ts:53-55`） | 保存 `prevItems/prevUnread`，失败整体还原（`app-service.ts:784-801`） |
| 草稿保存 | `messaging.draft.save` | `messaging.draft.save:${convId}:${text}`（`:815`） | toast 失败且**不清空输入**（`conversation-draft.ts:83-85`） | 文本框为唯一数据源，service 失败不回写本地；无"已保存"假态 |
| 发起会话 | `messaging.conversation.ensure` | 无（`app-service.ts:832` 直调） | toast 错误，不跳转（`contacts-real.tsx:443-446`） | 成功返回 conv_id 后才 `go(/chats/:id)`（`:444`） |
| 发送文本 | `messaging.send` | 前端 `messaging.send:${convId}:${clientMsgId}`（`app-service.ts:890`）；**Rust 桥另有进程内去重 token**（`messaging.inc:643-655`，优先 `idempotency_key` 否则 `client_msg_id`） | 消息保留 FAILED + 重试入口；toast 错误（`composer.tsx:157-159`）；**失败不清空输入**（`:156` 仅成功 setText("")） | 乐观 PENDING，`executeSend` 成功置 SENT/LOCAL_QUEUED、失败置 FAILED（`app-service.ts:891,925-938`）；FAILED 不被当作已发送。**桥进程内去重只缓存 `SERVER_ACCEPTED`/`LOCAL_QUEUED`，`Err`/未知形状 abort 不缓存**（`support_state.inc:143-144,326-364,427-466`，详见 §4#13） |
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
| 存储位置迁移 `storage.location.set` | A 桥无 | 设置项 UnavailableButton，文案"桥无存储位置迁移 action" | `settings-real.tsx:472` |
| 开机自启 `platform.autostart.set` | A 桥返回 NOT_IMPLEMENTED | UnavailableNote/Button，文案明示桥未实现 | `settings-real.tsx:476-482` |
| 音视频通话 `call.*`/`video.*` | C 本轮范围外 | 通讯录详情 toast"当前版本未实现"；聊天头部"语音通话"真实态**禁用**并 title"当前版本未接入"（`win/service` 未暴露任何 `call.*`） | `contacts-real.tsx:486`；`chat.tsx:161-169` |
| 短视频/游戏/视频号 | C 本轮范围外 | 发现菜单禁用 + 未实现标签，点击 NotImplemented | `discover/menu.tsx:38-42,90-96,141-145` |
| 表情/截图/语音输入/按住说话 | C 本轮范围外 | 真实态 toast"暂未接入"；演示态"演示态" | `chat/composer.tsx:250,268,273,276,283` |
| 群公告/群备注/群二维码 | C 本轮范围外 | 成员栏对应按钮 toast 占位；群公告条仅 demo 渲染、真实态隐藏（群设置核心写已接真，见下） | `chat/members.tsx:257,262,267,273`；`chat.tsx:193-203` |
| 朋友圈图片动态 | C 仅文字闭环 | 发布恒传 `media_ids:[]`，无图片选择入口 | `moments/moments-api.ts:95`；`moments-real.tsx:171-222` |
| 附件视频/语音/断点续传 | C 最小闭环 | 仅图片/文件分片上传（512KiB），无取消/续传 UI | `chat/media-api.ts:30,43-95`；`composer.tsx:184-193` |
| 星标朋友写 `relations.star.set` | B 桥有（`dispatch.inc:282`）但 service 未封装、页面仅过滤 | "星标朋友"切换 `starOnly` 过滤，无星标写入口 | `contacts-real.tsx:196,203,300-309`；`app-service.ts` 无 star 方法 |
| 联系人资料/备注/共同群 `relations.profile/note.set/common_groups` | B service 未封装 | 详情只读；备注显示"未设置（桌面 service 暂未返回备注字段）"，无编辑 | `contacts-real.tsx:513-514`；`shell/core-contract.ts:231-235`（仅常量） |
| 全局快捷键注册 `platform.shortcut.register` | B 页面零调用 | 键位仅 `preferences.set` 持久化；发送键固定只读，不注册系统热键 | `settings-real.tsx:210-241`；全 win grep 无 register 调用 |
| 系统桌面通知 `platform.notification.show` | B 页面零调用 | 真实态 `NotificationLayer` 显式渲染"通知中心当前版本未接入"空态（`data-testid="notification-empty"`），不调 `hostNotify`；仅 demo+mac 发演示通知 | `overlays.tsx:44,52-103`；测试 `overlays.test.tsx:41,50` |
| 存储状态/清缓存 `storage.status/cache.clear` | B service 未封装 | UnavailableNote/Button，不展示虚构容量 | `settings-real.tsx:468-474` |
| 检查更新 `app.info`/更新 action | B 页面未接 | About tab UnavailableButton"应用内更新检查未接入" | `settings-real.tsx:613` |
| 收藏详情/更新 `favorite.one/update` | B 桥有 `favorite.one`（`dispatch.inc:405`）但页面未接 | 列表点击仅本地展开/提示，无详情拉取；无编辑 | `favorites/favorites-api.ts:13,69-100`（无 one/update） |
| 发现搜索 `search.query` | B 页面未接 | 搜索入口禁用并提示未实现 | `discover/menu.tsx:41` |
| 转发 `messaging.forward` | D service 已封装（`app-service.ts:982`） | 消息菜单无转发入口；mac 右键菜单转发为 demo toast | `chat/messages.tsx`（无调用）；`macos/context-menu.tsx:113` |
| 草稿清除 `messaging.draft.clear` | D service 已封装（`:820`） | 发送成功后未清服务端草稿（仅清空输入框） | `composer.tsx:155-156` |
| 会话列表过滤 `conversation.setFilter` | D service 已封装（`app-service.ts:458,1326`） | 列表无 all/unread/groups 过滤控件 | `conversation-list.tsx:80-161` |
| 服务端重试 `message.retryServer` | D service 已封装（`:959`） | 页面重试走本地 `retrySend`（复用 key），未调 retryServer | `messages.tsx:323` |
| `main.tsx` 旧 `new_chat` 分支与 `wx:new-chat` 悬空广播 | D 重复处理 / 事件无监听者 | mac 原生菜单"新建聊天"已由 `macos/integration.tsx:72-77,146-153` 跳 `/contacts`（选人后 `conversation.ensure` 建会话）；但 `main.tsx:122-126` 仍订阅同一 `mac:menu` 通道并 `go("/chats")` + `dispatchEvent("wx:new-chat")`，该 DOM 事件全 `src/win` 无监听者；两个 `onHostEvent("mac:menu")` 监听者并存（Tauri `listen` 多订阅），需收敛删除旧分支（见 §4#15） | `main.tsx:110-149`；`macos/integration.tsx:69-77,146-153`；`conversation-list.tsx:72-79` |
| 朋友圈通知中心 | C 范围外 | 铃铛按钮 disabled + title 提示 | `moments-real.tsx:161-170` |
| 收藏存储用量 | B 无 storage 读取 | 真实态静态文案"收藏内容保存在服务端" | `favorites-real.tsx:328-329` |
| 发现设置弹窗写偏好 | D 弹窗纯本地 | 真实态也渲染，但退出/管理/更改/清空均 no-op，未接 `preferences.set` | `discover/settings-modal.tsx:9-14,64,76,83,109` |
| 群设置弹窗外观/字体/语言/翻译/只读文件/搜索历史写操作 | C 无桥字段 / 本轮范围外 | 真实态对应控件全部 `disabled` + title"当前版本未接入"，统一说明见 `UNIMPLEMENTED_NOTE`；置顶/免打扰/群改名/群成员已接真（移出本缺口） | `chat/group-settings.tsx:24-25,379-492` |
| 聊天头部"语音通话" | C 桥无 `call.*` | 真实态按钮 `disabled` + title"当前版本未接入"（`win/service` 未暴露任何 `call.*`）；"聊天设置"已打开真实 `GroupSettingsModal`（移出本缺口），群公告条仅 demo 渲染 | `chat.tsx:161-169,174-176,193-203` |
| macOS 右键菜单写操作 | C 仍 demo | 会话置顶/免打扰、联系人星标、收藏取消、消息引用/转发/撤回均 demo toast | `macos/context-menu.tsx:77-116` |
| Rail 头像 | D 未接 `auth.account` | 硬编码 `<Avatar name="Bear">`；未读徽标已真实 | `shell.tsx:88,92` |

---

## 4. 已知限制

1. **真机截图 TCC 缺口 / 截图台无真服务端**：演示开关为 `?demo=1` / `window.__WXLIKE_DEMO=1` / localStorage（`win/demo.ts:27-37`），`?demo=1` 截图只覆盖 fixture 预览；真实态在无服务端时呈现列表错误态/空态是**预期行为**（`conversation-list.tsx:96-115`；`discover/secondary-ui.tsx:72-122`），截图门禁不得把"无服务端错误态"误判为回归。
2. **浏览器无 Tauri 时真实态为错误态（预期）**：`selectCore()` 失败后 core-client 抛 `ServiceError`，页面渲染错误态 + 重试（如 `conversation-list.tsx:96-107`、`settings-real.tsx:75-82`），**不回退 fixture**；这是 Wave 1 明确的"真实态优先"策略。
3. **附件仅最小闭环**：512KiB 分片上传（`media-api.ts:30`）+ 图片/文件发送（`composer.tsx:184-193`）；无视频/语音消息、无分片断点续传与取消 UI（`media.upload.cancel` 未接）；历史大图走 `media.blob.get` 只读查看（`image-preview.tsx:83`）。
4. **右键菜单仍 demo**：Windows/Web 列表内行菜单已接 pin/mute（`conversation-list.tsx:135-156`）；macOS 委托菜单的写操作仍是 demo toast（`macos/context-menu.tsx:77-116`），宿主安装点 `macos/integration.tsx:110`（`installContextMenuDelegation`）。
5. **群成员添加/群公告/备注/二维码未实现**：成员列表已接 `relations.group.members`（typed CoreClient，`members.tsx:149-151`）；群设置弹窗的置顶/免打扰/群改名/查看群成员已接真（`group-settings.tsx:82-138,290-375`），但成员添加（`members.tsx:226`）、群公告/备注/二维码（`members.tsx:257-273`）仍为占位；群设置弹窗内外观/字体/语言等偏好写控件禁用（`group-settings.tsx:379-492`）。
6. **登录/会话遗留（bd8ef27 第二轮重盘）**：退出登录已接真（设置→账号 tab，`settings-real.tsx:418-431,455-457`）；列表头"新建聊天"加号已接真（跳 `/contacts`，`conversation-list.tsx:72-79`）；mac 原生菜单 `new_chat` 已由 `macos/integration.tsx:74` 跳 `/contacts`。仍未接：`messaging.draft.clear`、`messaging.forward`、`conversation.setFilter`、`message.retryServer` service 已封装但页面无调用；`main.tsx:122-126` 旧 `new_chat` 分支仍广播无监听的 `wx:new-chat` 且与 integration 监听者并存（见 §3、§4#15）。
7. **设置遗留**：全局快捷键注册、系统通知、存储状态/清缓存/改位置、开机自启、检查更新、编辑资料均未接（见第 3 节）；快捷键键位与通知开关仅 `preferences.set` 持久化。
8. **二级页遗留**：朋友圈仅文字发布、通知中心真实态为"未接入"空态；收藏无详情/更新与真实容量；小程序安装、公众号文章整域未实现；发现设置弹窗真实态仍为本地 no-op（`discover/settings-modal.tsx:64`）；群设置弹窗核心写（置顶/免打扰/改名/成员）已接真，仅外观/字体/语言等偏好写控件禁用。
9. **macOS 宿主已接真（r2/web 合入）**：Dock badge 真实态读 `conversation.unreadTotal`（`integration.tsx:94-101,119`，demo 仍 fixture 求和 `:80-87`）；通知点击按 payload 真实会话 id 跳转、取不到回列表（`:40-58,135-143`）；`NotificationLayer` 真实态为"通知中心当前版本未接入"空态（`overlays.tsx:52-103`），仅 demo+mac 保留 `hostNotify` 演示（`:44`）。残留：右键菜单写操作仍 demo（`context-menu.tsx:77-116`）、原生菜单不可动态禁用（见 §4#15）。
10. **草稿生命周期为 DOM 事件委托桥接**：`shell/conversation-draft.ts:9-14` 注释说明在 Composer 支持 draft props 前，用 `wx:draft-save`/`wx:draft-get` 自定义事件 + 隐藏 textarea 桥接，属过渡实现。
11. **群成员直调 typed CoreClient**：`members.tsx:149` 经 `getWinCoreClient()` 直调 `relations.group.members`（任务允许的两种真实路径之一），但未走 domain service；后续应补 `service.group` 域并收敛。
12. **壳层残留演示 props（bd8ef27 第二轮重盘）**：`chat.tsx` 仅在 demo 分支构造 `baseMsgs`（`chat.tsx:122`），真实态传 `undefined`，由 `MessageList` 自分流拉取（`chat.tsx:205`）；但 `Composer` 仍收到一个 demo 本地 `onSend`（`chat.tsx:207-215`，仅 `setExtra` + toast），真实态由 `Composer` 内部 `isDemoMode()` 分流忽略。后续清理需同步删该 demo `onSend` prop。
13. **发送幂等：Rust 桥客户端进程内去重已实现（第二轮修正第一轮"疑似不存在"误判）**：第一轮只看前端 TS 导致误判；去重实现在 **Rust 桥**，不在 `apps/desktop-web/src`。
    - 去重表 `ui/src-tauri/src/core_bridge/support_state.inc`：`SendDedupeCache`（`:202-208`）key=`(conv_id, token)`，token 优先 `idempotency_key`、否则 `client_msg_id`，皆无则直通（`messaging.inc:643-651`）；TTL `SEND_DEDUPE_TTL_MS = 10*60*1000`（`support_state.inc:580`）、CAP `SEND_DEDUPE_CAP = 1024`（`:578`，LRU 只淘汰已完成条目 `:438-453`）；同 key 并发用 `InFlight`+`Condvar` 合并，等待上限 `SEND_DEDUPE_WAIT_TIMEOUT_MS = 120_000`（`:582`、`:402-425`）；只缓存 `SERVER_ACCEPTED`/`LOCAL_QUEUED`，`Err`/未知形状 abort 不缓存（`:343-355,427-466`）。
    - 接入点 `messaging.inc:654-656`：`core.send_dedupe(dedupe_key.as_ref(), || message_send_once(...))`。
    - 证据测试 `ui/src-tauri/tests/win_shell_e2e.rs::idempotent_resend_of_send_produces_exactly_one_message`（`:908`，已去 `#[ignore]`，断言同 key 重发对端只收一条、消息页仅一条且 msg_id 与首次一致）；据本轮任务提供的 CI run `48255714533` 的 `desktop` job 实跑 **10 passed / 0 failed / 0 ignored**（同 run 27/27 job 全绿；本地门禁未重跑 Rust 测试）。
    - **剩余边界（不得夸大）**：① 这是**客户端进程内**去重，**服务端自身幂等未由本实现保证**——跨设备、或不同 token（不同 `client_msg_id`/`idempotency_key`）的重复发送不受客户端去重保护；② 另有在途分支把去重从进程内扩到**落盘持久化 + 进程间互斥**（同样改 `core_bridge`），当前口径为"**进程内已实现；落盘持久化同批合并，合并后需复核**"，**不得写成已持久化**。前端确定性键 + 失败重试复用（`app-service.ts:890,951,962`）仍保留，与桥去重互补。
14. **r2/web 四处已合入（第二轮最终态，不再标"在途"）**：`macos/integration.tsx`（Dock 角标/通知点击/new_chat 真实）、`pages/chat.tsx`（语音禁用、聊天设置开真实弹窗、无选中紧凑空态标题为中性"会话"）、`pages/chat/group-settings.tsx`（置顶/免打扰/改名/成员真实，外观等写控件禁用）、`pages/overlays.tsx`（通知真实空态 `notification-empty`）均已在 `bd8ef27` 合入；本文行号按该提交实读。
15. **macOS 菜单两处订阅并存 / 原生菜单不可动态禁用（仍未收敛）**：`main.tsx:110-149` 的 `useMacMenu` 与 `macos/integration.tsx:146-153` 的 `onMacMenu` 都订阅同一 `mac:menu` 通道（`platform.ts:86-93` 走 Tauri `listen`，多监听者并存）。`new_chat` 时 main.tsx 旧分支 `go("/chats")` 并广播无监听的 `wx:new-chat`（`main.tsx:122-126`），integration 新分支 `go("/contacts")`；最终路由受监听注册/触发顺序影响，需删除或收敛 main.tsx 旧分支。另：原生菜单项无法从 WebView 动态禁用（`mac_*` 无菜单禁用桥，`integration.tsx:65-67`），当前以"动作落到 `/contacts`"兜底，宿主侧禁用需另补菜单桥。

---

## 5. 与 Wave 0 报告/旧矩阵不符之处（以代码为准）

> 以下逐条列出旧矩阵（`docs/win-action-matrix.md` Wave 0 版）或主控转述中与代码不一致处；结论均以本次核对代码为准。

1. **"退出登录已接 `identity.session.logout`（设置账号 tab）"——f79cbe5 已修复为属实**。`b5b2e8a` 起 `AccountPaneReal` 有真实退出按钮（`settings-real.tsx:418-431,455-457`），调 `service.auth.logout()`（`app-service.ts:688-696`）。残留：发现页弹窗退出仍 no-op（`discover/settings-modal.tsx:64`）。**结论：设置→账号入口真实；发现页弹窗入口仍演示**。
2. **"TitleBar 锁按钮接 `security.lock`"——不符**。`shell.tsx:13-70` TitleBar 只有窗口控制，无锁按钮；实际锁屏入口为快捷键（`main.tsx:79`）与 `?state=lock` 路由兜底（`real-login.tsx:247`）。**结论：锁能力真实，但无 TitleBar 按钮**。
3. **"Rail 头像/未读接 service"——部分不符**。未读徽标真实（`shell.tsx:92` 取 `conv.unreadTotal`）；头像仍硬编码 `Avatar name="Bear"`（`shell.tsx:88`），未接 `auth.account`。
4. **"列表过滤 all/unread/groups（ListColumn）真实"——不符**。service 有 `setFilter`（`app-service.ts:458,1326`），但页面无过滤控件、无调用。**结论：未实现（页面未接）**。
5. **"草稿清除（发送成功后）`messaging.draft.clear` 真实"——不符**。service 有方法（`app-service.ts:820`），页面零调用；发送成功仅清空输入框（`composer.tsx:156`）。**结论：未实现（页面未接）**。
6. **"转发（消息菜单→选目标）`messaging.forward` 真实"——不符**。service 有方法（`app-service.ts:982`），无页面入口；macOS 右键菜单转发仍是 demo toast（`context-menu.tsx:113`）。**结论：未实现（页面未接）**。
7. **"星标朋友 `relations.star.set` 真实（待补）"——不符**。`app-service.ts` 无 star 写方法；真实态"星标朋友"仅做 `star=true` 过滤（`contacts-real.tsx:203,300-309`）。桥侧虽有 `relations.star.set` 分支（`dispatch.inc:282`），但未接。**结论：未实现（写）**。
8. **"联系人资料/备注/共同群 `profile/note.set/common_groups` 真实（待补）"——不符**。service 未封装，详情页备注只读并明示未返回（`contacts-real.tsx:513-514`）。**结论：未实现**。
9. **"快捷键 `platform.shortcut.register` Wave 1 接"——不符**。全 `win/` 无 register 调用；仅键位经 `preferences.set` 持久化（`settings-real.tsx:210-224`），发送键只读（`:240`）。**结论：全局注册未实现**。
10. **"通知浮层接 `platform.notification.show`"——仍不符（r2/web 改为显式空态）**。页面仍零调用 `platform.notification.show`；但真实态 `NotificationLayer` 不再 `hostNotify` 伪造，改为"通知中心当前版本未接入"空态（`overlays.tsx:52-103`，`data-testid="notification-empty"`），仅 demo+mac 保留演示通知（`:44`）。**结论：未实现（真实态显式未接入空态，不做假通知）**。
11. **"`storage.status`/`cache.clear`/`app.info` 真实（待补）"——不符**。页面为显式禁用/未接入提示（`settings-real.tsx:462-474` 存储、`476-482` 开机自启；关于 tab 检查更新另见 AboutPane），service 无对应方法。**结论：未实现**。
12. **"开机自启 `platform.autostart.set` 待核实"——已核实**：桥返回 NOT_IMPLEMENTED，页面禁用说明（`settings-real.tsx:476-482`）。**结论：未实现**。
13. **"收藏 `favorite.one/update` 真实（待补）"——不符**。仅 `favorite.list/add/remove` 接真；`favorite.one` 桥有分支（`dispatch.inc:405`）但无页面调用，`favorite.update` 无实现。**结论：未实现**。
14. **"朋友圈 `moment.feed` cursor 分页"——不符**。页面仅 `limit=20` 首屏（`moments-api.ts:86-87`），无 cursor/加载更多 UI。
15. **"待发图片预览 `ImagePreviewLayer` 走 `media.upload.*`+send"——表述不符**。上传发生在 Composer（`composer.tsx:184-193`）；`ImagePreviewLayer` 真实态是历史消息 `media.blob.get` 只读查看（`image-preview.tsx:66-97`）；`overlays.tsx:167` 的全局 ImagePreview 仍是占位。
16. **"群设置弹窗接 `relations.group.settings.set`/`preferences.set`"——r2/web 部分修复**。置顶/免打扰/群改名/查看群成员已接真（`group-settings.tsx:82-138,290-375`；改名桥 `relations.inc:362`）；但外观/字体/语言/翻译/只读文件/搜索历史等偏好写控件仍禁用（`:379-492`），未接 `preferences.set`。**结论：核心群写操作真实；外观偏好写仍未实现**。
17. **"发现设置弹窗接 `preferences.set`"——不符**。`DiscoverSettingsModal` 纯本地 state，退出/管理/更改/清空均 no-op（`discover/settings-modal.tsx:64,76,83,109`），且真实态也渲染。**结论：演示（真实态仍为本地占位）**。
18. **"新建会话→`conversation.ensure/new_chat`"——bd8ef27 基本修复，残留重复订阅**。列表头加号 `go("/contacts")`（`conversation-list.tsx:72-79`），选人后经 `conversation.ensure` 建/取会话（通讯录详情"发消息"亦用它，`contacts-real.tsx`）；mac 原生菜单 `new_chat` 已由 `macos/integration.tsx:72-77,146-153` 跳 `/contacts`。残留：`main.tsx:122-126` 旧分支仍 `go("/chats")` + 广播无监听的 `wx:new-chat`，与 integration 监听者并存（§4#15）。**结论：主入口与 mac 菜单动作均已落到真实选人页；旧 DOM 广播/重复订阅待收敛**。
19. **"悬浮窗 `conversation.list` 真实"——属实**。`FloatingWindowReal` 调 `conversation.list` 与 `conversation.select`（`overlays.tsx:385,481`，组件 `:378`；demo/真实分流 `:195-197`）。
20. **"群成员 `relations.group.members` 真实"——属实但路径特殊**。页面经 typed `getWinCoreClient()` 直调（`members.tsx:149`），属任务认可的两种真实路径之一；未走 domain service，已在限制 11 登记。
21. **"扫码轮询 `identity.qr_login.poll` 桥已实现、ACTIONS 待补"——已核实**。桥在 `domains/identity.inc:714`；`shell/core-contract.ts` ACTIONS 常量仍缺，service 用字面量（`app-service.ts:28`），待补常量。
22. **"聊天页头部语音/设置/群公告按钮已接"——r2/web 拆分修复**。语音通话真实态**禁用** + title"当前版本未接入"（`chat.tsx:161-169`，桥无 `call.*`）；"聊天设置"真实态打开 `GroupSettingsModal`（`:174-176,179-187`，弹窗内 pin/mute/改名/成员接真）；群公告条仅 demo 渲染、真实态隐藏（`:193-203`）。**结论：设置入口真实；语音仍未实现；群公告仅演示**。
23. **"聊天页群判定硬编码 `c7/c3`"——f79cbe5 已修复（bd8ef27 行号更新）**。真实态改用 `useConversation()` 的 `conv.kind === "group"` 与 `conv.title`（`chat.tsx:118-120`），群成员面板仅群聊可开（`:220`），真实单聊不再发 `relations.group.members`；demo 态仍用 `DEMO_FIXTURE_GROUP_IDS`（`chat.tsx:28,119`）。**结论：真实态群判定已接真**。
24. **"macOS Dock badge/通知点击为演示数据"——r2/web 已修复**。badge 真实态读 `conversation.unreadTotal`（`integration.tsx:94-101,119`），通知点击按 payload 真实会话 id 跳转、取不到回列表（`:40-58,135-143`）；demo 态保留 fixture 求和与演示通知（`:80-87`；`overlays.tsx:44`）。**结论：真实态已接真；仅 `?demo=1` 截图基线保留 fixture**。

---

## 6. 证据索引（关键符号速查）

- 宿主：`win/main.tsx`（`useEventStream` :28、`useAuthGate` :44、`useLockShortcut` :70、`useMacMenu` :110、`Shell` :152）；`win/demo.ts`（`isDemoMode` :57）。
- service：`win/service/app-service.ts`（auth :563-695、conversation :700-845、message :850-1023、contact :1027-1104、settings :1109-1171、events :1176）；`win/service/errors.ts:157`（`stableIdempotencyKey`）；`win/service/index.ts`（barrel）。
- 桥：`ui/src-tauri/src/core_bridge/dispatch.inc`（messaging :205-221、media :262、relations :278-285、moment/favorite :395-407、discover/mini :462/:483、articles 阻塞 :387）；`domains/identity.inc:714`（qr poll）；`relations.inc:104,120-124,270`；`media.inc:1,284`；`mini.inc:14`。
- **r2/docs 第一轮锚点（`f79cbe5`，部分行号已被第二轮刷新）**：退出登录 `win/pages/settings/settings-real.tsx:418-431,455-457`（`AccountPaneReal.signOut`）→ `service.auth.logout`（`app-service.ts:688-696`）；新建聊天加号 `win/shell/conversation-list.tsx:72-79`（`go("/contacts")`）；发现页弹窗退出仍 no-op `win/pages/discover/settings-modal.tsx:64`。
- **r2/docs2 第二轮锚点（`bd8ef27`，r2/web 合入，当前行号）**：macOS 集成 `win/macos/integration.tsx:40-58`（`extractNotificationConvId`）、`:69-77`（`NEW_CHAT_ROUTE="/contacts"` / `macMenuRoute`）、`:94-120`（`useDockUnread`/badge）、`:135-153`（通知点击/菜单）；聊天页 `win/pages/chat.tsx:90`（无选中紧凑空态中性标题"会话"）、`:118-120`（群判定/标题）、`:161-169`（语音禁用）、`:174-187`（聊天设置开 `GroupSettingsModal`）、`:193-203`（群公告仅 demo）、`:220-229`（成员面板/弹窗）；群设置 `win/pages/chat/group-settings.tsx:24-25`（`UNIMPLEMENTED_NOTE`）、`:82-138`（pin/mute/改名）、`:290-375`（控件）、`:379-492`（外观写禁用）；通知浮层 `win/pages/overlays.tsx:44,52-103`（`notification-empty`）；Rust 幂等 `ui/src-tauri/src/core_bridge/support_state.inc:202-208,326-466,578-582`、`messaging.inc:643-656`、测试 `ui/src-tauri/tests/win_shell_e2e.rs:908`；群改名桥 `ui/src-tauri/src/core_bridge/relations.inc:362`；`main.tsx:110-149` 旧 `mac:menu` 监听者（与 integration 并存，见 §4#15）。
