# Android App 侧 Kotlin 编译门禁报告（52 → 0）

- 仓库 / worktree：`/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 模块：`apps/mobile-android`，任务 `:app:compileDebugKotlin --offline`
- 结论：**`BUILD SUCCESSFUL`，`EXIT=0`，`e:` 错误数 0**（两轮复跑一致）。
- 范围：只修 App 侧调用方（12 个 `.kt` 文件）；**未改** `crates/ffi/**`、`crates/ffi/generated/**`、`ui/v2/pages/profile/**`，未新增依赖，未做任何 git 写操作，未跑 regenerate/bindgen，未写 `local.properties`。

> 说明：任务最初要求「MePage.kt 那 1 个错误先别动」；随后交接更新 #1 明确该文件已不被路由、可一并最小修复。本轮已按更新 #1 修复 `MePage.kt:146`，因此最终是**全量 0 错误**，不存在遗留的 MePage BLOCKED 项。

---

## 1. 编译曲线（真实 EXIT / 错误数）

| 轮次 | 时间 | 证据日志 | `e:` 错误数 | EXIT | 结果 |
|---|---|---|---:|---:|---|
| 历史基线（FFI 绑定重生成前） | 任务交接背景 | 1770 个错误：`crates/ffi/src/client/mod.rs` 文档里 `image/*` 的 `/*` 被 uniffi 抄进 KDoc 形成嵌套注释，吞掉后续约 8500 行（FFI 代理已修，**非本轮**） | 1770 | 1 | 曾 `BUILD FAILED` |
| 本轮起点（FFI 重生成到 02:23 后） | 2026-12-13 02:26 | `/home/user/qa-logs/gradle-compile-ffi.log` | **52** | **1** | `BUILD FAILED in 33s` |
| ROUND1（12 个文件全部修完后） | 2026-12-13 02:45:04 | `/home/user/qa-logs/gradle-round1.log`（同时 `tee -a` 到 `gradle-gate.log`） | **0** | **0** | `BUILD SUCCESSFUL in 1m 40s` |
| ROUND2（最终复跑确认） | 2026-12-13 02:46:58 | `/home/user/qa-logs/gradle-round2.log` | **0** | **0** | `BUILD SUCCESSFUL in 30s`（`compileDebugKotlin UP-TO-DATE`） |

每轮的 `EXIT=` 与 `e_errors=` 标记均已追加到 `/home/user/qa-logs/gradle-gate.log`（`ROUND1 ... EXIT=0 e_errors=0`、`ROUND2 ... EXIT=0 e_errors=0`）。

复现命令（与交接一致，未使用仓库里不存在的 `./gradlew`）：

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android
export JAVA_HOME=/home/user/toolchains/jdk17 ANDROID_HOME=/home/user/toolchains/android-sdk ANDROID_SDK_ROOT=/home/user/toolchains/android-sdk
export PATH="/home/user/toolchains/jdk17/bin:/home/user/toolchains/gradle-8.11.1/bin:$PATH"
gradle :app:compileDebugKotlin --offline --console=plain
```

---

## 2. 52 个错误逐条对照表

类别：**A** = FFI 新签名漂移；**B** = Compose / Kotlin API 用法错；**C** = 引用不存在符号。
「文件:行」沿用起点日志 `/home/user/qa-logs/gradle-compile-ffi.log` 的原始位置（修复前）。「修后状态」均为：已修复，ROUND1/ROUND2 编译 0 `e:`、`EXIT=0`。

### 2.1 `core/WxlikeCore.kt`（4 条，A）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 1 | WxlikeCore.kt:110:42 | A | `friendRequestCreate` 第一参由 `String` 改为 `FfiFriendTarget`（生成绑定 `wxlike_ffi.kt:3154/3891`），旧调用直接传 `toUserId: String` 类型不匹配 | 新增 `import uniffi.wxlike_ffi.FfiFriendTarget`；调用改为 `client.friendRequestCreate(FfiFriendTarget.UserId(toUserId), message)`。`UserId` 变体即 Rust 旧 `to_user_id`（16 位 hex user_id）语义，见 `crates/ffi/src/client/mod.rs:255-272`；封装层保留 `String toUserId` 签名，`CoreRepository.createFriendRequest` 无需改动 | 已修复，0 错误 |
| 2 | WxlikeCore.kt:122:62 | A | `updateProfile` 新增必填位置参数 `gender`（生成签名 `wxlike_ffi.kt:3507/4864`：`name,avatar,signature,gender,region,phone` 均为 `String?`） | 封装方法新增 `gender: String? = null` 形参并透传 | 已修复，0 错误 |
| 3 | WxlikeCore.kt:122:62 | A | 同上，缺 `region` | 新增 `region: String? = null` 并透传 | 已修复，0 错误 |
| 4 | WxlikeCore.kt:122:62 | A | 同上，缺 `phone` | 新增 `phone: String? = null` 并透传 | 已修复，0 错误 |

> 语义依据（Rust `crates/ffi/src/client/mod.rs:320-353`）：`gender/region/phone: Option<String>`，`None` = 本次不修改该字段（请求体省略该键），`Some("")` = 显式清空；`phone` 非空时服务端做归一化与格式校验，非法返回 422。当前 UI（`ProfileEditPage`）只编辑 name/signature，故三个新参默认 `null`（= 不提交、不伪造），不是用空串糊过去；KDoc 已写明该语义。

### 2.2 `data/TranslationDirectClient.kt`（7 条，A）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 5 | TranslationDirectClient.kt:5:26 | A | `FfiTranslationError` 已更名为 `FfiTranslationException`（生成绑定 `wxlike_ffi.kt:7675`） | import 改为 `uniffi.wxlike_ffi.FfiTranslationException` | 已修复，0 错误 |
| 6 | TranslationDirectClient.kt:63:21 | A | `catch (e: FfiTranslationError)` 类型不存在 | 改为 `catch (e: FfiTranslationException)` | 已修复，0 错误 |
| 7 | TranslationDirectClient.kt:68:20 | A | `is FfiTranslationError.Translation` 不存在 | 改为 `is FfiTranslationException.Translation` | 已修复，0 错误 |
| 8 | TranslationDirectClient.kt:69:30 | A | `e.code` 因 `e` 类型未解析而连带报错（`code` 字段本身存在） | 随异常类型修正后解析为 `FfiTranslationException.Translation.code` | 已修复，0 错误 |
| 9 | TranslationDirectClient.kt:70:29 | A | 异常字段 `message` 已重命名为 `detail`（避开 `Throwable.message` 冲突，见 `wxlike_ffi.kt:7672-7685`） | `msg = e.message` 改为 `msg = e.detail` | 已修复，0 错误 |
| 10 | TranslationDirectClient.kt:73:46 | A | 局部 `val code` 未初始化：旧 `when` 因类型未解析而不被判定穷尽，确定赋值失败 | 类型修正后 `when (e)` 覆盖唯一变体 `Translation`，`code` 赋值确定 | 已修复，0 错误 |
| 11 | TranslationDirectClient.kt:73:52 | A | 同上，`val msg` 未初始化 | 同上，`msg` 由 `e.detail` 赋值确定 | 已修复，0 错误 |

> 同时把文件顶部「绑定尚未生成、属预期 BLOCKED」的过时 KDoc 更新为现状说明（错误类型为 `FfiTranslationException.Translation(code, detail)`）。

### 2.3 `ui/feature/voice/VoiceRecordOverlay.kt`（1 条，B）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 12 | VoiceRecordOverlay.kt:209:36 | B | `awaitFirstDown` 是 `AwaitPointerEventScope` 的扩展函数，文件缺少 import | 新增 `import androidx.compose.foundation.gestures.awaitFirstDown`（foundation 1.7.6 中存在，已核对 `foundation-android-1.7.6.aar`） | 已修复，0 错误 |

### 2.4 `ui/share/ShareTargetActivity.kt`（2 条，B）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 13 | ShareTargetActivity.kt:73:21 | B | `buildList { ... }` 初始化器内部引用了尚未赋值的局部 val `clipItems`（自引用，局部 val 在自身初始化器中不可见） | 改用 `buildList` 接收者（`MutableList<ShareClipItem>`）的 `none { ... }` 做去重，不再引用 `clipItems` | 已修复，0 错误 |
| 14 | ShareTargetActivity.kt:73:38 | B | `clipItems.none { it.uriString ... }` 中 `it` 因接收者未解析而报错 | 改为 `none { it.uriString == uri.toString() }` 后，`it` 即 `ShareClipItem` | 已修复，0 错误 |

### 2.5 `ui/v2/components/BuiltInEmojiPanel.kt`（1 条，C）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 15 | BuiltInEmojiPanel.kt:161:31 | C | `WxIconsV4.Favorites.Heart` 不存在：`WxIconsV4` 没有 `Favorites` 分组（`WxIconsV4.kt` 仅 Nav/Common 等）；收藏/最近心形图标实际在 `WxIcons.Favorites.Heart`（`WxIcons.kt:1058/1086`） | 改为同包引用 `WxIcons.Favorites.Heart`（该文件与 `WxIcons` 同包，无需 import） | 已修复，0 错误 |

### 2.6 `ui/v2/components/HomePlusMenu.kt`（1 条，B）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 16 | HomePlusMenu.kt:143:41 | B | `Modifier.rotate(degrees: Float)` 形参为角度 `Float`，误传 `45.dp`（`Dp`） | `.rotate(45.dp)` 改为 `.rotate(45f)`（45° 小三角） | 已修复，0 错误 |

### 2.7 `ui/v2/components/InlineEmojiText.kt`（16 条，B；多数为同一根因的级联报错）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 17 | InlineEmojiText.kt:12:33 | B | Compose BOM 2024.12.01（ui/foundation 1.7.6）中 `InlineTextContent` 已位于 `androidx.compose.foundation.text`，旧 import `androidx.compose.ui.text.InlineTextContent` 不存在（已解包 `foundation-android-1.7.6.aar` 核对类路径 `androidx/compose/foundation/text/InlineTextContent.class`） | import 改为 `androidx.compose.foundation.text.InlineTextContent` | 已修复，0 错误 |
| 18 | InlineEmojiText.kt:40:20 | B | `remember(...)` 块因 `InlineTextContent` 未解析导致返回类型推断失败（级联） | 随 #17 修复 | 已修复，0 错误 |
| 19 | InlineEmojiText.kt:40:20 | B | 类型参数 `T` 无法推断（级联） | 随 #17 修复 | 已修复，0 错误 |
| 20 | InlineEmojiText.kt:40:55 | B | `remember` 末参 lambda 参数类型无法推断（级联） | 随 #17 修复 | 已修复，0 错误 |
| 21 | InlineEmojiText.kt:41:44 | B | `LinkedHashMap<String, InlineTextContent>()` 中类型未解析 | 随 #17 修复 | 已修复，0 错误 |
| 22 | InlineEmojiText.kt:48:25 | B | `AnnotatedString.Builder.appendInlineContent` 扩展在 1.7.6 位于 `androidx.compose.foundation.text`（`InlineTextContentKt.appendInlineContent`），缺 import | 新增 `import androidx.compose.foundation.text.appendInlineContent` | 已修复，0 错误 |
| 23 | InlineEmojiText.kt:49:17 | B | `InlineTextContent(...)` 构造参数类型推断失败（级联） | 随 #17/#22 修复 | 已修复，0 错误 |
| 24 | InlineEmojiText.kt:49:30 | B | 构造器类型 `InlineTextContent` 未解析 | 随 #17 修复 | 已修复，0 错误 |
| 25 | InlineEmojiText.kt:51:33 | B | `Placeholder.width` 形参为 `TextUnit`，误传 `Dp`（`emojiSize`） | 改为 `emojiSize.value.sp`（新增 `import androidx.compose.ui.unit.sp`）；占位盒内 `Image` 用 `fillMaxSize()`，数值与 dp 等宽即可 | 已修复，0 错误 |
| 26 | InlineEmojiText.kt:52:34 | B | `Placeholder.height` 同为 `TextUnit`，误传 `Dp` | 同上改为 `emojiSize.value.sp` | 已修复，0 错误 |
| 27 | InlineEmojiText.kt:56:21 | B | `Image(...)` 报「@Composable invocations can only happen from a @Composable function」：`InlineTextContent` 构造未解析时其 trailing lambda 未被识别为 `@Composable` | 构造解析后 trailing lambda 为 `@Composable (String) -> Unit`，`Image` 调用合法 | 已修复，0 错误 |
| 28 | InlineEmojiText.kt:57:35 | B | `painterResource(...)` 同样处于非 Composable 上下文（级联） | 随 #27 修复 | 已修复，0 错误 |
| 29 | InlineEmojiText.kt:64:37 | B | `builder.toAnnotatedString() to inline` 的 `to` 因 `inline` 类型失败而无法推断 `Pair` | 随 #17 修复 | 已修复，0 错误 |
| 30 | InlineEmojiText.kt:64:37 | B | `Pair` 类型参数 `B` 无法推断（级联） | 随 #17 修复 | 已修复，0 错误 |
| 31 | InlineEmojiText.kt:67:25 | B | `rendered.first` 被误判为函数调用（`rendered` 类型推断失败，级联） | 随 #29 修复 | 已修复，0 错误 |
| 32 | InlineEmojiText.kt:68:34 | B | `rendered.second` 未解析（级联） | 随 #29 修复 | 已修复，0 错误 |

### 2.8 `ui/v2/pages/ChatsPage.kt`（10 条，B/C 混合）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 33 | ChatsPage.kt:110:25 | C/B | `when` 被判定非穷尽：`HomePlusMenuLogic.HomeMenuOutcome` 嵌套引用不存在，导致两个 `is` 分支失效 | 修正类型引用后 `when` 覆盖 `Navigate`/`Blocked` 两变体，穷尽 | 已修复，0 错误 |
| 34 | ChatsPage.kt:111:50 | C | `HomeMenuOutcome` 是 `com.wxlike.mobile.ui.v2.components` 下的**顶层 sealed interface**（`HomePlusMenuLogic.kt:23`），并非 `HomePlusMenuLogic` 的嵌套类型 | 新增 `import ...components.HomeMenuOutcome`；`HomePlusMenuLogic.HomeMenuOutcome.Navigate` 改为 `HomeMenuOutcome.Navigate` | 已修复，0 错误 |
| 35 | ChatsPage.kt:111:92 | B | `outcome.route` 因 `outcome` 类型未解析而报错（级联） | 随 #34 修复，`Navigate.route: String` 可访问 | 已修复，0 错误 |
| 36 | ChatsPage.kt:115:63 | B | `else -> toast("...${outcome.route}")` 中 `route` 未解析（级联） | 随 #34 修复 | 已修复，0 错误 |
| 37 | ChatsPage.kt:117:50 | C | 同 #34，`HomePlusMenuLogic.HomeMenuOutcome.Blocked` 不存在 | 改为 `HomeMenuOutcome.Blocked` | 已修复，0 错误 |
| 38 | ChatsPage.kt:117:91 | B | `outcome.reason` 未解析（级联） | 随 #37 修复，`Blocked.reason: String` 可访问 | 已修复，0 错误 |
| 39 | ChatsPage.kt:137:13 | B | 无主语 `when { ... }` 的分支条件必须是 `Boolean`，而 `is ChatsUiState.Failed` 是类型检查表达式（仅在带主语 `when` 中合法） | 改为 `state is ChatsUiState.Failed ->`（布尔条件） | 已修复，0 错误 |
| 40 | ChatsPage.kt:138:33 | B | `state.message` 未解析：`is` 分支未生效，`state` 未被 smart cast 为 `Failed` | 改为 `state is ChatsUiState.Failed` 后分支内 smart cast，`state.message` 可访问 | 已修复，0 错误 |
| 41 | ChatsPage.kt:142:13 | B | 同 #39，`is ChatsUiState.Ready` 非法 | 改为 `state is ChatsUiState.Ready ->` | 已修复，0 错误 |
| 42 | ChatsPage.kt:143:31 | B | `state.items` 未解析（smart cast 失败，级联） | 随 #41 修复，`state.items` 可访问 | 已修复，0 错误 |

### 2.9 `ui/v2/pages/MePage.kt`（1 条，B；按交接更新 #1 一并修复）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 43 | MePage.kt:146:45 | B | `me` 是 `by remember { mutableStateOf<FfiProfile?>(null) }` 委托属性，`if (me != null)` 后无法 smart cast 到 `FfiProfile`，`me.userId` 报错 | 在 `Text(...)` 前拷局部 `val meProfile = me`，分支改为 `meProfile != null -> "ID：${meProfile.userId}"`（局部 val 可 smart cast）。仅最小修复，未删文件、未动 `ui/v2/pages/profile/**` | 已修复，0 错误 |

### 2.10 `ui/v2/pages/money/RedPacketCoverPage.kt`（3 条，B）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 44 | RedPacketCoverPage.kt:111:70 | B | `Modifier.padding(horizontal = 16.dp, top = 6.dp, bottom = 8.dp)` 混用了 `horizontal` 与 `top/bottom`：`padding` 仅有 `(all)`、`(horizontal,vertical)`、`(start,top,end,bottom)`、`(PaddingValues)` 四个重载，无此组合 | 改为 `padding(start = 16.dp, end = 16.dp, top = 6.dp, bottom = 8.dp)` | 已修复，0 错误 |
| 45 | RedPacketCoverPage.kt:162:72 | B | 同 #44（`horizontal=16, top=10, bottom=8`） | 改为 `start/end/top/bottom` 显式四向 | 已修复，0 错误 |
| 46 | RedPacketCoverPage.kt:217:27 | B | `pickedUri` 是 `by remember` 委托属性，`if (showLocalPreview && pickedUri != null)` 后无法 smart cast 为 `Uri`，传给 `CoverPreviewImage(uri = ...)` 报错 | 在 `if` 前拷 `val pickedUriValue = pickedUri`，条件与传参均改用局部 val（`pickedUriValue` 可 smart cast 为非空 `Uri`） | 已修复，0 错误 |

### 2.11 `ui/v2/pages/money/TransferFlowPage.kt`（1 条，B）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 47 | TransferFlowPage.kt:489:41 | B | `Modifier.padding(horizontal = 18.dp, top = 2.dp)` 混用 `horizontal` 与 `top`，无匹配重载 | 改为 `padding(start = 18.dp, end = 18.dp, top = 2.dp)` | 已修复，0 错误 |

### 2.12 `ui/v2/pages/money/WalletPage.kt`（5 条，B）

| # | 文件:行 | 类别 | 根因 | 修法 | 修后状态 |
|---:|---|---|---|---|---|
| 48 | WalletPage.kt:123:45 | B | `balance` 是 `by remember { mutableStateOf<FfiWalletBalance?>(null) }` 委托属性，`if (balance != null)` 后无法 smart cast，`balance.availableCents` 报错 | 在 `if` 前拷 `val balanceValue = balance`，块内改用 `balanceValue.availableCents` | 已修复，0 错误 |
| 49 | WalletPage.kt:128:52 | B | 同上，`balance.totalCents`（同一行第 1 处） | 改用 `balanceValue.totalCents` | 已修复，0 错误 |
| 50 | WalletPage.kt:128:105 | B | 同上，`balance.lockedCents` | 改用 `balanceValue.lockedCents` | 已修复，0 错误 |
| 51 | WalletPage.kt:128:131 | B | 同上，`balance.currency` | 改用 `balanceValue.currency` | 已修复，0 错误 |
| 52 | WalletPage.kt:152:66 | B | `Modifier.padding(horizontal = 16.dp, top = 8.dp, bottom = 6.dp)` 混用重载（同 #44） | 改为 `padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 6.dp)` | 已修复，0 错误 |

> 计数核对：4 + 7 + 1 + 2 + 1 + 1 + 16 + 10 + 1 + 3 + 1 + 5 = **52**，与起点日志 `grep -c '^e:' = 52` 完全一致。

---

## 3. 关键签名核对依据（生成绑定 / Rust 源码，只读）

- `FfiFriendTarget`（`crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt:7562`）：`sealed class`，变体 `UserId(v1: String)` / `Handle(v1: String)` / `Phone(v1: String)`。
  Rust 映射（`crates/ffi/src/client/mod.rs:255-272`）：`UserId → ("to_user_id", value)`、`Handle → ("to_handle", value)`、`Phone → ("to_phone", value)`；文档明确 `UserId` 为「16 位十六进制 user_id（旧语义）」。
- `WxlikeClient.friendRequestCreate(target: FfiFriendTarget, message: String)`（生成绑定 `wxlike_ffi.kt:3154` 接口、`:3891` 实现）。
- `FfiProfile`（`wxlike_ffi.kt:5949-5965`）：`userId/name/avatar/signature/gender/region/phone` 均为非空 `String`（phone KDoc：仅本人资料有值，他人/旧服务端为空串）。
- `WxlikeClient.updateProfile(name: String?, avatar: String?, signature: String?, gender: String?, region: String?, phone: String?): FfiProfile`（`wxlike_ffi.kt:3507` 接口、`:4864` 实现）。
  Rust 语义（`crates/ffi/src/client/mod.rs:320-353`）：`None` 省略该键（不修改），`Some("")` 显式清空；`phone` 非空做格式校验，非法 422。
- `FfiTranslationException`（`wxlike_ffi.kt:7675-7696`）：`sealed class : kotlin.Exception()`，唯一变体 `Translation(val code: String, val detail: String)`，`message` 被重写为 `code=..., detail=...`；错误处理器 `FfiConverterTypeFfiTranslationError`。
- Compose 1.7.6（BOM `2024.12.01`）：`InlineTextContent` 与 `appendInlineContent` 位于 `androidx.compose.foundation.text`（解包 `foundation-android-1.7.6.aar` 验证）；`Placeholder(width, height, verticalAlign)` 的宽高为 `TextUnit`（`ui-text-android-1.7.6.aar`，`javap` 构造器签名 `(long, long, int, DefaultConstructorMarker)`）。

---

## 4. 仍然 BLOCKED / 需说明的项

1. **编译门禁：无 BLOCKED。** 52 个 `e:` 全部清零，`BUILD SUCCESSFUL`、`EXIT=0`（含原计划保留的 MePage.kt:146，已按更新 #1 修复）。
2. **非阻断 warning（既有问题，未在本轮修改，不影响 BUILD SUCCESSFUL）**：
   - `VoicePlayer.kt:112/120` `isSpeakerphoneOn` deprecated；
   - `ShareTargetActivity.kt:59` `getParcelableExtra` deprecated（已用 `@Suppress` 风格的既有写法，未改）；
   - `PagesA.kt:750` Condition always false（其他代理负责的页面）；
   - `AndroidDiscoverPlatform.kt:207` `createCaptureSession` deprecated。
3. **真实功能缺口（非编译错误，沿用既有诚实标注）**：`gender/region/phone` 在 App UI 层（`ui/v2/pages/profile/**`，另一代理负责、本轮未触碰）尚无采集入口。本轮在 `WxlikeCore.updateProfile` 已补齐三个可空形参并正确透传（默认 `null` = Rust `None` 不提交）；`CoreRepository.updateProfile` 仍保持原有 `name/avatar/signature` 三参签名（其调用 `wxlike.updateProfile(name, avatar, signature)` 因新参有默认值而继续编译通过），故 UI 暂不能经 Repository 传这三个字段。后续我页/资料代理若要采集，可在 `CoreRepository` 增加同名可选参数转发，无需再动 FFI。
4. **并发改动提示**：`git status` 中 `CoreRepository.kt`、`WxIcons.kt`、`WxNav.kt`、`WxTheme.kt`、`IntegrationMatrix.kt`、`PagesA-E.kt` 以及 `crates/ffi/**`、`ui/v2/pages/profile/**` 的改动来自其他代理（FFI 重生成 / 发现线 / 通讯录 / 通话 / 我页）。本轮**未对这些文件做任何写操作**；ROUND1/ROUND2 编译基于当时磁盘全量源码，结果为绿。

---

## 5. 约束符合性

- 未修改 `crates/ffi/**`、`crates/ffi/generated/**`（`git status` 中 `crates/ffi` 的 `M` 为 FFI 代理既有改动，非本轮产生）。
- 未修改 `ui/v2/pages/profile/**`（MePage.kt 位于 `ui/v2/pages/`，不在该目录内，且按更新 #1 仅做最小修复）。
- 未新增依赖（仅使用既有 `androidx.compose.foundation` / `ui-text` 等 API）。
- 未执行 `regenerate.sh` / bindgen；未写 `local.properties`（仅用 `JAVA_HOME` / `ANDROID_HOME` / `ANDROID_SDK_ROOT` / `PATH` 环境变量）。
- 未做任何 git 写操作（仅 `git status` 只读核对）；未删除任何文件。
- 改动文件恰好 12 个，与 52 个错误所在文件一一对应：
  `core/WxlikeCore.kt`、`data/TranslationDirectClient.kt`、`ui/feature/voice/VoiceRecordOverlay.kt`、`ui/share/ShareTargetActivity.kt`、`ui/v2/components/BuiltInEmojiPanel.kt`、`ui/v2/components/HomePlusMenu.kt`、`ui/v2/components/InlineEmojiText.kt`、`ui/v2/pages/ChatsPage.kt`、`ui/v2/pages/MePage.kt`、`ui/v2/pages/money/RedPacketCoverPage.kt`、`ui/v2/pages/money/TransferFlowPage.kt`、`ui/v2/pages/money/WalletPage.kt`。

---

## 6. 最终 `gradle :app:compileDebugKotlin --offline` 原始末几行

ROUND1（真正执行编译、0 错误的那一轮，`/home/user/qa-logs/gradle-round1.log` 末尾原文）：

```
> Task :app:compileDebugKotlin
w: file:///home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/feature/voice/VoicePlayer.kt:112:16 'var isSpeakerphoneOn: Boolean' is deprecated. Deprecated in Java.
w: file:///home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/feature/voice/VoicePlayer.kt:120:16 'var isSpeakerphoneOn: Boolean' is deprecated. Deprecated in Java.
w: file:///home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/share/ShareTargetActivity.kt:59:35 'fun <T : Parcelable!> getParcelableExtra(p0: String!): T?' is deprecated. Deprecated in Java.
w: file:///home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesA.kt:750:36 Condition is always 'false'.
w: file:///home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesA.kt:750:52 Condition is always 'false'.
w: file:///home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/discover/platform/AndroidDiscoverPlatform.kt:207:20 'fun createCaptureSession(p0: (MutableList<Surface!>..List<Surface!>), p1: CameraCaptureSession.StateCallback, p2: Handler?): Unit' is deprecated. Deprecated in Java.

BUILD SUCCESSFUL in 1m 40s
16 actionable tasks: 2 executed, 14 up-to-date
```

ROUND2（最终复跑，`/home/user/qa-logs/gradle-round2.log` 末尾原文）：

```
> Task :app:processDebugManifestForPackage UP-TO-DATE
> Task :app:processDebugResources UP-TO-DATE
> Task :app:compileDebugKotlin UP-TO-DATE

BUILD SUCCESSFUL in 30s
16 actionable tasks: 1 executed, 15 up-to-date
```

两轮 shell 回显均为 `EXIT=0`、`ERRORS=0`（ROUND1 `EXIT=0 ERRORS=0`；ROUND2 `EXIT=0 ERRORS=0`）。
