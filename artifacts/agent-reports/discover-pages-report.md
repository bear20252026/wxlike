# 发现线（Discover）11 屏实现报告

- 分支 / worktree：`build/prefill-server` @ `/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 范围：发现主页改版（7 组顺序 + 细线彩色描边图标）+ 10 个二级页（朋友圈 / 视频号 / 直播 / 扫一扫 / 听一听 / 看一看 / 搜一搜 / 附近的人 / 游戏 / 小程序），连同主页共 **11 个屏幕**。
- 原则：**无真实接口只交付真实骨架 + 空态/阻塞，绝不用演示内容冒充**；不硬编码参考图中的人名 / 歌曲 / 文章 / 直播 / 游戏 / 小程序名称与数量；不造假成功、不 admin bypass；本线无任何 git 写操作。

> 说明：任务附带的 11 张 doubaocdn 参考图（`refs/01-discover-main.jpg … 11-mini.jpg`）已逐张 Read 并作为视觉基准；用户另传的 10+2 张 attachment 经 Read 确认为无关聊天/通话截图，未采用。

---

## 0. 结论速览（不伪造）

| 项 | 结果 | 证据 |
|---|---|---|
| 11 个屏幕独立文件（D7 一页一文件 + 一 VM + 一 UiState，≤600 行） | **是** | `ui/v2/pages/discover/*.kt` 13 个主文件 + `platform/` 3 个；最大 `DiscoverLogic.kt` 338 行、`AndroidDiscoverPlatform.kt` 305 行 |
| 纯逻辑 JUnit4 真跑 | **OK (21 tests)** | `artifacts/agent-reports/logs/discover-logic-tests.txt` |
| android-35 `android.jar` 编译校验（纯 android 系统层） | **通过，2 个 class** | `DiscoverSystemServices.kt`；命令见 §5.2 |
| gradle `:app:compileDebugKotlin` 中 **discover 包 + 本线接线文件 0 error** | **是** | `artifacts/agent-reports/logs/discover-compile-check.txt`（compile3） |
| 整包 `assembleDebug` / APK / 真机截图 | **BLOCKED** | FFI 生成物 98 错 + 并行 money/Pages 等 1770 错；无模拟器/真机，见 §6 |
| 10 个二级页真实业务数据 | **无接口，默认 Unavailable 诚实空态** | 各页 `DiscoverUiState.Unavailable(DiscoverPageKey.X.missingLayer)`，见 §2 |
| 扫一扫真实相机 / 附近的人真实定位 | **系统能力代码已落地（Camera2 / LocationManager / Photo Picker）**，运行时行为待设备验收 | §4 |
| 架构边界 6 条 + D1–D12 | **逐条合规** | §7 |

**一句话**：11 屏代码、路由、权限、纯逻辑测试与 android.jar 校验均已落地，discover 包在真实 gradle 编译中 0 错误；但整包被并行 FFI 生成物与其他代理半成品阻塞，且无设备，故 APK 运行时/截图验收与 10 个 feed 类页面的真实数据接入仍为 BLOCKED，报告不把“代码已写”说成“已在手机上跑通”。

---

## 1. 交付物清单

### 1.1 新增源码（均在 `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/discover/`）

| 文件 | 行数 | 职责 |
|---|---:|---|
| `DiscoverLogic.kt` | 338 | 纯 Kotlin（无 android import）：7 组分组 `buildDiscoverGroups()`、入口查找、朋友圈折叠、相对时间、四态 `DiscoverUiState` + `resolveDiscoverUiState`、`DiscoverPageKey` 十页缺失层文案、附近定位状态机、相机状态机、直播/游戏/小程序/听一听结构常量 |
| `DiscoverUiKit.kt` | 287 | 共享脚手架：`DiscoverLightScaffold` / `DiscoverDarkTopBar` / `DiscoverStateBody`（四态渲染，L117）/ `DiscoverUnavailablePanel`（L179）/ `DiscoverSectionTitle` / `DiscoverGrayBand` / `DiscoverPlaceholderBox` / `DiscoverMainIcon`（L267）/ `discoverToast` / `WxNav.openDiscover`（L50） |
| `DiscoverMainPage.kt` | 232 | 发现主页：顶栏「发现」+ 搜索/加号、7 组卡片、直播右侧诚实空槽、底部 `WxTabBar`；`DiscoverMainUiState`(L52) + `DiscoverMainViewModel`(L64) + `DiscoverMainPage`(L70) |
| `DiscoverMomentsPage.kt` | 206 | 朋友圈：全幅封面骨架 + 返回/相机 + 右下头像昵称槽 + 信息流卡片/九宫格/折叠；UiState L55 / VM L60 / 页面 L73 |
| `DiscoverChannelsPage.kt` | 166 | 视频号：沉浸黑底 + 关注/朋友/推荐 tab + 底部操作栏（无计数）；L39/L44/L59 |
| `DiscoverLivePage.kt` | 125 | 直播：黑底 + 7 分类横滑 + 双列卡结构预留；L39/L44/L57 |
| `DiscoverScanPage.kt` | 233 | 扫一扫：相机权限/预览/手电/前后摄/相册/AI 胶囊禁用；UiState L45 / VM L50 / 页面 L63 |
| `DiscoverListenPage.kt` | 166 | 听一听：搜索 + 双卡/音乐人/专辑骨架 + 迷你播放器「暂无歌曲」；L41/L45/L56 |
| `DiscoverLookPage.kt` | 129 | 看一看：头条占位 + 推荐灰带 + 问一问 + 文章卡骨架；L40/L45/L57 |
| `DiscoverSearchHubPage.kt` | 142 | 搜一搜：红标识 + 搜索框 + 问一问 + 热问空态 + 前往问一问；L41/L45/L56 |
| `DiscoverNearbyPage.kt` | 139 | 附近的人：定位权限 + 目标稿原句错误态 + 重试；L41/L45/L58 |
| `DiscoverGamePage.kt` | 156 | 游戏：朋友/圈子/找游戏 tab + 圈子横滑骨架 + 底部更多游戏；L43/L48/L61 |
| `DiscoverMiniPage.kt` | 162 | 小程序：最近/常用空槽 + 发现小程序 + 政务民生/交通出行分类壳；L40/L44/L56 |
| `platform/DiscoverPlatformApi.kt` | 71 | D10 纯接口：`DiscoverCameraApi`(L40) / `DiscoverLocationApi`(L53) / `DiscoverAlbumApi`(L61) / `DiscoverPlatform`(L67) + 状态枚举 L18/L28 |
| `platform/AndroidDiscoverPlatform.kt` | 305 | 真实实现：Camera2 预览/手电/翻转、LocationManager、Photo Picker、`rememberDiscoverPlatform()`、`DiscoverCameraPreview`；类 L41 |
| `platform/DiscoverSystemServices.kt` | 47 | 纯 android 检查层（权限/定位开关），可直接 android.jar 编译；`DiscoverSystemServices` |

### 1.2 新增测试

- `apps/mobile-android/app/src/test/java/com/wxlike/mobile/ui/v2/pages/discover/DiscoverLogicTest.kt`：21 个 JUnit4 用例（16 个 class），覆盖 7 组顺序、入口查找、折叠、相对时间、四态解析、十页缺失层、附近定位状态机、相机可预览判定、AI 不可用等。

### 1.3 修改的既有文件（仅最小接线，未改禁改清单）

| 文件 | 改动 |
|---|---|
| `ui/v2/WxTheme.kt` | `WxPage` 枚举新增 6 项 `LIVE/LISTEN/LOOK/SEARCH_HUB/NEARBY/GAME`（L293–298）；`MOMENTS` 标题→「朋友圈」(L287)、`CHANNELS`→「视频号」(L288) |
| `ui/v2/WxNav.kt` | 新增 11 个 discover import（L29–39）；`when` 分支接线 L173/175/176/178/180/181/182/183/184/185/201 |
| `ui/v2/navigation/WxDestination.kt` | sealed 新增 11 个 `Discover*` data object（L49–59）；`toPageAndArg()` 映射 L76–86 |
| `ui/v2/components/WxIcons.kt` | 在既有 `WxIcons` 内新增 `object DiscoverMore`（L1242，9 个细线图标）；**未改 `WxIconsV4.kt`** |
| `AndroidManifest.xml` | 新增 `CAMERA`(L27)、`ACCESS_FINE_LOCATION`(L29)、`ACCESS_COARSE_LOCATION`(L30) 及注释 L9–11/L26 |
| `ui/v2/pages/IntegrationMatrix.kt` | 更新发现主页/扫一扫/朋友圈/视频号/小程序/朋友圈主页行证据，新增 直播/听一听/看一看/搜一搜/附近的人/游戏 6 行 |

> 未编辑：`PagesA.kt`、`PagesC.kt`、`PagesD.kt`、`PagesE.kt`、`ui/v2/pages/money/**`、`ui/share/**`、`BuiltInEmoji*`、`ui/v2/pages/contacts/**`、`crates/ffi/**`。`git status` 中 PagesA/C/D/E 的 `M` 来自共享 worktree 的并行代理改动；本线对这四个文件 **0 次 Edit/Write**（grep 亦确认 PagesA/PagesD 无 `pages.discover` 引用）。

---

## 2. 11 屏逐页实现映射（原图元素 → 实现位置 → 数据来源/缺失层 → 空态行为）

> 行号均相对 `app/src/main/java/com/wxlike/mobile/ui/v2/pages/discover/`。四态统一由 `DiscoverUiKit.kt:117 DiscoverStateBody` 渲染：Loading L130 / Empty L136 / Failed L146 / Unavailable L164 / Ready L171。

### 2.1 发现主页（7 组改版）— `DiscoverMainPage.kt`
- **原图元素**：顶栏居中「发现」+ 右搜索/加号；白底分组、组间 8dp 浅灰；①朋友圈单独组 ②视频号+直播（直播右侧灰摘要+最近头像+红点）③扫一扫+听一听 ④看一看+搜一搜 ⑤附近的人 ⑥游戏 ⑦小程序；左细线彩色描边图标 + 右 chevron；底部 WxTabBar（发现选中）。
- **实现位置**：7 组数据唯一来自 `DiscoverLogic.kt:68 buildDiscoverGroups()`；顶栏 `DiscoverMainTopBar`（L109 起）；分组卡 `DiscoverGroupCard`/`DiscoverRow`（L135/L161）；直播右侧槽位 `LiveRecentTrailing`（L196）；底部 `WxTabBar`（页面尾部）；图标映射 `DiscoverUiKit.kt:267 DiscoverMainIcon`。
- **数据来源/缺失层**：主页是**本地静态导航枢纽**（D12 简单读取不加 UseCase），7 组为纯逻辑同步数据；无 live 通道时 `liveRecentAvailable=false`。
- **空态行为**：直播行右侧**诚实空槽**「暂无最近直播」+ 灰色占位头像，**不画红点、不渲染虚构主播**（`DiscoverMainPage.kt:205-211`）；主页经 `DiscoverStateBody`(L86) + `DiscoverMainUiState.hubState`(L52–56) 接入统一四态，默认 `Ready(groups.size)`，Loading/Empty/Failed/Unavailable 由 Kit 提供。加号点击 toast 明示「暂无发布/快捷入口数据通道」。

### 2.2 朋友圈 — `DiscoverMomentsPage.kt`
- **原图元素**：全幅封面、左上返回、右上相机、右下头像+昵称槽；白底信息流（头像/蓝昵称/正文/九宫格/时间/两点）、「余下 N 条」折叠。
- **实现位置**：页面 L73；`DiscoverMomentsUiState` L55 / `DiscoverMomentsViewModel` L60；`DiscoverStateBody` L86；封面/卡片/折叠子 Composable 同文件。
- **数据来源/缺失层**：`DiscoverPageKey.MOMENTS`（`DiscoverLogic.kt:187`）——FFI 无 `moment.*`、服务端无 moment 路由、无图片/视频媒体平面；`feedState` 默认 `Unavailable(DiscoverPageKey.MOMENTS.missingLayer)`（L56）。
- **空态行为**：默认 Unavailable 面板写清缺失层；封面/头像/昵称仅为中性骨架（昵称用「我」占位，**不调 FFI `me()`**，因 D6 禁止 UI import FFI）；不塞莲花封面/脐橙广告/「008」等参考图内容；点赞/评论/发布无通道不伪造。折叠纯逻辑 `remainingMoments`（`DiscoverLogic.kt:115`）、相对时间 `formatMomentRelative`（L129）已单测。

### 2.3 视频号 — `DiscoverChannelsPage.kt`
- **原图元素**：沉浸黑底、关注/朋友/推荐下划线 tab、顶部小窗/搜索/个人页、底部账号与点赞/转发/收藏/评论图标。
- **实现位置**：L59；UiState L39 / VM L44；`DiscoverStateBody` L72。
- **缺失层**：FFI 无 `video.feed/channels.*`、无视频媒体平面与播放管线；默认 Unavailable（L41）。
- **空态行为**：黑底骨架 + tab 可切换（本地态），中央 Unavailable；底部操作栏无任何伪造计数（不写 3.9万 等）。

### 2.4 直播 — `DiscoverLivePage.kt`
- **原图元素**：黑底、推荐/购物/助眠/看剧/颜值/资讯/同城横滑分类、双列直播卡。
- **实现位置**：L57；UiState L39 / VM L44；`DiscoverStateBody` L69；分类常量 `DiscoverLogic.kt`（`LIVE_CATEGORIES`）。
- **缺失层**：FFI 无 `live/rtc.*`、无拉流媒体平面；默认 Unavailable（L41）。
- **空态行为**：分类横滑为本地可切换骨架，列表区 Unavailable；不复制韦东奕/雷老等主播与观看数。

### 2.5 扫一扫 — `DiscoverScanPage.kt`（真实系统能力）
- **原图元素**：深色相机取景、顶部关闭/我的/更多、底部 AI 胶囊 + 手电/相册/翻转。
- **实现位置**：页面 L63；UiState L45 / VM L50；相机状态分支 `DiscoverStateBody` L84；平台 `rememberDiscoverPlatform()` L67；底部控制层 `ScanBottomOverlay`（L164，`modifier` 由父 BoxScope 传入 `Modifier.align(BottomCenter)`）；权限拒绝页 `ScanPermissionDenied` L216。
- **数据来源/缺失层**：相机预览/手电/翻转/相册走 `platform/AndroidDiscoverPlatform.kt`（Camera2 + Photo Picker，D10）；**AI 识别/翻译/记住此刻/记住朋友无服务接口**，`aiAvailable=false`。
- **空态行为**：未授权显示真实权限引导（不显示假取景）；相机不可用落 Unavailable（L84）；AI 胶囊 `enabled=false` 且点击 toast 明示未接入；相册仅返回 uri 并 toast 说明 AI 未接入，不做假识别结果。

### 2.6 听一听 — `DiscoverListenPage.kt`
- **原图元素**：灰圆角搜索、推荐歌曲双卡、推荐音乐人横滑+换一批、推荐专辑、底部迷你播放器。
- **实现位置**：L56；UiState L41 / VM L45；Failed L128 / Empty L129 / Unavailable L130（Loading 由 Kit 提供）；搜索框用 `WxButtons.WxSearchFieldV3`（L73，成员函数，非顶层）。
- **缺失层**：FFI 无 `music/audio.*`、无播放器；默认 Unavailable（L42）。
- **空态行为**：歌曲卡为「暂无推荐歌曲」灰骨架（不写 Adele/周兰等）；迷你播放器显示「暂无歌曲」；音乐人/专辑不造假名称。

### 2.7 看一看 — `DiscoverLookPage.kt`
- **原图元素**：头条占位、灰带「推荐」、「问一问」入口、文章卡（标题/回答赞/三图/关闭 x）。
- **实现位置**：L57；UiState L40 / VM L45；Failed L122 / Empty L123 / Unavailable L124；图标用 `WxIcons.Discover.Recommend`（WxIcons 中无 `Look` 命名，已修正）。
- **缺失层**：FFI 无 `article/feed.*`；默认 Unavailable（L41）。
- **空态行为**：头条/文章卡为结构骨架，不伪造标题、回答与点赞数。

### 2.8 搜一搜 — `DiscoverSearchHubPage.kt`
- **原图元素**：居中红色标识、白色搜索框/相机、绿色问一问、热问卡、底部「前往问一问」。
- **实现位置**：L56；UiState L41 / VM L45；Failed L118 / Empty L119（Unavailable 经 Kit）。
- **缺失层**：FFI 无 `search/hot.*`；默认 Unavailable（L42）。
- **空态行为**：热问区 Unavailable，不伪造「707 讨论 / 1.3万赞」；搜索框为不可输入的居中引导样式（`centered=true` + `onClick`）。

### 2.9 附近的人 — `DiscoverNearbyPage.kt`（真实定位 + 目标稿原句）
- **原图元素**：灰定位针、定位失败原句、重试。
- **实现位置**：页面 L58；UiState L41 / VM L45；Loading L84 / Unavailable L87 / 其余（Failed）L96；平台 `rememberDiscoverPlatform()` L62；定位状态机 `DiscoverLogic.kt:277 resolveNearbyState`，原句常量 `NEARBY_LOCATION_ERROR_TEXT`（`DiscoverLogic.kt:259`）。
- **数据来源/缺失层**：定位权限 + LocationManager 开关为真实系统能力（D10）；**附近用户/POI 无 `discovery.location/nearby.*` 通道**。
- **空态行为**：拒绝/关闭定位时**逐字展示目标稿原句**「无法获取你的位置信息。请尝试返回后重新进入本功能。」并提供重试；已授权但无 nearby 数据时落 Unavailable，**绝不伪造附近用户**。

### 2.10 游戏 — `DiscoverGamePage.kt`
- **原图元素**：朋友/圈子/找游戏 tab、横滑圈子（更多圈子入口+占位）、信息流卡、底部更多游戏。
- **实现位置**：L61；UiState L43 / VM L48；Loading L101 / Failed L102 / Empty L103 / Unavailable L104。
- **缺失层**：FFI 无 `game/center.*`；默认 Unavailable（L45）。
- **空态行为**：tab 与圈子横滑为本地骨架，不复制任何游戏圈子/玩家昵称/动态。

### 2.11 小程序 — `DiscoverMiniPage.kt`
- **原图元素**：搜索「搜索小程序」、最近使用/我的常用 4 空槽、我的小程序、发现小程序灰带、政务民生/交通出行分类。
- **实现位置**：L56；UiState L40 / VM L44；Failed L108 / Empty L109 / Unavailable L110；搜索框 `WxButtons.WxSearchFieldV3`（L73）。
- **缺失层**：FFI 无 `miniapp.*`、无小程序包与运行时/目录；默认 Unavailable（L41）。
- **空态行为**：最近/常用为空槽，分类仅保留「政务民生/交通出行」壳与通用图标，**不硬编码拼多多/政务平台等名称与图标**。

---

## 3. 路由接入（规则 6 / D8）——精确位置

### 3.1 新增枚举（`ui/v2/WxTheme.kt`，`enum class WxPage` 起 L273）
新增 6 个强类型枚举名（L293–298）：

```
LIVE("直播")  LISTEN("听一听")  LOOK("看一看")  SEARCH_HUB("搜一搜")  NEARBY("附近的人")  GAME("游戏")
```

既有复用：`DISCOVER`(L286)、`MOMENTS`(L287 标题改「朋友圈」)、`CHANNELS`(L288 标题改「视频号」)、`MINI`(L289)、`SCAN`(L291)、`MOMENTS_HOME`(L315)。

### 3.2 `WxNav.kt` 接线（`ui/v2/WxNav.kt`）
- 11 个 discover import：**L29–39**。
- `when` 分支（`WxPage -> 页面`）：

| WxPage 枚举 | WxNav 行 | 页面 |
|---|---:|---|
| `DISCOVER` | L173 | `DiscoverMainPage(nav)` |
| `CHANNELS` | L175 | `DiscoverChannelsPage(nav)` |
| `MINI` | L176 | `DiscoverMiniPage(nav)` |
| `SCAN` | L178 | `DiscoverScanPage(nav)` |
| `LIVE` | L180 | `DiscoverLivePage(nav)` |
| `LISTEN` | L181 | `DiscoverListenPage(nav)` |
| `LOOK` | L182 | `DiscoverLookPage(nav)` |
| `SEARCH_HUB` | L183 | `DiscoverSearchHubPage(nav)` |
| `NEARBY` | L184 | `DiscoverNearbyPage(nav)` |
| `GAME` | L185 | `DiscoverGamePage(nav)` |
| `MOMENTS_HOME` | L201 | `DiscoverMomentsPage(nav)` |

### 3.3 强类型目的地（D8，`ui/v2/navigation/WxDestination.kt`）
- sealed interface 内新增 11 个 `data object`：**L49–59**（`DiscoverMain/DiscoverMoments/DiscoverChannels/DiscoverLive/DiscoverScan/DiscoverListen/DiscoverLook/DiscoverSearchHub/DiscoverNearby/DiscoverGame/DiscoverMini`）。
- `toPageAndArg()` 映射：**L76–86**（各自映射到上表 WxPage，`arg=null`）。
- 主页跳转统一走 `WxNav.openDiscover(dest)`（`DiscoverUiKit.kt:50`，内部 `push(WxDestination)` 重载）；**未用裸 `String?` 塞多种 id**，LIVE/LISTEN/LOOK/NEARBY/GAME 各自独立 destination。

> 规则 6 要求的「需要改 `WxPage` / `WxNav` 的精确位置（文件:行 + 新增枚举名）」即本节：`WxTheme.kt:293-298`（6 个新枚举）、`WxNav.kt:29-39`（import）与 `WxNav.kt:173-185,201`（分支）、`WxDestination.kt:49-59,76-86`（目的地与映射）。

---

## 4. 系统能力与权限（D10，相机 / 定位 / 相册）

- **接口层（页面不散落 ActivityResult/权限代码）**：`platform/DiscoverPlatformApi.kt`
  - `DiscoverCameraApi` L40（`status`/`torchOn`/`requestPermission`/`toggleTorch`/`flipCamera`/`release`）
  - `DiscoverLocationApi` L53（`status`/`requestPermission`/`refresh`）
  - `DiscoverAlbumApi` L61（`pickImage`）
  - `DiscoverPlatform` L67 聚合；状态枚举 `DiscoverCameraStatus` L18、`DiscoverLocationStatus` L28。
- **实现层**：`platform/AndroidDiscoverPlatform.kt`（类 L41）
  - Camera2 预览 / 手电 / 前后摄切换（匿名 `camera` 对象 L66–73，递归调用已用 `this@AndroidDiscoverPlatform` 限定；`toggleTorch` L228、`flipCamera` L240、`releaseCamera` L247）。
  - `LocationManager` 定位与开关检测；Photo Picker 相册；`rememberDiscoverPlatform()` 提供 Compose 入口；`DiscoverCameraPreview` 承载 `TextureView`。
- **纯 android 检查层**：`platform/DiscoverSystemServices.kt`（相机权限、精/粗定位权限、定位开关组合状态），仅依赖 `android.*`，已用 android.jar 编译通过（§5.2）。
- **页面侧**：`DiscoverScanPage.kt` / `DiscoverNearbyPage.kt` 只调用 `platform.camera.*` / `platform.location.*`（grep 确认页面内无 `ActivityResult`/`checkSelfPermission`/`rememberLauncherForActivityResult`）。
- **Manifest**：`AndroidManifest.xml` 新增 `CAMERA`(L27)、`ACCESS_FINE_LOCATION`(L29)、`ACCESS_COARSE_LOCATION`(L30)，运行时动态申请；无能力时页面落 `Unavailable`（扫一扫 `DiscoverScanPage.kt:84`、附近 `DiscoverNearbyPage.kt:87`）。
- **无能力返回 Unavailable**：相机不可用 / 定位被拒且无 nearby 通道 / 相册仅返回 uri 而 AI 缺失，均不伪造结果。

---

## 5. 真实验证（命令与输出）

### 5.1 纯逻辑 JUnit4（21 tests，OK）
脚本：`agent workspace/build/run-discover-tests.sh`；日志：`artifacts/agent-reports/logs/discover-logic-tests.txt`。

```
JUnit version 4.13.2
.....................
Time: 0.444
OK (21 tests)
```

### 5.2 android-35 `android.jar` 编译校验（纯 android 系统层）
`DiscoverSystemServices.kt` 以 `-cp android-35/android.jar:kotlin-stdlib` 经 kotlinc 2.0.21 编译，`COMPILE_EXIT=0`，产出 2 个 class：
`DiscoverLocationAvailability.class`、`DiscoverSystemServices.class`（仅 kotlin-home 警告，无 error）。

### 5.3 gradle `:app:compileDebugKotlin --offline`（真实编译，compile3）
证据：`artifacts/agent-reports/logs/discover-compile-check.txt`（完整日志在 agent workspace `build/gradle-compile3.log`）。

```
discover/pages 错误: 0
WxNav.kt 错误: 0
WxTheme.kt 错误: 0
navigation/WxDestination.kt 错误: 0
IntegrationMatrix.kt 错误: 0
总 e=1770（均在本线之外：PagesA 295、core/WxlikeCore 282、PagesD 122、money/* 118+54+51+47+3、
crates/ffi/generated/wxlike_ffi.kt 98、ChatsPage 41、search/SearchViewModel 39、ProfileEditPage 36、CoreFailure 20 …）
BUILD FAILED in 38s（GRADLE_EXIT=1，失败点为 FFI 生成物与并行代理半成品，非 discover 包）
```

> 说明：discover 包在真实 gradle 类路径（androidx + compose + 模块源码）下 **0 error**；compile1→compile2→compile3 期间修复了：①`WxColor/WxType` 误从 `.components` 导入（实际在 `ui.v2` 包 `WxTheme.kt`）；②`WxSearchFieldV3` 是 `WxButtons` 成员函数；③`Discover.Look` 不存在（应为 `Discover.Recommend`）；④`ScanBottomOverlay` 内 `Modifier.align` 作用域；⑤`AndroidDiscoverPlatform` 匿名对象递归调用；⑥相机/封面遮罩字面色统一为 `WxColor.*.copy(alpha)` token。

---

## 6. BLOCKED 与缺失项（不掩盖）

1. **整包 `assembleDebug` 失败**：`crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt` 98 个错误（缺 `WxlikeException/LiveInfo/ConversationList/Ffi*` 等类型，L2797 `Missing '}'`、L7187 `Unclosed comment`），连带 `core/WxlikeCore.kt`(282)、`CoreFailure.kt`(20)、`CoreGateway.kt`(8)；另有并行代理的 `PagesA/PagesD/money/*/ChatsPage/search/ProfileEdit/contacts` 等 1770 错。**这些均非本线文件**，需 FFI 生成物修复与并行代理收尾后才能整包编译。
2. **无模拟器 / 真机**：相机预览、手电、前后摄、定位授权弹窗、Photo Picker、底部 Tab 与手势的运行时/像素验收 **BLOCKED**；本报告不声称已在设备上跑通。
3. **10 个 feed 类页面无运行时接口**：朋友圈 / 视频号 / 直播 / 听一听 / 看一看 / 搜一搜 / 附近的人(业务数据) / 游戏 / 小程序 / 扫一扫 AI，均缺 FFI 或服务端路由与媒体平面；当前为真实骨架 + Unavailable，待对应 data 层与服务端接入后替换 `DiscoverUiState`。
4. **`WxIcons.kt:251` 既有错误** `Unresolved reference 'group'`（`Contacts.Tag`，远离本线新增的 `DiscoverMore` L1242），属并行/既有问题，本线未扩大、未擅自改共享文件。
5. **截图验收**：参考图比对仅做到代码结构/顺序/元素对齐，未做真机截图 diff（缺设备与可安装 APK）。

---

## 7. 边界合规自证（逐条 是/否 + 证据行号）

### 7.1 架构边界新规 6 条

| # | 要求 | 结论 | 证据 |
|---|---|---|---|
| 1 | 禁止往 `PagesA.kt`/`PagesD.kt` 新增页面或大块逻辑；11 屏全部独立文件 `ui/v2/pages/discover/*.kt`（≤600 行）；`PagesC/PagesD` 仅最小接线；主页若在大文件中需抽出 | **是** | 11 屏 + 共享 Kit + platform 共 16 个文件均在 `pages/discover/`，最大 338 行（`DiscoverLogic.kt`）；`grep pages.discover PagesA.kt PagesD.kt` = `NONE_IN_A_D`；本线未编辑 PagesA/C/D/E（`git status` 的 M 为并行共享改动）；主页已独立为 `DiscoverMainPage.kt`（L70），未堆入 PagesC/PagesD |
| 2 | `ui/` 禁止新增 `import uniffi.wxlike_ffi.*` | **是** | 对 `pages/discover/` 全量 `grep "import uniffi"` 仅命中 `DiscoverLogic.kt:12` 的 **KDoc 说明文字**（非 import）；实际 import 数 = 0；UI 只依赖 `CoreRepository`/UiModel/StateHolder（本线页面甚至未直接用 Repository，纯本地 + platform 接口） |
| 3 | 禁止新增 v2 与旧 `ui/AppNav`/`ui/chat`/`ui/conversations`/`ui/login` 交叉引用 | **是** | `grep -E "ui\.AppNav|ui\.chat|ui\.conversations|ui\.login|import .*\.(chat|conversations|login)\." pages/discover/` = `NONE` |
| 4 | 每个新页面必须有 Loading/Empty/Failed/Unavailable 四态（无接口→Unavailable 并写清缺哪层） | **是** | 共享渲染器 `DiscoverUiKit.kt:117 DiscoverStateBody`（Loading L130 / Empty L136 / Failed L146 / Unavailable L164 / Ready L171）；11 页各自持有 `XxxUiState`+`XxxViewModel`，逐页四态见 §7.3；无接口页默认 `Unavailable(DiscoverPageKey.X.missingLayer)`（如 `DiscoverMomentsPage.kt:56`、`DiscoverChannelsPage.kt:41`、`DiscoverLivePage.kt:41`、`DiscoverListenPage.kt:42`、`DiscoverLookPage.kt:41`、`DiscoverSearchHubPage.kt:42`、`DiscoverGamePage.kt:45`、`DiscoverMiniPage.kt:41`）；扫一扫/附近走系统状态机 + Unavailable |
| 5 | 图标仅允许 `WxIcons`/`WxIconsV4`/`WxBrandIcons`，禁第四套；细线彩色描边扩展现有集合；颜色/间距走 token | **是** | 全部图标引用为 `WxIcons.*`（`grep` 统计无 `WxIconsV4`/`WxBrandIcons` 之外的新集合，`grep "^(object|class) Wx(Icon|Brand)"` = `NONE_NEW_SET`）；新增细线图标挂在既有 `WxIcons.DiscoverMore`（`WxIcons.kt:1242`），未改 `WxIconsV4.kt`；颜色统一 `WxColor.*`（相机/封面遮罩已改为 `WxColor.ink/white.copy(alpha=…)`），间距沿用既有 v2 `dp` 体系（项目无独立 spacing token 对象，与 PagesA–F 一致） |
| 6 | 新增路由必须独立页面文件，并单独列出改 `WxPage`/`WxNav` 精确位置（文件:行 + 新增枚举名）；禁止裸 `String?` 塞多 id | **是** | 11 个独立页面文件；`WxTheme.kt:293-298` 新增 6 枚举；`WxNav.kt:29-39` import、`WxNav.kt:173-185,201` 分支；`WxDestination.kt:49-59` sealed data object、`L76-86` 映射；LIVE/LISTEN/LOOK/NEARBY/GAME 各自 destination，`arg=null`，无裸 `String?` |

### 7.2 D1–D12 收紧项

| 项 | 结论 | 证据 |
|---|---|---|
| **D6** 仅 `data` 层可 `import uniffi.wxlike_ffi.*`，UI 不许直接 import | **是** | discover UI 包 0 个 FFI import（见 7.1-2）；本线无 feed 接口，故未在 data 层新增 FFI 调用，UI 仅经 `platform.api` 与本地纯逻辑 |
| **D7** 一页一文件 + 一 ViewModel(StateHolder) + 一 UiState，单页 ≤600 行；11 页 11 文件 + 各自 StateHolder | **是** | 11 个页面文件各含 `XxxUiState` + `XxxViewModel`（见 §2 各行号）；最大 338 行（`DiscoverLogic.kt`，非页面），页面最大 233 行（`DiscoverScanPage.kt`） |
| **D8** 导航用 `sealed interface WxDestination` + 强类型 id，禁裸 `String?`；LIVE/LISTEN/LOOK/NEARBY/GAME 各自 destination | **是** | `WxDestination.kt:49-59` 11 个 `data object`；`toPageAndArg()` L76–86；`WxNav.openDiscover` 走 `push(WxDestination)`（`DiscoverUiKit.kt:50`） |
| **D9** 图标只保留 `WxIcons` 公共入口，V4/Brand 退内部实现；细线彩色图标挂 `WxIcons` 体系 | **是** | 新图标在 `WxIcons.DiscoverMore`（`WxIcons.kt:1242`）；未新增/修改 V4、Brand 集合 |
| **D10** 相机/定位/相册走 `platform.api`，页面不散落 ActivityResult 与权限代码；无能力返回 Unavailable | **是** | `DiscoverPlatformApi.kt:40/53/61/67`；`AndroidDiscoverPlatform.kt` 实现；页面仅调接口（§4）；无能力 → `DiscoverScanPage.kt:84`、`DiscoverNearbyPage.kt:87` |
| **D12** 简单读取不加 UseCase | **是** | 分组/折叠/时间/状态机均为 `DiscoverLogic.kt` 顶层纯函数（`buildDiscoverGroups` L68 等），全包无 UseCase 类 |

### 7.3 11 页四态逐页核对（回执第 4 行）

| 页面 | UiState / VM | Loading | Empty | Failed | Unavailable | 说明 |
|---|---|---|---|---|---|---|
| 发现主页 | `DiscoverMainUiState` L52 / `DiscoverMainViewModel` L64 | Kit L130 | Kit L136 | Kit L146 | Kit L164 | 默认 Ready（本地 7 组），经 `DiscoverStateBody` L86；直播槽位诚实空态 |
| 朋友圈 | L55 / L60 | Kit | Kit | Kit | 默认 L56 | `DiscoverStateBody` L86 |
| 视频号 | L39 / L44 | Kit | Kit | Kit | 默认 L41 | Body L72 |
| 直播 | L39 / L44 | Kit | Kit | Kit | 默认 L41 | Body L69 |
| 扫一扫 | L45 / L50 | 相机 OPENING/REQUESTING | — | 相机 UNAVAILABLE L84 | L84 | 系统状态机 + 权限拒绝页 |
| 听一听 | L41 / L45 | Kit | L129 | L128 | L130 | 显式分支 |
| 看一看 | L40 / L45 | Kit | L123 | L122 | L124 | 显式分支 |
| 搜一搜 | L41 / L45 | Kit | L119 | L118 | Kit | 显式分支 |
| 附近的人 | L41 / L45 | L84 | Kit | L96(else) | L87 | 定位状态机 + 原句错误 |
| 游戏 | L43 / L48 | L101 | L103 | L102 | L104 | 四态显式齐全 |
| 小程序 | L40 / L44 | Kit | L109 | L108 | L110 | 显式分支 |

> 「Kit」表示由共享 `DiscoverStateBody`（`DiscoverUiKit.kt:117`）统一提供该态分支；页面持有 `DiscoverUiState` 字段并把状态传入渲染器。扫一扫/附近的人额外有系统能力状态机（相机/定位），其业务数据缺失仍落 Unavailable。

---

## 8. 剩余架构债务（仍在大文件的新增/旧内容 + 拆分计划；不粗暴回滚）

**现状（默认不算通过，待 cleanup）**：发现线新代码已全部在 `pages/discover/` 独立文件并由 `WxNav` 路由；但旧发现线 Composable 仍留在大文件中，且**已不被 `WxNav` 路由（死代码）**：

| 旧位置 | 旧符号 | 现状 |
|---|---|---|
| `ui/v2/pages/PagesB.kt:51` | 旧 `DiscoverPage`（发现主页旧版） | 已被 `DiscoverMainPage` 取代，WxNav 不再引用 |
| `ui/v2/pages/PagesB.kt:232` | 旧朋友圈动态页 | 已被 `DiscoverMomentsPage` 取代 |
| `ui/v2/pages/PagesB.kt:253` | 旧视频号页 | 已被 `DiscoverChannelsPage` 取代 |
| `ui/v2/pages/PagesC.kt:46` | 旧 `MiniPage` | 已被 `DiscoverMiniPage` 取代 |
| `ui/v2/pages/PagesC.kt:78` | 旧 `ScanPage`/`ScanFrame`/`ScanAction` | 已被 `DiscoverScanPage` 取代（真实相机） |
| `ui/v2/pages/PagesF.kt:14` | 旧 `MomentsHomePage` | 已被 `DiscoverMomentsPage` 取代（MOMENTS_HOME） |
| `ui/v2/WxNav.kt` 旧 import | `DiscoverPage/ChannelsPage/MiniPage/MomentsHomePage/ScanPage` | 保留未删（仅 unused warning），避免与并行代理冲突 |

**拆分 / 删除计划（需与并行代理协调，单独 cleanup 提交）**：
1. 待 FFI 生成物修复、整包可编译后，先全局确认上述旧符号无其他路由/反射引用；
2. 删除 `WxNav.kt` 中 5 个旧 import 与旧 `when` 分支（若仍残留），删除 PagesB/PagesC/PagesF 中对应旧 Composable；
3. 若 PagesB/PagesC/PagesF 内仍有被其他线复用的共享子组件，先迁到 `pages/discover/` 或 `components/` 再删，**不做粗暴整文件回滚**；
4. 清理后跑 `:app:compileDebugKotlin` + JUnit，确认 discover 包仍 0 error；
5. 共享 worktree 中 PagesA/C/D/E 的 `M` 状态来自并行代理（语音/钱包/通讯录等），本线未触碰，合并顺序需 MainAgent 统一协调。

**其他债务**：`WxIcons.kt:251` 既有 `group` 未解析（非本线）；`DiscoverUiKit.kt` 等存在少量未使用 import（Kotlin warning，不影响编译），cleanup 时一并清理。

---

## 9. 给 MainAgent 的五行回执（照抄格式）

```
1. 任务卡已更新架构合规项：是（#7 架构边界合规自证 in_progress→本报告 §7 逐条 是/否+行号；D1–D12 已写入验收）
2. 新增/修改文件：新增 ui/v2/pages/discover/ 下 16 个 kt（11 页面 + DiscoverLogic/DiscoverUiKit + platform 3）+ DiscoverLogicTest.kt；修改 WxTheme.kt、WxNav.kt、navigation/WxDestination.kt、components/WxIcons.kt、AndroidManifest.xml、pages/IntegrationMatrix.kt；日志 artifacts/agent-reports/logs/discover-logic-tests.txt 与 discover-compile-check.txt
3. 是否触碰红线：PagesA/PagesD 大块新增=否；ui 新增 import uniffi=否；新增旧 UI 交叉引用=否；图标第四套=否；仅 data 层 import FFI=是（UI 包 0 个 FFI import）；路由用 WxDestination 强类型=是（11 个 data object + toPageAndArg）；每页一 VM/一 UiState=是（11 页各一，最大页面 233 行/单文件 ≤600）
4. 11 个页面四态：主页=是（Kit 四态+默认 Ready）；朋友圈=是；视频号=是；直播=是；扫一扫=是（系统状态机+Unavailable）；听一听=是；看一看=是；搜一搜=是；附近的人=是（定位状态机+原句错误）；游戏=是；小程序=是（逐页行号见报告 §7.3）
5. 剩余架构债务：旧 DiscoverPage/PagesB:51、旧朋友圈 PagesB:232、旧视频号 PagesB:253、旧 MiniPage PagesC:46、旧 ScanPage PagesC:78、旧 MomentsHomePage PagesF:14 及 WxNav 5 个旧 import 仍在大文件中但已不被路由（死代码）；计划在 FFI 修复+整包可编译后单独 cleanup 提交，先确认无引用再删/迁，不粗暴回滚；PagesA/C/D/E 的 M 为并行代理共享改动，本线未编辑，需统一合并协调
```

---

### 附：验证命令复现
- 纯逻辑：`bash <agent-workspace>/build/run-discover-tests.sh` → `OK (21 tests)`。
- android.jar：`kotlinc -cp android-35/android.jar:kotlin-stdlib DiscoverSystemServices.kt -d <out>` → 2 class，exit 0。
- 整包编译：`gradle :app:compileDebugKotlin --offline` → discover 包与本线接线 0 error；BUILD FAILED 仅因 FFI/并行文件（见 §5.3、§6）。
