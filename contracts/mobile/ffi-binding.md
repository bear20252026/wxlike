# 移动端 FFI 绑定契约（Kotlin / Swift 官方 uniffi 后端）

状态：**本轮已在 Linux 主机真实生成并通过 Rust 侧测试**（见文末"验证记录"）。
本文件只描述 `crates/ffi` 导出面与原生壳集成方式；`CoreHandle.open` 的
`config_json` 字段见同目录 [`core-config.md`](./core-config.md)。

> 范围：ADR-29 D1 已退役 Dart（`apps/mobile` 一行不改，`--dart` 仅显式实验）。
> 本文只覆盖 **Kotlin（Android）** 与 **Swift（iOS）** 两个官方后端。
> `crates/ffi/generated/` 整个目录被 `.gitignore` 第 25 行忽略，**绑定产物不入库**；
> 仓库只提交生成脚本 `crates/ffi/regenerate.sh`、`crates/ffi/uniffi.toml` 与本契约。

---

## 1. 生成命令与产物

### 1.1 一键生成（推荐）

```sh
export PATH="$HOME/.cargo/bin:$PATH"
bash crates/ffi/regenerate.sh debug      # 或 release
```

脚本做三件事（`crates/ffi/regenerate.sh`）：

1. `cargo build -p wxlike-ffi --features bindgen`（先编出 cdylib；proc-macro 模式
   的 uniffi 接口形状从编译产物读取，必须先有 `.so`/`.dylib`）；
2. `uniffi-bindgen generate --library target/debug/libwxlike_ffi.so --language kotlin`
   → `crates/ffi/generated/kotlin/`；
3. 同上 `--language swift` → `crates/ffi/generated/swift/`。

`bindgen` feature 只在**生成绑定的主机**上需要（拉入 `uniffi/cli`）；编进手机的
`.so`/`.a` **不要带** `--features bindgen`。生成时若本机没有 `ktlint`/`swift-format`，
uniffi 会打一条 `Unable to auto-format ...` 警告，**不影响产物正确性**（exit 0）。

### 1.2 等价手动命令

```sh
cargo build -p wxlike-ffi --features bindgen
cargo run -q -p wxlike-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libwxlike_ffi.so \
  --language kotlin --out-dir crates/ffi/generated/kotlin
cargo run -q -p wxlike-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libwxlike_ffi.so \
  --language swift  --out-dir crates/ffi/generated/swift
```

### 1.3 产物清单（debug，2026-12-07 Round2 实测）

| 语言 | 文件（相对仓库根） | 说明 |
|---|---|---|
| Kotlin | `crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt`（5296 行） | 单文件绑定，包名 `uniffi.wxlike_ffi` |
| Swift | `crates/ffi/generated/swift/wxlike_ffi.swift`（4475 行） | Swift 绑定源码，`import Foundation` + 条件 `import wxlike_ffiFFI` |
| Swift | `crates/ffi/generated/swift/wxlike_ffiFFI.h`（1109 行） | C FFI 头（`uniffi_wxlike_ffi_*` 符号声明） |
| Swift | `crates/ffi/generated/swift/wxlike_ffiFFI.modulemap` | C 互操作模块 `wxlike_ffiFFI` |

底层 Rust 库（`crate-type = ["lib","cdylib","staticlib"]`，见 `crates/ffi/Cargo.toml`）：

| 平台 | 动态库 | 静态库 |
|---|---|---|
| Linux/Android | `libwxlike_ffi.so` | `libwxlike_ffi.a` |
| macOS/iOS | `libwxlike_ffi.dylib` | `libwxlike_ffi.a` |
| Windows | `wxlike_ffi.dll` | `wxlike_ffi.lib` |

- **library_name = `wxlike_ffi`**（crate 名，uniffi 符号前缀 `ffi_wxlike_ffi_*`）。
  `crates/ffi/uniffi.toml` 里 `[bindings.dart] library_name/module_name` 仅 Dart 后端
  读取；Kotlin/Swift 后端使用 crate 名默认值，无需额外配置。
- Kotlin 包名：`uniffi.wxlike_ffi`（默认 `uniffi.<crate>`）。
- Swift C 模块名：`wxlike_ffiFFI`（modulemap）；Swift 绑定文件本身的模块名由
  Xcode target / framework 名决定（壳工程通常把 `wxlike_ffi.swift` 编进 app 或
  名为 `WxlikeFfi` 的 framework）。

---

## 2. 导出面（真实生成，双端一致）

### 2.1 `CoreHandle`（通用 JSON 命令通道 + 事件回调）

Kotlin：`uniffi.wxlike_ffi.CoreHandle`（`open class CoreHandle : Disposable, AutoCloseable, CoreHandleInterface`，
`CoreHandleInterface` 声明全部方法）；Swift：`CoreHandle`（`open class CoreHandle: CoreHandleProtocol`）。

| Rust 方法 | Kotlin | Swift | 语义 |
|---|---|---|---|
| `CoreHandle::open(config_json)` 构造器 | `CoreHandle.Companion.open(configJson): CoreHandle`（`@Throws(WxlikeException)`） | `CoreHandle.open(configJson: String) throws -> CoreHandle`（Swift 中 `open` 为关键字，生成成 `` `open` ``） | 打开核心（文件密钥回退，明文仅开发）；config 字段见 `core-config.md` |
| `CoreHandle::open_with_secrets(config_json, secrets_json)` 构造器 | `CoreHandle.Companion.openWithSecrets(configJson, secretsJson): CoreHandle` | `CoreHandle.openWithSecrets(configJson: String, secretsJson: String) throws -> CoreHandle` | 内存密钥后端注入（Keystore/Keychain）；`secrets_json` 见 `core-config.md` §3 |
| `dispatch(request_json) -> String` | `dispatch(requestJson: String): String` | `dispatch(requestJson: String) throws -> String` | 入队，立即返回 `request_id`（`req-N`）；JSON 非法/已销毁抛错。`media.upload.part` 等动作也走这里（见 §2.5） |
| `poll(timeout_ms) -> String` | `poll(timeoutMs: ULong): String` | `poll(timeoutMs: UInt64) -> String` | 阻塞至超时（上限 30000ms），返回 JSON 数组字符串；销毁后立即返回 `"[]"` |
| `subscribe(sink)` | `subscribe(sink: EventSink)` | `subscribe(sink: EventSink) throws` | 注册事件回调，可多个；销毁后抛 `Disposed` |
| `cancel(request_id)` | `cancel(requestId: String)` | `cancel(requestId: String)` | 取消未跑完的请求（产出 `cancelled` 错误帧） |
| `pending() -> u32` | `pending(): UInt` | `pending() -> UInt32` | 队列积压条数（诊断/角标） |
| `set_token(token)` | `setToken(token: String)` | `setToken(token: String) throws` | 设置内存登录令牌，后续 dispatch 带 `Authorization: Bearer`；不写盘（`core-config.md` §4） |
| `clear_token()` | `clearToken()` | `clearToken() throws` | 清除令牌，后续 dispatch 不带鉴权头 |
| `outbox_status() -> String` | `outboxStatus(): String` | `outboxStatus() throws -> String` | outbox 全部记录的 JSON 数组（`OutboxRecord` 字段，见 `core-config.md` §6） |
| `outbox_flush(limit) -> String` | `outboxFlush(limit: UInt): String` | `outboxFlush(limit: UInt32) throws -> String` | 立即补发一轮，返回 `{attempted,sent,deferred,failed}`；limit 夹到 1..=200 |
| `outbox_retry(task_id) -> bool` | `outboxRetry(taskId: String): Boolean` | `outboxRetry(taskId: String) throws -> Bool` | 手动重试一条（重置预算）；找不到返回 `false` |
| `outbox_drop(task_id) -> bool` | `outboxDrop(taskId: String): Boolean` | `outboxDrop(taskId: String) throws -> Bool` | 删除一条 outbox 记录（不发送）；找不到返回 `false` |
| `dispose()` | `dispose()` | `dispose()` | 停 worker、唤醒 sink 线程、释放锁；幂等；最多等 2s |

> `set_token`/`clear_token`/`outbox_*` 是**同步 FFI 方法**（内部在进程级共享 tokio runtime 上
> `block_on`），不经过 `dispatch` 队列；`outbox_status` 返回 JSON 字符串而非类型化 record
> （与事件帧一致，避免为队列结构再扩 uniffi 类型面）。

### 2.2 `EventSink` 回调接口

- Kotlin：`public interface EventSink { fun onEvent(eventJson: String) }`
- Swift：`public protocol EventSink: AnyObject, Sendable { func onEvent(eventJson: String) }`

壳侧实现该接口并传给 `subscribe`。回调参数是 **JSON 字符串**，形状与 `poll`
数组元素完全一致（见 §4）。

### 2.3 `WxlikeClient`（类型化 MVP 能力，45 个公开方法 + 构造器；2026-12 移动端真实化后实测）

构造器（Rust `#[uniffi::constructor] fn new` 映射为 Kotlin 主构造器 / Swift convenience init）：

- Kotlin：`WxlikeClient(base: String, dbPath: String)`（`@Throws(WxlikeException)`）；
- Swift：`WxlikeClient(base: String, dbPath: String) throws`。

> 注：`CoreHandle` 的构造器函数名是 `open`（非 `new`），Kotlin 侧生成为
> `CoreHandle.Companion.open(configJson)`；`WxlikeClient` 的构造器名是 `new`，
> Kotlin 侧是类构造器 `WxlikeClient(base, dbPath)`。

| 域 | 方法（Kotlin camelCase / Swift 同名） |
|---|---|
| 凭据/会话 | `register(name,password)`、`login(name,password)`、`session()`、`logout()` |
| 连接 | `connect()`、`disconnect()`、`liveInfo()` |
| 会话/消息读 | `conversations()`、`history(conv,beforeSeq,limit)`、`unread(conv)`、`markRead(conv,uptoSeq)` |
| 发送/队列 | `sendText(conv,text)`、`sendImage(conv,mediaId,text,idempotencyKey)`、`flushOutbox()`、`outboxStatus()`、`retryOutbox(taskId)`、`dropOutbox(taskId)` |
| 媒体 | `mediaUploadBegin(purpose,name,size,mime,digest)`、`mediaUploadPart(uploadId,offset,bytes,digest)`、`mediaUploadComplete(uploadId,digest)`、`mediaUploadStatus(uploadId)`、`mediaBlobGet(mediaId,thumb)` |
| 短信登录 | `identityLoginChallenge(phone,purpose,deviceId,defaultCc)`、`identityLoginVerify(challengeId,code,consentsJson,idempotencyKey)`、`identityLoginResend(challengeId,phone,purpose,deviceId,defaultCc)` |
| 扫码登录 | `qrLoginCreate(deviceId,platform,label)`、`qrLoginBind(qrId,secret,verifier,deviceId,platform,label)`、`qrLoginScan(secret)`、`qrLoginApprove(qrId)`、`qrLoginReject(qrId)`、`qrLoginPoll(qrId,verifier)`、`qrLoginExchange(qrId,verifier,deviceId,platform,userAgent)`；另生成底层辅助 `qrLoginDecide(qrId, approve)`（approve/reject 的共用实现，壳一般直接用 approve/reject） |
| 设备 | `registerPushToken(platform,token)` |
| 好友/资料（2026-12 真实化，详见 §2.6） | `friends()`、`friendRequestsIncoming()`、`friendRequestsOutgoing()`、`friendRequestCreate(target,message)`、`friendRequestAccept(reqId)`、`friendRequestDecline(reqId)`、`profile(userId)`、`me()`、`updateProfile(name,avatar,signature,gender,region,phone)`、`setAvatar(mediaId)` |

顶层函数：`directConvId(a,b): String`（Kotlin/Swift 均生成）。

### 2.4 数据类型（record 双端同名；2026-12 起含好友/资料类型）

`SessionInfo`、`ConversationRow`、`ConversationList`、`ChatMessage`、`MessagePage`、
`UnreadState`、`OutboxEntry`、`OutboxSummary`、`FlushReport`、`SendOutcome`、
`LiveInfo`、`FfiMediaUploadSession`、`FfiUploadPartAck`、`FfiMediaUploadResult`、
`FfiMediaUploadStatus`、`FfiMediaBlob`、`FfiSmsChallenge`、`FfiQrTicket`、
`FfiQrScanResult`、`FfiQrDecision`、`FfiQrPoll`、`FfiQrExchangeResult`、
`FfiFriend`、`FfiFriendRequest`、`FfiProfile`。

枚举（3 个，uniffi 生成）：`OutboxState { Pending, Sent, Failed }`、
`LiveState { SignedOut, Offline, Online }`、
`FfiFriendTarget { UserId(String), Handle(String), Phone(String) }`
（加好友三选一目标，见 §2.6；Kotlin 生成为 `sealed class FfiFriendTarget`，
Swift 为 `enum FfiFriendTarget` 带关联值）。

**2026-12 移动端真实化字段扩展（均为新增、旧服务端缺键回落空串，向后兼容）：**

- `FfiFriend` 新增 `nickname`、`avatar`、`signature`、`gender`、`region`（均 `String`）。
  服务端 `GET /api/friends` 已一次性 JOIN 带出，壳无需再逐行 `profile(friendId)`；
  **该结构不含 `phone`**（手机号只在本人 `FfiProfile.phone` 返回）。
- `FfiProfile` 新增 `gender`、`region`、`phone`（均 `String`）。`phone` 仅本人
  `/api/me` 与本人 `profile(userId)` 有值；他人 profile 与好友列表由服务端裁剪为空。

错误类型：`WxlikeError`（Rust `#[derive(uniffi::Error)]`）→
Kotlin `sealed class WxlikeException : Exception`（7 个子类）/
Swift `enum WxlikeError: Swift.Error, Equatable, Hashable, LocalizedError`（7 个 case），
见 §5。

> 说明：`CoreHandle` 的事件帧目前是 **JSON 字符串**（`kind` 判别，见 §4），
> 没有再生成一个类型化 `CoreEvent` 枚举；`OutboxState`/`LiveState` 是仅有的两个
> 类型化事件枚举。壳侧按 §4 的字段表解析 JSON 即可。
> Round2 评估过新增附加 `CoreEvent` tagged enum，但为不破坏已接完的 iOS/Android 壳
> （旧 `kind` JSON 帧），**本轮不引入**；如后续需要，以"新增类型、旧帧保留"的方式追加。

### 2.5 经 `CoreHandle.dispatch` 走的媒体/消息动作（无独立 FFI 方法）

`CoreHandle` 是通用 JSON 命令通道，下列动作通过 `dispatch` 的 `action_id` 调用，
结果仍走 `poll`/`EventSink` 的 `result` 帧：

- `msg.send`：透传 `kind`/`media_id`（图片消息 `kind:"image"` + 非空 `media_id`）；
  `kind:"image"` 但缺 `media_id` 时在发 HTTP 前被拒，`result(status=failed)`/`error` 帧
  的 `error.code = invalid_argument`、`error.message` 含稳定标记 **`MEDIA_ID_REQUIRED`**，
  不会静默退化成文本，也不发请求。
- `media.upload.begin`（别名 → `media.upload.start`）、`media.upload.part`（二进制分片，
  走 `Http::upload_chunk`）、`media.upload.complete`、`media.upload.status`
  （别名 → `media.upload.get`）、`media.upload.cancel`。参数形状与 `file`/`data_base64`
  约定见 [`core-config.md` §7](./core-config.md)。
- outbox 的状态/补发/重试/删除另有**类型化 FFI 方法**（§2.1），不必经 `dispatch`。

> `WxlikeClient`（§2.3）另有一套类型化 `mediaUploadPart(uploadId,offset,bytes,digest)`
> 与 `outboxStatus(): OutboxSummary`，那是独立对象的 Rust 执行器 API；`CoreHandle` 通道
> 用 JSON `dispatch` + 字符串返回，二者不要混用。

### 2.6 好友 / 资料真实化（2026-12，四项）

本轮把移动端真实化所缺的 FFI 与服务端 API 补齐。**只新增/修改下列 FFI 方法**，
不涉及翻译（`crates/translation`、`server/src/ai_mount.rs`）与扫码/同步游标
（`server/src/identity_mount.rs`、`server/src/discovery_mount.rs`、`crates/features/identity`）。

#### 2.6.1 资料扩展 gender / region / phone

- FFI：`updateProfile(name, avatar, signature, gender, region, phone)`（6 个 `Option<String>`，
  `None`=不改、`Some("")`=清空）；`me()` / `profile(userId)` 返回的 `FfiProfile` 新增
  `gender`/`region`/`phone`。
- 服务端：`PUT /api/profile` 接受三字段；`GET /api/me` 与本人 `GET /api/profile/{id}`
  全量返回；他人 profile 按可见性矩阵裁剪（见下）。
- 状态码：phone 非空但格式非法时 `PUT /api/profile` 返回 **422**（`BadInput` 默认映射，
  集成测试 `invalid_phone_is_rejected_with_422` 锁定）；空 patch（六字段全缺）同样 422。
  注意这与加好友目标解析的 400 `FRIEND_TARGET_INVALID`（§2.6.3）是两条路径，壳不要混用。
- 兼容：旧服务端不返回新键时 FFI 映射为空串；旧客户端只发旧三字段仍被接受。

#### 2.6.2 好友列表一次富化（消除 N+1）

- FFI：`friends() -> Vec<FfiFriend>`，每行直接带 `nickname/avatar/signature/gender/region`，
  壳一次渲染通讯录，**不要再逐行 `profile(friendId)`**。
- 服务端：`GET /api/friends` 由 `friends f LEFT JOIN users u` 一次 SELECT 带出展示字段；
  **响应不含 `phone`**。

#### 2.6.3 加好友支持 handle / phone / user_id

- FFI 签名（**破坏性变更**：旧 `friendRequestCreate(toUserId, message)` 改为目标枚举）：

  ```rust
  friend_request_create(target: FfiFriendTarget, message: String) -> Result<FfiFriendRequest, WxlikeError>
  // FfiFriendTarget::UserId(String) | Handle(String) | Phone(String)
  ```

  Kotlin：`friendRequestCreate(target: FfiFriendTarget, message: String)`，
  目标用 `FfiFriendTarget.UserId("...")` / `.Handle("...")` / `.Phone("...")`；
  Swift：`friendRequestCreate(target: FfiFriendTarget, message: String)`，
  目标用 `.userId("...")` / `.handle("...")` / `.phone("...")`。
- 服务端 `POST /api/friends/requests` body 三选一：`to_user_id`（旧）/`to_handle`/`to_phone`，
  恰好一个；`to_handle`=登录名（活跃账号），`to_phone` 先归一化（去空格/分隔符、保留唯一前导 `+`、
  7–15 位数字）再解析。手机号查找走风控 `FriendRequest` 动作 + 专用 per-user 键
  `phone-lookup:{me}` 限流；命中与未命中都计数，未命中统一 404 防枚举。
- 稳定错误码（服务端 body `code`，经 FFI `WxlikeError.detail` 透传，见 §5.1）：

  | code | HTTP | FFI 归类 | 含义 / 壳建议 |
  |---|---|---|---|
  | `FRIEND_TARGET_REQUIRED` | 400 | `Unexpected` | 三个目标一个都没给或给了多个；调用方 bug，不重试 |
  | `FRIEND_TARGET_INVALID` | 400 | `Unexpected` | user_id/handle/phone 格式非法；提示修正输入 |
  | `FRIEND_TARGET_NOT_FOUND` | 404 | `Unexpected` | 目标不存在（handle/phone/user_id 统一码，防枚举）；提示未找到 |
  | `FRIEND_LOOKUP_RATE_LIMITED` | 429 | `Unexpected` | 手机号查找过频；读 `retry_after_ms` 退避，不重试轰炸 |

#### 2.6.4 头像上传闭环

- FFI：`setAvatar(mediaId: String) -> Result<FfiProfile, WxlikeError>`，
  `POST /api/profile/avatar` body `{"media_id": "..."}`；`mediaId` 来自媒体上传完成回执。
- 服务端校验链：媒体存在 → 属主是本人 → `content-type` 为 `image/*` → 置公开并更新
  `users.avatar`，返回更新后的 `FfiProfile`。

  | code | HTTP | FFI 归类 | 含义 |
  |---|---|---|---|
  | `MEDIA_NOT_FOUND` | 404 | `Unexpected` | media_id 不存在 |
  | `MEDIA_NOT_OWNER` | 403 | `Permission` | 媒体不属于当前用户（`detail` 含 code 与 403） |
  | `MEDIA_TYPE_NOT_ALLOWED` | 400 | `Unexpected` | 媒体不是 `image/*` |

> 头像链路在 #683 收口到统一 media v1 管线：上传走 `POST /api/v1/uploads` 会话分片
> （FFI `media.upload.begin/part/complete`），完成后取 `object_id`（响应别名 `media_id`）
> 调 `POST /api/profile/avatar`（body `{media_id}`，语义为 v1 object_id）；服务端经
> `MediaAssetPort::verify_avatar` 校验属主 / `image/*` MIME，并幂等登记 `Audience::Public`
> 头像引用，好友经 `POST /api/v1/objects/{id}/access` 取签名 URL 读取。旧 platform `media`
> 表与 `POST /api/media` 已删除（见 `crates/platform/src/domain/media_port.rs`）。

#### 2.6.5 公开 profile 可见性矩阵（服务端强制，FFI 只接收裁剪结果）

| 查看者 | user_id/name/avatar | gender/region | signature | phone |
|---|---|---|---|---|
| 本人（Self） | 是 | 是 | 是 | 是 |
| 好友（Friend） | 是 | 是 | 否 | 否 |
| 同群/陌生人 | 仅最小公开集 | 否 | 否 | 否 |

---

## 3. 原生壳加载方式

### 3.1 Android / Kotlin

1. **JNA 依赖**：生成的 `wxlike_ffi.kt` 顶部 `import com.sun.jna.*`，
   壳工程必须引入 JNA（建议 `net.java.dev.jna:jna:5.14.0+`；5.6.0 缺少
   `com.sun.jna.internal.Cleaner.register`，Kotlin 编译会失败）。
2. **原生库命名与目录**：交叉编译产物必须命名为 **`libwxlike_ffi.so`**，
   放入 `app/src/main/jniLibs/<abi>/`：

   | ABI 目录 | cargo-ndk target | 说明 |
   |---|---|---|
   | `arm64-v8a` | `aarch64-linux-android` | 真机主力 |
   | `armeabi-v7a` | `armv7-linux-androideabi` | 旧 32 位设备 |
   | `x86_64` | `x86_64-linux-android` | 模拟器 |
   | `x86` | `i686-linux-android` | 旧 32 位模拟器（可选） |

   交叉编译（**不带** `bindgen` feature）：

   ```sh
   cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -t x86 \
     build --release -p wxlike-ffi
   # 产物：target/<target>/release/libwxlike_ffi.so
   # 复制到 app/src/main/jniLibs/<abi>/libwxlike_ffi.so
   ```

3. **加载**：生成代码在 `UniffiLib` 初始化时执行
   `Native.register(UniffiLib::class.java, "wxlike_ffi")`（JNA 按库名解析
   `libwxlike_ffi.so`）。壳可在首次调用前显式 `System.loadLibrary("wxlike_ffi")`
   以提前暴露加载/ABI 错误（与 JNA 解析的是同一个库名，不冲突）；
   也可调用顶层 `uniffiEnsureInitialized()` 触发初始化。
   库名可用系统属性 `uniffi.component.wxlike_ffi.libraryOverride` 覆盖（调试用）。
4. **Kotlin 编译**（无 Android Studio 时的最小验证，需 JNA jar）：

   ```sh
   kotlinc -cp jna-5.14.0.jar -d /tmp/kt \
     crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt
   ```

   本机（Linux 云主机）无 kotlinc/Android SDK，**未做 Kotlin 编译与真机验证**；
   本轮只保证绑定真实生成且 Rust 侧测试通过。

### 3.2 iOS / Swift

生成的三个文件关系：

- `wxlike_ffi.swift`：Swift 绑定，`import Foundation`，并在 `#if canImport(wxlike_ffiFFI)`
  下 `import wxlike_ffiFFI`；
- `wxlike_ffiFFI.h` + `wxlike_ffiFFI.modulemap`：C 互操作模块 **`wxlike_ffiFFI`**
  （modulemap 内容：`module wxlike_ffiFFI { header "wxlike_ffiFFI.h"; export *; ... }`）。

构建与打包（**需 macOS + Xcode**，本机 Linux 无法执行 `xcodebuild`）：

1. 交叉编译 Rust 静态/动态库（不带 `bindgen`）：

   ```sh
   cargo build --release --target aarch64-apple-ios          # 真机 arm64
   cargo build --release --target aarch64-apple-ios-sim      # 模拟器 arm64（Apple Silicon）
   cargo build --release --target x86_64-apple-ios            # 模拟器 Intel（可选）
   ```

2. **静态库（推荐）**：`libwxlike_ffi.a`（crate-type 含 `staticlib`）。
   用 `xcodebuild -create-xcframework` 打包，`-headers` 指向含
   `wxlike_ffiFFI.h` 与 `wxlike_ffiFFI.modulemap` 的目录：

   ```sh
   xcodebuild -create-xcframework \
     -library target/aarch64-apple-ios/release/libwxlike_ffi.a \
     -headers crates/ffi/generated/swift \
     -library target/aarch64-apple-ios-sim/release/libwxlike_ffi.a \
     -headers crates/ffi/generated/swift \
     -output WxlikeFfi.xcframework
   ```

   静态库链接进 app 二进制，无嵌入/签名问题；把 `wxlike_ffi.swift` 加入 Xcode
   target（或编进同名 framework），`import wxlike_ffiFFI` 由 modulemap 解析。

3. **动态库（可选）**：`libwxlike_ffi.dylib`（crate-type 含 `cdylib`）。
   同样可打 xcframework（`-library ...dylib -headers ...`），但必须在 Xcode 中
   **Embed & Sign** 到 `Frameworks/`，并处理签名；iOS 不允许把裸 dylib 放在
   bundle 根目录。

4. 模拟器 slice 若同时给 arm64-sim 与 x86_64-sim，需先 `lipo -create` 合并为
   一个 universal 模拟器库再传入 `-library`。

> `regenerate.sh` 注释明确：XCFramework 包装（lipo + xcodebuild）排在 macOS
> P0 spike，**不在本脚本内**；本契约只固化命令与命名。

---

## 4. 事件回调语义（`EventSink` 与 `poll`）

### 4.1 线程与扇出

- `subscribe(sink)` 后，每条结果**既进 `poll` 兜底队列，也推给每个已注册 sink**
  （扇出，不是二选一）。
- 每个 sink 配一条专用分发线程（线程名 `wxlike-sink`），`onEvent` 在该线程触发，
  **不在 CoreHandle worker 线程**；慢回调只阻塞它自己的队列，不会反向阻塞
  `dispatch`（有测试 `slow_sink_does_not_block_dispatch`）。
- 可注册多个 sink，每条事件每个都收到（测试 `multiple_sinks_each_receive_the_event`）。
- `dispose()` 置 closed 并叫醒所有 sink 线程，分发线程随之退出；销毁后
  `subscribe` 抛 `Disposed`，`poll` 立即返回 `"[]"`，`dispatch` 抛 `Disposed`。
- 队列有界（`QUEUE_CAP = 1024`）：满则丢最旧并累计 `dropped`；下次 drain 时
  批首前置一条 `overflow` 帧，消费者据此重同步，不静默丢数据。

### 4.2 事件帧 JSON 形状（`poll` 数组元素与 `onEvent` 参数一致）

| `kind` | 形状 | 来源 |
|---|---|---|
| `result` | `{"kind":"result","request_id":"req-N","action_id":"...","status":"ok"\|"failed","data":{...},"cursor":"..."?,"completed_at_ms":N}` | 规范 `ActionResult` 整体 flatten；`status=failed` 时带嵌套 `error` 对象 |
| `error` | `{"kind":"error","request_id":"req-N","error":{"code":"...","message":"...",...},"retryable":true\|false}` | 传输层错误 / 取消等（**业务失败走 `result` + `status=failed`**） |
| `fatal` | `{"kind":"fatal","message":"..."}` | worker 运行时致命错误（如 tokio 运行时创建失败） |
| `overflow` | `{"kind":"overflow","dropped":N}` | 有界队列溢出元信息（不占 batch 名额） |

- `result` 帧字段与 `crates/types/src/action.rs` 的 `ActionResult` 逐字段一致
  （`action_id` / `status` / `data` / `error` / `cursor` / `completed_at_ms`），
  仅额外加传输层 `kind` 与 `request_id`。
- `error.error` 是规范 `DomainError`（serde tag = `code`），13 个码：
  `invalid_argument`、`unauthorized`、`forbidden`、`not_found`、`conflict`、
  `precondition`、`rate_limited`（带 `retry_after_ms`）、`timeout`、`cancelled`、
  `unavailable`、`internal`、`payload_too_large`、`blocked`。
- `error.retryable` 由 `DomainError::is_retryable()` 决定（网络/超时/不可用类为真）。
- **客户端前置守卫**：`msg.send` 图片缺 `media_id` 时，router 在发请求前返回
  `invalid_argument`，`message` 含 `MEDIA_ID_REQUIRED`（语义对齐 HTTP 400）；
  该错误不可重试，壳应提示"先完成媒体上传"，不要当网络错误重试。

### 4.3 调用约束

- `CoreHandle` 方法全部**同步阻塞**：`dispatch` 仅入队并立即返回；`poll` 阻塞至
  超时（上限 30s）；`subscribe` 非阻塞。壳应在后台线程/协程调用，勿在主线程 `poll`。
- `onEvent` 内不要做重活；建议 hop 到主线程转 `Flow`/`AsyncStream`。回调内调用
  `dispatch` 是安全的（仅入队），但避免在回调线程同步 `poll` 造成自等待。
- `poll` 与 sink 是同一批事件的两份拷贝：壳若同时用两者，需按 `request_id`/
  帧内容去重，不要把同一事件当两条消息渲染。

---

## 5. 错误分类映射表

### 5.1 `WxlikeError`（`WxlikeClient` 方法直接抛出）

| Rust 变体 | Kotlin `WxlikeException` 子类 | Swift `WxlikeError` case | 典型触发 | 可重试 |
|---|---|---|---|---|
| `Network { detail }` | `Network(detail)` | `.network(detail:)` | 连不上/超时/DNS/连接重置 | 是（outbox 退避） |
| `Unauthorized { detail }` | `Unauthorized(detail)` | `.unauthorized(detail:)` | 401/407、无 token、token 过期 | 否（重新登录） |
| `Permission { detail }` | `Permission(detail)` | `.permission(detail:)` | 403、本地 `Policy` 拒绝（文案含 `is not allowed` 等） | 否 |
| `Unexpected { detail }` | `Unexpected(detail)` | `.unexpected(detail:)` | 4xx（除 401/403）、5xx、解码失败、本地库错误 | 否 |
| `Invalid { detail }` | `Invalid(detail)` | `.invalid(detail:)` | JSON/参数/配置非法（调用方 bug） | 否 |
| `Disposed { detail }` | `Disposed(detail)` | `.disposed(detail:)` | 句柄已 `dispose()` | 否（生命周期 bug） |
| `NotImplemented { detail }` | `NotImplemented(detail)` | `.notImplemented(detail:)` | 共享 core 尚未实现的能力（明确缺口） | 否（不伪造成功） |

- Kotlin 异常字段名是 `detail`（不是 `message`，避免与 `Exception.message` 冲突）；
  Swift case 关联值同为 `detail`，并实现 `LocalizedError.errorDescription`。
- 分类逻辑在 `crates/ffi/src/error.rs::classify`（Rust 侧），`WxlikeClient` 内部
  已对 HTTP/Policy 错误分类后抛出；壳直接 catch 类型化异常即可。
- `CoreHandle.dispatch` 只在「请求 JSON 非法」「句柄已销毁」时抛 `Invalid`/`Disposed`；
  **业务/网络失败不抛异常**，而是经 `poll`/`EventSink` 的 `result(status=failed)`
  或 `error` 帧返回（见 §4.2）。
- **2026-12 好友/头像业务码**（`FRIEND_TARGET_REQUIRED/INVALID/NOT_FOUND/
  LOOKUP_RATE_LIMITED`、`MEDIA_NOT_FOUND/NOT_OWNER/TYPE_NOT_ALLOWED`，见 §2.6）由服务端
  放在响应体 `code` 字段；FFI 不为它们新建枚举变体，统一经 `classify` 归类：
  **403 → `Permission`**（如 `MEDIA_NOT_OWNER`），其余 400/404/429 → `Unexpected`，
  `detail` 字符串含服务端原文与末尾 `[status]`，壳用 `detail.contains("FRIEND_TARGET_...")`
  等匹配稳定码做 UI 分流；这些都不是网络错误，`retryable()` 为 `false`。

### 5.2 `CoreHandle` 帧内 `DomainError.code`

见 §4.2 的 13 个码；`error` 帧另带顶层 `retryable` 布尔。壳侧对 `rate_limited`
读 `retry_after_ms`，对 `unauthorized` 触发重新登录，对 `forbidden`/`blocked`
提示权限/状态，其余按 `Unexpected` 处理。`invalid_argument` 中的
`MEDIA_ID_REQUIRED`（`msg.send` 图片缺 `media_id`）是调用方参数错误，不重试。

---

## 6. 两个对象的分工（壳集成建议）

| 对象 | 底层 | 适合的 MVP 能力 |
|---|---|---|
| `CoreHandle` | `wxlike-client-native::NativeCore`（client-core `Session` + router + 本地 SQLite/锁/密钥） | 通用 `ActionRequest` JSON 通道、`poll` 兜底、`EventSink` 推送、`cancel/pending/dispose`、`set_token/clear_token`、`outbox_status/flush/retry/drop`、`open_with_secrets` 注入、`msg.send`/`media.upload.*` 路由 |
| `WxlikeClient` | `wxlike_client::Executor`（同一套 `crates/cmd` catalog 与 `Policy`）+ outbox 持久队列 + 渲染缓存 | 短信/QR 登录、会话列表/历史、文本/图片发送、outbox 状态、媒体分片上传/下载、推送 token |

- 两者是**独立对象、各自持有本地存储**：`WxlikeClient::new(base, dbPath)` 的
  `dbPath` 是一个 SQLite 文件（outbox + 缓存同库不同表）；`CoreHandle::open` 的
  `data_dir` 下使用 `client.db`（另含 `client.lock`、`secrets.tsv`）。**不要把
  两者指向同一文件/目录**，避免写锁与表结构互相干扰。
- 推荐壳侧：登录/短信/QR、会话与消息、媒体、outbox 走 `WxlikeClient`；需要
  通用 action 通道或事件推送时再用 `CoreHandle`。

---

## 7. 已知缺口（不假成功）

1. **Dart 已退役**：`regenerate.sh` 默认不产 Dart；`--dart` 仅显式实验，且第三方
   `uniffi-bindgen-dart 0.2.0` 对 `EventSink` 回调生成非法 Dart（ADR-29 D1）。
2. **token 注入已补齐（Round2）**：`CoreHandle.set_token/clear_token` 已导出（§2.1、
   `core-config.md` §4），内存共享槽、不持久化；进程重启需重新注入。token 不进
   `config_json`。
   - **Android 壳侧会话持久化与静默续期（`apps/mobile-android`，issue #685 下线重复 HTTP 胶水）**：
     壳在 `core/session/` 用 AndroidKeyStore AES-GCM 加密落盘 `SessionCredential`（含
     `access token`、`refresh_token` 与 `expiresAtMs`，codec v3 兼容 v1/v2），冷启动由
     `SessionRestoreCoordinator` 解密 → `SessionTokenHolder` → `SessionTokenInjector`
     注入。**刷新统一走 FFI**：`WxlikeClient.refresh_session()` 调权威
     `POST /api/sessions/refresh`（单飞/轮换状态机在 `client-core::refresh_kernel`，
     并发只刷一次），成功后新 access/refresh/expires 写进 FFI 进程内存，经
     `session_token()`/`session_refresh_token()`/`session_expires_at()` 读取；冷启动从
     Keystore 恢复的完整旧凭证（含 refresh/expires）先经新增导出
     `set_session_credentials(access, refresh: Option<String>, expires_at_ms: Option<i64>)`
     注入 FFI 三内存槽（统一状态机 `InjectRestored`：写三槽、不置在线、epoch+1 并中止在途刷新），
     过期时 `refresh_session()` 才真正可用。`AppContainer.refreshSessionAfterUnauthorized()`
     在 `appScope.async` 内先 `ensureFfiRestoredCredentials`（FFI 缺 refresh 时从 holder/存储
     补注入完整旧凭证）再调 FFI 刷新：`refreshed=true` 读新三槽构造
     `SessionCredential.withRefreshedTokens(...)` 整体覆盖 `sessionStore.save`（失败重试一次；
     仍失败按旧语义清旧密文、更新 holder、返回 `RefreshedUnpersisted`）；`logout_required=true`
     清 `sessionStore`/holder（FFI 已清 token）并落 `Rejected`→`Failed`；`retryable=true`
     返回 `Unavailable` 且保留密文/内存凭证；异常收敛为失败/降级，绝不伪成功。
     服务端明确拒绝（401 `REFRESH_INVALID`/重放吊销）才清密文降级，网络/5xx 瞬时失败保留凭证、
     不踢登录，401 本身绝不直接登出。旧 Kotlin 专用 `/api/auth/refresh` 协调器/HTTP 网关
     （`SessionRefreshCoordinator`/`HttpSessionRefreshGateway`/`SessionRefreshGateway`）已删除，
     `SessionRefreshOutcome` sealed interface 迁至独立文件保留语义。
     `CoreGateway.open` 失败为 null 时 `SessionTokenInjector.isReady()=false`，恢复
     状态机拒绝报 `Restored`，落到 `Rejected("gateway 未就绪")`。仍有效的纯 Kotlin 单测见
     `app/src/test/java/com/wxlike/mobile/core/session/`；被删 HTTP 胶水的关键回归（单飞、
     401 清会话、瞬时保留、损坏轮换重试、冷启动恢复后刷新、通话/收藏 FFI 解析与 401 分类）
     迁至 Rust：`crates/client-core/src/refresh_kernel.rs` 单元测试与
     `crates/ffi/tests/session_restore.rs`、`crates/ffi/tests/call_favorites.rs` 回环集成测试。
   - **通话信令/收藏读取也走 FFI 薄适配（issue #685）**：保留
     `CallSignalingGateway`/`FavoritesGateway` 契约与纯模型，UI 经
     `LocalCallSignalingGateway`/`LocalFavoritesGateway` 消费；`AppContainer` 注入
     `FfiCallSignalingGateway`/`FfiFavoritesGateway`，分别包装 FFI
     `call_invite/call_accept/call_decline/call_hangup/call_ice` 与
     `favorite_list/favorite_search`，并用 `SessionExecutor.withSessionRetry` 包裹
     （401 → 上面的统一 FFI 刷新 → 重试原请求恰好一次，不另造第二套刷新）；
     `CoreFailure` 转 `CallSignalingException(message, code)`/`IllegalStateException` 并保留
     HTTP 状态/服务端 error code。通话路径段在 FFI 内按 RFC3986 百分号编码
     （unreserved `A-Za-z0-9-._~`，空格 `%20`，中文/分隔符转义）。
     - **触发线（登录永久持久化 follow-up，issue #685 改走 FFI）**：① 冷启动
       `SessionRestoreCoordinator.restore()` 经注入的 `suspend () -> SessionRefreshOutcome`
       端口（`AppContainer` 提供，内部走 FFI `refresh_session()`）在凭证 `isExpired` 且有 refresh
       时先 await 一次刷新；恢复已解密凭证时经增强后的 `SessionTokenInjector.injectCredential(...)`
       （默认委托 `injectToken`，`WxlikeTokenInjector` 覆写为 FFI `set_session_credentials_sync`）
       注入完整 access/refresh/expires，刷新成功后再注入新 access、轮换 refresh 覆盖落盘；
       未过期则直接注入；网络失败落 `TemporarilyUnavailable`（不清密文、UI 给重试屏），
       服务端拒绝才 `Rejected` 清密文。② 运行期 `SessionExecutor.withSessionRetry` 经纯编排
       `SessionRequestRetry` 捕获 `CoreFailure.Unauthorized`，调 `AppContainer` 的统一 FFI 刷新，
       成功后**重试原请求一次**；并发多个 401 由 FFI 单飞保证只刷一次；网络失败抛
       `SessionRefreshUnavailableException` 保留凭证，服务端拒绝按规则清密文。写请求不走重试包装
       以避免重复副作用。
     - **登录首跳 refresh/expires 采集（0.6.1 follow-up）**：短信 `identity_login_verify` 与
       密码 `login`/`register`（FFI `credentials()` 走 `/api/login`、`/api/register`，
       服务端 `auth_reply` 本就签发 `refresh_token`）把回包 `refresh_token` 写入 Rust
       cache meta，并经只读访问器 `WxlikeClient.session_refresh_token()` 类型化暴露；
       短信 verify 回包的 `expires_at`（毫秒）同样写入 meta，经
       `WxlikeClient.session_expires_at(): Long?` 暴露（密码 `auth_reply` 当前不回 `expires_at`，
       返回 `null`，壳侧按未知过期由运行期 401 兜底）；QR 兑换直接用
       `FfiQrExchangeResult.refreshToken` / `expiresAt`。壳侧 `AuthRepository` 三链路统一
       返回 `AuthLoginResult(refreshToken,userId,expiresAtMs)`，`LoginPageScreen.persistAndEnter`
       把 refresh/expires 喂给 `AppContainer.persistSessionAfterLogin` 经 AndroidKeyStore 加密落盘；
       取不到 refresh 时记可见诊断但仍允许进入，绝不静默落一个空 refresh。
3. **事件帧仍为 JSON 字符串（有意保留）**：`CoreHandle` 事件为 JSON（§4.2），
   Round2 评估过附加类型化 `CoreEvent` tagged enum，但为不破坏已接完的 iOS/Android
   壳（旧 `kind` 帧）本轮**不引入**；后续若加，以"新增类型、旧帧保留"方式追加。
4. **`CoreHandle` 方法全部同步阻塞**：uniffi 0.32 支持 `async fn`，但本导出面未使用；
   `outbox_*` 内部在进程级共享 runtime `block_on`，壳仍应在后台线程/协程调用，勿在主线程 `poll`。
5. **`classify` 未导出**：`crates/ffi/src/error.rs::classify` 是 Rust 内部分类器
   （`WxlikeClient` 已在内部使用），未加 `#[uniffi::export]`；壳捕获类型化异常即可。
6. **原生工程与真机验证不在本环境**：本机为 Linux 云主机，无 Android SDK/NDK、无 Xcode，
   故未做 Kotlin 编译、cargo-ndk 交叉编译、xcframework 打包与真机验证；`apps/mobile-*`
   本轮按约束未改动。本契约只固化已在 Linux 验证的生成步骤、命名与命令；Kotlin/Swift
   编译与真机联调需在对应平台 runner 上复验。
7. **密钥注入已补齐（Round2），文件后端仅回退**：`CoreHandle.open_with_secrets` 已导出
   （§2.1、`core-config.md` §3），内存 `MemSecrets` 不落盘；FFI 层 `open` 仍保留明文文件
   后端并在 stderr 警告"仅开发"，但 **Android 壳（Q-23）已在 `CoreGateway.open` 强制走
   注入路径**：`AndroidKeyStoreCacheKeyProvider` 用 AndroidKeyStore AES-256/GCM 主密钥包裹
   32 字节 cache-key 并持久化，hex 注入 `openWithSecrets`；壳侧不再保留无注入的 `open`
   重载，Android 生产路径不产生明文 `secrets.tsv`。注入编排由纯 JVM 可测的
   `SecretsInjection` + `KeyStoreProvider` 端口覆盖（生成/读取替身、hex、secrets_json、
   调用参数）；AndroidKeyStore 真机路径在 Linux 云主机标 **NOT_IMPLEMENTED**，需真机或
   androidTest 复验。iOS Keychain 壳侧仍未落地。`cache-key` 必须持久化并在每次启动注入，
   否则加密缓存重启后不可解密。
8. **`media.upload.part` 经通用 dispatch，无 CoreHandle 类型化方法**：核心路由不读
   本地文件系统，`file` 参数会被拒绝并提示改用 `data_base64`（`core-config.md` §7）；
   类型化分片 API 在独立的 `WxlikeClient.mediaUploadPart`（§2.3）。

---

## 8. 验证记录（2026-12-07 Round2，Linux x86_64，cargo 1.100.0）

| 检查 | 命令 | 结果 |
|---|---|---|
| Rust 编译 | `cargo check -p wxlike-ffi` | **exit 0**（仅 workspace 既有 `x25519-dalek` unused 警告） |
| 测试编译 | `cargo check -p wxlike-ffi --tests` | **exit 0** |
| 绑定生成 | `bash crates/ffi/regenerate.sh debug` | **exit 0**；产出 Kotlin 1 文件 + Swift 3 文件（ktlint/swift-format 缺失仅格式化警告，不影响产物） |
| FFI 测试 | `cargo test -p wxlike-ffi -j 1` | **56 passed / 0 failed**（lib 21 + client 16 + core_handle 7 + event_sink 5 + round2_gaps 7） |
| 跨 crate 回归 | `cargo test -p wxlike-client-core -j 1` | **67 passed / 0 failed**（34 + 12 + 21；含 catalog 漂移测试） |

生成产物关键符号普查（`grep -c` 出现次数，含注释/转换器引用；产物在 gitignored 的
`crates/ffi/generated/`，不入库）：

- Kotlin `wxlike_ffi.kt`（5296 行）：`CoreHandle` 17、`EventSink` 19、`WxlikeClient` 9、
  `WxlikeException` 120；新方法 `setToken` 2、`clearToken` 2、`outboxStatus` 4、
  `outboxFlush` 2、`outboxRetry` 2、`outboxDrop` 2、`openWithSecrets` 1；
  `mediaUploadPart` 2（`WxlikeClient` 类型化方法）。
- Swift `wxlike_ffi.swift`（4475 行）：`CoreHandle` 21、`EventSink` 24、`WxlikeError` 53、
  `WxlikeClient` 13；新方法 `setToken` 2、`clearToken` 2、`outboxStatus` 4、
  `outboxFlush` 2、`outboxRetry` 2、`outboxDrop` 2、`openWithSecrets` 1；
  `mediaUploadPart` 2。
- Swift `wxlike_ffiFFI.h`（1109 行）：`set_token`/`clear_token`/`outbox_status`/
  `outbox_flush`/`outbox_retry`/`outbox_drop`/`open_with_secrets` 的 C 声明与 checksum 共 16 处。

Round2 新增定向测试（`crates/ffi/tests/round2_gaps.rs`，真实 core + 回环 HTTP / 真实 SQLite）：

- `msg_send_image_preserves_kind_and_media_id`：`kind`/`media_id` 透传到 `/api/conv/{conv}/send`。
- `msg_send_image_without_media_id_rejected_without_http`：缺 `media_id` → `invalid_argument`
  + `MEDIA_ID_REQUIRED`，且零 HTTP 命中。
- `media_upload_part_routed_over_loopback`：`media.upload.part` 走 `PUT .../chunks`，
  原始字节 body + `x-chunk-sha256` 头。
- `outbox_status_flush_retry_drop_roundtrip`：死服务端落 outbox 后 status/flush/retry/drop。
- `set_token_adds_authorization_clear_removes`：set 后 `Authorization: Bearer` 出现，clear 后消失。
- `open_with_secrets_injects_cache_key_and_opens` / `open_with_secrets_rejects_bad_cache_key`：
  注入 64-hex `cache-key` 正常打开；非法 hex 构造期 `Invalid`。

Round1 测试（仍全部通过）：`core_handle.rs` 7 个、`event_sink.rs` 5 个；
辅助 `crates/ffi/tests/support/mod.rs`（回环假 HTTP，记录方法/头/原始 body）。

## 9. 验证记录（2026-12-12 移动端真实化四项，Linux x86_64，cargo 1.100.0）

统一环境：`CARGO_TARGET_DIR=/tmp/wxlike-target OPENSSL_NO_VENDOR=1`（系统 OpenSSL 3.0.2）。

| 检查 | 命令 | 结果 |
|---|---|---|
| FFI 全量测试 | `cargo test -p wxlike-ffi` | **exit 0，62 passed / 0 failed**（lib 21 + client 16 + core_handle 7 + event_sink 5 + `mobile_real` 6 + round2_gaps 7） |
| client 回归 | `cargo test -p wxlike-client` | **exit 0，30 passed**（19 + 9 + 2） |
| platform lib 单测 | `cargo test -p wxlike-platform --lib` | **exit 0，111 passed / 0 failed** |
| 移动端集成测试 | `cargo test -p wxlike-platform --test mobile_profile_friends` | **exit 0，7 passed**（profile 往返/非法手机、可见性矩阵、好友列表富化无 phone、handle/phone 加好友、稳定错误码、头像闭环） |
| schema 快照重生成 | `WXLIKE_UPDATE_SCHEMA=1 cargo test -p wxlike-platform --test schema_snapshot` | **exit 0，1 passed**；随后普通 `cargo test --test schema_snapshot` **exit 0，1 passed** |
| 绑定再生成 | `bash crates/ffi/regenerate.sh debug` | **exit 0**；Kotlin `wxlike_ffi.kt` 6148 行、Swift `wxlike_ffi.swift` 5234 行、`wxlike_ffiFFI.h` 1230 行（ktlint/swift-format 缺失仅格式化警告） |
| 导出普查 | `node scripts/mobile/verify-bindings.mjs --check-exports` | **exit 0，PASS 24 项**（12 符号 × Kotlin/Swift） |
| 格式 | `cargo fmt --check -p wxlike-ffi -p wxlike-client -p wxlike-platform` | 本代理改动文件全部 clean；剩余 diff 仅并发群功能文件（`domain/groups_admin.rs`、`groups_admin.rs`、`tests/groups/*`），不归本代理 |
| Clippy | `cargo clippy -p wxlike-ffi -p wxlike-client --all-targets`；`cargo clippy -p wxlike-platform --lib` | 均 **exit 0**；ffi/client 仅 workspace 既有 `x25519-dalek` 警告；platform 5 条警告全在并发 `groups_admin` 文件，本代理文件零警告 |

本轮新增/修改 FFI 面（双端生成已核对，Kotlin/Swift 各 2 处=接口声明+实现）：

- 新增 `WxlikeClient.setAvatar(mediaId: String): FfiProfile`（`POST /api/profile/avatar`）。
- 修改 `WxlikeClient.friendRequestCreate(target: FfiFriendTarget, message: String)`：
  旧签名 `(toUserId: String, message: String)` 为**破坏性变更**，新签名用枚举
  `FfiFriendTarget { UserId(String), Handle(String), Phone(String) }`（Kotlin sealed class
  `FfiFriendTarget.UserId/Handle/Phone`，Swift `enum FfiFriendTarget` 三 case）。
- 修改 `WxlikeClient.updateProfile(name, avatar, signature, gender, region, phone)`：
  后三参 `Option<String>`（`None`=不改，`Some("")`=清空），前三个既有参数同为 Option。
- 类型增量：`FfiFriend` +`nickname/avatar/signature/gender/region`（**不含 phone**）；
  `FfiProfile` +`gender/region/phone`；新增 `FfiFriendTarget`。
- 同域未改签名：`friends()`、`me()`、`profile(user_id)`、`friend_requests_incoming/outgoing()`、
  `friend_request_accept/decline(req_id)`。

错误码透传：`crates/client/src/lib.rs::expect_json` 非 2xx 时在错误串中保留服务端 body 的
`code`（格式 `"{error} [{code}] ({status})"`，状态码仍在末尾供 FFI `classify` 识别），
FFI `WxlikeError.detail` 可被壳用 `contains("FRIEND_TARGET_NOT_FOUND")` 等匹配；403 归
`Permission`，其余 4xx/429/5xx 归 `Unexpected`。

> 备注：`crates/ffi/generated/` 被 `.gitignore` 忽略，上层统一提交需 `git add -f`；
> 本轮按约束未执行任何 git 写操作。
