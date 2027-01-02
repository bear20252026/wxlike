# 原生移动端验收映射（旧 `docs/mobile-acceptance.md` → Kotlin/Swift 壳）

> 盘点日期：2026-12-07。旧 `docs/mobile-acceptance.md` 是**已退役 Flutter 壳**（ADR-29 D1）的真机清单
> （B1–B5、§0–§10），其 `flutter test`/`flutter build apk` 流程当前不可执行。本文件把每条旧验收项
> **映射到原生两壳的页面/模块与证据命令**，并如实标注状态。
>
> **证据分级**
> - `static-present`：本轮通过读代码/grep 确认该模块/路径存在（仅静态存在，不等于编译/运行通过）。
> - `command-pass`：本轮在本 Linux 环境真实执行并返回 0（仅限跨平台的 Rust/绑定/静态校验）。
> - `unverified(reason)`：需要 Android/iOS 工具链、真机/模拟器、签名、服务端或外部凭据，本轮无法验证。
>
> 旧清单的打勾规则仍然有效：**每条必须写"实际看到什么"，空着=没过；禁止把没跑过的东西记成绿。**
> 本映射不替代真机验收；`verify-bindings` 的静态 PASS 不等于 B1–B5 验收通过。

## 0. 本轮已真实执行的命令（可复核）

| 命令 | 结果 | 说明 |
|---|---|---|
| `export PATH="$HOME/.cargo/bin:$PATH" && node scripts/mobile/verify-bindings.mjs` | **RC=0**（command-pass） | 先 `cargo build -p wxlike-ffi --features bindgen` + `crates/ffi/regenerate.sh debug`，再交叉校验；43 壳文件、527 个 `crates/cmd` 命令、10 个派发 action、58 个 FFI 类型、101 个 FFI 方法全部命中 |
| `node scripts/mobile/verify-bindings.mjs --check-exports` | **RC=0** | 24 项（12 符号 × Kotlin/Swift）Round2 导出普查：`set_token/clear_token/open_with_secrets/outbox_*/media_upload_part/OutboxSummary` 等均在生成绑定 |
| `node scripts/mobile/verify-bindings.mjs --self-test` | **RC=0** | 7 项合成夹具断言（无壳目录 exit 3、良好夹具 pass、未知 action/缺失方法/缺失类型、未标注接收者新方法经 KNOWN 兜底检出） |
| `node scripts/mobile/verify-bindings.mjs --skip-build` | **RC=0** | 绑定已生成时的静态复跑 |
| `bash scripts/mobile/build-android-so.sh --preflight` | exit 0（输出 `so_ready=0`） | 本机缺 cargo-ndk/NDK/target，如实报告缺失；`--preflight` 恒 0 供 CI 解析 |
| `python3 ci/jobs/compose.py --check`、`python3 ci/jobs/audit/check_pins.py --pins-only`、`python3 ci/jobs/audit/check_pins.py` | 0 违规 | 新片段合成与策略检查通过 |
| `python3 -m unittest ci.jobs.tests.test_docs_truth ci.jobs.tests.test_ci.Adr28AsyncDbGuardTest`（本轮定向；环境无 pytest，按 unittest 入口） | 17 项全 OK：`test_docs_truth` 8 项（含 `test_ai_command_surface_counts_match_code`）绿；Adr28 守卫 9 项绿（`server/src/identity_mount.rs` 已由并行工作修改修复，非本轮改动） | 文档计数与 ADR-28 守卫通过；`test_mobile_support` 本轮未复跑（未改 CI/台账） |

> 本轮**未**执行：`cargo test -p wxlike-ffi`（契约文档 `contracts/mobile/ffi-binding.md` §8 Round2 记录 **56 passed**（lib 21 + client 16 + core_handle 7 + event_sink 5 + round2_gaps 7），属并行代理的验证记录，本轮未复跑）、`gradlew`、`xcodebuild`、任何真机命令。

## 1. 旧清单 §0「本机已经验过什么」映射

| 旧条目（Flutter 时代） | 原生对应 / 代码路径 | 证据命令 | 状态 |
|---|---|---|---|
| B1 `cargo test -p wxlike-ffi` | 共享 Rust core（`crates/ffi`，两壳共同依赖） | `cargo test -p wxlike-ffi` | `unverified(本轮未复跑)`；契约文档 §8 记录 49 passed |
| B1 `regenerate.sh` 生成 Kotlin/Swift 绑定 | `crates/ffi/generated/kotlin/.../wxlike_ffi.kt`、`crates/ffi/generated/swift/*` | `bash crates/ffi/regenerate.sh debug` | **command-pass**（本轮由 verify 完整跑通，产物 gitignored） |
| B1/B3 `flutter test` 跨界冒烟 | 无 Flutter 测试；原生侧对应 `crates/ffi/tests/core_handle.rs`、`event_sink.rs`（并行代理新增，只读） | `cargo test -p wxlike-ffi` | `unverified(本轮未复跑)`；壳自身无测试目录（见 known-gaps G4） |
| B2 `dart analyze` | Kotlin/Swift 编译期检查 | `./gradlew assembleDebug` / `xcodebuild build` | `unverified(无 SDK/NDK/Xcode)` |
| B1b `apps/mobile/tool/build-rust.sh` 出 `.so` | `scripts/mobile/build-android-so.sh`（三 ABI → `target/mobile-native/android/jniLibs`） | `bash scripts/mobile/build-android-so.sh` | `unverified(本机缺 NDK/cargo-ndk)`；preflight 已验证缺失分类 |
| B2 `flutter build apk --release/debug` | Android 壳 `apps/mobile-android`（Compose，`app/build.gradle.kts`） | `cd apps/mobile-android && ./gradlew assembleDebug` | `unverified(无 gradlew wrapper + SDK)`；manifest 为 not-built |
| B1 Kotlin 编译补验（手拼 kotlinc） | 现由 Gradle/AGP 统一编译，绑定作为 `java.srcDirs` 接入 | `./gradlew :app:compileDebugKotlin` | `unverified(无 Android SDK/Gradle)` |
| B4 推送（FCM） | Android 无 FCM 依赖/调用；iOS 无 APNs（见 §6） | — | `unverified(未接入)` |
| 旧 §0.5 MI 8 真机实测（登录/在线/会话/发消息/离线入队/重试） | 原生壳对应页面见 §2–§5；**无任何原生真机记录** | `adb install` / `xcodebuild` 真机 | `unverified(无设备/签名)` |

## 2. 旧 §1「起环境」与三屏（B2）映射

旧 §1 要求：服务端 8099、手机连局域网 IP、Rust→绑定→`.so`→APK、登录成功、会话列表、进聊天发消息。

| 旧验收点 | Android 模块 / 路径 | iOS 模块 / 路径 | 可执行证据 | 状态 |
|---|---|---|---|---|
| 核心启动/加载/错误重试 | `di/AppContainer.kt`（`CoreState.Loading/Failed/Ready`、`openCore`）、`ui/AppNav.kt`（`AppRoot`/`CoreErrorScreen`） | `App.swift`、`RootView.swift`（`AppState.bootstrap`、`BootstrapErrorView`） | 启动需先有绑定+`.so`/xcframework；`verify-bindings` 仅静态 | `static-present`；运行 `unverified(无工具链/设备)` |
| 登录屏（账号/密码、服务器地址） | `ui/login/LoginScreen.kt`、`data/ServerConfig.kt`、`data/CoreRepository.kt` | `Features/Auth/AuthView.swift`、`AuthViewModel.swift` | 登录走 `WxlikeClient.login`（`core/WxlikeCore.kt`、`Core/WxlikeClientGateway.swift`） | `static-present`；`unverified(未编译/联网)` |
| 短信登录（旧清单未细化，原生新增） | `ui/login/LoginScreen.kt`（501 提示） | `Features/Auth/SmsLoginView.swift`、`AuthViewModel.swift`（`identityLoginChallenge/Verify/Resend`） | 服务端未配置时返回 `501 SMS_CHANNEL_NOT_CONFIGURED`，壳如实展示 | `static-present`；`unverified(服务端短信通道未配置)`（known-gaps G10） |
| 扫码登录（原生新增） | `data/CoreRepository.kt`/`core/WxlikeCore.kt`（`qrLogin*`）、`ui/login/LoginScreen.kt` | `Features/Auth/QrLoginView.swift`、`AuthViewModel.swift`（`qrLoginCreate/Bind/Poll/Exchange`） | 类型化 FFI 方法已在生成绑定中（verify 方法维度 PASS） | `static-present`；`unverified(未真机联调)` |
| 会话列表 | `ui/conversations/ConversationListScreen.kt`、`data/CoreRepository.kt` | `Features/Conversations/ConversationsView.swift`、`ConversationsViewModel.swift` | `WxlikeClient.conversations()` / `CoreHandle.dispatch("conv.list")` | `static-present`；`unverified(无设备/服务端)` |
| 聊天屏（消息气泡/发送/历史） | `ui/chat/ChatScreen.kt`、`core/CoreGateway.kt`（dispatch/poll/subscribe） | `Features/Chat/ChatView.swift`、`ChatViewModel.swift`、`MessageBubbleView.swift` | `dispatch("msg.send"/"conv.history")`、`WxlikeClient.sendText` | `static-present`；`unverified(无设备/服务端)` |
| 导航骨架 | `ui/AppNav.kt`（Login→Conversations→Chat） | `RootView.swift`（`MainTabView`：会话/发件箱/连接） | — | `static-present`；`unverified(未编译)` |

## 3. 旧 §2「双机收发」2.1–2.5 映射

| 编号 | 旧期望 | 原生代码路径 | 证据命令 | 状态 |
|---|---|---|---|---|
| 2.1 | A 发文本，B 未读 +1 | Android `ChatScreen.kt`/`CoreRepository.kt`（`msg.send`、`conv.unread`）；iOS `ChatViewModel.swift`/`ConversationsViewModel.swift` | 真机双机 + 服务端；静态见 `verify-bindings` action 维度（`msg.send`/`conv.unread` 在 `crates/cmd`） | `unverified(无真机/双机)` |
| 2.2 | 消息按 seq 升序、左右气泡 | Android `ChatScreen.kt`（气泡渲染）；iOS `MessageBubbleView.swift`/`ChatView.swift` | 真机截图/录屏 | `unverified` |
| 2.3 | B 已读，A 侧已读、未读归 0 | `conv.ack`（Android `ActionIds.kt`、iOS `ActionCatalog.swift`）→ `WxlikeClient.markRead` | `verify-bindings` 静态确认 action/方法存在 | `static-present`；运行 `unverified` |
| 2.4 | 连发 10 条不丢/不重/不乱 | `CoreGateway` 请求帧 + `WxlikeClient.sendText`；outbox 落盘 | 真机压测 | `unverified` |
| 2.5 | 快速点两次只发一条（幂等键） | `WxlikeClient.sendText(...,idempotencyKey)`（`core/WxlikeCore.kt`、`WxlikeClientGateway.swift`） | 真机重复点击 + 服务端去重 | `unverified`（幂等在 Rust/服务端，壳仅传键） |

## 4. 旧 §3「切网 WiFi↔4G」3.1–3.4 映射

| 编号 | 旧期望 | 原生代码路径 | 状态 |
|---|---|---|---|
| 3.1 | 切网后列表仍在，顶栏离线→在线 | Android `ui/components/ConnectionStatusBar.kt`、`CoreGateway.frameConnection`；iOS `Features/Connection/ConnectionStatusBar.swift`、`ConnectionStore.swift` | `static-present`；`unverified(无真机切网)` |
| 3.2 | 输入中切网内容不丢、下次发送成功 | Android `ChatScreen.kt`（Compose 状态）；iOS `ChatView.swift`/`ChatViewModel.swift` | `unverified` |
| 3.3 | 切网瞬间发送标"待发送"，不弹成功 | Android `ui/components/OutboxPanel.kt`、`CoreRepository.kt`（outbox）；iOS `Features/Outbox/OutboxView.swift`/`OutboxViewModel.swift` | `static-present`；`unverified` |
| 3.4 | 恢复后 ≤35s 自动补发或进会话立即发 | Android `OutboxPanel.kt`（`flushOutbox`/`retryOutbox`）；iOS `OutboxViewModel.swift`（`flushOutbox`/`retryOutbox`）、`ConnectionStore.reconnect` | `unverified`：自动补发触发源（网络变化→泵）在新壳未证实，旧 Flutter 验收 §0.5 缺陷 3 同类风险仍在（known-gaps G15） |

## 5. 旧 §4「后台与保活」4.1–4.4 映射

| 编号 | 旧期望 | 原生现状 | 状态 |
|---|---|---|---|
| 4.1 | 后台 30 分钟对方发 3 条，回前台都在且顺序对 | 两壳均未见 Android WorkManager/前台服务或 iOS background modes/后台刷新的明确接线；事件靠 `EventSink`/`poll`，后台存活与推送（G9）未接 | `unverified(无真机后台)` |
| 4.2 | 后台电量/发热记录 | 无功耗测量 | `unverified` |
| 4.3 | 划掉应用再打开仍登录态 | Android 0.6.0 起壳侧 `EncryptedSessionStore`（AndroidKeyStore AES-GCM）加密落盘 access/refresh/expires，`SessionRestoreCoordinator` 冷启动解密并经 `SessionTokenInjector.injectCredential` 注入；**#685 起刷新统一走 FFI**：`WxlikeClient.refresh_session()`（权威 `POST /api/sessions/refresh`，单飞/轮换在 `client-core::refresh_kernel`），冷启动完整凭证经 `set_session_credentials` 注入 FFI 三槽，`AppContainer.refreshSessionAfterUnauthorized()` 按 refreshed/logout_required/retryable 覆盖落盘/清会话/保留凭证；运行期 401 经 `SessionExecutor`/`SessionRequestRetry` 刷新并重试一次；gateway=null 拒绝 Restored 防线保留。短信/密码登录首跳 refresh 经 Rust cache meta + `session_refresh_token()` 访问器捕获，QR 回执透传，`LoginPageScreen` 三链路统一喂入加密落盘；通话/收藏读取改由 FFI 薄适配 `FfiCallSignalingGateway`/`FfiFavoritesGateway`。被删 Kotlin 协调器/HTTP 网关的关键回归迁至 Rust（`refresh_kernel` 单测 + `crates/ffi/tests/session_restore.rs`、`call_favorites.rs`），纯 Kotlin 测试（`SessionRequestRetryTest`/`SessionRestoreCoordinatorTest` 等）保留并适配 lambda 端口；另有 `WxlikeClient` 本地 SQLite + `ServerConfig`。iOS `Support/KeychainStore.swift` 存壳侧配置与会话凭据（2026-12-27 起 Keychain `SessionCredential` 加密落盘 access/refresh/expires，冷启动经 FFI `set_session_credentials` 恢复、过期经 `refresh_session` 续期回写，退出清理；运行期业务网关经 `runAuthorized` 在首次 401 时调 FFI `refresh_session` 覆盖 Keychain 并重试原调用一次（瞬时失败保留凭证、logout_required 清条目）；仍属壳侧存储、非 Rust `Secrets` seam，见 G13）；Rust core 密钥注入入口 `open_with_secrets` 已在 FFI 就绪 | `static-present`；`apps/mobile-android/scripts/check-static.py`、`cargo fmt --all -- --check`、`check-ffi-surface.py` 通过；Rust 集成测试已编写但本机禁止 cargo test 未运行；`unverified(Gradle 编译/真机冷启动/Keystore)`；`unverified(Android 落盘刷新策略)`：`AppContainer.handleRefreshed` 两次 `sessionStore.save` 重试、两次失败清旧密文并返回 `RefreshedUnpersisted`、`handleLogoutRequired` 清 store/holder 等落盘分支仅经静态核对与纯 JVM 编排测试（`SessionRestoreCoordinatorTest`），需 Gradle/Android 环境与 AndroidKeyStore 真机验证 |
| 4.4 | 划掉前未发消息重开仍在队列并补发 | outbox 由 Rust `WxlikeClient` 持久化（`outboxStatus`/`flushOutbox`/`retryOutbox`/`dropOutbox`）；壳 UI 见 OutboxPanel/OutboxView | `static-present`；`unverified(真机杀进程重开)` |

## 6. 旧 §5「弱网与离线」5.1–5.6 映射

| 编号 | 旧期望 | 原生代码路径 | 状态 |
|---|---|---|---|
| 5.1 | 200kbps 发送最终成功，期间"待发送" | OutboxPanel/OutboxView + Rust outbox | `unverified(无 tc/真机弱网)` |
| 5.2 | 飞行模式进会话可翻历史（本地缓存） | `WxlikeClient.history`/`conversations`（本地 SQLite 缓存）；Android `CoreRepository.kt`、iOS `ConversationsViewModel.swift` | `static-present`；`unverified` |
| 5.3 | 飞行模式发送立刻"待发送"，不弹成功 | outbox 状态机 `OutboxState{Pending,Sent,Failed}`（生成绑定）+ 壳 UI | `static-present`；`unverified` |
| 5.4 | 关飞行模式自动补发且服务端仅一条 | `flushOutbox` + 幂等键 | `unverified`（自动触发源见 G15） |
| 5.5 | 反复失败 5 次后"发送失败"+重试/删除 | Android `OutboxPanel.kt`（重试/删除按钮）；iOS `OutboxView.swift`/`OutboxViewModel.swift`（`retryOutbox`/`dropOutbox`） | `static-present`；`unverified` |
| 5.6 | 同步 FFI 卡 UI 最多 10s（旧问题） | 新壳已用协程（Android `Dispatchers.IO`/`SupervisorJob`，见 `CoreGateway.kt`）与 Swift `Task`/`async`（iOS `WxlikeClientGateway.swift`）后台调度；但未实测弱网卡顿秒数 | `static-present(缓解)`；`unverified(实测卡顿)` |

## 7. 旧 §6「推送 B4」6.1–6.6 映射

| 编号 | 旧期望 | 原生现状 | 状态 |
|---|---|---|---|
| 6.1 | 抓 FCM token 并写入 `POST /api/devices` | Rust 已导出 `WxlikeClient.registerPushToken(platform,token)`，但两壳**未调用**、无 FCM/APNs 依赖 | `unverified(未接入，known-gaps G9)` |
| 6.2 | 杀进程后 10s 内系统通知 | 无推送通道 | `unverified` |
| 6.3 | 点通知进入对应会话 | 无通知路由 | `unverified` |
| 6.4 | 前台收消息不重复弹通知 | 无 | `unverified` |
| 6.5 | 换账号 token 被替换 | 依赖 `(user,platform)` 唯一，未接 | `unverified` |
| 6.6 | 无效 token 被清理 | 服务端 `crates/push` 能力，未在移动端验证 | `unverified` |

## 8. 旧 §7「已知没做」逐条映射

| 旧条目 | 原生壳现状（2026-12-07） | 状态 |
|---|---|---|
| E2EE 密聊 | 两壳无 `send_secret_text`/E2EE 入口；`crates/core::e2ee` 未进 FFI 导出 | `unverified(未实现)` |
| 图片/语音/视频消息 | Android `data/ImageHasher.kt`、iOS `Support/ImagePicking.swift`+`Features/Chat/ImageMessageView.swift` 有选图/哈希/渲染骨架；上传走 `WxlikeClient.mediaUpload*`，未真机联调；语音/视频未见 | `static-present(部分)`；`unverified(联调/渲染)`（G14） |
| 撤回 / 群管理 | 壳未暴露破坏性命令（`Policy` 关闭），与旧结论一致 | `static-present(刻意不做)` |
| 实时到达 | `EventSink`/`poll` 已在 `CoreGateway` 接线（Android `subscribe`+Channel、iOS `onEvent`），但无 QUIC/WS 长连接，推送未接；实时性依赖轮询/推送 | `static-present`；`unverified(真机回调，G8/G15)` |
| 昵称/头像 | 仍以 `user_id`/会话字段展示，未见 profile 解析 | `unverified(未实现)` |
| UI 卡顿 | 协程/`Task` 后台化（见 §5.6），未实测 | `static-present(缓解)`；`unverified` |
| 凭据与正文明文落库 | Round2 起 FFI 已导出 `CoreHandle.open_with_secrets`（内存 `MemSecrets`，不落 `secrets.tsv`），但两壳未调用；`CoreHandle.open` 仍回退 `FileSecrets`（`secrets.tsv`，0600），iOS `KeychainStore`/Android `SharedPreferences` 仅存壳配置；OS Keystore/Keychain 壳侧后端与 `cache-key` 持久化未做（G13） | `unverified(壳侧 OS 密钥后端 + 真机)` |
| iOS 完全没做 | **已建 Swift 壳源码**（24 个 `.swift`，XcodeGen `project.yml`），但无 `.xcodeproj`/xcframework、未编译/真机 | `static-present(源码)`；`unverified(构建/真机)`（G3/G5） |

## 9. 旧 §8「绑定层两个坑」与 §9「三条命令」

- 旧 §8 的 `uniffi_ffibuffer_*` 与 Dart `library_name` 坑是**第三方 Dart 后端**专属；Kotlin/Swift 走官方 uniffi 后端，不适用 ffibuffer-dart 调用约定。`library_name=wxlike_ffi` 已在 `contracts/mobile/ffi-binding.md` §1.3 固化，Kotlin 包名 `uniffi.wxlike_ffi`、Swift C 模块 `wxlike_ffiFFI`。
- 旧 §9 三条命令更新为新壳顺序（详见 `README.md` §2）：
  1. `bash crates/ffi/regenerate.sh debug`（Rust→Kotlin/Swift 绑定）；
  2. `node scripts/mobile/verify-bindings.mjs`（契约静态校验，本轮 RC=0）；
  3. Android `bash scripts/mobile/build-android-so.sh` + `./gradlew assembleDebug`；iOS `apps/mobile-ios/scripts/build-rust.sh` + `make-xcframework.sh` + `xcodebuild`。

## 10. 原生壳专属验收项（旧清单没有，本轮新增）

| 编号 | 验收项 | 证据 / 命令 | 状态 |
|---|---|---|---|
| N1 | 壳↔core 契约静态校验（action/类型/方法） | `node scripts/mobile/verify-bindings.mjs` | **command-pass（RC=0，本轮）**；仅静态，不替代编译 |
| N2 | Android 三 ABI `.so` 交叉编译并打进 debug APK | `bash scripts/mobile/build-android-so.sh`；`cd apps/mobile-android && ./gradlew assembleDebug` | `unverified(缺 NDK/gradlew/SDK)`；CI `mobile-android` 非阻断、缺件 skip |
| N3 | iOS xcframework + 无签名 debug `.app` 构建 | `apps/mobile-ios/scripts/build-rust.sh`、`make-xcframework.sh`、`xcodebuild` | `unverified(非 macOS/无 Xcode/无工程)`；CI `mobile-ios` 非阻断、缺件 skip |
| N4 | EventSink 回调真机到达、与 `poll` 帧一致、订阅/取消/销毁无泄漏 | 真机日志 + `crates/ffi/tests/event_sink.rs`（Rust 侧） | `unverified(无设备)`（G8） |
| N5 | 签名、安装与启动（Android keystore / iOS 证书+描述文件） | `apksigner verify` / `codesign` + `adb install` / `xcodebuild` 真机 | `blocked(无签名 secret)`（G6） |
| N6 | iOS 壳自带 action 真相校验（只读，并行代理所有） | `bash apps/mobile-ios/scripts/verify-actions.sh`（对照 `crates/cmd/data/entries/*.json`） | 本轮未执行（只读目录，避免越权）；与 N1 互补 |
| N7 | 两壳在 CI 非阻断 job 中缺环境时**诚实 skip + reason**，不标 success | `ci/jobs/mobile-android/job.yml`、`ci/jobs/mobile-ios/job.yml`；`compose.py --check` | **command-pass（合成/策略检查）**；运行时 skip 行为待对应 runner 复现 |

## 11. 验收签字表（对应旧 §10，当前全部未签）

| 卡 | 判定 | 证据 | 签字 |
|---|---|---|---|
| B1 UniFFI 绑定层（Kotlin/Swift） | 静态生成 + 契约校验通过；编译/真机未验 | N1、`contracts/mobile/ffi-binding.md` §8 | 未签（`unverified` 编译与运行） |
| B2 原生三屏（登录/会话/聊天） | 源码存在，未编译 | §2 | 未签（`unverified`） |
| B3 离线与 outbox 队列 | 壳 UI/封装存在，未真机断网 | §4/§5 | 未签（`unverified`） |
| B4 推送 | 未接入 | §7/G9 | 未签（`unverified`） |
| B5 真机清单/录屏 | 无设备 | §0/§10 | 未签（`unverified`） |
| N1–N7 原生收口 | N1/N7 静态与 CI 配置通过；N2–N6 待工具链/真机/签名 | §10 | 未签 |

> 结论：本轮交付的是**构建/CI/契约/证据收口**（脚本、非阻断 CI、缺口与 manifest、验收映射），
> **不是移动端验收通过**。所有 `unverified/blocked/not-built` 项必须在对应 runner 与真机上补齐证据后，
> 才能把 `docs/mobile-support.md` 与 `ci/jobs/policy/mobile-support.json` 从 unsupported 改为 supported。
