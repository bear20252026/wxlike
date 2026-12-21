# Wxlike iOS 原生壳（apps/mobile-ios）

从零新建的 **iOS SwiftUI 原生壳**，替代已退役的 Flutter 壳（`apps/mobile`，本目录**一行未改**）。
工程可被 XcodeGen 生成、可在 macOS + Xcode 打开审阅；**本 Linux 环境无 macOS/Xcode，未编译、未产出 IPA**（见 [NOT_BUILT.md](./NOT_BUILT.md)）。

- 部署目标：iOS 16.0+；Bundle ID：`com.wxlike.mobile`；SwiftUI；Swift 5.9。
- FFI：UniFFI 官方 Swift 后端生成物 `crates/ffi/generated/swift/`（`wxlike_ffi.swift` + `wxlike_ffiFFI.h` + `wxlike_ffiFFI.modulemap`，gitignored，由 `crates/ffi/regenerate.sh` 生成）。
- 链接：`wxlike_ffi.xcframework`（`libwxlike_ffi.a` 静态库 + headers/modulemap），由 `scripts/make-xcframework.sh` 打包。

---

## 1. 架构分层（重要，以仓库契约为准）

生成的 `wxlike_ffi` 模块同时导出两个对象，**分工不同、各自持有本地存储**
（见 `contracts/mobile/ffi-binding.md` §6、`contracts/mobile/core-config.md` §5）：

| 对象 | 底层 | 本壳封装 | 职责 |
|---|---|---|---|
| `CoreHandle` | `wxlike-client-native::NativeCore`（client-core `Session` + router + SQLite/锁/密钥文件） | `Core/CoreGateway.swift`（actor + `EventSink` → `AsyncStream<CoreEvent>`） | 通用 `ActionRequest` JSON 通道 `dispatch`、`poll` 兜底、`subscribe` 事件、`cancel/pending/dispose` |
| `WxlikeClient` | `wxlike_client::Executor` + 持久 outbox + 渲染缓存 | `Core/WxlikeClientGateway.swift`（async 包装） | 短信/QR 登录、会话/历史、文本/图片发送、媒体分片/字节、outbox、`liveInfo/connect` |

**`CoreHandle.open(config_json)` 只读 `base_url` 与 `data_dir`（均必填 string），不读 token/account/device，且当前没有 token 注入导出**
（`contracts/mobile/core-config.md` §3、`ffi-binding.md` §7 缺口 2）。因此：

- 登录与鉴权业务**全部走 `WxlikeClient`**（其 `identityLoginVerify`/`qrLoginExchange` 把 token 写入 Rust 本地凭据存储）。
- `CoreGateway` 负责事件订阅与 JSON 通道；连接状态条以 `WxlikeClient.liveInfo()` 的 `LiveState`（signedOut/offline/online）为权威来源，`CoreHandle` 事件帧作为 JSON 通道诊断。
- 两个对象的存储**严格分离**，不得指向同一文件/目录：
  - `CoreHandle`：`Application Support/wxlike-core/`（目录形态：`client.db` + `client.lock` + `secrets.tsv`）。
  - `WxlikeClient`：`Application Support/wxlike-client/wxlike.db`（单文件，outbox + 缓存同库不同表）。

> 本壳不假设 `CoreHandle` 能吃 token；`CoreConfig` 只有 `baseURL`/`dataDir` 两个字段。

### 目录

```
apps/mobile-ios/
├── project.yml                     # XcodeGen 描述（iOS16 / com.wxlike.mobile / SwiftUI）
├── README.md / NOT_BUILT.md
├── scripts/
│   ├── build-rust.sh               # aarch64-apple-ios + aarch64-apple-ios-sim 静态库
│   ├── make-xcframework.sh         # xcodebuild -create-xcframework（缺 xcodebuild 明确失败）
│   ├── verify-actions.sh / verify_actions.py   # dispatch action id ↔ crates/cmd 核对
│   └── verify_swift_static.py       # Swift 括号/import/假占位静态检查
└── WxlikeMobile/
    ├── App.swift / RootView.swift
    ├── Core/
    │   ├── CoreGateway.swift        # CoreHandle concurrency 包装 + EventSink + AsyncStream
    │   ├── CoreModels.swift         # 帧模型 / CoreFailure 映射 / CoreConfig / ActionRequest
    │   ├── ActionCatalog.swift     # dispatch action id 唯一事实源（已核对）
    │   └── WxlikeClientGateway.swift
    ├── Features/
    │   ├── Auth/                   # 短信验证码 + 二维码发起端
    │   ├── Conversations/           # 会话列表（分页/刷新/空态/重试）
    │   ├── Chat/                    # 历史分页/文本/图片/重试/媒体字节
    │   ├── Connection/              # 事件驱动状态条 + 连接页
    │   └── Outbox/                  # Rust 持久 outbox 读取/补发/重试/删除
    ├── Support/                     # KeychainStore / ImagePicking / Hash / EmptyStateView
    └── Resources/Info.plist        # 相册/相机/ATS 真实文案
```

---

## 2. 环境前提（macOS + Xcode）

- macOS 13+、Xcode 15+（iOS 16 SDK）、[XcodeGen](https://github.com/yonaskolb/XcodeGen)（`brew install xcodegen`）。
- Rust 工具链 + iOS targets：
  ```sh
  rustup target add aarch64-apple-ios aarch64-apple-ios-sim
  ```
- 仓库根目录已具备 `crates/ffi`（`crate-type` 含 `staticlib`）。

> Linux 云主机无法执行 `xcodebuild`/`swift build`，本仓库**没有**也不会伪造 `.xcframework`、`.ipa` 或截图。

## 3. 构建与打开顺序（严格按序）

```sh
cd <repo-root>

# 1) 生成 UniFFI Swift 绑定（gitignored，生成物不入库）
bash crates/ffi/regenerate.sh debug        # 或 release

# 2) 交叉编译 iOS 静态库（缺 rustup target / Xcode 会打印缺项并 exit 非 0）
bash apps/mobile-ios/scripts/build-rust.sh release

# 3) 打包 xcframework（缺 xcodebuild 或 .a/.h/modulemap 会明确失败，不建假目录）
bash apps/mobile-ios/scripts/make-xcframework.sh release
#    产物：apps/mobile-ios/Frameworks/wxlike_ffi.xcframework

# 4) 生成 Xcode 工程并打开
cd apps/mobile-ios
xcodegen generate
open WxlikeMobile.xcodeproj
```

Xcode 中：选择 `WxlikeMobile` target → Signing & Capabilities 选择 Team（真机签名未在本环境验证）；
`wxlike_ffi.swift` 已由 `project.yml` 加入 app target 编译，`wxlike_ffiFFI` C 模块由 xcframework 的 Headers（含 `wxlike_ffiFFI.h` + `wxlike_ffiFFI.modulemap`）解析；静态库**不要** Embed（链接进 app 二进制）。

### Xcode 手动接入兜底（若 XcodeGen 对外部 optional 源/xcframework 引用报错）

1. `File → Add Files to WxlikeMobile`：加入 `crates/ffi/generated/swift/wxlike_ffi.swift`（仅 .swift）。
2. 把 `apps/mobile-ios/Frameworks/wxlike_ffi.xcframework` 拖入 **Frameworks, Libraries, and Embedded Content**，静态库选 **Do Not Embed**。
3. Build Settings → `SWIFT_INCLUDE_PATHS` / `HEADER_SEARCH_PATHS` 加入 `$(SRCROOT)/../../crates/ffi/generated/swift`。
4. 若链接报 C++ 符号缺失，再在 `OTHER_LDFLAGS` 加 `-lc++`（Rust 静态库通常不需要）。

---

## 4. 五个 MVP 链路 ↔ 真实 action / 事件

| 链路 | Swift 入口 | 真实 FFI / action |
|---|---|---|
| **登录（短信）** | `AuthViewModel.sendSmsCode/verifySms/resendSms` | `WxlikeClient.identityLoginChallenge` → `identityLoginVerify`（`consentsJson="[]"`、幂等键 UUID）；重发 `identityLoginResend`。服务端 `501 SMS_CHANNEL_NOT_CONFIGURED` 由 `CoreFailure.isSmsChannelNotConfigured` 识别并在 UI 如实展示，不降级为假验证码 |
| **登录（二维码）** | `AuthViewModel.startQrLogin` | `qrLoginCreate` → `qrLoginBind`（PKCE verifier 由 `Hash.pkceVerifier` 生成）→ `qrLoginPoll` 轮询（pending/scanned/approved/rejected/expired，状态词以服务端为准）→ `qrLoginExchange` 返回 `SessionInfo`；二维码图像用 CoreImage 编码服务端 `bindEndpoint`，为空时不臆造扫码载荷 |
| **会话列表** | `ConversationsViewModel` | 主链路 `WxlikeClient.conversations()` → `ConversationList{conversations,fromCache}`（类型化，含 `unread`/`pending`）；下拉刷新、客户端窗口化分页（服务端 `conv.list` 无游标）、空态、错误重试。`CoreHandle` 侧 `conv.list` 已在 `ActionCatalog` 登记并通过核对 |
| **聊天（历史/文本/图片/重试）** | `ChatViewModel` | 历史 `history(conv,beforeSeq,limit)` → `MessagePage{messages,nextBeforeSeq}`；文本 `sendText` → `SendOutcome`；图片：`PhotosPicker`/`PHPicker` 取字节 → `Hash.sha256Hex` → `mediaUploadBegin` → 分片 `mediaUploadPart` → `mediaUploadComplete`（取真实 `media_id`，为空即报错不伪造）→ `sendImage(conv,mediaId,text,idempotencyKey)`；失败 `retryOutbox(taskId)`；图片渲染 `mediaBlobGet(mediaId,thumb:true)` 真实字节；已读 `markRead` |
| **连接状态条** | `ConnectionStore` + `ConnectionStatusBar` | `CoreGateway.events`（`EventSink` 回调在 Rust 专用线程，经 actor `continuation.yield` 转 `AsyncStream<CoreEvent>`，不在回调线程改 `@MainActor` 状态）消费 `result/error/fatal/overflow` 帧；权威状态用 `WxlikeClient.liveInfo()`/`connect()` 的 `LiveState`；未知态为灰色，不造假绿 |
| **本地缓存 / outbox** | `OutboxViewModel` | `WxlikeClient.outboxStatus()` → `OutboxSummary{pending,failed,entries}`；`flushOutbox` / `retryOutbox` / `dropOutbox`。队列与重启恢复由 Rust 持久化 outbox + 补发线程负责，**Swift 不自建队列** |

### 关于图片发送与 `msg.send(media_id)` 的诚实说明

任务描述中的 `media.upload.* → msg.send(media_id)` 在当前 `CoreHandle` JSON 通道上**不能直接成立**：

- `crates/client-core/src/runtime/router.rs` 的 `msg.send` 复合路由只保留 `text/quote_of/idempotency_key`，**不透传 `media_id`**；
- `media.upload.part`（二进制分片）**未登记进 CoreHandle router**，经 `CoreGateway.dispatch` 会得到“未登记的命令”。

因此本壳图片链路使用**真实存在的类型化 FFI** `WxlikeClient.mediaUploadBegin/Part/Complete` + `sendImage(mediaId)`（与已退役 Flutter 壳同一可用面）。`ActionCatalog.swift` 中经 `CoreGateway.dispatch` 发送的 9 个 id 均为 CoreHandle router 已登记动作（见下）。若后续要求图片也走 CoreHandle JSON，需要在 `crates/ffi/src/core_handle.rs` / client-core router 补导出（见 §7）。

---

## 5. dispatch action 核对（静态自检）

`scripts/verify-actions.sh`（`verify_actions.py`）解析 `Core/ActionCatalog.swift` 中经 `CoreGateway.dispatch` 的 id，与 `crates/cmd/data/entries/*.json` 的 `command` 及统一权威源 `contracts/actions/registry.yaml` 的 cmd 面（#685 起由 `tools/codegen/generate.py` 生成 `crates/cmd/src/catalog/generated.rs`）比对：

| action id | entries.json | registry.yaml cmd 面 |
|---|---|---|
| `me.info` | yes | yes |
| `conv.list` | yes | yes |
| `conv.history` | yes | yes |
| `conv.unread` | yes | yes |
| `media.upload.get` | yes | yes |
| `conv.ack` | yes | yes |
| `msg.send` | yes | yes |
| `media.upload.start` | yes | yes |
| `media.upload.complete` | yes | yes |

> 写动作（`conv.ack`/`msg.send`/`media.upload.start`/`media.upload.complete`）由 client-core `Session` 强制要求 `idempotency_key`，builder 统一生成 UUID。

---

## 6. 已执行的静态检查（本 Linux 环境，**不代表编译通过**）

| 检查 | 命令 | 结果 |
|---|---|---|
| Shell 语法 | `bash -n scripts/*.sh` | 3/3 OK |
| XcodeGen YAML | `python3 -c "import yaml; yaml.safe_load(open('project.yml'))"` | OK，target `WxlikeMobile`，bundle `com.wxlike.mobile` |
| action 核对 | `bash scripts/verify-actions.sh` | 9/9 命中（cmd entries 51、catalog 51） |
| Swift 静态 | `python3 scripts/verify_swift_static.py` | 24 个 .swift：括号配平、模块 import 启发式、无假成功 `fatalError`/mock 占位 |

未执行（无 macOS/Xcode）：`swift build`、`xcodegen generate`、`xcodebuild`、Xcode 打开、模拟器/真机运行、签名、IPA 打包。详见 [NOT_BUILT.md](./NOT_BUILT.md)。

---

## 7. 待补 FFI / 收敛项（本轮不改 `crates/**`，仅点名）

1. **CoreHandle token 注入 / 登录导出缺失**：`NativeCore::set_token` 存在但未经 `CoreHandle` 导出；当前 CoreHandle 通道不携带凭据。若要让 CoreHandle 直接承载鉴权动作，需在 `crates/ffi/src/core_handle.rs` 补 token 方法并重新生成绑定。
2. **CoreHandle 图片消息能力缺失**：client-core router `msg.send` 不透传 `media_id`，且 `media.upload.part` 未进 router；图片目前走 `WxlikeClient.sendImage`。若要统一到 CoreHandle，需补 router 字段透传与二进制分片通道。
3. **CoreHandle outbox 状态/重试导出缺失**：`CoreHandle` 仅有 `pending()`（队列积压计数），无 outbox 状态/重试/删除；当前 outbox UI 走 `WxlikeClient.outboxStatus/retryOutbox/dropOutbox`。
4. **iOS Keychain 密钥后端未接入**：`NativeCore::open_with_secrets` 装配入口尚未经 FFI 暴露，`secrets.tsv` 为文件明文（Unix 0600）；本壳 `KeychainStore` 仅存服务端 URL 与 deviceId，不重复存 token。
5. **事件帧未类型化**：CoreHandle 事件为 JSON 字符串（`kind` 判别），未生成 `CoreEvent` enum；本壳在 `CoreModels.swift` 自行解码。

---

## 8. 安全与合规备注

- `Info.plist` 含真实用途文案：`NSPhotoLibraryUsageDescription`（相册选图）、`NSCameraUsageDescription`（相机拍照）；iOS 无独立网络权限弹窗，`NSAppTransportSecurity` 仅为开发/局域网明文 HTTP（`NSAllowsArbitraryLoads`），**生产必须改 HTTPS 并移除该开关**。
- 不写 Dart、不修改 `apps/mobile/**`、不 commit/push/reset；所有写操作仅限 `apps/mobile-ios/**`。
