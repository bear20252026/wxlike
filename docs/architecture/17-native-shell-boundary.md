# 17 · 原生壳边界：native（Kotlin/Compose、Swift）只做壳，product state / 校验 / 策略归 Rust

- 基线：`origin/main` = `b811bad`（2026-12-19 实测，worktree `wt/up-android-boundary`）。
- 关联：`docs/architecture/12-code-map-and-boundaries.md`（§1 五平面、D6、R1/R2、§9）、`docs/architecture/13-ffi-binding-pitfalls.md`（UniFFI 绑定与 `.so` 打包坑）、`scripts/check-native-shell.py`（本边界的前向静态守卫）、`docs/ops/kotlin-logic-burndown-2026-12-19.md`（既有 Kotlin 逻辑层 burn-down 台账）。
- **编号说明（任务书指定 16，实际顺延 17）**：任务书原指定文件名 `16-native-shell-boundary.md`，但 `docs/architecture/16-rfc571-direction3-relations-convergence.md` 已被占用（`git ls-tree --name-only origin/main docs/architecture/` 实测），故使用下一个空号 **17**。

---

## 0. 一句话边界

> **native 壳（Android Kotlin/Compose、iOS Swift）只拥有 presentation / lifecycle / permissions / OS 集成；product state（会话、消息、好友、钱包、订单等权威状态）、校验（输入、权限、幂等、一致性）、策略（红包、群管理、风控、会话刷新轮换等业务规则）全部在 Rust**（`crates/ffi` 经 UniFFI 导出 + `crates/*` 核心），通过契约 / FFI 暴露给壳；**native 不得持有第二份业务真值**。

这条原则与 `docs/architecture/12-code-map-and-boundaries.md` §1 的五平面一致：呈现平面（Screen/ViewModel/UiState）与宿主平面（FFI/IPC/本地存储/事件）在端上，服务平面（`crates/features/*`、`crates/platform`）在 Rust；契约平面（`contracts/*.json`、`tools/codegen`）是唯一真值。

> 注：PR #599（up-gov）已随 `e88763d` 合入 `93b6236`，在 12 号文档补入 **§0.0/§0.1「移动端 / Rust 权责边界」**（`docs/architecture/12-code-map-and-boundaries.md:18-21`），其措辞与本文一致；**12 号 §0.1 为权威原则引用**，本文 17 号是面向静态守卫与 burn-down 落地的展开。

---

## 1. 权责矩阵：什么在 native，什么在 Rust

| 能力 | native 壳（Kotlin/Compose、Swift） | Rust 核心（`crates/ffi` + `crates/*`） |
|---|---|---|
| UI / 导航 / 主题 / 动画 / 状态投影 | ✅ 拥有：Compose Screen/Component、ViewModel/StateHolder、UiState/UiModel、类型化导航 | 不拥有渲染；只经 FFI/契约提供数据与动作 |
| 生命周期 | ✅ Activity/ViewModel/进程前后台、配置变更恢复、前台服务壳 | 拥有跨端业务会话与连接状态机（经 FFI 驱动） |
| 运行时权限 | ✅ 申请、系统授权结果、权限状态 UI（相机/相册/定位/麦克风/通知） | 不直接弹权限；只声明所需能力与业务前置 |
| OS 集成 | ✅ 通知、系统分享、相机/相册、剪贴板、定位、通话信令薄适配、**Android Keystore 硬件密钥**、JDK 薄 HTTP 传输适配 | 拥有业务端点、鉴权策略、重试/幂等/一致性 |
| 产品状态（会话/消息/好友/钱包/订单） | ❌ 不得持有第二份权威存储；只缓存 UI 投影/临时态 | ✅ 唯一真值（FFI client 的 SQLite、`crates/*` 领域状态） |
| 校验（手机号/验证码/金额/权限/幂等/一致性） | ❌ 不得作为权威校验；UI 可做**即时反馈级**格式提示，但不能替代 Rust 校验 | ✅ 权威校验与错误码（`WxlikeException`/`Ffi*Error`） |
| 策略（红包、群管理、风控、会话刷新轮换、过期/限流） | ❌ 不得在 Kotlin/Swift 内新写业务策略源 | ✅ 策略实现与裁决，经 FFI 暴露结果 |
| 持久化 | 仅允许 **OS 级**偏好（UI 最近列表、base URL/device id、密文 blob）与 Keystore；**禁止** Room/SQLite/JDBC 产品库 | ✅ 产品数据库与迁移（`crates/platform`、FFI `WxlikeClient`） |
| 网络 | 仅允许**薄传输适配器**（JDK `HttpURLConnection` 等）承载 OS 栈；端点路径、鉴权头、重试与业务响应策略由 Rust 定 | ✅ 业务 HTTP/WS 客户端、端点、策略、契约 |
| 密钥/凭证 | 允许用 **Android Keystore** 做硬件支撑的加解密（不可导出主密钥）；**禁止**明文/第三方密钥库直存 token | ✅ 会话凭证权威、刷新轮换、加密策略 |

判定口诀：**先问"这个状态/规则是不是产品真值或业务决策？"——是 → Rust；若只是 OS 能力或 UI 投影 → native。** 拿不准时按"下沉 Rust"处理，并在 burn-down 台账登记为 `待定`。

---

## 2. 仓内事实：包结构与 FFI 入口（正例 / 反例）

活跃工程是原生 Kotlin + Jetpack Compose：`apps/mobile-android/app/src/main/java/com/wxlike/mobile/`（`b811bad` 受跟踪 `.kt` 260 个，其中 main 218 / test 42）。`apps/mobile/`（Flutter 壳）已归档到 `archive/flutter-mobile/`，不参与构建。

### 2.1 FFI 唯一业务入口（Rust 拥有产品状态的接线点）

- `core/WxlikeCore.kt:412`：`WxlikeClient(baseUrl, dbPath).let { WxlikeCore(it) }` —— 壳只构造 FFI 客户端并传入 `baseUrl` 与 `dbPath`；`core/WxlikeCore.kt:410` 注释明确 `dbPath` 是"Android 壳唯一的 SQLite 文件路径"，**数据库本身由 Rust FFI client 打开与拥有**，Kotlin 不写 SQL。
- `core/WxlikeCore.kt:40` `import uniffi.wxlike_ffi.WxlikeClient`；`core/CoreFailure.kt:3` 导入 `WxlikeException` 做错误分类（FFI 生命周期/错误投影，属壳的宿主平面）。
- UniFFI 生成绑定 `crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt` 为**构建期生成物**（不入库，见 13 号文档坑 1/坑 3）；运行期经 JNA `System.loadLibrary("wxlike_ffi")` 加载三 ABI `libwxlike_ffi.so`（13 号文档坑 4：缺 `.so` 会 `UnsatisfiedLinkError`）。
- 既有硬边界（12 号文档 D6，L118）：**只有 `data` 包可以 `import uniffi.wxlike_ffi`**；`core` 只包生命周期与错误，不做业务映射。当前 `core/WxlikeCore.kt`、`core/CoreFailure.kt` 仍直接 import FFI，属已知过渡债（见 burn-down 台账 `core` 层），不在本守卫自动判红范围。

### 2.2 正例：native 合法拥有的 OS / 呈现集成

| 能力 | 仓内位置（file:line） | 为什么合法 |
|---|---|---|
| 硬件密钥库 | `core/session/AndroidKeyStoreSessionCrypto.kt:7-12`（`KeyStore`/`Cipher`/`KeyGenerator`/`GCMParameterSpec`）、`:59` `KeyStore.getInstance("AndroidKeyStore")`、`:117` 密文 `putString(KEY_SESSION_BLOB, encoded)` | Keystore 是 OS 集成；主密钥材料不可导出，壳只做加解密适配，会话权威在 Rust |
| 薄 HTTP 传输 | `core/session/HttpSessionRefreshGateway.kt:7-8,35`（JDK `HttpURLConnection`/`URL`）；`data/call/AndroidHttpCallSignalingGateway.kt`；`data/favorites/AndroidHttpFavoritesGateway.kt`（issue #637 已由 `ui/v2/feature/` 物理下沉到 `data/`，由 `di.AppContainer` 统一装配 IO 调度器与 401 续期钩子） | 仅用 JDK OS 网络栈做传输适配；端点/鉴权/重试策略应归 Rust（当前为过渡实现，见台账 `待定`） |
| 运行时权限 | `ui/v2/pages/discover/platform/AndroidDiscoverPlatform.kt:115-117,139`（`checkSelfPermission`）、`:270-278`（`RequestPermission`/`PickVisualMedia`） | 权限申请与系统授权结果是 OS 集成；业务前置由 Rust 声明 |
| 系统分享 | `ui/share/ShareTargetActivity.kt:28` `class ShareTargetActivity : ComponentActivity()` | 系统分享 Activity 是 OS 集成；分享内容来自 FFI/UI 模型 |
| UI 级偏好持久化 | `data/BuiltInEmoji.kt:107-119`（最近表情 SharedPreferences 适配器）；`data/ServerConfig.kt:36,45`（base URL / device id）；`ui/v2/pages/search/RecentSearchStore.kt:23`（最近搜索词） | 纯 UI/设备配置偏好，不是产品权威状态，也不存明文凭证 |
| Compose 呈现 | `ui/**`（155 个 main 文件中的绝大多数）、`ui/v2/domain/**` 的 UiModel/Repository 接口 | 呈现平面与状态投影；`ui/v2/domain` 内的**策略/校验**另见 2.3 反例 |

### 2.3 反例 / 过渡债：native 越界持有业务逻辑（当前不判红，进 burn-down 台账）

下列文件在 `b811bad` 真实存在且被单测覆盖，是**过渡实现**而非本边界背书的独立业务逻辑源（对齐 #599 §0.1 的"现状诚实说明"）。它们由 `docs/ops/kotlin-logic-burndown-2026-12-19.md` 逐文件分级（迁/留/待定），**本 PR 不重写、不迁移任何 Kotlin 代码**：

- 业务策略：`ui/v2/domain/money/RedPacketPolicy.kt:16`（红包策略 `object RedPacketPolicy`）、`ui/v2/pages/contacts/GroupManagePolicy.kt:21`（群管理策略 `object GroupManagePolicy`）。
- 权威校验：`ui/v2/domain/money/MoneyAmounts.kt:24`（金额正则）、`ui/v2/pages/auth/LoginPageLogic.kt:45,48,51`（手机号 11 位 / 验证码 6 位 / 账号密码校验）。
- 会话刷新轮换编排：`core/session/SessionRefreshCoordinator.kt`（13,937 B / 271 行）、`SessionRestoreCoordinator.kt`、`SessionRequestRetry.kt`、`ColdStartRetrySingleFlight.kt`。
- 上帝仓储/编排：`data/CoreRepository.kt`（20,658 B / 487 行，直接 import 大量 `uniffi.wxlike_ffi.*` 并承载动作编排）。

> 这些文件之所以**不被 `check-native-shell.py` 判红**：守卫是"前向硬闸"，必须对 `origin/main` 为绿；既有策略/状态机的收敛由 burn-down 台账 + 后续 android/core 线按域串行推进，不能靠一条会让 main 变红的规则一次性误伤。守卫负责拦住**新增**的机械可判定越界（见第 3 节）。

---

## 3. "什么算越界"判定规则（守卫 `scripts/check-native-shell.py` 的依据）

守卫只扫 `apps/mobile-android/app/src/main/java/**/*.kt`（测试源码默认不扫，`--include-tests` 可选；理由见脚本 docstring）。规则与脚本一一对应：

| 类别 | 判定（机械规则） | 为什么是越界（Rust 拥有） | 现行 main |
|---|---|---|---|
| `FORBIDDEN_IMPORT`（持久化） | import `androidx.room.*` / `androidx.sqlite.*` / `android.database.sqlite.*` / `java.sql.*` / `org.sqlite.*` / `com.zaxxer.hikari.*` | 第二份产品状态存储 / JDBC 直连；产品库与迁移归 Rust FFI client | 0 命中 |
| `FORBIDDEN_IMPORT`（业务 HTTP 栈） | import `okhttp3.*` / `retrofit2.*` / `io.ktor.*` / `org.apache.http.*` / `com.squareup.*` / `feign.*` | 原生自带独立业务 HTTP 栈；端点、鉴权、重试策略归 Rust，壳只留薄传输适配 | 0 命中 |
| `FORBIDDEN_IMPORT`（明文密钥库） | import `androidx.security.crypto.*` / `com.securepreferences.*` | 绕过 Rust 会话加密与 AndroidKeystore 薄适配的第三方密钥存储 | 0 命中 |
| `FORBIDDEN_IMPORT`（校验框架） | import `javax.validation.*` / `jakarta.validation.*` / `org.apache.commons.validator.*` | 独立校验框架意味着壳持有权威校验规则；校验归 Rust | 0 命中 |
| `JDK_HTTP_OUTSIDE_ADAPTER` | 在已登记薄适配器目录之外 import `java.net.HttpURLConnection` / `java.net.URL` | 新的业务直连 HTTP 调用应走 FFI/契约；允许目录仅 `core/session/`、`data/call/` 与 `data/favorites/`（见 2.2） | 3 个登记文件，0 越界 |
| `SQL_IN_SOURCE` | Kotlin 行内出现 `SELECT … FROM` / `INSERT INTO` / `UPDATE … SET` / `DELETE FROM` / `CREATE TABLE` | 壳内直接写产品库 SQL = 第二份存储 | 0 命中 |
| `PLAINTEXT_SECRET_PERSIST` | 同一行 `putString(` 且命中独立敏感词 `token/secret/password/credential`（标识符边界，避免 `EmojiTokenLogic` 类名误报） | 明文落盘凭证；会话凭证须经 Keystore 加密并由 Rust 会话层定权威 | 0 命中 |

**语义层（守卫不自动判红，走 code review + burn-down 台账）**：

1. 在 Kotlin 内**新写**业务策略/权威校验/状态机/权威仓储（红包、群管理、金额、手机号、会话刷新轮换、幂等一致性等），即使没有命中上述 import/关键词。
2. 页面/ViewModel 直接持有产品业务真值（绕过 FFI/契约的第二份状态），违反 12 号文档 R1/R2（`ui` 不得 import `uniffi.wxlike_ffi`、只依赖 StateHolder/UiModel/Repository 接口）。
3. 新增第二套持久化/网络/密钥/校验能力而未在本文与台账登记。

**允许且不算越界**：Compose 呈现与状态投影、ViewModel/UiState、生命周期与前后台、运行时权限、通知/分享/相机/剪贴板/定位等 OS 集成、AndroidKeystore 硬件加解密、登记目录内的 JDK 薄 HTTP 传输、纯 UI/设备偏好的 SharedPreferences 适配（不存产品权威状态与明文凭证）。

### 3.1 守卫如何接入 CI（两层）

- **第一层（已随本 PR 生效，无需改 workflow）**：`ci/jobs/audit/job.yml` 末段已有 `python3 -m unittest discover -s scripts/tests`，本 PR 新增 `scripts/tests/test_check_native_shell.py`（14 个用例：干净树 0 违规、逐类注入越界变红、适配器白名单、测试源作用域、真实仓库绿基线），**合入即进入 required 的 `audit` 门**。
- **第二层（显式 CI step，需域主执行）**：在 `ci/jobs/audit/job.yml` 增加 `python3 scripts/check-native-shell.py`。因本线 token 无 `workflow` scope、不能推 `.github/workflows/**`，已按 gov 先例（`docs/patches/ci-pr-tier-proper.patch`）把 `ci/jobs/audit/job.yml` 片段 + compose 生成的 `ci/jobs/generated/ci.yml` + `SHA256SUMS` + live `.github/workflows/ci.yml` 打成 apply-ready 补丁 **`docs/ops/native-shell-guard-compose-2026-12-19.patch`**，由有 workflow scope 的域主 `git apply` 后执行 `python3 ci/jobs/compose.py --check --check-live` 并推送。**合并顺序：先合本 PR（守卫脚本 + 单测），再 apply 补丁**，否则显式 step 会因脚本尚不存在而让 audit 变红。

---

## 4. 与既有文档 / 守卫 / 台账的关系

- **12 号文档**：目标分层（§1 五平面）、Android 目标目录（§2）、D6「只有 `data` 可 import `uniffi.wxlike_ffi`」、R1/R2（UI 不直连 FFI/传输）、§9 禁止事项；本文把"native vs Rust"的**跨语言权责**补成可执行判定，12 号管端内分层。
- **13 号文档**：UniFFI 绑定生成与运行期 `.so` 坑；本文只引用其 FFI 接线事实，不重复排查记录。
- **`scripts/check-ffi-surface.py`**：守 `crates/ffi` 导出面 ↔ `contracts/mobile/ffi-surface.json`（Rust 侧契约漂移）；本守卫守 Kotlin 壳侧越界，二者互补。
- **`docs/ops/kotlin-logic-burndown-2026-12-19.md`**：既有 260 个 `.kt` 的字节/行/分层/下沉候选台账；守卫是"新增前向闸"，台账是"存量 burn-down"。
- **iOS（Swift）**：同一原则适用于 `apps/mobile-ios`（`b811bad` 有 24 个 `.swift`）；本守卫当前只扫 Kotlin，iOS 静态守卫为非阻塞（`ci/jobs/README.md` C8：`mobile-ios` 非 required），后续可按同构规则扩展。

---

## 5. 依据

### 5.1 官方文档（2026-12-19 实测 HTTP 200；`developer.android.com` 本机被阻断，使用 `developer.android.google.cn` 同源镜像）

1. Android 官方架构指南（UI/data/domain 分层、单一数据源、状态提升）：<https://developer.android.google.cn/topic/architecture?hl=en>
2. Android 权限总览（运行时权限与系统授权）：<https://developer.android.google.cn/guide/topics/permissions/overview?hl=en>
3. Android Keystore 系统（硬件支撑密钥、不可导出）：<https://developer.android.google.cn/privacy-and-security/keystore?hl=en>
4. Jetpack Compose 状态与状态提升（presentation 层职责）：<https://developer.android.google.cn/develop/ui/compose/state?hl=en>
5. UniFFI 官方手册（Rust ↔ Kotlin/Swift 绑定、`#[uniffi::export]`）：<https://mozilla.github.io/uniffi-rs/>

### 5.2 仓内事实（`origin/main` = `b811bad`，file:line）

- FFI 入口：`apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/WxlikeCore.kt:40,410-412`；错误投影 `core/CoreFailure.kt:3`。
- OS 集成正例：`core/session/AndroidKeyStoreSessionCrypto.kt:7-12,59,117`；`data/call/AndroidHttpCallSignalingGateway.kt`；`data/favorites/AndroidHttpFavoritesGateway.kt`；`ui/v2/pages/discover/platform/AndroidDiscoverPlatform.kt:115-117,139,270-278`；`ui/share/ShareTargetActivity.kt:28`；`data/BuiltInEmoji.kt:107-119`。
- 过渡债反例：`ui/v2/domain/money/RedPacketPolicy.kt:16`；`ui/v2/pages/contacts/GroupManagePolicy.kt:21`；`ui/v2/domain/money/MoneyAmounts.kt:24`；`ui/v2/pages/auth/LoginPageLogic.kt:45-51`；`core/session/SessionRefreshCoordinator.kt`；`data/CoreRepository.kt`。
- 既有边界：`docs/architecture/12-code-map-and-boundaries.md` §1（L20-71）、D6（L118）、R1/R2（L218-219）、§9（L319-327）；`docs/architecture/13-ffi-binding-pitfalls.md` 坑 1/3/4。
- 守卫与测试：`scripts/check-native-shell.py`、`scripts/tests/test_check_native_shell.py`；CI 接入点 `ci/jobs/audit/job.yml:63-64`（`scripts/tests` discover）。
