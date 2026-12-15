# UI v2 交付矩阵：页面 ↔ 后台能力 ↔ 实现状态

> 版本：0.2.0-ui（debug）｜范围：`apps/mobile-android` 展示层｜后台/契约：**未改动**
>
> 配套文档：`ui-v2-contract-matrix.md`（27 页契约审计）、`ui-v2-page-spec.md`（页面写法规范）、`ui-v2-page-audit.md`（结构审计报告）

## 1. 27 页实现矩阵

状态口径：`已接入`＝调用真实 FFI/API 且成功路径可走；`部分接入`＝同页部分动作真实（如登录、退出登录），其余为演示；`演示数据`＝后端无可用契约或客户端未封装，界面完整但写操作禁用/仅提示。

| # | 页面 | 实现位置 | 数据来源 | 后台能力 / 契约 | 状态 | 用户可见的状态提示 |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 聊天列表 CHATS | `pages/ChatsPage.kt:72` | `CoreRepository.conversations()`；核心未就绪时用 `wxChats` | `conv.list`（COMPOSITE）→ `ConversationList(ConversationRow)` | **已接入** | 真接时提示「已接入本地核心 conv.list · 服务端未返回消息预览与时间戳」；降级时「演示数据 · 未连接本地核心」 |
| 2 | 聊天详情 CHAT | `ui/v2/pages/chat/ChatPageScreen.kt:116` | `history()/sendText()/markRead()/session()`；降级只读 `wxMessages` | `conv.history`、`msg.send`、`conv.ack`、`me.info` | **已接入**（文本） | 发送成功只提示「已加入发送队列」（outbox 语义）；失败显示 `SendOutcome.error` 并可重试；图片气泡标「media_id 未渲染（DE-2）」 |
| 3 | 通讯录 CONTACTS | `ui/v2/pages/chat/ChatPageScreen.kt:720` | `wxContactIndex` | `friend.list` 仅 CoreHandle 通用通道可达，`CoreRepository` 未封装（CE-1） | 演示数据 | 「演示数据 · friend.list 未在数据层封装（CE-1）」 |
| 4 | 好友资料 PROFILE | `ui/v2/pages/chat/ChatPageScreen.kt:875` | `wxPerson()` | `profile` 读取端点未进 cmd catalog（EE/SE/DE） | 演示数据 | banner 标注缺口；「发消息」仍可进真实 CHAT |
| 5 | 新的朋友 NEWFRIENDS | `ui/v2/pages/chat/ChatPageScreen.kt:1018` | `wxFriendRequests` | `friend.requests.*` 未封装（CE-1） | 演示数据 | 「接受」只改本地态 + toast「演示模式，未接入后端」 |
| 6 | 订阅号 OFFICIAL | `pages/PagesB.kt:911` | `wxArticles` | `article.*` 未进 cmd catalog/FFI（EE-2） | 演示数据 | 「演示数据 · article.* 未进 FFI 导出（EE-2）」 |
| 7 | 发现 DISCOVER | `pages/PagesB.kt:110` | 无（纯导航枢纽） | 无后端契约需求（MISSING/DEMO-ONLY） | 演示数据 | 「演示数据 · 导航枢纽页，无后端契约需求」 |
| 8 | 动态 MOMENTS | `pages/PagesB.kt:232` | `wxMoments` | `moment.*`（EE-2） | 演示数据 | 点赞为本地状态；发布 toast「演示模式，未接入后端」 |
| 9 | 短视频 CHANNELS | `pages/PagesB.kt:586` | `wxVideos` | `video.feed`（EE-2） | 演示数据 | 右上角小字角标标注演示 |
| 10 | 小程序 MINI | `pages/PagesC.kt:107` | `wxMiniApps` | `mini.*`（EE-2） | 演示数据 | 「演示数据 · mini.* 未进 FFI 导出（EE-2）」 |
| 11 | 搜索 SEARCH | `pages/PagesC.kt:243` | 本地遍历 `wxMessages/wxPeople/wxArticles` | `msg.search` 未封装（CE-2） | 演示数据 | 空结果用 `WxEmpty`；不伪造搜索结果 |
| 12 | 扫一扫 SCAN | `pages/PagesC.kt:518` | 无 | `discovery.scan.*`（EE-3）；`qr_login_scan` 仅登录用途 | 演示数据 | 「演示数据 · scan.* 未接入（EE-2）」，不伪造扫描成功 |
| 13 | 文章 READING | `pages/PagesC.kt:695` | `wxArticles` | `article.*`（EE-2） | 演示数据 | 点赞为本地状态；留言 toast |
| 14 | 位置共享 LOCATION | `pages/PagesC.kt:844` | `wxPeople` | `discovery.location.*` 服务端未挂载（SE-1） | 演示数据 | 「发起位置共享」禁用；「演示数据 · 未挂载（SE-1）」 |
| 15 | 我 ME | `pages/MePage.kt:60` | `session()` 真实登录态 + `wxMe` 展示 | `me.info` / `session`（已封装） | **部分接入** | 真接时「已接入本地核心 · 已登录 &lt;userId&gt;」；降级「演示数据 · 未连接本地核心」 |
| 16 | 我的状态 STATUS | `pages/原D合集.kt:846` | 本地状态表 | `status.*`（EE-2/CE-5） | 演示数据 | 选择仅本地生效，不提示「已发布」 |
| 17 | 我的二维码 MYCODE | `pages/原D合集.kt:984` | `WxMe.name` 哈希 + Canvas | 名片码（EE-5/SE-2）；登录票不能当名片码 | 演示数据 | 「保存到相册」toast「演示模式，未接入后端」 |
| 18 | 收藏 FAVORITES | `pages/原D合集.kt:1113` | `wxFavorites` | `favorite.*`（EE-2/CE-5） | 演示数据 | 点击 toast；空态 `WxEmpty` |
| 19 | 卡包 CARDS | `pages/原D合集.kt:1219` | `wxCards` | 卡证读取（EE-2/SE-4） | 演示数据 | 无领取/核销成功文案 |
| 20 | 表情 STICKERS | `pages/原D合集.kt:1327` | `wxStickers` | `sticker.*`（EE-2） | 演示数据 | 「添加表情」toast「演示模式，未接入后端」 |
| 21 | 设置 SETTINGS | `pages/原D合集.kt:1408` | `wxSettings` + 真实 `logout()` | 仅 `logout` 已封装；通知/隐私开关无契约（CE-4） | **部分接入** | 开关仅本地；退出登录真调 `repo.logout()` 后回 LOGIN |
| 22 | 登录 LOGIN | `pages/原D合集.kt:115` | `loginSmsChallenge/Verify/Resend`、`qrCreate/Poll/Exchange`、`login` | `identity.login.*` + `qr.login.*`（REAL） | **已接入** | 挑战失败直出 `CoreFailure.message`，不伪造「验证码已发送」；扫码按 `FfiQrPoll.state` 显示待扫描/已确认/已过期 |
| 23 | 服务 WALLET | `pages/PagesE.kt:140` | `wxServicesGrid` + 私有演示余额 | `commerce/services`（EE-2） | 演示数据 | 「演示数据 · commerce.* 未进 FFI 导出（EE-2）」 |
| 24 | 收付款 PAY | `pages/PagesE.kt:355` | Canvas 本地二维码 | `payment.*`（EE-2） | 演示数据 | 「演示页面，不产生真实交易」 |
| 25 | 转账 TRANSFER | `pages/PagesE.kt:537` | 自定义键盘（只改输入串） | `transfer.*`（EE-2） | 演示数据 | 转账按钮 **disabled** + 红字「未接入支付域，转账不可用（EE-2）」 |
| 26 | 红包 REDPACKET | `pages/PagesE.kt:745` | 本地动画 + 演示金额 | `redpacket.*`（EE-2） | 演示数据 | 「不产生真实资金」；开红包仅本地动画 |
| 27 | 视频通话 CALL | `pages/PagesE.kt:986` | 本地计时 + 占位画面 | `call.*` 媒体面无（EE-2/SE-3） | 演示数据 | 「通话媒体面未接入，不会真实接通」 |

**合计：已接入 3 页（CHATS / CHAT / LOGIN）、部分接入 2 页（ME / SETTINGS）、演示数据 22 页。**

## 2. 未完成的真实接入（按层归类，均为后台/契约缺口，本次不实现）

| 编号 | 层 | 缺口 | 阻塞页面 |
| --- | --- | --- | --- |
| EE-2 | FFI/命令目录 | `moment / article / video.feed / status / favorite / sticker / commerce / call / mini / services` 未进 `crates/cmd` CATALOG 与 `crates/ffi` 导出面（server 端点与 `contracts/` 多数已存在） | 6、8、9、10、13、16、18、19、20、23、24、25、26、27 |
| SE-1 | server | `discovery.location.*` 有契约与模块，但 `server/src/discovery_mount.rs` 未挂载 | 14 |
| SE-3 | 媒体平面 | 通话媒体面缺失（诚实 501），无接通/推流 | 27 |
| EE-3 | FFI | 通用扫码 `discovery.scan.*` 无导出（`qr_login_scan` 仅登录） | 12 |
| EE-5 / SE-2 | FFI/server | 个人名片码（非登录票）无契约 | 17 |
| DE-1 / DE-2 | 数据模型 | `conv.list` 无 `last_text/updated_at`；`msg.send` 无 `kind/media_id` 渲染链 | 1、2 |
| CE-1 / CE-2 / CE-4 / CE-5 | 客户端封装 | `friend.list`、`msg.search`、设置/隐私、内容域均只在 `CoreHandle.dispatch` 通用通道可达，`CoreRepository` 未封装 | 3、4、5、11、16、18、21 |

> 这些缺口的补齐需要改 `crates/`、`server/`、`contracts/`，**超出本次“只改展示层”的授权范围**，待确认后另行开任务。

## 3. 本次改动范围（“未触碰后台/core”核对）

改动仅落在：

```
apps/mobile-android/app/src/main/java/com/wxlike/mobile/MainActivity.kt   （入口切到 v2）
apps/mobile-android/app/build.gradle.kts                                  （versionCode 2 / versionName 0.2.0-ui）
apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/**          （新增：主题/组件/mock/导航/27 页）
apps/mobile-android/docs/ui-v2-page-spec.md                               （新增：页面规范）
apps/mobile-android/docs/ui-v2-contract-matrix.md                         （新增：契约审计）
apps/mobile-android/docs/ui-v2-implementation-matrix.md                   （本文件）
apps/mobile-android/docs/ui-v2-page-audit.md                              （新增：结构审计报告，脚本生成）
scripts/ui/{compile-check,build-apk,audit-pages-ui}.sh + README.md        （新增：本机构建/打包/审计脚本）
```

未改动：`crates/**`、`server/**`、`contracts/**`、`schema/**`、`deploy/**`、数据库迁移、任何 API/FFI 契约与后台技术选型。旧的 `ui/AppNav.kt`、`ui/login/LoginScreen.kt`、`ui/conversations/*`、`ui/chat/*` 保持原样（仅不再由 `MainActivity` 启动），后续可与 v2 合并。

核对命令：

```bash
git -C <repo> status --short
git -C <repo> diff --stat -- crates server contracts schema deploy   # 应为空
```

## 4. 构建与验证

| 项 | 结果 |
| --- | --- |
| Kotlin 编译 | `bash scripts/ui/compile-check.sh` → BUILD SUCCESSFUL（暖增量 ~90-125s） |
| 结构审计 | `bash scripts/ui/audit-pages-ui.sh` → **27/27 通过**（无占位、无 `TODO()`、无 http 资源、无第三方商标词） |
| APK | `apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk`，包名 `com.wxlike.mobile`，versionName `0.2.0-ui`，versionCode 2，三 ABI（arm64-v8a / armeabi-v7a / x86_64）`libwxlike_ffi.so` 齐全 |
| 启动验证 | `aapt2 dump badging` 确认 `launchable-activity: com.wxlike.mobile.MainActivity`；无设备/模拟器（VM 无 KVM），运行时启动未做真机验证，见交付说明 |
