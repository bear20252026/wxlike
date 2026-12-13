# 首页“+”锚定菜单 + 搜索页壳 实现报告

- 分支 / 工作树：`build/prefill-server` @ `/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 日期：2026-12-13（UTC+8）
- 范围：纯 Android UI，**无 FFI 改动**；未做任何 git 写操作（仅只读 `git status/diff`）。
- 结论：**代码与纯 JVM 测试已完成（15 tests OK）；Compose/整包编译与真机为 BLOCKED（见 §7），未谎称编译/真机通过。**

---

## 1. 改动文件清单

### 1.1 新增（7 个）

| 文件 | 职责 |
|---|---|
| `app/src/main/java/com/wxlike/mobile/ui/v2/components/HomePlusMenu.kt` | 首页右上角“+”锚定深色菜单 Composable（Popup + 轻量动画 + 四行），开合状态内聚在组件内（D7 组件无需 VM）。 |
| `app/src/main/java/com/wxlike/mobile/ui/v2/components/HomePlusMenuLogic.kt` | 菜单纯逻辑：四动作模型/顺序、点击→路由或阻塞、锚定定位夹紧（无 Android/Compose 依赖，可 JUnit）。 |
| `app/src/main/java/com/wxlike/mobile/ui/v2/pages/search/SearchPageV2.kt` | 搜索页独立文件（492 行，≤600，D7）：顶栏、最近搜索、四态、结果分组、底部胶囊、页面设置。 |
| `app/src/main/java/com/wxlike/mobile/ui/v2/pages/search/SearchViewModel.kt` | 搜索页 StateHolder（D4/D7）：`SearchUiState` + `StateFlow`，最近搜索、检索、重试、清空、联系人→单聊解析。 |
| `app/src/main/java/com/wxlike/mobile/ui/v2/pages/search/SearchUiState.kt` | 搜索页 UiState 与本地 UiModel（`SearchMessageRow/SearchConvRow/SearchFriendRow/SearchResults`）。 |
| `app/src/main/java/com/wxlike/mobile/ui/v2/pages/search/RecentSearchStore.kt` | 最近搜索 SharedPreferences 持久化（Android 包装）。 |
| `app/src/main/java/com/wxlike/mobile/ui/v2/pages/search/SearchLogic.kt` | 纯逻辑：最近搜索去重/置顶/上限/展开切片、本地过滤、保序编解码。 |
| `app/src/test/java/com/wxlike/mobile/ui/v2/components/HomePlusMenuLogicTest.kt` | 菜单逻辑 7 例。 |
| `app/src/test/java/com/wxlike/mobile/ui/v2/pages/search/SearchLogicTest.kt` | 搜索逻辑 8 例。 |

> 说明：实际新增 9 个文件（含 2 个测试）。

### 1.2 修改（4 个，均为最小接线/台账）

| 文件 | 改动 |
|---|---|
| `ui/v2/pages/ChatsPage.kt` | ① 删除旧 `var sheet` 状态；② 顶栏移除左侧 `MoreTwo` 开底部面板的 leading；③ 右上角“+”回调由 `sheet=true` 改为挂载 `<HomePlusMenu>`（`ChatsPage.kt:108-121`）；④ 删除底部 `WxSheet` 四宫格整块（原 156-194）与文件尾 `homeQuickActions`（原 498-504）；⑤ 新增 2 个 import（`ChatsPage.kt:56-57`）。**其余会话列表/三态/`resolveChatsUiState` 一律未动。** |
| `ui/v2/pages/PagesC.kt` | `SearchPage` 由 `WxBlockedScreen` 改为 1 行委托 `SearchPageV2(nav)`（`PagesC.kt:62-64`），新增 import（`PagesC.kt:37`）。同文件 Mini/Scan/Reading/Location 等未动。 |
| `ui/v2/pages/IntegrationMatrix.kt` | “会话列表”行证据/详情补充锚定菜单（`IntegrationMatrix.kt:56-59`）；“搜索”行由 BLOCKED 改 **PARTIAL** 并指向 `SearchPageV2`（`IntegrationMatrix.kt:162-165`）。 |
| `ui/v2/components/WxIcons.kt` | **仅追加 1 个公共矢量** `WxIcons.Common.HistoryClock`（`WxIcons.kt:1202`，与 `WxIconsV4.Common.HistoryClock` 同形），供最近搜索时钟使用；未改任何既有图标与语音代理新增的 `WxIcons.Voice.Mic`（`WxIcons.kt:1216`，直接复用）。 |

### 1.3 明确未碰（按约束）

`PagesA.kt`、`PagesD.kt`、`PagesE.kt`、`ui/share/**`、`BuiltInEmoji*`、`ui/v2/pages/money/**`、`ui/v2/pages/contacts/**`、`ui/v2/pages/discover/**`、`crates/ffi/**`；语音按钮（当前 toast/disabled）**未动**。`git status` 复核本轮改动仅落在上表文件。

---

## 2. 首页“+”锚定菜单

### 2.1 交互与实现

- 触发：`ChatsPage` 顶栏右侧搜索钮之后挂载 `<HomePlusMenu onAction=.../>`，组件内部自带“+”按钮（`HomePlusMenu.kt:58-74`），开合状态 `open/mounted` 全部内聚在组件内（D7：独立组件不需要 VM）。
- 锚定：`Popup(alignment = TopEnd, offset = IntOffset(0, 44dp))`（`HomePlusMenu.kt:77-83`），菜单右缘对齐“+”、顶部在按钮下方 44dp（按钮 36dp + 8dp 间距）；菜单为近黑灰 `WxColor.ink` 圆角卡（196dp 宽、10dp 圆角），顶部 10dp 旋转 45° 小三角（`HomePlusMenu.kt:137-145`）指向“+”。
- 外部收起：`PopupProperties(focusable = true, dismissOnBackPress = true)` + `onDismissRequest = { open=false }`（`HomePlusMenu.kt:79-82`）；**不使用全屏遮罩、不压暗列表**。
- 动画：`AnimatedVisibility` 淡入 + 右上角缩放（`fadeIn/tween(140)` + `scaleIn(initialScale=0.92, transformOrigin=TopEnd)`，退出 110ms），退出动画播完再卸载 Popup（`HomePlusMenu.kt:84-96`，`LaunchedEffect` 延迟 130ms）。
- 内容：四行纵向 48dp，左侧 20dp 白色线性图标 + 14dp 间距 + 15sp 白字，行间 0.5dp `white.copy(alpha=0.12)` 细分隔线、左缩进 50dp（`HomePlusMenu.kt:99-135`）。顺序：发起群聊 / 添加朋友 / 扫一扫 / 收付款（`HomePlusMenuLogic.kt:36-47`）。
- 图标（D9 仅 `WxIcons`）：群聊 `WxIcons.Contacts.GroupChat`、添加朋友 `WxIcons.Contacts.NewFriend`、扫一扫 `WxIcons.Discover.Scan`、收付款 `WxIcons.Wallet.Wallet`（`HomePlusMenu.kt:154-160`）。

### 2.2 路由与“不伪造”

- 点击经纯函数 `HomePlusMenuLogic.resolve(action)`（`HomePlusMenuLogic.kt:49-57`）解析：
  - 添加朋友 → `Navigate("NEWFRIENDS")` → `ChatsPage.kt:112` `nav.push(WxPage.NEWFRIENDS)`；
  - 扫一扫 → `SCAN`（`ChatsPage.kt:113`）；收付款 → `PAY`（`ChatsPage.kt:114`）；
  - **发起群聊**：`route=null` + 明确 `blockedReason`（`HomePlusMenuLogic.kt:39-44`），`ChatsPage.kt:117` 走 `Blocked -> toast(reason)`，文案写明“FFI 无 group.* 方法，服务端无群创建/群路由，不伪造群创建”。
- 旧底部四宫格 `WxSheet` 与 `homeQuickActions` 已**整体移除**，不存在两套入口（全仓 grep `homeQuickActions` 无残留）。
- 定位纯逻辑 `clampMenuPosition`（`HomePlusMenuLogic.kt:69-97`）负责把菜单与小三角夹紧在屏幕内，已被单测覆盖。

---

## 3. 搜索页（`PagesC.SearchPage` → `SearchPageV2`）

### 3.1 结构（视觉对齐微信，按 400×890 比例适配，不硬抄像素）

- 顶栏（`SearchPageV2.kt:180-249`）：返回箭头 `WxIcons.Nav.Back` + 浅灰圆角搜索框（`WxColor.page` 底、8dp 圆角、placeholder“搜索本地或网络结果”）+ 右侧麦克风 `WxIcons.Voice.Mic`。
- 最近搜索（`RecentSection`，`SearchPageV2.kt:253-318`）：标题“最近在搜” + “展开/收起”（超过 6 条才出现）+ 右侧清空按钮；两列网格，每条左侧时钟 `WxIcons.Common.HistoryClock`、长词 `maxLines=1 + Ellipsis`；空态居中“暂无搜索记录”。
- 结果区：聊天记录 / 会话 / 联系人三组，白色圆角卡片行 + 右箭头（`ResultRow`，`SearchPageV2.kt:352-380`）。
- 底部悬浮胶囊（`BottomAskCapsule`，`SearchPageV2.kt:460-485`）：白底圆角胶囊“麦克风 + 按住说话 问AI”，副文案“可提问 找人 或发消息”；位于内容区底部居中，列表底部留 88dp padding 避免遮挡。
- “页面设置”入口保留（`PageSettingsRow`，`SearchPageV2.kt:439-457`），点击 toast 诚实说明“暂无独立设置页；最近搜索仅保存在本机 SharedPreferences”，**不会点了无反应**。

### 3.2 最近搜索真实持久化（SharedPreferences）

- 选型理由（D12 不为架构加空抽象）：工程当前**无 DataStore 依赖**，`data/ServerConfig.kt` 已使用 `MODE_PRIVATE` SharedPreferences；最近搜索是轻量、保序字符串列表，用分隔符编码即可，不引新依赖。
- 存储：`RecentSearchStore`（`RecentSearchStore.kt:13-34`），文件 `wxlike_search_recent.xml`，键 `recent_queries`；`load/save/clear`。
- 纯逻辑 `RecentSearchHistory`（`SearchLogic.kt:14-37`）：`trim`、空串忽略、大小写不敏感去重、最新置顶、上限 20、收起只显示前 6 条；`RecentSearchCodec`（`SearchLogic.kt:44-60`）用 `\u0001` 保序编解码（避免与用户换行/逗号冲突）。
- 写入时机：提交搜索时 `SearchViewModel.submit` 先更新内存 + `store.save`（`SearchViewModel.kt:40-44`）；清空走 `clearRecent`（`SearchViewModel.kt:110-114`）。**无任何硬编码“腾讯云/即梦ai”示例词**（grep 无）。

### 3.3 真实数据链路（无假结果、无第二上传路径）

- 聊天记录：`CoreRepository.searchMessages(q, 50)`（`SearchViewModel.kt:52`）。
- 会话：`CoreRepository.conversations()` 取 `.conversations`（`SearchViewModel.kt:53,62-70`），本地按关键字过滤。
- 联系人：`CoreRepository.friends()`（`SearchViewModel.kt:54,71-79`），本地过滤；显示名 `remark.ifBlank{nickname}.ifBlank{friendId}`。
- 过滤纯函数 `SearchResultFilter.filterItems`（`SearchLogic.kt:63-72`），大小写不敏感匹配标题/副标题。
- 结果点击（D8 强类型，见 §4）：消息/会话 → `openChat(nav, convId)`；联系人 → `SearchViewModel.openFriendConversation` 先 `CoreRepository.directConvId(friendId)` 解析单聊 id（`SearchViewModel.kt:119-125`），成功才进 CHAT，失败 toast“无法建立与该联系人的单聊会话”，不伪造会话。
- **公众号/文章分类不展示**：服务端无 article/official 通道，仅保留常驻 `UnavailableArticleCard`（`SearchPageV2.kt:421-437`）说明“不展示伪造结果”。

### 3.4 四态（D7/边界④）

| 态 | 触发 | 实现位置 |
|---|---|---|
| Loading | 提交后检索中 | `SearchLoadingCard`（`SearchPageV2.kt:382-386`），`SearchUiState.Loading`（`:115`） |
| Empty | 无最近搜索 / 搜索无结果 | “暂无搜索记录”（`:296-302`）；`SearchEmptyResultCard`（`:398-407`，`:121-123`） |
| Failed | 检索异常 / 核心未就绪 | `SearchFailedCard` + “重试”（`:409-430`，`:116-118`）；核心未就绪文案在 `SearchViewModel.kt:46-50`，`retry()`（`:106-108`） |
| Unavailable | 公众号文章、语音/AI | `UnavailableArticleCard`（`:421`）；麦克风/胶囊点击给 `VOICE_UNAVAILABLE_REASON`（`:487-489`，`:84,:162`） |

> 核心未连接时 `submit` 直接落 `Failed("核心未就绪…")`，**不做假成功**；语音/AI 未接时点击只给具体缺失原因（需服务端 voice kind + FFI 转写/AI 链路），**不做假录音动画/假回答**（D10：页面无任何 ActivityResult/权限代码）。

---

## 4. 路由精确说明（规则⑥ / D8）

- **本轮无需改 `WxPage` 枚举**（`ui/v2/WxTheme.kt:273` 起；`CHAT:275 / NEWFRIENDS:278 / SEARCH:284 / SCAN:285 / PAY:297` 均已存在）。
- **本轮无需改 `WxNav`**：`push(page, arg=null)`（`ui/v2/WxNav.kt:86`）与 `when` 分发（`WxNav.kt:138-182`）已覆盖上述路由。
- 菜单无参动作直接用强类型枚举 `nav.push(WxPage.NEWFRIENDS/SCAN/PAY)`（`ChatsPage.kt:112-114`），不带裸 id。
- 搜索页**带 id 的跳转**复用通讯录代理已建的 D8 类型：`WxDestination.OpenChat(ConversationId)`（`ui/v2/navigation/WxDestination.kt:46`）→ `toPageAndArg()`（`WxDestination.kt:60`）→ `nav.push(WxPage.CHAT, convId)`；封装在 `openChat`（`SearchPageV2.kt:172-177`）。`CHAT` 的 arg 恒为 **convId 单一类型**，未用裸 `String?` 混塞会话/联系人/文章多种 id；联系人先经 `directConvId` 归一为 convId。
- **若未来新增路由**才需改三处：`WxTheme.kt:273` 的 `WxPage` 枚举、`WxNav.kt:138-182` 的 `when` 分支、（D8 目标）`WxDestination.kt` sealed 接口 + `toPageAndArg`。
- 全局 `WxNav.push(WxPage, String?)` 栈向 `sealed interface WxDestination` 的迁移属 Phase 4 架构债务（见 §8），本轮在并发共享工作树内不做全局重写（D11）。

---

## 5. 架构合规自证（D1–D12 + 边界新规）

### 5.1 MainAgent 回执（照抄五行格式）

```
1. 任务卡已更新架构合规项：是（任务 #18 已补 D1–D12 与边界①–⑤验收要点）
2. 新增/修改文件：
   新增 HomePlusMenu.kt、HomePlusMenuLogic.kt、search/SearchPageV2.kt、SearchViewModel.kt、
   SearchUiState.kt、RecentSearchStore.kt、SearchLogic.kt、HomePlusMenuLogicTest.kt、SearchLogicTest.kt；
   修改 ChatsPage.kt、PagesC.kt、IntegrationMatrix.kt、WxIcons.kt（仅追加 HistoryClock 公共矢量）。
3. 是否触碰红线：
   PagesA/PagesD 大块新增=否；
   ui 新增 import uniffi=否（新文件严格 grep ^import uniffi 为 NONE；ChatsPage.kt:58 既有 import 非本轮新增）；
   新增旧 UI 交叉引用=否（grep ui.AppNav/ui.chat/ui.conversations/ui.login 为 NONE）；
   图标第四套=否（新文件仅引用 WxIcons；复用 WxIcons.Voice.Mic，仅向 WxIcons 公共入口追加 1 个 HistoryClock）；
   仅 data 层 import FFI=是（本轮新文件 0 条 FFI import；UI 仅依赖 CoreRepository 与本地 UiModel）；
   路由用 WxDestination 强类型=部分（搜索页带 id 跳转已用 WxDestination.OpenChat(ConversationId)；
     菜单无参路由沿用 WxPage 枚举；全局 WxNav 栈迁移未做，见 §8 债务）；
   每页一 VM/一 UiState=搜索页是（SearchViewModel + SearchUiState）；“+”菜单为独立组件、状态内聚（D7 允许无 VM）；
     ChatsPage 为既有大文件，本轮仅改“+”回调，未补 VM（债务见 §8）。
4. 页面四态：首页“+”菜单=组件（无四态要求；动作分 Navigate/Blocked，群聊阻塞有明确原因）；
   搜索页=Loading/Empty/Failed/Unavailable 齐全（SearchPageV2.kt:114-154；Unavailable 见 :421 与 :487）。
5. 剩余架构债务：
   - ChatsPage.kt 仍为大文件，本轮仅改“+”回调/菜单接线（约 20 行），会话列表/三态未拆；
     拆分计划：后续按 D7 抽 ChatsListViewModel + ChatsUiState（已有 resolveChatsUiState 纯函数与 ChatsPageStateTest 可复用）。
   - WxNav.push(WxPage,String?) 全局栈与 WxPage 枚举未迁移到 sealed WxDestination；
     本轮仅在搜索页 id 跳转复用既有 WxDestination.OpenChat 适配器；计划 Phase 4 统一迁移 WxNav.kt:86 / WxTheme.kt:273 / WxNav.kt:138-182。
   - ChatsPage.kt:58 既有 import uniffi.wxlike_ffi.ConversationRow 非本轮新增，按“已有违规不得扩大”保留；后续 data/mapper 迁移时移除。
   - PagesC.kt 仍为多页合集，本轮仅把 SearchPage 改为 1 行委托；其余页面属其他代理/后续拆分，未动。
   - Compose 运行时/动画/真机未编译验证（assembleDebug 被 gradle 脚本 + FFI 生成物阻塞，见 §7）。
```

### 5.2 D1–D12 逐条

| 决策 | 合规 | 证据 |
|---|---|---|
| D1 单 Gradle 模块、包级分层 | 是 | 新代码落在 `ui/v2/components` 与 `ui/v2/pages/search`，未拆模块。 |
| D2 不引 Hilt、手工 AppContainer | 是 | 未引入 DI；`SearchViewModel` 用 `Factory(RecentSearchStore)` 手工创建（`SearchViewModel.kt:127-132`）。 |
| D3 类型化 WxNavigator（不强制 Navigation Compose） | 部分 | 沿用既有手写 `WxNav`；新 id 导航走 `WxDestination` 适配器（`SearchPageV2.kt:172-177`）；未换库。 |
| D4 Screen 用 ViewModel 作 StateHolder | 搜索页是 | `SearchViewModel : ViewModel`（`SearchViewModel.kt:21`）+ `StateFlow<SearchUiState>`；菜单组件状态内聚（D7 允许）；ChatsPage 既有未补（债务）。 |
| D5 domain/data 稳定模型、UI 不依赖 FFI | 是 | UI 模型为 `Search*Row/SearchResults`（`SearchUiState.kt`）；FFI 类型仅在 VM 内由 `CoreRepository` 返回值推断并立即映射，无 FFI import。 |
| D6 仅 data 层 import uniffi | 是 | 新文件 `grep -nE "^import uniffi"` = NONE；UI 仅 import `data.CoreRepository`（`SearchViewModel.kt:10`）。 |
| D7 一页一文件 + 一 VM + 一 UiState，≤600 行；禁 PagesX 合集 | 是（搜索页） | `SearchPageV2.kt` 492 行、`SearchViewModel.kt` 141 行、`SearchUiState.kt` 独立；`PagesC.kt:62-64` 仅 1 行委托；菜单 `HomePlusMenu.kt` 160 行独立组件。 |
| D8 sealed WxDestination + 强类型 id，禁裸 String? 混多 id | 部分 | 搜索页会话跳转 `WxDestination.OpenChat(ConversationId)`（`SearchPageV2.kt:172-177`）；菜单无参用 WxPage 枚举；全局栈迁移为债务。 |
| D9 图标只走 WxIcons 公共入口 | 是 | 新文件 `grep WxIconsV4/WxBrandIcons` = NONE；复用 `WxIcons.Voice.Mic`，仅向 `WxIcons.Common` 追加 `HistoryClock`（`WxIcons.kt:1202`），非第四套图标集。 |
| D10 相机/相册/定位/通话/权限走 platform.api，无能力返回 Unavailable | 是 | 搜索页无 ActivityResult/权限代码；麦克风/胶囊点击返回具体 Unavailable 原因（`SearchPageV2.kt:487-489`）；本轮无真实麦克风能力，故不调用 platform.api。 |
| D11 不做一次性大重写 | 是 | 增量新增 + 最小接线；未回退表情/钱包/通讯录/发现/语音代理任何改动。 |
| D12 简单读取不加 UseCase | 是 | 会话/联系人过滤用纯函数 `SearchResultFilter` + VM 直接调 Repository（`SearchViewModel.kt:52-83`），无空 UseCase 抽象。 |

### 5.3 边界新规①–⑤

1. **禁止往 PagesA/PagesD 新增大块逻辑**：是。搜索页独立 `pages/search/SearchPageV2.kt`，`PagesC.kt` 仅 1 行委托（`PagesC.kt:62-64`）；“+”菜单独立 `components/HomePlusMenu.kt`，`ChatsPage.kt` 仅改 actions 回调（`ChatsPage.kt:107-121`）。
2. **ui/ 禁止新增 `import uniffi.wxlike_ffi.*`**：是。新文件严格 grep 为 NONE；`ChatsPage.kt:58` 的 FFI import 为**既有**（非本轮新增），按“已有违规不得扩大”保留。
3. **禁止新增 v2 与旧 `ui/AppNav`/`ui/chat`/`ui/conversations`/`ui/login` 交叉引用**：是。grep 为 NONE；本轮未动 `ui/share/**`。
4. **搜索页 Loading/Empty/Failed/Unavailable 四态**：是（见 §3.4 行号）。
5. **图标仅 WxIcons/WxIconsV4/WxBrandIcons、禁第四套；颜色/间距走 token**：是。新文件仅用 `WxIcons`；颜色全部走 `WxColor.*`（菜单深底用 `WxColor.ink`、分隔线 `WxColor.white.copy(alpha=0.12f)`），间距用 `.dp` 常量；未新建图标文件/矢量集。

---

## 6. 真实验证输出

### 6.1 纯 JVM 单测（kotlin-compiler-embeddable 2.0.20 + JUnit4.13.2，独立编译运行）

命令要点：`K2JVMCompiler -no-stdlib -cp kotlin-stdlib:junit:hamcrest` 编译 2 个纯逻辑文件 + 2 个测试类，再 `JUnitCore` 运行。真实输出：

```
JUnit version 4.13.2
...............
Time: 0.561

OK (15 tests)
```

- `HomePlusMenuLogicTest` 7 例：四行顺序/路由、群聊 Blocked 原因、三路由 Navigate、定位夹紧（屏内/右溢出/底溢出）、小三角始终在菜单内。
- `SearchLogicTest` 8 例：最近搜索置顶/去重（大小写+空白）/上限 20/空串 no-op/清空、展开收起 6/全量、本地过滤标题与副标题、编解码保序与 null/空白段。

### 6.2 Android API 编译校验（android-35 android.jar）

`RecentSearchStore.kt` + `SearchLogic.kt` 用 `android-35/android.jar` 编译通过（真实 `android.content.Context`/`SharedPreferences` API）：

```
ANDROID STORE COMPILE OK
RecentSearchCodec.class
RecentSearchHistory.class
RecentSearchStore$Companion.class
RecentSearchStore.class
SearchableItem.class
SearchResultFilter.class
```

### 6.3 静态自检

- 新文件 `^import uniffi`：NONE；`WxIconsV4/WxBrandIcons`：NONE；旧 UI 包交叉引用：NONE。
- `homeQuickActions` 全仓 grep：无残留；`ChatsPage.kt` 无 `sheet`/`WxSheet`/`MoreTwo` 残留引用（仅余未使用 import 已清理 `WxSheet`）。
- 搜索页 `SearchPageV2.kt` 492 行、菜单 `HomePlusMenu.kt` 160 行，均 ≤600。

---

## 7. BLOCKED（未完成项与缺失条件，不伪造）

1. **整包 `:app:assembleDebug` / `:app:testDebugUnitTest` 无法在本机 gradle 跑通**：Configure `:app` 阶段即失败，`app/build.gradle.kts:25/27/33/48` 报 `java.util`/`java.io` 未解析（release 签名模板脚本，相对 HEAD 新增约 114 行，**非本轮改动**）。按既有结论未改该生产构建脚本。
2. **Compose 类未做编译器类型检查**：`SearchPageV2.kt`、`HomePlusMenu.kt`、`SearchViewModel.kt` 依赖 `androidx.compose.*`、`lifecycle-viewmodel-compose`、`CoreRepository`（连带 FFI 生成类）；独立 kotlinc 需拼齐 Compose AAR 与 FFI 生成物 classpath，成本高且 FFI 生成物当前被其他半成品阻塞。**Popup 锚定/进出场动画、`BasicTextField`、`collectAsState`、`viewModel(factory=...)` 的运行时行为与真机布局均待 CI/真机验证。**
3. **未做真机/模拟器截图与交互验证**：菜单外部点击收起、小三角指向、动画时长、两列最近搜索省略、底部胶囊遮挡等仅静态实现 + 纯逻辑单测。
4. **语音转写 / AI 回答链路未接**：需服务端 `voice kind` + FFI 转写/AI 能力（另一代理端到端负责）；本轮按要求**未动语音按钮实现**，仅在搜索页麦克风/胶囊按下时给具体缺失原因。
5. **全局 D8 导航迁移未做**：`WxNav.push(WxPage, String?)` 与 46 路由 `when` 仍在；本轮仅在搜索页 id 跳转复用 `WxDestination.OpenChat` 适配器，全局迁移需统一排期（D11 渐进迁移）。

---

## 8. 剩余架构债务与拆分计划

1. **ChatsPage.kt 大文件**：本轮仅改“+”回调与菜单接线（约 20 行），会话列表/三态/行渲染仍在该文件。计划：按 D7 抽 `ChatsListViewModel`（StateHolder）+ `ChatsUiState`，复用已有纯函数 `resolveChatsUiState`（`ChatsPage.kt:191`）与 `ChatsPageStateTest`，页面文件收敛到 ≤600 行。
2. **导航 D8 全局迁移**：`WxNav.kt:86`（push）、`WxTheme.kt:273`（WxPage 枚举）、`WxNav.kt:138-182`（when 分发）→ 逐步替换为 `sealed WxDestination` + 强类型 id；本轮已在搜索页落地一个范例（`OpenChat(ConversationId)`）。
3. **ChatsPage.kt:58 既有 FFI import**：非本轮新增，按“已有违规不得扩大”保留；待 `data/mapper` 分层迁移时移除。
4. **PagesC.kt 合集拆分**：`SearchPage` 已独立委托；Mini/Scan/Reading/Location 等仍在 PagesC，属其他代理/后续 Phase，本轮未动。
5. **图标体系**：本轮仅向公共入口追加 1 个时钟矢量；后续可把 `WxIconsV4/WxBrandIcons` 全部收敛为 `WxIcons` 内部实现（D9），并补专用垃圾桶矢量（当前清空按钮复用 `WxIcons.Nav.Close`，因三套允许图标中无垃圾桶，且禁止新建第四套；功能为“清空全部”，已在 UI 与本报告说明）。

---

## 9. 交付自检

- 只改允许文件；未碰 PagesA/PagesD/PagesE、share、BuiltInEmoji、money/contacts/discover、ffi；未动语音按钮。
- 未回退用户/其他代理已落盘改动（表情、通讯录 WxDestination、语音 WxIcons.Voice 等均保留并复用）。
- 所有“通过”均有真实命令输出；编译/真机做不到的部分已在 §7 如实标 BLOCKED，无伪造。
