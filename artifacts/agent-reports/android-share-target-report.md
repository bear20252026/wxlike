# Android 系统分享入口（文本/链接 · 单图 · 多图）实现报告

- 分支 / 工作树：`build/prefill-server` @ `/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 本轮范围：WxLike 出现在 Android 系统分享列表，接收文本/链接、单图、多图；进入“选择聊天”页带预览，选会话后才发送；图片复用既有 `CoreRepository.sendImage` 分片上传；多图逐张、部分失败可重试；通用文件标 BLOCKED；纯 JVM 解析单测 + 静态核对 + 验收步骤。
- **结论（不伪造）**：分享入口的**代码层已落盘**（Manifest 三类 filter、纯 JVM 解析器 + 17 例单测真实通过、cache 图片准备器经 android.jar 编译、独立 Activity + 选择聊天 Compose、数据层最小接线）。**本机未跑通 Android 整体编译、未装 APK、未做真机分享验证**（见 §8 BLOCKED）。“分享入口已接”与“通用文件消息未支持”严格区分，见 §9。

---

## 1. 改动文件清单

### 1.1 本轮新增（5 个文件，均未提交，无 git 写操作）

| 文件 | 作用 |
| --- | --- |
| `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/share/ShareIntentParser.kt` | **纯 JVM** intent 解析层（不依赖 `android.*`）：`ShareIntentInput` / `ShareClipItem` / `ShareParseResult`（TextContent / ImageContent / Empty / UnsupportedKind）+ `ShareIntentParser.parse`。 |
| `apps/mobile-android/app/src/test/java/com/wxlike/mobile/ui/share/ShareIntentParserTest.kt` | JUnit4 单测 **17 例**，覆盖文本/URL 原样、clipText 回退、空内容、单图、多图顺序去重合并、非图片 PDF/`*/*`/未知 action/null type。 |
| `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/share/ShareImagePreparer.kt` | 把 `content://`/`file://` 图片复制到应用 cache，校验 **MIME** 与 **20 MiB 上限**，流式拷贝超限即中止删除；输出 `Ok(cacheFile,mime,displayName,size)` 或 `Invalid(reason)`。 |
| `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/share/ShareTargetActivity.kt` | 薄 Activity：`onCreate` 抽取 intent → 注入共享 `WxlikeApp.container` → `ShareTargetScreen`；`onClose=finish()`，`onOpenMain` 跳 MainActivity 后 finish。 |
| `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/share/ShareCompose.kt` | “选择聊天”页：内容预览、会话列表、发送确认、逐图进度、结果汇总与失败重试。 |

### 1.2 本轮修改（3 个既有文件，仅最小接线）

| 文件 | 本轮增量（仅限分享所需） |
| --- | --- |
| `apps/mobile-android/app/src/main/AndroidManifest.xml` | 新增 `.ui.share.ShareTargetActivity`（`exported="true"`、`theme=Theme.WxlikeMobile`）与 **3 个 intent-filter**（见 §2 原文）。**未新增任何权限**。 |
| `apps/mobile-android/app/src/main/java/com/wxlike/mobile/data/CoreRepository.kt` | `sendImage(...)` 增加两个**可选参** `mime: String? = null`、`idempotencyKey: String? = null`，内部 `resolvedMime` / `finalKey`；默认行为不变（向后兼容）。**注意：该文件为共享文件，diff 中 `transferCreate` 等 hunk 属于钱包/转账工作流，非本轮改动，本轮未触碰。** |
| `apps/mobile-android/app/src/main/java/com/wxlike/mobile/data/ImageHasher.kt` | 为 `file://` cache URI 补 `querySize`（本地文件长度兜底）与 `queryDisplayName`（路径末段兜底），使复制到 cache 的图片能走既有 `sendImage`（其内部 `querySize/sha256/readChunks` 经 `ContentResolver` 对 `file://` 同样可用）。 |

> 边界遵守：**未修改** `crates/ffi/src/**`、未跑 `cargo build -p wxlike-ffi --features bindgen`、未跑 `crates/ffi/regenerate.sh`；**未碰** `crates/features/commerce/**`、`apps/mobile-android/**` 中转账/红包/钱包页面与卡片、`PagesE.kt` 的 TransferPage/RedPacketPage；未改 `MainActivity`、`WxNav`、`PagesA.kt`（本轮）；未新增资金类消息类型。

---

## 2. Manifest 片段原文（只注册三类，禁止 `application/*`、`*/*`）

文件：`apps/mobile-android/app/src/main/AndroidManifest.xml`（位于 `<application>` 内、`MainActivity` 之后）

```xml
<!--
  系统分享入口（独立 Activity，隔离分享态，不打断 MainActivity 的登录/导航栈）。
  只注册当前 msg.send 真正支持的三类：text/plain、image/*（单图）、image/*（多图）。
  刻意不注册 application/* 与 */*：通用文件（PDF/zip 等）服务端尚无 file kind，
  注册了就是假入口；这类内容在 ShareTargetActivity 内明确提示 BLOCKED。
  不申请 READ_EXTERNAL_STORAGE：靠分享 intent 的 FLAG_GRANT_READ_URI_PERMISSION
  经 ContentResolver 读取，并复制到应用 cache 后再走既有分片上传。
-->
<activity
    android:name=".ui.share.ShareTargetActivity"
    android:exported="true"
    android:theme="@style/Theme.WxlikeMobile"
    android:windowSoftInputMode="adjustResize">
    <!-- 文本 / 链接 -->
    <intent-filter>
        <action android:name="android.intent.action.SEND" />
        <category android:name="android.intent.category.DEFAULT" />
        <data android:mimeType="text/plain" />
    </intent-filter>
    <!-- 单张图片 -->
    <intent-filter>
        <action android:name="android.intent.action.SEND" />
        <category android:name="android.intent.category.DEFAULT" />
        <data android:mimeType="image/*" />
    </intent-filter>
    <!-- 多张图片 -->
    <intent-filter>
        <action android:name="android.intent.action.SEND_MULTIPLE" />
        <category android:name="android.intent.category.DEFAULT" />
        <data android:mimeType="image/*" />
    </intent-filter>
</activity>
```

核对要点：

- 仅 3 个 filter：`ACTION_SEND + text/plain`、`ACTION_SEND + image/*`、`ACTION_SEND_MULTIPLE + image/*`；**没有** `application/*`、`*/*`。
- `android:exported="true"`（系统分享面板需要外部可启动）。
- 权限：Manifest 既有 `uses-permission` 仅 `INTERNET`、`ACCESS_NETWORK_STATE`（非本轮新增）；**未声明** `READ_EXTERNAL_STORAGE` / `READ_MEDIA_IMAGES` / `WRITE_EXTERNAL_STORAGE`。读取靠分享方授予的 `FLAG_GRANT_READ_URI_PERMISSION`，且图片先复制进应用私有 `cacheDir`。
- XML 已用 `xml.dom.minidom` 解析通过（well-formed）。

---

## 3. 架构选型与生命周期

### 3.1 为什么选独立 `ShareTargetActivity`（而不是 `singleTask + onNewIntent`）

- 分享是**一次性、隔离**的交互：接收 → 预览 → 选会话 → 发送 → 关闭。独立 Activity 不接入 `MainActivity` 的 `WxNav`/登录导航栈，**不会打断用户当前在 WxLike 内的页面状态**。
- 无需为“分享进来时 MainActivity 已在前台”设计 `singleTask + onNewIntent` 的状态同步与 Compose 导航参数回灌，状态面更小、更易审。
- 与主进程共享同一个 `WxlikeApp.container`（`AppContainer` 单例，内含 `CoreRepository`/登录态），**不另建核心、不另造上传栈**。
- 发送完成或用户关闭时 `finish()`，回到来源 App，符合系统分享预期。
- 未设置 `launchMode`（默认 `standard`）：每次分享由系统新建实例；`onCreate` 从 `intent` 抽取一次输入，`remember(input)` 作为 Compose 键。旋转/重建时重新从同一 intent 抽取，图片会重新复制到 cache（可接受的一次性开销）。

### 3.2 生命周期与核心态

- `onCreate`：`super.onCreate` → `enableEdgeToEdge()` → `extractInput(intent)` → 取 `(applicationContext as WxlikeApp).container` → `setContent { ShareTargetScreen(...) }`。
- `ShareTargetScreen` 收集 `container.coreState`（`Loading/Ready/Failed`）：
  - 非 `Ready`（未登录/核心打开中/失败）：显示“正在连接 WxLike…”或“核心打开失败”，并提供 **“打开 WxLike”** 按钮（启动 `MainActivity` 后 `finish()`），**绝不假装核心可用**。
  - `Ready` 且 `container.repository != null`：加载 `repository.conversations()` 渲染会话列表。
- `onClose = { finish() }`；`onOpenMain` 见上。Activity 不持有需要在 `onDestroy` 释放的资源（协程作用域绑定 Compose，cache 文件由系统清理）。

### 3.3 intent 抽取（Android 类型转换只发生在 Activity）

`extractInput(intent)` 读取：

- `Intent.EXTRA_TEXT`（文本/链接）；
- `Intent.EXTRA_STREAM` 单值（`getParcelableExtra<Uri>`，单图 SEND）；
- `getParcelableArrayListExtra<Uri>(EXTRA_STREAM)`（SEND_MULTIPLE 多图）；
- `intent.clipData`：逐项 `uri` + `contentResolver.getType(uri)`，以及首项 `text`（部分分享方把文本放 ClipData）。

抽取结果是纯数据 `ShareIntentInput`，交给 `ShareIntentParser`（纯 JVM，可单测）。

---

## 4. intent 处理分支（解析器 + 准备器）

| 输入情形 | 解析/准备结果 | UI 行为 |
| --- | --- | --- |
| `ACTION_SEND` + `text/plain`，有 `EXTRA_TEXT`/clipText | `TextContent(text)` | 预览卡**原样**显示文本（含 URL，不伪造链接卡片）；选会话后 `sendText`。 |
| 文本为空但有 clipText | `TextContent(clipText)`（回退） | 同上。 |
| `ACTION_SEND` + `image/*`，单 URI | `ImageContent([uri])` | 准备器复制+校验 → 缩略图预览 → 选会话后 `sendImage`。 |
| `ACTION_SEND_MULTIPLE` + `image/*`，多 URI | `ImageContent(uris)`（**按出现顺序、LinkedHashSet 去重、丢空串**） | 缩略图横排；逐张顺序发送。 |
| 文本/图片 intent 但无内容（空 EXTRA_TEXT、无 URI） | `Empty` | 全屏提示“未读取到可分享的文本或图片内容。” + 关闭。 |
| 非图片 MIME（`application/pdf`、`application/zip`、`*/*` 等） | `UnsupportedKind(detail)` | 明确 **BLOCKED** 文案：通用文件需服务端 `msg.send` 增加 file kind + 落库/同步 + FFI + 气泡渲染，当前不发送。 |
| 未知 action（非 SEND/SEND_MULTIPLE） | `UnsupportedKind` | 同上，提示当前仅注册两类 action。 |
| `type == null` 但带文本 | 防御性按 `TextContent` 处理 | 正常发送（Manifest 已限定 text/plain，正常不会走到）。 |
| `type == null` 且无内容 | `Empty` | 空内容提示。 |
| 图片 MIME 非 `image/*`（如 `application/octet-stream` 且无图片扩展名） | 准备器 `Invalid("不是图片…")` | 预览区逐张红字说明，**不进入上传**。 |
| 图片 > 20 MiB（`OpenableColumns.SIZE` 预检或流式拷贝超限） | 准备器 `Invalid("超过 20MB 上限…")` | 不复制/已复制则删除，明确提示，不静默跳过。 |
| `content://` 读取失败 / 授权失效 / 空文件 | 准备器 `Invalid(原因)` | 预览区红字说明，不发送。 |

> 说明：由于 Manifest **未注册** `application/*`，PDF/zip 等在**系统分享面板里根本不会出现 WxLike**；`UnsupportedKind` 分支是防御性兜底（adb 直接投递、未来扩展或异常 intent），**不代表支持通用文件**。

---

## 5. “选择聊天”页交互（ShareCompose）

1. **内容预览卡**（进入即展示，发送前可见）
   - 文本：`Text` 原样渲染，`maxLines=8` 省略；URL 不做任何卡片化/预览抓取（服务端当前无链接卡片渲染，**不伪造**）。
   - 图片：`ShareImagePreparer` 准备完成后用 `BitmapFactory` 采样解码（目标约 160px）横排缩略图；准备中显示进度；`Invalid` 项逐张红字列出原因。
2. **会话列表**：`repository.conversations().conversations`，每行头像首字 + 标题（空则 conv id）+ 群聊/单聊与成员数 + 未读红点；含加载中、加载失败（带错误）、空列表三态。
3. **发送确认**：点会话弹出 `AlertDialog`，说明“将发送文本/链接”或“将按顺序发送 N 张图片”，**用户点“发送”后才真正发送**（选会话不等于发送）。
4. **发送中**：模态进度框；图片逐张显示文件名与百分比（`sendImage` 的 `onProgress(uploaded,total)` 为服务端分片回执确认偏移），文本显示转圈。
5. **结果汇总**：
   - 文本：成功“已加入发送队列”；失败显示错误（文本失败的持久重试可在会话 outbox 面板走 `retryOutbox`，本轮分享页未单独做文本重试按钮，见 §9）。
   - 图片：“成功 X / 共 Y 张”，失败项逐条列文件名 + 原因；有失败时主按钮为 **“重试失败项”**，否则为“完成”；另有“关闭”。

---

## 6. 多图顺序发送与部分失败重试（不静默丢图）

- **顺序逐张**：`sendImages` 对 `prepared` 中 `Ok` 图片按列表顺序 `forEach` 调用既有 `CoreRepository.sendImage`，前一张结束（成功入队或失败）才处理下一张，保证会话内顺序与分享顺序一致。
- **逐张状态机**：`ImageSendState(status=UPLOADING/QUEUED/FAILED, progress, taskId, error)`；单张抛异常或 `outcome.state == OutboxState.FAILED` 都被捕获并标记 `FAILED`，**继续发送后续图片**，不中断、不丢图。
- **失败可见**：发送中框与结果对话框都列出失败项；结果对话框明确“成功 X / 共 Y”。
- **重试**：
  - 首次发送为每张图生成稳定 `UUID` 作为 `idempotencyKey`（同时作为 outbox `task_id`）；
  - “重试失败项”只对 `FAILED` 图片重走 `sendImage`，**复用同一 `key`**（`ImageSendState.key`），成功项不重发；服务端按幂等键去重，避免重复消息。
  - 重试期间同样显示逐张进度，完成后再次汇总。
- **两层失败的口径（如实说明）**：
  - *上传阶段*失败（分片上传抛 `CoreFailure`，此时尚无 outbox 任务）：该图标记失败，重试会重新走分片上传，最终发送仍用同一稳定 key。
  - *发送入队阶段*失败（`outcome.state=FAILED`，已有 `taskId`）：当前“重试失败项”统一重走 `sendImage`（复用 key）。更省流量的替代是改调 `repository.retryOutbox(taskId)` 复用已上传 media_id——**本轮未接入该分支**（见 §9 后续优化），不影响“不丢图、可重试、key 稳定”的主目标；本地 outbox 对同 task_id 的去重行为由 FFI/outbox 保证，本轮未改 FFI、未在真机验证该路径。

---

## 7. 复用既有上传链路（不另造上传栈）

- 图片准备器只负责 **URI → cache 文件 + MIME/大小校验**；真正上传完全走 `CoreRepository.sendImage`：
  `querySize → SHA-256 → mediaUploadBegin → 按 partSize 分片 mediaUploadPart（原始字节+片摘要）→ mediaUploadComplete 取真实 media_id → wxlike.sendImage(conv, mediaId, text, finalKey)`。
- 分享 cache 文件以 `Uri.fromFile(file)`（`file://`）传入；`ImageHasher` 已补 `file://` 的 size/displayName 兜底，`ContentResolver.openInputStream` 对 `file://` 可用；`mime` 由准备器显式传入（`resolvedMime`），不依赖 `queryMime`。
- `sendImage` 新增的 `mime` / `idempotencyKey` 均为**可选参且有默认值**，既有调用方（PagesA 聊天选图等）无需改动、行为不变。

---

## 8. 验证记录（只写确实跑过的）

### 8.1 本机真实执行通过

1. **纯 JVM 解析器单测（真实编译 + 运行）**
   - 工具：JDK 17（`/home/user/toolchains/jdk17`）+ Gradle 自带 `kotlin-compiler-embeddable-2.0.20` / `kotlin-stdlib-2.0.20` + 缓存 `junit-4.13.2` / `hamcrest-core-1.3`。
   - 命令（独立于 Gradle/AGP，因解析器零 Android 依赖）：
     ```bash
     java -cp "/home/user/toolchains/gradle-8.11.1/lib/*" \
       org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -no-stdlib \
       -cp "<kotlin-stdlib-2.0.20.jar>:<junit-4.13.2.jar>:<hamcrest-core-1.3.jar>" \
       -d /home/user/tmp-share-test/classes \
       ShareIntentParser.kt ShareIntentParserTest.kt
     java -cp "/home/user/tmp-share-test/classes:<kotlin-stdlib>:<junit>:<hamcrest>" \
       org.junit.runner.JUnitCore com.wxlike.mobile.ui.share.ShareIntentParserTest
     ```
   - 结果：`JUnit version 4.13.2` → `.................` → **`OK (17 tests)`**（17 例全部通过）。
2. **`ShareImagePreparer` 针对 android-35 `android.jar` 编译通过**：`kotlinc` 以 `-cp android-35/android.jar:kotlin-stdlib` 编译 `ShareIntentParser.kt + ShareImagePreparer.kt`，无 error，产出 12 个 class。
3. **Manifest XML well-formed**：`xml.dom.minidom` 解析 `AndroidManifest.xml` 通过；人工核对仅 3 个 filter、`exported=true`、无存储权限。
4. **静态一致性核对**：新增/修改 Kotlin 文件括号平衡；`ShareTargetScreen(input, container, onClose, onOpenMain)` 签名与 Activity 调用一致；`container.coreState/repository`、`CoreState.Ready/Failed`、`repository.conversations()/sendText/sendImage`、`SendOutcome.state/taskId/error`、`OutboxState.FAILED`、`ConversationRow.conv/kind/title/members/unread`、`WxColor.*`/`WxType.body/bodySm/caption` 均与生成 FFI / `WxTheme.kt` / `AppContainer.kt` 实际定义比对一致。

### 8.2 本机未跑通 / 未执行（不伪造）

- **Gradle canonical 单测任务未跑通**：`JAVA_HOME=jdk17 ANDROID_HOME=.../android-sdk gradle :app:testDebugUnitTest --tests "...ShareIntentParserTest"` 在 **Configure project :app** 阶段失败，错误为 `app/build.gradle.kts` 脚本编译：`Unresolved reference: util`（line 25 `java.util.Properties`）、`load`（27）、`it`（33）、`io`（48 `java.io.File`），`BUILD FAILED in 1m48s`。该文件本轮**未修改**（工作树中其相对 HEAD 有 114 行新增，属既有 release 签名模板/历史改动），失败发生在 app 源码编译之前，与分享代码无关；本机 Gradle 8.11.1 + JDK17 下该 Kotlin DSL 脚本编译环境异常，未在本轮排查/改动生产构建脚本。
- **未执行 `:app:assembleDebug`**：因此 `ShareCompose.kt` / `ShareTargetActivity.kt`（依赖 Compose、activity-compose、uniffi 生成绑定）**未做整体编译验证**，仅完成人工静态核对；可能存在需在 CI/Android 构建中修正的编译细节。
- **未安装 APK、未做真机/模拟器分享验证**：系统分享面板、`FLAG_GRANT_READ_URI_PERMISSION`、`content://` 读取、多图顺序、部分失败重试、回跳来源 App 等均**待真机/CI 验证**。
- 未运行 `cargo test` / `tsc`（本轮未改 Rust/桌面端，不适用）。

---

## 9. BLOCKED 清单与口径区分

### 9.1 通用文件（PDF/zip 等）——**BLOCKED，未支持**

- 现状：Manifest **不注册** `application/*`、`*/*`，系统分享面板不会出现 WxLike；解析器对这类 MIME 返回 `UnsupportedKind` 并在 UI 明确提示。
- 真正支持需要（跨层，非本轮可单独完成）：服务端 `msg.send` 增加 `file` kind（含文件元数据/落库/同步）→ FFI 绑定与 `msg.send` 字段 → Android 气泡渲染与下载/预览 → 桌面端对应渲染。**不能只加 Manifest 就宣称支持。**

### 9.2 真机 / CI 验证 —— **BLOCKED（本机无可用 Android 构建/设备）**

- 需要：JDK17 + Android SDK 35（build-tools 34/35、platform-tools）+ 可正常配置的 Gradle 工程；`./gradlew :app:assembleDebug` 与 `:app:testDebugUnitTest`；一台真机或模拟器做系统分享手工验证（§10）。
- 建议 CI：
  1. `:app:testDebugUnitTest`（纯 JVM，已具备 17 例，CI 上应直接跑通；若 CI 用 `gradlew` 且脚本正常，会替代本机独立编译）；
  2. `:app:assembleDebug`（验证 Manifest merge、Compose/FFI 编译、资源）；
  3. 可选 Robolectric 为 `ShareImagePreparer` 补 `ContentResolver` 测试（本轮未引入该依赖）；
  4. 真机/UiAutomator 或 `adb shell am start` 验证各 intent 分支与回跳。

### 9.3 其他已知缺口（如实记录，非本轮主线）

- 分享页文本发送失败时未提供页内“重试”按钮（文本 outbox 已持久化，可在会话 outbox 面板 `retryOutbox`）；图片重试当前重走 `sendImage`，未在发送阶段改用 `retryOutbox(taskId)` 复用已上传 media_id（见 §6）。
- 链接仅原样文本展示，**未做**链接卡片/缩略图抓取（服务端无对应消息渲染，刻意不伪造）。
- 语音/视频/位置/名片等富媒体分享不在本轮范围（服务端 `msg.send` 仅 text/image）。
- 本轮未改 `crates/ffi/**`；钱包代理再生成绑定时需保留上一轮 `ChatMessage.quote_of` 等字段（与本任务无关，仅提示避免被覆盖）。

---

## 10. 手工验收步骤（装 APK 后逐条验证）

> 前置：在可构建环境执行 `./gradlew :app:assembleDebug`，`adb install -r app/build/outputs/apk/debug/app-debug.apk`；登录 WxLike 并至少有一个会话。

1. **文本/链接（系统面板）**：浏览器/备忘录选一段含 URL 的文本 → 分享 → 选 WxLike。预期：进入“选择聊天”，预览原样显示文本与 URL（无伪造卡片）；点会话 → 确认对话框 → 发送；会话内出现该文本消息，URL 可点/原样；完成后 `finish` 回到来源 App。
2. **单图（系统面板）**：相册选 1 张图 → 分享 → WxLike。预期：缩略图预览、无存储权限弹窗；选会话 → 发送，进度百分比真实增长，完成后会话内出现图片气泡（复用既有分片上传与 `mediaBlobGet` 渲染）。
3. **多图（系统面板）**：相册多选 2~N 张 → 分享 → WxLike。预期：缩略图横排且顺序与选择一致；逐张进度；全部成功后“成功 N/共 N”。
4. **多图部分失败 + 重试**：可在飞行模式/断网下分享多图并发送，制造部分失败。预期：失败项逐条列名与原因、成功项不重发；点“重试失败项”仅重发失败图片，恢复网络后成功；不静默丢图。
5. **空内容**：用 `adb` 投递空文本（或分享空文本的 App）。预期：显示“未读取到可分享的文本或图片内容。”，不崩溃、不发空消息。
6. **超大图（>20MiB）**：分享一张超大图。预期：预览区红字提示超过 20MB，不进入上传、不产生消息。
7. **非图片文件（PDF/zip）**：文件管理器选 PDF/zip → 分享。预期：**系统分享列表中不出现 WxLike**（未注册 `application/*`）；若用 `adb` 直接投递到 Activity，则显示 BLOCKED 文案且不发送。
8. **权限口径**：分享图片全程不应弹出 `READ_EXTERNAL_STORAGE` 授权；图片经 `FLAG_GRANT_READ_URI_PERMISSION` 读取并复制到 cache。
9. **不打断主流程**：先在 WxLike 内打开某会话/页面，再从外部分享进入；发送完成“完成”后回到来源 App，重新打开 WxLike 时原导航/登录状态仍在（独立 Activity，未改 MainActivity 栈）。
10. **核心未就绪**：未登录或核心加载中触发分享。预期：显示连接/失败态与“打开 WxLike”，不崩溃、不假装发送成功。

### 附：adb 直接投递（可选，content URI 注意事项）

```bash
# 文本/链接
adb shell am start -a android.intent.action.SEND -t text/plain \
  --es android.intent.extra.TEXT "https://example.com/abc 你好" \
  com.wxlike.mobile/.ui.share.ShareTargetActivity

# 单图（需为可被授权的 content://，例如媒体库 id；file:// 在 API26+ 可能触发 FileUriExposedException）
adb shell am start -a android.intent.action.SEND -t image/jpeg \
  --eu android.intent.extra.STREAM "content://media/external/images/media/123" \
  com.wxlike.mobile/.ui.share.ShareTargetActivity
```

`SEND_MULTIPLE` 的 `ArrayList<Uri>` 难以经 `adb am` 传参，多图请用系统分享面板（步骤 3）验证。

---

## 11. 复现本轮纯 JVM 测试（不依赖 Android SDK/Gradle）

解析器零 Android 依赖，可用 JDK17 + Gradle 自带编译器与缓存 JUnit 独立运行（命令见 §8.1）。CI 中若 `:app:testDebugUnitTest` 脚本正常，等价用例为：

```bash
cd apps/mobile-android
JAVA_HOME=/home/user/toolchains/jdk17 ANDROID_HOME=/home/user/toolchains/android-sdk \
  /home/user/toolchains/gradle-8.11.1/bin/gradle \
  :app:testDebugUnitTest --tests "com.wxlike.mobile.ui.share.ShareIntentParserTest"
```

> 本机该 Gradle 任务因 `app/build.gradle.kts` 脚本编译问题未跑通（§8.2），故上述命令在本机的结果为 **BLOCKED（构建脚本/环境）**，而非测试失败；独立 kotlinc + JUnit 已真实证明 17 例通过。

---

## 12. 并入验证：内置表情包（用户已直接落盘，本轮只验证/合并，未重做资源、未回退）

> 说明：86 张 WebP、`builtin_emoji.xml`、`BuiltInEmoji.kt`、`BuiltInEmojiPanel.kt`、Manifest FileProvider、`file_paths.xml`、PagesA/PagesD/IntegrationMatrix 改动均由用户/对应工作流落盘。本轮**未修改其中任何文件**，仅做静态核对、脚本比对与链路一致性确认；PagesA/PagesD 以工作树现状为基础合并，未回退任何改动。语音按钮（`onVoice`）按要求**未动**（仍为 toast BLOCKED，由另一代理端到端实现）。

### 12.1 资源一一对应（脚本真实输出）

比对 `res/values/builtin_emoji.xml` 中全部 `@drawable/emoji_builtin_###` 与 `res/drawable-nodpi/emoji_builtin_*.webp`，并校验编号连续性、重复、缺号、多余与 WebP 魔数：

```text
XML @drawable 引用次数: 86  去重后: 86
目录 webp 文件数: 86
XML 编号连续 1..86: True  最小/最大: 1 86
XML 内重复引用: 无
引用但缺文件: 无
有文件但未引用(多余): 无
非真 WebP 魔数文件: 无（86 个均为 RIFF/WEBP）
结论: PASS 一一对应、无缺号无多余
```

补充：`file` 抽样 `emoji_builtin_001.webp` / `_086.webp` 均为 `RIFF (little-endian) data, Web/P image`；`builtin_emoji.xml` 为单个 `<array name="builtin_emoji_drawables">`，86 个 `<item>` 顺序即面板顺序。

### 12.2 Manifest 合并冲突与 FileProvider 路径一致性

当前 `AndroidManifest.xml` 中**两者共存、无重复声明**，XML 经 `xml.dom.minidom` 解析 well-formed：

- 分享入口（本轮）：`.ui.share.ShareTargetActivity`，`android:exported="true"`，3 个 intent-filter（见 §2）。
- 表情 FileProvider（用户落盘，Manifest 第 75–83 行）：

```xml
<provider
    android:name="androidx.core.content.FileProvider"
    android:authorities="${applicationId}.fileprovider"
    android:exported="false"
    android:grantUriPermissions="true">
    <meta-data
        android:name="android.support.FILE_PROVIDER_PATHS"
        android:resource="@xml/file_paths" />
</provider>
```

- `res/xml/file_paths.xml`：

```xml
<paths>
    <!-- 内置表情发送前复制到 cache，再通过 FileProvider 交给现有图片上传链路。 -->
    <cache-path name="builtin_emoji" path="builtin_emoji/" />
</paths>
```

路径/authority 一致性核对：

| 环节 | 实际值 | 是否一致 |
| --- | --- | --- |
| 写入目录（`BuiltInEmoji.uri`） | `File(context.cacheDir, "builtin_emoji")` → `<cacheDir>/builtin_emoji/emoji_builtin_###.webp` | — |
| FileProvider 路径映射 | `<cache-path name="builtin_emoji" path="builtin_emoji/" />` 映射 `cacheDir/builtin_emoji/` | ✅ 覆盖写入目录 |
| authority（`BuiltInEmoji.uri`） | `"${context.packageName}.fileprovider"`（运行时 = `com.wxlike.mobile.fileprovider`） | ✅ 与 Manifest `${applicationId}.fileprovider` 一致（applicationId=`com.wxlike.mobile`） |
| provider 导出 | `android:exported="false"` + `grantUriPermissions="true"` | ✅ 同进程 ContentResolver 可读，无需对外导出 |

### 12.3 发送链路一致性：复用既有分片上传，无第二条上传栈

调用链（均在 PagesA.kt，静态核对）：

1. 聊天输入栏表情按钮 `onEmoji`（PagesA 约 672–679 行）：`repo == null || chatId == null` 时 toast“未连接本地核心，无法发送表情”，**不打开面板、不假装成功**；就绪才切换 `showEmoji`。
2. `BuiltInEmojiPanel`（8 列本地网格）`onPick(resId)` → 关闭面板并调 `sendBuiltInEmoji(resId)`。
3. `sendBuiltInEmoji`（PagesA 331–340）：
   - `repo == null` → toast“未连接本地核心，无法发送表情”并 return；
   - `runCatching { BuiltInEmoji.uri(context, resId) }`：把 drawable 复制到 `cache/builtin_emoji/` 并生成 FileProvider `content://`；失败 toast“内置表情读取失败：…”；
   - 成功 → `sendImageUri(uri)`。
4. `sendImageUri`（PagesA 275–325）：`repo ?: toast("未连接本地核心，无法发送图片")`；调用 **`r.sendImage(id, uri, onProgress = …)`**，即本轮/上一轮已接好的 `CoreRepository.sendImage`（`mediaUploadBegin → 分片 mediaUploadPart → mediaUploadComplete → wxlike.sendImage`），与系统分享单图/多图、相册选图走**同一条分片上传与 outbox 队列**，没有第二套上传实现。
5. 结果处理：`outcome.state == OutboxState.FAILED` → 本地气泡 `status=2` + 错误 toast（含 `taskId`）；否则 `status=1` + “图片已加入发送队列”；异常被 catch 并 toast。发送语义仍是 **image 消息**（服务端 `msg.send` 已支持 image），**未新增资金/表情专用消息类型**。

> 说明：表情走 `sendImageUri` 时未显式传 `mime/idempotencyKey`（用 `CoreRepository.sendImage` 默认值）；FileProvider 对 `.webp` 由 `ContentResolver.getType` 解析为 `image/webp`，取不到时回退 `image/jpeg`，不影响上传。

### 12.4 离线可显示证据（面板不发网络请求）

- `BuiltInEmojiPanel.kt` 仅用 `painterResource(resId)` 渲染本地 drawable，数据来自 `BuiltInEmoji.items(context)`（`obtainTypedArray(R.array.builtin_emoji_drawables)`）；`BuiltInEmoji.kt` 只做资源读取、cache 复制与 FileProvider URI 生成。
- 对两文件排除 `package/import` 行后精确检索 `OkHttp|HttpURLConnection|Retrofit|HttpClient|sendImage|CoreRepository|mediaUpload|/api/|URL(`：**代码中无任何网络/上传调用**，仅两条 KDoc 注释文字提到“走现有 sendImage 链路”。
- `PagesD.kt::StickersPage`（904–971 行）同为本地 6 列网格（`painterResource` + `BuiltInEmoji.items`），底部提示“这些图片不依赖网络下载”，是浏览页，不发起请求。

### 12.5 页面合并现状（未回退用户改动）

- `PagesA.kt`：表情按钮改为开关 `BuiltInEmojiPanel`（`showEmoji` 状态，约 138、672–696 行），与本轮分享入口**无文件重叠**（分享 UI 在独立 `ui/share/` 包，未改 PagesA）。
- `PagesD.kt`：`StickersPage` 改为本地内置表情网格（904–971 行）。
- `IntegrationMatrix.kt`：表情行已为 `PARTIAL`（187–188 行），detail 注明“本地内置 86 个表情已进 APK，可从聊天输入栏点选并走 image 发送；sticker.* 商店/下载/添加仍缺服务端资源平面”，并在 220 行记录“FFI 无 sticker.*；服务端无表情资源路由”。
- 语音按钮 `onVoice`（PagesA 672 行）仍为 toast“语音消息暂不可发：服务端 SendBody 尚无 voice 枚举与 duration_ms 落库（BLOCKED）”，本轮**未改动**。

### 12.6 表情包部分的验证限制（与 §8 一致，不伪造）

- 已做：86 资源脚本一一对应、XML well-formed、FileProvider 路径/authority 静态比对、发送链路与离线 grep 证据、PagesA/PagesD/Matrix 现状核对。
- 未做（BLOCKED）：本机 `app/build.gradle.kts` 脚本编译问题（§8.2）导致未跑 `assembleDebug`，**未做 AAPT 资源链接、未编译 Compose、未装 APK、未在真机点选表情发送**；FileProvider 授权、`content://` 读取、WebP 分片上传与气泡渲染需 CI/真机验证。
- 后续若服务端要支持 sticker 商店/下载/添加，属于独立资源平面（`sticker.*`），不在本轮“内置本地表情 + image 发送”范围内。
