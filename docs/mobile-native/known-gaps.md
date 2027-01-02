# 原生移动端已知缺口（known-gaps）

> 盘点日期：2026-12-07（Linux 云主机，仓库 HEAD `59babb4` 之后的并行工作树）。
> 口径：**只记录可由仓库文件/命令核实的事实**；未跑过的一律标 `unverified`，不写成已完成。
> 机器可读缺口台账在 `ci/jobs/policy/known-gaps.json`（`MOBILE-NATIVE-SHELLS`、`MOBILE-DEVICE-EVIDENCE`、
> `SECRETS-OS-BACKED`、`DART-BINDGEN-RETIRED`），本文件是移动端执行层的展开，**不替代**该 JSON，也不修改它。

## A. 工具链与构建环境

### G1. 本机无 Android SDK/NDK/JDK17；CI runner 已真实产出三 ABI `.so` 与 debug APK（2027-01-02）
- 现状：当前 Linux 云主机无 `ANDROID_HOME`、无 `cargo-ndk`、JDK 为 11；`bash scripts/mobile/build-android-so.sh --preflight` 输出 `so_ready=0 so_missing=ANDROID_HOME/ANDROID_SDK_ROOT gradle_ready=0 gradle_missing=ANDROID_HOME`。但 GitHub `mobile-android` job（run 53277454496 / job 165000883896）在 ubuntu-latest + JDK17 + SDK/NDK 上真实完成：三 ABI `.so` 编译（arm64-v8a 6,493,672 B / armeabi-v7a 4,698,860 B / x86_64 6,994,808 B）、263 个 JVM 单测通过、`assembleDebug` 成功，APK 42,475,771 B（sha256 `a1e4d5fa7eaa02817d369f2d16cacc33ae7555cc63d868f1efdddb771bcf2497`），三 ABI 库经 `unzip -l` 校验。
- 证据：CI log job 165000883896（`TOTAL testDebugUnitTest: tests=263` / `APK_VERIFIED` / artifact `wxlike-mobile-android-debug-apk-…`）；本机 preflight 失败输出。
- 影响：Android debug 构建与 JVM 单测已有真实 CI 证据；本地 Linux 仍不能复现，release AAB/签名 APK 未产出。
- 关闭条件：签名 release APK/AAB + 真机证据；本地复现需 JDK17 + Android SDK 35 + NDK 27.2 + `cargo-ndk` + 三 Android rust target。

### G2. Android Gradle wrapper 已入库，`./gradlew testDebugUnitTest assembleDebug` 已在 CI 干净 runner 通过（2027-01-02）
- 现状：`apps/mobile-android/` 已有 `gradlew`/`gradlew.bat`/`gradle-wrapper.jar`；CI job 在干净 checkout 上安装 JDK17/SDK/NDK 后跑通 `testDebugUnitTest`（263 tests）与 `assembleDebug`，硬断言 APK 存在且含三 ABI `.so`。
- 证据：`apps/mobile-android/gradlew`；CI job 165000883896 日志 `BUILD SUCCESSFUL`、`APK_VERIFIED bytes=42475771`。
- 影响：本地 Linux 仍因缺 JDK17/SDK 无法复现（`gradle_ready=0`），但干净 CI runner 已可复现。
- 关闭条件（本地可复现）：在 JDK17 + Android SDK 35/NDK 环境运行 `(cd apps/mobile-android && ./gradlew --no-daemon testDebugUnitTest assembleDebug)`。

### G3. 无 macOS/Xcode，iOS 不能 `swift build`/`xcodebuild`/打 xcframework
- 现状：本机非 Darwin，无 `xcodebuild`；`apps/mobile-ios/` 只有 `project.yml`（XcodeGen 描述）与源码，**无 `.xcodeproj`/`.xcworkspace`/`Package.swift`**，也无 `apps/mobile-ios/Frameworks/wxlike_ffi.xcframework`。
- 证据：`find apps/mobile-ios -maxdepth 2 \( -name '*.xcodeproj' -o -name 'Package.swift' \)` 无结果；`apps/mobile-ios/scripts/build-rust.sh`、`make-xcframework.sh` 在非 macOS 显式 exit 1（不伪造 `.a`/`.xcframework`）。
- 影响：`wxlike_ffi.xcframework`、iOS `.app`/IPA 均未产出；Swift 壳未经过编译器验证。
- 关闭条件：macOS runner 上 `build-rust.sh` + `make-xcframework.sh` 产出 device+simulator 切片 xcframework，`xcodegen generate` + `xcodebuild build CODE_SIGNING_ALLOWED=NO` 通过。

### G4. Android JVM 单测 263 项已在 CI 真实运行；iOS 仍无 XCTest/编译验证
- 现状：Android `testDebugUnitTest` 26 个测试类共 263 tests / 0 failures（logic/state machine 为主，JVM 单测，不含仪器/UI 真机）；iOS 无 `*Tests*.swift`，Swift 壳仅过 `verify_actions.py`/`verify_swift_static.py` 静态守卫。
- 证据：CI job 165000883896 `TOTAL testDebugUnitTest: tests=263 failures=0 errors=0 skipped=0`；`python3 apps/mobile-ios/scripts/verify_actions.py`、`verify_swift_static.py` RC=0。
- 影响：Android JVM 侧逻辑已有编译+单测覆盖；Android 仪器测试、iOS 编译/XCTest、Swift 并发 actor 隔离仍未验证。
- 关闭条件：Android 接入 `androidTest`（可选真机/模拟器），iOS 在 macOS runner 补齐 XCTest 与 `xcodebuild`。

## B. 真机、签名与发布

### G5. 未真机/模拟器验证（MOBILE-DEVICE-EVIDENCE 仍 open）
- 现状：无设备矩阵、无模拟器运行记录；登录、会话、聊天、outbox、事件回调、媒体、扫码/短信登录均未在 Android/iOS 真机或模拟器跑过。
- 证据：`ci/jobs/policy/known-gaps.json` `MOBILE-DEVICE-EVIDENCE`（status=open，"No licensed device runner or signing secrets ... only unsigned artefacts can be produced"）。
- 关闭条件：冻结设备矩阵上的冷启动、登录、收发、断网/弱网、后台、推送、回调证据（见 `acceptance-map.md`）。

### G6. 未签名，release APK/AAB/IPA 为 blocked
- 现状：无 Android keystore（`ANDROID_KEYSTORE_*` secret）、无 Apple 证书/provisioning profile/Team ID；Android `app/build.gradle.kts` release 开混淆但注释明确"本轮不产出签名 APK"，iOS `project.yml` 为 Automatic 签名但本机无团队证书。
- 证据：`ci/jobs/mobile-release/job.yml` 旧 Flutter 签名流程（`if:false` 退役）；`docs/mobile-native/release-manifest.md` 签名行均为 `blocked(reason)`。
- 关闭条件：`mobile-release` environment 配置签名 secret，apksigner/`codesign` 校验证书指纹，产物进入 release manifest 并绑定测试证据。

### G7. Android debug APK 已由 CI 真实产出；release AAB/签名 APK、iOS xcframework/IPA 仍未产出
- 现状：`mobile-android` job 165000883896 产出 debug APK 42,475,771 B（artifact `wxlike-mobile-android-debug-apk-…`，三 ABI `.so` 已校验）与 263 项 JVM 单测通过；release APK/AAB、iOS xcframework/.app/IPA 仍 `not-built`/`blocked(reason)`，无真机证据。本地云的 Linux host `target/debug/libwxlike_ffi.so` 仍不计入移动产物。
- 证据：`docs/mobile-native/release-manifest.md` 第 1 节（CI artifact 字节数/sha256）与 CI job 165000883896 日志。
- 关闭条件：签名 release APK/AAB、macOS runner 的 xcframework/IPA、真机与推送证据（见 `release-manifest.md` 与 `acceptance-map.md`）。

## C. 功能与运行时缺口

### G8. EventSink 回调未在真机验证
- 现状：Rust 侧有 `crates/ffi/tests/event_sink.rs`（真实 core + 回环 HTTP，`successful_dispatch_fans_result_frame_to_sink_and_poll`）；Android `CoreGateway.kt` 实现 `EventSink.onEvent` 入 Channel、IO 收集器解析，iOS `CoreGateway.swift`/`ConnectionStore.swift` 接 `onEvent`。但回调线程、扇出、销毁、背压（DROP_OLDEST）、Swift 并发隔离均未在真机/模拟器验证。
- 证据：`apps/mobile-android/.../core/CoreGateway.kt`（`sink`/`rawFrames`/`scope.launch`）；`apps/mobile-ios/WxlikeMobile/Core/CoreGateway.swift:209-213`；`contracts/mobile/ffi-binding.md` §4。
- 关闭条件：真机上验证事件帧到达、`poll` 与 `onEvent` 一致性、订阅/取消/销毁无泄漏与崩溃。

### G9. 推送未接入（旧 B4 仍未做）
- 现状：Rust 已导出 `WxlikeClient.registerPushToken(platform,token)`（`contracts/mobile/ffi-binding.md` §2.3），但两壳**未调用**：Android 无 FCM 依赖/`google-services.json`，iOS 无 APNs/`UNUserNotificationCenter` 注册；grep 壳源码无 `registerPushToken` 调用。
- 证据：`grep -r registerPushToken apps/mobile-android apps/mobile-ios` 无壳侧命中；旧 `docs/mobile-acceptance.md` §6 的 FCM 步骤仍适用但未执行。
- 关闭条件：Android FCM / iOS APNs 接入，token 上报 `POST /api/devices`，杀进程通知、点击跳转会话、前台不重复等 6.1–6.6 真机证据。

### G10. 短信登录通道服务端未配置时返回 501（壳已诚实展示，非壳缺陷）
- 现状：服务端短信适配器无凭据时 fail-closed 返回 `501 SMS_CHANNEL_NOT_CONFIGURED`；Android `LoginScreen.kt:38` 与 iOS `CoreModels.swift`/`AuthViewModel.swift`/`SmsLoginView.swift` 识别并展示原文、引导改用二维码，不降级为假验证码。
- 证据：`apps/mobile-android/.../ui/login/LoginScreen.kt` 注释；`apps/mobile-ios/WxlikeMobile/Features/Auth/SmsLoginView.swift:50`；服务端 `server/src/providers_mount.rs` 同型 501 模式。
- 影响：短信验证码登录在服务端开通通道前不可用；二维码登录（`qrLoginCreate/Bind/Poll/Exchange`）为当前可用路径，但同样未真机联调。
- 关闭条件：服务端配置短信供应商凭据并完成真机验证码登录闭环。

### G11. G07 生活服务 provider 无凭据返回 501 `PROVIDER_NOT_CONFIGURED`
- 现状：`server/src/providers_mount.rs` 对生活服务供应商动作统一鉴权后，无凭据即 `501 PROVIDER_NOT_CONFIGURED`；这是服务端供应商配置缺口，不是移动端 core 阻塞，但壳若接入生活服务动作会遇到该错误。
- 证据：`server/src/providers_mount.rs:10,50,68`（`StatusCode::NOT_IMPLEMENTED`）；`server/src/feature_apps.rs:106` 注释。
- 关闭条件：配置真实 provider 凭据并在移动端联调对应动作（本轮不属原生壳构建收口范围）。

### G12. CoreHandle token/outbox FFI 已在 Round2 补齐；壳当前仍走 WxlikeClient（双栈未收敛）
- 现状（Round2，2026-12-07）：`CoreHandle` 已导出 `set_token(token)`/`clear_token()`（内存共享槽、不写盘，进程重启需重新注入）与 `outbox_status()/outbox_flush(limit)/outbox_retry(task_id)/outbox_drop(task_id)`（同步 FFI，`outbox_status` 返回 JSON 字符串）；`media.upload.part` 也可经 `dispatch` 路由。
- 壳侧现状（本轮不改壳）：两壳的登录态/媒体/outbox 仍走 `WxlikeClient`（Android `WxlikeCore.kt`/`CoreRepository.kt`、iOS `WxlikeClientGateway.swift`/`ChatViewModel.swift` 调 `client.outboxStatus()`/`mediaUploadPart(...)`）；grep 壳源码**无** `setToken/clearToken/openWithSecrets/outboxFlush/outboxRetry/outboxDrop` 调用。
- 证据：`crates/ffi/src/core_handle.rs:749,763,781,801,827,844`；`contracts/mobile/ffi-binding.md` §2.1、§6、§7.2；`node scripts/mobile/verify-bindings.mjs --check-exports` RC=0（24 项）。
- 残留缺口：壳尚未选用 CoreHandle 鉴权/outbox；两套本地栈（CoreHandle JSON 通道 + WxlikeClient executor/outbox/cache，各自持有独立存储）的收敛是壳侧决策，需在改壳轮次处理（或在 ADR-30 正式接受双栈）。**壳可选用 CoreHandle `set_token`/`outbox_*`，当前仍走 WxlikeClient。**
- 关闭条件（壳侧）：壳切换到 CoreHandle token/outbox 并在真机验证，或在 ADR 中正式记录双栈长期并存。

### G13. FFI 密钥注入入口已补齐（open_with_secrets）；OS 级 Keystore/Keychain 壳侧实现与真机验证仍缺
- 现状（Round2）：`CoreHandle::open_with_secrets(config_json, secrets_json)` 已导出（Kotlin `openWithSecrets` / Swift `openWithSecrets`），走内存 `MemSecrets`、不落 `secrets.tsv`；`CoreHandle::open` 仍回退到 `FileSecrets`（`secrets.tsv`，Unix 0600）并在 stderr 警告"仅开发"。
- 壳侧现状（本轮不改壳）：iOS `Support/KeychainStore.swift` 仅存壳侧 URL/deviceId，**不是** Rust core secrets 后端；Android 壳配置走 `SharedPreferences`/`ServerConfig`，未见 Keystore 加密；两壳均未调用 `openWithSecrets`。
- 证据：`crates/ffi/src/core_handle.rs:630`（`open_with_secrets`）、`:278,292,411`（MemSecrets 注入）；`contracts/mobile/ffi-binding.md` §2.1、§7.7；`--check-exports` 含 `open_with_secrets`。
- 残留缺口：Android Keystore / iOS Keychain 的存取与首次生成 `cache-key`（64-hex，须持久化并每次启动注入，否则加密缓存重启不可解密）属壳侧实现，不在 `crates/ffi` 域；`ci/jobs/policy/known-gaps.json` `SECRETS-OS-BACKED` 仍 open。
- 关闭条件：壳实现 OS 密钥后端并经 `open_with_secrets` 注入，测试证明密钥落 OS 存储而非 `secrets.tsv`，且真机验证重启可解密。

### G14. 媒体分片上传 FFI/路由已就绪，真机全链路与图片回读渲染未验证
- 现状（Round2）：`media.upload.part` 已注册进 `crates/cmd` catalog（当前 51 条之一，见 `docs/ai-command-surface.md` §十七），并经 `CoreHandle.dispatch` 路由到 `PUT .../chunks`（原始字节 body + `x-chunk-sha256`；`crates/ffi/tests/round2_gaps.rs::media_upload_part_routed_over_loopback` 回环测试通过）。类型化分片 API 在 `WxlikeClient.mediaUploadPart`（Kotlin/Swift `mediaUploadPart`），两壳已调用（Android `CoreRepository.kt:93`、iOS `ChatViewModel.swift:146`/`WxlikeClientGateway.swift:299`）。`media.blob.get` 仍仅经类型化 `WxlikeClient.mediaBlobGet` 可达（不经 `CoreHandle.dispatch`）。
- 残留缺口：分片上传→服务端落库→`mediaBlobGet` 回读→图片渲染的真机/服务端联调未做；iOS `ImagePicking.swift`/`ImageMessageView.swift`、Android `ImageHasher.kt` 仅静态存在。
- 证据：`contracts/mobile/ffi-binding.md` §2.3、§7.8、§8；`docs/ai-command-surface.md` §十七；`node scripts/mobile/verify-bindings.mjs` RC=0（`media.upload.part` action 与 `mediaUploadPart` 方法均命中）。
- 关闭条件：真机选图→分片上传→服务端落库→回读渲染全链路证据。

### G15. 连接生命周期/自动重连与实时到达未在真机证实
- 现状：iOS `Features/Connection/ConnectionStore.swift` 有 `reconnect` 封装与 `ConnectionStatusBar`，Android 有 `ui/components/ConnectionStatusBar.kt` 与 `CoreGateway` 帧派生连接态；但移动端无 QUIC/WS 长连接（沿用旧结论：`crates/net` hub 与 axum 同 crate，链入手机等于装 web server），实时性依赖 EventSink/poll + 推送（G9 未接）。网络恢复后 outbox 自动补发的触发源在旧 Flutter 验收中即为缺口（旧 §0.5 缺陷 3），新壳未见经真机验证的自动泵。
- 证据：`apps/mobile-ios/.../Features/Connection/ConnectionStore.swift:106`；`apps/mobile-android/.../ui/components/OutboxPanel.kt`；旧 `docs/mobile-acceptance.md` §0.5/§3。
- 关闭条件：真机切网/弱网/后台测试证明状态条、outbox 补发与事件到达符合 `acceptance-map.md` §3/§5。

## D. CI 与台账口径

### G16. 新 CI job 非必过，缺 SDK 时 skip 而非 success
- 现状：`mobile-android`/`mobile-ios` 未加入 `required-checks.json`、不在 `gate.needs`；Android 缺 NDK/wrapper、iOS 非 macOS/缺 Xcode 时 step 级 skip 并写 `GITHUB_STEP_SUMMARY` 原因，job 结论为绿但**不代表构建成功**。
- 证据：`ci/jobs/mobile-android/job.yml`、`ci/jobs/mobile-ios/job.yml` 头注释与 gap 步骤；`ci/jobs/policy/required-checks.json`（无新 job）。
- 关闭条件：满足 job 头注释的进门禁条件后，再加入 required-checks 与 `gate.needs`，并移除 skip 分支。

### G17. 路径选路未登记新壳目录（当前 fail-safe 全量 tier）
- 现状：`ci/jobs/policy/paths.json` 未登记 `apps/mobile-android`、`apps/mobile-ios`；改动这些目录会走 fail-safe full tier。新 job 不进门禁，暂不影响合并，但进门禁前应补路径映射。
- 证据：`ci/jobs/policy/paths.json`（无两壳条目）；`ci/jobs/build/select` 选路逻辑。
- 关闭条件：登记两壳路径到 mobile 选路标志，并由 `test_ci.py` 选路测试覆盖。

### G18. 旧支持文档文案与新壳源码现状存在时间差
- 现状：`docs/mobile-support.md` 仍写"原生 iOS/Android 壳尚未落地：`apps/mobile-ios` 不存在"，而本轮并行代理已创建两壳源码（未跟踪）。该文件被 `ci/jobs/tests/test_mobile_support.py` 钉死 `unsupported`/`不产出 APK/AAB/IPA`/`不得写成发布证据` 文案，本轮**不改**它；当前事实以本目录与 `release-manifest.md` 为准（源码已在，但仍 unsupported、无产物）。
- 关闭条件：原生壳满足 `docs/mobile-support.md`「重新支持的条件」后，统一更新该文件与 `mobile-support.json`（由 G13/发布流程处理）。

## 附：本轮已验证（非缺口）

- `cargo build -p wxlike-ffi --features bindgen` + `bash crates/ffi/regenerate.sh debug` 在本机 exit 0，生成 Kotlin/Swift 绑定（Round2：kt 5296 行 / swift 4475 行 / h 1109 行）。
- `node scripts/mobile/verify-bindings.mjs` 完整跑通（含构建/生成）RC=0：43 壳文件、527 个 cmd action、10 个派发 action、58 个类型、101 个方法全部命中（详见 `acceptance-map.md` 与汇报）。
- `node scripts/mobile/verify-bindings.mjs --check-exports` RC=0：Round2 关键导出（`set_token/clear_token/open_with_secrets/outbox_*/media_upload_part/OutboxSummary`）在 Kotlin/Swift 绑定中均存在；`--self-test` 7 项断言通过。
- `docs/ai-command-surface.md` 计数同步为 51 条命令 + 4 个元工具 = 55 个 MCP tools（补 `media.upload.part` 与 §十七清单），`ci.jobs.tests.test_docs_truth` 绿。
- 两壳源码目录只读扫描，未被本轮修改；未 commit/push/reset。

---

## 附：2026-12-12 批次状态（QA 验证代理追加，HEAD `570f949`，分支 `build/prefill-server`）

> 本节由 QA 验证代理在**只读仓库**前提下追加，**不修改上文历史结论**；状态只依据本轮可复跑命令、
> 仓库文件与任务给定的 CI run。未在本机编译/真机运行的一律标 BLOCKED/PARTIAL 并写明原因，
> 不把「代码已写」算成 REAL。本轮复跑原始输出见 `artifacts/agent-reports/qa-report.md`
> 与 `scripts/qa/verify-all.sh`（可重复执行）。

| ID | 2026-12-12 状态 | 本轮可核实证据（命令 / 文件 / run） | 与 2026-12-07 基线的差异 / 备注 |
|---|---|---|---|
| G1 | BLOCKED（本机工具链仍缺） | 本机无 `ANDROID_HOME`/`cargo-ndk`；`scripts/qa/verify-all.sh` S54 实测 `jniLibs` 下 `*.so` 数量为 0；CI run `48955763519` 产出 debug APK（见 G7）属 CI 侧证据，不等于本机可复现三 ABI 交叉编译 | 无本质变化；本机仍不能 `build-android-so.sh` 产出 `.so` |
| G2 | UNTOUCHED | S53 实测 `apps/mobile-android/` 下 `gradlew`、`gradlew.bat`、`gradle/wrapper/gradle-wrapper.jar` 均 ABSENT（仅 `gradle/wrapper/gradle-wrapper.properties`） | 与基线一致，wrapper 仍未提交 |
| G3 | BLOCKED（非 macOS + 无工程） | S56 实测 `apps/mobile-ios` 下 `*.xcodeproj`=0、`Package.swift`=0、`*.xcframework`=0；本机 Linux 无 `xcodebuild` | `apps/mobile-ios/` 已有 `project.yml` 与 `WxlikeMobile/` 源码，但无 Xcode 工程与产物 |
| G4 | PARTIAL（有测试源码，未编译运行） | `apps/mobile-android/app/src/test/java/.../SecretsInjectionTest.kt`、`ChatsPageStateTest.kt` 两个文件存在（S55）；iOS `*Tests*.swift`=0（S56） | 基线称「无 src/test」，本轮 Android 已有 2 个 `.kt`；但无 wrapper/SDK，**未在本机编译执行**，仍 unverified |
| G5 | BLOCKED（无真机/模拟器） | `ci/jobs/policy/known-gaps.json` `MOBILE-DEVICE-EVIDENCE` 仍 `status: open`（"No licensed device runner or signing secrets"） | 无变化；设备矩阵与冷启动/收发/后台/推送证据均缺 |
| G6 | BLOCKED（无签名密钥） | 无 Android keystore / Apple 证书与 provisioning；`ci/jobs/policy/required-checks.json:36-37` 仅登记 `mobile-release` environment，secret 未在仓库 | 仅有 debug 签名 APK（G7），release 签名链未接 |
| G7 | PARTIAL（仅 debug APK，无 release 产物） | CI run `48955763519` 产物 `deliverable-0.5.2-real-contacts/android/app-debug.apk`（任务给定 35,300,384 bytes；主项目目录只读核对 SHA256 前缀 `c96f82e9347e63194f5a`，debug 签名、0.5.2）；本 worktree 内未检出该文件；release APK/AAB/IPA/xcframework 仍无 | 较基线「无任何 APK」多了 CI debug 出包证据，但**不构成 release 交付**，也未证明对应 HEAD `570f949` |
| G8 | PARTIAL（Rust 回环测试在，真机缺） | `crates/ffi/tests/event_sink.rs` 存在；`cargo test -p wxlike-ffi` 本轮结果以 qa-report 为准；Android `CoreGateway.kt`/iOS `CoreGateway.swift` 回调代码静态存在 | 真机回调线程/扇出/销毁/背压仍未验证（G5） |
| G9 | UNTOUCHED | 本轮未改壳；基线 grep 结论「壳侧无 `registerPushToken` 调用」仍成立；无 FCM/APNs 配置 | 推送仍未接入 |
| G10 | BLOCKED（服务端短信凭据缺） | `server/src/identity_mount.rs:8` 注释与 `:247-250` 仍返回 `sms_configured:false` / `SMS_CHANNEL_NOT_CONFIGURED`；`:298-320` 投递失败处理 | 壳侧诚实展示未变；需 C-05 供应商凭据 + 真机闭环 |
| G11 | BLOCKED（生活服务 provider 凭据缺） | `server/src/providers_mount.rs:68` 仍 `StatusCode::NOT_IMPLEMENTED`（`PROVIDER_NOT_CONFIGURED`） | 需 C 域供应商配置，非壳缺陷 |
| G12 | PARTIAL（FFI 面已备，双栈未收敛） | `CoreHandle` 的 `set_token/clear_token/outbox_*/open_with_secrets` 导出见 `crates/ffi/src/core_handle.rs`；`node scripts/mobile/verify-bindings.mjs --check-exports` 本轮因 kotlin 生成绑定缺失而 SKIP（见 qa-report S21）；壳仍走 `WxlikeClient`（基线 grep 无 `setToken/outboxFlush` 等壳侧调用） | 双栈收敛或 ADR-30 正式接受仍未决策 |
| G13 | PARTIAL（注入缝在，OS 后端缺） | `crates/ffi/src/core_handle.rs` `open_with_secrets` 内存注入；`known-gaps.json` `SECRETS-OS-BACKED` 仍 open（"no OS-backed Secrets backend is wired"）；Android Keystore/iOS Keychain 壳侧实现未见 | 壳侧 OS 密钥后端与重启可解密真机验证仍缺 |
| G14 | PARTIAL（路由/回环在，真机全链路缺） | `media.upload.part` 经 `CoreHandle.dispatch` 路由，`crates/ffi/tests/round2_gaps.rs` 回环测试；两壳已调类型化 `mediaUploadPart`；真机选图→分片→落库→回读渲染未做 | 与基线一致，缺端到端证据 |
| G15 | BLOCKED（连接生命周期未真机证实） | 静态有 iOS `ConnectionStore.swift`、Android `ConnectionStatusBar.kt`/`OutboxPanel.kt`；无 QUIC/WS 长连接，实时性依赖 EventSink/poll + 推送（G9）；自动重连/补发未在真机验证 | 无变化 |
| G16 | PARTIAL（新原生 job 仍非阻断；旧 job id 需区分） | 新原生作业 `mobile-android`（`ci/jobs/mobile-android/job.yml:21`）、`mobile-ios`（`ci/jobs/mobile-ios/job.yml:26`）头注释明确「不加入 required-checks.json、gate.py 不评估」，缺 SDK/wrapper 走 step 级 skip + `GITHUB_STEP_SUMMARY`；`ci/jobs/policy/required-checks.json:21-22` 的 `android`/`ios` 是**旧 Flutter 作业 id**（`ci/jobs/mobile/job.yml:2,164`），不是新原生壳 | 2026-12-07 文档「未加入 required-checks」对新 job 仍成立，但需避免把旧 `android/ios` 上下文误读为新壳已进门禁 |
| G17 | UNTOUCHED | `ci/jobs/policy/paths.json` 的 `mobile` 目标仅 `apps/mobile/**` 与 `crates/ffi/**`，**未登记** `apps/mobile-android`、`apps/mobile-ios`；改动两目录走 fail-safe full tier；本轮**未修改** `paths.json` | 与基线一致；登记需由 CI owner 走 `test_ci.py` 选路测试覆盖 |
| G18 | UNTOUCHED（文档时间差仍在） | `docs/mobile-support.md` 仍被 `ci/jobs/tests/test_mobile_support.py` 钉死；`ci/jobs/policy/known-gaps.json` `MOBILE-NATIVE-SHELLS` 证据文案仍写 "`apps/mobile-ios` does not exist"，而工作树已有 `apps/mobile-ios/` 与 `apps/mobile-android/` 源码 | 台账/旧支持文档滞后于并行源码；按任务约束本轮不改该文档与测试，事实以本目录与 `release-manifest.md` 为准（源码在，但仍 unsupported、无 release 产物） |

### 本轮口径说明

- 上表「状态」只反映 **2026-12-12 本轮只读验证**；`PARTIAL` 表示有代码/测试/CI 产物等部分证据，
  但**缺少构建通过 + 端到端可用**的完整闭环，不得读作 REAL。
- 本轮 `scripts/qa/verify-all.sh` 会复跑 Rust、绑定、desktop-web、CI 测试与 Android/iOS 静态盘点；
  其 PASS/FAIL/SKIP 原始输出与日志目录见 `artifacts/agent-reports/qa-report.md`。
- 并行批次若在本附录之后继续改壳，上层合并时应在 `docs/architecture/current-state.md` / `roadmap.md`
  回填，而不是直接改写本表历史结论（旧 completion matrix 已随旧交付目录清理）。
