# Android 线升级 burn-down 台账（Kotlin 逻辑层候选清单）

- 分支：`up-android`（worktree：`/home/user/Doubao/chats/38455306599034882/wt/up-android`）
- 起点 commit：`230a187ebc862a7f3a75ec5ed349863f75afc83c`（`origin/main`，2026-12-18 核对）
- 域：`apps/mobile-android/**`（本仓**唯一活跃的 Android Gradle 工程**）
- 台账生成日期：2026-12-18

> **路径校正（重要）**：任务书指定的台账路径 `apps/mobile/android/UPGRADE-LEDGER.md`
> 在 `230a187` **不存在**——`apps/mobile/` 整个目录已在 ADR-29「−Dart」退役中
> `git mv` 到 `archive/flutter-mobile/`（旧 Flutter 壳，只读归档，不参与构建）。
> 当前活跃的原生 Android（Kotlin + Compose）工程位于 **`apps/mobile-android/`**，
> 故本台账放在该模块根目录（`apps/mobile-android/UPGRADE-LEDGER.md`），未在不存在的
> `apps/mobile/android/` 下新建目录，也未改动 `archive/flutter-mobile/**`。

---

## 0. 结论先行（与任务书前提的差异，均有 git 证据）

任务书与共同规则基线称："`CoreRepository` 等 7 个文件在 `origin/main` 里不存在、
全仓仅 2 个受跟踪 `.kt`、`apps/mobile` 是 Flutter 宿主、无 Compose"。

**以上前提在 `230a187` 上均不成立**（共同规则第一节也要求"以本文件 + 你自己在
worktree 里的实测为准"）。实测：

1. 全仓受 git 跟踪的 `.kt` 共 **262** 个，其中 **260** 个在 `apps/mobile-android/`
   （另 2 个为 `archive/flutter-mobile/.../MainActivity.kt` 与
   `tools/codegen/out/kotlin/Contract.kt`）。
2. 任务书点名的 **7 个候选文件全部存在**于 `apps/mobile-android/app/src/main/java/
   com/wxlike/mobile/...`，合计 **67,347 字节 / 1,461 行**（见 §2）。
3. `apps/mobile-android` 是**原生 Kotlin + Jetpack Compose** 工程（`build.gradle.kts`
   应用 `com.android.application` + `org.jetbrains.kotlin.android` +
   `org.jetbrains.kotlin.plugin.compose`，`buildFeatures.compose = true`，已声明
   Compose BOM `2024.12.01`），**不包含任何 Flutter 插件**。
4. 因此本台账的正确交付不是"登记为不存在"，而是**逐项登记真实状态与实测规模**；
   不编造"196 KB"数字，也不迁移/删除这些活跃源码（它们被 CI 的
   `mobile-android` 硬门禁单测与 `assembleDebug` 真实编译）。

---

## 1. 证据命令（可复跑）

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/up-android

# 1) 受跟踪 .kt 总数与分布
git ls-files '*.kt' | wc -l                                   # 262
git ls-files '*.kt' | grep -c '^apps/mobile-android/'         # 260

# 2) 任务书所述旧路径不存在
ls -d apps/mobile/android apps/mobile 2>/dev/null             # 均不存在

# 3) 7 个候选文件是否在 HEAD 受跟踪
git ls-files \
  'apps/mobile-android/app/src/main/java/com/wxlike/mobile/data/CoreRepository.kt' \
  'apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionRefreshCoordinator.kt' \
  'apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionRestoreCoordinator.kt' \
  'apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionCredentialCodec.kt' \
  'apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/AndroidKeyStoreSessionCrypto.kt' \
  'apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/HttpSessionRefreshGateway.kt' \
  'apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/EncryptedSessionStore.kt'

# 4) 起点 commit
git rev-parse HEAD                                             # 230a187ebc862a7f3a75ec5ed349863f75afc83c
```

> 说明：共同规则基线中的"仅 2 个 `.kt`、`apps/mobile` 为 Flutter 工程"与本地主仓
> `/home/user/wxlike` 的落后提交 `13a72f9` 一致（该提交 `apps/` 下只有
> `desktop-web` 与 `mobile`，尚无 `mobile-android`）；而本 worktree 基于
> `origin/main = 230a187`，原生 Android 壳是在 `13a72f9..230a187` 之间迁入的。
> 本线一切结论以 `230a187` 为准。

---

## 2. 七项候选文件台账（230a187 实测）

| # | 任务书候选名 | 任务书声称路径（`apps/mobile/android/...`） | 230a187 实测路径（`apps/mobile-android/...`） | 状态 | 字节 | 行数 |
|---|---|---|---|---|---:|---:|
| 1 | `CoreRepository` | `apps/mobile/android/.../CoreRepository.kt` | `app/src/main/java/com/wxlike/mobile/data/CoreRepository.kt` | **存在** | 20,658 | 487 |
| 2 | `SessionRefreshCoordinator` | 同上 | `app/src/main/java/com/wxlike/mobile/core/session/SessionRefreshCoordinator.kt` | **存在** | 13,937 | 271 |
| 3 | `SessionRestoreCoordinator` | 同上 | `app/src/main/java/com/wxlike/mobile/core/session/SessionRestoreCoordinator.kt` | **存在** | 8,616 | 154 |
| 4 | `SessionCredentialCodec` | 同上 | `app/src/main/java/com/wxlike/mobile/core/session/SessionCredentialCodec.kt` | **存在** | 7,014 | 165 |
| 5 | `AndroidKeyStoreSessionCrypto` | 同上 | `app/src/main/java/com/wxlike/mobile/core/session/AndroidKeyStoreSessionCrypto.kt` | **存在** | 6,220 | 138 |
| 6 | `HttpSessionRefreshGateway` | 同上 | `app/src/main/java/com/wxlike/mobile/core/session/HttpSessionRefreshGateway.kt` | **存在** | 5,899 | 130 |
| 7 | `EncryptedSessionStore` | 同上 | `app/src/main/java/com/wxlike/mobile/core/session/EncryptedSessionStore.kt` | **存在** | 5,003 | 116 |
|  | **合计** |  |  |  | **67,347** | **1,461** |

复跑统计命令：

```bash
wc -c -l \
  apps/mobile-android/app/src/main/java/com/wxlike/mobile/data/CoreRepository.kt \
  apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionRefreshCoordinator.kt \
  apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionRestoreCoordinator.kt \
  apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/SessionCredentialCodec.kt \
  apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/AndroidKeyStoreSessionCrypto.kt \
  apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/HttpSessionRefreshGateway.kt \
  apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/session/EncryptedSessionStore.kt
# 1461 67347 total
```

补充事实：

- 这 7 个文件位于 `src/main/java/...`（Kotlin 源码目录为 `java/`，非 `kotlin/`），
  包名 `com.wxlike.mobile`，属于活跃原生壳的 data/core 层。
- 同目录还有配套测试（`app/src/test/java/com/wxlike/mobile/core/session/` 下
  `SessionRefreshCoordinatorTest.kt`、`SessionRestoreCoordinatorTest.kt`、
  `SessionCredentialCodecTest.kt`、`EncryptedSessionStoreTest.kt`、
  `LoginSessionRefreshEndToEndTest.kt` 等），CI 的 `mobile-android` 作业会真实执行
  `testDebugUnitTest` 并硬断言 `tests>0`。
- `CoreRepository` 旁有 `CoreRepositorySplitGuardTest.kt`，说明该类已被拆分/守护，
  这可能是任务书旧清单中 `CoreRepository 38.5KB` 与当前 `20,658 字节` 不一致的原因。

---

## 3. 关于"196 KB"与任务书内联大小

任务书称"Kotlin 逻辑层 196 KB 清单"，并内联：CoreRepository 38.5KB、
SessionRefreshCoordinator 11.3KB、SessionRestoreCoordinator 7.6KB、
SessionCredentialCodec 6.8KB、AndroidKeyStoreSessionCrypto 6.2KB、
HttpSessionRefreshGateway 5.8KB、EncryptedSessionStore 4.9KB。

- 这 7 个文件在 `230a187` 的实测合计为 **67,347 字节（≈65.8 KiB / 67.3 KB 十进制）**，
  **不是 196 KB**；本台账不沿用、不编造 196 KB 这一无法在当前 main 复现的数字。
- 内联大小中，后 4 项（6.8/6.2/5.8/4.9 KB）与当前实测（7,014/6,220/5,899/5,003 字节）
  基本吻合；前 3 项（尤其 CoreRepository 38.5KB vs 20,658 字节、
  SessionRefreshCoordinator 11.3KB vs 13,937 字节）与当前版本不一致，
  推测清单来自**更早的分支/历史版本**（类被拆分或重构）。
- "196 KB" 可能指更大范围的会话/数据逻辑层（不止这 7 个文件）。当前 main 上
  `apps/mobile-android/app/src/main/java/com/wxlike/mobile/` 下 `.kt` 共 260 个，
  如需按"整个逻辑层"做 burn-down，应先确认口径（目录范围 / 分支 / commit）。

---

## 4. 与任务书前提的差异对照

| 任务书/共同规则基线说法 | 230a187 实测 | 结论 |
|---|---|---|
| `apps/mobile` 是 Flutter 工程，`apps/mobile/android` 是其宿主 | `apps/mobile` 不存在；旧 Flutter 壳在 `archive/flutter-mobile/`（归档）；活跃工程为 `apps/mobile-android/`（原生 Kotlin+Compose） | 前提过时，以实测为准 |
| 全仓仅 2 个受跟踪 `.kt` | 262 个（260 个在 `apps/mobile-android/`） | 前提过时 |
| 无任何 Compose 配置（无 BOM/activity-compose/lifecycle/coroutines） | 已声明 Compose BOM `2024.12.01`、activity-compose `1.9.3`、lifecycle `2.8.7`、coroutines-android `1.9.0`，`buildFeatures.compose=true` | 前提过时；Compose 升级属于"升级既有依赖"而非"引入新依赖" |
| `compileSdk/targetSdk/minSdk/ndkVersion` 取自 Flutter 注入值 | `app/build.gradle.kts` 显式写死 `compileSdk=35`、`targetSdk=35`、`minSdk=26`；无 Flutter 插件 | 前提过时；无需"覆盖 Flutter 注入值" |
| 7 个候选文件不存在于 main | 7 个全部存在（§2） | 任务书该判断不成立 |
| CI android 作业 `if: false` 已停用（编排侧二次提示） | `ci/jobs/mobile/job.yml` 在 230a187 为 `jobs: {}`（Flutter 作业 P2-8 删除）；活跃硬门禁是 `ci/jobs/mobile-android/job.yml`（required-checks 内，真跑单测+APK） | 编排侧引用的 `if:false` 来自落后主仓 `13a72f9`，见 `UPGRADE-ROADMAP.md` §1 |

---

## 5. 结论与待确认

1. **无"Kotlin 逻辑层缺失"问题**：任务书担心的 7 个文件在 `230a187` 全部存在且为
   活跃源码，本线**不做迁移、不做删除、不重命名**（它们由 CI 编译与单测守护）。
2. 本台账如实记录现状与实测规模，**未编造 196 KB 或任何文件**。
3. **待编排侧/域主确认**：若原始 196 KB 清单（含 CoreRepository 38.5KB 等旧尺寸）
   来自**其它分支或历史 commit**，请提供**来源分支名 / commit sha**；本线可在拿到后
   对该版本做逐文件 burn-down 比对（当前 worktree 仅基于 `origin/main=230a187`，
   不擅自切换分支）。
4. 升级动作（Kotlin/AGP/Gradle/SDK/Compose 等）的兼容矩阵、阻塞链与分阶段路线图见
   同目录 [`UPGRADE-ROADMAP.md`](./UPGRADE-ROADMAP.md)。
