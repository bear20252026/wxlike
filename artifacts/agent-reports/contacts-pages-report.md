# 通讯录线实现报告（build/prefill-server）

- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`，分支 `build/prefill-server`（只读勘察 + 工作树内编辑，未做任何 git 写操作）。
- 范围：通讯录主页图标重画（7 个彩色纯色底板 + 白色实心剪影）+ 通讯录二级页（对应 10 张原图；好友资料页参数化覆盖 Helen / AOO凯 两张）1:1 视觉，数据全部走 `CoreRepository`，无接口即诚实空态 / Unavailable，不硬编码截图姓名、公司、数量。
- 架构基线：`docs/architecture/12-code-map-and-boundaries.md`（D1–D12、R1–R10、§9 禁止事项）+ MainAgent 追加的 6 条边界新规。
- 结论先行：**9 个 Screen 文件（主页 1 + 二级 8，覆盖 10 张原图）全部独立成文件、单文件 ≤276 行；contacts 包在 android.jar + Gradle 缓存依赖下 best-effort 编译 0 错误；纯逻辑层 13 个 JUnit4 测试 `OK (13 tests)`。整包 `assembleDebug` 因 FFI 生成物缺失 + 并行模块半成品无法在本环境跑通，标 BLOCKED（见 §6）。**

---

## 0. 逐页状态总览（10 张原图 → 实现）

| # | 原图视图 | 实现文件（`ui/v2/pages/contacts/`） | 数据通道 | 状态 |
|---|---|---|---|---|
| 01 | 通讯录主页 | `ContactsHomeScreen.kt` | `contactFriends()` + `contactGroupConversations` 间接 | REAL（好友真实分组；功能入口为导航） |
| 02 | 新的朋友 | `NewFriendsScreen.kt` | `contactFriendRequests()` + accept/decline | REAL |
| 03 | 仅聊天的朋友 | `OnlyChatScreen.kt` | 无 only_chat/权限投影 | **BLOCKED / UNAVAILABLE**（计数真实为 0，操作禁用，不伪造 1 人） |
| 04 | 群聊 | `GroupChatsScreen.kt` | `contactGroupConversations()`（conversations 过滤 group） | REAL |
| 05 | 通讯录标签 | `ContactsTagsScreen.kt` | `contactFriends().tags` 只读投影 | PARTIAL（只读汇总；新建/编辑无 tag.* 写接口） |
| 06 | 公众号 | `OfficialAccountsScreen.kt` | 无 official 通道 | **BLOCKED / UNAVAILABLE** |
| 07 | 服务号 | `ServiceAccountsScreen.kt` | 无 official 通道 | **BLOCKED / UNAVAILABLE** |
| 08 | 企业联系人 | `EnterpriseContactsScreen.kt` | 无 enterprise 通道 | **BLOCKED / UNAVAILABLE** |
| 09 | 好友资料 Helen | `FriendProfileScreen.kt`（`userId` 参数化） | `contactProfile()` + `contactFriends()` 判星标 + `directConvId()` | REAL（资料/星标/发消息；朋友圈、音视频明确不可用） |
| 10 | 好友资料 AOO凯 | 同上（同一文件，换 `userId`） | 同上 | REAL（男性性别符号/地区按真实字段渲染） |

> 说明：原图 09/10 是同一「好友资料」页的两个参数化实例，按任务要求**一个文件覆盖两张**，故二级页文件数为 8、覆盖截图 9 个二级视图；加主页共 9 个 Screen 文件。

---

## 1. 新增 / 修改文件清单

### 1.1 新增（本任务）

| 文件 | 作用 |
|---|---|
| `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/contacts/ContactsLogic.kt` | 纯 Kotlin 逻辑：分组/索引/群判定/申请状态/近三天分组/搜索/脱敏/标签汇总/性别映射 + 4 个 UNAVAILABLE 原因常量 |
| `.../contacts/ContactsWidgets.kt` | `ContactsStatus` 四态枚举、`ContactsStateHolder` 基类、`ContactsStateBody` 四态容器、搜索栏/索引/底栏/功能行/列表行/白卡/灰带等共享组件 |
| `.../contacts/ContactsHomeScreen.kt` | 01 通讯录主页（功能菜单 6 入口 + 企业带 + 星标带 + A-Z 分组 + 右侧索引 + 底部 Tab + 加号 WxSheet 真实发申请） |
| `.../contacts/NewFriendsScreen.kt` | 02 新的朋友（incoming/outgoing 合并、近三天/三天前、本地搜索、接受/拒绝、已添加进资料） |
| `.../contacts/OnlyChatScreen.kt` | 03 仅聊天（说明原文 + 真实 0 计数 + UNAVAILABLE 原因 + 底部添加/移出禁用） |
| `.../contacts/GroupChatsScreen.kt` | 04 群聊（群会话过滤保序、真实 N 计数、点击进会话） |
| `.../contacts/ContactsTagsScreen.kt` | 05 标签（friends().tags 只读汇总、未标签卡 + 标签组、新建/编辑缺失说明） |
| `.../contacts/OfficialAccountsScreen.kt` | 06 公众号（UNAVAILABLE；字母分组组件备用） |
| `.../contacts/ServiceAccountsScreen.kt` | 07 服务号（UNAVAILABLE） |
| `.../contacts/EnterpriseContactsScreen.kt` | 08 企业联系人（UNAVAILABLE） |
| `.../contacts/FriendProfileScreen.kt` | 09/10 好友资料（参数化 userId；头像/性别/黄星/朋友资料/朋友圈/发消息/音视频） |
| `.../contacts/AccountsShared.kt` | 公众号/服务号共用的字母分组 + 44dp 头像 + 索引组件（备用，当前 UNAVAILABLE 不渲染假条目） |
| `.../ui/v2/navigation/WxDestination.kt` | `ContactId`/`ConversationId` value class + `sealed interface WxDestination` + `toPageAndArg()` 适配旧 WxPage 栈 |
| `.../data/model/ContactsUiModels.kt` | 4 个不可变 UiModel：`ContactFriend`/`ContactFriendRequest`/`ContactGroupConversation`/`ContactProfile` |
| `.../data/mapper/ContactsMappers.kt` | data 层独占 FFI import：`FfiFriend`/`FfiFriendRequest`/`ConversationRow`/`FfiProfile` → UiModel |
| `apps/mobile-android/app/src/test/java/com/wxlike/mobile/ui/v2/pages/contacts/ContactsLogicTest.kt` | 13 个 JUnit4 测试（202 行） |

### 1.2 修改（本任务，仅 5 个既有文件，均为最小接线 / 投影扩展）

| 文件 | 改动 |
|---|---|
| `.../data/CoreRepository.kt` | 新增 4 个投影方法：`contactFriends()`（:350）、`contactFriendRequests()`（:357）、`contactGroupConversations()`（:370）、`contactProfile(userId)`（:374）；顶部加 4 个 mapper import。**未改 FFI 生命周期/网关。** |
| `.../ui/v2/WxNav.kt` | 替换 4 个旧页面 import 为 contacts 新屏；新增 `push(WxDestination)` 重载（:109）；CONTACTS/PROFILE/NEWFRIENDS/OFFICIAL 改指新屏（:164-167），新增 5 个分支（:168-172）。**未改 `pop()`/返回栈语义。** |
| `.../ui/v2/WxTheme.kt` | `OFFICIAL` 标题由「订阅号」改「公众号」（:279）；新增 5 个枚举 `ONLY_CHAT/GROUP_CHAT/CONTACTS_TAGS/SERVICE_ACCOUNT/ENTERPRISE_CONTACTS`（:281-285）。 |
| `.../ui/v2/components/WxIcons.kt` | 在 `object Contacts`（:187）内**原地重画** 7 个 glyph（:192/:214/:230/:250/:267/:298/:312），保留旧 val 名兼容 PagesA 旧引用；新增别名 `OfficialAccount=Subscription`（:293）、`ServiceAccount=ServiceNotify`（:306）。未新建第四套图标。 |
| `.../ui/v2/pages/IntegrationMatrix.kt` | 通讯录/好友资料/新的朋友 3 行证据更新到新文件（:66/:71/:76）；新增仅聊天/群聊/标签/服务号/企业 5 行（:81/:86/:91/:96/:101）；「订阅号」行改名「公众号」并指向新屏（:221）。 |

> 说明：`git status` 中 `PagesA.kt/PagesC.kt/PagesD.kt/PagesE.kt/ChatsPage.kt/ChatScreen.kt` 等显示 M，来自**并行代理 / 分支既有改动**；本任务未对 `PagesA/PagesB/PagesC/PagesD/PagesE` 做任何 Edit/Write。本任务对 `PagesX` 系列零写入。

---

## 2. 逐页实现、数据溯源与空态行为

> 行号均相对 `apps/mobile-android/app/src/main/java/com/wxlike/mobile/`。

### 2.1 通讯录主页（原图 01）
- 页面：`ui/v2/pages/contacts/ContactsHomeScreen.kt:133`；StateHolder `ContactsHomeStateHolder`（同文件，一屏一 Holder）。
- 数据：`repository.contactFriends()`（`ContactsHomeScreen.kt:69` → `CoreRepository.kt:350` → `friends()` 投影）；A-Z 分组/索引由纯逻辑 `groupByInitial`（`ContactsLogic.kt:77`）、`indexLetters`（:88）计算；星标带取 `starred=true`。
- 视觉：6 个功能入口（`ContactsFunctionMenu` :241，图标 `WxIcons.Contacts.*`）、企业联系人带（:266）、右侧字母索引（`ContactsWidgets.kt:127`）、底部 `WxTabBar`（active=CONTACTS）、右上角「+」打开 `WxSheet` 调 `createFriendRequest` 真实发申请（写操作 runCatching，UI 不依赖 FFI 返回类型）。
- 跳转：新的朋友/仅聊天/群聊/标签/公众号/服务号（:244-259）、企业（:271）、好友行 → `FriendProfile(ContactId(friendId))`（:282）。
- 四态：Loading/FAILED 由 `ContactsStateBody`（`ContactsWidgets.kt:59`，主页调用 `ContactsHomeScreen.kt:165`）承接；repo 为空 → Unavailable（`ContactsHomeScreen.kt:168-169`）；无好友 → Empty `WxEmpty`（:180-182）。**不渲染 Anna Chen/周予然/唐一讲等任何截图演示联系人。**

### 2.2 新的朋友（原图 02）
- 页面：`NewFriendsScreen.kt:100`；Holder 同文件。
- 数据：`contactFriendRequests()`（:63 → `CoreRepository.kt:357`，合并 incoming/outgoing 并用 profile 富化名）；近三天/三天前分组 `groupRequestsByRecency`（`ContactsLogic.kt:119`，页面调用 :112）；本地搜索 `filterRequests`（:135）。
- 操作：pending incoming 接受 `acceptFriendRequest`（:76）/拒绝 `declineFriendRequest`（:89），成功后 `load()` 刷新；accepted 行 ↗ 进 `FriendProfile(ContactId(counterpartId))`（:146）。
- 四态：Loading/FAILED/Unavailable 走容器；无申请 → Empty `WxEmpty`（:131）。状态文案 `requestStatusLabel`（`ContactsLogic.kt:102`），不伪造「已添加/过期」。

### 2.3 仅聊天的朋友（原图 03）
- 页面：`OnlyChatScreen.kt:49`。
- 事实：`FfiFriend` 无 only_chat / 朋友权限字段，`friend.permission.*` 写接口未导出；投影为空、计数真实为 0。
- 处理：说明文案按原图展示，Unavailable 原因 `ONLY_CHAT_UNAVAILABLE_REASON`（`ContactsLogic.kt:35`，页面 :72）；底部「添加」「移出」为禁用态（`DisabledBottomAction` :88，调用 :81-82），**绝不按截图伪造「1 个朋友」**。该页无数据通道、属确定性阻塞页，按新规第 4 条以 UNAVAILABLE 为终态（`OnlyChatUiState.status` 默认 UNAVAILABLE，`OnlyChatScreen.kt:32`），采用贴合截图的定制布局而非通用容器；四态枚举与 `ContactsStateBody` 机制在共享层具备，其余 8 个异步 Screen 均接入容器。

### 2.4 群聊（原图 04）
- 页面：`GroupChatsScreen.kt:61`。
- 数据：`contactGroupConversations()`（:47 → `CoreRepository.kt:370` → `conversations()`）；群判定 `isGroupConversation`（`ContactsLogic.kt:91`，kind 含 group 或 members>2）+ `filterGroupConversations`（:98，**保序不按 Unicode 重排**）。
- 视觉：灰带「群聊」、48dp 头像、群名、底部真实「N 个群聊」计数；点击 `OpenChat(ConversationId(conv))`（:104）进真实会话。
- 四态：Loading/FAILED/Unavailable 走容器；无群 → Empty `WxEmpty`（:92）。

### 2.5 通讯录标签（原图 05）
- 页面：`ContactsTagsScreen.kt:65`。
- 数据：`contactFriends()`（:50）→ `buildTagSummary`（`ContactsLogic.kt:187`）汇总「未设置标签的朋友 (N)」与各标签组（真实计数 + 姓名摘要 `summarizeNames` :211）。
- 写缺失：新建/编辑无 `tag.*` FFI，点击仅 toast `TAG_WRITE_UNAVAILABLE_REASON`（:118/:132/:138），**不拿截图 q(17)/36 当数据**。
- 四态：Loading/FAILED/Unavailable 走容器；无好友 → Empty `WxEmpty`（:91）。

### 2.6 公众号（原图 06）/ 2.7 服务号（原图 07）
- 页面：`OfficialAccountsScreen.kt:41`、`ServiceAccountsScreen.kt:41`；均 `ContactsStateBody`（:61）+ `OFFICIAL_UNAVAILABLE_REASON`（`ContactsLogic.kt:40`，页面 :65）。
- 事实：FFI 无 `official/account/article.*`，服务端无公众号/文章路由，无图文媒体平面；按规则归 **Unavailable 并写清缺哪层**，不复制 AbroadRadio/DeepSeek 等截图条目。字母分组 + 44dp 头像 + 索引组件 `AccountsShared.kt` 与纯逻辑已就绪，通道恢复后可直接启用。

### 2.8 企业联系人（原图 08）
- 页面：`EnterpriseContactsScreen.kt:33`；`ENTERPRISE_UNAVAILABLE_REASON`（`ContactsLogic.kt:45`，页面 :46）。
- 事实：FFI 无 `enterprise/contact.*`、服务端无企业联系人路由；Unavailable 写清缺失层，不硬编码截图公司名/姓名/职务。

### 2.9 / 2.10 好友资料 Helen（09）/ AOO凯（10）
- 页面：`FriendProfileScreen.kt:79`，`userId` 参数化（WxNav 以 `nav.current.arg` 传入，`WxNav.kt:165`）。
- 数据：`contactProfile(userId)`（:65 → `CoreRepository.kt:374` → `profile()`）；星标由 `contactFriends()` 只读判定（:67）；`FfiProfile` **无 wxId 字段，故不臆造微信号**。
- 视觉：64dp 头像 + 姓名 + 性别符号（`genderMark` `ContactsLogic.kt:175`，渲染 :151）+ 地区；右上黄星（`WxIcons.Favorites.Star` :163，只读，星标写接口缺失时点击说明）；「朋友资料」「朋友圈」点击明确不可用（无备注/标签/权限写通道、无 moment.* 通道）。
- 发消息：`directConvId(userId)`（:122）→ 非空则 `OpenChat(ConversationId(conv))`（:126）进真实会话；为空诚实 toast（:124）。音视频通话无 call/rtc 通道，toast 不可用。
- 四态：Loading/FAILED/Unavailable（userId 为空或 repo 未就绪）走容器；资料不存在归入 Unavailable 原因；详情页无独立列表 Empty。

---

## 3. 7 个通讯录图标重画对照（`WxIcons.Contacts`，`WxIcons.kt:187`）

全部在**既有公共入口 `WxIcons` 体系内原地重画**，保留旧 val 名（`NewFriend/ChatOnlyFriend/GroupChat/Tag/Subscription/ServiceNotify/Enterprise`）以兼容 `PagesA.kt` 旧引用，新增语义别名。未新建第四套图标，未新增 `WxIconsV4`/`WxBrandIcons` 之外的集合。

| 图标 | 行号 | 重画手法（纯色底板 + 白色实心剪影） |
|---|---|---|
| 新的朋友 `NewFriend` | `WxIcons.kt:192` | 实心半身人 + 右下白圆徽标，EvenOdd 镂空橙加号 |
| 仅聊天的朋友 `ChatOnlyFriend` | :214 | 整块白气泡 + EvenOdd 镂空橙人 |
| 群聊 `GroupChat` | :230 | 前大实心人 + 后右上露一头一肩 |
| 标签 `Tag` | :250 | 朝右实心吊牌 + EvenOdd 镂空孔（24×24 viewport，tint 着色） |
| 公众号 `Subscription`（别名 `OfficialAccount` :293） | :267 | 白色实心打开书 + 上方外弧 |
| 服务号 `ServiceNotify`（别名 `ServiceAccount` :306） | :298 | 两个实心菱形中线重叠相接 |
| 企业联系人 `Enterprise` | :312 | 白气泡 + EvenOdd 镂空蓝人 |

> 说明：标签 glyph 初版使用 vector `group(rotation=135°)`，在本环境 Compose 1.7.6 DSL 下参数名不匹配且独立编译报错；已改为无旋转纯 path 吊牌（与其余 6 个图标同一 `vFill` 体系），`WxIcons.kt` 独立编译 **0 错误**。视觉上为标准朝右吊牌，角度微调留待设计走查。

---

## 4. 导航与路由接线（D3/D8/R6 + 新规第 6 条）

### 4.1 新增强类型目的地（`ui/v2/navigation/WxDestination.kt`）
- `@JvmInline value class ContactId(val value: String)`（:12）、`ConversationId(val value: String)`（:15）。
- `sealed interface WxDestination`（:17）：通讯录 10 个目的地 —— `ContactsHome`(:19)、`NewFriends`(:22)、`OnlyChat`(:25)、`GroupChats`(:28)、`ContactsTags`(:31)、`OfficialAccounts`(:34)、`ServiceAccounts`(:37)、`EnterpriseContacts`(:40)、`FriendProfile(contactId: ContactId)`(:43)、`OpenChat(conversationId: ConversationId)`(:46)。
- `WxDestination.toPageAndArg()`（:63）适配到旧 `WxPage` 枚举栈：通讯录映射 :64-73（`FriendProfile→PROFILE`、`OpenChat→CHAT`，各自只带一种 id）。

### 4.2 需要改 `WxPage` / `WxNav` 的精确位置（文件:行 + 新增枚举名）
1. **`ui/v2/WxTheme.kt:279`**：`OFFICIAL("公众号")` 由「订阅号」改名（枚举名不变，仅 title）。
2. **`ui/v2/WxTheme.kt:281-285`**：新增枚举名 `ONLY_CHAT`、`GROUP_CHAT`、`CONTACTS_TAGS`、`SERVICE_ACCOUNT`、`ENTERPRISE_CONTACTS`。
3. **`ui/v2/WxNav.kt:109`**：新增 `fun push(dest: WxDestination)` 重载（内部 `val (p,a)=dest.toPageAndArg(); push(p,a)`），保留原 `push(WxPage, String?)` 与 `pop()` 返回栈。
4. **`ui/v2/WxNav.kt:164-172`**：`when` 分发 —— `CONTACTS→ContactsHomeScreen`(:164)、`PROFILE→FriendProfileScreen(nav, arg?: "")`(:165)、`NEWFRIENDS→NewFriendsScreen`(:166)、`OFFICIAL→OfficialAccountsScreen`(:167)；新增 `ONLY_CHAT`(:168)、`GROUP_CHAT`(:169)、`CONTACTS_TAGS`(:170)、`SERVICE_ACCOUNT`(:171)、`ENTERPRISE_CONTACTS`(:172)。
5. **未新增** `WxPage.PROFILE`/`CHAT` 枚举（复用既有），好友资料与发消息分别经 `ContactId`/`ConversationId` 强类型进入，不再用裸 `String?` 混塞多种 id。

> 旧 `WxDest(page, arg: String?)` 栈与 46 个既有路由仍保留（D11 不做一次性重写）；通讯录**新增**入口全部走 `WxDestination`，旧栈整体迁移列为 Phase 4 债务（见 §9）。

---

## 5. 纯逻辑层与 JUnit 真跑（D12：简单读取不加 UseCase）

- 纯逻辑：`ContactsLogic.kt`（215 行），全部为无状态顶层函数 / 常量，**未新增 UseCase 类**（grep `class .*UseCase` = 0）。
- 测试：`app/src/test/.../contacts/ContactsLogicTest.kt`（202 行，13 个用例），覆盖分组/索引、群判定保序、申请状态与近三天分组、搜索、脱敏、标签汇总、性别映射等。
- 真跑方式：`kotlin-compiler-embeddable-2.0.21` + `junit-4.13.2` + `hamcrest-core-1.3`，JDK11，先编译 `ContactsLogic.kt + ContactsUiModels.kt + ContactsLogicTest.kt`，再 `org.junit.runner.JUnitCore` 运行。
- 真实输出（agent workspace `contacts-test/junit-output2.txt`）：

```
JUnit version 4.13.2
.............
Time: 0.776

OK (13 tests)
```

> 开发中曾修正 3 个测试预期错误（脱敏星号数、群聊应保序不按 Unicode 排序、短串掩码），最终 13/13 通过。

---

## 6. 编译与验证（含 BLOCKED 说明）

### 6.1 已完成的可复现校验
1. **纯逻辑 + UiModel + JUnit**：编译通过，`OK (13 tests)`（见 §5）。
2. **contacts UI 包 best-effort 编译**：用 `android.jar`（Gradle 8.11.1 transforms）+ `~/.gradle/caches/modules-2` 与 `transforms/*/classes.jar` 全量依赖 + kotlin-compiler-embeddable，对 `main/java` 全部 117 个源文件一起编译。最终结果：
   - `pages/contacts/` 包错误数 **0**；
   - `ui/v2/WxNav.kt` **0**、`ui/v2/WxTheme.kt` **0**、`pages/IntegrationMatrix.kt` **0**、`navigation/WxDestination.kt` **0**、`data/model/ContactsUiModels.kt` **0**、`components/WxIcons.kt` **0**（独立编译 16 个 class）。
3. 编译中发现并修复的**真实缺陷**：`ContactsFunctionRow` 尾 lambda 被 `onClick` 之后的默认参数挤掉（已把 `onClick` 移到参数末位，`ContactsWidgets.kt:184`）；3 个写操作 `runCatching` 显式 `Unit` 以避免 UI 依赖 FFI 返回类型推断；`WxIcons` 的 `group` DSL 兼容问题（改为纯 path）。

### 6.2 整包 assembleDebug：BLOCKED（环境/生成物原因，非本任务页面错误）
- 本环境**无 `gradlew`、无 `gradle` 二进制**，无法跑 `assembleDebug`。
- **FFI 生成源码缺失**：`apps/mobile-android` 下无 `uniffi/wxlike_ffi` 生成的 `.kt`（`find` 为空），导致 `data/CoreRepository.kt`（55 个 Ffi* 未解析）与 `data/mapper/ContactsMappers.kt`（39 个 Ffi* 未解析）报错——这正是 D6 允许的 data 层 FFI import，在 `tools/codegen`/uniffi 生成后可解。
- 并行模块半成品同样阻塞：`pages/money/*`（TransferFlowPage/WalletPage/MoneyCards/RedPacketFlowPage）、`core/WxlikeCore.kt`、`PagesA.kt` 等存在既有错误（最终全量 760 个错误主要为 FFI 缺失级联与并行模块），非通讯录新增文件引入。
- **无模拟器 / 真机**，视觉截图验收（1:1 像素比对）BLOCKED；已用 10 张原图本地副本逐页核对布局、文案、图标语义与数据来源。
- 恢复整包编译需要：① 修复/生成 uniffi FFI 绑定（`compileDebugKotlin` 前置）；② 并行 money 等模块达到可编译；③ 有 Android 设备/模拟器后做截图回归。

---

## 7. 架构边界合规自证（逐条 是/否 + 证据行号）

### 7.1 MainAgent 追加的 6 条新规

| # | 要求 | 结论 | 证据 |
|---|---|---|---|
| 1 | 禁止往 `PagesA.kt`/`PagesD.kt` 新增页面或大块逻辑；10 个二级页全部独立文件（`contacts/*.kt`，≤600 行）；PagesD/B/C 仅最小接线 | **是** | 新页面全部在 `ui/v2/pages/contacts/`（12 个文件，最大 `ContactsHomeScreen.kt` 275 行、`ContactsWidgets.kt` 276 行，均 ≤600）；本任务对 `PagesA/B/C/D/E` **零写入**；接线只在路由 `WxNav.kt`（:109/:164-172），未改 PagesB/C/D。 |
| 2 | `ui/` 禁止新增 `import uniffi.wxlike_ffi.*`；页面只依赖 CoreRepository/UiModel/StateHolder | **是** | `grep -rn "import uniffi" ui/v2/pages/contacts ui/v2/navigation` = **NONE**；UI 仅经 `LocalWxRepository.current`（`ContactsHomeScreen.kt:134` 等）→ `CoreRepository` 投影方法与 `data/model` UiModel；FFI import 仅存在于 data 层 `ContactsMappers.kt`（:8-10 等）。 |
| 3 | 禁止新增 v2 与旧 `ui/AppNav`/`ui/chat`/`ui/conversations`/`ui/login` 交叉引用 | **是** | `grep -rnE "ui\.AppNav|ui\.chat|ui\.conversations|ui\.login|import ...ui\.(chat|conversations|login)" ui/v2/pages/contacts` = **NONE**。 |
| 4 | 每个新页面有 Loading/Empty/Failed/Unavailable 四态；无接口归 Unavailable 并写清缺哪层 | **是** | 共享 `ContactsStatus{LOADING,READY,EMPTY,FAILED,UNAVAILABLE}`（`ContactsWidgets.kt:42`）+ `ContactsStateBody`（:59，LOADING 转圈/FAILED 重试/UNAVAILABLE 文案/READY·EMPTY 内容）；8 个 Screen 调用容器：Home:165、NewFriends:124、GroupChats:84、Tags:82、Profile:98、Official:61、Service:61、Enterprise:42。列表页 Empty：主页 :180、新的朋友 :131、群聊 :92、标签 :91；无通道页 Unavailable 并写明缺失层：公众号/服务号 `ContactsLogic.kt:40`、企业 :45；仅聊天为确定性无通道页，按截图定制 UNAVAILABLE 布局（`OnlyChatScreen.kt:55-84`，原因 :72，底部操作禁用），终态即 UNAVAILABLE（新规第 4 条允许无接口归 Unavailable）。 |
| 5 | 图标仅用 `WxIcons`/`WxIconsV4`/`WxBrandIcons`，禁第四套；重画挂 WxIcons；颜色/间距走 token | **是（图标/颜色）；部分（间距）** | contacts 包图标引用全部为 `WxIcons.*`（grep 无 `WxIconsV4`/`WxBrandIcons`、无新建 object）；颜色 63 处均 `WxColor.*`、裸 `Color(0x)` = 0；**间距仍有 82 处字面 `.dp`**（布局微调，未走 `WxDimen`），列 §9 债务，未新增裸颜色。 |
| 6 | 新增路由独立页面文件 + 单独列出改 `WxPage`/`WxNav` 精确位置（文件:行 + 枚举名）；禁裸 `String?` 塞多种 id | **是** | 见 §4.2（`WxTheme.kt:279/281-285`、`WxNav.kt:109/164-172`）；新路由用 `WxDestination` + `ContactId`/`ConversationId`（`WxDestination.kt:12/15/17/43/46`），无裸 `String?` 混塞。 |

### 7.2 架构决策 D1–D12（`12-code-map-and-boundaries.md` §2.1）

| 决策 | 结论 | 证据 / 说明 |
|---|---|---|
| D1 单 Gradle 模块、包级分层 | 是 | 未拆模块，新代码落在既有 `ui/v2/pages/contacts`、`data/model`、`data/mapper`、`ui/v2/navigation` 包内。 |
| D2 不引入 Hilt，手工 AppContainer | 是 | 经 `LocalWxRepository` CompositionLocal 注入（`ui/v2/WxNav.kt:73` 定义、`WxV2Root` 提供），未加 DI 框架。 |
| D3 不强制 Navigation Compose，用类型化 WxNavigator | 是 | 手写 `WxNav` 返回栈保留，新增 `WxDestination` 强类型入口（`WxNav.kt:109`），未引入 navigation-compose。 |
| D4 Screen 状态用 ViewModel 作 StateHolder，一屏一 VM 一 UiState，不写 BaseViewModel | **部分符合（诚实标注）** | 一屏一 StateHolder + 一不可变 UiState 已达成（9 个 `*StateHolder` + 9 个 `*UiState` data class，基类为轻量 `ContactsStateHolder<S>` `ContactsWidgets.kt:45`，**非 androidx ViewModel**）；因当前 v2 全仓尚无 ViewModel 且 `lifecycle-viewmodel-compose` 未启用，本任务先用 StateFlow 轻量 Holder，D4 字面「ViewModel」迁移列 §9 债务。 |
| D5 `domain` 定义模型/仓库接口，`data` 实现；UI 不依赖 FFI | **部分符合** | UI 零 FFI、UiModel 下沉 `data/model`、映射在 `data/mapper`（`ContactsMappers.kt:18/41/55/64`）已达成；`domain` 稳定模型与仓库接口尚未抽取（当前 UI 依赖具体 `CoreRepository`），按 Phase 1/2 后续迁移。 |
| D6 只有 `data` 可 import `uniffi.wxlike_ffi` | 是 | contacts/navigation UI 包 0 个 uniffi import；FFI import 仅 `data/mapper/ContactsMappers.kt` 与既有 `data/CoreRepository.kt`（data 层）。 |
| D7 一页一文件 + 一 ViewModel(StateHolder) + 一 UiState，≤600 行；列表+索引+搜索同一 Holder | 是 | 9 个 Screen 各 1 个 Holder/UiState（grep：9 UiState、9 具体 Holder）；主页列表+A-Z 索引+搜索同属 `ContactsHomeStateHolder`（`ContactsHomeScreen.kt`），新的朋友列表+搜索同属 `NewFriendsStateHolder`；最大 276 行。 |
| D8 导航 `sealed interface WxDestination` + 强类型 id，禁裸 `String?` | 是（新增路由） | `WxDestination.kt:17`、`ContactId`/`ConversationId`（:12/:15）；旧 `WxDest(page,arg:String?)` 栈保留待 Phase 4，新增入口不走裸 String。 |
| D9 图标只保留公共入口 `WxIcons`，V4/Brand 退内部 | 是 | 通讯录 glyph 全部挂在 `WxIcons.Contacts`（`WxIcons.kt:187`），未开第三/四套；未改 `WxIconsV4`/`WxBrandIcons`。 |
| D10 相机/相册/定位/通话/权限走 `platform.api`，页面不散落 ActivityResult | 是（通讯录线） | contacts 包 `ActivityResult/rememberLauncher/requestPermission/Camera/Gallery` grep = 0；音视频通话无能力时明确 toast Unavailable（`FriendProfileScreen.kt` 通话动作），未散落权限代码。 |
| D11 不做一次性大重写 | 是 | 仅新增独立文件 + WxNav 最小接线 + CoreRepository 投影方法；未回滚/重写 PagesA 等旧文件，旧 `WxDest` 栈保留。 |
| D12 简单读取不加 UseCase | 是 | 0 个 UseCase 类；`ContactsLogic.kt` 为无状态纯函数，仓库简单读取直接调用。 |

### 7.3 目标依赖规则 R1–R10（§5）

| 规则 | 结论 | 证据 |
|---|---|---|
| R1 `ui` 不得 import uniffi | 是 | 见 §7.1-2，contacts/navigation 0 import；本任务未向其它 ui 文件新增。 |
| R2 ui 只依赖 StateHolder/UiModel/Repository 接口 | 是 | 页面依赖 `ContactsStateHolder`、`data.model.*`、`CoreRepository`（经 CompositionLocal）；无 `wxlike.*` 直调。 |
| R3 一 Screen 一文件，建议 ≤600 行 | 是 | 最大 276 行（§1.1）。 |
| R4 一 Screen 一 StateHolder，状态不可变 | 是 | 9 Holder + 9 UiState data class；状态经 `update { copy(...) }` 不可变更新（`ContactsWidgets.kt:45` 基类）。 |
| R5 新页面不得塞进 PagesA-F | 是 | 全部在 `ui/v2/pages/contacts/`；WxNav 仅路由接线。 |
| R6 导航类型化，禁裸 `String?` 参数 | 是（新增） | `WxDestination` + value class id；旧栈迁移见 §9。 |
| R7 图标/颜色/间距来自 token 或既有组件 | 部分符合 | 图标/颜色合规（0 裸 hex、仅 WxIcons/WxColor）；82 处字面 `.dp` 间距待 Phase 4 收口到 `WxDimen`。 |
| R8 新功能不得引用旧 ui/AppNav、ui/chat、ui/conversations、ui/login | 是 | grep = NONE（§7.1-3）。 |
| R9 契约生成物由 tools/codegen 产出、客户端消费 | 不适用（本任务） | 通讯录线未新增契约；当前 FFI 生成物缺失本身是 assembleDebug BLOCKED 根因，未手改生成代码。 |
| R10 每个异步页面 Loading/Empty/Failed/Unavailable 四态 | 是 | 见 §7.1-4；无通道页按规则以 Unavailable 为终态并写明缺失层。 |

---

## 8. MainAgent 五行回执（照抄格式）

```
1. 任务卡已更新架构合规项：是（任务 #7「架构合规：UiModel/Mapper 下沉 + 四态 + 图标扩展 + 回执」已建并随本报告收尾；报告 §7 含 D1–D12/R1–R10/6 条新规逐条自证）
2. 新增/修改文件：
   新增：ui/v2/pages/contacts/{ContactsLogic,ContactsWidgets,ContactsHomeScreen,NewFriendsScreen,OnlyChatScreen,GroupChatsScreen,ContactsTagsScreen,OfficialAccountsScreen,ServiceAccountsScreen,EnterpriseContactsScreen,FriendProfileScreen,AccountsShared}.kt；ui/v2/navigation/WxDestination.kt；data/model/ContactsUiModels.kt；data/mapper/ContactsMappers.kt；src/test/.../contacts/ContactsLogicTest.kt
   修改：data/CoreRepository.kt（+4 投影方法 :350/:357/:370/:374）；ui/v2/WxNav.kt（push(WxDestination) :109 + 分支 :164-172）；ui/v2/WxTheme.kt（OFFICIAL 改名 :279 + 5 枚举 :281-285）；ui/v2/components/WxIcons.kt（Contacts 7 glyph 原地重画 :187-312）；ui/v2/pages/IntegrationMatrix.kt（通讯录行更新 +5 新行 + 公众号改名 :66-101/:221）
3. 是否触碰红线：PagesA/PagesD 大块新增=否（本任务零写入 PagesA/B/C/D/E）；ui 新增 import uniffi=否；新增旧 UI 交叉引用=否；图标第四套=否；仅 data 层 import FFI=是（ContactsMappers/CoreRepository）；路由用 WxDestination 强类型=是（新增入口，旧 WxDest 栈保留待 Phase4）；每页一 VM/一 UiState=是（9 个 StateHolder + 9 个 UiState；为轻量 StateFlow Holder，非 androidx ViewModel，D4 字面迁移见 §9）
4. 10 个二级页四态：新的朋友=齐(Loading/Empty:131/Failed/Unavailable，容器:124)；仅聊天=确定性 UNAVAILABLE 终态(OnlyChatScreen:55-84，原因:72，无 only_chat 层、操作禁用；四态枚举/基类在共享层具备)；群聊=齐(Empty:92，容器:84)；通讯录标签=齐(Empty:91，容器:82，写缺失 toast)；公众号=Loading/Failed/Unavailable(容器:61，Unavailable:65，无 official 层)；服务号=同(容器:61/Unavailable:65)；企业联系人=Loading/Failed/Unavailable(容器:42/Unavailable:46)；好友资料 Helen=Loading/Failed/Unavailable(容器:98，资料不存在归 Unavailable:102)；好友资料 AOO凯=同文件参数化同上；（主页 ContactsHomeScreen 亦四态齐，容器:165、Empty:180）
5. 剩余架构债务：
   a. PagesA.kt 仍含旧 ContactsPage/NewFriendsPage/ProfilePage（禁改、已不被 WxNav 路由），按 Phase 2 拆删；
   b. WxNav 旧 WxDest(page,String?) 栈与 46 路由仍在，通讯录新增走 WxDestination，整体注册表迁移留 Phase 4；
   c. ContactsStateHolder 为轻量 StateFlow 类，未继承 androidx ViewModel（D4 字面），待全仓 ViewModel 化时迁移；
   d. UI 仍依赖具体 CoreRepository，domain 仓库接口/稳定模型接口未抽取（D5），留 Phase 1/2；
   e. contacts 包 82 处字面 .dp 间距待统一到 WxDimen（R7）；
   f. 整包 assembleDebug 被 FFI 生成物缺失 + money 等并行半成品阻塞，无模拟器/真机，截图视觉回归 BLOCKED；
   g. 标签图标去旋转为标准吊牌，角度待设计走查；WxDestination.kt 含并行发现线条目（非本任务），合并时注意归属。
```

---

## 9. 剩余架构债务与拆分计划（不粗暴回滚）

1. **PagesA 旧通讯录三页（ContactsPage/NewFriendsPage/ProfilePage）**：当前 WxNav 已改指 `contacts/` 新屏，旧页成为不可达死代码但因红线禁改而保留。计划：Phase 2 在确认无其它引用后，把 PagesA 内这三段按 `feature/contacts` 拆删（本任务已提供独立替代文件与矩阵证据），删除前用 `grep` 确认无 `ContactsPage/NewFriendsPage/ProfilePage` 引用（当前 WxNav 已移除其 import）。
2. **WxNav 旧 `WxDest(page, arg:String?)` 栈**：通讯录新入口已走 `WxDestination`，但 `push(WxPage,String?)` 与 46 个旧路由仍在。计划 Phase 4 把 `when` 注册表整体替换为 `WxDestination` 注册表，`toPageAndArg()` 作为过渡适配层在迁移完成后删除。
3. **StateHolder → androidx ViewModel（D4）**：当前 `ContactsStateHolder<S>`（`ContactsWidgets.kt:45`）满足一屏一 Holder/不可变 UiState/StateFlow，但非 ViewModel。计划：启用 `lifecycle-viewmodel-compose`，将 9 个 Holder 改为 `ViewModel`（不写 BaseViewModel），UiState 与纯逻辑复用不变。
4. **domain 层抽取（D5）**：`ContactFriend` 等 UiModel 目前在 `data/model`（Phase 1 允许），计划 Phase 2 把稳定模型与 `ContactsRepository` 接口上移到 `domain`，`data` 实现，UI 只依赖接口。
5. **间距 token 收口（R7）**：82 处字面 `.dp` 主要为头像/间距/图标尺寸，计划 Phase 4 统一替换为 `WxDimen` 既有令牌或新增语义令牌；颜色已全部走 `WxColor`。
6. **构建与视觉验收**：待 FFI 绑定生成、money 等并行模块可编译后跑 `assembleDebug`；在模拟器/真机对 10 张原图做截图回归，重点核对主页图标底板色、A-Z 索引、资料页性别符号与星标。

---

## 10. 复现实验命令（摘要）

```bash
# 纯逻辑 + UiModel + JUnit（JDK11，kotlin-compiler-embeddable 2.0.21 + junit4.13.2）
java -cp "$KCP" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -jvm-target 11 \
  -cp "$KCP:$JUNIT:$HAMCREST" -d out \
  main/java/com/wxlike/mobile/ui/v2/pages/contacts/ContactsLogic.kt \
  main/java/com/wxlike/mobile/data/model/ContactsUiModels.kt \
  test/java/com/wxlike/mobile/ui/v2/pages/contacts/ContactsLogicTest.kt
java -cp "out:$KCP:$JUNIT:$HAMCREST" org.junit.runner.JUnitCore \
  com.wxlike.mobile.ui.v2.pages.contacts.ContactsLogicTest
# 结果：OK (13 tests)

# contacts UI best-effort 编译（android.jar + gradle 缓存 jars/transforms，全量 main 源码）
java -cp "$KCP" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -jvm-target 11 \
  -cp "$ANDROID_JAR:$(find ~/.gradle/caches/modules-2 -name '*.jar'; find ~/.gradle/caches/8.11.1/transforms -name classes.jar)" \
  -d outui $(find main/java -name '*.kt')
# 结果：pages/contacts/ 0 错误；WxNav/WxTheme/IntegrationMatrix/WxDestination/WxIcons 0 错误
```

> 本报告所有 `文件:行` 均在最终代码定稿后用 `grep -n` 取真实行号；纯逻辑测试输出存于 agent workspace `contacts-test/junit-output2.txt`。
