# WxLike Android 原生壳（apps/mobile-android）

ADR-29 D1 的 **Android Kotlin 原生壳**，替代已退役的 Flutter 壳 `apps/mobile`
（`apps/mobile` 是只读参考壳，本工程**不修改其中任何文件**，也不写 Dart）。

本工程是**真实可审的 Gradle 工程 + Kotlin 源码**，直接消费 `crates/ffi` 生成的
UniFFI Kotlin 绑定与 `libwxlike_ffi.so`。**本轮在 Linux 云主机上无 JDK17 / Android
SDK / NDK / kotlinc / gradle，从未执行 Kotlin 编译或打 APK，因此不声称 APK 已产出、
不声称构建通过**；只做了源码静态一致性检查（见文末）。

---

## 1. 环境前提（在装有 Android 工具链的机器上构建）

| 依赖 | 版本/说明 |
|---|---|
| JDK | 17（AGP 8.7.3 要求） |
| Android SDK | compileSdk/targetSdk = **35**，minSdk = **26**；需 platform-35、build-tools |
| Android NDK | 与 `scripts/build-rust.sh` 配合（`ANDROID_NDK_HOME` 或 `$ANDROID_HOME/ndk/<ver>`） |
| Rust 工具链 | `rustup` + 三个 target：`aarch64-linux-android`、`armv7-linux-androideabi`、`x86_64-linux-android` |
| cargo-ndk | `cargo install cargo-ndk` |
| Gradle | 8.11.1（wrapper 配置已写，但**未提交 wrapper jar 二进制**，首次需补齐，见下） |

`ANDROID_HOME` / `ANDROID_SDK_ROOT` 指向 SDK 根目录；`local.properties`（机器相关，已 gitignore）
可写 `sdk.dir=/path/to/Android/Sdk`。

---

## 2. 生成顺序（绑定 → .so → APK，顺序不能反）

在**仓库根** `wxlike-audit/` 下执行：

```bash
# 1) 生成 UniFFI Kotlin 绑定到 crates/ffi/generated/kotlin/（gitignored）。
#    regenerate.sh 内部会先 cargo build -p wxlike-ffi --features bindgen 再跑 bindgen，
#    所以单独的 cargo build 是可选的（手动分步时才需要）。
bash crates/ffi/regenerate.sh debug
#    等价手动分步：
#      cargo build -p wxlike-ffi --features bindgen
#      bash crates/ffi/regenerate.sh debug

# 2) 交叉编译 libwxlike_ffi.so 并拷进 app/src/main/jniLibs/<abi>/。
#    编进手机的 .so **不带 --features bindgen**（bindgen 只在主机生成绑定时需要）。
apps/mobile-android/scripts/build-rust.sh release   # 或 debug

# 3) 首次补齐 Gradle wrapper（仓库未提交 gradle-wrapper.jar）：
cd apps/mobile-android
gradle wrapper --gradle-version 8.11.1 --distribution-type bin
#    之后用 ./gradlew，无需本机全局 gradle。

# 4) 构建 APK（需 JDK17 + Android SDK；绑定缺失时 preBuild 的 checkFfiBindings 会明确报错）。
./gradlew assembleDebug
```

`scripts/build-rust.sh` 在缺 `cargo`/`cargo-ndk`/SDK/NDK/rust target 时会**逐项打印缺项并 exit 非 0**，
绝不在缺工具链时伪造 `.so` 或 APK；拷贝后还会校验产物非空。支持 ABI：
`arm64-v8a`、`armeabi-v7a`、`x86_64`（与 `app/build.gradle.kts` 的 `abiFilters` 对齐）。

> 运行时原生库加载：生成绑定通过 JNA `Native.register(..., "wxlike_ffi")` 按名加载
> `libwxlike_ffi.so`（见生成文件 `IntegrityCheckingUniffiLib`），JNA 依赖
> `net.java.dev.jna:jna:5.14.0@aar` 已在 `app/build.gradle.kts` 声明。无需在
> `Application.onCreate` 里预先 `System.loadLibrary`（预加载会在缺 .so 时直接崩溃，
> 本工程改为在 `AppContainer` 异步打开 core，失败落到可读的错误屏）。

---

## 3. 双层架构：WxlikeClient 与 CoreHandle 的分工（重要）

FFI 收口后，`CoreHandle.open(config_json)` **只读两个字段**：`base_url`（必填）与
`data_dir`（必填）；它**不读** account/device_id/token/log_level/timeout，也**没有 token 注入导出**。
因此本壳采用两个独立对象（契约 `contracts/mobile/ffi-binding.md` §6、`contracts/mobile/core-config.md`）：

| 层 | Kotlin 封装 | 职责 | 存储 |
|---|---|---|---|
| **动作层（必需）** | `core/WxlikeCore.kt` → `WxlikeClient`（34 个类型化方法） | 登录（短信/QR/账号）、会话与消息读、发送、媒体分片上传/下载、持久 outbox、`liveInfo` 连接态、推送 token | **单文件 SQLite**：`context.filesDir/wxlike-client.db`（outbox+缓存同库不同表） |
| **事件/通用通道层（可选）** | `core/CoreGateway.kt` → `CoreHandle` | 通用 `dispatch(requestJson)` ActionRequest 通道、`subscribe(EventSink)` 事件流、`poll/cancel/pending/dispose`、帧派生连接态 | **目录形态**：`context.filesDir/wxlike-core/`（内含 `client.db`/`client.lock`/`secrets.tsv`） |

两者是**独立对象、各自存储，不得指向同一文件/目录**；都放在 `context.filesDir`
（私有、不被系统清理），**不放 cacheDir**。`AppContainer` 先开必需的 `WxlikeClient`，
再 best-effort 开 `CoreHandle`（后者失败不阻断动作层，连接态回退到 `WxlikeClient.liveInfo`）。

### 线程模型（EventSink 回调不在工作线程）

- `EventSink.onEvent(eventJson)` 运行在 Rust 专用 `wxlike-sink` 线程（非 worker、非主线程）；
- 回调内**只**把原始帧字符串 `rawFrames.trySend(...)` 进有界 `Channel`，不解析 JSON、不写 State；
- `CoreGateway` 的 `scope(Dispatchers.IO)` 收集器解析帧（`FrameDecoder`）、路由等待者、
  写 `frameConnection` StateFlow；UI 用 `collectAsStateWithLifecycle` 在主线程观察。
- 不在回调里直接切主线程写 Compose State。

### 错误映射

`WxlikeException` 七子类（Network/Unauthorized/Permission/Unexpected/Invalid/Disposed/NotImplemented）
与 error 帧的规范 DomainError 统一映射为 `core/CoreFailure`（Unauthorized/Offline/Permission/
Conflict/NotImplemented/Invalid/Disposed/Timeout/Unexpected），**不吞成成功**；
`SendOutcome.state=Pending/Failed` 也原样展示，不伪造已发送。

---

## 4. 目录与模块

```
apps/mobile-android/
├── settings.gradle.kts / build.gradle.kts / gradle.properties
├── gradle/wrapper/gradle-wrapper.properties   # 仅 distribution 配置，无 jar 二进制
├── app/
│   ├── build.gradle.kts                       # namespace com.wxlike.mobile, min26/target35, Compose BOM, JNA
│   ├── proguard-rules.pro
│   └── src/main/
│       ├── AndroidManifest.xml                # 仅 INTERNET + ACCESS_NETWORK_STATE；无 CAMERA/存储权限
│       ├── jniLibs/                           # build-rust.sh 产物落点（空，仅 .gitkeep）
│       ├── res/                               # 最小主题/图标/字符串
│       └── java/com/wxlike/mobile/
│           ├── WxlikeApp.kt / MainActivity.kt
│           ├── core/        CoreFailure / CoreEvent(FrameDecoder) / CoreGateway / WxlikeCore /
│           │                CoreModels(ConnectionState) / ActionIds(CoreActions+CoreCapabilities)
│           ├── data/        CoreRepository / ServerConfig / ImageHasher
│           ├── di/          AppContainer（双开 + CoreState）
│           └── ui/          AppNav / theme / login / conversations / chat / components
├── scripts/
│   ├── build-rust.sh                          # cargo-ndk 三 ABI 交叉编译 + 拷贝校验
│   └── check-static.py                        # action id / client 方法 / 括号 import 自检
└── docs/action-id-check.md                   # check-static.py 生成的核对表
```

---

## 5. 五条 MVP 链路接到的真实 action / 事件

> 说明：MVP 动作走 **WxlikeClient 类型化方法**（FFI 层直接发真实 HTTP、读写 Rust SQLite）；
> `CoreHandle.dispatch` 通用 JSON 通道保留的 action 常量仅用于核对与诊断，MVP UI 未经它发业务请求
> （identity/qr/outbox/live/media.blob 不在 cmd CATALOG，dispatch 不可达，见 §7）。

### 5.1 登录（短信 + QR + 账号密码）
- 短信：`WxlikeCore.identityLoginChallenge(phone,purpose,deviceId,defaultCc)` →
  `FfiSmsChallenge`；`identityLoginVerify(challengeId,code,consentsJson,idempotencyKey)` → `SessionInfo`；
  `identityLoginResend(...)`。**不生成假验证码**：服务端未配置 SMS 供应商时，Rust 适配器
  fail-closed 返回真实错误——稳定码 `not_implemented`、HTTP 501、文案“短信通道未配置/未接入短信通道”
  （`crates/features/identity/src/sms_channel.rs`）。注意：任务简报里的字面量
  `SMS_CHANNEL_NOT_CONFIGURED` 在 HEAD **不存在**，代码不引用它。
- QR（发起端）：`qrLoginCreate(deviceId,platform,label)` → `FfiQrTicket`（本地生成 PKCE verifier，
  base64url）；`qrLoginPoll(qrId,verifier)` → `FfiQrPoll.state`；`qrLoginExchange(qrId,verifier,...)`
  → `FfiQrExchangeResult.session`。扫码/绑定/批准/拒绝（另一台已登录设备）也已封装：
  `qrLoginScan/qrLoginBind/qrLoginApprove/qrLoginReject`。本壳**不内置二维码位图编码器**，
  展示真实票号/轮询状态，不伪造二维码图片。
- 账号密码（备用）：`login(name,password)` / `register(...)`。
- 登录成功后由 `liveInfo()`/`connect()` 刷新权威连接态；凭据由 Rust 持久化，Kotlin 不持有 token。

### 5.2 会话列表（真实分页/下拉刷新/空态/错误重试）
- `conversations()` → `ConversationList(conversations: List<ConversationRow>, fromCache)`；
  下拉刷新重新拉取；`fromCache=true` 时显示“本地缓存（离线兜底）”条。
- 行字段 `ConversationRow(conv,kind,title,members,unread,pending)`；`unread=-1` 显示“未读未知”，
  **不显示 0**（0 是“已读完”的假绿）。
- 空态 / 错误重试 / 加载更多均在 `ConversationListScreen`。
- **分页口径（诚实）**：`WxlikeClient.conversations()` 当前无 cursor/页码参数，一次返回整页列表；
  UI 的“加载更多”是对已返回列表的**本地窗口切片**（`visibleCount`），不是服务端游标分页。
  服务端游标分页需 FFI 增补参数（见 §8 缺口）。

### 5.3 聊天（历史分页 / 文本 / 图片 / 状态 / 重试 / 图片渲染）
- 历史：`history(conv,beforeSeq,limit)` → `MessagePage(messages,fromCache,nextBeforeSeq)`；
  `beforeSeq=0` 取最新，`nextBeforeSeq=-1` 表示无更多；反向 LazyColumn 滚到顶部触发上翻页。
- 文本发送：`sendText(conv,text)` → `SendOutcome(taskId,state,msgId,error)`；
  `state=PENDING/FAILED` 时在气泡上显示“待发送/失败原因”，**不假装已送达**；`SENT` 后重拉历史取权威行。
- 图片发送（常量内存分块，`data/ImageHasher.kt`）：
  `PickVisualMedia` 取 `content://` → `ContentResolver` 流式读 + 整文件 SHA-256（64KiB 缓冲）→
  `mediaUploadBegin(purpose,name,size,mime,digest)` 取 `FfiMediaUploadSession.partSize` →
  按 `partSize` 分块 `mediaUploadPart(uploadId,offset,bytes,chunkSha)`（片内 SHA-256，循环读满短读）→
  `mediaUploadComplete(uploadId,digest)` 取 `FfiMediaUploadResult.mediaId`（**空 mediaId 直接报错，
  不拿 upload_id 冒充**）→ `sendImage(conv,mediaId,text,idempotencyKey)` 并入同一条持久 outbox。
- 图片渲染：`mediaBlobGet(mediaId,thumb)` → `FfiMediaBlob.bytes`，`BitmapFactory.decodeByteArray`
  解码显示；加载中/失败有真实占位，不塞占位假图。
- 失败重试：`retryOutbox(taskId)` → `OutboxSummary`；发送中/失败/重试状态来自 `SendOutcome`/`OutboxState`。

### 5.4 连接状态条（真实事件，非定时器假装）
- 权威态：`liveInfo()`/`connect()` → `LiveInfo.state: LiveState`（`SIGNED_OUT/OFFLINE/ONLINE`），
  `ConnectionStatusBar` 合并 `WxlikeCore.liveState` 与 `CoreGateway.frameConnection`。
- 事件态：`CoreGateway.subscribe(EventSink)` 接收 `kind=result/error/fatal/overflow` 帧，
  `FrameDecoder` 解码后由 result/error/fatal 派生 Online/Offline/Unauthorized（`CoreGateway.route`）。
- **不使用定时器轮询假装在线**。已知限制：`LiveState` 枚举无显式 `RECONNECTING`，
  “重连中”目前仅由 CoreHandle 通用通道在请求在途且帧为离线时派生；MVP 动作走 WxlikeClient，
  故该态在当前 FFI 面无权威来源（见 §8）。

### 5.5 本地缓存 / outbox（读 core 持久队列，不造第二套队列）
- `outboxStatus()` → `OutboxSummary(pending,failed,entries)`；`flushOutbox()` → `FlushReport(sent,retrying,failed)`；
  `retryOutbox(taskId)`、`dropOutbox(taskId)`；`OutboxEntry(taskId,conv,kind,text,state,attempts,nextRetryAt,lastError)`。
- 真相在 WxlikeClient 的 Rust SQLite（`filesDir/wxlike-client.db`），**重启后由 Rust 恢复**，
  Kotlin 只展示与操作；`OutboxPanel` 提供刷新/立即补发/单条重试/丢弃。
- `CoreGateway.pending()` 是 CoreHandle **FFI 工作线程队列长度**（诊断角标），**不是**持久 outbox 条数，
  UI 文案已区分二者。CoreHandle 的 `data_dir`（`filesDir/wxlike-core/`）是另一套独立存储。

---

## 6. Gradle 任务与静态自检

```bash
# 静态一致性检查（无需 Android SDK/NDK，本机已跑通）：
python3 scripts/check-static.py     # 生成 docs/action-id-check.md，硬错误时 exit 1
bash -n scripts/build-rust.sh       # shell 语法检查
```

`check-static.py` 做三件事：
1. 抽取 Kotlin 中出现的点分 action id，与 `crates/cmd/src/catalog/**/*.rs` 的 `spec(...)` 逐一核对，
   并标注是否在 `crates/client-core/src/runtime/router.rs` 可路由；
2. 核对 `WxlikeCore` 调用的每个 `client.<method>` 都存在于生成绑定；
3. 剥离字符串/注释后检查每个 `.kt` 的 `()[]{}` 平衡与 import 行格式。

最近一次结果（详见 `docs/action-id-check.md`）：

- CoreHandle 通道 action 常量全部在 cmd CATALOG 登记：`conv.list`、`conv.history`、`conv.ack`、
  `conv.unread`、`msg.send`、`me.info`、`media.upload.start`、`media.upload.complete`、
  `media.upload.get`、`media.upload.part`。其中 **`media.upload.part` 仅 cmd 声明、client-core router 未路由**
  （CoreHandle dispatch 通道不可达；WxlikeClient 的 `mediaUploadPart` 走真实
  `PUT /api/v1/uploads/{id}/chunks?offset=`，不受此限）。
- `WxlikeCore` 调用的 34 个 WxlikeClient 方法全部存在于生成绑定。
- 所有 `.kt` 括号平衡、import 格式正常。

> 静态检查**不等于编译通过**：未做 Kotlin 类型解析、AGP 构建、资源链接与 APK 打包。

---

## 7. CoreHandle 通用通道的能力边界（为何 MVP 主要走 WxlikeClient）

`CoreHandle.dispatch` → `NativeCore.dispatch` → `Session.dispatch`，先过 `catalog_spec`，
只接受 `crates/cmd` CATALOG 登记的 action。下列能力**不在 CATALOG / 无 CoreHandle 导出**，
因此不能走通用 dispatch（`core/ActionIds.kt` 的 `CoreCapabilities` 记录了缺口）：

- 短信/QR 登录、持久 outbox 查询/重试/删除、`liveInfo` 连接态、`media.blob.get` 字节回读；
- `media.upload.part` 的二进制分片通道在 client-core router 未路由；
- `msg.send` 的 client-core router body 白名单仅 `text/quote_of/idempotency_key`，
  `media_id` 会被丢弃（图片消息因此改走 WxlikeClient.sendImage 的完整 body）；
- CoreHandle.open 无 token 注入（登录态由 WxlikeClient 内部凭据存储管理）。

这些能力在 **WxlikeClient 类型化层均有真实方法覆盖**（见 §5），所以 UI 不会对它们抛
`NotImplemented`；`CoreCapabilities` 仅表示“若未来要让它们也走 CoreHandle 通用 JSON 通道，
需要在 `crates/ffi` / client-core router 补什么”。本轮约束不改 `crates/**`。

---

## 8. 当前环境（Linux 云主机，无 SDK/NDK）可做 / 不可做

**已做（本机可验证）**
- 完整 Gradle 工程骨架与全部 Kotlin 源码、资源、清单、混淆规则；
- `scripts/build-rust.sh`（缺工具链即非零退出，逻辑经 `bash -n`）；
- `scripts/check-static.py`（action id / client 方法 / 括号 import，已跑通，exit 0）；
- 对照 `crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt`（5016 行）逐一核对
  WxlikeClient 方法签名与 22 个 data class / 2 enum 字段名。

**未做（本机缺 JDK17/Android SDK/NDK/kotlinc/gradle，禁止声称通过）**
- `./gradlew assembleDebug` 编译、资源链接、APK 打包与签名；
- `cargo-ndk` 交叉编译与 `.so` 产出（脚本只做了静态编写与 `bash -n`）；
- 真机/模拟器运行、JNA 加载 `.so`、网络与登录联调、图片上传/回读、QR 轮询兑换、outbox 重启恢复。

### 已知缺口 / 待真机与服务端对齐（未验证清单）
1. **Kotlin 编译未验证**：无 kotlinc/AGP，可能存在未被静态脚本覆盖的类型/解析问题，需在 JDK17+SDK35 机器首编。
2. **会话列表无服务端游标分页**：`WxlikeClient.conversations()` 无分页参数，当前为本地窗口切片。
3. **连接态无显式 RECONNECTING**：`LiveState` 仅 SIGNED_OUT/OFFLINE/ONLINE；“重连中”靠 CoreHandle 帧派生，MVP 动作路径下不主动置位。
4. **QR 二维码位图未编码**：仅展示票号/状态；若需扫码图形需引入 ZXing 等编码器（本轮未加依赖）。
5. **PKCE verifier 与服务端对齐未联调**：本地生成 32 字节 base64url verifier，需与 `qrLoginCreate` 的 `verifier_required`/bind 流程在真实服务端验证。
6. **图片上传 ingress 未联调**：分片 offset 顺序、`partSize` 收敛、片摘要算法、`mediaUploadComplete` 回包 `media_id` 字段需真实服务端验证；`media.upload.part` 在 CoreHandle 通道未路由（WxlikeClient 走独立 HTTP）。
7. **短信通道**：服务端未配置供应商时为真实 501/`not_implemented`，UI 原样展示；配置供应商后的投递/限流/重发倒计时需联调。
8. **release 混淆**：`proguard-rules.pro` 已 keep uniffi/JNA/core 层，但未实际跑 R8 验证；`isMinifyEnabled=true` 的 release 未构建。
9. **cleartext 流量**：`usesCleartextTraffic=true` 仅开发期 http 局域网/模拟器，正式发布必须改 https 并移除。
10. **wrapper jar 未提交**：首次需 `gradle wrapper` 补齐（见 §2），仓库不伪造二进制。

---

## 9. 硬约束遵守

- 只在 `apps/mobile-android/**` 内新建/修改；**未改 `apps/mobile`（Flutter 退役壳）一行**，未改 `crates/**`。
- 不写 Dart；不 commit / push / reset；不覆盖他人改动。
- 不塞 mock 数据、不造假成功分支：无 core/绑定/`.so` 时 UI 落到错误屏或真实错误，不生成假验证码/假 media_id/假二维码。
- 不做 PG/生产部署；**未产出 APK**，未声称构建通过。
- 只调用 `crates/cmd` CATALOG 与 `CoreHandle`/`WxlikeClient` 中真实存在的 action/方法；缺失导出在 §7/§8 显式点名。
