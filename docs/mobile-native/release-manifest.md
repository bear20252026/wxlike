# 原生移动端 Release Manifest（产物状态清单）

> 盘点日期：2026-12-07（Linux 云主机，工作树含并行代理未跟踪的壳源码）。
>
> **状态口径（硬约束）**
> - `built`：在本仓库/本环境**真实生成并可复核**的产物（含 gitignored 的本地生成源码与校验报告）。
> - `not-built`：当前**不存在**该产物（缺工具链/未执行），**禁止写成"已产出"**。
> - `blocked(reason)`：需要签名/凭据/真机/外部服务等前置，当前被阻塞。
> - 本清单只描述**文件产物与证据**；`built` 不等于"可发布"，发布还需签名、真机与验收证据（见 `acceptance-map.md`）。
> - `crates/ffi/generated/` 与 `target/` 均被 `.gitignore` 忽略，**不提交**；干净检出必须按 `README.md` 步骤重新生成。

## 1. Android（`apps/mobile-android`，Kotlin + Compose，applicationId `com.wxlike.mobile`）

| 产物 | ABI / 变体 | 状态 | 期望位置 | 依据 / 备注 |
|---|---|---|---|---|
| `libwxlike_ffi.so` | arm64-v8a | **not-built** | `target/mobile-native/android/jniLibs/arm64-v8a/`（CI/脚本输出，不写壳目录） | 本机无 NDK/cargo-ndk；`build-android-so.sh --preflight` 报 `so_ready=0`；`apps/mobile-android/app/src/main/jniLibs/` 仅 `.gitkeep` |
| `libwxlike_ffi.so` | armeabi-v7a | **not-built** | `target/mobile-native/android/jniLibs/armeabi-v7a/` | 同上；`app/build.gradle.kts` `abiFilters` 含此 ABI |
| `libwxlike_ffi.so` | x86_64 | **not-built** | `target/mobile-native/android/jniLibs/x86_64/` | 同上（模拟器 ABI） |
| Debug APK | `app-debug.apk` | **not-built** | `apps/mobile-android/app/build/outputs/apk/debug/` | 无 `gradlew`/wrapper jar 且无 Android SDK；未执行 `assembleDebug` |
| Release APK（未签名） | `app-release-unsigned.apk` | **not-built** | `apps/mobile-android/app/build/outputs/apk/release/` | 未构建；release 开混淆但无签名配置 |
| Release APK（已签名） | `app-release.apk` | **blocked(无签名 keystore/secret，且未构建)** | 同上 | 需 `ANDROID_KEYSTORE_BASE64/PASSWORD/KEY_ALIAS/KEY_PASSWORD/CERT_SHA256`（`mobile-release` environment） |
| AAB | `app-release.aab` | **blocked(无签名 secret，且未构建)** | `apps/mobile-android/app/build/outputs/bundle/release/` | 旧 Flutter `android-release` job 已 `if:false` 退役；原生发布链未接 |
| 三 ABI `.so` 打包进 APK 的校验证据 | — | **not-built** | `mobile-evidence/android*.json` | 旧 `ci/jobs/mobile/check_apk.py` 面向 Flutter APK；原生壳需另立校验（当前无 APK 可校） |

## 2. iOS（`apps/mobile-ios`，SwiftUI + XcodeGen，bundle `com.wxlike.mobile`，iOS 16+）

| 产物 | 切片 / 变体 | 状态 | 期望位置 | 依据 / 备注 |
|---|---|---|---|---|
| `wxlike_ffi.xcframework` | device arm64 + simulator arm64/x86_64 | **not-built** | `apps/mobile-ios/Frameworks/wxlike_ffi.xcframework`（壳脚本）或 `crates/ffi/generated/ios/wxlike_ffi.xcframework`（仓库级 `scripts/build-ios.sh`） | 本机非 macOS、无 Xcode；`build-rust.sh`/`make-xcframework.sh` 非 Darwin 显式 exit 1；`find` 无 xcframework |
| 静态库 `libwxlike_ffi.a` | aarch64-apple-ios | **not-built** | `target/aarch64-apple-ios/<profile>/` | 需 macOS + iOS rust target |
| 静态库 `libwxlike_ffi.a` | aarch64-apple-ios-sim | **not-built** | `target/aarch64-apple-ios-sim/<profile>/` | 同上 |
| 静态库 `libwxlike_ffi.a` | x86_64-apple-ios（可选模拟器） | **not-built** | `target/x86_64-apple-ios/<profile>/` | `scripts/build-ios.sh` 三 target；壳脚本当前为 device+sim 两 target |
| Debug `.app`（无签名） | `WxlikeMobile.app` | **not-built** | Xcode DerivedData / `build/` | 无 `.xcodeproj`（仅 `project.yml`），未 `xcodegen generate`，无 Xcode |
| Debug IPA | `WxlikeMobile-debug.ipa` | **not-built** | `build/ios/ipa/` | 未构建；无工程/无 xcframework |
| Release IPA（已签名） | `WxlikeMobile.ipa` | **blocked(无 Apple 证书/provisioning profile/Team ID，且未构建)** | `build/ios/ipa/` | 需 `APPLE_CERTIFICATE_BASE64/PASSWORD/PROVISIONING_PROFILE_BASE64/TEAM_ID`；旧 `ios-release` job 已 `if:false` |
| 签名/描述文件校验证据 | — | **not-built** | `mobile-evidence/ios-release.json` | 旧 `ci/jobs/mobile/check_ipa.py` 面向 Flutter IPA；原生需另立 |

## 3. 绑定源码与静态校验（**非发布二进制产物**，gitignored）

| 产物 | 状态 | 位置 | 依据 / 备注 |
|---|---|---|---|
| Kotlin UniFFI 绑定 | **built（本地生成，不提交）** | `crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt`（198327 B / 5296 行，Round2） | `regenerate.sh debug` 生成；`.gitignore` 忽略 `crates/ffi/generated/` |
| Swift UniFFI 绑定源码 | **built（本地生成，不提交）** | `crates/ffi/generated/swift/wxlike_ffi.swift`（158088 B / 4475 行，Round2） | 同上 |
| Swift C 头 | **built（本地生成，不提交）** | `crates/ffi/generated/swift/wxlike_ffiFFI.h`（49466 B / 1109 行，Round2） | 同上 |
| Swift C 模块映射 | **built（本地生成，不提交）** | `crates/ffi/generated/swift/wxlike_ffiFFI.modulemap`（136 B / 6 行） | 同上 |
| FFI 导出普查（Round2） | **built（工具证据，非移动产物）** | `node scripts/mobile/verify-bindings.mjs --check-exports` | 24 项（12 个符号 × Kotlin/Swift）RC=0：`CoreHandle/EventSink/WxlikeClient/OutboxSummary` 与 `set_token/clear_token/open_with_secrets/outbox_status/outbox_flush/outbox_retry/outbox_drop/media_upload_part` 均在生成绑定 |
| 契约静态校验报告 | **built（工具证据，非移动产物）** | 终端输出 / `node scripts/mobile/verify-bindings.mjs --json` | Round2 完整跑通 RC=0：43 壳文件、527 个 cmd action、10 个派发 action、58 个类型、101 个方法全部命中；**不替代编译与真机** |
| `target/debug/libwxlike_ffi.so`（Linux host） | **built（宿主构建副产物，非移动产物）** | `target/debug/libwxlike_ffi.so`（约 156 MB） | 仅为 `cargo build -p wxlike-ffi --features bindgen` 的 Linux 宿主库；**不是** Android ABI `.so`，不得计入 Android manifest |

## 4. 真机 / 发布证据

| 证据 | 状态 | 备注 |
|---|---|---|
| Android 真机/模拟器安装与运行记录 | **not-built** | 无设备矩阵；`MOBILE-DEVICE-EVIDENCE` open |
| iOS 真机/模拟器安装与运行记录 | **not-built** | 同上 |
| EventSink 回调真机到达证据 | **not-built** | 仅 Rust 侧 `crates/ffi/tests/event_sink.rs` 与静态校验 |
| 推送（FCM/APNs）证据 | **not-built** | 两壳未接入推送（见 `known-gaps.md` G9） |
| 签名证书指纹 / apksigner·codesign 校验 | **blocked(无签名 secret)** | 发布前必须补齐并绑定到本 manifest |
| 发布 release manifest（supported_targets） | **not-built** | `ci/jobs/policy/mobile-support.json` 仍 `supported=false`、`release_targets=[]` |

## 5. 分布小结（关键项，不写百分比）

- **built**：4 个 gitignored 的本地绑定源文件（Round2：kt 5296 行 / swift 4475 行 / h 1109 行 / modulemap 6 行）+ 静态契约校验、`--check-exports` 导出普查与自测证据；另有 Linux host 调试 `.so`（明确排除出移动产物）。
- **not-built**：Android 三 ABI `.so`、debug APK、AAB（未签名）、iOS xcframework、iOS 静态库、debug `.app`/IPA、全部真机与推送证据。
- **blocked(reason)**：Android 签名 release APK/AAB、iOS 签名 release IPA（缺签名凭据，且本身尚未构建）。
- **没有任何 APK/AAB/IPA/xcframework 被产出**；任何把上述 `not-built/blocked` 项写成"已产出"的表述都违反本仓库诚实口径。

## 6. 复现命令（按平台，详见 `README.md`）

```sh
# 通用：Rust + 绑定 + 契约校验（本轮在 Linux 跑通）
export PATH="$HOME/.cargo/bin:$PATH"
bash crates/ffi/regenerate.sh debug
node scripts/mobile/verify-bindings.mjs --skip-build

# Android（需 Linux + SDK/NDK + cargo-ndk；APK 另需 gradlew + JDK）
bash scripts/mobile/build-android-so.sh --preflight
bash scripts/mobile/build-android-so.sh
(cd apps/mobile-android && ./gradlew assembleDebug)   # 当前因缺 wrapper/SDK 而 skip

# iOS（仅 macOS + Xcode + xcodegen）
bash apps/mobile-ios/scripts/build-rust.sh debug
bash apps/mobile-ios/scripts/make-xcframework.sh debug
(cd apps/mobile-ios && xcodegen generate)
xcodebuild -project apps/mobile-ios/WxlikeMobile.xcodeproj -scheme WxlikeMobile \
  -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO build
```

## 7. 进入发布 manifest 的前置条件

1. 对应 runner 上真实产出本清单第 1/2 节的二进制与包，并由 CI `mobile-android`/`mobile-ios` job 留痕；
2. 签名链与证书指纹齐备，`mobile-support.json` 与 `docs/mobile-support.md` 按流程改为 supported；
3. `acceptance-map.md` 中 B1–B5 与原生专属 N1–N5 的 `unverified` 项被真机/签名证据替换；
4. 每个发布产物绑定测试证据、版本号与签名指纹（参照旧 `ci/jobs/mobile/check_apk.py`/`check_ipa.py` 的校验思路，原生壳需另立校验器）。
