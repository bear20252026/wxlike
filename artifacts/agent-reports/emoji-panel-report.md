# 内置表情面板 + 多表情单气泡 验收报告

- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 范围：Android（`apps/mobile-android`）+ 桌面 Web（`apps/desktop-web`）同一 `[emoji:0xx]` token 体系
- 日期：2026-12-13
- 结论：**6 项验收全部有可复跑证据**；唯一无法在本机闭环的是「真机/模拟器像素级 1:1 截图」（本机无模拟器/真机，按红线不编造，记 BLOCKED）。

---

## 0. 结论速览

| # | 验收项 | 结论 | 核心证据 |
|---|--------|------|----------|
| 1 | 面板视觉 1:1 | **功能特征逐项核对完成；像素 1:1 BLOCKED** | 设计图 URL 实际指向通讯录/通话页（见 1.0），改用仓库内原型 + 任务枚举特征逐项映射行号（见 1.2） |
| 2 | 最近使用持久化 | **是** | SharedPreferences 生产实现 + 纯 JVM 文件存储重启测试，`OK (14 tests)` |
| 3 | 3 表情 = 1 条绿气泡 | **是** | `EmojiTokenLogicTest` 9 例断言单次发送/连续 token/3 个 emoji 段；并补齐 UI 发送钮 |
| 4 | 发送后重进仍内联 | **是** | 服务端原样存 text（`server/src/history/model.rs:167-171`）→ FFI → `InlineEmojiText` 解析渲染，无图片 URL 假方案 |
| 5 | 零泄漏 | **是（含 4 处额外加固）** | 会话列表/引用/搜索/通知/分享转发逐面 file:line；移动通知面不存在已举证 |
| 6 | 桌面端同 token 渲染 | **是** | 新增 `EmojiText` + 86 个同源 webp，vitest `--pool=vmThreads` 8 passed；全量 403 passed |

编译门禁：`gradle :app:compileDebugKotlin --offline --rerun-tasks` → **BUILD SUCCESSFUL，0 个 `e:` error**（日志 `artifacts/agent-reports/logs/gradle-compile-forced.log`）。

---

## 1. 面板视觉 1:1（设计特征 → 代码行号）

### 1.0 先说明：任务给的两张设计图 URL 与表情面板无关（如实记录）

任务指定的两张参考图经 `curl -sIL` 跟随 302 后下载并人工查看：

| URL | 302 落地 | 实际画面 | 尺寸 / sha256 |
|-----|----------|----------|---------------|
| `https://aka.doubaocdn.com/s/Dub1Y87RNO` | `https://bot-chat-image.doubaocdn.com/...webp` | **微信「通讯录」页**（新的朋友/群聊/标签/公众号 + 底部 Tab） | 1200×2670 WebP；`32521c8d7bca751283aa4684a42dc6937569cf2a3652d99e2482e3baf2c245e2` |
| `https://aka.doubaocdn.com/s/pGWC4KeUV4` | `https://lf-mc.../rc/...webp` | **语音通话等待页**（「等待对方接受邀请」） | 1102×2035 WebP；`c885b1bbfb4fe880f12d8716c6241f26abf0b976a9adeecc449c8690a2e5ca22` |

原图存档：`artifacts/agent-reports/design/emoji-panel-1.png`、`emoji-panel-2.png`（扩展名 .png，实为 WebP）。
**因此无法对这两张图做表情面板像素级 1:1 比对**；本机也无模拟器/真机可截图（红线明确「别编」）。替代基线：

1. 任务文字枚举的面板特征：分栏、间距、图标底板、最近/节庆切换、发送按钮态；
2. 仓库自带原型 `design/ui-v2/prototype/src/components/phone/PhoneScreensA.tsx:225-256`（手机端表情面板：pill 分栏、8 列网格、选中浅绿底板、草稿出现后绿色发送钮）；
3. 微信表情面板通用范式（顶部三栏、网格、点选入草稿、发送在输入栏）。

### 1.1 面板当前实现（磁盘最新版，`BuiltInEmojiPanel.kt`，388 行）

> 该文件在本线工作期间被并行代理重写为 8 列结构，以下行号以报告撰写时重新 Read 的磁盘内容为准。

| 设计特征 | 代码位置（文件:行） | 实现说明 |
|----------|--------------------|----------|
| 面板容器：顶部圆角 14dp、高 352dp、底色 `WxColor.chatBar` | `BuiltInEmojiPanel.kt:47-48`（常量 `PANEL_H=352.dp`/`PANEL_BG`）、`:82-88`（`fillMaxWidth().height(PANEL_H).clip(RoundedCornerShape(topStart=14,topEnd=14)).background(PANEL_BG)`） | 底部弹层形态 |
| 顶部拖拽手柄（34×4dp 圆角条，55% 墨色） | `BuiltInEmojiPanel.kt:89-102` | 15dp 高居中 Box + `WxColor.ink4.copy(alpha=0.55f)` |
| 标题栏「表情 · N 个内置」+ 右侧「收起」 | `BuiltInEmojiPanel.kt:104-132`（标题 `:110-115`、计数 `:116-121`、收起 `:123-131`） | 收起走 `onDismiss` |
| **三栏分栏：全部 / 最近 / 节庆** | 状态 `:73`（`EmojiTab.All/Recent/Festive`，枚举 `:52`）；Tab 行 `:134-190`；内容切换 `:194-198` | 任务要求的三栏齐备 |
| 全部 Tab 按钮（封面图底板） | `BuiltInEmojiPanel.kt:141-154` | 取 `all.firstOrNull()` 作封面，2dp 内边距 Fit |
| 最近 Tab 按钮（心形图标） | `BuiltInEmojiPanel.kt:155-167` | 仅用 `WxIcons.Favorites.Heart`（`:162`，未新增图标）；选中 `WxColor.ink`、未选 `WxColor.ink2`（`:164`） |
| 节庆 Tab 按钮（封面图底板） | `BuiltInEmojiPanel.kt:168-181` | 取 `festive.firstOrNull() ?: all.firstOrNull()` |
| Tab 选中底板（40dp 圆角 10dp，选中 `WxColor.card`，未选透明） | `BuiltInEmojiPanel.kt:202-219`（`EmojiTabButton`，底板 `:209-214`，选中色 `:213`） | 图标底板特征 |
| Tab 行右侧「最近 N」计数 | `BuiltInEmojiPanel.kt:183-189` | `recent.isNotEmpty()` 时显示 |
| **全部栏**：最近横滑行 + 所有表情 8 列网格 | `AllEmojiGrid` `:221-266`；`GridCells.Fixed(8)` `:228`；网格间距 3dp `:231-232`；内容边距 8/10dp `:230`；最近标题 `:234-236`；最近 `LazyRow` `:241-248`；所有表情标题 `:251-253`；网格 items `:254-256`；底部提示 `:257-264` | 最近优先于全部 |
| **最近栏**：8 列网格 + 空态 | `RecentEmojiGrid` `:268-295`；空态「还没有最近使用的表情」`:280-288` | 空态不空白 |
| **节庆栏**：8 列网格 + 说明文案 | `FestiveEmojiGrid` `:297-321`；说明 `:312-319`（礼盒/红包/烟花，随包内置） | 节庆数据来自 `BuiltInEmoji.festive`（编号 ≥79） |
| 表情格子底板/尺寸 | `EmojiCell` `:369-387`（`aspectRatio(1f)`、8dp 圆角裁剪、3dp 内边距、`ContentScale.Fit`）；`RecentEmojiCell` `:349-367`（42dp `TILE_SIZE` `:50`、8dp 圆角） | 微信范式：表情格透明底、按比例适配 webp |
| 点选行为：写最近 + 刷新 + 入草稿 | `BuiltInEmojiPanel.kt:76-80`（`pick()`：`recordRecent` → 重读 `recent` → `onPick(resId)`） | 点选不关闭面板，可连续点 |
| 最近/节庆切换交互 | Tab `onClick` `:144`/`:158`/`:171`；选中态 `:142`/`:156`/`:169`；图标 tint `:164` | 切换即时换栏 |
| **发送按钮态**（输入栏，微信范式） | `WxChat.kt:207-226`：`value.isNotBlank() || canSend` 时加号位切换为绿底（`WxColor.bubble`，`:215`）白字「发送」（`:221`）、32dp 高（`:213`）、6dp 圆角、14sp Medium（常量 `:60`，参数 `canSend` `:98-99`）；否则保持加号 `:227-244`；接线 `PagesA.kt:762`（`onSend={sendText()}`）、`:763`（`canSend = draftEmoji.isNotEmpty()`） | **本线发现并修复的真实缺口**：原 `WxChatInputBar` 声明了 `onSend` 但 UI 从未渲染发送钮，纯表情草稿无法发送；现已闭环 |
| 表情草稿条（已选缩略图 + 清空） | `PagesA.kt:696-738`：「表情 N」`:705`、缩略图 `:715`、`+N` `:723-725`、清空 `:733` | 草稿在输入栏上方 |
| 面板挂载与 30 个上限 | `PagesA.kt:767-778`（`BuiltInEmojiPanel(onPick=…)`，超限 toast `:770-772`，入草稿 `:773`） | 面板状态为组件内 `remember`（`BuiltInEmojiPanel.kt:73-74`），未塞进 PagesA 巨型 UiState |

### 1.2 与仓库原型 `PhoneScreensA.tsx:225-256` 的差异（需设计确认，非编译问题）

- 原型分栏为「最近 / 收藏 / 热门」三个 pill；本线按**任务文字要求**落地为「全部 / 最近 / 节庆」三栏（`BuiltInEmojiPanel.kt:52`）。
- 原型选中态为浅绿底板 `#E4F5EA`；现实现 Tab 选中用 `WxColor.card` 底板（`:213`），表情格本身透明（微信表情格范式）。
- 原型网格 8 列、格 34dp；现实现 8 列（`:228` 等）、表情格 `aspectRatio(1f)` 自适应（`:374`），与 86 个真实 webp 比例一致。
- 原型发送钮在草稿非空时由加号变绿色渐变「发送」；现实现为 `WxColor.bubble` 纯绿底（`WxChat.kt:214`），状态机一致（加号 ↔ 发送钮）。

### 1.3 仍 BLOCKED 的视觉项

- 两张任务参考 URL 失配（见 1.0），**像素级 1:1 比对与真机/模拟器截图 BLOCKED**：本机无 Android 模拟器/真机，按红线不编造截图；建议补正确的表情面板设计稿 URL 或设备截图后，按 1.1 表逐格复核间距/色值。

---

## 2. 最近使用持久化（跨进程、≤24、最近优先、去重）

### 2.1 生产实现（真 SharedPreferences，非内存 Map）

- `BuiltInEmoji.kt:25-26`：`PREFS = "wxlike_builtin_emoji"`、`KEY_RECENT = "recent_entries"`；
- `BuiltInEmoji.kt:90-95` `recent(context)`：从 `SharedPreferences` 读逗号串 → 映射回 drawable id → `distinct()`；
- `BuiltInEmoji.kt:97-108` `recordRecent(context, resIds)`：本次点选名 → 仓库合并写回；
- `BuiltInEmoji.kt:111-112`：`EmojiRecentRepository(SharedPrefsKeyValueStore(prefs), KEY_RECENT, 24)`；
- `BuiltInEmoji.kt:114-120`：`SharedPrefsKeyValueStore` 适配器，`putString` 走 `prefs.edit().putString(...).apply()`（MODE_PRIVATE，进程重启后仍在）。
- 纯规则层 `EmojiTokenLogic.kt`：`mergeRecent` `:98-104`（`newEntries + previous` → 去重 → `take(24)`，新选在前）、`decodeRecent` `:106-109`、`encodeRecent` `:112`、`KeyValueStore` 接口 `:117-123`、`EmojiRecentRepository` `:126-145`。

### 2.2 可跑测试（纯 JVM，kotlinc + JUnit4，真实文件存储模拟跨进程重启）

测试文件：`apps/mobile-android/app/src/test/java/com/wxlike/mobile/data/EmojiRecentRepositoryTest.kt`（5 例）。
关键设计：测试用 `FileKeyValueStore`（`java.util.Properties` 落盘到临时文件）实现同一 `KeyValueStore` 接口；「重启」= 新建仓库 + 新建存储实例指向同一文件。覆盖：逐次点选 25 个 → 恰好 24 条且最新在前、最早被挤出；新实例重读同一文件 → 跨重启存活；重复点选旧表情 → 置顶且不重复；批量含重复 → 去重并截断 24；空记录不覆盖。

复跑命令（脚本已归档 `artifacts/agent-reports/run-emoji-junit.sh`，classpath 取本机 gradle 缓存）：

```bash
bash artifacts/agent-reports/run-emoji-junit.sh
```

测试输出原文（`artifacts/agent-reports/logs/emoji-junit.log`）：

```
JUnit version 4.13.2
..............
Time: 0.681

OK (14 tests)
```

> 14 = `EmojiTokenLogicTest` 9 例 + `EmojiRecentRepositoryTest` 5 例。生产 SharedPreferences 适配器是 `EmojiRecentRepository` 的薄封装，合并/去重/上限/编解码逻辑全部由上述测试覆盖；Android 框架本身的 SharedPreferences 跨进程持久化由平台保证（MODE_PRIVATE 落盘 XML）。

---

## 3. 3 个表情 = 1 条绿气泡（草稿 tokens → 单条 SendBody.text → 内联渲染）

### 3.1 生产链路（最小接线，PagesA 不做大块新增）

1. 面板点选只入草稿：`PagesA.kt:768-778`（`draftEmoji = draftEmoji + resId`，上限 30）；
2. 发送 `PagesA.kt:214-276` `sendText()`：
   - `:219-221` 草稿 resId → token（`BuiltInEmoji.token`，形如 `[emoji:001]`）；
   - `:222` `EmojiTokenLogic.composePayload(emojiTokens, text)` 拼成**一条** text（连续 token 在前 + trim 文字）；
   - `:225` 空载荷/发送中守卫；
   - `:230-237` 只 add 一个本地气泡（`LocalSentBubble`）；
   - `:242-246` **只调用一次** `r.sendTextReply(...)`（回复）或 `r.sendText(...)`（普通）；
   - `:259` 成功后清空 `draftEmoji`；
3. 气泡渲染：`PagesA.kt:1430-1443` `TextBubble` → `InlineEmojiText`（`:1435`），`InlineEmojiText.kt:45` 调 `BuiltInEmoji.parts` 解析，`:50-51` 用 `appendInlineContent` + `InlineTextContent` 内联成图片；
4. 发送按钮态补齐：`WxChat.kt:207-230`（加号位 ↔ 绿色发送钮），`PagesA.kt:762-763` 接线 `onSend`/`canSend`。**修复前 `onSend` 是死参数、UI 无发送钮，纯表情草稿无法发送**；修复后纯表情草稿（input 为空、`draftEmoji` 非空）也能点绿色「发送」。

### 3.2 可判定 JUnit 断言（红线要求的纯逻辑证据）

测试文件：`apps/mobile-android/app/src/test/java/com/wxlike/mobile/data/EmojiTokenLogicTest.kt`（9 例），关键用例：

- `composePayload_threeEmojiTokens_areContinuousPrefixWithoutSeparator`：`[emoji:001][emoji:002][emoji:003]` 连续无分隔；
- `composePayload_emojiThenText_mergesIntoSingleText`：`[emoji:001][emoji:003]你好`；
- `parseSegments_threeEmojiPayload_yieldsThreeEmojiSegments`：`parseSegments(payload, setOf(1,2,3))` → **3 个 emoji 段**，编号 `[1,2,3]`，且无残留文本段；
- `sendOnce_threeEmoji_invokesSenderExactlyOnceWithSinglePayload`：录制 sender，断言 **`sent.size == 1`** 且唯一载荷为连续三 token；
- 另有发送中守卫、空载荷不发送、混合文本、未知 token 保留、sanitize 降级等用例。

输出原文（同 `OK (14 tests)`，见 2.2）。`InlineEmojiText` 是 Composable 无法在纯 JVM 跑，但其唯一解析来源 `BuiltInEmoji.parts`（`InlineEmojiText.kt:45`）已重构为委托 `EmojiTokenLogic.parseSegments`（`BuiltInEmoji.kt:65-78`），测试断言的就是该解析函数；UI 侧 `InlineEmojiText` 仅负责把段映射成 `InlineTextContent`。

### 3.3 气泡视觉

自己消息气泡走 `WxColor.bubble` 绿底（`PagesA.kt:1392` `bubbleBg = if (b.fromMe) WxColor.bubble else WxColor.card`），文本经 `InlineEmojiText` 内联，3 个表情在**同一个绿气泡**内连续显示，不会拆成 3 条消息。

---

## 4. 发送后重进仍内联（历史消息 token 原样保留，无图片 URL 假方案）

链路证据（发送 → 服务端 → 历史拉回 → 渲染）：

1. **服务端原样存 text，不做 emoji 转换**：`server/src/history/model.rs:167-171` `struct SendBody { … pub(crate) text: String, … }`（`:170`），`:75-76` 序列化 `v["text"] = t.as_str()`；全 `server/src` 目录 `grep -ri emoji` **0 命中**，即服务端不解析、不替换、不存图片 URL。
2. **FFI 原样透传**：`crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt` 的 `ChatMessage.text` 字段（约 `:5164`，注释 `:5160-5163`「kind 为 text/system/recall 时的正文」）。
3. **Android 历史映射**：`PagesA.kt:1271-1287` `ChatMessage.toChatBubble()`，`:1275` `text = text` 原样带入 `ChatBubble`；`LocalSentBubble.toChatBubble()` `:1289-1293` 同理。
4. **渲染侧解析**：`PagesA.kt:1430-1443` `TextBubble` → `InlineEmojiText`（`:1435`）→ `BuiltInEmoji.parts`（`BuiltInEmoji.kt:65-78`）把 `[emoji:0xx]` 映射到**本地 drawable resId**（`items()` 来自 `R.array.builtin_emoji_drawables`，86 个 webp），`InlineEmojiText.kt:50-51` 内联图片。
5. **不是图片 URL 方案**：`BuiltInEmoji.token()`（`BuiltInEmoji.kt:59-62`）产出的是文本标记 `[emoji:001]`；`parts()` 映射的是本地资源 id，全程无网络、无服务端图片地址；桌面端 `emojiAssetUrl()`（`apps/desktop-web/src/win/pages/chat/emoji-token.ts:24-30`）指向**随包同源** `public/builtin-emoji/` 静态资源，也不是服务端 URL。
6. 重进会话时 `r.history(...)` 拉回的 `ChatMessage.text` 仍含原始 token，走同一 `toChatBubble` + `InlineEmojiText`，因此历史消息稳定内联；未知编号 token 按原文保留（`EmojiTokenLogic.kt:55-59`），不会吞内容。

---

## 5. 零泄漏清单（逐面 file:line + 处理方式）

统一原则：**只显示文字的面**走 `BuiltInEmoji.sanitizeTokens` / `displayText`（纯逻辑 `EmojiTokenLogic.sanitize`，`EmojiTokenLogic.kt:64`，把 `[emoji:0xx]` 替换为 `[表情]`）；**聊天气泡**走 `InlineEmojiText` 内联。

| 泄漏面 | 处置 | 文件:行（当前磁盘） |
|--------|------|--------------------|
| 会话列表预览（Android `ChatsPage`） | **无 token 数据面，无需改码**：FFI `ConversationRow` 只有 conv/kind/title/members/unread/pending（`wxlike_ffi.kt:5316-5333`，无 `last_text`）；`ChatsPage.kt:370-383` 预览由 pending/群聊/单聊合成（`:375-378`），渲染在 `:443`，token 无法进入。已在代码注释声明「绝不编造消息内容」 | `ChatsPage.kt:370-383,443` |
| 会话列表预览（桌面真实列表） | **修复**：`conv.last_preview` 是服务端字段，渲染前 `sanitizeEmojiTokens` | `apps/desktop-web/src/win/shell/conversation-list.tsx:25`（import）、`:284`（渲染） |
| 引用回复（回复条 quote 卡片） | **既有处理复核保留**：回复条显示 `BuiltInEmoji.displayText(context, quote.text)`，token 降级为 `[表情]` | `PagesA.kt:648` |
| 引用回复（收到的 quote 卡片） | **无第二泄漏面**：`ChatMessage.quoteOf` 仅为被引用消息 id（FFI 字段），当前气泡 `BubbleContent` 不渲染被引用原文卡片；未来若加 quote 卡片必须走 `displayText` | `PagesA.kt:1283`（`quoteOf = quoteOf`）；气泡分支 `PagesA.kt:1387-1406` 无 quote 原文渲染 |
| 会话内搜索结果 | **既有处理复核保留**：结果行 `BuiltInEmoji.displayText(context, m.text)` | `PagesA.kt:889` |
| 全局搜索结果（Android） | **修复**：`SearchViewModel` 映射消息行时 `BuiltInEmoji.sanitizeTokens(m.text)`（原 `:66` 直接用 `m.text`，会泄漏）；新增 import | `apps/mobile-android/.../search/SearchViewModel.kt:6`、`:66` |
| 通知文案（Android） | **当前无通知发送面（BLOCKED/不存在）**：`main/java` 全量 grep 无 `NotificationManager/NotificationCompat/NotificationChannel/notify(`；`AndroidManifest.xml` 中 `<service>`/`<receiver>` 计数为 0；`NotificationSettingsPage.kt:7-17` 明确为 BLOCKED 占位（FFI 无 `settings.notification.*`，无开关持久化）。故无 token 可泄漏；**未来接入系统通知时必须对正文走 `sanitizeTokens`** | `NotificationSettingsPage.kt:7-17`；`AndroidManifest.xml`（0 组件） |
| 通知文案（桌面） | **修复**：`previewText()` 对消息正文 `sanitizeEmojiTokens` 后再进系统通知；测试断言 `[emoji:001][emoji:002]在吗 → [表情][表情]在吗` | `apps/desktop-web/src/win/pages/notification-pipeline.ts:15`、`:97-103`（`:102`）；测试 `emoji-token.test.tsx` 末组 |
| 分享预览（入站分享确认框） | **无正文预览**：`ShareCompose.kt:286-298` 确认对话框只显示通用句「将发送文本/链接（URL 原样保留）」（`:290-296`），不渲染分享正文；实际发送 `ShareCompose.kt:122-130` 走 `r.sendText`，作为消息内容进入气泡内联，不属于泄漏 | `ShareCompose.kt:286-298,122-130` |
| 转发预览（出站转发对话框） | **无正文预览**：转发目标对话框只列会话标题（`PagesA.kt:789-827`，标题 `:793`、点击 `:809`）；`doForward` `:412-425` 走 `r.forwardMessage(id, targetConv.conv, msg.msgId)` 由服务端按 msgId 转发，客户端不展示被转发正文；桌面 `forward-picker.tsx` 同样只列会话 | `PagesA.kt:412-425,789-827` |
| 收藏快照标签（审计额外加固） | **修复**：先 `sanitizeTokens` 再 `take(40)`，避免截断把 `[emoji:001]` 切成 `[emoji:0` 残片 | `PagesA.kt:462` |
| 系统/撤回居中条（审计额外加固） | **修复**：`sanitizeTokens(b.text)` 后再兜底「系统消息」 | `PagesA.kt:1315` |
| 文件气泡标题（审计额外加固） | **修复**：`sanitizeTokens(b.text)` | `PagesA.kt:1516` |
| 链接气泡标题（审计额外加固） | **修复**：`sanitizeTokens(b.text)` | `PagesA.kt:1534` |
| 桌面悬浮会话列表（审计额外加固） | **修复**：`c.preview` 渲染前降级 | `apps/desktop-web/src/win/pages/overlays.tsx:15`、`:412` |

**评估为不适用、未改码的面**：

- 资金/转账/红包卡片 `ui/v2/pages/money/MoneyCards.kt:51+`：`kind=transfer/redpacket` 正文是服务端 JSON 卡片载荷（memo/金额），token 只可能出现在 `kind=text`，不改资金解析；
- `ChatHistoryPage.kt`（24 行占位）、`PaymentChatPage.kt`、`contacts/ServiceAccountsScreen.kt`：grep 无消息正文 `Text(.text)` 渲染；
- 桌面 `win/data.ts` 演示夹具的 `preview` 仅 demo 模式，真实列表走 `conversation-list.tsx`（已修）。

---

## 6. 桌面端同 token 内联渲染（Windows/macOS 一致）

### 6.1 实现

- 新增 `apps/desktop-web/src/win/pages/chat/emoji-token.ts`：
  - `EMOJI_TOKEN_RE = /\[emoji:(\d{3})\]/g`（`:13`）、`BUILTIN_EMOJI_COUNT=86`（`:16`）；
  - `emojiAssetUrl(index)`（`:24-30`）：`/builtin-emoji/emoji_builtin_001.webp`（兼容 `BASE_URL` 子路径）；
  - `parseEmojiParts(text)`（`:35-55`）：命中 1..86 → emoji 段，未知编号原样保留；
  - `sanitizeEmojiTokens(text)`（`:57-59`）：纯文本面降级。
- 新增 `apps/desktop-web/src/win/pages/chat/EmojiText.tsx`：把段渲染为 `<span><img class="wx-c2-emoji-img">…</span>`，与 Android `InlineEmojiText` 语义对齐。
- 资源：`apps/desktop-web/public/builtin-emoji/emoji_builtin_001..086.webp`（86 个，688K，从 Android `drawable-nodpi` 同源拷贝，保证 Windows/macOS 渲染一致）。
- 接线：
  - 真实气泡 `messages.tsx:504`（`<EmojiText text={m.body.text ?? ""}/>`）；演示气泡 `:58`；系统条 `:40` 走 sanitize；
  - 会话列表 `conversation-list.tsx:284`、悬浮列表 `overlays.tsx:412`、通知 `notification-pipeline.ts:102`；
  - 样式 `chat.css:601-610`（22×22px、`vertical-align:-4px`、`object-fit:contain`）。

### 6.2 测试（vitest，`--pool=vmThreads`，规避本机 forks 池 60s 握手超时）

命令：

```bash
cd apps/desktop-web && npx vitest run src/win/pages/chat/emoji-token.test.tsx --pool=vmThreads
```

输出原文（`artifacts/agent-reports/logs/desktop-emoji-vitest.log`）：

```
 RUN  v5.0.5 /home/user/Doubao/chats/38455306599034882/wt/prefill/apps/desktop-web

 ✓ src/win/pages/chat/emoji-token.test.tsx (8 tests) 49ms

 Test Files  1 passed (1)
      Tests  8 passed (8)
   Duration  44.21s
```

8 例覆盖：连续 3 token → 3 个 emoji 段与 URL；混合文本；未知编号保留；86 范围；sanitize；`<EmojiText/>` 真实渲染 3 张 `<img>` 且无原始 token 文本；通知 `previewText` 不泄漏。

全量回归（`npx vitest run --pool=vmThreads`，日志 `desktop-vitest-all.log`）：**403 passed**；唯一失败套件 `src/shell/adapters/wasm-core.test.ts` 是预存环境问题——`node_modules/wxlike-core` 为指向 `packages/wasm-client` 的软链但 wasm 产物未构建（`Failed to resolve import "wxlike-core"`），该文件与 `package.json` 本线未改动，与表情线无关。`npx tsc --noEmit` 0 error（`desktop-tsc.log`）。

> 桌面端表情**选择器**（composer 表情钮目前仍是「演示态/暂未接入」toast）不在验收 #6 范围内（#6 只要求聊天页对 token 内联渲染）；发送 token 的桌面入口记为剩余债务。

---

## 7. 编译验证

```bash
cd apps/mobile-android
JAVA_HOME=/home/user/toolchains/jdk17 \
ANDROID_HOME=/home/user/toolchains/android-sdk ANDROID_SDK_ROOT=/home/user/toolchains/android-sdk \
PATH=/home/user/toolchains/gradle-8.11.1/bin:$PATH \
gradle :app:compileDebugKotlin --offline --console=plain --rerun-tasks
```

结果（`artifacts/agent-reports/logs/gradle-compile-forced.log`）：

```
> Task :app:compileDebugKotlin
BUILD SUCCESSFUL in 2m 41s
16 actionable tasks: 16 executed
```

`grep -c '^e: '` = **0**；仅有既有 warning（VoicePlayer 弃用 API、ShareTargetActivity 弃用 API、`PagesA.kt:750` 既有 `Condition is always false` 提示、AndroidDiscoverPlatform 弃用 API），无 error。未使用 `--no-daemon`；并行代理打 APK 期间未删其 `jniLibs`/`app/build` 产物，本次未遇锁竞争。

---

## 8. 剩余 BLOCKED / 债务

1. **面板像素级 1:1 与真机截图 BLOCKED**：任务给的两张设计 URL 实际是通讯录/通话页（见 1.0），本机无模拟器/真机；需补正确设计稿或设备截图后按 1.1 表复核。
2. **桌面表情选择器未实现**：`composer.tsx` 表情钮仍为演示 toast；桌面端目前能渲染/接收 token，但不能主动点选发送。
3. **Android 通知发送面不存在**：无 NotificationManager/Manifest 组件，零泄漏为「无面」证据；真实推送接入时必须强制 `sanitizeTokens`。
4. **合并转发无服务端路由**：`PagesA.kt:789` 注释 BLOCKED，当前仅单条转发（按 msgId）。
5. **桌面全量 vitest 预存失败 1 套件**：`wasm-core.test.ts` 依赖未构建的 `wxlike-core`（packages/wasm-client），与本线无关。
6. **面板视觉差异待设计确认**：三栏标签（全部/最近/节庆 vs 原型 最近/收藏/热门）、Tab 选中底板色（card vs 原型浅绿 #E4F5EA）。
7. 并行代理正在打带 native 的 APK；本线未触碰 `crates/**`、`jniLibs/**`、`app/build/**`、`scripts/mobile/build-android-so.sh`，无 git 写操作。

---

## 回执（五行）

1. **任务卡合规**：无 git 写操作；未改 `crates/**`、`apps/mobile-android/app/src/main/jniLibs/**`、`app/build/**`、`scripts/mobile/build-android-so.sh`；UI 层未新增 `import uniffi`（仅 `com.wxlike.mobile.data.*`）；图标仅用既有 `WxIcons.Favorites.Heart`（`BuiltInEmojiPanel.kt:162`），颜色仅用既有 `WxColor`（新增引用 `WxColor.bubble/white` 均为既有 token）；面板状态为组件内 `remember`（`BuiltInEmojiPanel.kt:73-74`），未塞入 PagesA 巨型状态；PagesA 仅最小接线（import 1 行、sendText 拼装替换为 `composePayload`、`canSend` 1 行、4 处 sanitize），未大块新增。
2. **新增/修改文件+行号**：新增 `data/EmojiTokenLogic.kt`（全文，纯逻辑）、`app/src/test/.../EmojiTokenLogicTest.kt`（9 例）、`EmojiRecentRepositoryTest.kt`（5 例）、桌面 `src/win/pages/chat/emoji-token.ts`、`EmojiText.tsx`、`emoji-token.test.tsx`（8 例）、`apps/desktop-web/public/builtin-emoji/emoji_builtin_001..086.webp`（86 个）；修改 `data/BuiltInEmoji.kt`（:25-26,:65-83,:90-120 委托+SharedPreferences 适配）、`ui/v2/pages/PagesA.kt`（:68 import、:219-222 拼装、:762-763 发送钮接线、:462/:1315/:1516/:1534 四处 sanitize；引用既有 :648/:889）、`ui/v2/components/WxChat.kt`（:60,:98-99,:207-244 发送钮）、`ui/v2/pages/search/SearchViewModel.kt`（:6,:66）、`ui/v2/pages/IntegrationMatrix.kt`（:262-266 表情行证据更新）、桌面 `messages.tsx`（:25-26,:40,:58,:504）、`shell/conversation-list.tsx`（:25,:284）、`pages/overlays.tsx`（:15,:412）、`pages/notification-pipeline.ts`（:15,:102）、`chat/chat.css`（:601-608）；**未改** `InlineEmojiText.kt`（仅复核，编译通过）与 `ChatsPage.kt`（无 token 数据面）。
3. **红线逐条**：①「3 表情合成 1 条消息」证据 **是**（JUnit `OK (14 tests)`，`sendOnce` 断言 sender 仅 1 次、payload 连续三 token、`parseSegments` 3 个 emoji 段；UI 发送钮缺口已补）；②`[emoji:0xx]` 零泄漏 **是**（会话列表 `ChatsPage.kt:370-383` 无数据面 + 桌面 `conversation-list.tsx:284`、引用 `PagesA.kt:648`、会话内搜索 `:889`、全局搜索 `SearchViewModel.kt:66`、通知移动面不存在举证 + 桌面 `notification-pipeline.ts:102`、分享 `ShareCompose.kt:286-298`、转发 `PagesA.kt:412-425,789-827`，另加固收藏/系统/文件/链接/桌面悬浮 5 处）；③最近持久化 **是**（SharedPreferences `BuiltInEmoji.kt:25-26,90-120` + 纯 JVM 文件重启测试 5 例，≤24/最近优先/去重）；④`gradle :app:compileDebugKotlin --offline` **0 error**（强制重编 BUILD SUCCESSFUL）；⑤桌面 vitest `--pool=vmThreads` **8 passed**、全量 403 passed。
4. **面板四态**：全部栏（最近横滑 + 8 列全量网格，`BuiltInEmojiPanel.kt:221-266`）、最近栏（8 列网格 + 空态，`:268-295`）、节庆栏（8 列网格 + 说明，`:297-321`）、发送按钮态（输入栏加号 ↔ 绿底白字「发送」，`WxChat.kt:207-244` + `PagesA.kt:762-763`）。
5. **剩余债务**：设计 URL 失配致像素 1:1/真机截图 BLOCKED；桌面表情选择器未实现（仅渲染）；Android 通知发送面不存在（接入时须 sanitize）；合并转发服务端无路由；桌面 `wasm-core.test.ts` 预存失败（wxlike-core 未构建）；面板三栏标签/选中色与原型差异待设计确认。
