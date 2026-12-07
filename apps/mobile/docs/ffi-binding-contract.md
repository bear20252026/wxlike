# Mobile FFI 绑定契约（Dart ↔ `crates/ffi`）

> 本文件是 `apps/mobile` 侧对 `wxlike-ffi` 生成绑定（或将来手写 shim）的**唯一来源**。
> 生成器/版本变化时先改这里与 `crates/ffi/src/client/mod.rs`，再改 Dart 调用方。
> 最后核对基线：HEAD `985d08d`，`crates/ffi` 用 uniffi `0.32.2` + 第三方
> `uniffi-bindgen-dart` `0.2.0`（feature `bindgen,dart`）。

## 0. 现状与诚实口径

- 生成产物目录 `apps/mobile/lib/src/rust/`（`service.dart` 以
  `import 'rust/wxlike_ffi.dart';` 引用）**当前不存在且已 gitignore**。
  历史上的 Dart 绑定生成器已退役（`DART-BINDGEN-RETIRED` / ADR-29 D1），
  但 `crates/ffi` 仍保留可运行的 `uniffi-bindgen-dart` bin 与 `tool/gen-bindings.sh`。
- **禁止手写假绑定、假 `WxlikeClient`、假 media_id/验证码，或让 `flutter analyze/build`
  在缺 SDK 时假绿。** 无 Flutter/Dart SDK 时只做括号/导入/方法名一致性静态检查，
  并在汇报中明确"未跑 analyze"。
- 本契约描述的是 **Rust 导出面的真实形状**；Dart 侧 `lib/src/service.dart` 的
  `WxlikeService` 抽象 + `FfiWxlikeService`（worker `_call` 派发）是当前的手写适配层，
  生成绑定落地后应让 `FfiWxlikeService` 直接持有生成的 `WxlikeClient`，方法名按本文映射。

## 1. 生成前置与命令

1. Rust toolchain（`cargo`/`rustc`，host target 即可，**不需要 Android NDK** 来生成绑定）。
2. `crates/ffi/Cargo.toml` 固定 `uniffi = 0.32.2`（feature `scaffolding-ffi-buffer-fns`，
   不可去掉）与可选 `uniffi-bindgen-dart = 0.2.0`（feature `dart`）。
3. 生成脚本：`apps/mobile/tool/gen-bindings.sh`
   - 预检 `cargo`、bin 源码、`dart` feature 与版本钉；缺失即打印安装指引并 `exit 2/3`。
   - 缺 host cdylib 时先 `cargo build -p wxlike-ffi`，再真跑
     `cargo run -p wxlike-ffi --features bindgen,dart --bin uniffi-bindgen-dart -- generate <cdylib> --out-dir apps/mobile/lib/src/rust`。
   - `cargo run` 失败（拉不到可选依赖/参数不符）`exit 4`；输出目录无 `.dart` `exit 5`。
   - 可用 `FFI_CDYLIB=/path/to/libwxlike_ffi.so` 跳过构建。
4. 生成物 gitignored（`apps/mobile/.gitignore` 的 `/lib/src/rust/`），不提交、不手改。

### 1.1 已知版本约束（uniffi-bindgen-dart 0.2.0）

- 该后端是第三方 Dart 后端，参数对齐官方 `generate <cdylib> --out-dir`，**不传 `--language`**
  （后端固定 Dart）。若固定版本 `--help` 不同，只允许在 `gen-bindings.sh` 内对齐。
- **callback interface / 异步流支持需以生成器实际输出为准**：`CoreHandle::EventSink`
  （`#[uniffi::export(callback_interface)]`）与 `CoreHandle::subscribe` 可能在 0.2.0 生成失败
  或留下占位。**mobile 主路径不依赖 EventSink**：连接/队列/会话更新用
  `liveInfo()`、`outboxStatus()`、`conversations()`、`history()` 轮询。若生成器因 EventSink
  报错，优先在生成命令侧排除/降级该接口，而不是在 Dart 侧伪造回调。
- 顶层"返回对象的函数"在该后端曾有 handle 提升缺陷，故客户端构造用
  `#[uniffi::constructor] WxlikeClient::new(base, db_path)`（Dart 侧 `WxlikeClient(base, dbPath)`），
  不要改成顶层工厂函数。
- `Vec<u8>` 映射为 `Uint8List`；Rust `i64` 映射 Dart `int`（不要用 `BigInt`，types.rs 已统一 i64）。

## 2. Dart 调用约定

- 类名：Rust `WxlikeClient` → Dart `WxlikeClient`；记录 `FfiMediaUploadSession` 等保持原名
  （UniFFI 记录名不做 snake 转换）。
- 方法名：Rust `snake_case` → Dart `camelCase`（如 `media_upload_begin` → `mediaUploadBegin`）。
- 构造：`WxlikeClient.new(base: String, db_path: String)` → Dart
  `WxlikeClient(String base, String dbPath)`，**可失败**（打开本地 SQLite 失败抛异常）。
- 所有方法返回 `Result<T, WxlikeError>`；Dart 侧成功得 `T`，失败抛
  `WxlikeErrorException*`（见第 5 节）。
- 客户端内部自带后台 outbox 补发线程与 `Policy::new(["*"], true, false)`
  （放开写、关破坏性命令）；Dart 不重复实现重试/退避，只渲染 `OutboxState` 与错误。
- `db_path` 必须是应用私有目录下的文件路径（如 `path_provider` 的 `getApplicationDocumentsDirectory()`
  拼 `wxlike.db`）；构造器会自动创建父目录。

## 3. `WxlikeClient` 方法契约（Rust 导出面 → Dart 签名）

> 下列 Dart 签名与 `lib/src/service.dart` 的 `WxlikeService` 抽象一致；生成绑定落地后
> `FfiWxlikeService` 直接委托生成对象。参数顺序/类型不得在 Dart 侧擅自调整。

### 3.1 凭据 / 会话

| Rust 方法 | Dart 签名 | 返回 |
|---|---|---|
| `new` | `WxlikeClient(String base, String dbPath)` | `WxlikeClient`（constructor，可抛） |
| `register` | `SessionInfo register(String name, String password)` | `SessionInfo` |
| `login` | `SessionInfo login(String name, String password)` | `SessionInfo` |
| `session` | `SessionInfo session()` | `SessionInfo`（不联网，读本地 token） |
| `logout` | `void logout()` | — |

### 3.2 连接 / 会话列表 / 历史

| Rust 方法 | Dart 签名 | 返回 |
|---|---|---|
| `connect` | `LiveInfo connect()` | `LiveInfo` |
| `disconnect` | `void disconnect()` | — |
| `live_info` | `LiveInfo liveInfo()` | `LiveInfo` |
| `conversations` | `ConversationList conversations()` | `ConversationList` |
| `history` | `MessagePage history(String conv, int beforeSeq, int limit)` | `MessagePage` |
| `unread` | `UnreadState unread(String conv)` | `UnreadState` |
| `mark_read` | `UnreadState markRead(String conv, int uptoSeq)` | `UnreadState` |
| `register_push_token` | `void registerPushToken(String platform, String token)` | — |

### 3.3 文本发送与 outbox

| Rust 方法 | Dart 签名 | 返回 |
|---|---|---|
| `send_text` | `SendOutcome sendText(String conv, String text)` | `SendOutcome`（入队即返回，未必已送达） |
| `flush_outbox` | `FlushReport flushOutbox()` | `FlushReport` |
| `outbox_status` | `OutboxSummary outboxStatus()` | `OutboxSummary` |
| `retry_outbox` | `OutboxSummary retryOutbox(String taskId)` | `OutboxSummary` |
| `drop_outbox` | `bool dropOutbox(String taskId)` | `bool` |

### 3.4 媒体上传 / 图片消息 / 媒体读取

| Rust 方法 | Dart 签名 | 返回 |
|---|---|---|
| `media_upload_begin` | `FfiMediaUploadSession mediaUploadBegin(String purpose, String name, int size, String mime, String digest)` | `FfiMediaUploadSession` |
| `media_upload_part` | `FfiUploadPartAck mediaUploadPart(String uploadId, int offset, Uint8List bytes, String digest)` | `FfiUploadPartAck` |
| `media_upload_complete` | `FfiMediaUploadResult mediaUploadComplete(String uploadId, String digest)` | `FfiMediaUploadResult` |
| `media_upload_status` | `FfiMediaUploadStatus mediaUploadStatus(String uploadId)` | `FfiMediaUploadStatus`（真查 `GET /api/v1/uploads/{id}`） |
| `send_image` | `SendOutcome sendImage(String conv, String mediaId, String text, String idempotencyKey)` | `SendOutcome` |
| `media_blob_get` | `FfiMediaBlob mediaBlobGet(String mediaId, bool thumb)` | `FfiMediaBlob` |

要点：

- `mediaUploadBegin` 的 `purpose` 接受移动端语义别名（`chat-image`/`photo`/`image`），
  Rust 侧归一到服务端合法值 `attachment`（服务端 Purpose 枚举无 `image`）。
- `mediaUploadPart` 是**字节偏移**语义：`PUT /api/v1/uploads/{upload_id}/chunks?offset={offset}`，
  body 原始字节，`digest` 非空时带 `x-chunk-sha256` 头；不是 `part_no/total`。
  服务端对同 offset 同摘要的重放幂等。`ack.offset` 是服务端确认后的下一字节偏移。
- `mediaUploadComplete` 返回的 `mediaId`（兼容 `object_id`/`id`）**必须非空**才能喂给
  `sendImage`；为空时 Dart 侧拒绝发送，不得用 `uploadId` 冒充。
- `mediaUploadStatus` 是跨次续传的唯一状态来源（第五轮）：`complete=true` 且 `objectId`
  非空 → 直接复用该对象，不再分片/complete；`!complete && offset>0` → 复用同一 `uploadId`
  从 `offset` 续传，分片大小取 `chunkSize`（`0` 时兜底 8 MiB）；`404`/`NotImplemented`/
  `offset=0`/offset 越界 → 回退全新 `mediaUploadBegin`；网络/401/403/5xx **直接上抛**，
  不静默重开新会话。Dart 网关进程内按 `idempotencyKey` 缓存 `uploadId`，并允许
  `FfiAttachmentPort.upload(..., resumeUploadId:)` 显式传入；**应用重启后的 upload_id
  持久化仍未做**（无 ffi KV 导出），不得伪造跨重启进度。
- `sendImage` 与文本共用同一条 outbox（同库表/状态机），`kind="image"`，持久化
  `kind/media_id/conv_id/idempotency_key`；重试复用同一 `idempotency_key`。
- `mediaBlobGet` 按 `mediaId` 取字节；失败时时间线渲染失败态，不使用假 URL/占位图。
- 选图字节通道 `media.readBytes`（MethodChannel `wxlike/platform`，非 ffi 导出）线协议：
  入参 `{ref}`，成功回 `{data_b64, sha256, mime_type, size}`。稳定错误码（Android Kotlin 与
  iOS Swift 对齐，Dart `mapPlatformError` 分类）：
  - `MEDIA_BYTES_PERMISSION_DENIED`（forbidden，权限被拒）；
  - `MEDIA_BYTES_URI_INVALID`（invalidArgument，URI/文件失效、不存在、无法打开）；
  - `MEDIA_BYTES_TOO_LARGE`（invalidArgument，超过 100 MiB 上限，先查 `OpenableColumns.SIZE`/
    `file.length`，未知大小流式限读）；
  - `MEDIA_BYTES_EMPTY`（unavailable，读到 0 字节）；
  - `MEDIA_BYTES_READ_FAILED`（unavailable/retryable，其它 IO 失败）；
  - Dart 侧 `MEDIA_BYTES_DECODE_FAILED`（base64 非法，不返回半截字节）、
    `MEDIA_BYTES_SIZE_MISMATCH`（声明 size 与解码长度不符）、`MEDIA_DIGEST_UNAVAILABLE`（摘要算不出）。
  - **`MEDIA_BYTES_UNAVAILABLE` 只允许出现在通道不支持/传输异常、字节为空、摘要算不出三类**；
    文件存在但读取失败必须报 `MEDIA_BYTES_READ_FAILED`，不得一律归并。
  - iOS `ios/Runner/MediaBytesChannel.swift` 已按同一线协议实现（安全域访问 + CryptoKit SHA-256
    + base64），但 **NOT_BUILT**：Linux 云主机无 Xcode，未编译、不产 IPA，需 macOS 真机验证。

### 3.5 短信验证码登录

| Rust 方法 | Dart 签名 | 返回 |
|---|---|---|
| `identity_login_challenge` | `FfiSmsChallenge identityLoginChallenge(String phone, String purpose, String deviceId, String defaultCc)` | `FfiSmsChallenge` |
| `identity_login_verify` | `SessionInfo identityLoginVerify(String challengeId, String code, String consentsJson, String idempotencyKey)` | `SessionInfo` |
| `identity_login_resend` | `FfiSmsChallenge identityLoginResend(String challengeId, String phone, String purpose, String deviceId, String defaultCc)` | `FfiSmsChallenge` |

Rust 内实际 HTTP 路径（`crates/ffi/src/client/mod.rs` 常量）：

- `POST /api/v1/identity/login/challenge`
- `POST /api/v1/identity/login/verify`
- `POST /api/v1/identity/login/resend`（路径暂定；若服务端挂载代理复用其他路径，
  **只允许在 ffi 适配层对齐**，Dart 契约与 `service.dart` 方法名不变）

`verify` 入参 `code` 必须是 6 位数字（Rust 前置校验，否则 `WxlikeError::Invalid`）；
`consentsJson` 为空串表示无同意项，非空时必须是合法 JSON 对象。成功返回 `SessionInfo`
（含 token 已由 Rust 落本地库）；**未返回 access_token 时 Rust 明确报错，不伪造登录态**。

### 3.6 扫码登录（PKCE 流，`docs/plan/identity.md` 第 7 节冻结契约）

Rust 导出（`crates/ffi/src/client/mod.rs`，均真发 HTTP，失败经 `classify` 上抛，不造成功）：

| Rust 方法 | Dart 签名 | 返回 |
|---|---|---|
| `qr_login_create` | `FfiQrTicket qrLoginCreate(String deviceId, String platform, String label)` | `FfiQrTicket`（`POST /api/qr/login`，公开） |
| `qr_login_bind` | `FfiQrDecision qrLoginBind(String qrId, String secret, String verifier, String deviceId, String platform, String label)` | `FfiQrDecision`（`POST /api/qr/login/{id}/bind`，公开但凭一次性 `secret`+PKCE `verifier`） |
| `qr_login_scan` | `FfiQrScanResult qrLoginScan(String secret)` | `FfiQrScanResult`（`POST /api/qr/login/scan`，公开凭一次性 `secret`） |
| `qr_login_approve` | `FfiQrDecision qrLoginApprove(String qrId)` | `FfiQrDecision`（`POST /api/qr/login/{id}/approve`，**必须 Bearer**，已登录手机动作） |
| `qr_login_reject` | `FfiQrDecision qrLoginReject(String qrId)` | `FfiQrDecision`（`POST /api/qr/login/{id}/reject`，**必须 Bearer**，已登录手机动作） |
| `qr_login_poll` | `FfiQrPoll qrLoginPoll(String qrId, String verifier)` | `FfiQrPoll`（`GET /api/qr/login/{id}?verifier=`，公开） |
| `qr_login_exchange` | `FfiQrExchangeResult qrLoginExchange(String qrId, String verifier, String deviceId, String platform, String userAgent)` | `FfiQrExchangeResult`（`POST /api/qr/login/{id}/exchange`，公开） |

发起端状态机（`lib/features/auth/qr_login/qr_login_page.dart`，**未登录发起端**）：
`create（返回 qr_id + 一次性 secret）→ 本地生成 PKCE verifier（Random.secure + base64Url
去填充，43 字符）→ bind(qrId, secret, verifier, deviceId, platform, label) →
按 pollIntervalMs 轮询 → approved 自动 exchange → 成功回调 onSignedIn`。
`pending/scanned` 继续轮询；`rejected/expired/consumed` 停在终态给"重新生成"；
连续 5 次网络错误停下给"继续轮询"，网络错误指数退避（base×2^n，上限 30s）；
429 `QR_RATE_LIMITED`、404 `QR_NOT_FOUND`、410 `QR_EXPIRED`、409 `QR_ALREADY_CONSUMED`、
401 `QR_VERIFIER_INVALID`、401 `QR_SECRET_INVALID`、409 `QR_BIND_CONFLICT`、
409 `QR_DEVICE_CONFLICT` 各自明确 UI 态；**exchange 失败不回退假登录**。
页面 `dispose` 即取消 `Timer`，不无限轮询。

**QR 登录路由鉴权总表（对齐 `docs/plan/identity.md` §7，代码与本表一致）**：

| 路由 | 鉴权 | 能力凭据 |
|---|---|---|
| `POST /api/qr/login` | 公开 | 无（共享库限流），建票回 `qr_id`+`secret` |
| `POST /api/qr/login/{id}/bind`（含短路径 `/api/qr/login/bind`） | 公开 | 一次性 `secret` + PKCE `verifier` |
| `POST /api/qr/login/scan` | 公开 | 一次性 `secret`（手机扫码预览 pending→scanned） |
| `POST /api/qr/login/{id}/approve` | **必须 Bearer** | 会话 + `scanned_by` 匹配（已登录手机） |
| `POST /api/qr/login/{id}/reject` | **必须 Bearer** | 同上 |
| `GET /api/qr/login/{id}?verifier=` | 公开 | PKCE `verifier` |
| `POST /api/qr/login/{id}/refresh` | 公开 | PKCE `verifier` |
| `POST /api/qr/login/{id}/exchange` | 公开 | PKCE `verifier` |

> 公开 ≠ 无凭据：`bind`/`scan` 凭建票一次性 `secret`（库内只存 SHA-256 摘要），
> `poll`/`refresh`/`exchange` 凭本地生成、仅存 `sha256(verifier)` 的 PKCE 秘密。
> `approve`/`reject` 是**已登录手机**的确认动作，必须 Bearer（未带/无效 → 401
> `UNAUTHORIZED`；`scanned_by` 与 Bearer 账号不符 → 403 `FORBIDDEN`），**不能像发起端那样公开**。

**bind 契约（新）**：请求体 `{secret, verifier, device_id, platform, label?}`；成功
`200 {bound:true, already_bound:bool}`。同一 `secret`+`verifier` 重复 bind 幂等返回
`already_bound:true`（不重复写、不报错），Dart 收到后**直接进入轮询**；同票被**不同
verifier** 绑定 → 409 `QR_BIND_CONFLICT`（不覆盖 `pkce_hash`，页面提示重新生成、不自动重试）。
bind 错误码：400 `BAD_INPUT`（缺/空 secret/verifier/device_id/platform 或形状非法）、
401 `QR_SECRET_INVALID`、401 `QR_VERIFIER_INVALID`、404 `QR_NOT_FOUND`、
409 `QR_ALREADY_CONSUMED`、409 `QR_BIND_CONFLICT`、410 `QR_EXPIRED`、500 `INTERNAL`。
`secret` 缺失时 **Rust 与 Dart 都在本地拦截**（Rust `WxlikeError::invalid("QR_SECRET_REQUIRED ...")`，
Dart 页面在调用前判 `ticket.secret` 为空即停在 fatal，**不发必然 401 的请求**）。

**未登录发起端页面不放 approve/reject 按钮**：`QrLoginPage` 只走 create→bind(secret)→poll→
exchange；等待态仅以说明文字告知"批准/拒绝由另一台已登录手机完成（必须 Bearer）"。
`qrLoginApprove`/`qrLoginReject` 的 ffi/service 方法保留，供**已登录批准端**使用，发起端不调用。

- `qr_login_exchange` 成功后 Rust 走与 `identity_login_verify` **同一条** token 存储：
  `set_token(access)` + `set_my_id(user_id)` + `cache.set_meta("token", access)` +
  `cache.set_meta("refresh_token", refresh)` + `set_online(true)`，返回 `SessionInfo` 与令牌明文。
  未返回 `access_token` 时 Rust 报 `Unexpected`，不伪造会话。
- 业务错误码保留在异常 `detail` 文本中（`classify` 保留服务端 `QR_* (状态码)` 原文），
  Dart 用字符串包含匹配分支；401/403 分别归 `WxlikeErrorExceptionUnauthorized/Permission`。
- **鉴权口径已对齐（第七轮）**：契约方在 `identity.md §7` 落地「QR 登录路由鉴权总表」——
  `bind` 改为公开但必须带一次性 `secret`+PKCE `verifier`（第六轮记录的"bind 被强制 Bearer"
  偏差以新总表为准，已解决）；`approve`/`reject` 仍必须 Bearer（已登录手机动作）。ffi 只真发
  HTTP 并按 `classify` 如实分类，不自行假设鉴权；若运行期服务端与总表不符，错误原样上抛不绕过。
- 发起端展示的是一次性 `qr_id`/`secret` 可复制文本（当前壳无 QR 图像依赖，**不伪造可扫二维码图**）；
  该 secret 走 `/api/qr/login/scan`（PKCE 流），与既有 `lib/features/auth/qr_approval/` 的
  `/api/qr/tickets/*` secret 流是两条独立流，勿混用。
- 接线五处：`lib/src/service.dart`（抽象 + worker `_dispatch` + `FfiWxlikeService._call`）、
  `lib/main.dart`（`_SwitchingService` 转发）、`test/screens_test.dart`（`StubService`）；
  入口经 `WxlikeMobileApp.qrLoginService` → `LoginPage.qrInitiator` → `QrLoginPage`。

### 3.7 自由函数 / 高级句柄

- `direct_conv_id(String a, String b) -> String`（`#[uniffi::export]` 自由函数）：
  直聊会话 id 算法，Dart 不要照抄。
- `CoreHandle`（`crates/ffi/src/core_handle.rs`）：另一套句柄，含
  `subscribe(EventSink)`；**mobile 主路径使用 `WxlikeClient`**，`CoreHandle`/`EventSink`
  仅在生成器支持 callback interface 且未来需要推送回调时评估，当前不接入。

## 4. 记录与枚举字段（Dart 类字段，均为 final）

### 4.1 会话 / 列表 / 消息

- `SessionInfo { String userId; String server; bool signedIn; }`
- `ConversationRow { String conv; String kind; String title; int members; int unread; int pending; }`
  （`unread == -1` 表示未知，UI 不得显示 0）
- `ConversationList { List<ConversationRow> conversations; bool fromCache; }`
- `ChatMessage { String conv; int seq; String msgId; String sender; String kind; String text;
  String mediaId; int sentAtMs; bool withdrawn; bool mine; }`
- `MessagePage { List<ChatMessage> messages; bool fromCache; int nextBeforeSeq; }`
- `UnreadState { String conv; String owner; int headSeq; int readSeq; int unread; }`

### 4.2 Outbox / 发送

- `OutboxState`（Dart enum）：`pending` / `sent` / `failed`。
- `OutboxEntry { String taskId; String conv; String kind; String text; OutboxState state;
  int attempts; int nextRetryAt; String lastError; }`
- `OutboxSummary { int pending; int failed; List<OutboxEntry> entries; }`
- `FlushReport { int sent; int retrying; int failed; }`
- `SendOutcome { String taskId; OutboxState state; String msgId; String error; }`
  （`state=pending` 且 `error` 非空表示已入队待补发，不是失败终态）

### 4.3 连接

- `LiveState`（Dart enum）：`signedOut` / `offline` / `online`。
- `LiveInfo { LiveState state; String userId; String server; int pending; String pumpError; }`

### 4.4 媒体

- `FfiMediaUploadSession { String uploadId; String purpose; String name; int size; String mime;
  int partSize; String rawJson; }`（`partSize==0` 表示服务端未给，Dart 兜底 8 MiB）
- `FfiUploadPartAck { String uploadId; int offset; int declaredSize; bool complete; String rawJson; }`
- `FfiMediaUploadResult { String uploadId; String mediaId; String rawJson; }`
- `FfiMediaUploadStatus { String uploadId; int offset; int declaredSize; int chunkSize;
  String status; bool complete; String objectId; String rawJson; }`
  （`complete` 由 Rust 按 `status=="completed"` 或 `objectId` 非空判定；`status` 原样透传
  服务端串，Dart 不据此猜进度；`chunkSize==0` 表示服务端未给。）
- `FfiMediaBlob { String mediaId; String mime; int size; Uint8List bytes; }`

### 4.5 短信

- `FfiSmsChallenge { String challengeId; String maskedPhone; String delivery; int expiresAtMs;
  int resendAfterMs; int attemptsLeft; }`
  （`delivery` ∈ `sms`/`unavailable`/`rate_limited`，缺省按 `sms` 透传；时间戳毫秒，
  服务端只给秒级时按 0/缺省处理，倒计时以服务端裁定为准。）

### 4.6 扫码登录（PKCE 流）

- `FfiQrTicket { String qrId; String secret; int expiresAt; int pollIntervalMs;
  bool verifierRequired; String bindEndpoint; String rawJson; }`
  （`secret` 仅建票时返回一次；`pollIntervalMs` 缺省 2000，Rust 下限 200ms。）
- `FfiQrScanResult { String challengeId; String platform; String label; String ipHint; String rawJson; }`
- `FfiQrDecision { bool ok; bool alreadyBound; String rawJson; }`（bind/approve/reject 统一回包；
  bind 成功回 `{bound:true, already_bound:bool}`，同 secret+verifier 重复 bind 幂等 `alreadyBound=true`，
  Dart 直接进入轮询；approve/reject 无此字段语义，恒为 false）
- `FfiQrPoll { String state; String rawJson; }`（`state` 原样透传
  `pending/scanned/approved/rejected/expired`；服务端 `PollState::of` 把 consumed 归并为 expired，
  重复兑换另以 409 `QR_ALREADY_CONSUMED` 错误上抛，Dart 不臆造 `consumed` 状态。）
- `FfiQrExchangeResult { SessionInfo session; String accessToken; String refreshToken; int expiresAt;
  String audience; String userId; String sid; String rawJson; }`
  （成功即已写本地 token 存储；`session.signedIn=true`，Dart 直接用于进会话。）

## 5. 异常契约（`WxlikeError` → Dart）

Rust `#[uniffi::Error] enum WxlikeError` 七个变体，各带 `String detail`：

| Rust 变体 | Dart 跨界异常类（生成） | 语义 / 重试 |
|---|---|---|
| `Network { detail }` | `WxlikeErrorExceptionNetwork` | 连不上/超时/断网；`retryable`，outbox 退避 |
| `Unauthorized { detail }` | `WxlikeErrorExceptionUnauthorized` | 401/407、token 过期；重新登录，不自动重试 |
| `Permission { detail }` | `WxlikeErrorExceptionPermission` | 403 或本地 Policy 拒绝；不重试 |
| `Unexpected { detail }` | `WxlikeErrorExceptionUnexpected` | 其余 4xx/5xx/解码/本地库；不盲目重试 |
| `Invalid { detail }` | `WxlikeErrorExceptionInvalid` | 参数/配置非法（调用方 bug）；不重试 |
| `Disposed { detail }` | `WxlikeErrorExceptionDisposed` | 句柄已销毁；生命周期 bug |
| `NotImplemented { detail }` | `WxlikeErrorExceptionNotImplemented` | 明确缺口 + 原因；**不返回假 id/假回执**，不重试 |

`lib/src/service.dart` 的 `describeError(Object)` 已按上述异常类映射为中文可读文案；
新增变体时必须同步该函数与 `FfiWxlikeService` 的 worker 异常透传。`classify()` 依据
`crates/client` 错误末尾 `(状态码)` 与传输层文案分类，Dart 侧不要重新猜状态码。

## 6. mobile 分层接线（生成落地后保持）

```
UI (screens/features)
  └─ ports: AttachmentPort / MediaViewPort / IdentityPort / MessagingPort
       └─ FfiAttachmentPort / FfiIdentityPort / FfiMessagingPort（lib/features/...）
            └─ WxlikeService（lib/src/service.dart 抽象）
                 └─ FfiWxlikeService（worker _call 派发 op）
                      └─ 生成的 WxlikeClient（lib/src/rust/wxlike_ffi.dart，gitignored）
                           └─ crates/ffi → crates/client → crates/cmd Policy / HTTP / outbox
```

- 组合根 `lib/main.dart`：`MethodChannelPlatform`（平台通道）+ `PlatformMediaByteLoader`
  （Dart 读文件 + `crypto` 摘要；`content://` 走原生 `media.readBytes`）注入
  `FfiMediaCoreGateway`，再包进 `FfiAttachmentPort`。
- 选图字节链路：`CapturedMedia`（`lib/platform/platform_ports.dart`）带可选
  `data`/`sha256` 与 `copyWith`；`MediaByteLoader.load` 返回 `LoadedMediaBytes{bytes,sha256,mimeType,size}`。
  拿不到真实字节必须抛 `G12Failure`（`MEDIA_BYTES_UNAVAILABLE`/`MEDIA_BYTES_CHANNEL_UNWIRED`/
  `MEDIA_DIGEST_UNAVAILABLE`），**不得返回空字节或编造摘要**。
- 网关分片循环（第五轮含续传）：先按 `resumeUploadId`/进程内索引调 `mediaUploadStatus`
  决定复用 object_id / 从 `offset` 续传 / 全新 begin；随后按 `chunkSize` 切片 → 逐片
  `mediaUploadPart(uploadId, offset, chunk, '')`，以 `ack.offset` 推进；同 offset 瞬时失败
  有限重试（≤3，指数退避），400/401/403/404/409/413 与 `Invalid/NotImplemented` 立即终态抛出；
  `mediaUploadComplete` 取非空 `mediaId` → 清进程内索引并 `sendImage`（入 outbox）。
  中途失败保留进程内 `idempotencyKey→uploadId` 映射，供同进程重试续传。
- 短信登录页接 `identityLoginChallenge/Verify/Resend`；连接状态只显示 `liveInfo` 真实状态，
  不写死"已登录/在线"。

## 7. 服务端 / 其他 crate 待对齐项（代码层已闭环，运行期依赖）

1. **媒体分片路由**：服务端权威契约为
   `POST /api/v1/uploads`、`PUT /api/v1/uploads/{id}/chunks?offset=N`（可选 `x-chunk-sha256`）、
   `POST /api/v1/uploads/{id}/complete`、`GET /api/v1/uploads/{id}`、`POST .../cancel`
   （见 `crates/features/media/src/http.rs`、`uploads.rs`）。`crates/client` 的
   `Http::upload_chunk` 与 ffi `media_upload_part` 已真接；若服务端路由未挂载，运行期返回
   404/501 时前端必须是明确失败态而非假成功。
2. **`media.upload.part` 全链路（第五轮已闭环，代码层）**：
   - catalog：`crates/cmd/src/catalog/media.rs` 的 `MEDIA_UPLOAD_PART` 与
     `catalog/mod.rs` CATALOG 注册（命令数 51，快照已同步）。
   - client handler：`crates/client/src/execute/handlers.rs` 的
     `("media.upload.part", …)`。参数 `upload_id`（必填，字符集 `[A-Za-z0-9_-]`）、
     `offset`（必填整数，**非 part_no**）、可选 `sha256`；字节来源二选一：
     `data_base64`（内联标准 base64 解码，client 无 base64 依赖）或 `file`（`std::fs::read`）。
     三类本地 400 错误码：两者都缺/空 → `MEDIA_PART_PAYLOAD_REQUIRED`；base64 非法/解码空 →
     `MEDIA_PART_PAYLOAD_INVALID`；文件不存在 → `MEDIA_PART_FILE_NOT_FOUND`。成功调
     `Http::upload_chunk(upload_id, offset, bytes, sha256)`（`PUT /api/v1/uploads/{id}/chunks?offset=N`
     + 可选 `x-chunk-sha256`），服务端非 2xx 经 `status_error` 保留 `(状态码)` 后缀，
     由 `contract::classify` 映射：401→unauthorized、403→forbidden、404→not_found、
     409/413→既有分类上抛；成功**原样投影**服务端 `{upload_id,offset,declared_size,complete,...}`，
     不自造字段。
   - CLI：`crates/cli/src/run.rs` 的 `prepare_media_part` 支持 `--param file=<path>`
     （真实路径留给 handler 读）、`--param file=-` 或无来源且 stdin 为管道时读 stdin 并内联
     base64 成 `data_base64`、`--param data_base64=<b64>` 透传；TTY 无来源不阻塞、退出码 2。
     `offset` 必填、`sha256` 可选；成功走通用 `emit_result` 打印服务端 offset/complete，
     失败按 `exit_code_for`（invalid→2、unauthorized/forbidden→3、not_found→4、
     timeout/unavailable→6、其余→5）。注：`args.rs` 只读，未新增字面 `--file` flag，
     统一走既有 `--param k=v` 惯例。
   - 桌面 `ui/src-tauri` 的 `IMPLEMENTED_ACTIONS` 已含该 id（**本轮未改、也无需补字面量**），
     但其 `media.inc::act_media_upload_part` 当前是本地内存缓冲 stub，未调服务端 `/chunks`；
     桌面真正接 `/chunks` 属写权限外剩余项。
3. **短信路由**：`/api/v1/identity/login/challenge|verify|resend` 由服务端挂载代理负责；
   字段以 `contracts/domains/identity/contract.json` 为准，路径/字段差异只在 ffi 适配层对齐。
4. **跨次上传续传（第五轮部分闭环）**：ffi 已导出 `media_upload_status`（真调
   `GET /api/v1/uploads/{id}`），Dart 网关在 begin 前查状态，支持**同进程内**按
   `idempotencyKey` 缓存 upload_id 的续传/对象复用。**剩余缺口**：应用重启/跨进程后的
   upload_id+offset 持久化未做（ffi 无 KV 导出，需输入器落盘或新增 ffi 持久化导出）；
   不得伪造跨重启进度。
5. **原生字节通道真机验证**：Android `MainActivity.kt` 的 `media.readBytes`
   （contentResolver/File + SHA-256 + base64）与 iOS 对应实现需真机构建验证；本机无
   Android SDK/NDK，未编译 Kotlin。

## 8. 自检与禁止事项

- 允许的自检（串行，避免 cargo 文件锁）：`cargo check -p wxlike-client`、
  `-p wxlike-cli`、`-p wxlike-ffi`、`-p wxlike-cmd`、`cargo check -p wxlike-ffi --tests`
  （均须 exit 0）；`bash -n tool/gen-bindings.sh`；
  Dart 无 SDK 时做括号/导入/方法名一致性静态检查（**不得声称 `flutter analyze` 通过**）。
- 禁止：跑全仓 `--all-targets` 或 `cargo test`；`reset`/覆盖他人未提交路径；`commit/push`；
  伪造 APK/IPA、生成绑定、字节、media_id、验证码或登录成功态。
- 第六轮（2026-12-07，vm linux，`export PATH="$HOME/.cargo/bin:$PATH"`）真实结果：
  `cargo check -p wxlike-ffi` exit **0**；`cargo check -p wxlike-ffi --tests` exit **0**
  （串行，未跑 `cargo test`/`--all-targets`；仅有既存 `x25519-dalek` workspace 未用警告）；
  `bash -n tool/gen-bindings.sh` exit **0**。Dart 无 Flutter SDK，仅做字符串/注释感知的括号平衡、
  QR 七方法在抽象/worker/Ffi/`_SwitchingService`/`StubService` 五处一致性、Kotlin/Swift 线协议字段
  与错误码核对，**未运行 `flutter analyze`/`build`，不得声称通过**；Kotlin/Swift 未编译（无 Android SDK/Xcode）。
