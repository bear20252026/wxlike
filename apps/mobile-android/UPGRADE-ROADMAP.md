# Android 线升级路线图与官方兼容矩阵（Kotlin / AGP / Gradle / SDK / Compose）

- 分支：`up-android`（worktree：`/home/user/Doubao/chats/38455306599034882/wt/up-android`）
- 起点：`230a187ebc862a7f3a75ec5ed349863f75afc83c`（`origin/main`）
- 域：`apps/mobile-android/**`（本仓唯一活跃 Android Gradle 工程，原生 Kotlin + Compose）
- 日期：2026-12-18

> 本文档是 `up-android` 线的**结论与路线图**。本 PR **不直接改动任何 Gradle 版本声明**，
> 原因见 §4（活跃 CI 门禁锁定旧工具链 + Kotlin/AGP 最低版本耦合 + 本机不可构建）。
> 台账见同目录 [`UPGRADE-LEDGER.md`](./UPGRADE-LEDGER.md)。

---

## 1. 事实校正（与任务书/编排侧旧信息的差异，均已在 230a187 复核）

1. **工程形态**：任务书称"`apps/mobile` 是 Flutter 工程、`apps/mobile/android` 是其宿主、
   无 Compose、SDK 全由 Flutter 注入"。实测 `230a187`：
   - `apps/mobile/` **不存在**；旧 Flutter 壳已 `git mv` 到 `archive/flutter-mobile/`（只读归档，不参与构建）。
   - 活跃工程是 **`apps/mobile-android/`**：原生 Kotlin + Jetpack Compose，
     `settings.gradle.kts` 仅声明 `com.android.application` / `org.jetbrains.kotlin.android` /
     `org.jetbrains.kotlin.plugin.compose`，**无任何 Flutter 插件**；
     `app/build.gradle.kts` 显式写死 `compileSdk=35`、`targetSdk=35`、`minSdk=26`，
     并已声明 Compose BOM `2024.12.01`、activity-compose `1.9.3`、lifecycle `2.8.7`、
     coroutines-android `1.9.0`。
2. **CI 并未停用 Android 构建**（编排侧二次提示称 `ci/jobs/mobile/job.yml` 第 8 行 `if: false`）：
   - 在 `230a187`，`ci/jobs/mobile/job.yml` 只有 8 行、内容为 `jobs: {}`（注释：Flutter
     作业于 P2-8 / 2026-12-15 删除，随 `apps/mobile` 迁入 `archive/flutter-mobile`）；
     `ci/jobs/mobile-release/job.yml` 同为 `jobs: {}`（9 行）。
   - 编排侧引用的 `if: false` 原文出自**落后的本地主仓 `13a72f9`**：
     `git -C /home/user/wxlike show 13a72f9:ci/jobs/mobile/job.yml` 可见第 8 行 `if: false`
     与 Flutter 3.47 / android-36 注释。该提交落后 `origin/main` 多个迁移提交，**不是本线基线**。
   - `230a187` 的**活跃硬门禁**是 `ci/jobs/mobile-android/job.yml`（222 行）：
     已列入 `ci/jobs/policy/required-checks.json` 的 `required`，并被
     `ci/jobs/audit/job.yml` 的 `gate.needs` 聚合；它在 PR 上真实执行
     `./gradlew testDebugUnitTest`（硬断言 tests>0）与 `./gradlew assembleDebug`
     （硬断言 APK 存在且含三 ABI `.so`）。`.github/workflows/mobile-apk.yml`
     在 push main / workflow_dispatch 时构建并签名 release APK。
3. **本机不可构建**：JDK 仅 11、无 `gradle`/`flutter`、无 Android SDK/NDK、`ANDROID_HOME` 未设
   （证据见 §7）。因此本线所有版本改动**无法在本机编译验证**，唯一构建验证方是 CI；
   而 CI 当前锁定 JDK17 + platforms;android-35 + build-tools;35.0.0 + NDK27.2 + Gradle 8.11.1。

---

## 2. 目标版本 vs 实际落地偏差表

| 项 | 用户目标 | 230a187 现状 | 本 PR 落地 | 偏差 / 阻塞 |
|---|---|---|---|---|
| Kotlin Gradle Plugin | 2.5.0 | 2.0.21（根 `build.gradle.kts` L4/L6） | **不变** | Kotlin 2.5.0 要求 **AGP ≥ 8.8.2**（§3），当前 AGP 8.7.3 不满足，须与 AGP 同批升级 |
| Android Gradle Plugin | 9.5.3 | 8.7.3（根 `build.gradle.kts` L3） | **不变** | AGP 9.5 最低 Gradle 9.6.0、JDK 17、Build Tools 36.0.0、最高 API 37；CI 现锁 Gradle 8.11.1 / build-tools 35.0.0 / platform-35（§6） |
| Gradle wrapper | 9.9.4 | 8.11.1（`gradle/wrapper/gradle-wrapper.properties` L15） | **不变** | 需与 AGP 9.5.3 同批；`mobile-apk.yml` 还显式安装 Gradle 8.11.1（gov 域） |
| compileSdk | 37 | 35（`app/build.gradle.kts` L56） | **不变** | CI 仅安装 `platforms;android-35`，升 37 须先改 gov 域 CI（§6） |
| targetSdk | 37 | 35（`app/build.gradle.kts` L61） | **不变** | 同上；targetSdk 37 行为变更需阶段 3 回归 |
| Compose BOM | 2026.12.00 | 2024.12.01（L184） | **不变** | 随 compileSdk 37 / Kotlin 2.5 批次升级；BOM 2026.12.00 映射 Compose 1.13.x（§3） |
| activity-compose | 1.13.0 | 1.9.3（L188） | **不变** | 随 SDK37 批次；1.13.0 稳定版已发布（§3） |
| lifecycle（runtime/viewmodel/compose） | 2.11.1 | 2.8.7（L189–191） | **不变** | 随 SDK37 批次；2.11.1 稳定版已发布（§3） |
| kotlinx-coroutines-android | 1.11.0 | 1.9.0（L199） | **不变** | 纯 Kotlin/Android 库、不强制 compileSdk37（当前 minSdk=26 充裕，具体最低 minSdk 以 1.11.0 官方说明为准）；技术上可独立升，但本机无法验证、且与统一批次分离会增加 CI 往返，本 PR 不单独改动，留待 CI 解锁后统一批次 |
| minSdk | （未指定，保持） | 26（L60） | 不变 | 目标未要求改 minSdk；activity/lifecycle 新版最低 minSdk 需在阶段 2 按官方说明复核（当前 26 充裕） |
| Java / JVM target | （未指定，保持 17） | Java 17（L128–129）、`jvmTarget="17"`（L133） | 不变 | AGP 9.5 最低 JDK 17，CI Temurin 17 可满足，无需升 JDK 21 |

> 说明：本 PR 为**零 manifest 改动**的"事实 + 台账 + 路线图"批次。所有目标版本均已在官方源
> 确认真实存在（§3），不存在"目标版本不存在需取最高稳定版"的情况；不落地的原因是
> **兼容耦合 + 活跃 CI 门禁 + 本机不可构建**（§4），而非版本缺失。

---

## 3. 官方兼容矩阵（逐字抄录 / 官方源核对，2026-12-18）

### 3.1 AGP 9.5 兼容矩阵（官方发布说明）

来源：**Android Gradle plugin 9.5.0 (October 2026) — Compatibility**，
`https://developer.android.google.cn/studio/releases/gradle-plugin?hl=en`
（`developer.android.com/studio/releases/gradle-plugin` 的 google.cn 镜像；本机
developer.android.com 被阻断，故用镜像并标注。页面 Last updated 2026-12-16 UTC，
内容含 9.5.3 Fixed Issues 小节，适用于 9.5.x）。

原文要点（逐字）：

> "The maximum API level that Android Gradle plugin 9.5 supports is API level 37."

| 项 | Minimum version | Default version | 备注 |
|---|---|---|---|
| Gradle | **9.6.0** | 9.6.0 | 见 updating Gradle |
| SDK Build Tools | **36.0.0** | 36.0.0 | Install or configure SDK Build Tools |
| NDK | N/A | **28.2.13676358** | Install or configure a different NDK |
| JDK | **17** | 17 | 见 setting the JDK version |

- AGP 9.5.3 制品存在：`https://dl.google.com/dl/android/maven2/com/android/tools/build/gradle/9.5.3/gradle-9.5.3.pom`（HTTP 200）；
  maven-metadata 中 `9.5.3` 为无后缀稳定版（`https://dl.google.com/dl/android/maven2/com/android/tools/build/gradle/maven-metadata.xml`）。
- 目标 Gradle **9.9.4 ≥ 9.6.0**，满足 AGP 9.5 最低要求；Gradle 9.9.4 为当前 current
  （`https://services.gradle.org/versions/current`，buildTime 2026-12-10）。

### 3.2 Kotlin 2.5.0 兼容要求

来源：**Kotlin 2.5.0 What's New**，`https://kotlinlang.org/docs/whatsnew25.html`。

原文要点（逐字）：

> "Gradle Kotlin 2.5.0 is fully compatible with Gradle 8.14 through 9.8.1. You can also use
> Gradle versions up to the latest Gradle release. However, be aware that doing so may result
> in deprecation warnings, and some new Gradle features might not work."

> "Minimum supported AGP version bumped to 8.8.2 — Starting with Kotlin 2.5.0, the minimum
> supported Android Gradle plugin version is 8.8.2."

- Kotlin 2.5.0 制品：Maven Central `org.jetbrains.kotlin:kotlin-gradle-plugin:2.5.0`
  （`https://repo.maven.apache.org/maven2/org/jetbrains/kotlin/kotlin-gradle-plugin/maven-metadata.xml`，
  latest/release=2.5.0；POM HTTP 200）。
- 推论：**Kotlin 2.5.0 不能与当前 AGP 8.7.3 同批使用**（8.7.3 < 8.8.2）；必须与 AGP ≥8.8.2
  （目标 9.5.3）一起升级。Gradle 9.9.4 超出"fully compatible"区间上限 9.8.1，但官方允许
  用到最新版（可能有 deprecation 警告）；阶段 2 需在 CI 实测确认无阻断。

### 3.3 Compose BOM 2026.12.00 与 androidx 版本

- Compose BOM 映射页：**Compose BOM mapping**，
  `https://developer.android.google.cn/jetpack/compose/bom/bom-mapping?hl=en`（google.cn 镜像）。
  `2026.12.00` 在映射表中（如 `androidx.compose.animation:animation 1.13.1`）。
- BOM 制品：`https://dl.google.com/dl/android/maven2/androidx/compose/compose-bom/2026.12.00/compose-bom-2026.12.00.pom`（HTTP 200）；
  maven-metadata latest/release=`2026.12.00`。
- activity-compose 1.13.0 稳定版：
  `https://dl.google.com/dl/android/maven2/androidx/activity/activity-compose/maven-metadata.xml`
  含 `<version>1.13.0</version>`；发布说明
  `https://developer.android.google.cn/jetpack/androidx/releases/activity?hl=en`（1.13.0 已发布）。
- lifecycle-runtime-ktx 2.11.1 稳定版：
  `https://dl.google.com/dl/android/maven2/androidx/lifecycle/lifecycle-runtime-ktx/maven-metadata.xml`
  含 `<version>2.11.1</version>`；发布说明
  `https://developer.android.google.cn/jetpack/androidx/releases/lifecycle?hl=en`
  （lifecycle-* 稳定版 2.11.1，页面 Last updated 2026-12-16）。
- kotlinx-coroutines-core 1.11.0：
  `https://repo.maven.apache.org/maven2/org/jetbrains/kotlinx/kotlinx-coroutines-core/maven-metadata.xml`
  latest/release=`1.11.0`。
- SDK 37 平台与构建工具：`https://dl.google.com/android/repository/repository2-3.xml`
  中 `platforms;android-37`（7 处）与 `build-tools;37.0.0`（3 处）均存在；
  注意 AGP 9.5 默认 Build Tools 为 **36.0.0**（§3.1），37.0.0 亦已发布但非 AGP 默认。

### 3.4 Gradle 9.x 升级指南

- **Upgrading your build from Gradle 8.x to 9.0**：
  `https://docs.gradle.org/current/userguide/upgrading_version_9.html`
  （Gradle 9 移除/变更 API、配置缓存、任务依赖等迁移要点；阶段 2 升 wrapper 时须逐条核对）。
- Gradle 9.9.4 发行版：`https://services.gradle.org/distributions/gradle-9.9.4-bin.zip`
  （`https://services.gradle.org/versions/current` 标记 current=true）。

---

## 4. 为什么本 PR 不直接升到 AGP 9.5.3 / Gradle 9.9.4 / SDK 37（策略 (b)）

编排侧给出 (a) 安全对齐 或 (b) 只出矩阵+路线图 二选一。实测后选 **(b)**，理由：

1. **活跃 CI 门禁会直接变红，违反"gate 必绿、不加豁免"**。`mobile-android` 是 required
   硬门禁（§1.2），其 `ci/jobs/mobile-android/job.yml` 只安装 `platforms;android-35` /
   `build-tools;35.0.0` / `ndk;27.2.12479018`，并用 `./gradlew` 构建。若本 PR 把
   `compileSdk=37`、AGP 9.5.3、Gradle 9.9.4 落地：
   - 缺 `platforms;android-37` → AGP 报 "Failed to find target android-37"，`assembleDebug` 失败；
   - AGP 9.5 默认 Build Tools 36.0.0，CI 仅装 35.0.0 → 构建工具版本不满足；
   - `mobile-apk.yml`（release）还显式安装 Gradle 8.11.1 并调用全局 `gradle`，与 wrapper 9.9.4 不一致。
   这些 CI/工作流/脚本属于 **gov 线域（`ci/**`、`.github/**`、`scripts/**`）**，本线无权修改，
   不能在同一 PR 内同步；强行升级只会让 required `gate` 变红。
2. **Kotlin 2.5.0 与当前 AGP 8.7.3 不兼容**（§3.2，最低 AGP 8.8.2），无法只升 Kotlin 单插件。
3. **本机零构建能力**（§7），无法在提交前验证 AGP/Gradle/Compose 升级的编译与资源链接；
   唯一构建方 CI 又被旧工具链锁定，形成"本机不能验、CI 不能跑新栈"的死锁，必须先由 gov 线
   解锁 CI（§6 阶段 1），再由 android 线在同一批次落地（阶段 2）。
4. 任务书列举的"安全对齐"项在本工程**大多已就位或不适用**：
   - `compileSdk/targetSdk` 已在 `app/build.gradle.kts` **显式声明**（35），不存在"覆盖 Flutter
     注入值"的问题（本工程无 Flutter）；
   - `settings.gradle.kts` 的 `pluginManagement` 只声明仓库、**无版本号**（版本在根
     `build.gradle.kts`），无需改；
   - `gradle.properties` 现无 AGP 9 专属开关；在 AGP 8.7.3 上预先写入 AGP 9 开关属于未验证改动，
     且 AGP 9 迁移项须按 §3.4 指南在阶段 2 统一处理；
   - wrapper 8.11.1 与当前 AGP 8.7.3 / CI 一致，无独立升级理由。

因此本 PR 的最小充分集合 = **事实校正台账 + 官方矩阵 + 分阶段路线图 + 跨域精确交接**，
不制造无法验证且会染红门禁的 manifest 改动。

---

## 5. 分阶段升级路线图

### 阶段 0（本 PR，android 线，已完成）

- 新增 `apps/mobile-android/UPGRADE-LEDGER.md`（7 个候选文件实测台账）。
- 新增本文件 `apps/mobile-android/UPGRADE-ROADMAP.md`（矩阵 + 路线图 + 交接）。
- **零 Gradle manifest 改动**，docs-only，不影响 `mobile-android` 门禁。

### 阶段 1（gov 线前置，必须先合；域：`ci/**`、`.github/**`、`scripts/**`）

按 §6 精确 diff 把 CI 工具链升到 AGP 9.5.3 矩阵：JDK 17（保留）、`platforms;android-37`、
`build-tools;36.0.0`（AGP 9.5 默认）、`ndk;28.2.13676358`、Gradle 9.9.4（wrapper 或显式安装）。
**先让 CI 能跑新栈**，再进入阶段 2。gov 线不得改门禁判定/加豁免，只升级工具链版本与安装步骤。

### 阶段 2（android 线，CI 解锁后；域：`apps/mobile-android/**`）

在同一 PR / 同一批次内完成（避免半批状态）：

1. 用官方方式重新生成 wrapper（**不手改/伪造 jar**）：
   `cd apps/mobile-android && gradle wrapper --gradle-version 9.9.4 --distribution-type bin`，
   提交 `gradlew`、`gradlew.bat`、`gradle/wrapper/gradle-wrapper.jar`、`gradle-wrapper.properties`。
2. 根 `build.gradle.kts`：`com.android.application` 8.7.3 → **9.5.3**；
   `org.jetbrains.kotlin.android` 与 `org.jetbrains.kotlin.plugin.compose` 2.0.21 → **2.5.0**。
3. `app/build.gradle.kts`：`compileSdk`/`targetSdk` 35 → **37**；
   依赖：Compose BOM → **2026.12.00**、activity-compose → **1.13.0**、
   lifecycle-runtime-ktx/runtime-compose/viewmodel-compose → **2.11.1**、
   coroutines-android → **1.11.0**。
4. 按 AGP 9 / Gradle 9 迁移指南（§3.1、§3.4）核对：`kotlinOptions { jvmTarget }` 旧 DSL
   （Kotlin 2.5 下优先 `compilerOptions`）、配置缓存、`buildFeatures`、资源/打包 DSL 等；
   `gradle.properties` 按需调整 AGP 9 开关（仅在官方文档明确时写入，不臆造）。
5. 保持 Java 17（AGP 9.5 最低要求）；`minSdk=26` 暂不动，阶段 2 编译时按 androidx 新版
   最低 minSdk 复核。
6. 每一步以 CI `mobile-android` 真跑 `testDebugUnitTest` + `assembleDebug` 为通过标准；
   本机无 SDK，不声称本地构建通过。

### 阶段 3（验证与回归，android + gov + rust 协作）

- CI `mobile-android` required 门禁全绿（单测 tests>0、APK 含三 ABI `.so`）。
- 手动 dispatch `.github/workflows/mobile-apk.yml` 出 release APK，验证固定签名 CN=WxLike、
  apksigner 用新版 build-tools（36.0.0/37.0.0）。
- rust 线验证 NDK 28.2.13676358 下三 ABI（arm64-v8a/armeabi-v7a/x86_64）cargo-ndk 交叉编译
  `libwxlike_ffi.so`（`crates/ffi`，rust 域）。
- targetSdk 37 行为变更回归（前台服务、权限、PendingIntent、广播、通知、隐私等），
  以阶段 3 时官方 API 37 行为变更页为准；真机/模拟器冒烟登录、会话、消息、媒体、分享。
- 合并按域串行，manifest 冲突由域主统一收口（共同规则二.8）。

---

## 6. 需域主执行（gov 线）——精确交接清单（本线未改这些文件）

> 以下均为 `ci/**`、`.github/**`、`scripts/**`，属 gov 线域；android 线**未直接修改**。
> 行号基于 `230a187`，gov 线落地时以实际文件为准。

### 6.1 `ci/jobs/mobile-android/job.yml`（活跃 required 门禁，222 行）

- L13–14 注释与 L45–50 step 名：`AGP 8.7.3` → `AGP 9.5.3`；JDK 仍为 **17**（AGP 9.5 最低 17，无需升 21）。
- L81–91 SDK 安装 step，建议：

```yaml
# 现状（230a187）
"platforms;android-35" \
"build-tools;35.0.0" \
"ndk;27.2.12479018"

# 建议（对齐 AGP 9.5.3 官方矩阵：platform-37 / build-tools 36.0.0 默认 / NDK 28.2.13676358）
"platforms;android-37" \
"build-tools;36.0.0" \
"ndk;28.2.13676358"
```

  - `build-tools;37.0.0` 也已在 `repository2-3.xml` 发布，可替代 36.0.0，但 AGP 9.5 默认 36.0.0，建议优先 36.0.0。
- L136–191 的 `./gradlew testDebugUnitTest` / `assembleDebug` 命令无需改（wrapper 升级后自动用 9.9.4）；
  需确认 runner 可下载 `gradle-9.9.4-bin.zip`。
- `scripts/qa/android-arch-guard.sh` 静态守卫只断言 `versionName=0.6.1`（不锁 AGP/SDK），无需改。

### 6.2 `.github/workflows/mobile-apk.yml`（release APK，push main / workflow_dispatch）

- L60–69 SDK 安装：`platforms;android-35` / `build-tools;35.0.0` / `ndk;27.2.12479018`
  → `platforms;android-37` / `build-tools;36.0.0` / `ndk;28.2.13676358`。
- L71–77 "Install Gradle 8.11.1"（显式下载 `gradle-8.11.1-bin.zip` 并加入 PATH）→ **9.9.4**；
  或删除该 step，改为在 `apps/mobile-android` 用 `./gradlew`（注意 L119 当前调用全局 `gradle assembleRelease`，
  若删 step 需同步改为 `./gradlew assembleRelease` 并设 `working-directory`）。
- L129 `APKSIGNER="$ANDROID_HOME/build-tools/35.0.0/apksigner"` → `36.0.0`（与安装版本一致）。
- L36–42 JDK 17 step 保留（AGP 9.5 最低 17）。

### 6.3 `scripts/mobile/build-android-so.sh`（gov 域 scripts/**，预检文案）

- L52 预检提示已写 `ndk;28.2.13676358`（与 AGP 9.5 默认一致，但 CI 实际装 27.2，存在既有不一致，gov 统一）。
- L65 提示 `java（JDK 17+，AGP 8 要求）` → AGP 9.5.3（JDK 17 仍满足）。
- L70 提示 `需 platforms;android-35 与 build-tools;35.0.0` → `platforms;android-37` 与 `build-tools;36.0.0`。
- 该脚本只做 `.so` 交叉编译与预检 KEY=VALUE 输出，不硬编码 AGP/Gradle 版本，改提示文案即可。

### 6.4 `ci/jobs/mobile/job.yml` / `ci/jobs/mobile-release/job.yml`

- 在 `230a187` 已是 `jobs: {}`（Flutter 作业 P2-8 删除）。**不存在编排侧所述第 8 行 `if: false`**；
  该旧定义出自落后主仓 `13a72f9`。无需改动，也不要复活 Flutter 作业。

### 6.5 跨域协作（rust 线）

- NDK 升到 28.2.13676358 后，需 rust 线验证 `crates/ffi` 三 ABI（arm64-v8a / armeabi-v7a / x86_64）
  cargo-ndk 交叉编译与 `libwxlike_ffi.so` 产物（`Cargo.toml`/`Cargo.lock`/`crates/**` 属 rust/core 域，本线不碰）。

---

## 7. 本机不可构建说明（证据，2026-12-18）

本机（4 vCPU / 7 GB RAM，Linux 云主机）**无法运行 Gradle/AGP 构建**，原因实测：

```bash
$ ls /usr/lib/jvm
default-java  java-1.11.0-openjdk-amd64  java-11-openjdk-amd64
$ java -version
openjdk version "11.0.33.1" 2026-11-17
OpenJDK 64-Bit Server VM (build 11.0.33.1+1-post-1ubuntu1-22.04.1-Ubuntu)

$ which flutter gradle
# 无输出（均未安装）

$ ls -d ~/Android ~/android-sdk /opt/android-sdk 2>/dev/null
# 无输出（无 Android SDK）
$ echo "ANDROID_HOME=${ANDROID_HOME:-<unset>}"
ANDROID_HOME=<unset>
```

- JDK 仅 **11**（AGP 9.5 要求 JDK 17；当前 AGP 8.7.3 也要求 17）；无 Android SDK/NDK、无 `flutter`、无全局 `gradle`。
- 按任务要求**不自行安装 JDK17/Android SDK**（机器资源有限、且构建验证归 CI）。
- 因此本线**未执行** `./gradlew`、Kotlin 编译、APK 打包或单测；本地验证仅限文本/静态一致性（§8）。
- 构建验证依赖：PR 触发的 `.github/workflows/ci.yml` → `mobile-android` required 门禁（JDK17 + SDK35 现状）；
  但在阶段 1 gov 解锁 SDK37/Gradle9.9.4 之前，阶段 2 的新栈改动无法在 CI 验证，故本 PR 不落地版本 bump。

---

## 8. 本 PR 本地已做的静态验证

- `git status` / `git diff --stat`：仅新增 `apps/mobile-android/UPGRADE-LEDGER.md`、
  `apps/mobile-android/UPGRADE-ROADMAP.md`，未改任何 Gradle/CI/其它域文件。
- `gradle/wrapper/gradle-wrapper.properties` 文本核对：distributionUrl=gradle-8.11.1-bin.zip，
  与当前 AGP 8.7.3 / CI 一致（本 PR 不改动）。
- `bash -n apps/mobile-android/gradlew`（wrapper 脚本语法）、`file`/`unzip -t` 校验 wrapper jar 完整性。
- 台账中所有字节/行数/`git ls-files` 证据均由本 worktree（230a187）实跑得到。
- 未运行 `gradle`/`kotlinc`/`flutter`（本机不存在），不声称编译通过。

---

## 9. 回滚点

- 分支起点：`230a187ebc862a7f3a75ec5ed349863f75afc83c`（`origin/main`）。
- 本线提交 sha：见 PR 提交记录（commit message 前缀 `chore(android):`）。
- 本 PR 仅新增两个 Markdown 文档，回滚方式：`git revert <commit>` 或删除这两个文件，
  不影响任何构建配置与 CI。
