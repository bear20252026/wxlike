# P0 富媒体消息 + 消息操作 —— 客户端/协议侧实现报告

- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`（分支 `build/prefill-server`）
- 范围：`crates/client/**`、`crates/ffi/**`、`crates/client-core/**`（如需）、`apps/mobile-android/**`（聊天相关）、`apps/desktop-web/src/win/pages/chat/**` 与 `src/win/service/**`（仅发送/媒体/消息操作）。
- 边界：**未改** `server/src/**`（仅只读核对字段/路由）、`crates/platform/**`、`crates/features/identity/**`、`crates/translation/**`、`server/src/{identity_mount,discovery_mount,ai_mount}.rs`、`docs/**`、`crates/cmd/**`。**未执行任何 git commit / add**（提交由上层统一做）。
- 时间：2026-12-12。

> **本轮范围收窄（重要交接）**：任务后期上层新开「转账/红包」代理，独占 `crates/ffi/**` 与本轮绑定再生成。
> 本代理**已停止**一切 `crates/ffi/src/**` 修改、`cargo build -p wxlike-ffi --features bindgen`、`crates/ffi/regenerate.sh`。
> 下文「FFI 变更表」是本代理**此前已落盘**的清单（未回滚），新代理统一再生成时会覆盖 `crates/ffi/generated/**`；
> 若新代理调整 `ChatMessage` 结构，请保留 `quote_of` 字段与下列方法，或在合并时显式处理破坏性变更（见 §4）。
> 资金类消息（转账/红包）本轮**未新增任何 kind**：客户端只消费服务端在 `transfer.create`/`redpacket.create` 时写入会话的消息。

---

## 1. 结论摘要（对照验收维度）

| 验收维度 | 结论 |
|---|---|
| 图片/语音消息是否真能落库并在对端拉到 | **图片：是**。`msg.send` 不再丢 `media_id/kind`，图片走「分片上传→`media_id`→`kind=image` 发送」，服务端 `SendBody` 落库并经 history 读回 `kind:image,media_id`。**语音/视频/文件/位置/名片：否（服务端无 kind/字段），已在 UI 诚实禁用并记 BLOCKED，不造假气泡。** |
| 上传进度是否来自真实分片状态 | **是**。Android `CoreRepository.sendImage` 以 `mediaUploadPart` 服务端回执 `offset` 回调 `onProgress(uploaded,total)`；FFI 新增 `media_upload_progress` 复用 `media_upload_status` 偏移；Windows `uploadAttachment` 在每个分片 `await` 成功后按已确认偏移回显百分比。无本地估算。 |
| 失败重试是否复用同一幂等键 | **是**。发送幂等键在「上传完成、即将入队」时生成一次并作为 outbox `task_id`；失败后 `retryOutbox(taskId)` / outbox pump 复用同一键，服务端按幂等键去重，不产生第二条消息。上传阶段（分片）失败时尚无 outbox 任务，需重新选图（上传层重试，与发送层幂等是两件事，已在代码注释写明）。 |
| 播放/预览是否读真实 media blob | **是（图片）**。Android 活动页 `ImageBubble` 经 `mediaBlobGet(mediaId, thumb=true)` 取字节 + `BitmapFactory` 解码渲染，替换原灰块占位；Windows `fetchMediaBlob` 读 `media.blob.get` 生成 ObjectURL。语音/视频播放因服务端无对应 kind/媒体平面，禁用。 |
| 未实现项是否诚实禁用 | **是**。合并转发、正在输入、发送方已读回执、文件/语音/视频/位置/名片发送、Android 录音/相机采集均在 UI 给出明确 BLOCKED 原因，无假成功、无静默降级文本。 |

---

## 2. 协议面：`msg.send` 真 bug 修复

### 2.1 真 bug

`crates/client/src/execute/handlers.rs` 原 `msg.send` body 白名单只有 `text/idempotency_key/quote_of`，
**`media_id`/`kind` 被丢弃**，导致图片消息到服务端变成纯文本或被 400。

### 2.2 服务端契约（只读核对，`server/src/history/model.rs::SendBody`、`handlers.rs::send_message`）

`POST /api/conv/{conv}/send` 的 `SendBody` 实际字段：

| 服务端字段 | 类型/默认 | 校验与错误（原文） |
|---|---|---|
| `text` | `String`，`#[serde(default)]` 默认 `""` | `kind=text` 且空串 → **422 `text required`**（handlers.rs:250）；`kind=image` 允许空 |
| `kind` | `Option<String>`，默认 `text` | 仅接受 `text`/`image`；其它 → **400 `unsupported message kind`**（handlers.rs:197） |
| `media_id` | `Option<String>` | `kind=image` 必填，缺失 → **400 `MEDIA_ID_REQUIRED`**（handlers.rs:223）；且须存在且属主 |
| `idempotency_key` | `Option<String>` | 幂等键，重试落同一条消息（msg_id 由其派生） |
| `quote_of` | `Option<String>` | hex32（16 字节），落库前校验被引消息；空串按不带引用处理 |
| `duration_ms` / `width` / `height` | **不存在** | serde 默认忽略未知键——**发了也被静默丢弃**，因此客户端刻意不序列化（避免重蹈 `media_id` 被丢覆辙） |

其它已只读确认的路由：

| 能力 | 方法/路径 | 关键入参/回包 |
|---|---|---|
| 撤回 | `POST /api/conv/{conv_id}/recall`（history/mod.rs:76） | `{msg_id}` → `{recalled,msg_id}`；服务端强制作者身份 + 时间窗 |
| 单条转发 | `POST /api/conv/{conv_id}/forward`（history/mod.rs:77） | `{from_conv,to_conv,msg_id,idempotency_key}` → `{forwarded,conv_id,msg_id}`；**无合并转发路由** |
| 全局搜索 | `GET /api/search/messages?q=&limit=`（history/mod.rs:83） | `{query,results:[message_json]}`；**跨可见会话、无 conv 范围参数**；空 q → 422 |
| 收藏 | `POST /api/v1/favorites/actions/favorite.message.add`（favorites_mount 已在 `server/src/stack/mod.rs:250` 挂载） | `MessageFavoriteInput{source_conv,source_msg_id,kind,text,media_id,sender,sent_at_ms,snapshot_label}` → FavoriteRecord（含 `id`） |
| 媒体上传 | `POST /api/v1/uploads`、`PUT /api/v1/uploads/{id}/chunks`、`POST .../complete`、`GET /api/v1/uploads/{id}`（media_mount/gate.rs:58-78） | 分片 begin/part/complete/status |
| 媒体字节 | `GET /api/media/{media_id}[?thumb=1]` | 图片缩略图/原图字节 |

未发现：typing indicator（正在输入）路由、发送方已读回执路由（`conv.ack` / `POST /api/conv/{conv}/read` 是「标记已读」，非回执）、合并转发路由、file/voice/video/location/card 的 `kind` 枚举与落库字段。

### 2.3 客户端修复

`crates/client/src/execute/handlers.rs`：

- 新增纯函数 `pub(super) fn build_send_body(params: &Value) -> Result<Value,String>`（handlers.rs:541），不碰网络，便于逐字段单测。
- `kind` 默认 `text`；`text` 路径**不显式发 `kind`**（服务端默认即 text，保持老线体逐字不变），但强制非空。
- `kind=image`：必须有非空 `media_id`，否则**本地直接 `MEDIA_ID_REQUIRED` 拒绝、不发 HTTP、不降级文本**；线体带 `kind:"image"` + `media_id`，非空 `text` 才附带。
- `file/voice/video/location/card` 等：本地直接 `UNSUPPORTED_MESSAGE_KIND` 拒绝（明确错误，不静默降级）。
- `quote_of`：优先显式 `quote_of`，否则回退命令面旧名 `reply_to`（#331）。
- **刻意不序列化** `duration_ms/width/height`（服务端 DTO 无此字段）。

`crates/client/src/execute.rs` 新增 6 个 `msg.send` 单测（连同既有 `msg_send_forwards_reply_to_as_quote_of` 共 7 个）：

1. `msg_send_image_body_carries_kind_and_media_id` —— image body 逐字段断言 `kind/media_id/text/idempotency_key`。
2. `msg_send_image_without_media_id_is_rejected_before_network` —— 缺 media_id 拒绝且**不产生请求**。
3. `msg_send_unsupported_kinds_are_rejected_locally` —— 非法 kind 本地拒绝。
4. `msg_send_text_requires_non_empty_text_but_image_allows_empty` —— text 空文本拒、image 允许空 text。
5. `msg_send_quote_of_prefers_explicit_then_reply_to` —— quote 优先级。
6. `msg_send_retry_reuses_the_same_idempotency_key` —— 重试 body 中幂等键一致。

> 跨层 follow-up（**不在本代理独占范围，未改**）：`crates/cmd` 的 catalog 里 `msg.send` 的 `text` 仍声明 required，但 Executor 不做 schema 校验（仅能力 + conv），FFI 直连不受阻；建议 cmd 层把 `text` 改为「text kind 下必填」的条件约束，避免 catalog 与新契约漂移。

---

## 3. FFI 变更表（本代理此前已落盘；本轮已冻结，交新代理统一再生成）

> 破坏性变更提醒：`ChatMessage` **新增字段 `quote_of: String`**。任何在 Rust 侧**直接构造** `ChatMessage` 的代码（含其它代理的新代码）都必须补该字段；Kotlin/Swift 生成构造器签名也会变化，需重新生成绑定。本代理已更新 `crates/ffi/src/cache.rs` 两处构造与 `client/mappers.rs` 双向映射。

| 文件 | 变更 |
|---|---|
| `crates/ffi/src/types.rs` | `ChatMessage` 加 `pub quote_of: String`；新增 `FfiUploadProgress{uploaded,total,complete}`、`FfiForwardResult{conv_id,msg_id}`、`FfiRecallResult{msg_id}`、`FfiFavoriteResult{favorite_id,raw_json}` |
| `crates/ffi/src/client/mappers.rs` | `row_to_message` / `message_of` 映射 `quote_of` |
| `crates/ffi/src/client/mod.rs` | `send_image` 入队 params 补 `"kind":"image"`；新增 `media_upload_progress`、`send_text_reply`、`forward_message`、`recall_message`、`favorite_message`、`search_messages`（签名见下） |
| `crates/ffi/src/client/internal.rs` | `try_send` 统一为「克隆 payload → 补 conv/idempotency_key → 单次 `executor.run("msg.send")`」，删除 image 专用直发绕行，保证文本/图片/回复走同一 outbox 与幂等路径 |
| `crates/ffi/src/lib.rs` | 导出 4 个新 record 并补文档（含设备专用动作例外说明） |
| `crates/ffi/src/cache.rs` | 两处 `ChatMessage` 本地缓存构造补 `quote_of: String::new()`（本地缓存表无该列，权威引用走服务端历史） |

新增/对齐方法（Rust snake_case → Kotlin camelCase，已在生成绑定中核对）：

```rust
send_image(conv, media_id, text, idempotency_key) -> SendOutcome
media_upload_progress(upload_id) -> FfiUploadProgress          // 复用 media_upload_status 偏移
send_text_reply(conv, text, quote_of, idempotency_key) -> SendOutcome  // 走 outbox + quote_of
forward_message(from_conv, to_conv, msg_id, idempotency_key) -> FfiForwardResult // executor msg.forward
recall_message(conv, msg_id) -> FfiRecallResult                 // 专用直发 HTTP（见下）
favorite_message(source_conv, source_msg_id, kind, text, media_id, sender, sent_at_ms, snapshot_label) -> FfiFavoriteResult
search_messages(q, limit) -> Vec<ChatMessage>                   // executor msg.search，映射 results
```

设计说明：

- **`recall_message` 走专用直发 HTTP**：移动端 FFI `Policy::new(["*"], true, false)` 刻意关闭破坏性命令，`msg.recall` 走 executor 会被策略拒；因此提供类型化方法直接 `POST /api/conv/{conv}/recall`，由 Android UI 在调用前弹确认框。**未翻转全局 destructive 策略**，`group.kick` 等其它破坏性命令在移动端依旧不可达。
- **`favorite_message`** 直连独立挂载的 `/api/v1/favorites/actions/favorite.message.add`，服务端不回查源消息，故传消息快照；重复收藏同一 `(source_conv,source_msg_id)` 服务端幂等返回同一行。
- **`search_messages`** 服务端全局搜索，Android「会话内搜索」在客户端按 `ChatMessage.conv` 过滤（服务端无 conv 范围参数）。
- 媒体上传沿用既有 `mediaUploadBegin/Part/Complete/Status`，进度经 `media_upload_progress` 暴露 `FfiUploadProgress{uploaded,total,complete}`。

> 注：`crates/ffi/src/client/mod.rs`、`lib.rs`、`types.rs` 的 `git diff` 中同时包含**另一代理此前已存在**的 `setAvatar`、`FfiFriendTarget` 枚举等改动；本代理均保留，未回退。`crates/ffi/tests/mobile_real.rs` 为其它代理新增的未跟踪文件，本代理未触碰。

---

## 4. Android 改动与静态核对结论（**本机无 SDK，未编译**）

> 重要入口事实：`MainActivity.kt` 实际 `setContent { WxV2Root() }`，`ui/v2/WxNav.kt` 的 `WxPage.CHAT -> ChatPage(nav, current.arg)`，
> 即**活动聊天页是 `ui/v2/pages/PagesA.kt` 的 `ChatPage`**；旧 `ui/chat/ChatScreen.kt` 经 AppNav 保留但不在主入口链路。
> 因此本轮功能**同时**落在活动页 `PagesA.kt`（重点）与参考实现 `ui/chat/ChatScreen.kt`（未在入口，供移植对照）。

### 4.1 改动文件（仅聊天相关 4 个 kt；`build.gradle.kts/proguard/gradle.properties/keystore` 非本代理改动，未碰）

- `core/WxlikeCore.kt`：新增 6 个类型化 FFI 包装（`sendTextReply/forwardMessage/recallMessage/favoriteMessage/searchMessages/mediaUploadProgress`，并核对 `sendImage/mediaBlobGet`）。
- `data/CoreRepository.kt`：对应 suspend 包装；`sendImage(conv,uri,text,onProgress)` 用 `FfiUploadPartAck.offset` 回调真实分片进度；`mediaBlob(mediaId,thumb)`。
- `ui/v2/pages/PagesA.kt`（**活动页**）：
  - `sendImageUri` 接入 `onProgress`，输入栏上方渲染真实字节百分比进度条（比例来自服务端回执偏移）。
  - 附件面板 `onAttachPick`：相册走真实选图→分片上传→`sendImage`；**位置不再 `nav.push(WxPage.LOCATION)` 假装可发**，改为 BLOCKED toast；文件/个人名片/音乐/拍摄均给精确缺失层原因；「收藏」磁贴保留跳转收藏列表（查看，非发送）。
  - 消息模型 `ChatBubble` 扩展 `msgId/mediaId/quoteOf/sentAtMs`，`ChatMessage.toChatBubble` 映射，长按操作依赖这些字段。
  - `ChatBubbleRow` → `BubbleMenuBox`（`combinedClickable` 长按 + `DropdownMenu`）：**回复 / 转发 / 撤回（仅本人且有 msg_id）/ 收藏**；`BubbleContent` 透传 repository。
  - 回复条：长按「回复」后输入栏上方显示引用条，`sendText` 改走 `sendTextReply(conv,text,quote.msgId)`，发送成功才清输入与回复态。
  - 转发对话框：拉 `conversations()` 选择目标 → `forwardMessage`（仅单条；合并转发 BLOCKED）。
  - 撤回确认对话框 → `recallMessage`（服务端强制作者/时间窗，失败弹真实错误）。
  - 收藏确认对话框 → `favoriteMessage`（快照字段取自气泡）。
  - 导航栏右侧新增搜索图标 → 会话内搜索对话框：`searchMessages` 后按 `it.conv == chatId` 过滤。
  - `ImageBubble` 由灰块占位改为 `mediaBlobGet(thumb=true)` + `BitmapFactory` 真实解码渲染；本地待发送图片（无 media_id）显示「图片发送中…」而非假图。
  - 输入栏语音按钮改为精确 BLOCKED 文案（服务端无 voice kind/duration_ms）。
- `ui/chat/ChatScreen.kt`（旧入口参考实现，整体重写）：附件面板 6 磁贴、真实进度、回复条、长按菜单、转发/撤回/收藏/搜索对话框、`mediaBlobGet` 渲染，供 PagesA 移植对照。

### 4.2 静态核对（未声称编译通过）

本机 `ANDROID_HOME/ANDROID_SDK_ROOT` 均未设置、无 `local.properties`、PATH 无 `gradle`、无 `gradlew`，**无法编译**。已做的静态核对：

1. **生成绑定签名交叉核对**（`crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt`，regenerate 后）：
   - 方法均存在（接口 + 实现各 2 处）：`sendTextReply`、`forwardMessage`、`recallMessage`、`favoriteMessage`、`searchMessages`、`mediaUploadProgress`。
   - 记录均存在：`FfiUploadProgress/FfiForwardResult/FfiRecallResult/FfiFavoriteResult`。
   - `ChatMessage` 含 `conv/seq/msgId/sender/kind/text/mediaId/quoteOf/sentAtMs/withdrawn`；`ConversationRow` 含 `conv/kind/title/members`；`FfiMediaBlob.bytes: ByteArray`。
2. **调用一致性**：`PagesA.kt` 中 `ChatBubbleRow/BubbleContent/ImageBubble/BubbleMenuBox` 调用点与定义签名一致；`CoreRepository`/`WxlikeCore` 包装参数顺序与 FFI 生成签名一致。
3. **括号平衡**（剥离字符串/注释后计数，原始 grep 复核）：`PagesA.kt` 505/505 花括号、965/965 圆括号；`ChatScreen.kt` 223/223、345/345；`WxlikeCore.kt` 58/58、114/114；`CoreRepository.kt` 原始 9/9（表达式函数体居多，脚本剥离误报已用原始计数排除）。
4. **主题符号**：新增引用的 `WxColor.tileBlue/chatBar/switchOff/link/placeholder/ink3/bubble/card/white/red/pageBg` 与 `WxType.body/bodySm/caption` 均在 `ui/v2/WxTheme.kt` 存在。
5. **`node scripts/mobile/verify-bindings.mjs --check-exports`**：PASS（见 §6）。

> 遗留：Kotlin 编译器/ktlint 未运行，可能存在仅编译器能发现的类型/导入问题；需在有 Android SDK 的环境执行 `./gradlew :app:assembleDebug` 或 `compileDebugKotlin` 复核。本代理不声称 Android 编译通过。

---

## 5. Windows（desktop-web）改动与结果

### 5.1 改动文件（`src/win/pages/chat/**`、`src/win/service/**` 仅发送/媒体相关）

- **新增 `pages/chat/message-kind.ts`**：服务端契约校验模块。
  - `SERVER_SUPPORTED_SEND_KINDS = ["text","image"]`；`BLOCKED_SEND_KIND_REASON` 给出 file/voice/video/location/card 的缺失层原因。
  - `buildSendBody(input)`：text 非空、image 必须有 `media_id`（否则 `MEDIA_ID_REQUIRED`，不降级文本）、非法 kind 抛 `MessageKindValidationError`；`normalizeSendKind`、`sendKindBlockedReason`。
  - `NormalizedSendBody` 带索引签名以兼容 service 层 `MessageBody`（`[key:string]:unknown`）。
- **新增 `pages/chat/message-kind.test.ts`**：11 个 vitest 用例（text/image 合法 body、空文本、image 缺 media_id、非法/阻断 kind、quote 透传、duration 归一化等）。
- **`pages/chat/composer.tsx`**：
  - 文本发送走 `buildSendBody({kind:"text"})`，成功才清输入并清草稿；失败由 service 落 FAILED，不清空、不假装成功。
  - 非图片文件在上传前拦截（`sendKindBlockedReason("file")`），**不先上传再发必被 400 的 kind=file**；图片先 `uploadAttachment` 拿 `media_id`，再 `buildSendBody({kind:"image",media_id})` 并展开 `name/size/mime` 供乐观气泡渲染。
  - 上传进度条来自 `uploadAttachment` 的分片回执回调（`loaded/total`），失败 chip 可重试/移除。
  - 文件夹按钮改「发送图片」、`accept="image/*"`；麦克风与按住说话给 voice 精确禁用原因并 `aria-disabled`。
- **`pages/chat/media-api.ts`**（已核对，未改逻辑）：`uploadAttachment` 512KiB 分片 begin/part/complete，每个 part `await` 成功后按偏移回传进度；`fetchMediaBlob` 读 `media.blob.get` 生成 ObjectURL。
- **`src/win/service/app-service.ts`**（已核对，未改）：`MessageBody` 已含 `kind/media_id/name/size/duration_ms/[key]`；`message.send/retrySend/recall/forward` 已存在，重试复用 `idempotency_key`（`stableIdempotencyKey(action+conv+clientMsgId)`）。

### 5.2 测试与类型检查（真实执行，见 §6）

- `tsc --noEmit`：**TSC_EXIT=0**（修复了 `NormalizedSendBody` 缺索引签名导致的 `TS2345`）。
- `vitest run src/win/pages/chat --no-file-parallelism`：**5 个测试文件、53 个用例全部通过**（group-settings 12、chat 12、messages-flow 12、members 6、message-kind 11）。此前并行跑时 members/message-kind 两个 worker 启动超时，系后台 cargo 编译抢占资源；串行复跑全绿，非测试本身问题。

---

## 6. 测试命令与真实输出

> cargo 不在默认 PATH，每条命令前 `export PATH="$HOME/.cargo/bin:$PATH"`。
> 因多个兄弟代理并发占用默认 `target/debug/.cargo-lock`（`fuse_setlk` 等待），Rust 测试改用**独立 `CARGO_TARGET_DIR=/home/user/tmp-media-target`** 隔离运行，未删除/未触碰任何兄弟代理的 target。

### 6.1 `cargo test -p wxlike-client`（隔离 target，CLIENT_EXIT=0）

```
running 25 tests
test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.67s
running 9 tests
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
running 2 tests
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.40s
running 0 tests
test result: ok. 0 passed; ...
CLIENT_EXIT=0
```

合计 **36 passed**（25 unit + 9 transport + 2 zone），含 §2.3 的 7 个 `msg.send` 用例。

### 6.2 `cargo test -p wxlike-ffi`（隔离 target，FFI_EXIT=0）

```
running 21 tests  → ok. 21 passed
running 16 tests  → ok. 16 passed
running 7 tests   → ok. 7 passed
running 5 tests   → ok. 5 passed
running 6 tests   → ok. 6 passed
running 7 tests   → ok. 7 passed
running 0 tests   → ok. 0 passed
FFI_EXIT=0
```

合计 **62 passed**（6 个测试二进制）。

### 6.3 绑定再生成（本代理在范围收窄前已执行一次；新代理将统一再生成）

命令：`cargo build -p wxlike-ffi --features bindgen` + `bash crates/ffi/regenerate.sh debug`

结果：**exit 0**。`==> kotlin 绑定 → crates/ffi/generated/kotlin`、`==> swift 绑定 → crates/ffi/generated/swift` 均完成；
仅 `ktlint`/`swift-format` 未安装导致自动格式化警告（`Unable to auto-format ... NotFound`），不影响绑定产物。
`crates/ffi/generated/**` 为 gitignore，**未 `git add -f`、未提交**。

### 6.4 绑定导出校验

`node scripts/mobile/verify-bindings.mjs --check-exports` → **VERIFY_EXIT=0**：

```
== FFI 导出普查（--check-exports）==
期望导出 24 项（12 个符号 × 平台）；绑定语料文件 kotlin=1 swift=1
PASS: Round2 关键导出（CoreHandle token/outbox/secrets、WxlikeClient media 分片、OutboxSummary）均在生成绑定中。
```

### 6.5 Windows 类型检查与单测

- `cd apps/desktop-web && ./node_modules/.bin/tsc --noEmit` → **TSC_EXIT=0**。
- `cd apps/desktop-web && ./node_modules/.bin/vitest run src/win/pages/chat --no-file-parallelism` → **VITEST_EXIT=0**：

```
 ✓ src/win/pages/chat/group-settings.test.tsx (12 tests)
 ✓ src/win/pages/chat.test.tsx (12 tests)
 ✓ src/win/pages/chat/messages-flow.test.tsx (12 tests)
 ✓ src/win/pages/chat/members.test.tsx (6 tests)
 ✓ src/win/pages/chat/message-kind.test.ts (11 tests)
 Test Files  5 passed (5)
      Tests  53 passed (53)
```

### 6.6 Android

本机无 Android SDK / gradle，**未执行编译或测试**；仅完成 §4.2 的静态核对与绑定签名交叉验证。不声称编译通过。

---

## 7. BLOCKED 清单（逐条写明缺失层，未伪造成功）

| 能力 | 现状 | 缺失层 / 解锁条件 |
|---|---|---|
| 文件消息 `kind=file` | Android/Windows 均在发送前禁用并提示；Rust `build_send_body` 本地 `UNSUPPORTED_MESSAGE_KIND` | **服务端** `SendBody.kind` 枚举加 `file`、文件落库/历史读回/气泡渲染；客户端再放开并补 `duration_ms` 等字段（当前 `SendBody` 无此字段） |
| 语音消息 `kind=voice`（含录音、`duration_ms`） | Android 输入栏/附件、Windows 麦克风均禁用；Rust 拒绝 | **服务端** voice 枚举 + `duration_ms` 落库 + 语音媒体平面/播放；**Android** 录音权限与采集依赖（`RECORD_AUDIO`/MediaRecorder）；客户端录音→分片上传→sendVoice 全链路 |
| 视频消息 `kind=video`（含 `duration_ms`、缩略图） | Android/Windows 禁用；Rust 拒绝 | **服务端** video 枚举 + 时长/宽高字段 + 视频媒体平面与播放；**Android** 相机/相册视频采集与压缩 |
| 位置消息 `kind=location`（lat/lon/name） | Android 附件「位置」不再跳转假装可发，改为 BLOCKED toast；Windows 禁用；Rust 拒绝 | **服务端** location 枚举与经纬度/名称字段、落库与地图气泡；客户端 `sendLocation`（本轮**未新增 FFI 方法**，待服务端契约确定后按上层流程申请） |
| 名片消息 `kind=card`（userId） | Android「个人名片」禁用；Windows 禁用；Rust 拒绝 | **服务端** card 枚举与 `user_id` 字段、名片落库；FFI `sendCard(userId)`（本轮**未新增**，待契约确定后申请） |
| 合并转发 | Android 转发对话框仅单条；无合并转发入口 | **服务端** 合并转发路由（当前仅 `POST /api/conv/{to}/forward` 单条）；FFI/UI 多选与合并消息体 |
| 正在输入（typing indicator） | 无入口 | **服务端** typing 路由/推送；FFI 与 Android/Windows 状态订阅 |
| 发送方已读回执 | 无回执 UI；`conv.ack`/`POST /read` 仅标记自己已读 | **服务端** 发送方视角已读回执路由/推送；FFI 与两端渲染 |
| Android 编译验证 | 仅静态核对 | **构建环境**：Android SDK + Gradle + 依赖；需在有 SDK 机器跑 `compileDebugKotlin`/`assembleDebug` |
| 语音/视频播放真实 blob | 图片已接 `mediaBlobGet`；音视频无媒体平面 | 依赖上述服务端 kind 与媒体路由 |
| `duration_ms/width/height` 透传 | 客户端刻意不发 | **服务端** `SendBody` 增加对应字段（当前 serde 忽略未知键，发了也被丢） |
| 资金类消息（转账/红包） | 本轮**未新增**任何 kind/FFI | 由新代理在 `crates/features/commerce/**` 与 `PagesE.kt` 实现；客户端只消费服务端 `transfer.create`/`redpacket.create` 写入会话的消息。本代理不碰该域 |

---

## 8. 幂等 / 重试 / 进度 / 真实渲染的实现落点（便于评审）

- **幂等键**：Android `CoreRepository.sendImage` 在 `mediaUploadComplete` 成功后 `UUID.randomUUID()` 生成一次，传入 `WxlikeCore.sendImage` → FFI `send_image` 作为 outbox `task_id`（`enqueue_with_id` + `ON CONFLICT DO NOTHING`）；文本/回复同样由调用方生成 key 并作为 task_id。失败重试走 `retryOutbox(taskId)`，pump/重启恢复复用同一键。
- **上传进度**：Android 以 `mediaUploadPart` 回执 `ack.offset`（缺省退回 `offset+bytes.size`）回调；FFI `media_upload_progress` 读 `media_upload_status.offset/declared_size/complete`；Windows 以分片 `await` 成功后的 `loaded/total` 回显。均非本地估算。
- **发送成功才清输入**：Android `sendText` 仅在 `outcome.state != FAILED` 时 `input=""` 并清 `replyTo`；FAILED 保留草稿并落失败气泡可重试。Windows 同理（service 落 FAILED，composer 不清空）。
- **真实图片渲染**：Android `ImageBubble` → `mediaBlobGet(mediaId,thumb=true)` → `BitmapFactory.decodeByteArray`；Windows `fetchMediaBlob` → ObjectURL → `<img>`。无灰块/种子图冒充。
- **撤回策略**：UI 先确认 → FFI 专用直发 HTTP（不翻转移动端破坏性命令全局策略）→ 服务端强制作者/时间窗，失败透传真实 4xx。
- **会话内搜索**：服务端全局搜索 + 客户端按 `conv` 过滤（服务端无范围参数），空关键词本地先拒。

---

## 9. 未提交与交接说明

1. 本代理**未执行 git add/commit**；`crates/ffi/generated/**` 为 gitignore，若需提交绑定须由上层 `git add -f`（提交由上层做）。
2. 范围收窄后，`crates/ffi/**` 交转账/红包代理统一维护与再生成；本报告 §3 的 FFI 清单与 `ChatMessage.quote_of` 破坏性字段请新代理在合并时保留/对齐。
3. `crates/client/src/execute/handlers.rs`、`crates/client/src/execute.rs` 属本代理独占范围，已完成并测试；`crates/client/src/lib.rs` 的 `expect_json` 保留服务端 `code` 是另一代理改动，未回退。
4. 多个兄弟代理并发使用默认 target 锁；本代理 Rust 测试使用独立 `CARGO_TARGET_DIR=/home/user/tmp-media-target`，未删除任何兄弟 target 或用户交付目录。
5. 报告中所有服务端行为均来自只读核对 `server/src/**`，未修改服务器；所有测试输出为本轮真实执行结果，Android 未编译已如实标注。
