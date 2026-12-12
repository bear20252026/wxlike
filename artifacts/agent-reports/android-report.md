# Android v2 客户端「演示数据冒充真实功能」清理报告

- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`（分支 `build/prefill-server`，HEAD `570f949`）
- 独占范围：`apps/mobile-android/**` 与本报告；**未**改动 `crates/**`、`server/**`、`apps/desktop-web/**`、`ui/**`、`docs/**`（这些目录在共享工作树中存在其它代理的并行改动，本代理未触碰、未回滚）。
- 本轮**只做只读 git 操作**（`status/diff/show/log`），未执行 `git add/commit/push/checkout/reset/stash`。
- 本机无 Android SDK / NDK / JDK / Kotlin 编译器，**未在本机编译**；本报告所有结论均为 Kotlin 静态自检，**不声称编译通过**。编译证据待 CI APK workflow（`mobile-apk.yml`）或装有 JDK17 + Android SDK35 的机器产出。

---

## 0. 结论摘要

- 删除演示数据层 `ui/v2/data/WxMock.kt`（含 **17 个 `wx*` 演示 val** 与一批演示模型类型），全模块已无 `ui.v2.data` / `WxMock` 引用。
- 44 个路由页面全部处理并在 `IntegrationMatrix.kt` 落表：**REAL 5 · PARTIAL 4 · BLOCKED 35**；另列 3 个二维码交接入口子项，矩阵共 **47 条**（BLOCKED 合计 38 条 = 35 页面 + 3 入口子项）。
- 能接真实后端的页面（会话/聊天/通讯录/好友资料/新的朋友）走 `CoreRepository` → `WxlikeCore` 的 45 个类型化 FFI 方法，具备加载/空/错误三态，错误透出真实 message，**无假成功**。
- 接不了的域统一渲染诚实阻塞组件 `WxBlockedScreen`（写明缺失层，写操作入口只提示原因、不写状态、不 toast 成功）。
- 旧 `PagesD.kt` 自述状态表（原 REAL/PARTIAL/DEMO 混报）已重写为 `IntegrationMatrix`（REAL/PARTIAL/BLOCKED + `文件:行号` 证据），并由设置页「版本与接入状态」Sheet 打开（`PagesD.kt:1087`）。
- **扫码/同步代理接管项本轮一律未改实现，矩阵与本报告单列 BLOCKED**（见第 7 节），未删除任何二维码/扫码入口，避免回归。

---

## 1. 范围与硬约束遵守

| 约束 | 遵守情况 |
| --- | --- |
| 只改 `apps/mobile-android/**` 与报告 | 是。`git status` 中 `crates/`、`apps/desktop-web/`、`Cargo.lock` 的改动为其它代理并行产出，本代理未编辑 |
| 禁止 git 写操作 | 是。仅 `git status/diff/show/log`，HEAD 仍为 `570f949` |
| 禁止 SSH/生产 API/高频重试 | 是。本轮无任何网络/服务器写操作 |
| 不得声称编译通过 | 是。第 6 节明确未编译 |
| 拒绝演示数据冒充、拒绝补丁式修复、拒绝 admin bypass、拒绝伪造成功 | 是。删演示层、统一阻塞态、成功 toast 仅存在于真实 `onSuccess` 分支 |
| 扫码/同步代理交接保护 | 是。见第 7 节，6 个交接面全部 BLOCKED 标注、实现原样保留 |

---

## 2. 改动文件清单

### 2.1 删除（1）

- `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/data/WxMock.kt`（-287 行）
  - 删除 17 个演示 val：`wxPeople`、`wxChats`、`wxMessages`、`wxContactIndex`、`wxMoments`、`wxDiscoverFeed`、`wxVideos`、`wxMiniApps`、`wxFavorites`、`wxCards`、`wxStickers`、`wxServicesGrid`、`wxArticles`、`wxSettings`、`wxQuickActions`、`wxChatTools`、`wxFriendRequests`。
  - 同时删除 `WxPerson/WxChat/WxMessage/WxMoment/WxVideo/WxMiniApp/WxFavorite/WxCard/WxArticle/WxSettingGroup/WxService/WxFriendRequest/WxFavKind/WxMe` 等演示模型类型。删除前全模块 grep 确认仅 `ui/v2/pages` 引用。

### 2.2 新增（2）

- `ui/v2/pages/WxBlocked.kt`（141 行）：`WxBlockedState` / `WxBlockedScreen` / `WxBlockedSettingsRow` 共享诚实阻塞组件；右侧固定「未接入」，点击仅 toast 具体缺失原因，不切换开关、不写状态。
- `ui/v2/pages/IntegrationMatrix.kt`（378 行）：`IntegrationRow` + `integrationMatrix`（47 条）+ `IntegrationStatusSheet`（设置页可打开的计数徽标与逐行证据 Sheet）；`HANDOFF_REASON` 常量固化交接固定原因原文。

### 2.3 修改（23 个跟踪文件，`git diff --stat`：+790 / -5755）

| 文件 | 主要改动 |
| --- | --- |
| `pages/ChatsPage.kt` | 删 Demo 分支与 `wxChats/wxQuickActions/WxChat` 扩展；纯函数 `resolveChatsUiState` 四态；repo=null 渲染 `ChatsCoreUnavailablePane`（含「重新打开核心」真实动作）；首页「+」面板改本地静态 `homeQuickActions`，按真实可达性导航或给阻塞原因 |
| `pages/PagesA.kt` | `ChatPage` 删 debug 参数、demo 消息回退、伪造群系统流/红包/转账气泡、`WxMessage.toChatBubble`、种子假图；新增 `myName`、`ChatHistoryErrorPane`（真实错误+重试）、相册走真实 `PickVisualMedia`，其余附件给具体缺失层 toast；通讯录/好友资料/新的朋友（P0）保持 |
| `pages/PagesB.kt` | `DiscoverPage` 保留导航枢纽视觉（PARTIAL），入口全部改真实路由或具体缺失层 toast；`MomentsPage/ChannelsPage/OfficialPage` 改 `WxBlockedScreen` |
| `pages/PagesC.kt` | `Mini/Search/Reading/Location` 改阻塞态；**`ScanPage` 按交接从 HEAD 逐字恢复，未改** |
| `pages/PagesD.kt` | 登录页 4 处「可先进入演示界面」误导文案改为核心未就绪提示；`StatusPage` 改阻塞；**`MyCodePage` 二维码灰块与保存入口按交接保留**（仅昵称/ID 改真实 `me()`）；收藏/卡包/表情改阻塞；`SettingsPage` 重写为 PARTIAL（服务器地址只读、`liveState`、`outboxStatus/flushOutbox`、`logout` 仅成功才 `reset(LOGIN)`、错误透出、打开矩阵 Sheet） |
| `pages/PagesE.kt` | 钱包/收付款/转账/红包/通话 5 页整体 `WxBlockedScreen` |
| `pages/PagesF.kt` | 朋友圈主页/小店卡包/贴图作品 3 页整体 `WxBlockedScreen` |
| `pages/MePage.kt` | 服务→`WxPage.WALLET`；收藏/动态/作品/小店/表情→对应路由；状态胶囊→`STATUS`；头部错误行透出真实 error；**右上角「我的二维码」入口按交接原样保留（`MePage.kt:183`）** |
| `pages/GroupInfoPage.kt` | 改阻塞态；**群二维码入口保留为只读 blockedRows 一行（`GroupInfoPage.kt:19`）并写交接原因** |
| `pages/ChatSettingsPage.kt`、`StoragePage.kt`、`PaymentChatPage.kt`、`AccountSecurityPage.kt`、`AvCallSettingsPage.kt`、`ChatHistoryPage.kt`、`DisplaySettingsPage.kt`、`FriendPermissionsPage.kt`、`MoreSettingsPage.kt`、`NotificationSettingsPage.kt`、`PrivacyPermissionsPage.kt`、`SettingsOtherPage.kt` | 12 个二级页全部重写为 `WxBlockedScreen`（开关不伪造生效、不显示伪造占用/账单/权限） |
| `app/src/test/.../ChatsPageStateTest.kt` | 去掉 Demo 用例，覆盖空/失败/重建 Loading/重试序列/成功 Ready，对齐 `ChatsUiState` 与 `resolveChatsUiState` |

> `ProfileEditPage.kt` 经核查已合规（`me/updateProfile` 三态、保存失败显示错误、无假成功），**本轮未改**；其「我的二维码」行按交接保留（`ProfileEditPage.kt:180`）。

---

## 3. 44 个路由页面级完成矩阵

> 证据为最终工作树 `文件:行号`（页面 Composable 声明行；REAL/PARTIAL 另附关键接线行）。矩阵代码载体见第 4 节。

### 3.1 计数

- **REAL 5**：会话列表、聊天详情、通讯录、好友资料、新的朋友。
- **PARTIAL 4**：发现、我、设置、个人资料编辑。
- **BLOCKED 35**：其余 35 个路由页面（含交接的登录扫码流程、扫一扫、我的二维码）。
- 另列 **3 个二维码交接入口子项**（非独立路由），矩阵合计 47 条。

### 3.2 REAL（5）

| 页面 | 证据 | 真实通道 / 三态 |
| --- | --- | --- |
| 会话列表 `ChatsPage` | `ChatsPage.kt:68`；`conversations()` `ChatsPage.kt:84`；`resolveChatsUiState` `ChatsPage.kt:230`；核心未就绪 `ChatsPage.kt:287` | `CoreRepository.conversations()`；Loading/Empty/Ready/Failed 四态；repo=null 显示核心未就绪与「重新打开核心」 |
| 聊天详情 `ChatPage` | `PagesA.kt:94`；`markRead` `PagesA.kt:138`、`history` `PagesA.kt:139`；`sendText` `PagesA.kt:188`；`sendImage` `PagesA.kt:243`；错误态 `PagesA.kt:370,438` | 历史/已读/文本/图片/outbox 重试走 FFI；历史失败显示真实错误与重试；无演示消息、无伪造群系统流 |
| 通讯录 `ContactsPage` | `PagesA.kt:968`；`friends()` `PagesA.kt:980`；`profile()` `PagesA.kt:982` | `friends()` 三态（P0 已完成，本轮保持） |
| 好友资料 `ProfilePage` | `PagesA.kt:1150`；`profile()` `PagesA.kt:1161` | 按 uid 拉真实 profile，可发起好友申请 |
| 新的朋友 `NewFriendsPage` | `PagesA.kt:1304`；`friendRequestsIncoming` `PagesA.kt:1334`；accept/decline | incoming/outgoing 与接受/拒绝走 FFI，失败透出错误 |

### 3.3 PARTIAL（4）

| 页面 | 证据 | 局部真实 / 剩余阻塞 |
| --- | --- | --- |
| 发现 `DiscoverPage` | `PagesB.kt:51` | 纯导航枢纽，入口跳真实路由；目的地多为 BLOCKED，故不记 REAL |
| 我 `MePage` | `MePage.kt:54`；`me()` `MePage.kt:117`；二维码入口 `MePage.kt:183` | 头部昵称/ID 来自 `me()` 并透出错误；服务/收藏/动态/作品/小店/表情跳 BLOCKED 页；右上角二维码入口交接保留 |
| 设置 `SettingsPage` | `PagesD.kt:921`；`liveState` `PagesD.kt:930`；`outboxStatus` `PagesD.kt:951`；`flushOutbox` `PagesD.kt:966`；`logout` `PagesD.kt:984`；矩阵 Sheet `PagesD.kt:1087` | 登出、服务器地址只读、连接态、发件箱状态/补发为真实动作；其余二级设置页 BLOCKED |
| 个人资料编辑 `ProfileEditPage` | `ProfileEditPage.kt:50`；`me()` `ProfileEditPage.kt:68`；`updateProfile` `ProfileEditPage.kt:87`；二维码行 `ProfileEditPage.kt:180` | 名字/签名真实保存并显示错误；头像/性别/地区/手机号/铃声/地址无通道；二维码行交接保留 |

### 3.4 BLOCKED（35 个路由页面）

| 页面 | 证据 | 缺失层 / 说明 |
| --- | --- | --- |
| 登录（扫码登录二维码与扫码登录流程） | `PagesD.kt:91`；QR 调用 `PagesD.kt:546`；`wxQrMatrix` `PagesD.kt:694`；`WxQrPlaceholder` `PagesD.kt:726`；`qrCreate` `PagesD.kt:235` | **交接**：见第 7 节。短信/账号链路已接 FFI（`PagesD.kt:183,215,259`），但本页含交接的扫码登录流程，按交接口径整页 BLOCKED |
| 朋友圈 `MomentsPage` | `PagesB.kt:232` | 无 `moment.*` FFI、服务端无路由、无媒体平面；不渲染伪造动态 |
| 视频号 `ChannelsPage` | `PagesB.kt:253` | 无 `video.feed/channels.*`、无视频媒体/播放管线 |
| 订阅号 `OfficialPage` | `PagesB.kt:273` | 无 `official/article.*`、无图文媒体平面 |
| 小程序 `MiniPage` | `PagesC.kt:46` | 无 `miniapp.*`、无小程序包/运行时平面 |
| 搜索 `SearchPage` | `PagesC.kt:61` | 无全局 `search.*`；friends/conversations 仅全量列表，不构成搜索契约 |
| 扫一扫 `ScanPage` | `PagesC.kt:78`；`ScanFrame` `PagesC.kt:139`；`ScanAction` `PagesC.kt:162` | **交接**：见第 7 节，按 HEAD 原样恢复 |
| 文章阅读 `ReadingPage` | `PagesC.kt:179` | 无 `article.*`、无图文媒体平面 |
| 位置共享 `LocationPage` | `PagesC.kt:194` | 无 `discovery.location.*`、无定位/实时位置平面 |
| 我的状态 `StatusPage` | `PagesD.kt:759` | 无 `status.*`、无媒体平面 |
| 我的二维码（名片码）`MyCodePage` | `PagesD.kt:781`；`me()` `PagesD.kt:789`；灰块 `PagesD.kt:813` | **交接**：见第 7 节；仅昵称/ID 改真实 `me()`，二维码灰块与保存入口保留 |
| 收藏 `FavoritesPage` | `PagesD.kt:858` | 无 `favorite.*`、无收藏媒体平面 |
| 卡包 `CardsPage` | `PagesD.kt:878` | 无 `card.*`、无卡券/核销平面 |
| 表情 `StickersPage` | `PagesD.kt:898` | 无 `sticker.*`、无表情资源平面 |
| 服务（钱包）`WalletPage` | `PagesE.kt:14` | 无 `commerce/wallet.*`、无支付清算平面；不渲染伪造余额 |
| 收付款 `PayPage` | `PagesE.kt:31` | 无 `pay.*`、无扫码与清算平面 |
| 转账 `TransferPage` | `PagesE.kt:47` | 无 `transfer.*`、无资金转账平面 |
| 红包 `RedPacketPage` | `PagesE.kt:62` | 无 `redpacket.*`、无资金/媒体平面 |
| 音视频通话 `CallPage` | `PagesE.kt:77` | 无 `call/rtc.*`、无 WebRTC 媒体平面 |
| 朋友圈主页 `MomentsHomePage` | `PagesF.kt:14` | 同朋友圈缺失层 |
| 小店与卡包 `ShopCardsPage` | `PagesF.kt:29` | 无 `shop/card.*`、无商品/支付平面 |
| 贴图作品 `StickerWorkPage` | `PagesF.kt:44` | 无 `sticker.*`、无图片创作/资源平面 |
| 群聊信息 `GroupInfoPage` | `GroupInfoPage.kt:12`；群二维码行 `GroupInfoPage.kt:19` | 无 `group.*`（成员/名称/公告/设置均未导出）；群二维码入口交接保留 |
| 聊天设置 `ChatSettingsPage` | `ChatSettingsPage.kt:12` | 无 `settings.*` 持久化；开关不伪造生效 |
| 存储空间 `StoragePage` | `StoragePage.kt:12` | 无 `storage.*`、CoreRepository 无缓存清理入口；不显示伪造占用 |
| 支付消息 `PaymentChatPage` | `PaymentChatPage.kt:12` | 无 `commerce/pay.*`；不渲染伪造账单 |
| 账号安全 `AccountSecurityPage` | `AccountSecurityPage.kt:12` | 无 `account.security.*`（改密/设备/应急联系人） |
| 音视频通话设置 `AvCallSettingsPage` | `AvCallSettingsPage.kt:11` | 无 call/rtc FFI、无媒体平面、无 settings 持久化 |
| 聊天记录管理 `ChatHistoryPage` | `ChatHistoryPage.kt:12` | 无 `history.manage.*`、无本地消息库清理方法 |
| 界面与显示 `DisplaySettingsPage` | `DisplaySettingsPage.kt:11` | 无 `settings.*`（深色/字号/语言）持久化 |
| 朋友权限 `FriendPermissionsPage` | `FriendPermissionsPage.kt:12` | 无 `friend.permission.*`；好友申请仅 create/accept/decline |
| 更多设置 `MoreSettingsPage` | `MoreSettingsPage.kt:11` | 无 `settings.*` 持久化 |
| 通知设置 `NotificationSettingsPage` | `NotificationSettingsPage.kt:12` | 无 `settings.notification.*`；`registerPushToken` 仅注册 token |
| 个人信息与权限 `PrivacyPermissionsPage` | `PrivacyPermissionsPage.kt:11` | 无 `privacy.*` |
| 其他功能 `SettingsOtherPage` | `SettingsOtherPage.kt:11` | 无 `discover/assist.*` |

### 3.5 二维码交接入口子项（3 个，非独立路由，矩阵另列）

| 入口 | 证据 | 状态 |
| --- | --- | --- |
| 我页·右上角「我的二维码」 | `MePage.kt:183` | BLOCKED（交接） |
| 个人资料编辑·「我的二维码」行 | `ProfileEditPage.kt:180` | BLOCKED（交接） |
| 群聊信息·「群二维码」行 | `GroupInfoPage.kt:19` | BLOCKED（交接） |

---

## 4. 页面级矩阵的代码载体

- 矩阵数据与 Sheet：`ui/v2/pages/IntegrationMatrix.kt`
  - `internal data class IntegrationRow(title, status, evidence, detail, handoff)`
  - `internal val integrationMatrix: List<IntegrationRow>`（47 条；REAL 5 / PARTIAL 4 / BLOCKED 38）
  - `internal const val HANDOFF_REASON`：交接固定原因原文（见第 7 节），6 个交接行均以 `"【交接】" + HANDOFF_REASON + ...` 引用，避免文案漂移。
  - `IntegrationStatusSheet(onDismiss)`：设置页「版本与接入状态」打开（`PagesD.kt:1087`），含计数徽标与逐行 `文件:行号` 证据。
- 旧 `PagesD.kt` 内原 `routeStatusTable / RouteStatus / StatusBadge / AboutDemoSheet` 等自述表已随设置页重写移除；状态表统一收敛到 `IntegrationMatrix.kt`，避免两处口径不一致。

---

## 5. 静态自检记录（命令与输出摘要）

> 以下均为本轮在云主机（Linux，无 Kotlin 编译器）实际执行的只读检查；输出为摘要，完整命令可在 worktree 复跑。

1. **演示层残留引用**
   `grep -rn "ui.v2.data\|WxMock\|WxPerson\|WxChat\b\|WxMessage\b" app/src`
   → 仅 `WxNav.kt:184` 一条注释提到「WxChat 控件」（非已删类型引用）；无代码引用。

2. **`wx[A-Z]` 演示标识符残留**
   `grep -rnoE "wx[A-Z][A-Za-z0-9_]*" ui/v2/pages/PagesD.kt`
   → 仅 3 处，全部属于扫码登录二维码交接保护：`PagesD.kt:694 wxQrMatrix`（定义）、`:733`（调用）、`:774 wxCodeStyles`（历史注释）。非演示 fixture。

3. **路由与页面函数交叉校验（Python 静态脚本）**
   - `WxPage` 枚举 46 项；页面内全部 `WxPage.*` 引用 **NONE 越界**。
   - `WxNav.kt` 穷举 `when` 分发 44 个目标，**缺失函数 NONE**；`pages/*.kt` 声明 44 个 `*Page` 函数，**未被分发 NONE**。

4. **未使用 import 检查（Python 按简单名在非 import 行出现次数）**
   → 清理后除 `getValue/setValue`（`by remember{}` 委托必需，属误报）外**无未使用 import**；本轮从 `PagesA/PagesB/PagesD/IntegrationMatrix` 移除了真实未使用导入。

5. **括号平衡（剥离字符串/注释后统计 `()/{}/[]`）**
   → 24 个 `pages/*.kt` 全部 `{'()': 0, '{}': 0, '[]': 0}`，无拼接断档。

6. **FFI 方法一致性**
   - `core/WxlikeCore.kt` 共 **45** 个类型化方法（与任务口径一致）。
   - 页面内 `r./repo.` 调用名（`conversations/history/markRead/sendText/sendImage/outboxStatus/flushOutbox/retryOutbox/me/friends/friendRequestsIncoming/createFriendRequest/acceptFriendRequest/declineFriendRequest/login/loginSmsChallenge/loginSmsVerify/loginSmsResend/qrCreate/qrPoll/qrExchange/updateProfile/session/liveState` 等）**全部存在于 `CoreRepository` 公共 API**；本轮未新增任何 `CoreRepository`/`WxlikeCore` 方法。
   - 页面**未调用** `qrScan/qrApprove/qrReject/qrBind` 等扫码交接方法，未新增扫码/同步实现。

7. **矩阵计数与交接原因覆盖（Python）**
   → 47 行 `{REAL:5, PARTIAL:4, BLOCKED:38}`；`handoff = true` 6 行；`HANDOFF_REASON` 常量存在且被 6 个交接行引用。

8. **证据行号有效性（Python）**
   → 矩阵中全部 `文件:行号` 引用均在对应文件行数范围内；REAL/PARTIAL 行首证据均指向 `fun` 声明行。

9. **成功 toast 真实性人工复核**
   - `PagesA.kt:1391`「好友申请已发送」位于 `createFriendRequest(...).onSuccess`；
   - `ProfileEditPage.kt:92`「已保存」位于 `updateProfile(...).onSuccess`；
   - 其余「演示/未接入」字样均为否定性说明或交接保留 toast（见第 7 节），无伪造成功。

10. **单元测试符号对齐**
    `ChatsPageStateTest.kt` 引用的 `ChatsUiState.Loading/Empty/Ready/Failed`、`resolveChatsUiState(items,error)`、`normalizeChatsErrorMessage(Throwable)`、`ChatItem(...)` 均在 `ChatsPage.kt:205/230/244/393` 定义且签名匹配；测试覆盖空/失败/重建 Loading/重试序列/成功 Ready。

---

## 6. 编译与验证限制（务必知悉）

- 本机（云主机 Linux）**无 `kotlinc`/JDK/Android SDK/NDK**，未执行 `gradle assembleDebug` 或 `testDebugUnitTest`，**不能声称「已编译通过」**。
- 已完成的是：符号/路由/import/括号/调用一致性的 Kotlin 静态自检（第 5 节）。
- 待办验证：
  1. CI APK workflow（`mobile-apk.yml`，由另一代理触发）或本地 `:app:assembleDebug` 编译；
  2. `:app:testDebugUnitTest`（需在 `app/build.gradle.kts` 补 `testImplementation("junit:junit:4.13.2")`，本轮按约束未改 gradle；测试文件头注释已写明运行方式）；
  3. 真机/模拟器三态与 FFI 错误透出的人工验收。
- 最近一次成功 APK 为 0.5.2（`deliverable-0.5.2-real-contacts/android/app-debug.apk`，35,300,384 bytes），**早于本轮改动**，不能作为本轮编译证据。

---

## 7. 已划归扫码/同步代理，本轮未动（单列）

> 固定原因原文（矩阵 `HANDOFF_REASON`，6 个交接行统一引用）：
> **「由扫码/同步代理接管，缺 FFI scanText/scanImageBase64/scanConfirm/qrEncode 与真机相机验证」**

本轮对以下实现**保持现状原样**，仅在矩阵/本报告标 BLOCKED，未删除入口、未改逻辑、未补假实现：

1. **登录页二维码生成与扫码登录流程**（`PagesD.kt`）
   - `WxQrPlaceholder`（`PagesD.kt:726`）、`wxQrMatrix`（`PagesD.kt:694`）、登录表单内调用（`PagesD.kt:546`）与 `QrLoginForm`/`qrCreate/qrPoll/qrExchange` 流程；登录页头注释已加 BLOCKED 交接标注（`PagesD.kt:81` 起，仅注释）。
   - 短信/账号密码登录链路（`PagesD.kt:183,215,259`）为本轮既有真实接线，未改动其流程；因页面含交接的扫码登录流程，矩阵整页按交接口径标 BLOCKED，不记 REAL/PARTIAL。
2. **扫一扫 `ScanPage`**（`PagesC.kt:78`，含 `ScanFrame` `:139`、`ScanAction` `:162`）
   - 本轮曾整体重写为阻塞态，收到交接指令后已从 `git show HEAD:...PagesC.kt` **逐字恢复**原实现（取景框/手电筒/相册扫码 toast），未改一行逻辑。
3. **「我的二维码」入口（我页）**：`MePage.kt:183` 的 `WxIconBtn(WxIcons.Me.QrCode, "我的二维码")` 与点击 toast 原样保留。
4. **「我的二维码」入口（个人资料编辑）**：`ProfileEditPage.kt:180` 的 `WxSettingsRow("我的二维码", value="未实现", ...)` 原样保留。
5. **群二维码入口**：`GroupInfoPage.kt:19` 在重写后的 `blockedRows` 中保留「群二维码」只读行（点击仅提示交接原因），未删除。
6. **账号同步/游标逻辑**：本轮**未新增、未修改**任何同步/游标/`scanText/scanImageBase64/scanConfirm/qrEncode` 相关实现；`CoreRepository`/`WxlikeCore` 未改动，页面未调用 `qrScan/qrApprove/qrReject/qrBind`。

> 说明：`PagesC.kt:123,131`（ScanPage 内「相册扫码未接入」「手电筒本地演示」toast）与 `PagesD.kt:841`（MyCodePage「保存图片未接入」toast）为 **HEAD 既有交接保留文案**，非本轮新增的演示冒充；其能力本身待扫码/同步代理落地。

---

## 8. 未完成项与后续建议

1. **编译验证未做**：见第 6 节，需 CI/本地 Android 构建确认；静态自检不能替代编译器（尤其 uniffi 生成类型 `OutboxSummary/FlushReport/LiveState/FfiProfile` 的字段以生成代码为准，本轮已对照既有 `OutboxPanel.kt` 用法核对 `pending/failed/sent/retrying/failed`）。
2. **扫码/同步代理第二阶段**：落地 `scanText/scanImageBase64/scanConfirm/qrEncode` 与真机相机后，将第 7 节 6 个交接面从 BLOCKED 转 REAL/PARTIAL，并同步更新 `IntegrationMatrix.kt` 与本报告行号。
3. **BLOCKED 域的真实通道补齐**：朋友圈/视频号/订阅号/钱包/转账/红包/通话/群/设置持久化等需服务端路由 + FFI 方法 + 媒体平面三者齐备后再接线；当前统一阻塞态是有意为之，避免演示数据回潮。
4. **单元测试依赖**：`ChatsPageStateTest.kt` 需在 `app/build.gradle.kts` 加 JUnit 依赖后由 `testDebugUnitTest` 执行；本轮未改 gradle（超出授权最小范围）。
5. **共享工作树并行改动**：`crates/`、`apps/desktop-web/`、`Cargo.lock` 存在其它代理改动，提交时请按目录拆分，勿把本代理未触碰的文件纳入本报告对应提交。

---

### 附：证据行号采集方式

- 页面声明行：`grep -rn "^fun [A-Za-z0-9_]*Page(" apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/`
- 关键接线行：对 `conversations/history/sendText/outboxStatus/flushOutbox/logout/me/updateProfile/liveState` 等符号在对应文件 `grep -n`。
- 矩阵行号在每次 `PagesD.kt` 注释增删后已重新采集并脚本校验（全部 `文件:行号` 在文件行数范围内）。
