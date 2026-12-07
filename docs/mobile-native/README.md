# 原生移动端（Kotlin / Swift 壳 + 共享 Rust core）收口文档

> 状态：**不受支持（unsupported）**。原生壳**源码**已在并行创建，但截至 2026-12-07
> 尚未在任何 Android/iOS 工具链上编译出包、未真机验证、未签名、**不产出 APK/AAB/IPA**。
> 本目录只记录构建顺序、契约校验、缺口、产物清单与验收映射；**静态校验通过不等于移动端完成**。
> 发布支持状态以 `docs/mobile-support.md` 与 `ci/jobs/policy/mobile-support.json` 为准
> （`supported=false`、`release_targets=[]`、`shell=flutter-retired`、`native_shells=not-built`）。

本目录是 ADR-30（`docs/adr/ADR-30-native-mobile-shells.md`）的执行证据层。

## 1. 目录与所有权

| 路径 | 内容 | 本轮是否可写 |
|---|---|---|
| `apps/mobile-android/` | 原生 Android 壳（Kotlin + Compose，`com.wxlike.mobile`，minSdk 26 / target 35） | 否（并行代理所有，只读） |
| `apps/mobile-ios/` | 原生 iOS 壳（SwiftUI + XcodeGen，bundle `com.wxlike.mobile`，iOS 16+） | 否（并行代理所有，只读） |
| `crates/ffi/` | 共享 Rust core 的 uniffi 绑定源（`CoreHandle` / `EventSink` / `WxlikeClient`） | 否（并行代理所有，只读） |
| `contracts/mobile/` | `core-config.md`、`ffi-binding.md` 绑定契约 | 否（只读） |
| `scripts/mobile/` | 本轮新增：`verify-bindings.mjs`、`build-android-so.sh` | 是 |
| `ci/jobs/mobile-android/`、`ci/jobs/mobile-ios/` | 本轮新增的**非阻断** CI 片段 | 是 |
| `docs/mobile-native/` | 本目录四篇证据文档 | 是 |
| `apps/mobile/` | 已退役 Flutter 壳（ADR-29 D1），只读，不再是发布入口 | 否（只读） |

## 2. 构建顺序（Rust → 绑定 → 壳）

> 顺序不可颠倒：壳工程在 Gradle/Xcode 编译期直接消费 `crates/ffi/generated/` 下的绑定源码，
> 绑定缺失会在壳编译早期失败（Android `checkFfiBindings` 任务、iOS XcodeGen optional 源）。

### 步骤 0 — 共享 Rust core 与 UniFFI 绑定（双端通用）

```sh
# 在仓库根；cargo 若不在 PATH：export PATH="$HOME/.cargo/bin:$PATH"
bash crates/ffi/regenerate.sh debug
# 产物（gitignored，不提交）：
#   crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt
#   crates/ffi/generated/swift/wxlike_ffi.swift + wxlike_ffiFFI.h + wxlike_ffiFFI.modulemap
```

### 步骤 1 — 契约交叉校验（Linux/macOS 均可，本轮已真跑 PASS）

```sh
node scripts/mobile/verify-bindings.mjs                 # 先 cargo build + regenerate，再校验
node scripts/mobile/verify-bindings.mjs --skip-build    # 绑定已生成时只做静态校验
node scripts/mobile/verify-bindings.mjs --json          # 额外输出 JSON 报告
node scripts/mobile/verify-bindings.mjs --self-test     # 合成夹具自测（不碰 cargo）
```

校验三个维度：(a) 壳里 `dispatch("...")` 实参及 action 常量/`actionId` 中的 action 是否存在于
`crates/cmd`（`src/**/*.rs` 字面量 + `data/entries/*.json` 的 `command`）；(b) 壳引用的 FFI 类型
（`CoreHandle`/`EventSink`/`SessionInfo`/`WxlikeError` 等，Kotlin 错误名 `WxlikeException`）是否出现在
对应平台生成绑定；(c) 壳在 FFI 类型接收者（`handle: CoreHandle`、`client: WxlikeClient`）上调用的
core 方法是否存在于生成绑定。退出码：`0` 通过 / `1` 缺失或构建失败 / `3` 前置缺失（NOT_RUN，非假绿）。

### 步骤 2a — Android 交叉编译 `.so`（Linux 可跑）

```sh
bash scripts/mobile/build-android-so.sh --preflight   # 只输出 ready/missing（KEY=VALUE），exit 0
bash scripts/mobile/build-android-so.sh              # 工具链齐备时 cargo-ndk 编三 ABI
# 产物：target/mobile-native/android/jniLibs/<arm64-v8a|armeabi-v7a|x86_64>/libwxlike_ffi.so
```

需要：`cargo`、`cargo-ndk`、Android SDK + NDK（`ANDROID_HOME`）、三个 android rust target。
**APK 打包另需** JDK 17 + SDK platform/build-tools + 壳工程 Gradle wrapper（当前 `gradlew` 未提交）：

```sh
cd apps/mobile-android && ./gradlew assembleDebug     # 缺 wrapper/SDK 时 CI 走 skip+reason
```

### 步骤 2b — iOS XCFramework 与 App（仅 macOS）

```sh
# 方式 A（壳自带脚本，产物在 apps/mobile-ios/Frameworks/，gitignored）
bash apps/mobile-ios/scripts/build-rust.sh debug
bash apps/mobile-ios/scripts/make-xcframework.sh debug
# 方式 B（仓库级脚本，产物在 crates/ffi/generated/ios/，三 iOS target + lipo + xcodebuild）
bash scripts/build-ios.sh debug

# 生成 Xcode 工程并构建（无签名 debug）
brew install xcodegen
(cd apps/mobile-ios && xcodegen generate)
xcodebuild -project apps/mobile-ios/WxlikeMobile.xcodeproj -scheme WxlikeMobile \
  -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO build
```

需要：macOS、Xcode（`xcodebuild`）、iOS rust targets、`xcodegen`。当前仓库**无 `.xcodeproj`、
无 `Package.swift`、无 `.xcframework`**，故这些步骤在非 macOS 与缺件时一律 skip，不伪造产物。

## 3. CI 作业（非阻断，缺环境诚实 skip）

| 作业 | 片段 | runner | 真实执行 | 诚实 skip |
|---|---|---|---|---|
| `mobile-android` | `ci/jobs/mobile-android/job.yml` | `ubuntu-latest` | 绑定生成、`verify-bindings`、`cargo-ndk` 三 ABI（工具链齐备时） | `gradlew assembleDebug` 缺 wrapper/SDK 时 skip + `GITHUB_STEP_SUMMARY` 原因 |
| `mobile-ios` | `ci/jobs/mobile-ios/job.yml` | `ubuntu-latest`（刻意） | 绑定生成、`verify-bindings` | `xcodebuild`/`swift build`/xcframework 仅在 macOS + Xcode + 工程齐备时跑，否则 skip + reason |

两个作业**均未加入** `ci/jobs/policy/required-checks.json`，也不在 `gate.needs` 中；
`gate.py` 不评估它们，因此不会拖红必过门禁。作业头注释写明了「为什么现在不进门禁」与
「什么条件后进门禁」。新增/修改片段后须重生成：

```sh
python3 ci/jobs/compose.py --output-dir ci/jobs/generated
python3 ci/jobs/compose.py --check
python3 ci/jobs/audit/check_pins.py --pins-only
python3 -m unittest discover -s ci/jobs/tests
```

## 4. 当前环境限制（2026-12-07，Linux 云主机）

- 无 Android SDK/NDK/JDK、无 `cargo-ndk`、无 `apps/mobile-android/gradlew` → 未编 `.so`/APK。
- 非 macOS、无 Xcode → 未编 xcframework/IPA。
- 无真机/模拟器、无签名证书/keystore → 未做安装与真机验收。
- `cargo` 位于 `~/.cargo/bin`（Bash 需 `export PATH="$HOME/.cargo/bin:$PATH"`）。
- 本轮在本机真跑过：`cargo build -p wxlike-ffi --features bindgen` + `regenerate.sh debug`
  + `verify-bindings.mjs`（**RC=0**，43 壳文件、527 个命令、10 个派发 action、58 类型、101 方法全部命中）
  + `verify-bindings.mjs --check-exports`（**RC=0**，24 项 Round2 关键导出）。

## 5. 文档索引

- [`known-gaps.md`](./known-gaps.md) — 逐项缺口（工具链/真机/签名/推送/回调/密钥/501 等）与关闭条件。
- [`release-manifest.md`](./release-manifest.md) — 每个产物的 `built / not-built / blocked(reason)` 状态。
- [`acceptance-map.md`](./acceptance-map.md) — 旧 `docs/mobile-acceptance.md`（B1–B5/§1–10）到两壳页面/模块与证据命令的映射。
- 决策背景：[`../adr/ADR-30-native-mobile-shells.md`](../adr/ADR-30-native-mobile-shells.md)。
- 契约真相源（只读）：[`../../contracts/mobile/ffi-binding.md`](../../contracts/mobile/ffi-binding.md)、
  [`../../contracts/mobile/core-config.md`](../../contracts/mobile/core-config.md)。

## 6. 诚实边界

- `verify-bindings.mjs` 是**静态启发式**契约校验：它证明壳引用的 action/类型/方法在命令表与生成绑定中存在，
  **不证明** Kotlin/Swift 能编译、链接通过、运行时回调正确或真机可用。
- 任何 `not-built`/`blocked` 产物都不得在汇报或发布 manifest 中写成「已产出」。
- 静态检查、绑定生成、CI 片段都不是「移动端完成」；完成以 `acceptance-map.md` 中真机/签名/产物证据为准。
