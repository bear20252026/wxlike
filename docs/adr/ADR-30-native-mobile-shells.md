# ADR-30：移动端原生 Kotlin/Swift 壳 + 共享 Rust core（构建 / CI / 契约 / 证据收口）

- 状态：**Accepted（决策锁定）**。原生壳 `apps/mobile-android`、`apps/mobile-ios`
  与 `contracts/mobile` 由并行代理创建中；本 ADR 固化目录、绑定、产物、CI 与证据口径，
  **不声称壳已构建通过或已真机验证**。当前产物状态以
  [`docs/mobile-native/release-manifest.md`](../mobile-native/release-manifest.md) 为准。
- 日期：2026-12-07
- 取代 / 承接：承接 **ADR-29（2026-11-15，D1「−Dart」、D3 EventSink 回调）**；
  ADR-29 决定方向（弃 Flutter/Dart、走官方 Kotlin/Swift 后端），本 ADR 把该方向在
  仓库内的**目录、绑定、构建产物、CI 门禁与验证边界**固定下来。ADR-11（Flutter 统一基座）
  已被 ADR-29 取代，本 ADR 不重新开放该决策。

## 1. 背景

1. 第三方 `uniffi-bindgen-dart 0.2.0` 无法为 `EventSink` 回调接口生成可编译的 Dart
   （把回调对象当 `int`）。ADR-29 D1 因此把 Flutter 壳从 CI/发布链退役：
   `flutter`、`android`、`ios`、`android-release`、`ios-release` 五个作业以
   `if: false` 登记在 [`ci/jobs/policy/disabled-jobs.json`](../../ci/jobs/policy/disabled-jobs.json)，
   `apps/mobile` 冻结为**只读历史参考壳**，不再是 native parity 证据。
2. 共享 Rust 核心已经存在：`crates/ffi`（crate 名 `wxlike-ffi`）通过 UniFFI 暴露
   `CoreHandle` / `EventSink` / `SessionInfo` / `WxlikeError` 等类型；
   `crates/ffi/regenerate.sh` 默认只生成官方 Kotlin + Swift 绑定（Dart 需显式 `--dart`）。
3. 原生壳与绑定工程由并行代理落地：`apps/mobile-android/**`（Kotlin）、
   `apps/mobile-ios/**`（Swift）、`crates/ffi/**` + `contracts/mobile/**`（uniffi 绑定与契约）。
   本轮只做构建 / CI / 契约校验 / 证据收口，**不修改这三个目录**。
4. 仓库既有诚实范式：缺 SDK/凭据/平台时本地脚本以 exit 3（`FAIL_WITH_REASON` /
   `NOT_RUN`）退出，CI 用条件步骤 + 缺口记录步骤显式 skip 并写 reason，
   绝不把没跑的构建标成 success（见 `ci/run-local-gates.sh`、`ci/run-cross-builds.sh`、
   `ci/jobs/mobile/job.yml` 的 iOS precondition 写法）。

## 2. 决策

### 2.1 壳目录与所有权

- Android 原生壳：`apps/mobile-android/`（Kotlin + Gradle，包名以壳工程为准）。
- iOS 原生壳：`apps/mobile-ios/`（Swift + Xcode 工程；Swift 源码 target 与
  `wxlike_ffi.xcframework` binary target 分离）。
- 共享核心：`crates/ffi`（`wxlike-ffi` cdylib/staticlib）+ `crates/cmd`（命令唯一落点）
  + `crates/core` / `crates/client*`。壳**不得**绕过 `crates/cmd` 的 Policy 自行拼 URL。
- `apps/mobile/`（Flutter 退役壳）保持只读，仅作历史验收记录与 ADR-29 之前的证据，
  不参与新原生构建，也不得在文档中被写成原生 parity。

### 2.2 绑定：UniFFI 官方 Kotlin / Swift 后端

- 绑定生成入口固定为 `bash crates/ffi/regenerate.sh debug|release`：
  - Kotlin → `crates/ffi/generated/kotlin/`（gitignore 产物，不手改）；
  - Swift → `crates/ffi/generated/swift/`（含 `wxlike_ffi.swift`、`wxlike_ffiFFI.h`、
    `wxlike_ffiFFI.modulemap`）；
  - Dart 仅在显式 `--dart` 时生成，且在第三方生成器恢复 EventSink 支持前不可用。
- 生成绑定是**生成物**：壳工程只消费，不编辑；接口形状以 `crates/ffi/src` 编译产物为准。

### 2.3 回调：CoreHandle + EventSink，poll 兜底

- 原生壳通过 `CoreHandle` 调用核心：`open(configJson)`、`dispatch(requestJson)`、
  `poll(timeoutMs)`、`subscribe(sink)`、`cancel(requestId)`、`pending()`、`dispose()`。
- 实时事件走 `EventSink` 回调（`subscribe`）；回调由每个 sink 一条专用分发线程触发，
  不在 Rust 发送工作线程上同步执行，慢回调不反向阻塞发送路径。`poll` 保留为兜底，
  结果扇出（既进 poll 队列也推回调）。
- 销毁后 `dispatch` 报 `disposed`、`poll` 返回空、`subscribe` 不再投递晚到事件；
  panic 不跨 FFI 展开（`catch_unwind` → `WxlikeError`）。
- 壳侧必须实现 `EventSink` 并在页面生命周期内注册/注销；**回调线程模型与真机到达率
  尚未验证**（见 known-gaps）。

### 2.4 构建产物与输出位置

- Android：`cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64` 交叉编译
  `libwxlike_ffi.so`。CI/脚本输出到仓库内 **`target/mobile-native/android/jniLibs/`**
  （gitignore 的 `target/`），**不写入**并行代理拥有的 `apps/mobile-android/**`；
  壳工程在自己的 Gradle 构建里把 `.so` 放进 `jniLibs` 或通过依赖引入。
- iOS：`bash scripts/build-ios.sh release`（仅 macOS）产出
  `crates/ffi/generated/ios/wxlike_ffi.xcframework`（真机 arm64 + 模拟器 fat 库），
  Swift 绑定在 `crates/ffi/generated/swift/`；XCFramework 的 `-headers` 只放 C 头与
  modulemap，Swift 源码由壳工程源码 target 编译。
- 发布物（APK/AAB/IPA、签名、符号、证书指纹）**本轮一律不产出、不伪造**；
  状态逐项登记在 [`release-manifest.md`](../mobile-native/release-manifest.md)。

### 2.5 契约校验器

- 新增 [`scripts/mobile/verify-bindings.mjs`](../../scripts/mobile/verify-bindings.mjs)：
  1. 真实执行 `cargo build -p wxlike-ffi --features bindgen` 与
     `crates/ffi/regenerate.sh debug`（`--skip-build` 可跳过，供 CI 在已生成后复跑）；
  2. 从 `apps/mobile-android/**/*.kt`、`apps/mobile-ios/**/*.swift` 提取
     `dispatch("<action>")` 的 action 字符串，逐一核对是否存在于 `crates/cmd/**/*.rs`；
  3. 提取壳引用的 FFI 类型（`CoreHandle` / `EventSink` / `SessionInfo` / `WxlikeError`
     及 `crates/ffi/src/lib.rs` 导出的其余类型）与 core 方法（`dispatch/poll/subscribe/
     cancel/pending/dispose/open` 等），逐一核对是否出现在生成的 Kotlin/Swift 绑定中；
  4. 输出缺失清单并以非 0 退出；壳目录尚未创建时以明确退出码 3（NOT_RUN）退出，不崩栈。
- 该校验是**静态契约交叉检查**，不替代 `gradlew assembleDebug` / `xcodebuild` 的真实编译，
  也不证明运行时行为。

### 2.6 CI 作业与门禁边界

- 新增片段 [`ci/jobs/mobile-android/job.yml`](../../ci/jobs/mobile-android/job.yml) 与
  [`ci/jobs/mobile-ios/job.yml`](../../ci/jobs/mobile-ios/job.yml)（job id `mobile-android` /
  `mobile-ios`），由 `ci/jobs/compose.py` 合成进 `ci.yml`。
- **不加入** `ci/jobs/policy/required-checks.json`，不被 `gate` 依赖：原生工程尚未
  真机构建、未签名、无真机证据，不能成为必过门禁。
- Android（ubuntu-latest）：绑定生成、`verify-bindings`、`cargo ndk` 交叉编译在工具链
  齐备时为真实步骤；`./gradlew assembleDebug` 缺 SDK/NDK/壳时**步骤级 skipped 并写 reason**，
  不标 success。iOS（macos-latest）：`xcodebuild` / `swift build` / XCFramework 打包仅在
  macOS + Xcode + 壳工程齐备时真实执行，否则 skipped + reason；非 macOS 本地运行由
  `scripts/build-ios.sh` 以非 0 退出并打印原因。
- 作业头注释写明「为什么现在不进门禁 / 什么条件后进门禁」。

### 2.7 证据与文档

- [`docs/mobile-native/`](../mobile-native/) 汇总：
  - `README.md`：目录、构建顺序（Rust → 绑定 → 壳）、三条命令、当前环境限制；
  - `known-gaps.md`：无 SDK/NDK/Xcode、未真机、未签名、未产 APK/IPA、provider 仍 501、
    事件回调未真机验证等逐项缺口；
  - `release-manifest.md`：每个产物 `built / not-built / blocked(reason)`，没有的一律
    `not-built`，禁止写「已产出」；
  - `acceptance-map.md`：把 `docs/mobile-acceptance.md` 条目映射到两个壳的页面/模块与
    证据（代码路径 + 可执行命令），无法验证的写 `unverified(reason)`。

## 3. 验证边界（本 ADR 不声称什么）

- 不声称 `apps/mobile-android` / `apps/mobile-ios` 已存在或可编译；本轮结束时若目录未就绪，
  `verify-bindings.mjs` 结果为「待跑」。
- 不声称产出任何 `libwxlike_ffi.so`（Android ABI）、`.xcframework`、APK/AAB/IPA；
  本机无 Android SDK/NDK、无 macOS/Xcode、无签名密钥。
- 不声称 EventSink 回调在真机到达、重连、推送、后台保活、弱网补发等运行时行为成立；
  这些属于 `docs/mobile-acceptance.md` 与 `known-gaps.md` 的未验证项。
- 静态契约校验通过 ≠ 移动端完成；它只证明「壳里写的 action / FFI 符号在 Rust 命令表与
  生成绑定里找得到」。

## 4. 后果

- 正面：移动端有了唯一的原生壳目录、绑定后端、产物位置、契约校验器与诚实 CI 形态；
  退役的 Flutter 作业与新原生作业并存且不混淆（旧作业 `if:false` + 台账，新作业非阻断 +
  步骤级 skip）。
- 代价 / 约束：`verify-bindings.mjs` 的方法提取基于接收者命名与已知 CoreHandle 方法集的
  静态启发式，不是完整类型检查；壳工程落地后若引入新的 FFI 调用形态，需要同步扩充提取规则。
  新壳目录 `apps/mobile-android/**`、`apps/mobile-ios/**` 尚未登记进
  `ci/jobs/policy/paths.json` 的 `mobile` 选路（当前未识别路径 fail-safe 为 full tier），
  壳落地后应补选路映射并跑 `ci/jobs/tests/test_ci.py`。

## 5. 进入必过门禁（gate）的条件

1. `apps/mobile-android` 与 `apps/mobile-ios` 壳工程在对应 runner 上真实构建通过
   （Android `assembleDebug`/`assembleRelease`、iOS `xcodebuild`/XCFramework），
   且 `verify-bindings.mjs` 在 CI 绿；
2. 产出可核验的 unsigned 产物与符号，并在 `release-manifest.md` 把对应行从
   `not-built/blocked` 改为 `built`（附路径、sha256、构建命令）；
3. 签名发布链（Android keystore、Apple 证书/描述文件）与真机证据（冷启动、推送、
   重连、弱网补发、后台保活、升级保留缓存）齐备，`MOBILE-DEVICE-EVIDENCE` /
   `MOBILE-NATIVE-SHELLS` 缺口关闭；
4. 从 `disabled-jobs.json` 删除旧 Flutter 作业条目，把 `ci/jobs/policy/mobile-support.json`
   改为 supported，并把 `mobile-android` / `mobile-ios` 加入 `required-checks.json` 与
   `gate` 依赖；在此之前它们保持非阻断。

## 6. 参考

- ADR-29 D1/D3：`docs/mobile-support.md`、`ci/jobs/policy/disabled-jobs.json`、
  `crates/ffi/src/core_handle.rs`（EventSink 与分发线程注释）。
- ADR-11（已被取代）：`docs/archive/master-blueprint.md` 第 367 行修订标注。
- 绑定生成：`crates/ffi/regenerate.sh`、`crates/ffi/Cargo.toml`。
- iOS 打包：`scripts/build-ios.sh`（macOS only）。
- 契约校验：`scripts/mobile/verify-bindings.mjs`。
- CI 片段：`ci/jobs/mobile-android/job.yml`、`ci/jobs/mobile-ios/job.yml`、
  `ci/jobs/workflows/ci.workflow.yml`。
- 证据文档：`docs/mobile-native/README.md`、`known-gaps.md`、`release-manifest.md`、
  `acceptance-map.md`。
- 历史真机验收（Flutter 壳，仅作回归参照）：`docs/mobile-acceptance.md`。
