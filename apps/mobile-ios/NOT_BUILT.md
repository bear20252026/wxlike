# NOT_BUILT —— 未在本环境验证的事项

本目录在 **Linux 云主机**上从零创建，**没有 macOS / Xcode / Swift 工具链**。
以下事项**均未实际构建或运行**；本壳不声称编译通过、不声称产出 IPA、不提供假截图。
代码按 `crates/ffi/generated/swift/wxlike_ffi.swift`（UniFFI 官方 Swift 后端真实生成物）
与 `crates/ffi/src/**` 的 `#[uniffi::export]` 定义编写；若生成物在 macOS 上重新生成后
签名/命名有差异，以生成物为准并微调。

## 1. 构建与工程（全部未验证）

- [ ] `swift build` / `xcodebuild` 编译：未执行（无 macOS/Xcode）。
- [ ] `xcodegen generate`：`project.yml` 仅通过 Python YAML 语法校验，**未经 XcodeGen 实跑**；
      `optional: true` 的外部源路径（`../../crates/ffi/generated/swift/wxlike_ffi.swift`）
      与 `Frameworks/wxlike_ffi.xcframework` 引用在不同 XcodeGen 版本下的行为需在 macOS 确认。
- [ ] Xcode 打开 `WxlikeMobile.xcodeproj`、target 成员、Info.plist 合并、签名能力。
- [ ] `scripts/build-rust.sh`：未在 macOS 运行；`aarch64-apple-ios` / `aarch64-apple-ios-sim`
      交叉编译与 `libwxlike_ffi.a` 产出需在 macOS + Xcode 复验（脚本已在缺 target/Xcode 时 exit 非 0）。
- [ ] `scripts/make-xcframework.sh`：未运行；`xcodebuild -create-xcframework` 的
      `-headers`（含 `wxlike_ffiFFI.h` + `wxlike_ffiFFI.modulemap`）打包与静态库 slice 合并需复验。
- [ ] 模拟器 slice：脚本只打 arm64-sim（Apple Silicon）；Intel 模拟器需额外
      `x86_64-apple-ios` 并 `lipo -create` 合并 universal 模拟器库（见 `contracts/mobile/ffi-binding.md` §3.2）。
- [ ] 真机运行、调试、签名（Team/Provisioning）、IPA 打包与安装：**完全未做**。
- [ ] 静态库链接：`wxlike_ffi.swift` 中 `import wxlike_ffiFFI` 由 xcframework Headers 的
      modulemap 解析；静态库是否需要额外 `-lc++`/系统库（如 `Security`/`CryptoKit` 已在系统）需链接期确认。

## 2. 运行时行为（未验证）

- [ ] `CoreHandle.open` 在 iOS 沙盒 `Application Support/wxlike-core` 下建 `client.db/client.lock/secrets.tsv`。
- [ ] `WxlikeClient(base:dbPath:)` 在 `Application Support/wxlike-client/wxlike.db` 建库；
      两对象存储分离、无锁冲突（契约要求不得指向同一文件/目录）。
- [ ] `EventSink` 回调线程（Rust `wxlike-sink` 专用线程）→ `CoreGateway` actor →
      `AsyncStream<CoreEvent>` → `@MainActor` `ConnectionStore` 的线程跳转与生命周期
      （`dispose` 后回调停止、流 finish、等待者唤醒）。
- [ ] 短信登录全链路（challenge/verify/resend）与服务端真实回包；`SMS_CHANNEL_NOT_CONFIGURED`
      目前仅按错误文本特征（`SMS_CHANNEL_NOT_CONFIGURED` / `501`+SMS）识别，**该码由服务端返回**，
      未在本环境对真实服务端验证。
- [ ] 二维码登录发起端 create/bind/poll/exchange 的状态词（pending/scanned/approved/rejected/expired）
      以服务端 `state` 透传为准；CoreImage 编码 `bindEndpoint` 的扫码兼容性需真机/另一台设备验证；
      若服务端不返回 `bindEndpoint`，UI 只显示 qrId 原文，**未臆造扫码 URL 载荷**。
- [ ] 会话列表 `WxlikeClient.conversations()` 的 `fromCache`/`unread=-1`/`pending` 展示与分页窗口。
- [ ] 聊天历史分页 `nextBeforeSeq` 方向与去重、下拉/上拉加载、已读 `markRead`。
- [ ] 图片链路：`PhotosPicker`/`PHPicker` 取字节 → SHA-256 → `mediaUploadBegin/Part/Complete`
      → `sendImage(mediaId)` 的真实服务端兼容性；分片大小 `session.partSize`、HEIC 等格式
      **未做归一化转 JPEG**，服务端是否接受 HEIC/原始 mime 需验证。
- [ ] 图片渲染 `mediaBlobGet(mediaId, thumb:true)` 字节解码与 `NSCache` 缓存。
- [ ] 文本/图片发送状态（pending/sent/failed）、`retryOutbox`、`flushOutbox`、`dropOutbox`
      与 Rust outbox 重启恢复；Swift 侧未自建队列。
- [ ] 连接状态条在真实断网/401/重连下的颜色与 `liveInfo` 刷新（5s 周期探测）。

## 3. 已知设计缺口（代码已如实处理，非 bug）

1. **CoreHandle 无 token 注入/登录导出**：登录与鉴权走 `WxlikeClient`；CoreHandle JSON 通道
   当前不带凭据，其 `me.info` 探测可能返回 unauthorized 帧（UI 已注明，不据此判定登录态）。
2. **CoreHandle 图片发送受限**：client-core router `msg.send` 不透传 `media_id`、
   `media.upload.part` 未进 router；图片走 `WxlikeClient.sendImage`。统一到 CoreHandle 需补 FFI。
3. **CoreHandle 无 outbox 状态/重试导出**：outbox UI 走 `WxlikeClient`。
4. **Keychain 未接入 Rust 密钥后端**：`NativeCore::open_with_secrets` 未导出；
   `secrets.tsv` 为文件明文（0600）。`KeychainStore` 仅存 baseURL/deviceId。
5. **事件帧未类型化**：`CoreEvent` 由本壳按 JSON `kind` 解码，Rust 未生成类型化 enum。
6. **ATS 明文 HTTP**：`NSAllowsArbitraryLoads` 仅用于开发/局域网（如 `http://127.0.0.1:8099`），
   生产需 HTTPS 并移除；iOS 无独立网络权限弹窗。
7. **`project.yml` 未声明 AppIcon/启动屏资源**：不伪造图标，Xcode 打开后可自行添加。

## 4. 静态自检边界

已执行（见 README §6）：`bash -n`、`project.yml` YAML 解析、`verify-actions.sh`（9/9 命中 cmd）、
`verify_swift_static.py`（括号/import 启发式/假占位）。
这些**只能发现文本级问题，不能替代 Swift 编译器与 Xcode 链接**；类型签名、可选性、
actor 隔离、UniFFI 生成类型的实际可见性（如 `WxlikeError` 的 public/internal）需在 macOS 编译期确认。
