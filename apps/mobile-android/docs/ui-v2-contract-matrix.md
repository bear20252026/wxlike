# UI v2 27 页 ↔ 现有 API/FFI 契约对照矩阵（只读审计）

> 审计对象：`wxlike-audit` 仓库（审计基线 commit `d5852b4`，只读）。
> 审计方式：逐个读真实代码（`crates/ffi/`、`crates/client-core/`、`crates/client/`、`crates/cmd/`、`contracts/`、`server/`、`crates/platform/`、`apps/mobile-android/.../core|data|ui`、`design/ui-v2/README.md`），不凭文件名或注释推断；`crates/ffi/generated/kotlin/.../wxlike_ffi.kt` 仅作导出面交叉验证。
> 产出约束：本文件是本次审计**唯一新增文件**；未修改 `crates/`、`server/`、数据库、API/FFI 契约或任何源码。
> 用途：供 UI v2 27 个页面（见 `ui-v2-page-spec.md`）对接时判断“能不能真接、缺在哪一层、UI 该如何表达状态”。

---

## 0. 怎么读这张表（状态定义与两层通道）

### 0.1 状态取值（只有三种，全表统一）

| 状态 | 判定标准 | UI 含义 |
| --- | --- | --- |
| `REAL` | 页面主数据/动作在 Android 数据层 `CoreRepository`（或登录流程的 `WxlikeCore`）已有**具名 suspend 方法**，且底层 FFI 导出 + cmd catalog/router + server 端点齐备，UI 可直接调用。 | 可直接接，真实渲染 + 真实写回执。 |
| `PARTIAL` | 契约 / server / FFI 通用通道至少一层存在，但缺 FFI 类型化方法（EE）、缺 server endpoint（SE）、缺 Android 封装（CE）或缺数据模型字段（DE），不能按现成仓库方法直接接。**必须写明缺口层。** | 只读/部分字段可接；未实现的写操作必须禁用并提示，不得伪造成功。 |
| `MISSING` | 仓库内无对应契约/实现，只能用演示数据。 | 演示态 + 显式 banner；所有写操作禁用或仅 toast。 |

> **`DEMO-ONLY` 是合规标注，不是第四种状态**：纯本地 UI 能力（如发现页导航枢纽、本地动画）即使没有后端契约，也可标 `MISSING（DEMO-ONLY）`，但只要存在真实契约，就必须标 `REAL` 或 `PARTIAL` 并写清调用路径。

### 0.2 手机端实际存在的两条 core 通道（不要混用）

1. **类型化 MVP 通道 `WxlikeClient`**（Rust `crates/ffi/src/client/mod.rs`，`#[uniffi::export]`）
   - Kotlin 封装：`core/WxlikeCore.kt`（`WxlikeCore.open(baseUrl, dbPath)`）→ 数据层 `data/CoreRepository.kt`。
   - 覆盖：登录/注册/会话、短信/QR 登录、会话列表/历史/未读/已读、文本/图片发送、持久 outbox、媒体分片上传/字节回读、推送 token。
   - 存储：独立 SQLite 文件 `ServerConfig.wxlikeDbPath`（`filesDir/wxlike-client.db`）。
2. **通用 JSON 命令通道 `CoreHandle`**（Rust `crates/ffi/src/core_handle.rs`，`#[uniffi::export]`）
   - Kotlin 封装：`core/CoreGateway.kt`（`CoreGateway.open(baseUrl, dataDir)`，`suspend fun request(actionId, params, idempotencyKey)`），事件流 `CoreGateway.events: SharedFlow<CoreEvent>`（`CoreEvent.kt`）。
   - 链路：`CoreHandle.dispatch` → `NativeCore.dispatch` → `Session.dispatch` → 先过 `crates/cmd/src/catalog`（`generated.rs` 由 `contracts/actions/registry.yaml` cmd 面生成，51 条登记 action），再走 `crates/client-core/src/runtime/router.rs` 的 `ROUTES`/`COMPOSITE`。**catalog 未登记的 action 一律回“未登记的命令”错误帧。**
   - 存储：目录形态 `ServerConfig.dataDir`（`filesDir/wxlike-core`，含 `client.db`）。与通道 1 必须物理隔离。

> **关键审计结论（易误判点）**：`friend.list`、`msg.search`、`me.info`、`friend.requests.*`、`friend.privacy.*` 等 action 在 **CoreHandle 通用通道已可达**（catalog + router + server 齐备，`CoreGateway.request` 可发），但 `CoreRepository` **没有具名方法、没有 Kotlin 模型**，UI 数据层目前只把 `gateway` 用于 `frameConnection` 与 `pendingJobCount()`（见 `CoreRepository.kt:30-31,116`）。因此这些页面在本矩阵中按 **`PARTIAL（CE 缺）`** 处理，而不是 `REAL`：UI 若要走通用通道，需自行拼 JSON、解析 `CoreEvent.Result.data`、做错误映射，属于“临时旁路”，不是已封装的仓库能力。

### 0.3 计数速览

- **REAL：3 页** —— `1 CHATS`、`2 CHAT`、`22 LOGIN`。
- **PARTIAL：23 页** —— 其余除 DISCOVER 外的全部页面。
- **MISSING：1 页** —— `7 DISCOVER`（`DEMO-ONLY` 纯本地导航）。
- 合计 27 行，与任务清单一一对应（核对脚本见文末附录 B）。

---

## 1. 27 页对照矩阵

> 表内路径均相对仓库根；`FFI` 指 `crates/ffi/src/`，`CE` 指 Android 客户端封装层，`SE` 指 server endpoint，`EE` 指 FFI 导出面，`DE` 指数据模型字段。

| # | 页面 | 页面 ID | 所需数据/动作 | 现有契约（精确到 符号名 + 文件路径） | 后端/FFI 状态 | UI 对接建议 |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 聊天列表 | `CHATS` | 会话列表、未读数、本地待发数、离线缓存、连接态 | FFI：`crates/ffi/src/client/mod.rs::WxlikeClient::conversations`（:274）；DTO `crates/ffi/src/types.rs::ConversationList/ConversationRow`（:41/:21）。Kotlin：`core/WxlikeCore.kt:88 conversations()` → `data/CoreRepository.kt:51 conversations()`。Action `conv.list`（`contracts/actions/registry.yaml` cmd 面，生成于 `crates/cmd/src/catalog/generated.rs`；复合路由 `crates/client-core/src/runtime/router.rs::COMPOSITE` :33、`composite::conv_list` :724，扇出 `GET /api/me`+`/api/groups/mine`+`/api/friends`+`/api/conv/{conv}/unread`）。server：`crates/platform/src/lib.rs:466-467` merge users/friends，`/api/groups/mine`、`/api/friends`、`/api/conv/{conv}/unread`。已接 UI：`ui/v2/pages/ChatsPage.kt:72-135`。 | **REAL**（主链路 FFI+CE+SE 齐备）。DE 非阻塞：`ConversationRow` 仅 `conv/kind/title/members/unread/pending`，缺最后一条消息/时间/头像/置顶/免打扰/草稿；直聊 `title` 现为 uid（`router.rs:746-755`、`crates/ffi/src/client/mappers.rs::conversation_row` :105）。 | 直接用 `repo.conversations()`；`unread` 缺省 -1 表示未知（`mappers.rs:112`），不要当 0。缺失字段用中性占位（`—`/`群聊 · N 人`），banner 按 `ChatsPage.kt` 现有 Info/Warn/Muted 三态表达；点击会话进 `CHAT`。 |
| 2 | 聊天详情 | `CHAT` | 历史消息、发送文本/图片、已读上报、图片字节、outbox 重试、撤回/转发（部分） | FFI：`history`（`mod.rs:286`）、`send_text`（:382）、`send_image`（:691）、`mark_read`（:342）、`unread`（:333）、`media_blob_get`（:751）、`flush_outbox`（:409）/`outbox_status`（:428）/`retry_outbox`（:451）/`drop_outbox`（:471）；DTO `ChatMessage/MessagePage/SendOutcome/UnreadState`（`types.rs:48/:68/:133/:76`）。Kotlin：`CoreRepository.kt:53 history`、`:63 sendText`、`:74 sendImage`（编排上传）、`:56 markRead`、`:120 mediaBlob`、`:107-113 outbox`。Action：`conv.history`（`router.rs:53` → `GET /api/history/{conv}`）、`msg.send`（`router.rs:257-265`，body `text/quote_of/idempotency_key/kind/media_id`，缺 `media_id` 的图片在发请求前被 `MEDIA_ID_REQUIRED` 拒绝，`:469-483`）、`conv.ack`（`router.rs:776` → `POST /api/conv/{conv}/read`）。server：`server/src/...` 经 `crates/platform` 与 `server/src/feature_apps.rs:113 history_routes`。旧三页之一 `ui/chat/ChatScreen.kt` 已接。 | **REAL**（文本 + 图片主链路）。DE/EE 非阻塞：发送侧仅文本/图片（无语音/视频/文件/转账/红包/位置 FFI 方法）；接收侧 `ChatMessage.kind` 为字符串，未知类型以 `[kind]` 占位（`crates/ffi/src/client/mappers.rs::row_to_message` :86-88）。 | 文本/图片直接接；发送结果以 `SendOutcome.state`（Pending/Sent/Failed）为准，失败显示 `error` 并给重试。语音/文件/转账/红包等气泡在 FFI 补齐前只读或禁用发送，禁止本地伪造消息 id/回执。 |
| 3 | 通讯录 | `CONTACTS` | 好友列表、字母分组、搜索、入口（新的朋友/群聊/标签/订阅号） | 契约：`contracts/domains/relations/contract.json`（friend.*）。catalog：`contracts/actions/registry.yaml` cmd 面（`friend.list` 等 13 条，生成于 `crates/cmd/src/catalog/generated.rs`）。路由：`router.rs:142-224`（`friend.list`→`GET /api/friends`；`friend.block.*`→`/api/blocks`；`friend.privacy.*`→`/api/settings/strangers`）。server：`crates/platform/src/domain/friends.rs`，`crates/platform/src/lib.rs:467` merge。FFI：**无** `WxlikeClient` 类型化好友方法（`mod.rs` 导出清单无 friend）；`CoreHandle.dispatch` 通用通道可达（`crates/ffi/src/core_handle.rs:672`）。Android：`core/CoreGateway.kt:123 request()` 可发，但 `data/CoreRepository.kt` 无好友方法、无 Friend 模型（`core/CoreModels.kt` 仅 `ConnectionState`）。 | **PARTIAL（CE 缺；FFI 仅通用通道）**。SE 齐备、契约齐备；缺 `CoreRepository` 具名封装 + Kotlin 模型（CE/DE）。 | 列表可先用 `gateway.request("friend.list")` 旁路验证，但正式 UI 需先补 CE（见缺口 CE-1）；未补前页面用演示数据 + “未接入” banner，不得把 mock 好友当真实关系。 |
| 4 | 好友资料 | `PROFILE` | 头像/昵称/区域/备注、备注修改、拉黑/删除、发消息入口 | server：`GET /api/profile/{user_id}`（`crates/platform/src/users.rs:27` 路由，`public_profile`；`crates/platform/src/domain/users.rs:90-94 PublicProfile{user_id,name,avatar}`）；`GET /api/me`→`Profile{user_id,name,avatar,signature}`（`users.rs:251-258`、`domain/users.rs:82-87`）。catalog：**无** `profile.get`（仅 `me.info`，`contracts/actions/registry.yaml` cmd 面（`generated.rs`）；`router.rs:127`）。写动作：`friend.remark.set`（`router.rs:183`→`PUT /api/friends/{user_id}/remark`）、`friend.remove`（:189）、`friend.block.add`（:201）。FFI/Android：无 profile 类型化方法与模型。 | **PARTIAL（EE + CE + DE 缺；SE 读端点有）**。`/api/profile/{user_id}` 存在但未进 cmd catalog/FFI，客户端无法经现有仓库调用。 | 资料页在 EE/CE 补齐前只读演示；“发消息”可跳 `CHAT`（conv id 可用顶层 `directConvId(a,b)`，`crates/ffi/src/client/mod.rs` 顶层函数；Kotlin `WxlikeCore` 未封装该顶层函数，需经 FFI 直接调或在 CE 补）。备注/拉黑/删除按钮禁用并提示未接入。 |
| 5 | 新的朋友 | `NEWFRIENDS` | 好友申请列表（ incoming/outgoing）、接受/拒绝、发起添加 | catalog：`friend.requests.incoming/outgoing/create/accept/decline`（`contracts/actions/registry.yaml` cmd 面 / `generated.rs`）。路由：`router.rs:148-179`（`GET /api/friends/requests/incoming|outgoing`、`POST /api/friends/requests`、`POST .../{req_id}/accept|decline`）。server：`crates/platform/src/domain/friends.rs`（`/api/friends/requests*`，`lib.rs:467`）。契约：`contracts/domains/relations/contract.json`。FFI：无类型化方法；CoreHandle 通用通道可达。Android：`CoreGateway.request` 可达，`CoreRepository` 未封装、无 Request 模型。 | **PARTIAL（CE 缺；FFI 仅通用通道）**。 | 申请列表/接受按钮在 CE 补齐前禁用或仅演示；接受/拒绝是写操作，禁止在演示态点击后提示“已接受”。补 CE 后按 `friend.requests.incoming` 拉取、`friend.request.accept` 写回。 |
| 6 | 订阅号 | `OFFICIAL` | 订阅号列表（头像+名称+最近一条）、未读、进入文章 | server：`GET /api/publishers`、`GET /api/publishers/{id}`、`GET /api/publishers/{id}/articles`、`POST /api/publishers/{id}/follow`、`GET /api/articles`、`GET /api/articles/{id}`、`POST /api/articles/{id}/read|react`（`crates/platform/src/domain/articles.rs`，`lib.rs:491` merge）。契约：`contracts/domains/content/contract.json`（`article.publisher.create`、`article.react`）。catalog/FFI/Android：**无** publisher/article action 与封装。 | **PARTIAL（EE + CE + DE 缺；SE 有）**。 | 列表与“最近一条”在 EE/CE 补齐前用演示数据；关注/未读/跳转 READING 不得伪造成功；可先做纯导航跳转（READING 自身亦 PARTIAL）。 |
| 7 | 发现 | `DISCOVER` | 动态/短视频/扫一扫/搜索/小程序/订阅号/服务入口、未读点 | 无页面专属后端契约；`design/ui-v2/README.md` 明确 `prototype/` 是“纯前端、local-state-only 设计原型，不是生产实现”。入口目标页：8/9/12/11/10/6/23（均见各行）。未读红点若要真实，可复用 `CHATS` 的 `conv.list`（REAL），但发现页主体是导航枢纽。 | **MISSING（DEMO-ONLY，纯本地导航）**。 | 入口全部可跳转（`WxNav.push`），但目标页未接入时在目标页内显示“演示数据/未接入”；入口红点不得用 mock 未读数冒充真实未读。 |
| 8 | 动态 | `MOMENTS` | 动态流（图文/九宫格）、点赞、评论、发布、草稿、封面 | server：`/api/moments/feed`、`/api/moments`、`/api/moments/{id}`、`/api/moments/{id}/likes|comments|report`、`/api/moments/drafts`、`/api/moments/album`（`crates/platform/src/domain/moments.rs`，`lib.rs:470`）；通用挂载 `server/src/content_mount.rs:115 POST /api/v1/content/actions/{action}` → `wxlike_content::http::dispatch`（:126-142）。契约：`contracts/domains/content/contract.json`（`moment.feed/publish/comment/report/draft.save`）。catalog/FFI/Android：无 `moment.*`。 | **PARTIAL（EE + CE + DE 缺；SE + 契约有）**。 | 流可在 EE/CE 补齐后接 `/api/moments/feed` 或 `moment.feed`；发布/点赞/评论为写操作，补齐前禁用并提示“未接入”，本地点赞态不得显示为服务端成功。 |
| 9 | 短视频 | `CHANNELS` | 全屏视频流、点赞/评论/分享、关注、播放进度 | server：`/api/videos/feed`、`/api/videos/{id}`、`/api/videos/{id}/like|comments|report`（`crates/platform/src/domain/video_feed.rs`，`lib.rs:494`）。契约：`contracts/domains/content/contract.json`（`video.feed/video.publish`）。catalog：`contracts/actions/registry.yaml` cmd 面（`generated.rs`）仅有 `video.select/stats/job.create/job.get/job.retry/view.report`（播放选码/转码/观看上报，`router.rs:225-301`），**无 feed 列表 action**；FFI/Android 无 feed 封装。 | **PARTIAL（EE + CE + DE 缺；SE 有；video.* 播放通道仅经 CoreHandle 通用通道且 CE 未封装）**。 | 播放/暂停等纯本地交互可演示；点赞/评论/关注/分享在真实 action 接通前禁用；不得用本地进度冒充服务端观看上报成功。 |
| 10 | 小程序 | `MINI` | 搜索、最近使用、分类推荐、安装/启动、授权 | server：`server/src/mini_mount.rs` 路由 `/api/miniapps`、`/api/mini/catalog/recommend|search`、`/api/mini/install`、`/api/mini/launch`、`/api/mini-grants*`、`/api/mini-installs*`、`/api/mini/package/verify|inspect`（`server/src/feature_apps.rs:90` merge）。契约：`contracts/domains/miniapps/mini-catalog.v1.json`、`mini-host.v1.json`、`mini-package.v1.json`。catalog/FFI/Android：无 `mini.*`。 | **PARTIAL（EE + CE + DE 缺；SE + 契约有）**。 | 列表/搜索在补齐前演示；安装/启动/授权是写/权限操作，禁用并提示；`mini-host` 的 `location.get/payment` 等能力不得在无宿主实现时假装可用。 |
| 11 | 搜索 | `SEARCH` | 聊天记录、联系人、文章、热搜、搜索历史 | catalog：`msg.search`（`contracts/actions/registry.yaml` cmd 面 / `generated.rs`）；路由 `router.rs:64-69` → `GET /api/search/messages?q={q}&limit={limit}`。server：`server/src/search_mount.rs:49 search_action`、`/api/search/messages`、`POST /api/v1/search/actions/{action}`；platform `/api/search/content|scopes|trends`（`crates/platform/src/domain/content_index.rs`，`lib.rs:495`）。契约：`contracts/domains/search/contract.json`（`search.content/search.trends/notifications.*`）。FFI：无类型化 search 方法；CoreHandle 可达。Android：`CoreGateway.request` 可达，`CoreRepository` 无 search 方法/模型。 | **PARTIAL（CE 缺；FFI 仅通用通道；SE + 契约有）**。 | 聊天记录搜索可临时经 `gateway.request("msg.search", JSONObject().put("q",...))` 旁路；正式接需补 CE（缺口 CE-2）。联系人/文章/热搜分类依赖未封装的 `/api/search/content|trends`，补齐前对应分类显示“未接入”。 |
| 12 | 扫一扫 | `SCAN` | 取景、扫码解码、闪光灯、相册、扫码确认（加好友/付款/外链） | server：`server/src/discovery_mount.rs:107-109` `/api/v1/scan`、`/api/v1/scan/confirm`、`/api/v1/qr`。契约：`contracts/domains/discovery/actions.yaml`（`discovery.scan.decode/confirm_external/approve_payment`、`discovery.qr.render`）。FFI：仅有登录扫码 `WxlikeClient::qr_login_scan`（`mod.rs:1034` → `/api/qr/login/scan`），**不是通用扫码**；catalog 无 `discovery.*`。Android：`WxlikeCore.qrScan`（`WxlikeCore.kt:163`）仅登录用途。 | **PARTIAL（EE + CE 缺；SE + 契约有；现有 FFI 仅覆盖登录扫码）**。 | 取景框/闪光灯等本地 UI 可演示；扫码结果解析、加好友/付款/外链确认在通用 scan 通道补齐前不得执行写操作；付款确认（`approve_payment`）必须等真实 commerce/discovery 接通。 |
| 13 | 文章 | `READING` | 标题/作者/正文/插图、点赞/在看/分享/留言、已读 | server：`/api/articles`、`/api/articles/{id}`、`/api/articles/{id}/read|react`（`crates/platform/src/domain/articles.rs`，`lib.rs:491`）。契约：`contracts/domains/content/contract.json`（`article.*`）。catalog/FFI/Android：无。 | **PARTIAL（EE + CE + DE 缺；SE 有）**。 | 正文可在 EE/CE 补齐后接 `/api/articles/{id}`；点赞/在看/留言为写操作，补齐前禁用；本地“点赞态”不得提示已同步。 |
| 14 | 位置共享 | `LOCATION` | 地图占位、共享成员、开始/结束共享、实时位置 | 契约：`contracts/domains/discovery/actions.yaml`（`discovery.location.send` :518、`poi_search` :322、`navigate` :337）、`events.yaml`（`location_share` 聚合 :165/:184/:202/:215、`discovery.location.snapshot_sent` :271）、`fixtures/share_lifecycle.json`。领域模块：`crates/features/discovery/src/location_share.rs`（仅由 `crates/features/discovery/src/lib.rs:12 pub mod` 暴露）。**server 未挂载**：`server/src/discovery_mount.rs::routes`（:105-126）只有 scan/qr/nearby/shake，无 location 路由；catalog/router/FFI/Android 均无。 | **PARTIAL（SE + EE + CE + DE 全缺；仅契约 + 未挂载领域模块），阻塞真实落地**。 | 地图/成员列表在服务端挂载与 FFI 补齐前只能演示；“开始共享/结束共享”必须禁用并提示“未接入位置共享服务”，禁止本地模拟共享成功或上报假坐标。 |
| 15 | 我 | `ME` | 头像/昵称/WxLike 号/状态、服务/收藏/动态/卡包/表情/设置入口 | server：`GET /api/me`→`Profile{user_id,name,avatar,signature}`（`crates/platform/src/users.rs:251`、`domain/users.rs:82`）。catalog：`me.info`（`contracts/actions/registry.yaml` cmd 面 / `generated.rs`；`router.rs:127`）。FFI：`WxlikeClient::connect`（`mod.rs:212`）内部调 `me.info`，但 `LiveInfo`（`types.rs:153`）仅暴露 `user_id/state`；无独立 me profile 方法。Android：`CoreRepository.connect(): LiveInfo`（`CoreRepository.kt:125`），无 MeProfile 模型；`logout()` 现成（`:139`）。 | **PARTIAL（CE + DE 缺；SE/契约有；仅 user_id 与退出登录可直接用）**。 | 头像/昵称/签名在 CE/DE 补齐前用本地占位（`WxAvatar` 首字渐变），不得显示 mock 昵称当真实资料；“设置/收藏/卡包/表情/服务”入口跳转对应 PARTIAL 页；退出登录可真实调用 `repo.logout()`。 |
| 16 | 我的状态 | `STATUS` | 状态选择网格、可见范围、朋友状态列表、发布 | server：`/api/statuses`、`/api/statuses/{id}`、`/api/statuses/background`、`/api/statuses/clear`、`/api/statuses/{id}/react`（`crates/platform/src/domain/status.rs`，`lib.rs:497`）。契约：`contracts/domains/content/contract.json`（`status.set/background/react`）。catalog/FFI/Android：无。 | **PARTIAL（EE + CE + DE 缺；SE 有）**。 | 选择网格/本地选中态可演示；发布/可见范围/点赞在真实 action 接通前禁用，不得提示“状态已发布”。 |
| 17 | 我的二维码 | `MYCODE` | 个人名片二维码、换样式、保存/分享 | server：`/api/qr/tickets*`（`crates/platform/src/domain/qr_login.rs:11-16`，**登录票**：创建者 Bearer 建票、匿名 exchange 兑换会话，非个人名片码）；通用编码 `POST /api/v1/qr`（`server/src/discovery_mount.rs:109`）。契约：`contracts/domains/discovery/actions.yaml`（`discovery.contact.render/share/resolve/rotate/request_friend`、`discovery.qr.render`）、`fixtures/contact_card_lifecycle.json`、`scan_friend_success.json`。catalog/FFI/Android：无“我的联系人码”专用方法。 | **PARTIAL（EE + CE 缺；SE 部分：通用编码有、个人名片码专用端点语义待确认）**。 | 二维码图形可本地绘制（`WxMock`/`WxPhoto` 占位）做视觉演示；“保存到相册/分享/加好友”在名片码契约与端点确认前禁用，不得把登录票 `payload` 当个人名片码展示。 |
| 18 | 收藏 | `FAVORITES` | 分类 Tab（全部/图片/链接/文件/语音）、条目列表、搜索、笔记 | server：`/api/favorites`、`/api/favorites/{id}`、`/api/favorites/objects`、`/api/favorites/reorder`、`/api/favorites/search`（`crates/platform/src/domain/favorites.rs`，`lib.rs:474`）；通用挂载 `server/src/favorites_mount.rs:84 POST /api/v1/favorites/actions/{action}` → `wxlike_favorites::http::dispatch`（:90-106）。契约：`contracts/domains/favorites/contract.json`（`favorite.message.add/object.add/reorder/search`、`note.create/update/autosave`、`sticker.*`）。catalog/FFI/Android：无。 | **PARTIAL（EE + CE + DE 缺；SE + 契约有）**。 | 分类切换/搜索框可做本地交互；收藏增删/重排/笔记保存为写操作，补齐前禁用并提示；不得把 mock 收藏当服务端数据。 |
| 19 | 卡包 | `CARDS` | 会员卡/券/票列表、分类、领取/使用 | 契约：`contracts/domains/commerce/actions.yaml`（`card.bind/list/unbind` :126-153、`entitlement.barcode/redeem/issue/claim` :363-435）。server：`server/src/commerce_mount.rs:102 POST /api/v1/commerce/actions/{action}` → `wxlike_commerce::http::dispatch`（:125-166）；`/api/v1/commerce/webhooks/payment`。注意：`/api/g14/commerce/cards` 是**管理端治理路由**（`crates/admin/src/g14/mod.rs:120` `list_cards`），不是用户卡包。catalog/FFI/Android：无 `commerce.*`。 | **PARTIAL（EE + CE + DE 缺；SE 经通用 action 挂载，运行时动作覆盖需联调验证）**。 | 卡面/券面用本地占位演示；绑定/领取/核销/付款码在 commerce action 经 FFI/CE 接通并返回成功前全部禁用，禁止本地生成“券已领取/已核销”。 |
| 20 | 表情 | `STICKERS` | 表情网格、已添加/更多、添加表情、发送表情 | server：`/api/stickers`、`/api/stickers/{id}`、`/api/stickers/packs`、`/api/stickers/packs/{id}/install`（`crates/platform/src/domain/stickers.rs`，`lib.rs:493`）。契约：`contracts/domains/favorites/contract.json`（`sticker.pack.create/sticker.send`）、`fixtures/sticker-license.json`。FFI：`media_upload_begin` 的 `purpose` 可传 `sticker`（`mod.rs:484` 归一化），但**无贴纸列表/安装/发送方法**；catalog/Android 无。 | **PARTIAL（EE + CE + DE 缺；SE 有）**。 | 表情网格/选中态可演示；“添加/发送”在贴纸 action 接通前禁用；不得用 `msg.send` 文本冒充贴纸消息（无 sticker kind 服务端契约）。 |
| 21 | 设置 | `SETTINGS` | 通知/隐私开关、账号安全、会话管理、关于、退出登录 | 可直接用：`CoreRepository.logout()`（`CoreRepository.kt:139`）→ `WxlikeCore.logout`（`WxlikeCore.kt:65`）→ `WxlikeClient::logout`（`mod.rs:179`）。catalog：`friend.privacy.get/set`（`router.rs:213-224`→`/api/settings/strangers`）、`me.sessions`（:133→`GET /api/sessions`）、`friend.block.*`（:195-212）。server：`/api/notification-rules`、`/api/account/*`（`crates/platform/src/domain/account.rs`，`lib.rs:500`）、`/api/sessions`、`/api/settings/strangers`。FFI：无类型化设置方法；CoreHandle 可达；`CoreRepository` 未封装；无 Settings 模型。 | **PARTIAL（CE + DE 缺；仅“退出登录”为 REAL 动作）**。 | 退出登录可真实接（成功后 `nav.reset(WxPage.LOGIN)`）；通知/隐私/账号/会话开关在 CE/EE 补齐前禁用或只读，开关不得本地翻转后提示“已保存”。 |
| 22 | 登录 | `LOGIN` | 手机号+验证码、扫码登录、账号密码、协议勾选、演示入口 | FFI：密码 `register`（`mod.rs:160`）/`login`（:165）/`session`（:170）/`logout`（:179）；短信 `identity_login_challenge`（:780）/`verify`（:823）/`resend`（:883）；扫码 `qr_login_create`（:926）/`bind`（:977）/`scan`（:1034）/`approve`（:1054）/`reject`（:1059）/`poll`（:1085）/`exchange`（:1119）。登录 HTTP：`crates/ffi/src/client/internal.rs::credentials`（:75，`POST /api/login`、`/api/register`）。Kotlin：`CoreRepository.kt:133-173`（`login/register/loginSmsChallenge/loginSmsVerify/loginSmsResend/qrCreate/qrPoll/qrExchange/qrScan/qrBind/qrApprove/qrReject`）。server：`/api/login`、`/api/register`、`/api/login/challenge|verify|resend|methods`、`/api/qr/login*`（`server/src/identity_mount.rs`、`crates/platform/src/domain/qr_login.rs`）。已接 UI：`ui/login/LoginScreen.kt`（旧三页之一）；v2 `ui/v2/pages/原D合集.kt:27` 目前仍是 `WxStubPage`。 | **REAL**（密码 + 短信 + 扫码三条流程 FFI+CE+SE 齐备）。 | v2 登录页直接复用 `CoreRepository` 上述方法；失败显示 `CoreFailure.message` 并可重试；扫码轮询用 `qrPoll` 状态驱动 UI；**“演示入口 → CHATS”必须显式标注演示模式且不得写入真实会话/消息**（见 §4）。 |
| 23 | 服务（钱包） | `WALLET` | 余额卡、服务九宫格、交易记录、入口到 PAY/TRANSFER/REDPACKET | server：`GET /api/wallet/balance`、`GET /api/wallet/ledger`（`crates/platform/src/domain/wallet.rs`，`lib.rs:471`）。契约：`contracts/domains/commerce/actions.yaml`（`balance.get` :48、`statement.page` :58）、`contracts/domains/services/actions.yaml`（`services.catalog.list` 等）。server 通用挂载：`commerce_mount.rs:102`、`server/src/discover_mount.rs`（服务目录，`feature_apps.rs:88` merge）。catalog/FFI/Android：无 `commerce.*`/`services.*`。 | **PARTIAL（EE + CE + DE 缺；SE + 契约有）**。 | 余额/流水在 EE/CE 接通前用占位并标注“未接入钱包”；九宫格入口可跳转 PAY/TRANSFER/REDPACKET（均 PARTIAL）；**禁止显示 mock 余额为真实资产**。 |
| 24 | 收付款 | `PAY` | 收/付款切换、付款码、付款方式、说明 | 契约：`contracts/domains/commerce/actions.yaml`（`payment.create/pay/get/qr.pay/refresh` :68-110）。server：`server/src/commerce_mount.rs:102`（`/api/v1/commerce/actions/{action}`）、`/api/v1/commerce/webhooks/payment`、`/api/payment/callback`；扫码付款确认 `discovery.scan.approve_payment`（`contracts/domains/discovery/actions.yaml`）+ `POST /api/v1/scan/confirm`（`discovery_mount.rs:108`）。catalog/FFI/Android：无。 | **PARTIAL（EE + CE + DE 缺；SE + 契约有）**。 | 付款码/金额在真实 payment action 接通前禁用“确认支付”；不得本地生成付款成功态；付款码图形仅视觉占位。 |
| 25 | 转账 | `TRANSFER` | 收款人、金额、备注、自定义键盘、转账按钮 | server：`POST /api/wallet/transfer`（`crates/platform/src/domain/wallet.rs`，`lib.rs:471`）。契约：`contracts/domains/commerce/actions.yaml`（`transfer.prepare/create/accept/reject/expire/get` :262-321）、`fixtures/transfer-forbidden.json`（服务端诚实限制样例）。catalog/FFI/Android：无。 | **PARTIAL（EE + CE + DE 缺；SE + 契约有）**。 | 金额键盘/备注可本地交互；“转账”按钮在 commerce transfer 接通前禁用并提示“未接入转账服务”；禁止任何“转账成功”本地文案。 |
| 26 | 红包 | `REDPACKET` | 封面、金额/留言、开红包动画、领取记录 | server：`/api/wallet/redpacket`、`/api/wallet/redpacket/{id}`、`/api/wallet/redpacket/{id}/claim`（`crates/platform/src/domain/wallet.rs`，`lib.rs:471`）。契约：`contracts/domains/commerce/actions.yaml`（`redpacket.create/claim/expire/get` :322-362）、`fixtures/redpacket-last-share.json`。catalog/FFI/Android：无。 | **PARTIAL（EE + CE + DE 缺；SE + 契约有）**。 | 开红包动画可纯本地播放；“领取/发送”在 redpacket action 接通前禁用，不得播放“已领取金额”成功态；领取记录只读演示。 |
| 27 | 视频通话 | `CALL` | 全屏视频占位、计时、静音/挂断/翻转、对方昵称 | server 两套信令：① `server/src/calls_mount.rs` `/api/calls`、`/api/calls/{id}/accept|reject|hangup|end|keys/rotate|recording`（G09，媒体平面缺失时服务端诚实返回未实现/501）；② platform `/api/call/{conv}/start|join|signal|leave|mute|...`（`crates/platform/src/domain/call.rs`，`lib.rs:488`）。契约：`contracts/domains/calls/contract.json`（`call.invite/accept/reject/hangup/join/cancel`、`live.*`、`recording.*`）。catalog/FFI/Android：无 `call.*`。 | **PARTIAL（EE + CE + DE 缺；SE 信令有两套、媒体面待补）**。 | 计时/静音/挂断等本地 UI 可演示；真实发起/接听/挂断在 call FFI/CE 与媒体面补齐前禁用，禁止本地模拟“通话中/已接通”；挂断仅可关闭演示页。 |

---

## 2. 可直接接入清单（REAL 页面与具体 Kotlin 符号）

> 仅 3 页。所有 FFI 方法均为同步阻塞，`WxlikeCore` 已统一 `withContext(Dispatchers.IO)` 并把 `WxlikeException` 映射为 `CoreFailure`（`core/WxlikeCore.kt:47-53`）；UI 一律经 `CoreRepository`（`data/CoreRepository.kt`）调用，不要直接持有 `WxlikeClient`。

### 2.1 `CHATS` 聊天列表（`ui/v2/pages/ChatsPage.kt` 已按此接）

- 拉列表：`suspend fun CoreRepository.conversations(): ConversationList`（`CoreRepository.kt:51`）
  - 底层 `WxlikeCore.conversations()`（`WxlikeCore.kt:88`）→ `WxlikeClient.conversations()`（`crates/ffi/src/client/mod.rs:274`）。
  - 返回 `ConversationList(conversations: List<ConversationRow>, from_cache: Boolean)`；`ConversationRow` 字段 `conv/kind/title/members/unread/pending`（`crates/ffi/src/types.rs:21`）。
- 单会话未读：`CoreRepository.unread(conv: String): UnreadState`（`:59`）；已读上报：`CoreRepository.markRead(conv: String, uptoSeq: Long = 0L): UnreadState`（`:56`）。
- 连接态：`CoreRepository.liveState: StateFlow<LiveState?>`（`CoreRepository.kt:47`，`LiveState.SIGNED_OUT/OFFLINE/ONLINE`）；`frameConnection: StateFlow<ConnectionState>`（`:43`，CoreHandle 帧派生）。
- 本地待发角标：`ConversationRow.pending`（WxlikeClient outbox 计数，`mappers.rs:109-114`）；outbox 详情见 §2.2。
- 事件监听（现有能力，注意边界）：
  - CoreHandle 通道：`CoreGateway.events: SharedFlow<CoreEvent>`（`core/CoreGateway.kt:44`），帧类型 `CoreEvent.Result/Error/Fatal/Overflow/Unknown`（`core/CoreEvent.kt:12-39`，`FrameDecoder.parse` :43）。`CoreRepository` 当前**未暴露** `gateway`（仅内部用于 `frameConnection`/`pendingJobCount`），UI 若要 collect 需先在 CE 层透传（缺口 CE-6）。
  - **WxlikeClient 类型化通道没有事件订阅方法**（`mod.rs` 导出清单无 `subscribe`）；CoreHandle 的 `EventSink` 只推 `dispatch/poll` 产生的 `result/error/fatal/overflow` 帧（见 `contracts/mobile/ffi-binding.md` §4.2），**不是服务端实时消息推送**。CHATS/CHAT 首版应在 `LaunchedEffect`/下拉刷新/回前台时主动调 `conversations()`/`history()` 重拉；实时推送属 EE-6。

### 2.2 `CHAT` 聊天详情

- 历史：`CoreRepository.history(conv: String, beforeSeq: Long, limit: Long = 30): MessagePage`（`CoreRepository.kt:53`）→ `WxlikeClient.history`（`mod.rs:286`）；`MessagePage.messages: List<ChatMessage>`，`ChatMessage` 含 `conv/seq/msg_id/sender/kind/text/media_id/sent_at_ms/withdrawn/mine`（`types.rs:48`）。
- 发文本：`CoreRepository.sendText(conv: String, text: String): SendOutcome`（`:63`）→ `WxlikeClient.sendText`（`mod.rs:382`）；底层 action `msg.send`（`router.rs:257`，`POST /api/conv/{conv}/send`，幂等键由 outbox task 承担，见 `crates/ffi/src/client/internal.rs::try_send` :133-193）。
- 发图片：`CoreRepository.sendImage(conv: String, uri: Uri, text: String = ""): SendOutcome`（`:74`，内部完成 SHA-256 → `mediaUploadBegin` → 分片 `mediaUploadPart` → `mediaUploadComplete` 取真实 `media_id` → `sendImage`；**禁止用 `upload_id` 冒充 `media_id`**，`:97-100`）。
- 已读：`CoreRepository.markRead(conv, uptoSeq = 0L)`（`:56`）；未读：`unread(conv)`（`:59`）。
- 图片字节：`CoreRepository.mediaBlob(mediaId: String, thumb: Boolean = false): FfiMediaBlob`（`:120`）。
- outbox（Rust 持久队列，重启恢复）：`outboxStatus(): OutboxSummary`（`:107`）、`flushOutbox(): FlushReport`（`:109`）、`retryOutbox(taskId: String): OutboxSummary`（`:111`）、`dropOutbox(taskId: String): Boolean`（`:113`）。
- 发送结果判定：`SendOutcome.state`（`OutboxState.Pending/Sent/Failed`，`types.rs:133`）；`Failed` 时展示 `error` 并提供重试（`retryOutbox`），不得在 `Pending/Failed` 时渲染“已送达”。
- 事件监听：同 §2.1（CoreHandle `events` 仅覆盖经 `CoreGateway.request` 的动作帧；WxlikeClient 发送结果以 `SendOutcome`/outbox 状态为准）。

### 2.3 `LOGIN` 登录（v2 页面目前是 `WxStubPage`，需按此接）

- 账号密码：`CoreRepository.login(name: String, password: String): SessionInfo`（`CoreRepository.kt:135`）；注册 `register(name, password)`（`:137`）；会话恢复 `session(): SessionInfo`（`:133`）；退出 `logout()`（`:139`）。底层 `POST /api/login`、`/api/register`（`internal.rs::credentials` :75-106）。
- 短信验证码：
  - `loginSmsChallenge(phone: String, purpose: String = "login"): FfiSmsChallenge`（`:145`）→ `WxlikeClient.identityLoginChallenge`（`mod.rs:780`）；
  - `loginSmsVerify(challengeId: String, code: String): SessionInfo`（`:148`，`consentsJson="[]"`、幂等键 UUID）→ `identity_login_verify`（`mod.rs:823`）；
  - `loginSmsResend(challengeId, phone, purpose="login"): FfiSmsChallenge`（`:156`）→ `mod.rs:883`。
- 扫码登录（发起端 = 待登录设备）：
  - `qrCreate(): FfiQrTicket`（`:160`）→ `qr_login_create`（`mod.rs:926`）；
  - `qrPoll(qrId: String, verifier: String): FfiQrPoll`（`:163`）→ `qr_login_poll`（`mod.rs:1085`），按 `state`（CREATED/SCANNED/APPROVED/EXPIRED/REJECTED）驱动 UI；
  - `qrExchange(qrId, verifier): FfiQrExchangeResult`（`:166`）→ `qr_login_exchange`（`mod.rs:1119`），APPROVED 后一次性兑换会话。
- 扫码登录（扫码端 = 另一台已登录设备）：`qrScan(secret: String)`（`:169`）、`qrBind(qrId, secret, verifier)`（`:170`）、`qrApprove(qrId)`（`:172`）、`qrReject(qrId)`（`:173`），对应 `mod.rs:1034/977/1054/1059`。
- 登录成功后：`CoreRepository.connect(): LiveInfo`（`:125`）建立连接/拉取 `me.info`；`AppContainer` 以 `CoreState.Ready` 持有 repository（`di/AppContainer.kt:42,69-72`），`WxV2Root` 经 `LocalWxRepository` 注入（`ui/v2/WxNav.kt:56,161-169`）。
- 错误处理：捕获 `CoreFailure`（`core/CoreFailure.kt`，由 `WxlikeException` 分类映射），展示 `message` 与重试；`unauthorized` 触发重新登录。

---

## 3. 缺口清单（按 EE / SE / CE / DE 分类；只描述最小改动位置，不实现）

> “阻塞”列指：是否阻塞该页面**真实数据接入/真实写操作**。UI 演示态交付不被这些缺口阻塞（见 §5）。

### 3.1 EE — FFI 导出面 / cmd catalog 缺失

| ID | 缺口 | 最小改动位置（只描述） | 阻塞页面 |
| --- | --- | --- | --- |
| EE-1 | 好友域无 `WxlikeClient` 类型化 FFI（`friend.list/requests.*/remark/block/privacy`）；CoreHandle 通用通道已可达但无类型化方法/DTO。 | 二选一：① 在 `crates/ffi/src/client/mod.rs` 增 `#[uniffi::export]` 方法并在 `crates/ffi/src/types.rs` 增 `Friend/FriendRequest` DTO；② 明确 UI 统一走 `CoreHandle.dispatch`，则无需新 FFI 方法，但必须补 CE-1。 | 3、4、5、21（隐私） |
| EE-2 | 内容/商业/通话/小程序/服务等域**未进 cmd CATALOG（51 条）**，`WxlikeClient` 与 `CoreHandle` 均无对应 action：`moment.*`、`article.*`、`video.feed`、`status.*`、`favorite.*`、`sticker.*`、`wallet/commerce.*`、`call.*`、`mini.*`、`services.*`。 | 先在 `contracts/actions/registry.yaml` 的 cmd 面登记 action（带 `cmd:` 块）并运行 `python3 tools/codegen/generate.py` 生成 `crates/cmd/src/catalog/generated.rs`（`mod.rs` 经 `include!` 汇总），再在 `crates/client-core/src/runtime/router.rs::ROUTES/COMPOSITE` 加路由（测试 `every_catalog_action_is_either_routed_or_declared_composite` 会强制两边对齐）；需要类型化 FFI 时再在 `crates/ffi/src/client/mod.rs`/`core_handle.rs` 导出。 | 6、8、9、10、13、16、18、19、20、23、24、25、26、27 |
| EE-3 | 通用扫码无 FFI：现有 `qr_login_scan` 仅登录扫码；`discovery.scan.decode/confirm_external/approve_payment`、`discovery.qr.render` 未进 catalog/router。 | 在 `crates/cmd/src/catalog/` 增 discovery scan/qr action 并在 `router.rs` 加路由（或新增 FFI 方法）；付款确认需与 commerce 动作联动。 | 12（并影响 24） |
| EE-4 | 位置共享无 FFI/catalog：`discovery.location.send/poi_search/navigate` 仅在 `contracts/domains/discovery/actions.yaml`，catalog/router 无。 | 随 SE-1 一起：catalog 登记 + `router.rs` 路由 + （如需）FFI 方法。 | 14 |
| EE-5 | 个人名片二维码无专用 FFI/契约动作；`/api/qr/tickets` 是登录票。 | 先在 `contracts/domains/discovery/` 明确“我的联系人码”语义（复用 `discovery.contact.render` 还是新增），再补 catalog/router/FFI。 | 17 |
| EE-6 | `WxlikeClient` 无事件订阅导出；CoreHandle `EventSink` 仅推 dispatch 结果帧，无服务端消息推送。 | 在 `crates/ffi/src/client/mod.rs` 增加 sink 导出（参照 `core_handle.rs::subscribe` :711），或壳侧以 `conversations()/history()` 轮询兜底。 | 1、2 的实时性（不阻塞首版轮询接入） |
| EE-7 | `CoreHandle.set_token/clear_token` 已导出（`core_handle.rs:749/763`），但 `CoreGateway.kt` 未封装；若 v2 统一走 CoreHandle 通道需补。 | 在 `core/CoreGateway.kt` 增 `setToken/clearToken` 包装（同步 FFI，IO 线程调用）。 | 仅影响走 CoreHandle 的页面（非 WxlikeClient 主链路） |

### 3.2 SE — server endpoint 缺失 / 未挂载

| ID | 缺口 | 最小改动位置（只描述） | 阻塞页面 |
| --- | --- | --- | --- |
| SE-1 | 位置共享**未挂载 HTTP 路由**：`server/src/discovery_mount.rs::routes`（:105-126）只有 scan/qr/nearby/shake；`crates/features/discovery/src/location_share.rs` 领域模块仅 `pub mod`（`crates/features/discovery/src/lib.rs:12`），未被 server 引用。 | 在 `server/src/discovery_mount.rs` 增加 location 路由（或经 discovery 通用 action 分发），并在 `server/src/feature_apps.rs` 的 `build_app`（:58-116）确认挂载；补 `contracts/domains/discovery/` 事件/错误码联调。 | 14（硬阻塞真实共享） |
| SE-2 | 个人名片码无专用 server 端点；`/api/v1/qr`（`discovery_mount.rs:109`）是通用编码，`/api/qr/tickets*`（`crates/platform/src/domain/qr_login.rs:11-16`）是登录票。 | 产品确认后在 `crates/platform/src/domain/` 增联系人码端点（或明确复用 `/api/v1/qr` + `discovery.contact.render`），并在 `crates/platform/src/lib.rs::Platform::router`（:464-501）merge。 | 17（完整加好友码） |
| SE-3 | 视频通话媒体平面：`server/src/calls_mount.rs`（`/api/calls*`，G09）与 platform `/api/call/{conv}/*`（`crates/platform/src/domain/call.rs`）是两套信令；媒体面缺失时服务端诚实返回未实现/501（见 `contracts/domains/calls/contract.json`）。 | 先确定 v2 采用哪套信令，补齐媒体/转发平面与 `server/src/feature_apps.rs:109` calls 挂载联调；UI 不得在媒体未就绪时显示“已接通”。 | 27（真实音视频；信令可部分联调） |
| SE-4 | 用户卡包运行时覆盖待验证：用户侧依赖 `server/src/commerce_mount.rs:102` 通用 action → `wxlike_commerce::http::dispatch`（:166）支持 `card.list/bind/unbind`、`entitlement.barcode`；`/api/g14/commerce/cards` 属管理端。 | 联调验证 `wxlike_commerce` 对 card/entitlement 动作的实现与错误码；缺则在 `crates/features/commerce/` 补 handler。 | 19（卡包真实绑定/核销） |
| SE-5 | 其余页面 server 端点基本齐备（见矩阵各行），主要缺口在 EE/CE/DE；但 `MOMENTS/CHANNELS/ARTICLES/STATUS/FAVORITES/STICKERS` 的 platform 路由与 `content_mount/favorites_mount` 通用 action 需在联调时核对请求/响应字段与 `contracts/domains/*` 一致性。 | 联调阶段按 `contracts/domains/<域>/contract.json` 逐动作核对，不新增端点也可能只需补字段。 | 8、9、13、16、18、20（字段级） |

### 3.3 CE — Android 客户端封装缺失（`core/` + `data/` + `ui/v2`）

| ID | 缺口 | 最小改动位置（只描述） | 阻塞页面 |
| --- | --- | --- | --- |
| CE-1 | `CoreRepository` 未封装好友域；`CoreGateway.request`（`core/CoreGateway.kt:123`）通用通道已存在但未在 Repository 暴露，无 Friend 模型。 | 在 `data/CoreRepository.kt` 增 `friendList()/friendRequestsIncoming()/acceptRequest()/remark()/block()/privacy*()` 等 suspend 方法（内部 `gateway?.request("friend.list", ...)` 或走 EE-1 类型化 FFI），并在 `core/CoreModels.kt`（或新模型文件）定义数据类与 `CoreEvent.Result.data` 解析。 | 3、4、5、21 |
| CE-2 | 搜索未封装：`msg.search` 可经 gateway，但无 `searchMessages(q,limit)` 与结果模型；`/api/search/content|trends` 无封装。 | `CoreRepository` 增搜索方法 + 结果模型；UI `ui/v2/pages/SearchPage.kt`（当前 `PagesC.kt:12` 为 `WxStubPage`）接入。 | 11 |
| CE-3 | “我”资料未封装：`connect()` 仅回 `LiveInfo.user_id`，无 `meProfile()`（`GET /api/me` → `Profile`）。 | `CoreRepository` 增 `meProfile()`（经 `me.info` dispatch 或新增 FFI），定义 `MeProfile` 模型；`ui/v2/pages/MePage.kt` 目前仅部分实现。 | 15 |
| CE-4 | 设置未封装：`friend.privacy.*`、`me.sessions`、`notification-rules`、`account/*` 无仓库方法；仅 `logout` 现成。 | `CoreRepository` 增设置/会话/通知方法与模型；`ui/v2/pages/SettingsPage.kt`（`原D合集.kt:24` 为 stub）接入。 | 21 |
| CE-5 | 内容/商业/通话/小程序/服务/扫码/位置/名片码等域**无任何 Kotlin 封装**；`ui/v2/pages/ChatPageScreen-E.kt` 中 25 页仍是 `WxStubPage`（仅 `ChatsPage.kt` 真实、`MePage.kt` 部分）。 | 按域在 `CoreRepository`/`WxlikeCore` 增方法与模型，再把 `ChatPageScreen-E.kt` 的 stub 替换为真实页面（页面签名 `fun XxxPage(nav: WxNav, arg: String? = null)` 不许改，见 `ui-v2-page-spec.md` §7）。 | 6、8、9、10、12、13、14、16、17、18、19、20、23、24、25、26、27 |
| CE-6 | `CoreGateway` 未封装 `setToken/clearToken/outbox_*`，且 `CoreRepository` 未透传 `events`；CoreHandle 通道的事件流对 UI 不可直接 collect。 | `core/CoreGateway.kt` 增 token/outbox 包装；`CoreRepository` 暴露 `val coreEvents: SharedFlow<CoreEvent>`（或 `events` 透传）。 | 走 CoreHandle 通道的页面（非 WxlikeClient 主链路） |
| CE-7 | v2 导航已接 27 路由（`ui/v2/WxNav.kt:120-148`），但除 `CHATS/ME` 外页面为 stub；`LocalWxRepository` 已注入（`WxNav.kt:56,115-118,161-169`），页面需按 `ui-v2-page-spec.md` §4 三态规范消费。 | 各页面在顶部 `val source` 注释 + `WxStateBanner`，按 `repo != null` 与矩阵状态切换 REAL/PARTIAL/演示。 | 全部 27 页的 UI 交付（工作量，非后台阻塞） |

### 3.4 DE — 数据模型字段缺失（FFI DTO / Kotlin 模型）

| ID | 缺口 | 最小改动位置（只描述） | 阻塞页面 |
| --- | --- | --- | --- |
| DE-1 | `ConversationRow`（`crates/ffi/src/types.rs:21`）仅 `conv/kind/title/members/unread/pending`；缺 `last_message/last_sent_at/avatar/pinned/muted/draft/peer_name`；直聊 `title` 现为 uid（`router.rs:746-755`、`mappers.rs:105-115`）。 | 扩 `types.rs::ConversationRow` + `mappers.rs::conversation_row` 映射（需 server `conv.list` 先返回字段），Kotlin 侧随生成绑定更新。 | 1（列表展示完整度；不阻塞主链路，按“部分接入”占位） |
| DE-2 | `ChatMessage`（`types.rs:48`）缺语音/视频/文件/转账/红包/位置等结构化字段（仅 `kind/text/media_id/sent_at_ms/withdrawn/mine`）；发送侧无对应 FFI。 | 扩 FFI DTO 与 `mappers.rs::row_to_message`，并在 `msg.send` 路由/服务端 `SendBody` 支持对应 kind（`router.rs:257`）。 | 2（多类型气泡；文本/图片不受阻） |
| DE-3 | `SessionInfo/LiveInfo`（`types.rs:13/:153`）仅 `user_id/server/signed_in/state`；缺 `nickname/avatar/wxid/phone`；server `GET /api/me` 已返回 `Profile{name,avatar,signature}`（`crates/platform/src/domain/users.rs:82`）但 FFI 未映射。 | 扩 FFI DTO（如 `MeProfile`）与 `WxlikeClient::connect`/`me.info` 映射，Kotlin 侧新增模型。 | 15、4 |
| DE-4 | 好友/申请/群/订阅号/动态/视频/文章/状态/收藏/卡/表情/钱包/交易/通话等 Kotlin 模型全部缺失（`core/CoreModels.kt` 仅 `ConnectionState`；FFI DTO 仅会话/消息/登录/outbox/媒体）。 | 随 CE-1/CE-5 在 `core/` 或 `data/` 新增数据类，字段以 `contracts/domains/<域>/contract.json` 与 server 响应为准。 | 3、4、5、6、8、9、10、13、14、16、17、18、19、20、23、24、25、26、27 |
| DE-5 | CoreHandle 业务错误经 `CoreEvent.Error.code`（13 个 `DomainError` 码，见 `contracts/mobile/ffi-binding.md` §4.2）暴露，`CoreFailure.fromErrorFrame` 已映射（`core/CoreFailure.kt`）；UI 需按 code 给文案（`unauthorized` 重登、`rate_limited` 读 `retry_after_ms`、`invalid_argument` 不重试）。 | 页面层统一错误文案映射（可在 `core/` 增扩展函数，不改 FFI）。 | 所有 PARTIAL/REAL 页的错误体验（非阻塞） |

---

## 4. UI 侧状态语义建议（如何表达才不算伪造成功）

### 4.1 三种 UI 状态与界面表达（与 `ui-v2-page-spec.md` §4 对齐）

| UI 状态 | 触发条件 | 必须的界面表达 |
| --- | --- | --- |
| **已接入** | `repo != null` 且本页矩阵为 REAL（或 PARTIAL 页中某动作确有真实封装）且调用成功 | 渲染真实数据；`WxStateBanner` 用 Info 注明实际 action（如 `conv.list`、`msg.send`、`login`）；写操作成功**只能**以 FFI 回执为准（`SendOutcome.state=Sent`、`SessionInfo`、`FfiQrPoll.state=APPROVED` 等），禁止本地乐观伪造成功。 |
| **部分接入** | 真实契约存在但缺字段/缺方法（PARTIAL） | 真实字段照常渲染；缺失字段用中性占位（`—`、`群聊 · N 人`、首字头像）；`WxStateBanner` 用 Warn 写明缺在哪一层（EE/SE/CE/DE，引用本矩阵缺口 ID）；**未实现的写按钮禁用**并在点击/长按提示“未接入：<缺口层/动作名>”，不得 toast 成功。 |
| **演示数据** | `repo == null`（`CoreState` 非 Ready）或本页 MISSING（如 DISCOVER） | 使用 `ui/v2/data/WxMock.kt` 数据；`WxStateBanner` 用 Muted 显示“演示数据 · 未连接本地核心”；**所有写操作禁用或点击仅 toast“演示模式，未接入后端”**，禁止出现“发送成功/支付成功/已领取/已接受/已发布”等文案。 |

### 4.2 有真实 core 时必须禁用 mock 写入的页面（最高优先级）

只要 `LocalWxRepository.current != null`（核心已就绪），下列写操作**必须走真实 `CoreRepository`/`CoreGateway`，在对应缺口补齐前禁用**，不得回退到 `WxMock` 本地写入：

- **资金类（最高优先级，禁止任何本地成功态）**：`23 WALLET`（余额/流水只读）、`24 PAY`（确认支付/付款码）、`25 TRANSFER`（转账）、`26 REDPACKET`（发送/领取）、`19 CARDS`（绑定/领取/核销）。
- **关系/社交写**：`3 CONTACTS`、`4 PROFILE`（备注/拉黑/删除）、`5 NEWFRIENDS`（接受/拒绝/添加）、`18 FAVORITES`（增删/重排/笔记）、`20 STICKERS`（添加/发送）、`16 STATUS`（发布/可见范围）、`8 MOMENTS`（发布/点赞/评论）、`9 CHANNELS`（点赞/评论/关注）、`6 OFFICIAL`/`13 READING`（关注/点赞/在看/留言）、`10 MINI`（安装/启动/授权）。
- **实时/系统写**：`12 SCAN`（扫码确认/付款/加好友）、`14 LOCATION`（开始/结束共享）、`17 MYCODE`（保存/分享/加好友）、`21 SETTINGS`（开关/隐私/会话管理；退出登录除外，已 REAL）、`27 CALL`（发起/接听/挂断信令）、`11 SEARCH`（搜索历史写入）。
- **消息与登录**：`2 CHAT` 的发送必须走 `repo.sendText/sendImage`（禁用 mock 发送）；`22 LOGIN` 必须走真实登录链，“演示入口 → CHATS”只能在显式演示模式下进入且不得写入真实会话/消息。

### 4.3 允许的纯本地交互（不构成伪造成功）

- 纯视觉/本地状态：`9 CHANNELS` 播放/暂停、`26 REDPACKET` 开红包**动画**（但“领取”必须禁用）、`16 STATUS` 选择网格、`17 MYCODE` 换样式、`20 STICKERS` 选中态、`21 SETTINGS` 开关的本地视觉（但保存需真实 action，否则不得提示已保存）。
- 只读浏览：`23 WALLET` 余额/流水、`18 FAVORITES` 分类切换、`13 READING` 正文滚动等，在数据真实拉取成功前用演示数据并标注。
- 失败与重试：真实调用失败显示 `CoreFailure.message` 并提供“重试”（参照 `ChatsPage.kt:113-118`）；CoreHandle 业务失败走 `result(status=failed)`/`error` 帧，不得当成功；`overflow` 帧触发重新拉取（`CoreEvent.kt:35-36`、`ffi-binding.md` §4.2）。
- 登录态：`repo == null` 时整页演示态；登录成功以 `SessionInfo` 为准，`AppContainer` 重建 repository（`di/AppContainer.kt:69-72`），`WxV2Root` 自动注入（`WxNav.kt:161-169`）。

---

## 5. 结论

1. **27 页中可直接真接的只有 3 页**：`1 CHATS`（`CoreRepository.conversations()`）、`2 CHAT`（`history/sendText/sendImage/markRead/mediaBlob/outbox`）、`22 LOGIN`（密码 + 短信 + 扫码全流程）。这三页 FFI 导出、cmd catalog/router、server 端点与 Android 封装齐备（CHATS/LOGIN 的旧实现已在 `ui/` 与 `ui/login/` 验证，v2 需把 `ChatsPage` 模式推广到 `ChatPage/LoginPage`）。
2. **23 页为 PARTIAL**：其中 `3/5/11/15/21` 等页的部分 action 已能经 `CoreHandle.dispatch` + `CoreGateway.request` 通用通道到达，但缺 `CoreRepository` 具名封装与 Kotlin 模型（CE/DE）；`6/8/9/10/13/16/18/19/20/23/24/25/26/27` 等页 server 端点与 `contracts/domains/` 契约大多存在，但**未进 cmd CATALOG、无 FFI 导出、无 Android 封装**（EE/CE/DE）；`14 LOCATION` 仅契约 + 未挂载领域模块（SE/EE/CE/DE 全缺）。
3. **1 页 MISSING（DEMO-ONLY）**：`7 DISCOVER` 是纯本地导航枢纽，无后端契约需求，可演示但入口目标页未就绪时不得伪造跳转成功。
4. **后台缺口是否阻塞本次 UI 交付**：**不阻塞“27 页 UI 原型 + 三态演示态”交付**——页面可按 `ui-v2-page-spec.md` 用 `WxMock` + `WxStateBanner`（已接入/部分接入/演示数据）落地，未接入写操作一律禁用并提示。但**阻塞 23 页的真实数据接入与全部资金/社交/实时写操作**；其中最关键的三条缺口为：
   - **EE-2（内容/商业/通话等域未进 catalog/FFI）**：`moment/article/video.feed/status/favorite/sticker/commerce/call/mini/services` 等 action 在 `crates/cmd/src/catalog` 与 `crates/ffi` 导出面缺失，是 13+ 页面无法真接的总根因；
   - **SE-1（位置共享未挂载）**：`discovery.location.*` 仅有契约与未接线的 `crates/features/discovery/src/location_share.rs`，`server/src/discovery_mount.rs` 无路由，`LOCATION` 页硬阻塞；
   - **CE-1/CE-5（Android 数据层封装缺失）**：`CoreRepository` 仅覆盖会话/消息/登录/媒体/outbox，好友、搜索、我、设置及全部内容/商业域无具名方法与模型，v2 除 `ChatsPage/MePage` 外仍是 `WxStubPage`，UI 对接前必须先补壳层。
5. 本审计未实现任何后台缺口，也未建议伪造成功数据；所有“缺失”均给出文件路径 + 符号名或明确“无对应实现”。

---

## 附录 A：审计覆盖的代码面（可复核）

- FFI 导出面：`crates/ffi/src/lib.rs`、`crates/ffi/src/client/mod.rs`（`WxlikeClient`，:112-1119）、`crates/ffi/src/core_handle.rs`（`CoreHandle`，:610-861）、`crates/ffi/src/types.rs`（22 个 DTO）、`crates/ffi/src/client/internal.rs`（登录 HTTP/outbox 发送）、`crates/ffi/src/client/mappers.rs`（服务端行→DTO）；生成物交叉验证 `crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt`。
- client core：`crates/client-core/src/runtime/router.rs`（`ROUTES`/`COMPOSITE`/`composite`）、`crates/client-core/src/runtime/session.rs`（catalog 校验/订阅）、`crates/client-native/src/core.rs`（`NativeCore`）、`crates/client/src/execute.rs`（`Executor` 全 catalog handler）。
- 命令契约：`contracts/actions/registry.yaml`（唯一权威源，cmd 面 51 条）经 `tools/codegen/generate.py` 生成 `crates/cmd/src/catalog/generated.rs`（`wxlike_cmd::CATALOG`）；`crates/cmd/src/catalog/mod.rs` 仅保留 spec/with_host 模板、`include!` 与查询/校验逻辑。
- 协议契约：`contracts/domains/{calls,commerce,content,discovery,favorites,identity,media,miniapps,relations,search,security,services}/`、`contracts/mobile/ffi-binding.md`、`contracts/mobile/core-config.md`。
- server：`server/src/feature_apps.rs`（挂载装配 :58-116）、`server/src/{discovery,discover,commerce,content,favorites,search,mini,calls,identity,media,providers,withdrawal,ai}_mount.rs`；平台路由 `crates/platform/src/lib.rs::Platform::router`（:464-501）与 `crates/platform/src/domain/*.rs`。
- Android 壳：`apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/{CoreGateway,ActionIds,WxlikeCore,CoreModels,CoreEvent,CoreFailure}.kt`、`data/{CoreRepository,ServerConfig}.kt`、`di/AppContainer.kt`、`ui/{AppNav,login,conversations,chat}/*`；v2：`ui/v2/WxNav.kt`、`ui/v2/data/WxMock.kt`、`ui/v2/pages/{ChatsPage,MePage,ChatPageScreen-E}.kt`。
- 设计原型：`design/ui-v2/README.md`（明确纯前端 local-state-only，非生产契约）、`design/ui-v2/prototype/src/{App.tsx,data.ts}`。

## 附录 B：矩阵行数核对方法

```sh
# 应输出 27（表格数据行，行首为 “| 数字 |”）
grep -cE '^\| [0-9]+ \|' apps/mobile-android/docs/ui-v2-contract-matrix.md
# 页面 ID 与任务清单一一对应（应输出 27 行且无重复）
grep -oE '`(CHATS|CHAT|CONTACTS|PROFILE|NEWFRIENDS|OFFICIAL|DISCOVER|MOMENTS|CHANNELS|MINI|SEARCH|SCAN|READING|LOCATION|ME|STATUS|MYCODE|FAVORITES|CARDS|STICKERS|SETTINGS|LOGIN|WALLET|PAY|TRANSFER|REDPACKET|CALL)`' apps/mobile-android/docs/ui-v2-contract-matrix.md | sort -u | wc -l
```

> 注：`core/ActionIds.kt` 与 `core/CoreCapabilities` 注释中部分描述（如“`set_token` 未导出”“`msg.send` 白名单缺 media_id”“`media.upload.part` 未路由”）已滞后于当前代码：`CoreHandle::set_token`（`core_handle.rs:749`）、`msg.send` 的 `kind/media_id` 透传（`router.rs:264,469-483`）、`media.upload.part` 复合路由（`router.rs:38-41,634-686`）均已在 Round2 补齐；本矩阵以真实代码与 `contracts/mobile/ffi-binding.md`（2026-12-07）为准。
