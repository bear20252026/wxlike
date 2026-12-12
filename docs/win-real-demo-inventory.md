# win 桌面壳 真实链路 / 演示态 / 未实现清单（0.4.2，r42/docs 第三轮重盘版）

> **核对基准（2026-12-10 第三轮重盘）**：分支 `r42/docs`，代码以 **`4c61355`**（集成分支 `r42/int`，合并 r42/ui+ci+idem+a1..a4）
> 加版本提交 `b51af66` 为准；基线 main `7e0ec8f`（0.4.1）。事实全部来自当前工作树 `apps/desktop-web/src/win/**`、
> `ui/src-tauri/src/core_bridge/**` 与 `server/src/**` 代码；证据列给"仓库相对路径:行号（符号）"。
> **代码与旧文档冲突时以 `4c61355`+`b51af66` 代码为准。**
>
> **版本号说明**：本分支已统一 bump 到 **0.4.2**（`ui/src-tauri/tauri.conf.json:4`、
> `ui/src-tauri/tauri.macos.conf.json:4`、`apps/desktop-web/package.json:3` 及 `package-lock.json` 根 `version`/`packages[""].version`），
> 四源一致性由 `ci/jobs/tests/test_release_version.py` 守卫（218 tests / skipped=2 通过）。
> 已知口径矛盾：`ui/src-tauri/Cargo.toml:3` 包版本仍为 `0.1.0`，`app.info` 取 `CARGO_PKG_VERSION` 故报 0.1.0，
> 与 UI About 的 `VITE_APP_VERSION`（0.4.2）不同源；本轮按任务要求未改 Cargo.toml、未跑 cargo，登记在 §3/§4。
>
> **第三轮结论（不再标"在途/待核实"）**：会话过滤、草稿清除、消息转发、LOCAL_QUEUED 重试、星标写、联系人资料/备注/共同群、
> 收藏详情/改标签、朋友圈图片动态/cursor/通知中心、发现搜索、小程序卸载、清缓存（旧为恒 0 假实现）、开机自启、通知自测、
> 群审批/禁言/公告/备注/加人、发现弹窗退出均已接真；**群改名经核实服务端无路由，由旧文档"真实"回退为 NOT_IMPLEMENTED**；
> `messaging.send` 幂等为"服务端按 `(user_id,conv_id,idempotency_key)` 去重 + 客户端本地三层"，不再写"服务端不保证"。详见 §1/§2/§3/§5#25。
>
> 历史基准（留档）：第二轮 `bd8ef27`（r2/docs2）、第一轮 `f79cbe5`（r2/docs）、更早 `1f7688f`/`d424a28`。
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
> **第三轮重盘计数（0.4.2，`4c61355`+`b51af66`，由上面命令实跑得到）**：A 动作 **82** 条（真实 **70** / 演示 **1** / 未实现 **11**）；
> B 页面 **50** 条（真实 **41** / 演示 **4** / 未实现 **5**）；C 缺口 **24** 条；§1 域总表 **16** 行；§2 写操作清单 **41** 行。
>
> **0.4.1 → 0.4.2 新旧计数对比（同一口径，旧版 A 74=53/1/20、B 50=39/5/6、C 31、§1 16、§2 29）**：
>
> | 表 | 0.4.1（真/演/未） | 0.4.2（真/演/未） | 新增行 | 未实现/演示→真实 | 真实→未实现/假实现点名 | 仍未实现 |
> |---|---|---|---|---|---|---|
> | A 动作 | 74（53/1/20） | 82（70/1/11） | +8 | 12 | 1（群改名） | 11 |
> | B 页面 | 50（39/5/6） | 50（41/4/5） | 0 | 2 | 0 | 5 |
> | C 缺口 | 31 | 24 | — | 移出 18 项已修 | 新增 6 项（群改名/二维码/成员移除/visibility/入站通知/app.info 矛盾等） | 24 |
> | §1 域总表 | 16 | 16 | 0 | 逐行刷新结论 | — | — |
> | §2 写操作 | 29 | 41 | +12 | 新增转发/草稿/过滤/星标/备注/改标签/卸载/通知已读/清缓存/自启/通知自测/群设置写 | 群改名行改判回退 | — |
>
> - **A 新增 8 行**：群审批/禁言、群设置读取、群公告、群备注、群成员添加、群成员移除（未实现）、群二维码（未实现）、小程序卸载。
> - **A 修掉 12 条（→真实）**：会话过滤、草稿清除、消息转发、星标写、联系人资料/备注/共同群、通知自测、存储状态、清缓存（旧标"已实现"实为恒 0，本轮真删 `cache/`）、开机自启、朋友圈通知中心、收藏详情/改标签、发现搜索。
> - **A 回退 1 条**：群改名旧标"真实"，核实服务端无 `PUT /api/groups/{id}`，改判未实现（`relations.inc:389-392`）。
> - **B 修掉 2 条**：发现设置弹窗（退出接真，演示→真实）、发现搜索面板（未实现→真实）。
> - **C 31→24**：移出本轮已修的 18 项（星标/资料/收藏详情/搜索/转发/草稿/过滤/retryServer/通知中心/朋友圈图片/小程序卸载/清缓存/自启/通知自测/群公告备注加人审批/发现弹窗退出等），新增服务端/依赖/入口缺口与代码矛盾项（见 §3）。
>
> **历史基准（留档，口径不变）**：第二轮 `bd8ef27` A 74（53/1/20）、B 50（39/5/6）、C 31、§1 16、§2 29；
> 第一轮 `f79cbe5` A 73（52/1/20）、B 49（36/9/4）、C 32、§1 16、§2 28；更早 `1f7688f`/`d424a28` A 72（50/1/21）、B 49（36/9/4）、C 34、§2 27。
> 第二轮变化：A +1（群改名真实行，**该结论本轮已回退**）；B 49→50（NotificationLayer 演示→未实现、MacIntegration/GroupSettingsModal→真实、聊天头部拆两行）；C 32→31；§2 28→29。
> 第一轮变化：A +1（列表头新建加号）且 logout 转真实；C −2；§2 27→28（退出登录）。
>
> 本文只登记 `docs/**` 交付物与版本源改动，未改 `src/win/**` 任何 `.ts/.tsx` 代码。

---

## 1. 总表：域 × 页面 × 真实链路 × 演示态 × 未实现项

| 域 | 页面/组件 | 真实链路（action / 调用点） | 演示态（`isDemoMode()` 或本地占位） | 未实现项 | 证据 |
|---|---|---|---|---|---|
| 宿主 | `main.tsx` 闸门/事件流/锁屏 | `identity.session.restore`（:52）、`startEvents`（:32）、`security.lock` 快捷键（:79）、`LockScreen` 覆盖（:171） | demo 不订阅事件、不 restore、不注册快捷键（:31,:51,:56,:73） | TitleBar 锁按钮不存在；`main.tsx:122-126` 旧 `new_chat` 分支仍 `go("/chats")` 并 `dispatchEvent("wx:new-chat")`，该 DOM 事件全 `src/win` 无监听者；mac 原生菜单新入口已在 `macos/integration.tsx:72-77,146-153` 经 `onMacMenu` 走 `/contacts`，与 `main.tsx` 的 `onHostEvent("mac:menu")` 监听者并存（Tauri `listen` 多订阅），属待收敛重复处理（见 §4#15） | `win/main.tsx:28-87,110-149,152-221`；`win/shell.tsx:13-70`；`conversation-list.tsx:52-58,72`；`macos/integration.tsx:69-77,146-153` |
| 会话列表 | `RealChatRows` / `RealChatsListHead` / `ConversationFilterBar` | `messaging.conversations.list`（`conversation-list.tsx:162-166` 首载、`:55` 带 filter）、`conversation.pin/mute/read_all`（`conversation-actions.ts:26/:40/:52`）、250ms 防抖搜索（`:103-111`）、全部已读（`:131-137`）；**新建聊天加号 `go("/contacts")`（`:138-145`），选人后 `conversation.ensure` 建/取会话**；**过滤 all/unread/groups 0.4.2 接真**：`ConversationFilterBar`（`:47-93`）经 list 的 `filter` 参数，`conversation.setFilter` 仅本地门面（`app-service.ts:773-777`） | demo 读 `CHATS` fixture（`shell.tsx` 分流） | mac 原生菜单 `new_chat` 已由 `macos/integration.tsx:72-77,149-153` 跳 `/contacts`，但 `main.tsx:122-126` 旧分支仍 `go("/chats")` 并广播无监听的 `wx:new-chat`（见 §3、§4#15） | `conversation-list.tsx:39-234`；`conversation-actions.ts:19-56`；`app-service.ts:741-777,824`；`macos/integration.tsx:72-77,149-153` |
| 会话草稿 | `useConversationDraftLifecycle` | `messaging.draft.get/save`（`shell/conversation-draft.ts:65/:83`），切会话/离开/隐藏保存；**发送成功后 `messaging.draft.clear` 0.4.2 接真**（`composer.tsx:160` → `app-service.ts:861-871` → 桥 `messaging.inc:337-345`） | demo 不发请求（hook 内 `isDemoMode()` 早退） | 无（草稿 get/save/clear 均已接真） | `shell/conversation-draft.ts:34-89`；`app-service.ts:861-871`；`composer.tsx:146-170`；桥 `messaging.inc:337-345` |
| 消息流 | `RealMessageList` / `ForwardPickerModal` | `messaging.messages.page`、`messaging.send`（composer `:155`）、`messaging.retry` 复用 key（`messages.tsx:345-359`）、**LOCAL_QUEUED 经 `messaging.retry` 重发（`:362-376`，按钮 `:494-505`）**、`messaging.recall`（`:390-401`）、`messaging.read` 节流（`:176-216`）、`media.blob.get`（image-preview `:83`）、**转发 `messaging.forward` 0.4.2 接真**（`messages.tsx:379-388,531-577` + `forward-picker.tsx:59-72`） | demo 读 props fixture（`messages.tsx` demo 分支）；`Watermark` 静态 SVG | 表情/截图/语音/按住说话真实态显式暂未接入（`composer.tsx:257-290`）；macOS 原生右键菜单对 demo 消息仍 toast（`macos/context-menu.tsx:80-132`） | `chat/messages.tsx:176-577`；`chat/forward-picker.tsx:36-72`；`chat/composer.tsx:146-207,257-290`；`app-service.ts:923-1033`；桥 `messaging.inc:114-163` |
| 附件 | `RealComposer` 附件 + `ImagePreviewLayer` | `media.upload.begin/part/complete`（media-api :50/:70/:81，512KiB :30）→ `messaging.send`；历史大图 `media.blob.get` | demo 附件走本地假发送（`composer.tsx:89-107`） | 视频/语音消息、断点续传/取消 UI；`overlays.tsx:167` 全局 ImagePreview 占位 | `chat/media-api.ts:30,43-95`；`chat/image-preview.tsx:66-97`；`overlays.tsx:167` |
| 群 | `RealMembersPanel` / `GroupSettingsModal` | 群判定 `conv.kind === "group"`（`chat.tsx:119`）；成员列表 `relations.group.members`（`members.tsx:150`）。**0.4.2 群设置弹窗已接真**：置顶（`group-settings.tsx:113-124`）、免打扰（`:126-136`）、入群审批/全员禁言（`:138-155,470-489`，桥 `relations.inc:395-432`）、群公告读/写（`:157-175,426-453`，桥 `:526-590`）、我的群备注（`:177-190,499-524`，桥 `:594-609`）、添加成员（`:192-211,534-570`，桥 `:467-492`）、打开即 `settings.get`（`:88-111`，桥 `:631-680`）、查看群成员（`:606-623`）。**群改名本轮回退为未实现**：服务端无 `PUT /api/groups/{id}`，桥 `relations.inc:389-392` 显式 NOT_IMPLEMENTED，UI 禁用（`:388-413`）；群二维码禁用（`:588-604`，桥 `:613-626`） | demo 分支保留本地 state+toast 基线（`group-settings.tsx:248-349`）；群公告条仅 demo 渲染（`chat.tsx:193-203`） | 群改名（缺服务端路由）、群二维码（缺服务端内容）、群成员移除（桥/service 有 `relations.group.member.remove` `relations.inc:501-522` 但 win 无 UI 入口）、群可见性 visibility（桥 `:417-431` 有但无控件）；弹窗内外观/字体/语言/翻译/自动翻译/只读文件/搜索历史写控件禁用（`group-settings.tsx:640-753`）；**矛盾**：成员面板底部"+"仍 toast 桥无 member.add（`members.tsx:226`），与桥 `dispatch.inc:289` 及弹窗内可用入口不一致 | `chat.tsx:116-229`；`chat/group-settings.tsx:88-753`；`chat/members.tsx:136-295`；桥 `relations.inc:389-680` |
| 通讯录 | `RealContactsListBody` / `RealContactsDetail` | `relations.list`、`requests.incoming`、`request.send/accept/decline`（`contacts-real.tsx:93-141`）、`relations.block`（`:566-578`）、`conversation.ensure`（`:553-564`）；**0.4.2 接真**：星标写 `relations.star.set`（`:228-239,581-592`）、联系人资料 `relations.profile`（`:476-487`）、备注 `relations.note.set`（`:600-616,776-809`）、共同群 `relations.common_groups`（`:489-500,724-757`） | demo 读 `CONTACTS`/`REQUESTS`（`contacts.tsx:18`）；`ContactsWatermark` 静态 | 签名服务端 `PublicProfile` 恒空，UI 显示"未设置签名"（`contacts-real.tsx:685-696`）；通讯录管理/群聊/内容号入口 toast 未实现（`:277-335`）；音视频禁用（`:659-668`）；"编辑资料"禁用理由混淆：`relations.profile/note.set` 是联系人资料，非自己账号资料（`settings-real.tsx:596`） | `contacts/contacts-real.tsx:93-812`；`contacts.tsx:16-55`；`app-service.ts:1068-1231`；桥 `dispatch.inc:282-284` |
| 设置 | `General/Shortcuts/Notify/Plugins/About/Account/Storage/Autostart` 面板 | `preferences.get/set`、`app.server.config.get/set`（`settings-real.tsx:352-424`）、主题 `preferences.set`+回滚；退出登录真实（`AccountPaneReal.signOut` `:571-610`）；**0.4.2 接真**：存储状态 `storage.status`+只读位置（`:427-453`）、清缓存 `storage.cache.clear` 真删 `<data_dir>/cache/`（`:454-466`，桥 `storage.inc:235-258`，旧为恒 0 假实现）、开机自启 `platform.autostart.get/set`（`:510-560`，桥 `platform.inc:174-208`）、通知自测 `platform.notification.show`（`:630-650`） | demo 面板为 fixture 开关（`settings.tsx` 分流） | 全局快捷键注册桥已真（`platform.shortcut.register` `platform.inc:211-228`）但页面未接；"更改存储位置"禁用（仅只读 location，无迁移）；检查更新 `app.update.check` NOT_IMPLEMENTED（缺 updater 依赖+发布源，`:777-780`）；编辑自己资料禁用；发现页弹窗退出 0.4.2 也已接真（`discover/settings-modal.tsx:23-34,84-90`），但其管理存储/改位置/清空记录仍本地占位（`:102,:109,:135`） | `settings/settings-real.tsx:87-784`；`settings.tsx:393-421`；`theme.tsx:86-119`；桥 `storage.inc:173-258,757-799`、`platform.inc:151-228` |
| 收藏 | `FavoritesNavBody` / `RealFavoritesCategory` / 详情弹窗 | `favorite.list`（`favorites-api.ts:131-135`）、`favorite.add`（`:147-162`）、`favorite.remove`（`:138-144`，乐观回滚）；**0.4.2 接真**：详情 `favorite.one`（`:109-114`）、改标签 `favorite.update`（`:120-128`，仅 `snapshot_label/sort_order`），详情弹窗 `favorites-real.tsx:176-359` | demo 读 `FAVORITES`（`favorites-view.tsx:47`）；存储条 demo 假容量 | 正文不可改（`favorite.update` 仅标签/排序，桥 `content.inc:177-187`）；独立写笔记 `favorite.add` 缺 `source_conv/source_msg_id` 时服务端可能 400（既有问题未改）；真实存储用量仅静态文案（`favorites-real.tsx:521-523`） | `favorites/favorites-real.tsx:68-523`；`favorites/favorites-api.ts:109-196`；桥 `content.inc:145-187` |
| 朋友圈 | `MomentsReal` / `MomentsNotificationCenter` | `moment.feed` cursor 分页（`moments-api.ts:144-161`）、`publish`（`:168-175`，**图片三步上传** `:195-239`）、like/unlike/comment（`:247-269`）、**通知中心 `notification.list/read` 0.4.2 接真**（`:273-302`，UI `moments-notifications.tsx:48-210`），乐观回滚 | demo 读 `MOMENTS`（`moments-view.tsx:177-181`） | 无（图片动态、cursor、通知中心均已接真）；通知中心是应用内通知，与 `overlays.tsx` 入站浮层不同 | `moments/moments-real.tsx:66-668`；`moments/moments-api.ts:144-302`；`moments/moments-notifications.tsx:48-210`；桥 `content_mount.rs:115` |
| 发现 | `RealMenu` / `DiscoverSettingsModal` / `DiscoverSearchPanel` | `discover.services`（`menu.tsx:44-148`）；**0.4.2 接真**：发现搜索 `search.query`（`discover/search-api.ts:37-67` + `search-panel.tsx:18-208`，防抖+竞态守卫）；发现设置弹窗退出登录接真（`settings-modal.tsx:23-34,84-90`） | `DiscoverSettingsModal` 真实态也渲染，退出已真；管理存储/改位置/清空记录仍本地占位（`:102,:109,:135`），头像/wxid 硬编码 Bear/`wxid_...`（`:79,:82`） | 短视频/游戏（channels/games）仍禁用（`menu.tsx:39-42`）；发现设置写 `preferences.set` 未接（仅退出） | `discover/menu.tsx:39-148`；`discover/settings-modal.tsx:23-135`；`discover/search-api.ts:37-67`；`discover/search-panel.tsx:18-208`；桥 `search.inc:1-35` |
| 小程序 | `MiniAppsReal` | `mini.list`（`discover-api.ts:57-65`）；**`mini.uninstall` 0.4.2 接真**（`miniapps.tsx:167-184,239-258`，`discover-api.ts:78-85`） | demo 读 `MINI_APPS`（`miniapps.tsx:59-63`） | `mini.install` 如实未实现：桥无该 action（`mini.inc` 头部注释）、服务端 `POST /api/mini-installs` 返 501（`feature_apps.rs:89`/`calls_mount.rs:54`）、缺包体下载与 sha256 校验层；安装按钮禁用（`miniapps.tsx:208-210,260-280`） | `miniapps.tsx:167-312`；`discover/discover-api.ts:57-85`；桥 `mini.inc`、`dispatch.inc:495`；服务端 `feature_apps.rs:89` |
| 公众号文章 | `ArticlesListColumn` / `ArticlesContent` | 无（桥无 official/publisher/articles；`server/src/**` grep 无任何 official/publisher 路由） | demo 读 `ARTICLES`（`articles.tsx` demo 分支） | 整域未实现（**真阻塞在服务端**）：列表列+内容页均占位（`articles.tsx:15-33`），头部加号禁用（`:24`）；桥 `support_state.inc:1065-1077` 阻塞、`dispatch.inc:387` 注明服务端未对齐。**缺层：服务端公众号/文章域路由+数据+凭据** | `articles.tsx:15-33`；桥 `support_state.inc:1065-1077`、`dispatch.inc:387`；`server/src/**`（无路由） |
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
| 扫码取消 | `identity.qr_login.cancel` | `identity.qr_login.cancel:${challengeId\|active}`（`:656`） | 失败 toast/错误态，challenge 保留（`use-qr-login.ts:241`） | service 成功后才 `beginSessionBoundary` 清本地（`:659-663`） |
| 锁定 | `security.lock` | 无（service 未生成） | 快捷键 catch 仅记录，不阻断（`main.tsx:79-81`）；锁状态由事件/restore 投影 | 桥成功才返回 locked（`app-service.ts:666-671`）；闸门只认 `phase=locked`（`main.tsx:59-63,171`） |
| 解锁 | `security.unlock` | 无 | 锁屏内联错误、密码保留、不跳转（`lock-screen.tsx:35-44,74-80`） | `await unlock` 成功后宿主闸门才切 `authenticated`（`main.tsx:59-63`） |
| 退出登录 | `identity.session.logout` | 无（service 未生成幂等键，`app-service.ts:729-738`） | 桥调用失败被吞掉但**始终** `beginSessionBoundary("logout")` 清五域/游标（`app-service.ts:729-738`），宿主闸门回 `#/login` | 设置→账号 `AccountPaneReal.signOut`（`settings-real.tsx:571-584`，按钮 `:608-610`）与发现设置弹窗（`discover/settings-modal.tsx:23-34,84-90`）两入口均 `await service.auth.logout()` 后 toast，失败走 catch，不做假成功 |
| 置顶/取消置顶 | `messaging.conversation.pin` | `messaging.conversation.pin:${convId}:${value}`（`:755`） | toast 真实 code，行内 pinned 回滚（`conversation-actions.ts:27-29`） | service 先存快照、成功才提交、失败 `setConversations(prev)` 回滚（`app-service.ts:754-763`）；群设置弹窗开关走同一 `svc.conversation.setPinned`（`group-settings.tsx:82-93,290-295`） |
| 免打扰/取消 | `messaging.conversation.mute` | `messaging.conversation.mute:${convId}:${value}`（`:771`） | toast + muted 回滚（`conversation-actions.ts:41-43`） | 乐观更新后 await，失败回滚（`app-service.ts:768-779`）；群设置弹窗开关走同一 `svc.conversation.setMuted`（`group-settings.tsx:95-105,305-310`） |
| ~~群聊改名~~ **0.4.2 回退为未实现** | `relations.group.settings.set`（仅 `join_approval/all_muted/visibility`，**无 `name`**） | 旧前端曾按 `name` 生成键（`group-settings.tsx` 旧版），现改名输入框禁用、不再发请求 | 改名输入框 `disabled` + 原因提示（`group-settings.tsx:388-413`），不做假成功 | **服务端无 `PUT /api/groups/{id}` 路由**（`server/src/crates/platform/src/groups.rs` 仅 GET）；桥 `relations.inc:389-392` 对 `name` 显式 NOT_IMPLEMENTED（`dispatch.inc:287`）。旧文档标“真实”为误判，本轮改判未实现；缺层=服务端群改名路由 |
| 全部已读 | `messaging.conversation.read_all` | `messaging.conversation.read_all:all`（`:786`） | toast + 列表/未读精确回滚（`conversation-actions.ts:53-55`） | 保存 `prevItems/prevUnread`，失败整体还原（`app-service.ts:784-801`） |
| 草稿保存 | `messaging.draft.save` | `messaging.draft.save:${convId}:${text}`（`:815`） | toast 失败且**不清空输入**（`conversation-draft.ts:83-85`） | 文本框为唯一数据源，service 失败不回写本地；无"已保存"假态 |
| 发起会话 | `messaging.conversation.ensure` | 无（`app-service.ts:832` 直调） | toast 错误，不跳转（`contacts-real.tsx:443-446`） | 成功返回 conv_id 后才 `go(/chats/:id)`（`:444`） |
| 发送文本 | `messaging.send` | 前端 `messaging.send:${convId}:${clientMsgId}`（`app-service.ts:923-945`）；Rust 桥进程内去重 token（`messaging.inc:634-664`，优先 `idempotency_key` 否则 `client_msg_id`）；**0.4.2 起 text/image 带 key 走 HTTP body 透传服务端**（`messaging.inc:700-722,731-773`） | 消息保留 FAILED + 重试入口；toast 错误（`composer.tsx:155-159`）；**失败不清空输入**（`:156` 仅成功 setText("")） | 乐观 PENDING，`executeSend` 成功置 SENT/LOCAL_QUEUED、失败置 FAILED（`app-service.ts:952-982`）。**服务端按 `(user_id,conv_id,idempotency_key)` 去重**：同键同参返回同一 msg_id、不重复扇出（`server/src/history/handlers.rs:257-276`、`model.rs:156-166`），同键异参 409；客户端本地三层（进程内 dedupe + `send_dedupe.json` 落盘 + 前端确定性键）。file/voice/sticker 与无 key 仍走 QUIC，详见 `docs/desktop-messaging-idempotency.md` |
| 发送图片/文件 | `media.upload.begin/part/complete` + `messaging.send` | send key 同文本 | 上传失败：附件 chip 报错、**不调用 send**（`composer.tsx:183-198`）；send 失败落 FAILED | 先完成上传拿 `media_id`（`media-api.ts:50-90`），再 send；任一步失败无假消息 |
| 失败重试 | `messaging.send`（复用）/ `messaging.retry` | **复用原 `idempotency_key`**（`app-service.ts:985-997`）；LOCAL_QUEUED 重发 `messaging.retry:${msgId}`（`messages.tsx:362-376`） | toast 错误，消息保持 FAILED（`messages.tsx:345-359`）；服务器排队态按钮 `:494-505` | 重试前 FAILED→PENDING，成功才 SENT（`app-service.ts:985-1005`）；幂等键复用避免重复落库；`retryServer` 本轮已接真（旧“页面未调”过期） |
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
| 消息转发 | `messaging.forward` | `messaging.forward:${fromConv}:${msgIds}:${targets}`（`app-service.ts:1023-1033`） | 选择器确认失败保留弹窗 + toast（`forward-picker.tsx:66-69`），不关闭 | 成功返回 `created` 计数（桥 `messaging.inc:114-163`）；入口 `messages.tsx:379-388,531-577`，不做假成功 |
| 草稿清除 | `messaging.draft.clear` | `messaging.draft.clear:${convId}`（`app-service.ts:861-871`） | 失败 toast，输入框保留（`composer.tsx:160` 仅成功后清） | 发送成功后调用；桥 `messaging.inc:337-345` 真清服务端草稿，旧“已封装未调用”过期 |
| 会话过滤 | `messaging.conversations.list`（`filter` 参数） | list 调用本身带 `filter`（`conversation-list.tsx:55`）；`conversation.setFilter` 仅本地门面（`app-service.ts:773-777`） | 过滤失败 toast + 列表保持上一态 | 真实过滤在服务端 list 参数，非纯本地；`ConversationFilterBar` `:47-93` |
| 星标朋友 | `relations.star.set` | `relations.star.set:${userId}:${star}`（`app-service.ts:1152`） | 失败 toast，星标态回滚（`contacts-real.tsx:228-239`） | 成功才更新；详情星标 `:581-592`、列表行按钮 `:405-419`；桥 `dispatch.inc:282` |
| 联系人备注 | `relations.note.set` | `relations.note.set:${userId}:${note}`（`app-service.ts:1204`） | 保存失败弹窗保留 + toast（`contacts-real.tsx:600-616`） | 成功才关闭弹窗并刷新；备注弹窗 `:776-809`；桥 `dispatch.inc:293` |
| 收藏改标签 | `favorite.update` | `favorite.update:${id}:${snapshot_label}`（`favorites-api.ts:120-128`） | 失败 toast，详情弹窗保留（`favorites-real.tsx:219-242`） | 仅可改 `snapshot_label/sort_order`（桥 `content.inc:177-187`），正文不可改；成功才更新本地项 |
| 小程序卸载 | `mini.uninstall` | `mini.uninstall:${appId}`（`discover-api.ts:78-85`） | 失败 toast，列表保留（`miniapps.tsx:167-184`） | 成功才从列表移除；卸载按钮 `:239-258`；桥 `dispatch.inc:495`。安装 `mini.install` 仍未实现（见 §3） |
| 通知全部已读 | `notification.read` | `notification.read:${convId\|all}`（`moments-api.ts:295-302`） | 失败 toast，铃铛态回滚（`moments-notifications.tsx:123-136`） | 成功才清未读；通知列表 `notification.list` `:273-292`，桥 `content_mount.rs:115` |
| 清除缓存 | `storage.cache.clear` | `storage.cache.clear`（`app-service.ts:1722`） | 失败 toast，不虚构释放量（`settings-real.tsx:454-466`） | **0.4.2 真删 `<data_dir>/cache/`**（桥 `storage.inc:235-258`）；旧实现恒返回 0 是假实现，本轮点名修复 |
| 开机自启 | `platform.autostart.set` | `platform.autostart.set:${enabled}`（`app-service.ts:1749`） | 失败 toast，开关回滚（`settings-real.tsx:527`） | 真插件 `tauri-plugin-autostart`（`platform.inc:192-208`，`lib.rs:74-77` init）；get `:174-190` |
| 通知自测 | `platform.notification.show` | `platform.notification.show:${title}`（`app-service.ts:1757`） | 失败 toast（`settings-real.tsx:637`） | 真插件 `tauri-plugin-notification`（`platform.inc:151-169`，`capabilities/default.json:9` 授权）；仅手动自测，非入站消息通知 |
| 群设置写（审批/禁言/公告/备注/加人） | `relations.group.settings.set` / `announcement.set` / `remark.set` / `member.add` | 各 action 带 `:${groupId}` 稳定键（`group-settings.tsx:145,167,182,203`） | 失败 toast + 控件回滚，弹窗保留 | 桥 `relations.inc:395-590`；成功才刷新；**改名不在其中（服务端缺路由，见上）**；成员移除桥有但无 UI |

**"无假成功"总机制（四层）**

1. **service 层**：所有写操作 `await client.call(...)` 成功后才改内存快照；失败抛 `ServiceError` 并执行回滚（pin/mute/readAll/preferences/favorite/moment 乐观更新均有 prev 还原，见上表）；消息发送失败落 `FAILED` 而非 `SENT`（`app-service.ts:929,938`）；撤回/拉黑/接受/拒绝均为成功后才改态（`app-service.ts:971,1101,1079,1087`）。
2. **页面层**：catch 后只做 toast / InlineError / 保留 FAILED 重试；不清空输入、不关闭弹窗、不乐观追加（`composer.tsx:156-159`、`favorites-real.tsx:266-274`、`moments-real.tsx:135-141`、`contacts-real.tsx:74,86,111,461`）。
3. **幂等层**：写操作带稳定幂等键（`errors.ts:157-162`），消息重试复用原键（`app-service.ts:951`），core-client 透传（契约 §2.1）。
4. **演示隔离层**：`isDemoMode()` 下页面只渲染 fixture，不发真实请求（`demo.ts:20` 铁律；`main.tsx:31,51,56,73` 早退；`settings.tsx:422`、`use-preferences.ts:12` 早退）；未实现能力用 `NotImplemented`/禁用态（`discover/secondary-ui.tsx:16-52`），不回退假数据。

---

## 3. 未实现清单（能力 → 原因分类 → 页面表现 → 证据）

原因分类（0.4.2 细化，均标注缺哪一层）：**A 桥无 / 服务端缺路由或依赖**；**B 桥或 service 有但 win 页面无入口/控件**；**C 本轮范围外 / 仅最小闭环**；**D 页面已接但存在矛盾或服务端边界**。本轮已修掉的缺口（星标、资料/备注/共同群、收藏详情、搜索、转发、草稿清除、会话过滤、retryServer、通知中心、朋友圈图片、小程序卸载、清缓存、自启、通知自测、群公告/备注/加人/审批、发现弹窗退出）已移出本表，见 §1/§2 与 §5#25。

| 能力 | 分类 | 页面表现 | 证据 |
|---|---|---|---|
| 小程序安装 `mini.install` | A 桥无 + 服务端 501 + 缺包体分发 | 安装按钮禁用 + 常驻说明，不发请求 | `miniapps.tsx:208-210,260-280`；桥 `mini.inc`（仅 list/uninstall 等）；服务端 `server/src/feature_apps.rs:89`、`calls_mount.rs:54`（通用 POST 501）。**缺层：包体二进制下载 + sha256 校验分发** |
| 公众号/文章域 `official.*`/`publisher`/`articles` | A 服务端真阻塞 | `/discover/articles` 列表列与内容页均占位，头部加号禁用 | `articles.tsx:15-33`；桥 `support_state.inc:1065-1077`、`dispatch.inc:387`；`server/src/**` 无任何 official/publisher 路由。**缺层：服务端公众号/文章域路由+数据+凭据** |
| 群聊改名 `relations.group.settings.set`(name) | A 服务端缺路由 | 群设置弹窗改名输入框禁用 + 原因 | `group-settings.tsx:388-413`；桥 `relations.inc:389-392`（显式 NOT_IMPLEMENTED）；服务端 `groups.rs` 仅 `GET /api/groups/{id}`，无 PUT。**缺层：服务端群改名路由** |
| 群二维码 `relations.group.qr.get` | A 桥 NOT_IMPLEMENTED + 服务端无图片内容 | 群设置弹窗二维码行禁用 | `group-settings.tsx:588-604`；桥 `relations.inc:613-626`（仅有邀请 token，不返回二维码图）。**缺层：服务端二维码内容接口或前端基于邀请 token 生成** |
| 存储位置迁移 `storage.location.set` | A 无写入 action（仅只读 location） | “更改存储位置”按钮禁用 | `settings-real.tsx:500-501`；桥 `storage.inc:209-234`。**缺层：搬移 db/outbox/drafts 并切换数据目录的写入 action** |
| 音视频通话 `call.*`/`video.*` | C 范围外 / 桥无 | 聊天头部与通讯录详情按钮禁用 + title | `chat.tsx:161-169`；`contacts-real.tsx:659-668`；服务端 `calls_mount.rs` 诚实 501 |
| 短视频/游戏/视频号 | C 范围外 | 发现菜单 channels/games 禁用 | `discover/menu.tsx:39-42`。**缺层：视频号/小游戏服务端与媒体平面** |
| 表情/截图/语音输入/按住说话 | C 范围外 | 真实态 toast“暂未接入” | `chat/composer.tsx:257-290` |
| 附件视频/语音/断点续传/取消 | C 最小闭环 | 仅图片/文件 512KiB 分片上传，无取消/续传 UI | `chat/media-api.ts:30,43-95`；`composer.tsx:176-207` |
| 全局快捷键注册 `platform.shortcut.register` | B 桥真但 service/页面未接 | 键位仅 `preferences.set` 持久化，发送键只读 | 桥 `platform.inc:211-228`（`lib.rs:78` init）；`settings-real.tsx:211-339`；WinBridgeApi 未封装 |
| 应用内更新 `app.update.check` | A 桥 NOT_IMPLEMENTED + 缺依赖/发布源 | About 检查更新按钮禁用 | `settings-real.tsx:777-780`；桥 `storage.inc:786-799`。**缺层：`tauri-plugin-updater` 依赖 + 服务端发布清单/包体** |
| 群成员移除 `relations.group.member.remove` | B 桥 + service 有，win 无 UI | 成员面板仅列表，无移除入口 | 桥 `relations.inc:501-522`（`dispatch.inc:290`）；service `app-service.ts:1655-1661` |
| 群可见性 `visibility`（public/private） | B 桥支持但无控件 | 群设置弹窗仅有审批/禁言开关，无 visibility | 桥 `relations.inc:417-431`（`settings.set` 白名单含 visibility） |
| 入站消息系统通知浮层 `NotificationLayer` | B 通道真但无入站管线 | 真实态显式 `notification-empty` 空态，不伪造 | `overlays.tsx:52-103`；`platform.notification.show` 通道已用于手动自测（`settings-real.tsx:630-650`），但缺“新消息→系统通知”事件管线 |
| 收藏真实存储用量 | B 无 storage 容量读取 | 真实态静态文案“收藏内容保存在服务端” | `favorites-real.tsx:521-523` |
| 群设置外观/字体/语言/翻译/只读文件/搜索历史写 | C 无桥字段 / 范围外 | 对应控件全部 disabled + title | `group-settings.tsx:640-753` |
| macOS 右键菜单写操作 | C 仍 demo | 置顶/免打扰/星标/收藏/引用/转发/撤回在 demo 消息上 toast | `macos/context-menu.tsx:80-132` |
| Rail 头像 | D 未接 `auth.account` | 硬编码 `<Avatar name="Bear">`；未读徽标已真实 | `shell.tsx:88`（徽标 `:92`） |
| `main.tsx` 旧 `new_chat` 分支与 `wx:new-chat` 悬空广播 | D 重复订阅 / 事件无监听者 | 旧分支 `go("/chats")` + 广播无监听 DOM 事件，与 integration 新分支并存 | `main.tsx:122-126`；`macos/integration.tsx:72-77,149-153`（见 §4#15） |
| `app.info` 版本口径矛盾 | D 桥真但 UI 未用 + Cargo 版本漂移 | 关于页用 `VITE_APP_VERSION` 显示 0.4.2；`app.info` 取 `CARGO_PKG_VERSION` 报 0.1.0 | 桥 `storage.inc:757-772`；`ui/src-tauri/Cargo.toml:3`（仍 0.1.0）；`settings-real.tsx:763` |
| 收藏独立写笔记 `favorite.add` 服务端 400 边界 | D 服务端缺 source 字段 | 独立笔记可能被服务端 400（既有问题，本轮未改） | `favorites-api.ts:147-162`；桥 `content.inc:145-175` |
| 联系人签名恒空 | D 服务端 `PublicProfile` 仅返回 user_id/name/avatar | UI 显示“未设置签名” | `contacts-real.tsx:685-696`；服务端 profile 序列化 |
| 发现设置弹窗本地占位项 | D 仅退出接真 | 管理存储/改位置/清空记录仍本地 state，头像/wxid 硬编码 | `discover/settings-modal.tsx:79,82,102,109,135` |
| 成员面板“+”按钮旧 toast 与桥矛盾 | D 代码自相矛盾 | 面板底部“+”toast“桥无 member.add”，但桥与群设置弹窗已支持 | `chat/members.tsx:226` vs `dispatch.inc:289`、`group-settings.tsx:192-211` |
---

## 4. 已知限制

> **0.4.2 第三轮勘误（优先于本节旧条目）**：下列旧条目所述"未接/演示"状态多数已在本轮翻转，最新结论以 §1/§2/§3 与 §5#25 为准：
> - 旧 #5（群成员添加/公告/备注/二维码未实现）：**添加成员、公告、备注、审批/禁言已接真**（群设置弹窗）；**群改名回退未实现**（服务端缺路由）、群二维码仍未实现、成员移除桥有但无 UI；成员面板"+"按钮旧 toast 与桥矛盾（§3）。
> - 旧 #6（草稿清除/转发/过滤/retryServer 未接）：**四项均已接真**；仅 `main.tsx` 旧 `wx:new-chat` 广播/重复 `mac:menu` 订阅仍待收敛（旧 #15 仍成立）。
> - 旧 #7（快捷键/系统通知/存储/自启/更新/编辑资料未接）：**通知自测、存储状态/清缓存、开机自启已接真**；全局快捷键桥真但页面未接、检查更新缺依赖+发布源、存储位置迁移与编辑自己资料仍缺。
> - 旧 #8（朋友圈仅文字/通知空态、收藏无详情、小程序安装、公众号、发现弹窗 no-op）：**朋友圈图片/cursor/通知中心、收藏详情/改标签、小程序卸载、发现弹窗退出均已接真**；小程序安装、公众号整域仍未实现。
> - 旧 #14（群改名真实）：**已回退为未实现**，见 §3。
> - 旧 #13 幂等"服务端不保证/落盘在途"：**已修正**，见该条 0.4.2 段。
>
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
    - **0.4.2 修正（以代码为准，旧"服务端不保证/落盘在途"表述作废）**：① **服务端本就按 `(user_id, conv_id, idempotency_key)` 去重**——`server/src/history/model.rs:156-166`（`idempotent_msg_id` = SHA256(key,user,conv)[:16]）、`server/src/history/handlers.rs:257-276`（同键同参返回同一 msg_id、不重复扇出；同键异参 409）。② 客户端本地为**三层**：Rust 进程内 `SendDedupeCache`（`messaging.inc:634-664`）+ 落盘 `send_dedupe.json` + 前端确定性键/重试复用；本轮把 text/image 的 key 经 HTTP body 透传服务端（`messaging.inc:700-722,731-773`），file/voice/sticker 与无 key 仍走 QUIC。**剩余风险（不得夸大）**：跨设备 key 不同、超 TTL/CAP、QUIC 分支未带 key、HTTP 失败回退 QUIC 窄窗口、同键异参 409；详见 `docs/desktop-messaging-idempotency.md`。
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
25. **0.4.2 第三轮勘误（`4c61355`+`b51af66`，以当前工作树代码为准；旧 §5#1/#4/#5/#6/#7/#8/#10/#11/#12/#13/#14/#16/#17/#22 等条目的"未实现/演示"结论据此更新）**：
    - **`messaging.send` 幂等**：不再写"在途/待核实/服务端不保证"。服务端本就按 `(user_id,conv_id,idempotency_key)` 去重（`server/src/history/model.rs:156-166`、`handlers.rs:257-276`，同键同参返回同一 msg_id、异参 409）；客户端本轮把 text/image 的 key 经 HTTP body 透传（`messaging.inc:700-722,731-773`），叠加进程内 + `send_dedupe.json` + 前端确定性键三层。剩余风险见 `docs/desktop-messaging-idempotency.md`。
    - **设置→账号退出按钮**：旧矩阵"没有退出按钮"是错的；`AccountPaneReal` 基线就有真退出按钮（`settings-real.tsx:571-610`，`signOut` `:571-584`），本轮发现设置弹窗退出也接真（`discover/settings-modal.tsx:23-34,84-90`）。
    - **会话过滤**：真实是 `messaging.conversations.list` 的 `filter` 参数（`conversation-list.tsx:47-93,55`），`conversation.setFilter` 只是本地门面（`app-service.ts:773-777`）。
    - **草稿清除 / 转发 / retryServer**：本轮均接真——`messaging.draft.clear`（`composer.tsx:160`、`messaging.inc:337-345`）、`messaging.forward`（`messages.tsx:379-388,531-577` + `forward-picker.tsx:59-72`）、LOCAL_QUEUED 重发 `messaging.retry`（`messages.tsx:362-376`）。
    - **`storage.cache.clear` 假实现点名**：旧文档标"已实现"，但旧桥 handler 恒返回 0（不删文件）；本轮改为真删 `<data_dir>/cache/`（`storage.inc:235-258`，UI `settings-real.tsx:454-466`）。
    - **群改名回退**：服务端无 `PUT /api/groups/{id}`（`server/src/crates/platform/src/groups.rs` 仅 GET），桥 `relations.inc:389-392` 显式 NOT_IMPLEMENTED，旧"真实"判定错误；UI 禁用（`group-settings.tsx:388-413`）。
    - **群与平台新增真实动作**：`relations.group.member.add/remove`、`announcement.get/set`、`remark.set`、`settings.get`、`storage.location`、`app.info`、`platform.autostart.get/set`、`platform.notification.show`（自测）；`qr.get` 与 `app.update.check` 如实 NOT_IMPLEMENTED（缺服务端二维码内容 / updater 依赖+发布源）。
    - **聊天/通讯录/收藏/朋友圈/发现/小程序**：星标写、联系人资料/备注/共同群、`favorite.one/update`、朋友圈图片三步上传+cursor+通知中心、`search.query`、`mini.uninstall` 均接真；`mini.install` 如实未实现（桥无 action、服务端 501、缺包体+sha256）。
    - **公众号/文章**：`official.*` 真阻塞在服务端（`server/src/**` 无 official/publisher 路由），`articles.tsx` 维持明确未实现空态。
    - **仍成立的旧限制**：TitleBar 无锁按钮（#2）、Rail 头像硬编码 Bear（#3）、全局快捷键桥真但页面未接（#9）、全局 ImagePreview 占位（#15）、`main.tsx` 旧 `wx:new-chat` 广播/重复 `mac:menu`（#18/§4#15）、`identity.qr_login.poll` ACTIONS 常量待补（#21）。
    - **本轮发现但未改的代码自相矛盾**：① `Cargo.toml:3` 0.1.0 vs tauri conf 0.4.2，`app.info` 报 0.1.0；② `members.tsx:226` 成员面板"+"旧 toast 与 `dispatch.inc:289`/`group-settings.tsx:203` 矛盾；③ `settings-real.tsx:596`"编辑资料"禁用理由把联系人资料与自己账号资料混淆；④ `main.tsx:122-126` 旧 new_chat 与 `macos/integration.tsx:72-77` 并存；⑤ 发现设置弹窗退出已真但存储三项仍占位、头像/wxid 硬编码；⑥ `favorite.add` 独立笔记缺 source 字段可能 400；⑦ `visibility`/`member.remove`/`shortcut.register` 桥真但无 win UI；⑧ `scripts/win-sign.ps1:26` 注释示例版本号 0.4.1 非版本源，未改。

---

## 6. 证据索引（关键符号速查）

- 宿主：`win/main.tsx`（`useEventStream` :28、`useAuthGate` :44、`useLockShortcut` :70、`useMacMenu` :110、`Shell` :152）；`win/demo.ts`（`isDemoMode` :57）。
- service：`win/service/app-service.ts`（auth :563-695、conversation :700-845、message :850-1023、contact :1027-1104、settings :1109-1171、events :1176）；`win/service/errors.ts:157`（`stableIdempotencyKey`）；`win/service/index.ts`（barrel）。
- 桥：`ui/src-tauri/src/core_bridge/dispatch.inc`（messaging :205-221、media :262、relations :278-285、moment/favorite :395-407、discover/mini :462/:483、articles 阻塞 :387）；`domains/identity.inc:714`（qr poll）；`relations.inc:104,120-124,270`；`media.inc:1,284`；`mini.inc:14`。
- **r2/docs 第一轮锚点（`f79cbe5`，部分行号已被第二轮刷新）**：退出登录 `win/pages/settings/settings-real.tsx:418-431,455-457`（`AccountPaneReal.signOut`）→ `service.auth.logout`（`app-service.ts:688-696`）；新建聊天加号 `win/shell/conversation-list.tsx:72-79`（`go("/contacts")`）；发现页弹窗退出仍 no-op `win/pages/discover/settings-modal.tsx:64`。
- **r2/docs2 第二轮锚点（`bd8ef27`，r2/web 合入，当前行号）**：macOS 集成 `win/macos/integration.tsx:40-58`（`extractNotificationConvId`）、`:69-77`（`NEW_CHAT_ROUTE="/contacts"` / `macMenuRoute`）、`:94-120`（`useDockUnread`/badge）、`:135-153`（通知点击/菜单）；聊天页 `win/pages/chat.tsx:90`（无选中紧凑空态中性标题"会话"）、`:118-120`（群判定/标题）、`:161-169`（语音禁用）、`:174-187`（聊天设置开 `GroupSettingsModal`）、`:193-203`（群公告仅 demo）、`:220-229`（成员面板/弹窗）；群设置 `win/pages/chat/group-settings.tsx:24-25`（`UNIMPLEMENTED_NOTE`）、`:82-138`（pin/mute/改名）、`:290-375`（控件）、`:379-492`（外观写禁用）；通知浮层 `win/pages/overlays.tsx:44,52-103`（`notification-empty`）；Rust 幂等 `ui/src-tauri/src/core_bridge/support_state.inc:202-208,326-466,578-582`、`messaging.inc:643-656`、测试 `ui/src-tauri/tests/win_shell_e2e.rs:908`；群改名桥 `ui/src-tauri/src/core_bridge/relations.inc:362`；`main.tsx:110-149` 旧 `mac:menu` 监听者（与 integration 并存，见 §4#15）。
- **r42/docs 第三轮锚点（`4c61355`+`b51af66`，0.4.2，当前行号）**：
  - 聊天：`win/pages/chat/messages.tsx:345-376`（retrySend/retryServer）、`:379-401,531-577`（转发）；`chat/forward-picker.tsx:36-72`；`chat/composer.tsx:146-207`（发送+清草稿）；`chat/group-settings.tsx:88-211,388-623`（审批/公告/备注/加人/改名禁用/二维码禁用）；`chat/members.tsx:150,226,255-273`；`shell/conversation-list.tsx:39-234`（过滤条/搜索/重试）。
  - 通讯录/收藏：`contacts/contacts-real.tsx:228-239,476-500,581-616,685-696`；`favorites/favorites-api.ts:109-162`、`favorites-real.tsx:176-359,443-518`。
  - 朋友圈/发现/小程序：`moments/moments-api.ts:144-302`、`moments-notifications.tsx:48-210`；`discover/search-api.ts:37-67`、`search-panel.tsx:18-208`；`discover/settings-modal.tsx:23-34,84-90`；`miniapps.tsx:167-280`；`articles.tsx:15-33`。
  - 设置：`settings/settings-real.tsx:352-424`（服务器）、`:427-560`（存储/自启）、`:563-628`（账号/退出）、`:630-729`（通知自测/开关）、`:762-784`（关于/更新禁用）。
  - service：`win/service/app-service.ts`（auth :729-738、conversation :741-871、message :923-1033、contact :1068-1231、settings :1240-1300、WinBridgeApi :1618-1765）。
  - 桥：`core_bridge/dispatch.inc`（messaging :207-222、relations :280-295、favorite :412-415、mini :495、search :507、storage :526、app.update :543）；`messaging.inc:337-345,634-773`；`relations.inc:389-680`；`storage.inc:173-258,757-799`；`platform.inc:151-228`；`content.inc:145-187`；`search.inc:1-35`。
  - 服务端：`server/src/history/model.rs:156-166`、`history/handlers.rs:257-276`（幂等去重）；`server/src/content_mount.rs:115`（通知/内容 action 挂载）；`server/src/feature_apps.rs:89`、`calls_mount.rs:54`（mini 501）；`server/src/**` 无 official/publisher 路由、无 `PUT /api/groups/{id}`。
  - 版本源：`ui/src-tauri/tauri.conf.json:4`、`tauri.macos.conf.json:4`、`apps/desktop-web/package.json:3`、`package-lock.json` 根 `version`(line3)/`packages[""].version`(line9)；守卫 `ci/jobs/tests/test_release_version.py`。

---

## 7. 第四轮（并行批次）待合并变更（2026-12-12，QA 只读追加，未改历史结论）

> 本节由 QA 验证代理在分支 `build/prefill-server`（HEAD `570f949`）上**只读**观察后追加，
> 用于上层合并时核对；**不替并行代理断言「已完成」**。下列差异来自 `git diff --stat` 与
> 只读代码阅读；是否通过 typecheck/test/lint 以 `scripts/qa/verify-all.sh` 与
> `artifacts/agent-reports/qa-report.md` 的当轮真实输出为准。第三轮 §1–§6 的计数与结论
> （基线 `4c61355`+`b51af66`，A 82=70/1/11、B 50=41/4/5、C 24）**不因本附录改写**；
> 合并后应由文档 owner 用 §0 的可复跑计数脚本重新盘点并刷新。

### 7.1 已提交差异（`git diff --stat 4c61355..HEAD`，整分支 192 文件、+32730/-2328）

win 桌面域（`apps/desktop-web/src/win/**`）共 **18 文件、+1069/-21**：

| 文件 | 增删（stat） | 本轮只读观察（不代表已验证完成） |
|---|---|---|
| `win/bridge.ts` | +84 | 桥接层有新增封装；具体 action 需合并后按 §0 口径复核 |
| `win/main.tsx` | +2 | 宿主入口小改；§4#15 的旧 `wx:new-chat`/重复 `mac:menu` 订阅是否收敛需合并后核实 |
| `win/pages/chat/members.test.tsx` | +170（新） | 新增成员面板测试；是否在 `npm run test` 通过以 qa-report 为准 |
| `win/pages/chat/members.tsx` | +109 | 成员面板有改动；§3「成员移除无 UI」「"+"旧 toast 矛盾」是否消除需合并后复核 |
| `win/pages/chat/messages.tsx` | +12 | 消息列表小改 |
| `win/pages/login.tsx` | +10 | 登录页改动 |
| `win/pages/login/lock-screen.tsx` | +3 | 锁屏小改 |
| `win/pages/login/real-login.tsx` | +21 | 真实登录改动 |
| `win/pages/login/real-styles.ts` | +5 | 样式改动 |
| `win/service/app-service.ts` | +34（已提交部分） | service 层新增方法；**另有未提交 +21，见 7.2** |
| `win/service/errors.ts` | +9 | 错误处理改动 |
| `win/service/file-chunk.test.ts` | +123（新） | 分片文件测试 |
| `win/service/file-chunk.ts` | +132（新） | 分片文件 service（疑似附件/文件分块能力，需合并后对照 §3 附件缺口） |
| `win/service/index.ts` | +9 | barrel 导出 |
| `win/shell/conversation-draft.ts` | +5 | 草稿生命周期小改 |
| `win/use-auth-window-sync.ts` | +74（新） | 登录态窗口同步 hook |
| `win/window-size.test.ts` | +170（新） | 窗口尺寸测试 |
| `win/window-size.ts` | +118（新） | 窗口尺寸逻辑 |

跨域相关（**不在本文 win 盘点口径内**，仅提示上层合并时注意，勿据此宣称 win 已完成）：
`ui/src-tauri/src/core_bridge/` 下 `identity.inc`、`platform.inc`、`redact.inc`、`server.inc`、
`support_events.inc`、`support_state.inc`、`tests.inc`、`types.inc` 有改动（合计数百行，
含新增 `redact.inc` 与 `tests.inc`）；`server/src/media_mount.rs`（+248）、
`server/src/media_mount/gate.rs`（+282，新）、`server/src/redact.rs`（+157，新）等服务端改动。
这些属于桥/服务端域，应由对应 owner 按各自矩阵验收。

### 7.2 未提交工作区改动（`git status --short` / `git diff`，并行代理在途）

- `apps/desktop-web/src/win/service/app-service.ts` 工作区另有 **+21 行未提交**：
  新增 `DesktopAppService.register(username, password)`（约 `:660-680`），内部用
  `stableIdempotencyKey(ACTIONS.register, username)` 生成幂等键，`client.call(ACTIONS.register, …)`
  成功后 `applyProjection(data)`，并带 `generation` 过期守卫与 `ServiceError` 投影；
  同步在 `AuthActions` 接口（约 `:1475`）声明 `register`。
- 只读核对：`ACTIONS.register` 定义于 `apps/desktop-web/src/shell/core-contract.ts:196`
  （`"identity.session.register"`），常量存在；但**该未提交改动是否通过 typecheck/lint/test
  以本轮 `verify-all.sh` S30–S32 真实结果为准**，QA 未修改该文件、未提交。
- 该改动属于「注册」能力，是否对应 §1 登录域或新缺口，需合并后由文档 owner 按 §0 口径判定，
  本附录不预先把它计入「真实」条目。

### 7.3 合并前必须复核的点（沿用第三轮未决项，不因为有 diff 就视为关闭）

1. §3 的 24 条缺口（小程序安装、公众号域、群改名、群二维码、存储迁移、音视频、快捷键、
   应用更新、成员移除、visibility、入站通知、收藏用量、外观偏好、macOS 右键、Rail 头像、
   `main.tsx` 旧广播、`app.info` 版本矛盾、收藏笔记 400、签名恒空、发现弹窗占位、成员面板矛盾等）
   需在合并后用 §0 脚本重新计数并逐条核对代码。
2. 新增测试文件（`members.test.tsx`、`file-chunk.test.ts`、`window-size.test.ts`）需在
   `npm run test` 真实通过；测试存在 ≠ 功能端到端可用。
3. 桥 `core_bridge` 与 `server/src` 的跨域改动需对应服务端/安全域证据（见
   `docs/full-platform-delivery/completion-matrix-2026-12-12.md` C/E 域）。
4. 本附录仅登记「观察到的变化」，不替代合并后的代码审查、构建与真机/服务端验证。
