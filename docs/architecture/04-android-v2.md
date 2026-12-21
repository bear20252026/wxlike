# 04 · Android v2 端只读架构审计（`apps/mobile-android`）

- 审计日期：2026-12-11
- 审计对象：Android v2 UI 包 `app/src/main/java/com/wxlike/mobile/ui/v2/**`（32 个 `.kt`，44 个页面 Composable）
- 审计方式：**只读静态审计**。未修改 `wxlike-audit` 下任何文件，未 commit/push，未运行 gradle。
- 证据标注约定：
  - **【v2未跟踪】**：文件只存在于用户脏工作树 `/home/user/Doubao/chats/38455306599034882/wxlike-audit`（HEAD `7e0ec8f`，0.4.1），`git status` 为 untracked；行号对应该工作树当前内容。
  - **【main】**：文件存在于只读审计 worktree `/home/user/Doubao/chats/38455306599034882/wt/audit-044`（`origin/main` = `9fe3a6d`，0.4.3）。
  - 跨端文件（桌面 `apps/desktop-web`、服务端 `server`、Rust `crates`）均在 `wt/audit-044`（main）下读取，标注 **【main】**。
- 严重度：P0=数据/安全/崩溃；P1=功能不可用或架构级根因；P2=体验与维护性；P3=整洁度。
- 状态标签：**[已修复]** 表示在被审计的 v2 本地代码中已具备修复；**[仍存在]** 表示问题仍可在代码中证实。

> **基线核实（与任务提示的差异，先读）**
> 1. `origin/main`（`9fe3a6d`，0.4.3）上的 `apps/mobile-android` **没有 `ui/v2` 包**，只有旧版 `ui/AppNav.kt` + `ui/login` + `ui/conversations` + `ui/chat` + `ui/components`【main】。v2 全部 32 个 `.kt` 是 `wxlike-audit` 工作树中的**未跟踪文件**；该工作树 HEAD 为 `7e0ec8f`（0.4.1），另有 16 项在制品改动（`git status -- apps/mobile-android` 可见 `MainActivity.kt`、`app/build.gradle.kts` 等 M 项与 `ui/v2/`、`app/src/test/` 等 ?? 项）。
> 2. 任务提示所称“0.4.3 给 `build.gradle.kts` 加 junit”在 main 上**不成立**：`wt/audit-044` 的 `app/build.gradle.kts` 无任何 `testImplementation`【main】；junit 依赖只出现在脏树未提交改动中（`app/build.gradle.kts:137`【v2未跟踪 WIP】）。`ChatsPageStateTest.kt` 同样是未跟踪文件。
> 3. 因此本报告的“[已修复]”仅指**脏树 v2 代码现状**；这些修复**尚未进入 `origin/main`**，不能视为已发布修复。

---

## 1. 现状架构图

### 1.1 运行时调用链（v2 脏树入口）

```mermaid
flowchart TD
    A["MainActivity.setContent<br/>MainActivity.kt:25-30【v2未跟踪 WIP】"] --> B["WxV2Root()<br/>WxNav.kt:200-208【v2未跟踪】"]
    B --> C["(context.applicationContext as WxlikeApp).container<br/>WxNav.kt:202"]
    C --> D["AppContainer.coreState: StateFlow&lt;CoreState&gt;<br/>AppContainer.kt:41-42【main】"]
    D -->|Ready 才注入 repository| E["WxApp(nav, repository)<br/>WxNav.kt:117-193"]
    E --> F["手写栈 WxNav（mutableStateListOf）<br/>WxNav.kt:79-115"]
    F --> G["when(nav.current.page) 分发 46 个枚举分支<br/>WxNav.kt:137-187"]
    G --> H1["ChatsPage（唯一完整三态）<br/>ChatsPage.kt:71"]
    G --> H2["ChatPage（真实会话，部分接线）<br/>PagesA.kt:108"]
    G --> H3["LoginPage（真实登录/短信/QR）<br/>旧D合集.kt:108"]
    G --> H4["SettingsPage（仅登出接 repo）<br/>旧D合集.kt:1428"]
    G --> H5["其余 40 个页面：静态 UI / wx* demo 数据 / toast"]
    H1 -->|LocalWxRepository| R["CoreRepository<br/>CoreRepository.kt:35-182【main】"]
    H2 --> R
    H3 --> R
    H4 --> R
    R --> W["WxlikeCore（UniFFI 类型化动作层）<br/>WxlikeCore.kt:41-189【main】"]
    R --> GW["CoreGateway（CoreHandle 通用 dispatch/事件，可选）<br/>CoreGateway.kt:39-232【main】"]
    W --> FFI["uniffi.wxlike_ffi.WxlikeClient<br/>（crates/ffi 生成绑定，app/build.gradle.kts:72-76）"]
    GW --> CH["uniffi.wxlike_ffi.CoreHandle<br/>（dispatch/subscribe/poll）"]
    FFI --> RUST["Rust core：client-native / ffi / http-auth / persistence<br/>HTTP（WxlikeCore.kt:35 注释“真实 HTTP/outbox/缓存”）"]
    CH --> RUST
    RUST --> SRV["服务端 server/（identity/media/commerce/calls/... mounts）"]
    GW -.事件帧.-> EV["CoreGateway.events SharedFlow<br/>CoreGateway.kt:43-44（Android UI 无收集方，见 A-17）"]
```

> 传输通道说明：Android Kotlin 侧**只证实了 HTTP**（如分片上传注释 `PUT /api/v1/uploads/{id}/chunks`，`CoreRepository.kt:92`【main】；FFI 全局 10s 超时，`WxlikeCore.kt:35`【main】）。任务提示中的“可能的 UDP/QUIC”在 Android Kotlin 源码中**未发现**；`crates/rtc`、`crates/sfu` 存在于 Rust 侧【main】，但 v2 `CallPage` 不调用任何通话 FFI（`PagesE.kt:682-725`【v2未跟踪】）。QUIC/UDP 传输细节标注为**未验证（需跨域审计 Rust 传输层）**。

### 1.2 module / 包级依赖图

```mermaid
flowchart LR
    subgraph APP[":app 单 module（settings.gradle.kts:28【main】）"]
        direction TB
        MA["MainActivity（脏树 WIP→ui.v2.WxV2Root）"]
        subgraph OLD["旧 UI 树（main 入口，仍编译进 APK）"]
            APPNAV["ui/AppNav.kt（Login/Conversations/Chat 三屏）"]
            LOGIN["ui/login/LoginScreen.kt"]
            CONV["ui/conversations/ConversationListScreen.kt"]
            CHAT["ui/chat/ChatScreen.kt"]
            COMP["ui/components/ConnectionStatusBar.kt, OutboxPanel.kt"]
        end
        subgraph V2["ui/v2（32 kt，未跟踪）"]
            NAV["WxNav.kt / WxTheme.kt"]
            PAGES["pages/PagesA-F + 15 个命名页面"]
            CMP["components/WxComponents.kt 等 7 个文件"]
            MOCK["data/WxMock.kt（19 个 demo 顶层 val）"]
        end
        DI["di/AppContainer.kt（手工 DI）"]
        DATA["data/CoreRepository.kt, ServerConfig.kt, ImageHasher.kt"]
        CORE["core/WxlikeCore.kt, CoreGateway.kt, CoreFailure.kt, CoreModels.kt, ActionIds.kt"]
    end
    FFI["crates/ffi/generated/kotlin（UniFFI 生成，sourceSets 接入 app/build.gradle.kts:72-76）"]
    JNA["net.java.dev.jna:jna:5.14.0@aar（app/build.gradle.kts:132）"]

    MA --> NAV
    MA -.main 上为 AppRoot.-> APPNAV
    NAV --> PAGES
    PAGES --> CMP
    PAGES --> MOCK
    PAGES -->|仅 3 文件| DATA
    APPNAV --> LOGIN & CONV & CHAT
    CONV --> COMP
    CHAT --> COMP
    LOGIN --> DATA
    CONV --> DATA
    CHAT --> DATA
    DATA --> CORE
    DI --> DATA
    DI --> CORE
    CORE --> FFI
    FFI --> JNA
```

要点：

- **单 module**：`settings.gradle.kts:28`【main】只 include `:app`；没有 `data/domain/ui` 分层 module，包结构仅在旧树按 `core/data/di/ui` 分包，v2 是与旧 `ui` 平级的**第二套 UI 树**（`ui/v2/**`），二者互不引用（v2 仅引用 `WxlikeApp`、`CoreRepository`、`CoreState`，见 `WxNav.kt:18-20`【v2未跟踪】）。
- **依赖方向基本正确但未强制**：`ui/v2/pages` → `ui/v2/components`、`ui/v2/data`、`data/CoreRepository`；但页面直接持有 `CoreRepository`（经 `CompositionLocal`，`WxNav.kt:73`），**没有 domain 层、没有 ViewModel**。
- **FFI 绑定是构建期外部产物**：`app/build.gradle.kts:17,72-76,86-110`【v2未跟踪】把 `crates/ffi/generated/kotlin` 作为源码根，并由 `checkFfiBindings` 在 `preBuild` 校验；该目录 gitignored，干净检出无法直接编译（需先跑 `crates/ffi/regenerate.sh`）。

---

## 2. 页面三态矩阵（全表，44 个 v2 页面 Composable）

图例：✓=有显式实现；△=部分/仅局部；—=无；**demo** 列表示该页是否使用 `wx*`/硬编码假数据；**错误渲染**指失败原因是否在 UI 可见；**重试**指是否有用户可点的重试动作。证据行号均为【v2未跟踪】，除特别注明。

### 2.1 一级 Tab 与核心流程

| 页面（Composable，入口） | Loading | Empty | Failed | Ready | demo 兜底 | 错误渲染 | 重试 | 证据（文件:行） |
|---|---|---|---|---|---|---|---|---|
| 聊天列表 `ChatsPage` | ✓ `ChatsLoadingPane` | ✓ `ChatsEmptyPane`（去通讯录/发起会话两动作） | ✓ `ChatsErrorPane`（真实原因+重试） | ✓ `ChatsListPane` | 仅 `repo==null` 时 `buildDemoChatItems()`，`repo!=null` 绝不回退 | ✓（首载失败）；△ 刷新成功后失败被丢弃，见 A-21 | ✓ `refreshKey+=1` | `pages/ChatsPage.kt:71,82-94,131-156,213-250,303-376,438-469` |
| 聊天会话 `ChatPage` | △ 仅首载历史时局部文案 | △ 仅“暂无消息”文本，无动作 | ✗ `historyError` 只写不读（A-04） | ✓ 真实消息+本地乐观气泡 | `repo==null` 用 `wxMessages`；**真实路径标题回退 `wxPerson`**（A-05） | ✗（session/conversations/markRead 失败吞掉；历史失败不渲染） | △ 仅失败气泡本地重试，无历史重拉按钮 | `pages/PagesA.kt:108,140-162,165-172,183-189,250-264,391-398` |
| 通讯录 `ContactsPage` | — | — | — | 仅 demo 列表 | ✓ `wxContactIndex`（`WxMock.kt:116`） | ✗ | ✗ | `pages/PagesA.kt:1126`；`data/WxMock.kt:116` |
| 详细资料 `ProfilePage` | — | — | — | 仅 demo | ✓ `wxPerson(id)`，未知 id 静默回退 `wxPeople.first()`（A-05 链） | ✗ | ✗ | `pages/PagesA.kt:1271`；`data/WxMock.kt:41` |
| 新的朋友 `NewFriendsPage` | — | — | — | 仅 demo+本地 accept 态 | ✓ `wxFriendRequests`（`WxMock.kt:283`） | ✗ | ✗ | `pages/PagesA.kt:1438-1530`；`data/WxMock.kt:283` |
| 发现 `DiscoverPage` | — | — | — | 静态导航宫格 | 静态行（无数据），点击多为 toast | ✗ | ✗ | `pages/PagesB.kt:81-260` |
| 朋友圈 `MomentsPage` | — | △ 有“暂无动态”分支但数据源非空，实际不可达 | — | demo 动态流 | ✓ `wxMoments`（`WxMock.kt:132`），本地点赞态 | ✗ | ✗（“下拉刷新”仅文案，无刷新接线） | `pages/PagesB.kt:261,313-317`；`data/WxMock.kt:132` |
| 短视频 `ChannelsPage` | — | — | — | demo | ✓ `wxVideos`（`WxMock.kt:163`） | ✗ | ✗ | `pages/PagesB.kt:480`；`data/WxMock.kt:163` |
| 订阅号 `OfficialPage` | — | — | — | demo/静态 | ✓ `wxArticles`（`WxMock.kt:237`，消费点见 §4） | ✗ | ✗ | `pages/PagesB.kt:611`；`data/WxMock.kt:237` |
| 我 `MePage` | — | — | — | **硬编码假身份** | ✓ 昵称/ID 写死（A-06） | ✗ | ✗ | `pages/MePage.kt:46,119-121` |
| 登录 `LoginPage` | △ 按钮 busy 态 | — | ✓ 短信/QR/密码错误文案 | ✓ 登录成功 `reset(CHATS)` | ✓ “先逛逛（演示模式）”入口常显（A-26）；QR 伪矩阵（A-18） | ✓ 表单内错误 | ✓ QR 轮询“重试轮询”`qrRetryKey` | `pages/旧D合集.kt:108,139-190,336-369,410-417,563-586,720-776` |

### 2.2 搜索 / 内容 / 工具

| 页面 | Loading | Empty | Failed | Ready | demo 兜底 | 错误渲染 | 重试 | 证据 |
|---|---|---|---|---|---|---|---|---|
| 搜索 `SearchPage` | — | ✓ `WxEmpty("没有找到相关内容")`（仅本地 demo 过滤） | — | 本地结果 | ✓ `wxMessages/wxChats/wxPeople/wxArticles`，结果可跳进真实 ChatPage（A-19） | ✗（无网络请求） | ✗ | `pages/PagesC.kt:151,156-190,237-248` |
| 扫一扫 `ScanPage` | — | — | — | 静态/ toast | 静态 UI | ✗ | ✗ | `pages/PagesC.kt:357` |
| 文章 `ReadingPage` | — | — | — | demo 正文 | ✓ `readingBodyDemo`（`PagesC.kt:458`）+ `wxArticles` | ✗ | ✗ | `pages/PagesC.kt:458,466` |
| 位置共享 `LocationPage` | — | — | — | 静态 | 静态 UI | ✗ | ✗ | `pages/PagesC.kt:562` |
| 小程序 `MiniPage` | — | △ 空态文案（demo 列表） | — | demo | ✓ `wxMiniApps`（`WxMock.kt:172`） | ✗ | ✗ | `pages/PagesC.kt:75-87`；`data/WxMock.kt:172` |
| 我的状态 `StatusPage` | — | — | — | 静态/demo | 无 repo | ✗ | ✗ | `pages/旧D合集.kt:808` |
| 我的二维码 `MyCodePage` | — | — | — | 静态/demo | 无 repo（二维码为本地绘制，未接服务端） | ✗ | ✗ | `pages/旧D合集.kt:916` |
| 收藏 `FavoritesPage` | — | ✓ `WxEmpty`（demo 列表为空时） | — | demo | ✓ `wxFavorites`（`WxMock.kt:187`） | ✗ | ✗ | `pages/旧D合集.kt:1026,1093-1094`；`data/WxMock.kt:187` |
| 卡包 `CardsPage` | — | ✓ `WxEmpty` | — | demo | ✓ `wxCards`（`WxMock.kt:198`） | ✗ | ✗ | `pages/旧D合集.kt:1181,1186-1196`；`data/WxMock.kt:198` |
| 表情 `StickersPage` | — | △ 空文本 | — | demo | ✓ `wxStickers`（`WxMock.kt:205`） | ✗ | ✗ | `pages/旧D合集.kt:1269`；`data/WxMock.kt:205` |

### 2.3 服务 / 资金 / 通话

| 页面 | Loading | Empty | Failed | Ready | demo 兜底 | 错误渲染 | 重试 | 证据 |
|---|---|---|---|---|---|---|---|---|
| 服务 `WalletPage` | — | — | — | **假余额** | ✓ `wxWalletDemoBalance="12,860.24"`（A-07） | ✗ | ✗ | `pages/PagesE.kt:71,80,458` |
| 收付款 `PayPage` | — | — | — | 演示态 | 全 toast，资金写操作禁用/不伪造成功（文件头注释 `PagesE.kt:60-64`） | ✗ | ✗ | `pages/PagesE.kt:380` |
| 转账 `TransferPage` | — | — | — | 演示态 | 同上（`PagesE.kt:62-64`） | ✗ | ✗ | `pages/PagesE.kt:492` |
| 红包 `RedPacketPage` | — | — | — | 演示态 | 同上 | ✗ | ✗ | `pages/PagesE.kt:601` |
| 视频通话 `CallPage` | — | — | — | 本地假计时 | ✓ 硬编码 “Anna Chen”+`LaunchedEffect(Unit)` 计时（A-20） | ✗（自陈“不会真实接通” `PagesE.kt:722`） | ✗（挂断仅 `nav.pop()`） | `pages/PagesE.kt:682-725` |
| 支付消息 `PaymentChatPage` | — | — | — | 静态卡片 | 无 repo | ✗ | ✗ | `pages/PaymentChatPage.kt:59` |

### 2.4 发现/内容 v3 新增页

| 页面 | Loading | Empty | Failed | Ready | demo 兜底 | 错误渲染 | 重试 | 证据 |
|---|---|---|---|---|---|---|---|---|
| 动态主页 `MomentsHomePage` | — | — | — | 静态 | 全部 `toast("演示数据")` | ✗ | ✗ | `pages/PagesF.kt:63,103-153` |
| 小店与卡包 `ShopCardsPage` | — | — | — | 本地搜索态+静态 | 全部 toast（`PagesF.kt:236-386`） | ✗ | ✗ | `pages/PagesF.kt:216-220` |
| 贴图作品 `StickerWorkPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/PagesF.kt:551` |

### 2.5 设置 / 二级页（15 个命名页面，全部无 repo、无三态）

| 页面 | Loading | Empty | Failed | Ready | demo 兜底 | 错误渲染 | 重试 | 证据 |
|---|---|---|---|---|---|---|---|---|
| 设置 `SettingsPage` | — | — | — | 静态列表+**硬编码路由状态表**（REAL 3 / PARTIAL 23 / DEMO 4，`旧D合集.kt:1509-1540`） | ✓ `wxSettings`（`WxMock.kt:247`）；登出接 repo 但吞错（A-10） | ✗（登出失败不可见） | ✗ | `pages/旧D合集.kt:1428,1489-1494,1509-1540` |
| 聊天信息 `GroupInfoPage` | — | — | — | 静态成员网格 | 静态 `WxMemberGrid`，操作 toast | ✗ | ✗ | `pages/GroupInfoPage.kt:43` |
| 其他功能 `SettingsOtherPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/SettingsOtherPage.kt:23` |
| 聊天记录管理 `ChatHistoryPage` | — | — | — | 静态卡片+确认弹窗 | “清空”仅 toast“未实际清空” | ✗ | ✗ | `pages/ChatHistoryPage.kt:57,97-105` |
| 音视频通话 `AvCallSettingsPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/AvCallSettingsPage.kt:35` |
| 聊天设置 `ChatSettingsPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/ChatSettingsPage.kt:41` |
| 更多 `MoreSettingsPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/MoreSettingsPage.kt:22` |
| 存储空间 `StoragePage` | — | — | — | **硬编码容量** | ✓ “9.8 GB/4.0 GB/3.4 GB/807.7 MB/1.5 GB/189.2 MB”（A-08） | ✗ | ✗ | `pages/StoragePage.kt:48,108-184` |
| 朋友权限 `FriendPermissionsPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/FriendPermissionsPage.kt:35` |
| 界面与显示 `DisplaySettingsPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/DisplaySettingsPage.kt:20` |
| 通知 `NotificationSettingsPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/NotificationSettingsPage.kt:27` |
| 个人信息与权限 `PrivacyPermissionsPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/PrivacyPermissionsPage.kt:30` |
| 账号安全 `AccountSecurityPage` | — | — | — | 静态 | toast | ✗ | ✗ | `pages/AccountSecurityPage.kt:38` |
| 个人资料 `ProfileEditPage` | — | — | — | 静态表单 | 全部行 toast“演示模式”，不弹选图 | ✗ | ✗ | `pages/ProfileEditPage.kt:41,57-145` |

> 矩阵结论：**44 个页面中仅 `ChatsPage` 具备完整 Loading/Empty/Failed/Ready 状态机；`ChatPage` 与 `LoginPage` 为局部接线；其余 41 个页面无任何异步三态建模**（无 `LaunchedEffect`/`rememberCoroutineScope`/`repo` 引用，全 v2 仅 `ChatsPage.kt`、`PagesA.kt`、`旧D合集.kt` 三文件出现 `LocalWxRepository`/`repo`，见 §4）。

### 2.6 对照：main 旧版三屏（`wt/audit-044`【main】，仍在同一 module 编译）

| 旧页面 | Loading | Empty | Failed | Ready | demo 兜底 | 错误渲染 | 重试 | 证据 |
|---|---|---|---|---|---|---|---|---|
| 登录 `LoginScreen` | △ busy | — | ✓ 表单 error/info | ✓ 登录成功 | 无 | ✓ | △ 可再次提交 | `ui/login/LoginScreen.kt:66-80` |
| 会话列表 `ConversationListScreen` | ✓ | △ 纯文本空态（无动作） | ✓ 错误条+重试 | ✓ 列表+下拉刷新+分页 | 无 | ✓ | ✓ | `ui/conversations/ConversationListScreen.kt:85,107-124,190-210` |
| 聊天 `ChatScreen` | ✓ | △ 空消息落到空 `LazyColumn` | ✓ 历史失败+重试 | ✓ 消息+乐观气泡+分页 | 无 | ✓ | ✓（历史/失败气泡） | `ui/chat/ChatScreen.kt:116,218-226,324-347` |

旧版三屏的三态完成度反而高于 v2 的大多数页面；v2 是“视觉 1:1 还原 + 少量真实接线”的并行 UI，而非旧版的渐进替换。

---

## 3. 问题登记表

> ID 从 `A-01` 起。补丁债=是 表示该问题属于“为让界面看起来有东西/先跑通”而叠加的临时兜底，后续必须以状态模型/契约客户端根治。

| ID | 现象 | 根因 | 影响 | 严重度 | 证据（文件:行） | 补丁债 | 根治方式 |
|---|---|---|---|---|---|---|---|
| A-01 | v2 全量无 ViewModel、无 UI 状态层；44 个 Composable 直接 `remember` 状态并调 `CoreRepository`；`lifecycle-viewmodel-compose` 依赖已声明但零使用 | 没有 data/domain/ui 分层，页面即状态持有者 | 状态不可测、切页/重建即丢、业务逻辑与 Compose 耦合 | P1 | `ui/v2/**` 无 `viewModel` 引用（grep 零命中）；`app/build.gradle.kts:120`【v2未跟踪】 | 否（架构缺失） | 引入 `UiState<T>` + 每屏 ViewModel，见 §9 |
| A-02 | 手写导航栈 `WxNav` 用 `remember { WxNav() }`，无 `rememberSaveable`/`SavedStateHandle`；进程重建、旋转、深色/字号变更后栈丢失并恒回登录页 | 导航状态只存于 Composition 内存；Manifest 未声明 `configChanges` | 用户导航位置/输入/滚动在配置变更或进程回收后丢失 | P1 | `ui/v2/WxNav.kt:79-115,119,205`；全 v2 与 main 模块 `rememberSaveable` 零命中；`AndroidManifest.xml:31-39`【main】 | 否 | 迁 Navigation-Compose 或自管可保存栈 + `SavedStateHandle`，见 §9 |
| A-03 | 除 ChatsPage 外 43 个页面无 Loading/Empty/Failed/Ready 建模；Contacts/Me/NewFriends/朋友圈/收藏/卡包/设置等为静态或 demo | 视觉还原优先，数据层未铺开；缺统一 UI 状态契约 | 白屏/假数据/错误不可见的范式风险在其余页面系统性存在（本审计最重要结论） | P1 | 矩阵 §2；全 v2 仅 3 文件引用 repo：`ChatsPage.kt:72`、`pages/PagesA.kt:141`、`pages/旧D合集.kt:109` | 是（demo 兜底掩盖未建模） | 统一 `UiState<T>` 与三态组件，逐页接入，见 §9 |
| A-04 | ChatPage 历史加载失败 `historyError` 只赋值、从不渲染；`session()/conversations()/markRead()` 的 `runCatching{}.onSuccess{}` 无 `onFailure`，异常被吞 | 只写了成功分支，失败分支未接 UI；无统一错误通道 | 历史失败时用户看到空白/旧 demo，且无重试；会话标题/已读状态失败无感知 | P1 | `pages/PagesA.kt:126,144,145-153,160`（`historyError` 全文仅 3 处赋值，无读取） | 是（空失败分支） | 失败并入 `UiState.Failed`，提供重试；禁止无 `onFailure` 的 `runCatching` |
| A-05 | ChatPage 真实路径在会话标题缺失/`conversations()` 失败时回退 demo 人名 `wxPerson(chatId).name`，而 `wxPerson` 对未知 id 静默返回 `wxPeople.first()` | 用本地假数据兜底“标题没拿到”，未区分“加载中/失败/不存在” | 真实聊天页显示“Anna Chen”等假联系人，数据误导 | P1 | `pages/PagesA.kt:183-189`；`data/WxMock.kt:41` | 是（假数据兜底） | 标题只来自真实 `ConversationRow.title`；缺失时显示 `chatId` 或“未知会话”，失败走 Failed |
| A-06 | 已登录用户进入“我”Tab 仍看到硬编码“用户昵称 / ID：wxlike_00000000” | MePage 未接 `session()`/repo，直接写死展示 | 真实账号身份被假身份覆盖，用户误以为登录的是演示号 | P1 | `pages/MePage.kt:46,119-121` | 是（写死占位） | 接 `CoreRepository.session()`，`UiState<SessionInfo>` 渲染 |
| A-07 | 钱包/收付款/转账/红包全为演示态：`wxWalletDemoBalance="12,860.24"` 硬编码并展示，资金写操作仅 toast；`CoreRepository` 无任何 wallet 方法 | commerce.* 未进 FFI 导出（文件头自陈 EE-2），UI 先用假余额占位 | 用户看到虚构资产；资金功能不可用且无“未开通”明确态 | P1 | `pages/PagesE.kt:60-66,71,80,458`；`data/CoreRepository.kt:35-182`【main】（无 wallet）；服务端 `server/src/commerce_mount.rs:95-102`【main】 | 是（假余额） | FFI/action 导出 wallet.* 后接真实状态；未接入前显式“功能未开放”而非假余额 |
| A-08 | 存储空间页展示硬编码容量（9.8GB/4.0GB/3.4GB/807.7MB/1.5GB/189.2MB），桌面端已有真实 `storageStatus/cacheClear` | Android 未接 storage action，UI 用设计稿数字填充 | 存储数据完全虚构；清理动作无效果 | P2 | `pages/StoragePage.kt:48,108-184`；桌面 `apps/desktop-web/src/win/service/app-service.ts:1714-1730`【main】 | 是（设计稿假数） | 接 `storage.*` action；未接前禁用并标注 |
| A-09 | 401/Token 过期无会话级处理：`CoreFailure.Unauthorized` 已在 core 分类，但 v2 仅把异常转成字符串显示，无跳登录/刷新；Android 无 refresh token 调用 | 错误分类未接到导航/会话状态；`CoreRepository` 未暴露 refresh | token 过期后用户停留在失败页，无法自动恢复；服务端 `/api/auth/refresh` 已存在却未被 Android 使用 | P1 | `core/CoreFailure.kt:17,48,63-64`【main】；`pages/ChatsPage.kt:89,256-257`；`data/CoreRepository.kt:133-139`【main】；`server/src/identity_mount.rs:108`【main】 | 否（缺会话编排） | **【#685 已改为 FFI 统一刷新（2026-12）】** 旧 Kotlin 重复胶水 `SessionRefreshCoordinator`/`HttpSessionRefreshGateway`/`SessionRefreshGateway` 已删除；刷新统一走 FFI `WxlikeClient.refresh_session()`（权威 `POST /api/sessions/refresh`，单飞/轮换状态机在 `client-core::refresh_kernel`，服务端路由 `crates/platform/src/sessions.rs:19`），冷启动从 Keystore 恢复的完整凭证经新增 `set_session_credentials(access, refresh, expires_at_ms)`（`InjectRestored` 状态机变体）注入 FFI 三内存槽；`AppContainer.refreshSessionAfterUnauthorized()` 在 `appScope.async` 内先补注入旧凭证再刷新，按 `refreshed/logout_required/retryable` 覆盖加密落盘/清会话/保留凭证。运行期 401 由 `SessionExecutor.withSessionRetry`→`SessionRequestRetry` 捕获后调统一 FFI 刷新并重试原请求恰好一次；冷启动经 `SessionRestoreCoordinator` + `SessionTokenInjector.injectCredential` 恢复（见 §7.2 #685 块）。被删 Kotlin 测试的关键回归迁至 Rust（`refresh_kernel` 单元测试 + `crates/ffi/tests/session_restore.rs`、`call_favorites.rs`）。注：FFI 类型化层内部 HTTP 仍无全局拦截器，写路径依赖 Rust outbox/幂等键。 |
| A-10 | 登出失败被吞且无条件跳登录：`scope.launch { runCatching { repo?.logout() }; nav.reset(LOGIN) }`；`AppContainer.coreState` 不随登出迁移，`repository` 仍被注入，`WxlikeCore.liveState` 残留 | 登出被当成“导航动作”而非“会话状态迁移”；无失败分支 | 服务端会话可能未注销、本地凭据/内存状态残留，UI 却已回到登录页 | P1 | `pages/旧D合集.kt:1489-1494`；`ui/v2/WxNav.kt:203-204`；`di/AppContainer.kt:41-54`【main】；`core/WxlikeCore.kt:43-45,65`【main】 | 是（runCatching 空结果） | 登出走 `UiState`/会话边界：成功后再 reset，失败提示并保留现场；同步 coreState |
| A-11 | v2 入口 `WxV2Root` 只判 `CoreState.Ready`；`Loading/Failed` 都退化为 `repository=null`，登录页直接出现“演示模式”入口，无核心加载/失败重试 UI | 核心状态机在 v2 入口被简化为二元（Ready/其他） | 核心打开失败时用户进入 demo 而非看到真实错误与重试 | P1 | `ui/v2/WxNav.kt:200-208`；`di/AppContainer.kt:18-22,60-83`【main】 | 是（忽略 Failed） | 入口渲染 `CoreState` 三态：Loading 进度、Failed 重试 `openCore()`、Ready 进 WxApp |
| A-12 | Token 存储安全：Kotlin 侧无 EncryptedSharedPreferences/Keystore 封装（依赖清单无 security-crypto），`ServerConfig` 只存 URL/deviceId；Rust 侧 `secrets.tsv` 明文后端被源码自警“仅适合开发/调试”，token/refresh 另落 SQLite meta | 凭据持久化在 Rust core，Android 壳未做加密封装；`WxlikeClient` 走独立 dbPath | 本地凭据在 root/备份场景下可被读取；`allowBackup=false` 仅部分缓解 | P1 | `app/build.gradle.kts:112-138`【v2未跟踪】；`data/ServerConfig.kt:21,44-54`【main】；`crates/ffi/src/core_handle.rs:598-609`【main】；`crates/client-native/src/core.rs:58`【main】；`crates/ffi/src/client/mod.rs:1178-1184`【main】；`AndroidManifest.xml:23`【main】 | 否（跨域安全加固） | Android 侧 Keystore 加密包装或强制 Rust 内存后端 `open_with_secrets`；补安全测试 |
| A-13 | FFI 契约 `unread=-1` 表示“未读未知”，Android 映射时 `coerceAtLeast(0)` 折叠成 0，UI 无法区分“0 未读”与“查询失败” | 字段语义在 UI mapper 被抹平 | 会话列表在未读查询失败时显示假绿“0”，误导用户 | P2 | `crates/ffi/src/types.rs:26-28`【main】；`crates/ffi/src/client/mappers.rs:111-112`【main】；`pages/ChatsPage.kt:426` | 是（coerce 兜底） | 保留 `-1`/可空语义，UI 显示“未读未知”或不显示角标 |
| A-14 | 会话行缺 `last_message/updated_at`，Android 用“群聊·N人/单聊/发送队列 N 条”合成预览、`time=""`；桌面投影字段更丰富 | FFI `ConversationRow` 仅 6 字段，服务端 `conv.list` 经 mapper 裁剪 | 列表无真实最后消息与时间，跨端体验不一致 | P2 | `crates/ffi/src/types.rs:21-31`【main】；`pages/ChatsPage.kt:411-432`；桌面 `apps/desktop-web/src/win/service/app-service.ts:741,891`【main】 | 是（合成预览） | 服务端/FFI 补 last_message、last_sent_at；Android 直接渲染 |
| A-15 | 切 Tab/返回即销毁页面组合：`switchTab` 先 `popToRoot()` 再替换栈底，`WxApp` 只组合当前页；无状态保存/缓存 | 手写导航无 backstack 状态保持 | 切走再回来列表重新 Loading、滚动位置/输入丢失，请求重复发起 | P2 | `ui/v2/WxNav.kt:105-108,137-187`；`pages/ChatsPage.kt:79-90` | 否 | 导航栈 + 页面状态保存（ViewModel/`rememberSaveable`），见 §9 |
| A-16 | 配置变更与深色模式：Manifest Activity 无 `configChanges`；v2 无暗色主题（无 `isSystemInDarkTheme`/`MaterialTheme` 包装，颜色硬编码 `WxColor`） | 未声明配置处理、未做主题抽象 | 旋转/字号/深色切换重建 Activity 并丢状态；深色模式不可用 | P2 | `AndroidManifest.xml:31-39`【main】；`ui/v2/WxTheme.kt`（无 `fun WxTheme`/`MaterialTheme`）；`ui/v2/WxNav.kt:136` | 否 | 主题 token 化 + 配置变更状态保存；或声明 `configChanges` 并自行处理（不推荐作为唯一手段） |
| A-17 | v2 不渲染连接状态条与 outbox 面板：旧版 `ConnectionStatusBar`/`OutboxPanel` 未被 `WxApp` 引用；ChatPage 仅用 toast 汇总 outbox | v2 视觉稿未包含状态条，能力未迁移 | 离线/重连/待发队列对用户不可见，发送失败仅靠气泡 | P2 | `ui/components/ConnectionStatusBar.kt:31-43`【main】；`ui/components/OutboxPanel.kt:39-62`【main】；`pages/PagesA.kt:314-334`；`ui/v2/WxNav.kt:132-135` | 是（toast 替代面板） | v2 接入连接态条 + outbox 面板或等价 VM 状态 |
| A-18 | 扫码登录页用确定性伪随机矩阵 `WxQrPlaceholder` 冒充二维码视觉，不可被另一台设备扫描；真实建票/轮询/兑换同时存在 | 设计稿需要二维码视觉，但 Android 未接真实可编码载荷 | 用户误以为可扫码；发起端登录流程在“扫码”语义上不完整 | P2 | `pages/旧D合集.kt:563-586,720-776`；真实轮询 `pages/旧D合集.kt:152-183`；`data/CoreRepository.kt:160-167`；服务端 `server/src/discovery_mount.rs:109`【main】（`/api/v1/qr` 未被 Android 调用） | 是（视觉占位） | 用真实 qr 内容生成 QR 位图（或明确“请在已登录设备确认”并禁用伪矩阵） |
| A-19 | 搜索页仅过滤本地 demo 数据，结果点击 `nav.push(CHAT, demoId)` 进入真实 ChatPage，经 A-05 链显示假标题 | 搜索未接 `messaging.*`/`relations.*`，demo id 与真实会话 id 混用 | 用户从“搜索结果”进入不存在的真实会话，看到假人名/空历史 | P2 | `pages/PagesC.kt:156-190,247`；`pages/PagesA.kt:183-189` | 是（demo 结果可跳转真实页） | 搜索接真实 action；demo 结果不得进入真实路由 |
| A-20 | 视频通话页为本地假计时（`LaunchedEffect(Unit)` 无限 `delay`）+ 硬编码 “Anna Chen”，自陈媒体面未接入；服务端与桌面已有通话能力 | `call.*` 未进 Android FFI（文件头自陈 SE-3/EE-2） | 用户进入“视频通话”看到假通话界面，无真实音视频 | P2 | `pages/PagesE.kt:60-66,682-725`；`server/src/calls_mount.rs:35-50`【main】；桌面 `apps/desktop-web/src/shell/core-contract.ts:264-272`【main】 | 是（假通话页） | 接 `call.*`/RTC 或在未接入前显示“功能未开放”，移除假计时 |
| A-21 | ChatsPage 刷新成功但已有旧列表时，刷新失败被状态机丢弃：`resolveChatsUiState` 仅在 `items==null` 时给 Failed，Ready 分支不渲染 `realError` | 状态机把“首载失败”与“后台刷新失败”混为一个 error 槽 | 弱网下刷新失败无任何提示，用户以为列表是最新 | P2 | `pages/ChatsPage.kt:82-90,151-155,240-250` | 否 | 增加 `refreshError` 槽与顶部轻提示/重试 |
| A-22 | 新旧两套 UI 树在同一 module 并存且都编译：main 旧 `AppRoot` 与脏树 `WxV2Root` 并行；v2 不引用旧 `ui` 包，旧屏仍进 APK | 迁移期双轨，未做 sourceSet/feature 拆分 | 包体增大、维护双份、入口切换靠未提交 WIP | P2 | `MainActivity.kt:11,25-30`【v2未跟踪 WIP】；`ui/v2/WxNav.kt:18-20`；`app/build.gradle.kts:72-76`【v2未跟踪】 | 否 | 迁移完成后删除旧树或拆 `:ui-legacy`/`:ui-v2` module |
| A-23 | 构建工程化缺口：单 module、无分层 module、无版本目录/依赖锁、版本硬编码、无 lint/detekt/ktlint、仓库无 `gradlew` 脚本（仅 wrapper properties） | 原型阶段工程化未补齐 | 依赖漂移、静态质量门禁缺失、干净环境构建步骤繁琐 | P2 | `settings.gradle.kts:28`【main】；`build.gradle.kts:3-6`【main】；`app/build.gradle.kts:113-137`【v2未跟踪】；`gradle/wrapper/gradle-wrapper.properties`【main】（无 `gradlew`） | 否 | 版本目录 + 依赖锁 + lint/detekt + 提交 wrapper jar/gradlew |
| A-24 | 测试覆盖近乎为零：main 9fe3a6d 的 Android 模块无任何测试依赖；唯一 8 例 `ChatsPageStateTest` 与 junit 依赖均为脏树未跟踪/未提交；无 androidTest/Compose UI 测试/Robolectric | 此前模块零测试；0.4.3 修复以纯 JVM 单测兜底但未入库 | 三态/契约/导航回归无自动化保护；测试产物（`build/test-results/...xml`，8/0/0，2026-12-10）未提交 | P2 | `app/build.gradle.kts`【main】（无 testImplementation）；`app/src/test/java/.../ChatsPageStateTest.kt:34-152`【v2未跟踪】；`app/build.gradle.kts:137`【v2未跟踪】 | 否 | 测试入库 + ViewModel/契约/UI 测试分层，见 §9.4 |
| A-25 | 死代码/空组件：`WxStateBanner` 是空实现且零调用；`WxStubPage` 零调用且注释“不应出现在最终包内”；`wxDiscoverFeed`、`wxServicesGrid` 无消费者 | 原型迭代残留 | 误导后续开发者以为有状态条/占位页能力 | P3 | `components/WxComponents.kt:749-756,1003-1008`；`data/WxMock.kt:159,212` | 否 | 删除或补实现 |
| A-26 | 登录页“先逛逛（演示模式）”入口在 core 已 Ready 时仍常显，文案误导；点击后 `CompositionLocal` 仍提供真实 repo，实际进入真实 ChatsPage | 演示入口未按 `repo==null` 条件收敛 | 用户以为进入离线 demo，实际发起真实请求 | P3 | `pages/旧D合集.kt:410-417`；`ui/v2/WxNav.kt:132-135,204` | 是（常显入口） | 仅 `repo==null` 时显示并明确“演示数据” |
| A-27 | 生命周期清理无 Android 调用方：`WxlikeApp` 无 `onTerminate`，`AppContainer.close()`、`WxlikeCore.close()`、`CoreGateway.close()` 均无调用 | Application 级单例随进程存活，未接生命周期 | 测试/重建/多进程场景下 FFI 句柄与协程作用域泄漏（正常进程死亡由系统回收，影响有限） | P3 | `WxlikeApp.kt:7-14`【main】；`di/AppContainer.kt:85-92`【main】；`core/WxlikeCore.kt:178-180`【main】；`core/CoreGateway.kt:186-195`【main】 | 否 | 接 `onTerminate`/测试关闭钩子；或明确进程级单例不关闭的契约 |
| A-28 | **[已修复]** ChatsPage 白屏三件套（`realItems==null` 无条件回退 demo、成功 0 条渲染纯白、`realError` 只赋值不渲染）已在脏树 v2 修复为显式状态机；但**仅修了 ChatsPage 一个页面**，其余 43 页仍命中 A-03/A-04/A-05 等范式问题 | 单页补丁未沉淀为跨页范式 | 修复未推广，同类白屏/假数据在其他页面仍存在 | P1（残留） | `pages/ChatsPage.kt:82-94,213-250,303-376`；`app/src/test/.../ChatsPageStateTest.kt:49-152`【v2未跟踪】 | 是（单页补丁债） | 抽 `UiState<T>` 与通用三态组件，逐页迁移，见 §9 |

---

## 4. demo 兜底 / 假数据清单（`buildDemo*` 与全部 `wx*` 函数/顶层值）

### 4.1 函数级 demo 生成点

| 符号 | 位置 | 内容 | 调用点 | 是否污染真实路径 |
|---|---|---|---|---|
| `buildDemoChatItems()` | `pages/ChatsPage.kt:438-469`【v2未跟踪】 | 在 `wxChats` 上补“订阅号/服务通知”假行 | 仅 `ChatsPage.kt:93`，且 `repo==null` 才构造（`remember(repo)`） | **否（已正确隔离）**；`repo!=null` 时 `demoItems=emptyList()`（`ChatsPage.kt:93`） |
| `wxPerson(id)` | `data/WxMock.kt:41`【v2未跟踪】 | 按 id 查 demo 联系人，**未知 id 静默 `?: wxPeople.first()`** | `pages/PagesA.kt:189`（ChatPage 标题回退）、`pages/PagesA.kt:1273`（ProfilePage） | **是（真实路径污染）**：ChatPage 在 `repo!=null` 但标题缺失/会话查询失败时调用（A-05） |
| `readingBodyDemo` | `pages/PagesC.kt:458`【v2未跟踪】 | 文章正文假数据 | `ReadingPage`（`PagesC.kt:466`） | 否（ReadingPage 本就无 repo，纯演示页），但页面无“演示”标识 |
| `wxQrMatrix(seed,n)` / `WxQrPlaceholder` | `pages/旧D合集.kt:563-586,720-776`【v2未跟踪】 | 确定性伪随机二维码矩阵（非可扫描编码） | `LoginPage` QR 表单 `旧D合集.kt:759` | **是（视觉污染）**：真实登录流程中也渲染该伪矩阵（A-18） |
| `wxWalletDemoBalance` | `pages/PagesE.kt:71`【v2未跟踪】 | 私有常量 `"12,860.24"` | `WalletPage` `PagesE.kt:458` | **是（展示层污染）**：WalletPage 不持有 repo，任何登录态都显示假余额（A-07） |
| `AboutDemoSheet` | `pages/旧D合集.kt:1584`【v2未跟踪】 | “关于/演示”底部弹层 | SettingsPage 演示入口 | 否（仅演示入口） |

### 4.2 `WxMock.kt` 顶层 demo 数据全量（19 个 val）

| 符号 | 定义行 | 主要消费方（grep 排除定义文件） | 真实路径可达性 |
|---|---|---|---|
| `WxMe` | `data/WxMock.kt:18` | `pages/PagesA.kt`、`pages/旧D合集.kt` | 否（MePage 另用硬编码，A-06） |
| `wxPeople` | `data/WxMock.kt:26` | `PagesB`（Discover/Contacts 相关）、`PagesC`（Search）、`PagesA`（`wxPerson` 兜底） | **经 `wxPerson` 可达真实 ChatPage（A-05）** |
| `wxChats` | `data/WxMock.kt:58` | `ChatsPage.kt:439`（仅 demo 分支）、`PagesA`（ChatPage demo）、`PagesC`（Search） | ChatsPage 已隔离；ChatPage/Search 为演示路径 |
| `wxMessages` | `data/WxMock.kt:85` | `PagesA`（ChatPage demo 消息）、`PagesC`（Search） | `repo==null` 才进 ChatPage demo（`PagesA.kt:165-172`） |
| `wxContactIndex` | `data/WxMock.kt:116` | `PagesA.kt:1126` ContactsPage | 否（ContactsPage 无 repo） |
| `wxMoments` | `data/WxMock.kt:132` | `PagesB.kt:261` MomentsPage | 否 |
| `wxDiscoverFeed` | `data/WxMock.kt:159` | **无消费者（死数据，A-25）** | 否 |
| `wxVideos` | `data/WxMock.kt:163` | `PagesB.kt:480` ChannelsPage | 否 |
| `wxMiniApps` | `data/WxMock.kt:172` | `PagesC.kt:75` MiniPage | 否 |
| `wxFavorites` | `data/WxMock.kt:187` | `旧D合集.kt:1026` FavoritesPage | 否 |
| `wxCards` | `data/WxMock.kt:198` | `旧D合集.kt:1181` CardsPage | 否 |
| `wxStickers` | `data/WxMock.kt:205` | `旧D合集.kt:1269` StickersPage | 否 |
| `wxServicesGrid` | `data/WxMock.kt:212` | **无消费者（死数据，A-25）** | 否 |
| `wxArticles` | `data/WxMock.kt:237` | `PagesB.kt:611` OfficialPage、`PagesC.kt:151` Search/Reading | 否（演示页） |
| `wxSettings` | `data/WxMock.kt:247` | `旧D合集.kt:1428` SettingsPage | 否（设置页静态） |
| `wxQuickActions` | `data/WxMock.kt:268` | `ChatsPage.kt:172`（“+”面板，**真实路径也渲染**） | 部分：仅静态入口配置，点击未映射项 toast（`ChatsPage.kt:179-184`），不产生假数据 |
| `wxChatTools` | `data/WxMock.kt:275` | `PagesA.kt` ChatPage 输入工具栏 | 静态工具配置，真实发送走 repo |
| `wxFriendRequests` | `data/WxMock.kt:283` | `PagesA.kt:1438` NewFriendsPage | 否 |

### 4.3 非 `WxMock` 的硬编码假数据（同样属于“为让界面有东西”的兜底）

- `MePage.kt:119-121`：“用户昵称”“ID：wxlike_00000000”（A-06）。
- `StoragePage.kt:108-184`：9.8GB / 4.0GB / 3.4GB / 807.7MB / 1.5GB / 189.2MB（A-08）。
- `PagesE.kt:71,458`：演示余额（A-07）。
- `PagesE.kt:712`：CallPage 硬编码 “Anna Chen”（A-20）。
- `ChatHistoryPage.kt:97-105`：清空确认弹窗仅 toast“未实际清空”（无真实操作，属诚实占位但无功能）。
- `旧D合集.kt:1509-1540`：SettingsPage 内硬编码“REAL 3 / PARTIAL 23 / DEMO 4”路由状态表（用户自陈旁证，代码为准）。

### 4.4 污染判定总结

- **已正确隔离**：`buildDemoChatItems()`（`ChatsPage.kt:93`）、ChatPage demo 消息（`PagesA.kt:165-172`，`repo==null` 门控）。
- **会污染真实路径**：`wxPerson()` 标题回退（`PagesA.kt:189`）、MePage 假身份（`MePage.kt:119-121`）、Wallet 假余额（`PagesE.kt:458`）、QR 伪矩阵（`旧D合集.kt:759`）、Search demo 结果跳入真实 ChatPage（`PagesC.kt:247`）、登录页常显“演示模式”（`旧D合集.kt:410-417`）。
- **纯演示页（不污染但无功能）**：Contacts、Discover、Moments、Channels、Official、Mini、Favorites、Cards、Stickers、Settings、Storage、Call、Pay/Transfer/RedPacket、PagesF 三页及 15 个设置页。

---

## 5. 生命周期与并发专节

### 5.1 协程作用域

- **v2 页面内作用域**：仅 3 处 `rememberCoroutineScope()`——`pages/PagesA.kt:111`（ChatPage）、`pages/旧D合集.kt:111`（LoginPage）、`pages/旧D合集.kt:1431`（SettingsPage）。作用域绑定 Composition，页面离开组合时取消（结构化并发正确）。
- **进程级作用域**：`AppContainer.appScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)`（`di/AppContainer.kt:39`【main】），用于 `openCore()`（`AppContainer.kt:60-83`）；`CoreGateway.scope` 同样为 `SupervisorJob()+IO`（`core/CoreGateway.kt:41`【main】）。
- **FFI 调用线程**：`WxlikeCore.run { withContext(Dispatchers.IO) }`（`core/WxlikeCore.kt:47-53`【main】），所有阻塞 FFI 调用切 IO。
- **未发现 `GlobalScope`**（v2 grep 零命中）；`CoreGateway.close()` 会 `scope.cancel()`（`CoreGateway.kt:192`），但无 Android 生命周期调用方（A-27）。

### 5.2 切页取消与请求泄漏

- `WxApp` 同一时刻只组合 `nav.current.page`（`WxNav.kt:137-187`）；`switchTab` 执行 `popToRoot()` + 替换栈底（`WxNav.kt:105-108`），切 Tab 即销毁旧页面组合，其 `LaunchedEffect`/`rememberCoroutineScope` 协程被取消——**取消语义本身正确**。
- 但取消后**无结果缓存/无 ViewModel 留存**：ChatsPage 的 `realItems/realError/refreshKey` 均为 `remember`（`ChatsPage.kt:75-80`），切走再回页面重建，`realItems=null` → 重新进入 Loading 并重新发起 `conversations()`（`ChatsPage.kt:82-90`）；ChatPage 同理（`PagesA.kt:140`）。弱网下重复请求与闪烁。
- ChatPage 发送协程（`PagesA.kt:218,253,271,314,326`）在页面销毁时被取消；底层 FFI `sendText` 为阻塞调用（`WxlikeCore.kt:100-101`），协程取消不会强制中断阻塞线程，但 Rust outbox 持久化保证不丢消息（`data/CoreRepository.kt:30-33`【main】注释）。

### 5.3 `LaunchedEffect` 清单与“无 key”核查

- 核查结果：**v2 不存在裸 `LaunchedEffect { }`（无 key）写法**（grep `LaunchedEffect\s*{` 零命中）；所有 effect 均显式带 key。但以下点需注意：

| 位置 | key | 行为与风险 |
|---|---|---|
| `ui/v2/WxNav.kt:125-130` | `toast` | toast 变化后 `delay(1800)` 清空；连续 toast 会重启计时，旧 toast 可能被提前清掉（P3） |
| `pages/ChatsPage.kt:82` | `(repo, refreshKey)` | 首载/重试；`repo` 由 null→Ready 变化会重跑，正确 |
| `pages/PagesA.kt:140` | `(repo, chatId, refreshKey)` | 会话首载/重试；`chatId` 变化重跑 |
| `pages/PagesA.kt:175` | `(bubbles.size, chatId)` | 新消息自动滚底；以 size 为 key，同长度替换（如状态更新）不滚动，影响小 |
| `pages/旧D合集.kt:139` | `challenge?.challengeId` | 短信倒计时；challenge 丢失（配置变更）后倒计时消失 |
| `pages/旧D合集.kt:152` | `tab`（QR 轮询 effect） | 切到 QR Tab 启动 `while(true)+delay(2s)` 轮询，离开即取消；切回从头轮询（ticket 保留在 `remember`，但配置变更会丢） |
| `pages/PagesE.kt:688` | `Unit` | **无限循环本地计时** `while(true){delay(1000);seconds+=1}`；组合存活期间常驻，离开取消；属假通话演示（A-20） |

- 旧版对照（main）：`ConversationListScreen.kt:85` `LaunchedEffect(Unit)` 首载；`ChatScreen.kt:116` key `conv`、`:124` key `nearTop`（分页）、`:295` key `mediaId`（图片加载）；`OutboxPanel.kt:62` `Unit` 刷新。旧版同样无 ViewModel/无 saveable。

### 5.4 进程重建与 configuration change

- **进程重建**：v2 导航栈 `WxNav` 仅存于 `remember`（`WxNav.kt:119,205`），无 `rememberSaveable`/`SavedStateHandle`（全 v2 与 main 模块零命中）；进程被杀后重启，`WxV2Root` 恒以 `WxPage.LOGIN` 初始化（`WxNav.kt:205`）。Rust 侧会话/凭据持久化（`crates/ffi/src/client/mod.rs:1178-1184`【main】），但 **Android UI 启动时不调用 `session()` 恢复登录态**（v2 中 `session()` 仅 `PagesA.kt:145` 聊天页内调用），已登录用户冷启动仍见登录页（A-09 关联）。
- **configuration change（旋转/深色/字号）**：`AndroidManifest.xml:31-39`【main】的 `<activity>` 未声明 `android:configChanges`，旋转/深色切换/字号变化会重建 Activity；`WxNav` 与全部页面 `remember` 状态丢失，回到 LOGIN。v2 无暗色主题实现（`WxTheme.kt` 无 `MaterialTheme`/`isSystemInDarkTheme`，`WxNav.kt:136` 硬编码 `WxColor.page`），深色模式本身不可用（A-16）。
- **Application 级容器存活**：`WxlikeApp` 持有 `AppContainer`（`WxlikeApp.kt:7-14`【main】），Activity 重建时 core 不重建（`AppContainer.init{openCore()}` 仅 Application 一次，`AppContainer.kt:56-58`），但 UI 状态不保留。

### 5.5 异常处理范式

- 正确范式：ChatsPage 用 `runCatching{}.onSuccess/.onFailure` 并把异常归一化为真实文案（`ChatsPage.kt:87-89,256-257`）；旧 ChatScreen 用 `try/catch (CoreFailure)` 并渲染（`ChatScreen.kt:88-96,221-226`【main】）。
- 问题范式（吞错）：ChatPage `runCatching { r.session() }.onSuccess{}` 无 `onFailure`（`PagesA.kt:145`）、`conversations()`（`:146-152`）、`markRead()`（`:153`）；SettingsPage 登出 `runCatching { repo?.logout() }` 结果丢弃（`旧D合集.kt:1489-1491`）；`AppContainer` 打开 gateway 用 `runCatching{}.getOrNull()` 吞掉（`AppContainer.kt:69`，注释说明可选，可接受但无日志）；`WxlikeCore.close()`/`CoreGateway.close()` 内 `runCatching` 吞关闭异常（`WxlikeCore.kt:179`、`CoreGateway.kt:194`）。
- 桌面侧已明确把“`invokeCmd` try/catch 吞成 null 等于假成功”列为旧实现致命问题并废弃（`apps/desktop-web/src/win/bridge.ts:80-91`【main】），Android v2 仍在复制同类范式（A-23 关联）。

---

## 6. 三方契约对齐表（仅列不一致项）

对齐三方：Android 调用（`CoreRepository`/v2 页面）× 桌面 `WinBridgeApi`/`DesktopAppService`（`apps/desktop-web/src/win/service/app-service.ts`，经 `CoreClient.call(actionId)`，`shell/adapters/tauri-core.ts:36` 走 Tauri `invoke("core_dispatch")`）× 服务端路由（`server/src/*_mount.rs`）。全量对齐见附录 A。

| # | 能力 | Android v2 现状（证据） | 桌面现状（证据） | 服务端现状（证据） | 不一致/缺口 |
|---|---|---|---|---|---|
| C-01 | 短信登录 | 完整封装 challenge/verify/resend（`data/CoreRepository.kt:145-157`【main】），LoginPage 真实接线（`旧D合集.kt:139-245`） | ACTIONS 仅 `identity.session.login/register/restore` + QR，**无 sms action**（`shell/core-contract.ts:192-201`【main】） | `/api/v1/identity/login/challenge|verify|resend`（`server/src/identity_mount.rs:88-93`【main】） | Android 有、桌面无（需产品确认桌面是否有意只做密码+QR） |
| C-02 | 联系人/好友/群 | v2 全 demo（`PagesA.kt:1126,1271,1438`；`GroupInfoPage.kt:43`）；`CoreRepository` 无 relations 方法（`CoreRepository.kt:35-182`） | `relations.*` 全套：列表/请求/接受/拉黑/备注/星标/群成员/群设置（`core-contract.ts:225-247`；`app-service.ts:1068-1231,1632-1710`） | 群 REST 路由（桌面注释 `app-service.ts:1645,1654,1679` 指向 `/api/groups/{id}/...`）；relations action 经通用 action 通道 | 桌面有、Android 无（功能级缺口，非字段冲突） |
| C-03 | 钱包/支付 | 无 wallet 方法；WalletPage 假余额（`PagesE.kt:71,458`） | `wallet.balance.get/ledger.page/transfer/redpacket.*`（`core-contract.ts:253-259`）；`WinBridgeApi` 无钱包（仅存储/群/平台，`app-service.ts:1617-1760`） | `/api/v1/commerce/actions/{action}`、`/api/payment/callback`、`/api/withdrawals`（`commerce_mount.rs:95-102`；`withdrawal_mount.rs:37-39`） | 服务端+桌面有，Android 无；Android 假余额误导（A-07） |
| C-04 | 音视频通话 | CallPage 本地假计时（`PagesE.kt:682-725`），无 call FFI | `call.state/start/join/leave/mute/...`（`core-contract.ts:264-272`） | `/api/calls/*`（invite/accept/reject/end/keys/recording，`calls_mount.rs:35-50`） | 三方中 Android 缺整条链路（A-20） |
| C-05 | 存储管理 | StoragePage 硬编码容量（`StoragePage.kt:108-184`） | `storageStatus/storageLocation/storageCacheClear`（`app-service.ts:1714-1730`） | 经桥 action（`app-service.ts:1714-1730`） | 桌面真实、Android 假数据（A-08） |
| C-06 | 会话列表字段 | FFI `ConversationRow` 仅 conv/kind/title/members/unread/pending（`crates/ffi/src/types.rs:21-31`【main】）；Android 合成 preview、`time=""`（`ChatsPage.kt:414-432`） | 桌面 `Conversation` 投影含更多字段（`app-service.ts:741,891`） | 服务端 `conv.list` 原始字段经 FFI mapper 裁剪（`crates/ffi/src/client/mappers.rs:105-116`【main】） | 同一服务端响应，两端字段解读/展示不一致（A-14） |
| C-07 | 未读数语义 | `-1` 未知被 `coerceAtLeast(0)` 转 0（`ChatsPage.kt:426`） | 桌面投影是否区分未知**未验证**（需查 `app-service.ts:741` mapper） | FFI 注释明确 `-1=未读未知，不能显示 0`（`types.rs:26-28`） | Android 违背 FFI 契约语义（A-13）；桌面侧待核 |
| C-08 | 扫码登录 | 真实建票/轮询/兑换（`CoreRepository.kt:160-167`）+ 不可扫描伪矩阵（`旧D合集.kt:563-586`） | `startQrLogin/pollQr/cancelQrLogin`（`app-service.ts:651-694`），action `identity.qr_login.create/poll`（`core-contract.ts:199-201`） | `/api/qr/login*` 全套（`identity_mount.rs:97-106`）；另有 `/api/v1/qr` 编码（`discovery_mount.rs:109`） | Android 缺真实可扫描载荷；轮询字段桌面兼容 `challenge_id/ticket_id`（`app-service.ts:659`），Android FFI 字段名以生成绑定为准（未逐字段比对，标注未验证） |
| C-09 | 登出/会话边界 | `logout()` 仅 FFI（`CoreRepository.kt:139`）；UI 吞错无条件 reset（`旧D合集.kt:1489-1494`） | `identity.session.logout` + `DesktopAppService.logout` 会话边界（`core-contract.ts:195`；`app-service.ts:729-739`） | identity 路由（`identity_mount.rs`） | Android 无会话边界/失败处理（A-10） |
| C-10 | 媒体上传 | Kotlin 侧编排 SHA-256 + 分片 + complete（`CoreRepository.kt:74-103`），action 名 `media.upload.begin/part/complete`（`CoreRepository.kt:83-96`） | 同名 action 经 CoreClient 调用（`core-contract.ts:220-223`） | `/api/v1/uploads/{id}/parts`（`media_mount.rs:133`） | 动作名一致，但 Android 在 UI 仓库层重复编排分片；桌面编排位置需核实，存在双实现漂移风险 |
| C-11 | 错误处理范式 | v2 多处 `runCatching{}.onSuccess{}` 无 `onFailure`（`PagesA.kt:145-153`；`旧D合集.kt:1489`） | 旧 `coreDispatch` 吞错已废弃，新 `CoreClient.call` 失败抛 `ServiceError`（`bridge.ts:80-91`） | 错误帧 `{kind:error,code,message,retryable}`（`core/CoreGateway.kt:57-59`【main】） | 跨端错误处理范式不一致（A-04/A-10） |
| C-12 | 连接状态/事件 | v2 不渲染状态条（旧 `ConnectionStatusBar` 未接入，A-17）；`CoreGateway.events` 无 UI 收集方（`CoreGateway.kt:43-44`） | `startEvents/stopEvents/refetch` 事件投影（`app-service.ts:1307-1358`） | CoreHandle 事件帧（`core/CoreGateway.kt:60-113`） | Android 事件通道已建但 UI 未消费，桌面已用 |

> 说明：Android 走 **UniFFI 类型化 `WxlikeClient`**（`WxlikeCore.kt:41`），桌面走 **Tauri `invoke("core_dispatch")` 通用 action 通道**（`tauri-core.ts:36`）；两者最终都到同一 Rust core/服务端，但 Android 的 `CoreGateway`（CoreHandle 通用通道）在 UI 层基本未用（仅 `pendingJobCount()` 诊断，`CoreRepository.kt:116`），属于“双通道、UI 只用其一”的架构现状。

---

## 7. 鉴权 / 存储专节

### 7.1 Token 存放

- **Kotlin 侧不存 token**：`ServerConfig` 仅持久化 `base_url` 与 `device_id`（`data/ServerConfig.kt:21,52-54`【main】，SharedPreferences `wxlike_config`，`MODE_PRIVATE`）；依赖清单无 `androidx.security:security-crypto`（`app/build.gradle.kts:112-138`【v2未跟踪】），**无 EncryptedSharedPreferences/Keystore 封装**。
- **Rust 侧持久化（跨域证据，Android 经 FFI 间接使用）**：
  - `WxlikeClient(baseUrl, dbPath)` 使用独立 SQLite 单文件 `filesDir/wxlike-client.db`（`WxlikeCore.kt:38-39,184-185`【main】；`ServerConfig.kt:47-49`【main】）；登录/兑换成功后 `set_token` 并把 `access_token/refresh_token` 写入 cache meta（`crates/ffi/src/client/mod.rs:1178-1184`【main】）。
  - 另一路 `CoreHandle.open` 使用目录形态 `dataDir`（含 `client.db/client.lock/secrets.tsv`，`ServerConfig.kt:13-15,44`【main】）；`secrets.tsv` 明文文件后端被源码注释明确警告“仅适合开发/调试”（`crates/ffi/src/core_handle.rs:598-609`【main】；`crates/client-native/src/core.rs:58`【main】），生产应使用 `open_with_secrets` 内存后端（`core_handle.rs:616`）。Android `AppContainer` 同时打开 `WxlikeCore`（必需）与 `CoreGateway`（可选，`AppContainer.kt:65-72`），后者走 `CoreGateway.open(baseUrl,dataDir)`（`CoreGateway.kt:204-215`），即**明文 secrets.tsv 路径在 Android 上可能被打开**（取决于 CoreHandle 内部默认后端，标注为需跨域核实运行时实际后端）。
- `AndroidManifest.xml:23`【main】`android:allowBackup="false"`，降低备份泄露面，但不替代加密。

### 7.2 过期与刷新

- core 已把 401/token 过期映射为 `CoreFailure.Unauthorized`（`core/CoreFailure.kt:17,48,63-64`【main】），`CoreGateway.route` 也会把 error 帧映射为 `ConnectionState.Unauthorized`（`CoreGateway.kt:90-96`）。
- **但 v2 UI 无会话过期编排**：ChatsPage 把异常归一化为字符串展示（`ChatsPage.kt:89,256-257`），不监听 `Unauthorized`、不跳登录、不触发刷新；`CoreRepository` 未暴露 refresh 方法（`CoreRepository.kt:133-139` 仅有 session/login/register/logout），服务端 `/api/auth/refresh` 已挂载（`server/src/identity_mount.rs:108`【main】）但 Android 未调用。
- 登录态恢复：v2 启动不调 `session()`（`WxNav.kt:200-208`），已登录用户冷启动落 LOGIN（A-09）。

> **【#685 切片更新（2026-12）：Android 重复会话/HTTP 胶水下线，刷新与通话/收藏读取统一走 FFI】**
>
> 下方 0.6.1 块中第 2/4/6 点描述的 Kotlin `SessionRefreshCoordinator`/`HttpSessionRefreshGateway`/`SessionRefreshGateway` 与 `AndroidHttpCallSignalingGateway`/`AndroidHttpFavoritesGateway` **已在 #685 删除**，耦合的 JVM 测试（`SessionRefreshCoordinatorTest`、`LoginSessionRefreshEndToEndTest`、`SessionColdStartRefreshTest`、`AndroidHttpCallSignalingGatewayTest`、`AndroidHttpFavoritesGatewayTest`）同步删除或改写。当前事实：
> 1. **刷新权威端点**为 FFI `WxlikeClient.refresh_session()` → `POST /api/sessions/refresh`（单飞/轮换状态机在 `client-core::refresh_kernel`，服务端路由 `crates/platform/src/sessions.rs:19`），成功后新 access/refresh/expires 写 FFI 进程内存，经 `session_token()`/`session_refresh_token()`/`session_expires_at()` 读取；冷启动从 Keystore 恢复的完整凭证经新增 `set_session_credentials(access, refresh: Option<String>, expires_at_ms: Option<i64>)`（统一状态机 `InjectRestored`：写三槽、不置在线、epoch+1 并中止在途刷新）注入后，过期刷新才可用。
> 2. **Android 接线**：`AppContainer.refreshSessionAfterUnauthorized()` 改调 FFI（`appScope.async` 保留一次性 refresh 轮换语义），先 `ensureFfiRestoredCredentials` 补注入完整旧凭证，再按 `refreshed/logout_required/retryable` 覆盖加密落盘（`withRefreshedTokens` + `save` 失败重试一次，仍失败清旧密文并落 `RefreshedUnpersisted`）/清 store+holder 落 `Rejected`→`Failed`/返回 `Unavailable` 保留凭证；`SessionRestoreCoordinator` 刷新参数改为 `suspend () -> SessionRefreshOutcome` 端口，恢复凭证经 `SessionTokenInjector.injectCredential`（默认委托 `injectToken`，`WxlikeTokenInjector` 覆写为 FFI `set_session_credentials_sync`）注入；`SessionRefreshOutcome` sealed interface 迁至独立 `SessionRefreshOutcome.kt`。运行期 401 仍由 `SessionExecutor.withSessionRetry`/`SessionRequestRetry` 捕获 → 统一 FFI 刷新 → 重试原请求恰好一次，不另造第二套刷新。
> 3. **通话/收藏**：保留 `CallSignalingGateway`/`FavoritesGateway` 契约与纯模型，UI 经 `LocalCallSignalingGateway`/`LocalFavoritesGateway` 消费；`AppContainer` 注入 FFI 薄适配 `FfiCallSignalingGateway`/`FfiFavoritesGateway`，包装 `call_invite/call_accept/call_decline/call_hangup/call_ice` 与 `favorite_list/favorite_search`，并用 `SessionExecutor` 包装（401 走同一刷新链），`CoreFailure` 转 `CallSignalingException(message, code)`/`IllegalStateException` 保留 HTTP 状态/服务端 code；通话路径段在 FFI 内按 RFC3986 百分号编码（unreserved `A-Za-z0-9-._~`，空格 `%20`，中文/分隔符转义）。
> 4. **测试迁移**：单飞/并发只刷一次、invalid 401 清会话、瞬时失败保留凭证、2xx 损坏轮换重试一次、冷启动恢复凭证后刷新、运行期 401→刷新→重试一次等回归迁至 Rust：`crates/client-core/src/refresh_kernel.rs` 单元测试与 `crates/ffi/tests/session_restore.rs`、`crates/ffi/tests/call_favorites.rs` 回环集成测试（真实 TCP 回环 + 真实传输栈，不依赖网络/睡眠时序）；仍有效的纯 Kotlin 测试（`SessionRequestRetryTest`、`SessionRestoreCoordinatorTest`、加密存储、`SessionExecutor` 等）保留并适配 lambda 端口。
>
> 下方 0.6.1 块作为当时的落地记录保留；其中涉及已删 Kotlin 协调器/网关与壳侧直连 `/api/auth/refresh` 的描述以本块为准。服务端 identity 轨 `/api/auth/refresh`（`server/src/identity_mount/refresh.rs`、`identity_mount/mod.rs:142`）端点本身仍真实存在，属服务端身份双轨（见 `03-server-api.md` S-23），不在本次 Android 下线范围。

> **【0.6.1 更新：壳侧会话持久化 + 静默续期 + gateway 就绪防线已落地】**
>
> 上述为 0.6.0 审计时点的历史描述；0.6.1 在 `apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/` 补齐最后一环：
> 1. **加密落盘与冷启动恢复（0.6.0 Task 5 已建，0.6.1 扩展 refresh，follow-up 扩展 expiresAtMs）**：`EncryptedSessionStore`（AndroidKeyStore AES-GCM）+ `SessionRestoreCoordinator` 冷启动解密 → `SessionTokenHolder` 内存 → `CoreGateway.setToken` 注入；`SessionCredential` 含 `refreshToken` 与 `expiresAtMs`，`SessionCredentialCodec` 升到 **v3** 并兼容解码 v1（refresh/expires 缺省）/v2（expires 缺省）旧密文；数值字段截断/非数字严格拒绝，不静默补 0。
> 2. **静默续期（缺口 A）**：`SessionRefreshCoordinator` 在 access 过期（401/EXPIRED）时用本地 refresh_token 经 `HttpSessionRefreshGateway` 调 `POST /api/auth/refresh`；**single-flight**（`Mutex` + `CompletableDeferred`）保证并发多个 401 只发一次 refresh，等待者复用同一结果，避免一次性 refresh 被并发消费成重放吊销；成功后新 refresh 整体覆盖加密密文（旧值不残留）、新 access 回灌内存与核心注入器；**服务端明确拒绝**（`Failure.invalid=true`，401 `REFRESH_INVALID`/重放吊销/缺 refresh）才清密文/内存/核心 token 并经 `AppContainer.refreshSessionAfterUnauthorized()` 落到 `Rejected(reason)`；**网络/5xx 瞬时失败**（`invalid=false`）返回 `Unavailable`，**不清密文、不踢登录**，保留凭证待网络恢复后重试；**401 本身绝不直接登出**；refresh_token 不写日志。
> 3. **gateway 空注入防线（缺口 B）**：`SessionTokenInjector.isReady()` 反映 `CoreGateway` 是否非 null；`AppContainer.openCore` 先有限重试打开 gateway，最终仍为 null 时 `SessionRestoreCoordinator.restore()` **不得返回 Restored**，而是 `Rejected("核心网关（gateway）未就绪…")`，UI 停在登录页展示原因，杜绝「显示已登录但所有请求 401」。
> 4. **测试证据（纯 JVM，`app/src/test/java/com/wxlike/mobile/core/session/`）**：`SessionRefreshCoordinatorTest`（轮换落盘、并发 401 只刷一次、服务端拒绝降级清密文且不删用户配置、网络失败 `Unavailable` 不清密文、401 成功不登出）、`SessionGatewayReadinessTest`（gw=null 不进 Restored）、`SessionCredentialCodecTest`（v3 往返 + v1/v2 兼容 + 损坏/截断拒绝）、`LoginSessionRefreshEndToEndTest`（QR/短信登录 refresh 原样落盘 + 登录落盘凭证喂刷新协调器、401 后真调 refresh 并把轮换值覆盖落盘）、`SessionColdStartRefreshTest`（冷启动过期先刷新只注入新 access、未过期 calls=0、网络失败 clearCalls=0 vs 服务端拒绝 clearCalls=1）、`SessionRequestRetryTest`（运行期 401 刷新后重试一次、并发单飞、网络失败保留凭证、拒绝清密文、重试仅一次）。
>
> 5. **登录首跳 refresh/expires 采集（0.6.1 follow-up 补齐）**：短信 `identity_login_verify` 与密码 `login`/`register`（FFI `credentials()`）此前只存 access、丢弃回包 `refresh_token`，导致落盘 refresh 恒空、首次 401 即降级。现已在 Rust 侧把回包 `refresh_token` 写入 cache meta（与 QR 同范式），并新增只读访问器 `WxlikeClient.session_refresh_token()` 类型化暴露；短信 verify 的 `expires_at`（毫秒）同样捕获并经 `WxlikeClient.session_expires_at(): Long?` 暴露（密码 `auth_reply` 不回 expires，返回 null）；QR 分支继续用 `FfiQrExchangeResult.refreshToken`/`expiresAt`。壳侧 `AuthRepository` 的 `verifySms/login/exchangeQr` 统一返回 `AuthLoginResult(refreshToken,userId,expiresAtMs)`，`LoginPageScreen.persistAndEnter` 把 refresh/expires 喂给 `AppContainer.persistSessionAfterLogin` 经 AndroidKeyStore 加密落盘；取不到 refresh 时记 `Log.w` + 可见 toast 诊断但仍允许进入，绝不静默落空。`LoginSessionRefreshEndToEndTest` 覆盖 QR/短信落盘与「登录凭证→刷新协调器→轮换覆盖」端到端。
>
> 6. **触发线接通（登录永久持久化 follow-up，修复「第 30 天 access 过期后卡死」）**：此前 `AppContainer.refreshSessionAfterUnauthorized()` 全仓零调用方，冷启动只注入旧 access、数据层也不捕获 401。现已接通两段：① **冷启动** `SessionRestoreCoordinator.restore()` 改为 suspend，凭证 `isExpired` 且有 refresh 时先 await 单飞刷新，成功才注入**新 access**（旧 access 不注入）并落盘轮换 refresh；未过期直接注入（刷新调用 0 次）；网络失败返回 `TemporarilyUnavailable`（`store.clearCalls=0`、不踢登录，`WxNav` 显示保留凭证的重试屏），服务端拒绝才 `Rejected` 清密文（`clearCalls=1`）。② **运行期** `CoreRepository` 经纯编排 `SessionRequestRetry` 捕获 `CoreFailure.Unauthorized`，调 `SessionRefreshTrigger`（`AppContainer` 实现，复用同一 `SessionRefreshCoordinator` 单飞），成功后**重试原请求一次**；并发 401 只刷一次；网络失败抛 `SessionRefreshUnavailableException` 保留凭证，服务端拒绝按规则清密文。幂等读方法（conversations/history/me/friends/profile/liveInfo/session/媒体字节等）走重试包装，写请求（发送/撤回/好友申请）不包装以避免重复副作用。
>
> 仍未下沉的部分（如实说明）：FFI 类型化层 `WxlikeCore` 内部 HTTP 调用本身尚无全局 401 拦截器；当前重试在数据层 `CoreRepository` 的幂等读路径经 `SessionRequestRetry` 完成，写路径依赖 Rust 持久 outbox/幂等键，未做自动重试。若某条登录链路服务端确实未签发 refresh（如旧服务端 `AuthReply.refresh_token=None`），壳侧按空 refresh 如实诊断，首次 401 降级重登而非伪造续期。

### 7.3 登出清理

- 调用链：SettingsPage → `CoreRepository.logout()` → `WxlikeCore.logout()` → FFI `client.logout()`（`旧D合集.kt:1489-1491`；`CoreRepository.kt:139`；`WxlikeCore.kt:65`）。
- **清理不彻底/不可见**：
  1. UI 层 `runCatching { repo?.logout() }` 丢弃结果，无论成功失败都 `nav.reset(LOGIN)`（`旧D合集.kt:1489-1494`，A-10）；
  2. `AppContainer.coreState` 保持 `Ready`，`repository` 继续被 `WxV2Root` 注入（`WxNav.kt:203-204`；`AppContainer.kt:41-54`），登录页 `LocalWxRepository` 非空；
  3. `WxlikeCore._liveState` 保留最后 `LiveState`（`WxlikeCore.kt:43-45`），无显式清空；
  4. Kotlin 侧 `CoreRepository` 无内存缓存字段（全部委托 FFI，`CoreRepository.kt:35-40`），故 Kotlin 无第二份缓存可清；**Rust 侧 token/缓存/outbox 的登出清理范围需跨域核实**（本域只读 Android，未验证 `client.logout()` 是否清 `client.db` meta 与 secrets）；
  5. 页面 `remember` 状态随 `nav.reset` 清栈而释放（`WxNav.kt:111-114`），但 ChatsPage 等若仍在组合中（reset 后 LOGIN 替换）会被 dispose，无残留。

---

## 8. 构建与测试现状

### 8.1 module 结构与依赖锁定

- **单 module**：`settings.gradle.kts:28`【main】仅 `include(":app")`；无 `:data/:domain/:ui` 分层 module，无 `libs.versions.toml` 版本目录，无 `gradle.lockfile` 依赖锁（`find` 零命中）。
- 插件版本在根 `build.gradle.kts:3-6`【main】硬编码：AGP `8.7.3`、Kotlin `2.0.21`、Compose 插件 `2.0.21`；app 模块依赖版本硬编码（`app/build.gradle.kts:113-137`【v2未跟踪】）：Compose BOM `2024.12.01`、core-ktx `1.15.0`、activity-compose `1.9.3`、lifecycle `2.8.7`（含 `lifecycle-viewmodel-compose`，但 v2 未用，A-01）、material3、material-icons-extended、coroutines `1.9.0`、JNA `5.14.0@aar`。
- SDK：`compileSdk=35`、`minSdk=26`、`targetSdk=35`、Java 17、`buildFeatures.compose=true`（`app/build.gradle.kts:21-26,56-68`）；ABI `arm64-v8a/armeabi-v7a/x86_64`（`:31-33`）。
- 版本号（脏树 WIP）：`versionCode=4`、`versionName="0.2.2-ui"`（`app/build.gradle.kts:27-28`）；main 上为 `versionCode=1/versionName=0.1.0-native`（【main】）。
- FFI 绑定：`crates/ffi/generated/kotlin` 作为源码根（`app/build.gradle.kts:17,72-76`），`checkFfiBindings` 在 `preBuild` 校验并给出 `cargo build -p wxlike-ffi --features bindgen` + `regenerate.sh` 提示（`:86-110`）；绑定目录 gitignored。
- 构建脚本：仓库**无 `gradlew`/`gradlew.bat`**，仅提交 `gradle/wrapper/gradle-wrapper.properties`【main】（任务提示一致）；工具链在 `/home/user/toolchains/{jdk17,android-sdk,gradle-8.11.1}`（非 PATH，`ANDROID_HOME` 未设）。本次按约束**未运行 gradle**，以上为静态判断。
- 混淆：release `isMinifyEnabled=true` + `proguard-rules.pro`（`app/build.gradle.kts:42-50`）；debug 不混淆。

### 8.2 测试

- **main 9fe3a6d：Android 模块零测试依赖、零 `src/test`、零 `src/androidTest`**（`wt/audit-044/apps/mobile-android/app/build.gradle.kts`【main】无 `testImplementation`；`find` 无 test 目录）。
- 脏树未跟踪：`app/src/test/java/com/wxlike/mobile/ui/v2/pages/ChatsPageStateTest.kt`（153 行，8 个 `@Test`，`ChatsPageStateTest.kt:49-152`），覆盖 `resolveChatsUiState`/`normalizeChatsErrorMessage` 纯函数：空列表不回退 demo、失败保留真实 message、空白 message 回退 toString、重建首帧 Loading、repo=null 才 Demo、成功 Ready、重试状态序列。
- junit 依赖 `testImplementation("junit:junit:4.13.2")` 为脏树未提交 WIP（`app/build.gradle.kts:137`）；测试 KDoc 自述“本任务按约束冻结 build.gradle.kts，无法新增测试依赖”（`ChatsPageStateTest.kt:11-25`），与当前脏树已加依赖的状态存在时间差（注释陈旧）。
- 测试产物：`app/build/test-results/testDebugUnitTest/TEST-...ChatsPageStateTest.xml` 记录 `tests="8" failures="0" errors="0"`，时间戳 `2026-12-10T14:28:34`（脏树 `build/` 未跟踪，证明曾在本机跑通，但不随仓库分发）。
- 无 Compose UI 测试、无 Robolectric、无 androidTest 仪器测试、无契约/快照测试；`CoreRepository` 为 final 具体类且依赖 FFI，JVM 单测无法 fake（`ChatsPageStateTest.kt:15-18` 自述）。

### 8.3 Lint / 静态质量

- `app/build.gradle.kts` 与 `settings.gradle.kts` 中**无 `lint {}`、无 detekt/ktlint 插件或配置**（grep 零命中）；无 lint baseline、无 CI 静态门禁证据（本域只读 Android，CI 配置未在本次范围内核实，标注未验证）。
- 代码内可见大量“演示模式/toast”与未使用依赖（lifecycle-viewmodel-compose）、死组件（A-25），缺少静态检查兜底。

---

## 9. 本域目标架构提案

### 9.1 分层与目录结构

```
app/src/main/java/com/wxlike/mobile/
├── core/                         # 已有：FFI 封装与错误分类（保留）
│   ├── WxlikeCore.kt             # 类型化 FFI 门面（保留，薄封装）
│   ├── CoreGateway.kt            # 通用 dispatch/事件（保留，UI 应消费 events）
│   └── CoreFailure.kt            # 错误分类（保留，UI 据此映射）
├── data/
│   ├── remote/
│   │   ├── CoreRepository.kt     # 实现 domain 仓库接口，只做 FFI 适配/DTO 映射
│   │   ├── FfiConversationMapper.kt   # ConversationRow -> domain Conversation（修 unread/lastMessage）
│   │   └── FfiAuthMapper.kt
│   ├── local/
│   │   ├── ServerConfig.kt       # 保留 URL/deviceId
│   │   └── TokenStore.kt         # Keystore/EncryptedSharedPreferences 或 Rust 内存后端适配
│   └── repository/
│       ├── ConversationRepository.kt
│       ├── MessageRepository.kt
│       ├── AuthRepository.kt
│       ├── ContactRepository.kt
│       ├── WalletRepository.kt
│       └── CallRepository.kt
├── domain/
│   ├── model/                    # Conversation/Message/Session/Contact/...（与 FFI/Compose 解耦）
│   └── usecase/                  # GetConversations、LoginWithSms、QrPoll、SendMessage、Logout...
└── ui/
    ├── common/
    │   ├── UiState.kt            # 统一状态模型（见 9.2）
    │   ├── BaseViewModel.kt     # viewModelScope + 状态流 + 错误归一
    │   ├── WxStateViews.kt       # Loading/Empty/Failed/Ready 通用组件（替换 WxStateBanner 空实现）
    │   └── WxNavHost.kt          # Navigation-Compose 或可保存手写栈
    ├── chats/  ChatsViewModel.kt + ChatsScreen.kt + ChatsUiState.kt
    ├── chat/   ChatViewModel.kt + ChatScreen.kt
    ├── login/  LoginViewModel.kt + LoginScreen.kt（密码/短信/QR 三通道）
    ├── contacts/ ...
    ├── me/ ...
    ├── wallet/ ...
    └── settings/ ...
```

迁移策略：v2 现有 44 个页面按“先核心链路（chats/chat/login/settings）→ 高频 Tab（contacts/me/discover/moments）→ 二级设置/资金/通话”分批迁移；每迁一页即删除该页 `wx*` 直接引用与 demo 兜底，未迁移页保留但在 UI 上显式“演示数据”徽标（替代当前静默假数据）。

### 9.2 统一状态模型 `UiState<T>`

```kotlin
// ui/common/UiState.kt
sealed interface UiState<out T> {
    data object Loading : UiState<Nothing>
    data class Ready<T>(val data: T) : UiState<T>
    data class Empty(val title: String, val desc: String? = null, val actions: List<UiAction> = emptyList()) : UiState<Nothing>
    data class Failed(
        val error: AppError,                 // 由 CoreFailure 映射：Unauthorized/Offline/...
        val retry: (() -> Unit)? = null,     // 统一重试入口（refreshKey 由 VM 持有）
    ) : UiState<Nothing>
}

data class UiAction(val label: String, val onClick: () -> Unit)

// 错误归一：禁止 runCatching{}.onSuccess{} 无 onFailure；
// 统一在 BaseViewModel 捕获 CoreFailure -> AppError（含 retryable / needsReauth）。
```

- 列表页额外支持 `refreshError`（后台刷新失败不清空旧数据，对应 A-21）与 `isRefreshing`。
- 空态必须带动作（参照 ChatsPage 已实现的“去通讯录/发起会话”，`ChatsPage.kt:303-335`），禁止纯白。
- 错误态必须渲染真实 message 与重试；`Unauthorized` 走全局会话事件（跳登录/刷新 token），不与普通网络错误混排。

### 9.3 ViewModel 规范

- 每屏一个 `ViewModel`（`androidx.lifecycle.ViewModel`，依赖已在 `app/build.gradle.kts:120` 声明但未用）；状态用 `StateFlow<UiState<T>>` + `stateIn(viewModelScope, ...)`，UI 用 `collectAsStateWithLifecycle`（v2 已在 `WxNav.kt:203` 使用该收集方式，可推广）。
- `init { load() }` 首载；重试由 VM 内 `refreshKey`/`retry()` 触发，Composable 不持有请求状态（替换 `ChatsPage.kt:75-90` 的页面级 `remember`）。
- 导航参数经 `SavedStateHandle` 注入（`convId`/`chatId`/`articleId`），配置变更/进程重建可恢复；导航栈迁移到 Navigation-Compose（依赖需新增）或为手写 `WxNav` 增加 `rememberSaveable` 栈序列化。
- `LaunchedEffect` 只用于副作用（滚动、一次性 toast、导航），数据请求一律在 VM；切页取消由 `viewModelScope` 结构化保证，避免页面销毁即丢状态（A-15）。
- 页面不直接引用 `CoreRepository`，经 domain repository/usecase；`CompositionLocal` 仅用于提供 VM 工厂/导航。

### 9.4 契约客户端生成策略

- 以桌面 `apps/desktop-web/src/shell/core-contract.ts` 的 `ACTIONS`（`core-contract.ts:192-272`【main】）作为**跨端 action 事实目录**，在仓库层生成 Kotlin action 常量/接口（或由 `crates/ffi` 统一导出），避免 Android 侧手写 action 字符串与桌面漂移。
- FFI 类型继续由 UniFFI 生成（`crates/ffi/generated/kotlin`，`app/build.gradle.kts:72-76`），但 **UI/domain 不直接暴露 `uniffi.*` 类型**；在 `data/remote` mapper 中转换为 domain 模型（修复 `unread=-1`、补 `lastMessage`，A-13/A-14）。
- 契约测试：共享 JSON fixtures（action 请求/响应/错误帧），Android JVM 单测 + 桌面 Vitest（桌面已有 `shell/adapters/*.test.ts`【main】）+ 服务端集成测试三方对齐；CI 校验 action 目录与 FFI 导出一致。
- 通用通道 `CoreGateway.request(actionId, params, idempotencyKey)`（`core/CoreGateway.kt:123-159`【main】）可作为 relations/wallet/call/storage 等未类型化导出能力的快速接入通道，但需在 data 层封装并补错误映射，避免 UI 直接调 `dispatch`。

### 9.5 测试策略

1. **JVM 纯逻辑**：`UiState` 归约、mapper（含 `-1` 未读、空字段）、错误归一、`resolveChatsUiState` 模式推广到每屏（现有 8 例 `ChatsPageStateTest.kt` 入库并作为模板）。
2. **ViewModel 测试**：`kotlinx-coroutines-test` + Turbine，覆盖首载/重试/刷新失败/Unauthorized/登出清理。
3. **UI 测试**：Robolectric + Compose UI Test（三态渲染、空态动作、错误重试点击），补 `androidTest`。
4. **契约测试**：action id/字段快照与桌面/服务端对齐（§9.4）。
5. **仪器冒烟**：登录（密码/短信/QR）→ 会话列表 → 进聊天 → 发消息 → 登出；核心链路手工/CI 冒烟。
6. **工程门禁**：提交 junit 依赖与测试目录（A-24）、引入 lint/detekt、版本目录与依赖锁、提交 `gradlew`/wrapper jar、FFI 绑定生成纳入 CI（`checkFfiBindings` 已具备，`app/build.gradle.kts:86-110`）。

---

## 10. 跨域接口事实（需要服务端 / 桌面跟着改的点）

1. **会话列表字段补齐（服务端 + FFI）**：`conv.list`/FFI `ConversationRow` 目前无 `last_message`、`last_sent_at`，且 `unread=-1` 未知语义需在 Android 与桌面统一（`crates/ffi/src/types.rs:21-31`、`mappers.rs:105-116`【main】；Android `ChatsPage.kt:414-432`）。建议服务端显式返回 `unread_known` 或约定 `-1`，并补最后消息摘要/时间，避免各端自行合成。
2. **Token 刷新与 401 会话事件（服务端 + FFI + Android）**：#685 已让 Android 刷新统一走 FFI `WxlikeClient.refresh_session()`（权威 `POST /api/sessions/refresh`，单飞/轮换在 `client-core::refresh_kernel`，路由 `crates/platform/src/sessions.rs:19`），冷启动完整凭证经 `set_session_credentials` 注入；运行期 401 由 `SessionExecutor`/`SessionRequestRetry` 捕获后刷新并重试一次（A-09 壳侧编排已闭环）。服务端 identity 轨 `/api/auth/refresh`（`server/src/identity_mount/refresh.rs`）为另一套历史端点仍保留，后续身份双轨统一（见 `03-server-api.md` S-23）时再收敛；导航级全局会话过期跳转/事件仍可继续增强。
3. **QR 登录可扫描载荷（服务端 + Android）**：Android 伪矩阵不可扫（`旧D合集.kt:563-586`）；服务端已有 `/api/v1/qr` 编码路由（`server/src/discovery_mount.rs:109`），需在 QR 建票响应中返回可编码内容（或明确扫码端协议），Android 生成真实 QR 位图（A-18）。
4. **relations / wallet / call / storage 能力对 Android FFI 导出（Rust FFI + 服务端）**：桌面已用 `relations.*`、`wallet.*`、`call.*`、storage 桥（`core-contract.ts:225-272`；`app-service.ts:1617-1730`），服务端路由已挂载（`commerce_mount.rs:95-102`、`calls_mount.rs:35-50`、`withdrawal_mount.rs:37-39`），但 Android `CoreRepository` 无对应方法；需 FFI 类型化导出或启用 `CoreGateway` 通用 action 通道（`CoreGateway.kt:123-159`）。
5. **登出会话边界（桌面范式 → Android）**：桌面 `identity.session.logout` + `DesktopAppService.logout` 会话边界（`app-service.ts:729-739`）；Android 需同样的“先成功注销再清状态/导航”语义，并明确 Rust `client.logout()` 对 token/缓存/outbox 的清理范围（A-10，Rust 侧待核实）。
6. **跨端 UI 状态契约（桌面 + Android 共同维护）**：建议抽一份跨端“页面三态/四态契约”（Loading/Empty/Failed/Ready + 重试语义 + 空态动作 + 错误码映射），桌面 `CoreClient.call` 失败抛 `ServiceError`（`bridge.ts:80-91`）与 Android `CoreFailure`（`CoreFailure.kt:11-82`）对齐错误码与 `retryable/needsReauth` 语义，避免一端吞错、一端显式渲染的范式分裂（C-11）。
7. **媒体上传编排去重（Android + 桌面 + FFI）**：Android 在 `CoreRepository.sendImage` 做 SHA-256/分片编排（`CoreRepository.kt:74-103`），桌面经 `media.upload.*` action（`core-contract.ts:220-223`）；建议把分片编排下沉到 FFI/core，两端只传 URI/字节，避免双实现漂移（C-10）。
8. **构建产物与 FFI 绑定（Android 工程 + CI）**：`crates/ffi/generated/kotlin` 不入库、`gradlew` 缺失、junit 未提交（A-23/A-24）；需在 CI 固化 `regenerate.sh` + 测试 + lint，并提交 wrapper 脚本/jar。

---

## 附录 A：Android × 桌面 × 服务端全量对齐表（简表）

| 能力 | Android 调用（`CoreRepository`/v2） | 桌面 action / 方法 | 服务端路由（main） |
|---|---|---|---|
| 密码登录 | `login()` `CoreRepository.kt:135` | `identity.session.login` `core-contract.ts:193`；`app-service.ts:631` | identity 登录路由（`identity_mount.rs:84-93`） |
| 注册 | `register()` `:137` | `identity.session.register` `:194` | identity 路由 |
| 会话恢复 | 0.6.1 壳侧 `SessionRestoreCoordinator`（AndroidKeyStore 加密密文冷启动恢复 + `CoreGateway.setToken`）；`WxlikeCore.session()` 仍用于取身份字段 | `identity.session.restore` `:198`；`restoreAuth()` `app-service.ts:604` | identity session |
| 静默续期（#685 起 FFI 统一） | `AppContainer.refreshSessionAfterUnauthorized()` → FFI `WxlikeClient.refresh_session()`（`POST /api/sessions/refresh`，单飞/轮换在 `refresh_kernel`）；冷启动 `set_session_credentials` 注入完整凭证；`SessionExecutor` 401 刷新后重试一次 | 桌面桥 `identity.session.refresh`（如有） | `crates/platform/src/sessions.rs` `/api/sessions/refresh`（refresh 一次性轮换、重放吊销）；identity 轨 `/api/auth/refresh` 仍保留 |
| 登出 | `logout()` `:139` | `identity.session.logout` `:195`；`app-service.ts:729` | identity |
| 短信挑战/验证/重发 | `loginSmsChallenge/Verify/Resend` `:145-157` | **无**（C-01） | `/api/v1/identity/login/challenge|verify|resend` `identity_mount.rs:88-93` |
| QR 建票/轮询/兑换/扫码/批准/拒绝 | `qrCreate/Poll/Exchange/Scan/Bind/Approve/Reject` `:160-173` | `identity.qr_login.create/poll/cancel` `core-contract.ts:199-201`；`app-service.ts:651-694` | `/api/qr/login*` `identity_mount.rs:97-106` |
| 会话列表 | `conversations()` `:51` | `messaging.conversations.list` `:205`；`app-service.ts:741` | conv.list（经 FFI mapper `mappers.rs:105`） |
| 消息历史 | `history()` `:53` | `messaging.messages.page` `:206`；`app-service.ts:891` | 消息历史（`server/src/history/`） |
| 发送文本 | `sendText()` `:63` | `messaging.send` `:207`；`app-service.ts:923` | messaging send |
| 发送图片 | `sendImage()` `:74-103` | `media.upload.begin/part/complete` `:220-223` | `/api/v1/uploads/{id}/parts` `media_mount.rs:133` |
| 已读 | `markRead()` `:56` | `messaging.read` `:211`；`app-service.ts:1035` | messaging read |
| 未读 | `unread()` `:59` | （投影内） | conv unread |
| Outbox 状态/补发/重试/丢弃 | `outboxStatus/flushOutbox/retryOutbox/dropOutbox` `:107-113` | `messaging.retry` `:208`（模型不同：桌面侧重试服务端消息） | Rust 持久 outbox（client-native） |
| 媒体字节 | `mediaBlob()` `:120` | （媒体下载 action） | media 路由 |
| 连接状态 | `connect/disconnect/liveInfo` `:125-129`；`liveState/frameConnection` `:43-47` | `startEvents` `app-service.ts:1307` | 事件帧 |
| 联系人/好友 | **无**（v2 demo） | `relations.list/requests.*` `core-contract.ts:225-235`；`app-service.ts:1068-1131` | relations action |
| 群成员/设置/公告/备注 | **无**（v2 demo） | `relations.group.*` `:236-247`；`app-service.ts:1632-1710` | `/api/groups/{id}/...`（桌面注释） |
| 钱包/转账/红包 | **无**（假余额） | `wallet.*` `:253-259` | `commerce_mount.rs:95-102`、`withdrawal_mount.rs:37-39` |
| 通话 | **无**（假计时） | `call.*` `:264-272` | `/api/calls/*` `calls_mount.rs:35-50` |
| 存储 | **无**（硬编码） | `storageStatus/location/cacheClear` `app-service.ts:1714-1730` | 桥 action |
| 草稿/置顶/免打扰/撤回/转发 | **无** | `messaging.draft.*`、`conversation.pin/mute/read_all/ensure`、`message.recall/forward` `:209-218` | messaging action |
| 推送 token | `registerPushToken()` `:141` | （桌面平台通知 `platform.notification.show` `app-service.ts:1757`） | push 路由（未在本次范围核实） |

## 附录 B：未验证项与局限

1. **QUIC/UDP 传输**：Android Kotlin 侧未见 QUIC/UDP 代码；Rust 传输层（`crates/net`、`crates/mq`、`crates/rtc`）未在本域深审，标注未验证。
2. **Rust 侧登出清理范围**：`WxlikeClient.logout()` 是否清 `client.db` token meta、secrets、outbox，未在 Android 域内验证（需跨域审计 `crates/ffi/src/client/mod.rs`、`crates/client-native`）。
3. **桌面 `unread` 渲染语义**：桌面 `Conversation` mapper 对 `-1` 的处理未逐行核实（C-07）。
4. **CI/lint 门禁**：未读取仓库 CI 配置（本任务聚焦 Android 静态审计），lint/detekt 是否在 CI 存在标注未验证；Android 模块自身无 lint 配置已证实。
5. **运行时行为**：按约束未运行 gradle/未启动 App；所有结论为静态代码证据，`build/test-results` XML 仅作为“曾在本机跑通 8 例”的旁证。
6. **脏树 16 项在制品**：`wxlike-audit` 工作树含用户未提交改动，本报告只读取、未修改；v2 文件行号以审计时工作树内容为准，后续若用户继续编辑，行号可能漂移（以符号名+文件路径为准）。

---

*报告结束。所有结论均可按“文件:行”回溯；标注【v2未跟踪】的证据尚未进入 `origin/main`（`9fe3a6d`）。*
