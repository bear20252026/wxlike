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

## 0.2 2026-12-19 现状复核（基座 `main=f4f28a47` + 本分支 #639 守卫提交；未改 Android/桌面源码）

> 本节全部数字由 `git ls-files` / `wc -l` / `grep` 与纯 Python 静态扫描实测（**未运行 cargo/编译**）。
> §3、§8 中 2026-12-13 快照的旧数字若与本节冲突，**以本节为准**。

### 0.2.1 Android（`apps/mobile-android`）

- 跟踪 `.kt` 共 **263** 个，其中 `apps/mobile-android` 下 **261** 个、合计 **38,691 行**（§0.0 在 `230a187` 为 260 个 / 38,570 行）。
- `ui/` 子树 **177 个 `.kt`、28,221 行**。
- **`PagesA.kt` 与 `旧D合集.kt` 已不存在**；现存合集文件为 `ui/v2/pages/PagesB.kt`（285 行）、`PagesC.kt`（196）、`PagesE.kt`（73）、`PagesF.kt`（55），真实页面已按 feature 拆到 `ui/v2/pages/{auth,cards,chat,contacts,discover,favorites,money,profile,search,settings,status,stickers}/` 与一批顶层页面文件（`ChatsPage.kt` 458、`IntegrationMatrix.kt` 472、`SearchPageV2.kt` 490、`money/TransferFlowWidgets.kt` 488、`money/RedPacketFlowPage.kt` 436 等）。`ui/v2/pages` 下最大文件 490 行，**已无 >600 行的页面文件**（D7 基本落地）。
- **UI 层直连 FFI 收敛到 8 个文件**（旧 §3 快照为 15 个；统计范围 `.../mobile/ui` 下 `import uniffi.wxlike_ffi`）：
  - `ui/v2/feature/call/AndroidHttpCallSignalingGateway.kt`、`CallModels.kt`、`CallScreen.kt`、`CallViewModel.kt`
  - `ui/v2/feature/favorites/FavoritesSendScreen.kt`
  - `ui/v2/pages/discover/DiscoverLogic.kt`
  - `ui/v2/pages/search/SearchPageV2.kt`、`SearchViewModel.kt`
  - 这 8 个是 R1（`ui` 不得 import FFI）的现存待收敛清单，call/search/favorites/discover 为重点。
- **ViewModel 已落地**：`ui/` 下 **15 个文件**定义 `class *ViewModel`（旧快照"v2 没有 ViewModel"已过时）；21 个文件提及 `ViewModel`。
- 图标：`ui/v2/components/WxIcons.kt` **1,690 行**（旧快照 1,195，仍是最大 UI 文件）、`WxIconsV4.kt` 309 行；`WxBrandIcons.kt` 已不在跟踪集（D9 的"三套图标"现为两个文件，`WxIconsV4` 仍作内部实现）。
- 旧双轨 UI 已删除：`ui/AppNav.kt`、`ui/chat/`、`ui/conversations/`、`ui/login/` 均不存在（§4.3 描述的旧轨道交叉引用已随删除消除）。
- 导航：`ui/v2/WxNav.kt` 447 行、含 66 处 `WxPage.` 引用（手写 `when` 仍在，类型化目的地 D8 尚未完成；此处不把引用数等同于路由数）。
- 设计值：`ui/` 下硬编码 `.dp` 出现 **1,659 处**（`grep -oE '[0-9]+\.dp'`，旧快照"500+"口径偏小，仅作量级参考）。
- 过渡实现仍在：`data/CoreRepository.kt` 487 行、`core/session/SessionRefreshCoordinator.kt` 273 行（与 §0.1 的"过渡适配层"定位一致，不得背书为独立业务真值）。

### 0.2.2 桌面（`apps/desktop-web`）

- **`win/service/app-service.ts` 已从旧快照的 1,845 行拆为 184 行装配门面**：仅组合 `auth/conversation/message/contact/settings/events` 六个 domain controller 与 DomainStore 并 re-export；领域实现落在同目录 `*-domain.ts`（`commerce.ts` 537、`bill-stats.ts` 318、`win-bridge.ts` 305、`domain-types.ts` 277、`message-domain.ts` 271、`auth-domain.ts` 228、`contact-domain.ts` 205、`events-domain.ts` 192、`conversation-domain.ts` 192 等；非测试 `service/*.ts` 合计约 4,100 行）。
- **生产页面直连传输层已清零**：`win/pages` 下引用 `getWinCoreClient` 的 10 个文件全部是 `*.test.tsx`，**非测试页面 0 处**；页面取数走 `useDesktopAppService()`/`getDesktopAppService()`，桥能力走 `getWinBridgeApi()`（见 `app-service.ts` 头注释）。
- 仍真实存在的大文件热点（生产源码，按行数）：
  - `shell/adapters/fixture/fixture-core.ts` **1,399 行**（fixture 适配器，非页面）
  - `win/pages/settings/settings-real.tsx` **928 行**
  - `win/pages/chat/group-settings.tsx` **843 行**
  - `win/pages/contacts/contacts-real.tsx` 813、`win/pages/moments/moments-real.tsx` 668、`win/pages/chat/messages.tsx` 630、`win/pages/overlays.tsx` 598、`shell/core-contract.ts` 575、`win/pages/favorites/favorites-real.tsx` 549、`win/service/commerce.ts` 537、`win/pages/settings.tsx` 492。
  - （`lib/core-transport.test.ts` 1,377 行为测试文件，不计入生产热点。）

### 0.2.3 跨包回环引用（静态启发式，非编译器结论）

- **Android Kotlin 包级回环：0**。解析 `com.wxlike.mobile` 下每个 `.kt` 的 `package` 与 `import com.wxlike.mobile.*`，在 depth2/depth3 包粒度建有向图求强连通分量，未发现回环 SCC。
- **桌面 TS 文件级相对 import 回环：0**（解析 `apps/desktop-web/src` 下 `from './...'`，文件级 SCC 为空）。
- 粗粒度目录（depth2）下 `win/pages ↔ win/shell ↔ win/demo ↔ win/macos ↔ win/theme.tsx` 存在互相 import，属**目录级耦合信号**而非文件级环；后续可按"页面只依赖 service/桥、不反向依赖 shell/demo"继续收敛。
- 说明：以上仅覆盖显式相对/包名 import，未做 Kotlin/TS 编译器级类型解析；Rust crate 层回环由 `scripts/dep_graph_guard.py` 与 `FORBIDDEN_EDGES` 守卫（#639 已补 `wxlike-client-core`/`wxlike-types`/`wxlike-transport-client` 反向禁边）。

### 0.2.4 Rust 侧规模参考

- `crates/platform` 约 **64,606 行**（旧 §8 写 61k，仍为最大业务 crate，按 `identity/messaging/social/commerce/content/media` 拆子模块的方向不变）；`crates/ffi` 约 **9,303 行**（只做类型投影与生命周期）。

### 0.2.5 2026-12-22 Phase 5 / Stage 4B（#686）现状复核

> 本节记录 #686 桌面薄化之后的真实布局；§0.2.2 与 §1/§3 中旧的 `win/service/commerce.ts`、`lib/http.ts`、`routes-*.ts`、`ui/src-tauri/src/core_bridge` 描述均为历史快照，以本节为准。

- **Rust 桌面宿主演进为薄壳 + 独立桌面核心 crate**：
  - `ui/src-tauri/src/**` 共 **2,377 行**，只保留宿主装配 `lib.rs`、`commands.rs`、`win/`（Windows 平台壳）、`win_size.rs`、`callrtc/`（冻结通话 RTC 状态适配）与 `mac(cfg)`；经 `pub use wxlike_desktop_core::{core_bridge, local_kv, translate_local, AppState, CoreState, Http, LocalStore}` 暴露业务面。
  - 新 crate `ui/desktop-core`（package `wxlike-desktop-core`，位于 `ui/` 独立 Cargo workspace 侧，根 workspace `exclude=["ui"]`）承接原 `ui/src-tauri/src/{app_state,core_bridge,store,store.rs,render.rs,util.rs,translate_local.rs}` 的物理迁移；`build.rs` 拆出 lock-policy codegen（`ui/src-tauri/build.rs` 仅保留 tauri-build + Windows manifest）。`ui/src-tauri/Cargo.toml` 以 path 依赖 `wxlike-desktop-core`，`Cargo.lock` 仅新增该包；SBOM 1453→1454 组件（+`pkg:cargo/wxlike-desktop-core@0.6.0`）。
  - 死代码/死桥已删除：`ui/src-tauri/src/realtime.rs`、`core_bridge/domains/calls.rs` 不存在；G09 通话/直播旧动作在 `dispatch.rs` 统一由 `act_g09_archived` 返回 `NotImpl`，`contracts/actions/registry.yaml` 中 20 个 G09 动作标为 `stubbed` 并带 `unavailable.call.archived`。
  - 守卫随迁：`tests/store_orphan_events.rs` 双根扫描 `ui/src-tauri/src` 与 `ui/desktop-core/src`；`tests/catalog_drift.rs` 指向 `../desktop-core/src/core_bridge`；`gen-contract.py`、`check-lock-policy.mjs`、`adr28_async_db_guard.py`、`guard-scope-ledger.json` 与 `ci/jobs/policy/paths.json` 均覆盖 `ui/desktop-core`。**已知 follow-up**：`ui/desktop-core` 尚无独立 `cargo test/clippy --manifest-path ui/desktop-core/Cargo.toml` CI 门（当前只作为 `ui/src-tauri` 依赖编译 lib）。
- **Web 桌面瘦身**：
  - 旧 HTTP 传输层物理删除：`apps/desktop-web/src/lib/http.ts` 与 `transport/routes-{calls,content,discovery,files,video}.ts`（以及更早已删的 `routes-wallet.ts`）不存在；`transport/errors.ts` 承接 `ApiError/ApiErrorCode/blockedError/toApiError/staleError`，`transport/types.ts` 承接 `Json/RequestOptions/Transport`，`dispatch.ts` 的 `coreRoutingTransport()` 对无 core / 命中 18 条 `BLOCKED_CORE_PREFIXES` / 其余路径一律 `blocked` 501，零 fetch 回落；`session.ts` 不再注册 fallback transport。
  - 五个领域服务上移至共享 TS 包 `packages/desktop-service`（`@wxlike/desktop-service`，`src/{commerce,message-domain,cursor,file-chunk,bill-stats}.ts`），app 内通过 `@service/*` 别名消费（`apps/desktop-web/tsconfig.json`、`vite.config.ts`、`vitest.config.ts` 三处一致）；测试仍留 `apps/desktop-web/src/win/service/*.test.ts`。
  - 传输守卫 `scripts/check-core-transport.mjs` 重写：新增 `DELETED_MODULES` 物理删除检查与 `deleted_transport_import` 规则，共 7 条规则且与 `core-transport.test.ts` 的 `RULE_PROOFS` 一一对应；`DEBT_BASELINE` 仍为 `{}`；六域 action 名单由 `domain-registry.ts` ↔ `core-contract` ↔ Rust 桥三方同源对账（12/10/16/4/6/6），`core-transport.test.ts` 约 842 行（删减的用例对应已物理删除的旧路由表）。
  - **边界诚实说明**：本阶段以删除旧传输/薄壳化与物理迁移为主；`win/service/*` 业务规则尚未改为 Rust `client-core`/DTO，`bill-stats.ts` 仍未接服务端聚合接口，`LocalStore` 仍保留既有 `messages.db` 命名；这些不属于已完成的边界。

---

## 0. 一句话结论

WxLike 不是没有架构，而是**四端各自长出了一套局部架构，且新旧两轨没有收敛**。

- Rust 服务端/FFI：分层基本成立，主要问题是 `platform` 过大（约 64.6k 行）、契约未成为客户端真值。
- Android：分层骨架成立；2026-12-19 上帝合集 `PagesA/旧D` 与旧双轨 UI 已删、ViewModel 已落地，但仍有 **8 个 UI 文件直连 FFI**、`WxIcons.kt` 1,690 行等收口项（见 §0.2.1）。
- 桌面：`app-service.ts` 已拆为 184 行门面、生产页面零直连传输；剩余热点是 `fixture-core.ts`/`settings-real.tsx`/`group-settings.tsx` 等大文件（见 §0.2.2）。
- 当前最该做的不是加页面，而是**把 Android 表现层剩余 8 个 FFI 直连点和桌面大文件热点收清楚**。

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

> **2026-12-19 复核：本节表格与量化快照是 2026-12-13 历史地图；最新实测以 [§0.2.1](#021-androidappsmobile-android) 为准。** 其中 `PagesA.kt`/`旧D合集.kt` 已删除、UI FFI import 已从 15 降到 8、ViewModel 已落地、旧双轨 UI 已删。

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
| `ui/v2/pages/PagesA.kt` | 【2026-12-19 已删除】原 ChatPage/ContactsPage/ProfilePage/NewFriendsPage 合集 | 旧 2,191 行上帝文件；已拆为 `PagesB/C/E/F.kt` 小合集 + `pages/{chat,contacts,profile,...}/`，见 §0.2.1 |
| `ui/v2/pages/旧D合集.kt` | 【2026-12-19 已删除】原设置/钱包/表情合集 | 旧 1,219 行；已按 feature 拆到 `pages/settings`、`pages/money`、`pages/stickers` 等，见 §0.2.1 |
| `ui/v2/pages/money/*` | 钱包/转账/红包 | 半成品与真实流程混在一起，尚未编译通过 |
| `ui/v2/components/*` | 主题、按钮、图标、聊天控件 | 组件多，图标分三套，设计值散落 |
| `ui/v2/pages/IntegrationMatrix.kt` | 能力矩阵 | 适合保留为验收台账，不应承载运行时逻辑 |

当前量化快照（**2026-12-19 实测，基座 f4f28a47；历史 2026-12-13 数字见 §0.0/§0.2**）：

- Android Kotlin 跟踪文件 **261 个 / 38,691 行**（`apps/mobile-android`）；`ui/` 子树 **177 个 / 28,221 行**。
- `PagesA.kt`、`旧D合集.kt` **已删除**；现存 `PagesB/C/E/F.kt` 分别 285/196/73/55 行，页面按 feature 拆分，`ui/v2/pages` 最大文件 490 行。
- 最大 UI 文件为 `components/WxIcons.kt` **1,690 行**、`components/WxButtons.kt` 627 行、`ui/share/ShareCompose.kt` 543 行；`WxIconsV4.kt` 309 行，`WxBrandIcons.kt` 已删除。
- `WxNav.kt` 447 行、66 处 `WxPage.` 引用（手写 `when` 仍在，D8 类型化目的地未完成）。
- **8 个 UI 文件**直接 `import uniffi.wxlike_ffi.*`（清单见 §0.2.1；旧快照 15 个）。
- **15 个文件**定义 `class *ViewModel`（旧快照"v2 没有 ViewModel"已过时）。
- `tools/codegen/out/kotlin/Contract.kt` 已生成；Android 侧引用情况以 `scripts/mobile/verify-bindings.mjs` 与契约校验为准（本节不重复断言）。
- `ui/` 下硬编码 `.dp` 约 **1,659 处**（`grep -oE '[0-9]+\.dp'`，量级参考）。
- 旧双轨 `ui/AppNav.kt`、`ui/chat/`、`ui/conversations/`、`ui/login/` **已删除**（§4.3 旧轨道交叉引用随之消除）。
- 2026-12-13 快照中的"92 个已跟踪文件修改/约 8,000 行新增/整包编译失败在生成 FFI 文件"是当时未提交工作树状态，**不再代表当前 worktree**；当前分支仅含 #638/#639 守卫与文档提交，未改 Android 源码。

---

## 4. 当前最清楚的五个“乱点”

> **2026-12-19 复核：4.1 的 `PagesA.kt`/`旧D合集.kt` 上帝文件与 4.3 的旧 UI 双轨（`ui/AppNav`、`ui/chat`、`ui/conversations`、`ui/login`）均已删除，相关乱点已消解；当前剩余热点见 §0.2.1（UI 层 8 个 FFI import、`WxIcons.kt` 1,690 行）与 §0.2.2（桌面 `fixture-core.ts`/`settings-real.tsx`/`group-settings.tsx`）。以下保留为历史问题画像。**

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

> **2026-12-19 复核：下表中 `PagesA.kt`/`旧D合集.kt` 的拆分已基本完成（现存 `PagesB/C/E/F.kt` 小合集 + `pages/<feature>/`，见 §0.2.1）；`ui/chat/voice/*`、`ui/share/*` 与旧 `AppNav`/`ChatScreen` 等的最终归属以当前源码为准，旧 `AppNav`/`ui/chat`/`ui/conversations`/`ui/login` 已删除。下表保留为迁移设计对照。**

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

- `apps/desktop-web/src/win/service/app-service.ts` **2026-12-19 仅 184 行**，已是装配门面：组合 `auth/conversation/message/contact/settings/events` 六个 `*-domain.ts` controller 与 DomainStore 并 re-export（非测试 `service/*.ts` 合计约 4,100 行；另有 `commerce.ts` 537、`bill-stats.ts` 318、`win-bridge.ts` 305 等）。旧快照"1,845 行、拆成 chat/contacts/money/settings-service"的目标已按实际 domain 命名落地，见 §0.2.2。
- 页面禁止直接 `getWinCoreClient()`；**2026-12-19 实测非测试页面 0 处直连**（仅 `*.test.tsx` 引用），统一走 `useDesktopAppService()`/`getDesktopAppService()`，桥能力走 `getWinBridgeApi()`。
- 仍需收敛的桌面大文件热点：`shell/adapters/fixture/fixture-core.ts` 1,399 行、`win/pages/settings/settings-real.tsx` 928 行、`win/pages/chat/group-settings.tsx` 843 行（详见 §0.2.2）。
- `core-contract.ts`（575 行）的 action id 与 `contracts/` 对齐，不再手写第二份真值。

### Rust

- `crates/platform` 2026-12-19 约 **64,606 行**（旧快照 61k），仍是最大业务 crate；按 `identity / messaging / social / commerce / content / media` 拆子模块，不急着拆 crate。
- `crates/ffi` 约 9,303 行，只做类型投影和生命周期，不承载业务编排；其导出面由 `scripts/check-ffi-surface.py` 与 `contracts/mobile/ffi-surface.json`（schema v2，含方法参数/返回/错误类型、Record、Enum、Error）校验。
- `server/src/*_mount.rs` 保持“组合根”定位，不继续堆业务逻辑。
- `crates/ffi` 只做类型投影和生命周期，不承载业务编排。

---

## 9. 禁止事项

- 禁止为了赶页面把新逻辑塞进已删除的 `PagesA.kt` / `旧D合集.kt`（不得复活合集文件；新页面按 §2 目标目录一页一文件）。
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
