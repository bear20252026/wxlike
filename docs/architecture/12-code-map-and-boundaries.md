# 12 · 当前代码地图与清晰架构边界

- 基线：当前工作树（2026-12-13），不是 `origin/main @ 9fe3a6d` 的旧审计快照。
- 目的：把“现在代码在哪、应该在哪、谁依赖谁、下一步先动哪里”写成可执行的边界，不再靠口头约定。
- 原则：**先冻结新增复杂度，再逐块迁移；不做一次性大重写。**

---

## 0.0 2026-12-18 现状复核（基准 `origin/main` = `230a187`，audit-gov 线实测）

> 本文主体是 **2026-12-13 未提交工作树**的代码地图快照（见文首基线说明）。下列数字/文件在 `230a187` 已变化，引用 §3 时必须以本节与代码为准。

- `git ls-files '*.kt' | wc -l` = **262**：其中 `apps/mobile-android` 下 **260 个**（`38,570` 行、约 1.57 MiB），另有 `archive/flutter-mobile` 1 个、`tools/codegen/out/kotlin/Contract.kt` 1 个。
- §3 快照里的 `ui/v2/pages/PagesA.kt`（当时 2191 行）与 `ui/v2/pages/旧D合集.kt`（当时 1219 行）在 `230a187` **已不存在**；现行为 `PagesB.kt`/`PagesC.kt`/`PagesE.kt`/`PagesF.kt` 与按页面拆分的 `ui/v2/pages/**` 文件。
- §3 点名的 `data/CoreRepository.kt`（现 487 行）、`core/session/SessionRefreshCoordinator.kt`（271 行）、`core/session/EncryptedSessionStore.kt`、`HttpSessionRefreshGateway.kt`、`AndroidKeyStoreSessionCrypto.kt` 等在 `apps/mobile-android` 下**真实存在**（它们在 2026-12-13 之后被提交进 main）。
- 澄清一处误判：曾有"受跟踪 `.kt` 只有 2 个、`CoreRepository`/`SessionRefreshCoordinator` 等在 main 不存在"的说法，那是基于**落后本地克隆 `13a72f9`** 的错误结论；本 worktree 位于 `230a187`，以 `git ls-files` 实测为准。

### 0.1 移动端 / Rust 权责边界（2026-12-18 补，权威原则）

- **native 壳（Kotlin/Swift）只拥有**：presentation（UI、导航、状态投影）、lifecycle（Activity/ViewModel/进程与前后台）、permissions（运行时权限申请与系统授权）、OS 集成（通知、分享、相机、剪贴板、Keystore、网络栈适配等）。
- **product state（会话/消息/好友/钱包/订单等权威状态）、校验（输入、权限、幂等、一致性）、策略（红包、群管理、风控、会话刷新轮换等业务规则）全部在 Rust**（`crates/ffi` 经 UniFFI 导出 + `crates/*` 核心），通过契约/FFI 暴露给壳；native 不得持有第二份业务真值。
- **现状诚实说明**：`apps/mobile-android` 在 `230a187` 仍含大量 Kotlin 仓储/mapper/状态机/策略（如 `data/CoreRepository.kt`、`ui/v2/domain/money/RedPacketPolicy.kt`、`ui/v2/domain/contacts/GroupManagePolicy.kt`、`core/session/SessionRefreshCoordinator.kt`）。它们是真实存在的**过渡实现**，按上述原则应定位为 Rust 核心的**适配 / 投影 / 编排层**，不得被本文档背书为独立业务逻辑源；权威状态、校验与策略的收敛由 android/core 线推进。
- 接线锚点：`apps/mobile-android/.../core/WxlikeCore.kt` 经 `import uniffi.wxlike_ffi.*` 调用 Rust；`scripts/mobile/verify-bindings.mjs` 交叉校验壳派发 action 与 FFI 类型/方法是否齐备。

---

## 0. 一句话结论

WxLike 不是没有架构，而是**四端各自长出了一套局部架构，且新旧两轨没有收敛**。

- Rust 服务端/FFI：分层基本成立，主要问题是 `platform` 过大、契约未成为客户端真值。
- Android：分层骨架存在，但表现层已经出现“上帝文件 + 页面直连 FFI + 新旧 UI 交叉引用”。
- 桌面：`app-service.ts` 继续膨胀，页面绕过 service 直连 transport 的旧问题仍在。
- 当前最该做的不是加页面，而是**把 Android 表现层和契约边界收清楚**。

---

## 1. 目标分层（五平面）

```mermaid
flowchart TB
  subgraph Contract["契约平面"]
    C1["contracts/*.json / actions.yaml"]
    C2["tools/codegen → Kotlin/TS/Swift/Dart"]
  end

  subgraph Presentation["呈现平面"]
    P1["Screen / Component"]
    P2["StateHolder / ViewModel"]
    P3["UiState / UiEvent / UiModel"]
  end

  subgraph Host["宿主平面"]
    H1["Android AppContainer / Tauri host"]
    H2["FFI / IPC / 本地存储 / 事件"]
  end

  subgraph Service["服务平面"]
    S1["server mount"]
    S2["crates/features/*"]
    S3["crates/platform"]
  end

  subgraph Assurance["保障平面"]
    A1["单测 / 契约测试 / 行为测试"]
    A2["构建门禁 / 证据"]
  end

  C1 --> C2
  C2 --> P3
  P1 --> P3
  P2 --> P3
  P2 --> H2
  H2 --> S1
  S1 --> S2
  S2 --> S3
  A1 --> P1
  A1 --> S1
  A2 --> A1
```

硬约束：

1. 契约是唯一真值，生成物不手改。
2. 页面只依赖 StateHolder / UiModel，不直接碰传输层。
3. 错误只有一种形状，不允许用空值或假成功表示失败。
4. 唯一性由存储保证，不靠 UI 判重。
5. 一个能力只允许一条轨；新轨上线必须带旧轨删除期限。
6. 不在生产路径放演示数据。

---

## 2. Android 目标目录

```text
com.wxlike.mobile
├── app/                 # MainActivity、WxlikeApp、AppContainer
├── core/                # FFI 生命周期、CoreGateway、CoreFailure、事件
├── domain/              # 稳定业务模型、仓库接口、共享用例
│   ├── model/           # Conversation / Message / Contact / Money...
│   ├── repository/      # ChatRepository、ContactsRepository...
│   └── usecase/         # 只有跨页面共享逻辑才放这里
├── data/                # 仓库实现、FFI 映射、媒体、配置
│   ├── mapper/          # Ffi* -> domain.model
│   └── repository/      # CoreChatRepository、CoreContactsRepository...
├── platform/            # Android 能力接口与实现
│   ├── api/             # MediaPicker、Camera、Location、Call、Permissions
│   └── android/         # 真实 Android 实现
└── ui/
    ├── navigation/      # 类型化目的地与返回栈
    ├── theme/           # WxColor / WxType / WxDimen / WxShape
    ├── components/      # 跨 feature 的通用控件
    └── feature/
        ├── chats/
        ├── chat/
        ├── contacts/
        ├── discover/
        ├── me/
        ├── money/
        ├── settings/
        ├── share/
        └── voice/
```

目标不是马上把所有文件搬完，而是**新代码只按这个方向长**；旧代码按阶段迁移。

### 2.1 已经定死的架构决策

| 决策 | 选择 | 原因 / 边界 |
|---|---|---|
| D1 | Android 保持**单 Gradle 模块、包级分层** | 当前 1.9 万行不值得拆 20 个 Gradle 模块；先靠包边界和检查守住，规模再大才拆模块 |
| D2 | 不引入 Hilt，继续手工 `AppContainer` | 依赖少、可审；架构清晰不等于必须上 DI 框架 |
| D3 | 不强制 Navigation Compose，使用类型化 `WxNavigator` | 现有返回栈行为特殊；关键是类型化，不是换库 |
| D4 | Screen 状态用 `ViewModel` 作为 StateHolder | 配置变化可恢复；一个 Screen 一个 ViewModel，不写 BaseViewModel |
| D5 | `domain` 定义稳定模型和仓库接口，`data` 实现 | UI 不再依赖 FFI；FFI 只出现在 `data/mapper` |
| D6 | 只有 `data` 可以 import `uniffi.wxlike_ffi` | 这是最硬的一条边界；`core` 只包生命周期和错误，不做业务映射 |
| D7 | 一个页面一个文件、一个 ViewModel、一个 UiState | 页面文件建议 ≤600 行；禁止新增 `PagesX.kt` 这种合集 |
| D8 | 导航使用 `sealed interface WxDestination` | 会话 id、联系人 id、文章 id 各用各的类型，禁止裸 `String?` |
| D9 | 图标只保留一个公共入口 `WxIcons` | `WxIconsV4`/`WxBrandIcons` 只作为内部实现文件，不再对外分三套 |
| D10 | 相机/相册/定位/通话/权限走 `platform.api` 接口 | 页面不直接散落 ActivityResult 和权限代码；无能力时返回 `Unavailable` |
| D11 | 不做一次性大重写 | 先冻结新增复杂度，再按 Phase 0–5 逐块迁移；每步可编译、可回滚 |
| D12 | 不为了“架构”增加空抽象 | 简单读取不加 UseCase；只有跨页面共享或有非平凡策略时才加 |

这套方案的原则是：**分层清楚、边界可检查、页面可并行、但不为了架构而架构。**


---

## 3. 当前 Android 代码地图

| 包/文件 | 当前职责 | 问题 |
|---|---|---|
| `MainActivity.kt` | 只挂 `WxV2Root` | 入口本身干净 |
| `WxlikeApp.kt` / `di/AppContainer.kt` | 单例持有 Core、仓库、配置 | 方向正确，保留 |
| `core/*` | FFI、Gateway、错误分类 | `CoreFailure` 分类可用，但 UI 经常 catch 成 toast |
| `data/CoreRepository.kt` | 所有动作 + 图片上传编排 | 直接返回 `Ffi*` 类型；既是仓库又是业务编排 |
| `ui/AppNav.kt`、`ui/chat/ChatScreen.kt`、`ui/conversations/*`、`ui/login/*` | 旧三页 UI | 已不在入口链路，但仍参与编译，且与 v2 交叉引用 |
| `ui/chat/voice/*` | 新语音组件 | 放在旧 `ui/chat` 命名空间，实际被 v2 使用 |
| `ui/share/*` | 系统分享入口 | 新功能，独立 Activity，可保留 |
| `ui/v2/WxNav.kt` | 手写页面栈 + 46 路由 `when` | 路由集中但类型弱，新增页面要改三处 |
| `ui/v2/pages/PagesA.kt` | ChatPage、ContactsPage、ProfilePage、NewFriendsPage | 2191 行，ChatPage 单页 30+ 个 `remember` |
| `ui/v2/pages/旧D合集.kt` | 设置/钱包/表情等页面 | 1219 行，多页面混居 |
| `ui/v2/pages/money/*` | 钱包/转账/红包 | 半成品与真实流程混在一起，尚未编译通过 |
| `ui/v2/components/*` | 主题、按钮、图标、聊天控件 | 组件多，图标分三套，设计值散落 |
| `ui/v2/pages/IntegrationMatrix.kt` | 能力矩阵 | 适合保留为验收台账，不应承载运行时逻辑 |

当前量化快照：

- Android Kotlin 约 **19,345 行**。
- `PagesA.kt` **2,191 行**；`旧D合集.kt` **1,219 行**；`WxComponents.kt` **1,008 行**；`WxIcons.kt` **1,195 行**。
- `WxPage` **46 个路由**。
- **15 个 UI 文件**直接 `import uniffi.wxlike_ffi.*`。
- v2 **没有 ViewModel**；已引入 `lifecycle-viewmodel-compose` 但未使用。
- `tools/codegen/out/kotlin/Contract.kt` 已生成，但 Android 无任何引用。
- 页面内直接写死的 `.dp` 有 **500+ 处**。
- 当前工作树至少 **92 个已跟踪文件修改、约 8,000 行新增**，另有二十多个未跟踪 Kotlin 文件。
- 上次整包编译失败在生成的 FFI 文件（未闭合注释/类型缺失），不是单页业务错误。

---

## 4. 当前最清楚的五个“乱点”

### 4.1 上帝页面

`PagesA.kt` 同时承载聊天、通讯录、详细资料、新的朋友；`旧D合集.kt` 同时承载多个设置/钱包/表情页。

后果：

- 改一个页面容易误伤另一个页面。
- 并行代理改同一个文件，冲突和回退成本极高。
- 代码审查无法按 feature 拆开。

### 4.2 页面直连 FFI

UI 直接使用 `FfiFriend`、`ChatMessage`、`FfiTransfer` 等生成类型。

后果：

- Rust FFI 一改字段，UI 全量编译受影响。
- 客户端没有自己的稳定模型，无法独立演进。
- 契约生成物存在，但没有真正成为客户端边界。

### 4.3 新旧 UI 双轨交叉

`MainActivity` 只用 v2，但旧 `AppRoot`/`ChatScreen`/`ConversationListScreen`/`LoginScreen` 仍在源码里；v2 引用旧包 `ui.chat.voice`，旧 `ChatScreen` 引用 v2 的 `MoneyChatCard`。

后果：

- 死代码继续编译、继续制造循环依赖。
- 语音/分享组件归属不清。
- 删除旧 UI 时不知道哪些组件还被 v2 使用。

### 4.4 导航大枚举

`WxPage` + `WxNav` 的手写 `when` 是“集中式但弱类型”：

- 参数统一 `String?`，会话、联系人、文章 id 混用。
- 新增页面必须同时改枚举、根分发、页面实现。
- 返回栈行为依赖手写 `pop`，没有类型化目的地。

### 4.5 设计系统未收口

`WxIcons`、`WxIconsV4`、`WxBrandIcons` 三套图标并存；页面直接写 `.dp` 和局部颜色。

后果：

- 1:1 适配变成逐页手调，设计变更无法一处生效。
- 图标风格反复漂移，审计只能事后发现。

---

## 5. 目标依赖规则（新增代码必须遵守）

| 规则 | 内容 | 反例 |
|---|---|---|
| R1 | `ui` 不得 `import uniffi.wxlike_ffi.*` | 页面直接拿 `ChatMessage` |
| R2 | `ui` 只依赖 StateHolder / UiModel / Repository 接口 | 页面里直接 `wxlike.sendText()` |
| R3 | 一个 Screen 一个文件，单文件建议 ≤600 行 | `PagesA.kt` 2,191 行 |
| R4 | 一个 Screen 一个 StateHolder，状态不可变 | 30+ 个 `remember` 分散在 Composable |
| R5 | 新页面不得塞进 `PagesA-F` | 新增“群聊列表”继续写进 `PagesA.kt` |
| R6 | 导航使用类型化目的地，禁止裸 `String?` 参数 | `WxDest(page, arg: String?)` |
| R7 | 图标/颜色/间距只能来自设计 token 或既有组件 | 页面里 `Color(0xFF...)`、`17.dp` |
| R8 | 新功能不得引用旧 `ui/AppNav`、`ui/chat`、`ui/conversations`、`ui/login` | v2 引用 `ui.chat.voice` |
| R9 | 契约生成物由 `tools/codegen` 产出，客户端消费生成类型 | 生成 `Contract.kt` 但零引用 |
| R10 | 每个异步页面必须有 Loading / Empty / Failed / Unavailable 四态 | 页面直接显示空白或假数据 |

---

## 6. 页面迁移映射

| 当前 | 目标 feature | 迁移方式 |
|---|---|---|
| `PagesA.kt` 的 `ChatPage` | `feature/chat` | 拆 `ChatScreen`、`MessageList`、`Composer`、`AttachmentPanel`、`EmojiPanel`、`ChatStateHolder` |
| `PagesA.kt` 的 `ContactsPage` | `feature/contacts` | 拆 `ContactsScreen`、`ContactSection`、`AlphabetIndex` |
| `PagesA.kt` 的 `ProfilePage` | `feature/contacts` | 拆 `FriendProfileScreen`、`ProfileHeader`、`ProfileActions` |
| `PagesA.kt` 的 `NewFriendsPage` | `feature/contacts` | 独立文件 + `NewFriendsStateHolder` |
| `旧D合集.kt` 的设置页 | `feature/settings` | 一页一文件 |
| `旧D合集.kt` 的表情页 | `feature/chat` 或 `feature/stickers` | 独立文件 |
| `ui/chat/voice/*` | `feature/voice` | 整体迁移，更新 v2 引用 |
| `ui/share/*` | `feature/share` | 保留独立 Activity，归入 feature |
| `ui/AppNav`、旧 `ChatScreen`、旧 `ConversationListScreen`、旧 `LoginScreen` | 删除 | 先确认无引用，再删 |
| `WxIconsV4` / `WxBrandIcons` | `ui/theme/icons` | 合并为一个图标入口，内部按分组拆文件 |

---

## 7. 迁移顺序（不要跳步）

### Phase 0 · 冻结与止血（当前）

- 冻结向 `PagesA.kt` / `旧D合集.kt` 新增页面。
- 修复 FFI 生成文件，恢复可重复的 `compileDebugKotlin`。
- 把当前工作树按“语音 / 分享 / 钱包 / 表情 / 通讯录 / 发现”拆成可独立审查的提交。
- 本文档入库，作为新代理的必读边界。

验收：`compileDebugKotlin` 通过；不再新增超过 600 行的页面文件。

### Phase 1 · 边界骨架

- 新增 `data/model` 与 `data/mapper`，先定义 `ConversationUi`、`MessageUi`、`ContactUi`、`FriendRequestUi`。
- 选一个低风险页面（建议 `NewFriendsPage` 或 `ChatsPage`）做试点：页面不再 import FFI，只拿 UiModel。
- 新增 `ui/state` 的通用 `UiState<T>`（Idle/Loading/Ready/Empty/Failed/Unavailable）。
- 不移动大文件，只在新代码和试点页使用新边界。

验收：试点页 0 个 FFI import；有真实 Loading/Empty/Failed 状态；有对应单测。

### Phase 2 · 拆上帝文件

- 先把 `PagesA.kt` 按 `Chat / Contacts / Profile / NewFriends` 拆成四个文件，保持行为不变。
- 再把 `旧D合集.kt` 按设置、钱包、表情拆分。
- 每拆一个文件，补一个最小快照/状态测试。

验收：`PagesA.kt` 和 `旧D合集.kt` 消失；单文件 ≤800 行；无行为变化。

### Phase 3 · Chat 状态机

- 引入 `ChatStateHolder`，收拢消息加载、发送、上传、草稿、引用、搜索、转发、撤回。
- Composable 只负责渲染和发事件。
- 把附件面板、表情面板、通话弹层拆成独立组件。
- 语音/分享迁出旧命名空间，删除旧 `AppRoot` 链路。

验收：`ChatPage` 主 Composable ≤300 行；状态可在配置变化后恢复；旧 UI 文件删除。

### Phase 4 · 导航与设计系统

- `WxPage` + `when` 改为类型化 `WxDestination` 注册表。
- 三套图标合并为一个入口；颜色/间距统一到 `WxTheme`。
- 页面禁止新增裸 `.dp` 和裸颜色。

验收：新增页面只改一个路由文件；图标不再出现“同一语义两套画法”。

### Phase 5 · 门禁与契约

- Android `compileDebugKotlin` + 单测进入阻塞 CI。
- `tools/codegen` 生成物被客户端消费；`Contract.kt` 不再是孤儿。
- 加边界检查：UI 禁止 FFI import、页面文件行数上限、旧 UI 引用检查。

验收：新增违规会让 CI 变红；不再需要靠人工审计发现架构漂移。

---

## 8. 桌面与 Rust 的对应收口

### 桌面

- `apps/desktop-web/src/win/service/app-service.ts` 当前 1,845 行，按域拆成 `chat-service`、`contacts-service`、`money-service`、`settings-service`。
- 页面禁止直接 `getWinCoreClient()`；统一走 service。
- `core-contract.ts` 的 action id 与 `contracts/` 对齐，不再手写第二份真值。

### Rust

- `crates/platform` 61k 行是下一个巨石；按 `identity / messaging / social / commerce / content / media` 拆子模块，不急着拆 crate。
- `server/src/*_mount.rs` 保持“组合根”定位，不继续堆业务逻辑。
- `crates/ffi` 只做类型投影和生命周期，不承载业务编排。

---

## 9. 禁止事项

- 禁止为了赶页面把新逻辑继续塞进 `PagesA.kt` / `旧D合集.kt`。
- 禁止在 `ui` 新增 `import uniffi.wxlike_ffi.*`。
- 禁止新增第三套图标注册表。
- 禁止用 `String?` 传所有路由参数。
- 禁止用演示数据、假成功、假空态通过验收。
- 禁止在没有删除期限的情况下新增双轨。

---

## 10. 验收口径

一个架构改动只有同时满足以下条件才算完成：

1. 依赖方向没有反向。
2. 页面没有直接碰 FFI/传输层。
3. 异步状态有明确四态。
4. 新增/修改有测试或可复现证据。
5. 构建门禁能拦住下一次同类违规。
6. 旧路径有删除，不是只加新层。
