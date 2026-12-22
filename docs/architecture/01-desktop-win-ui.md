# 01 · 桌面新 UI（apps/desktop-web/src/win + 保留 shell/lib）只读架构审计

> **历史快照提示（2026-12-22）**：本文是基线 `9fe3a6d` 的只读审计存档。`#686` 之后桌面现状已变化：旧 `lib/http.ts` 与 `routes-*.ts` 已删除、五个 `win/service` 实现文件已上移至 `packages/desktop-service/src`、`app-service` 及页面导入改走 `@service/*` 别名，Rust 业务迁至 `ui/desktop-core` 且 `ui/src-tauri` 薄化为 2.4k 行；当前代码地图与边界以 `docs/architecture/12-code-map-and-boundaries.md` §0.2.5 为准。

- 审计基线：`origin/main` = `9fe3a6d`（0.4.3），审计树 `wt/audit-044`，分支 `audit/base`，工作树干净（`git status` 仅显示分支行，无改动）。
- 审计时间：2026-12-11。审计方式：**纯静态只读**（`rg`/`wc`/脚本集合比对/读源码）；未改任何代码，未 commit/push/建分支，未跑 `npm run build`/`vitest`/`cargo`。
- 路径约定：下文 `apps/desktop-web/src/...`、`ui/src-tauri/src/...` 均相对审计仓库根 `wt/audit-044/`。
- 规模实测（`find ... | xargs wc -l`）：`win/**` 共 **100 个 ts/tsx、21,631 行**（其中 20 个测试文件 4,111 行，生产约 17,520 行）；`win/**/*.css` 3,286 行；保留的 `src/shell` + `src/lib` 共 7,278 行；`win/macos/` 1,433 行（含 162 行测试、316 行 css，生产 TS/TSX 955 行）。
- 严重度定义：**P0**=数据丢失/安全/崩溃；**P1**=功能不可用或架构级根因；**P2**=体验与维护性；**P3**=整洁度。
- 状态标记：**[仍存在]** = 本次在 `9fe3a6d` 代码中确认；**[已修复]** = 本次在代码中确认修复落点（给文件:行）。查不到证据的写"未验证 + 原因"。

---

## 1. 现状架构

### 1.1 分层视图（入口 / 路由 / 页面 / shell / service / bridge / transport）

```mermaid
flowchart TB
    subgraph Entry["入口层"]
        H["apps/desktop-web/win.html:1-14<br/>唯一 Vite entry"] --> M["win/main.tsx:213-240<br/>createRoot + 三层 Provider"]
    end
    subgraph Router["路由层"]
        R["win/router.ts<br/>hash 路由 go/useRoute/segments"]
    end
    subgraph Pages["页面层 win/pages/**（100 文件中的约 60 个）"]
        P1["chat.tsx + chat/*"]
        P2["contacts/*"]
        P3["favorites/*"]
        P4["discover/*"]
        P5["moments/*"]
        P6["settings/*"]
        P7["login/* + overlays + miniapps + articles"]
    end
    subgraph Shell["壳层"]
        S1["win/shell.tsx:131-231<br/>AppShell/Rail/TitleBar/ListColumn"]
        S2["win/shell/conversation-list.tsx<br/>conversation-draft.ts / conversation-format.ts"]
        S3["win/ui.tsx 通用控件 + win/theme.tsx"]
    end
    subgraph Service["service 层 win/service/**"]
        SV["DesktopAppService 五域 store<br/>app-service.ts:452-1440"]
        WB["WinBridgeApi 追加类<br/>app-service.ts:1617-1765"]
        CC["CoreClient 协议出口<br/>core-client.ts:66-133"]
        RT["react.tsx Provider/useXxx + singleton.ts + cursor.ts + errors.ts"]
    end
    subgraph Bridge["bridge / transport 层"]
        B1["win/bridge.ts:32-98<br/>winControl/winResize/winShow + 废弃 coreDispatch"]
        B2["win/platform.ts:71-98<br/>invokeHost/onHostEvent（动态 import）"]
        AD["src/shell/adapters/index.ts:26-58 selectCore<br/>tauri-core.ts:31-120 / unavailable / fixture / wasm"]
        PC["src/shell/platform/port.ts:56-95 PlatformPort（无生产实现）"]
    end
    subgraph Contract["契约层（保留）"]
        AC["src/shell/core-contract.ts:191-385<br/>ACTIONS 151 项 + 类型 + newRequest"]
    end
    M --> R
    M --> S1
    R --> P1 & P2 & P3 & P4 & P5 & P6 & P7
    S1 --> S2
    P1 & P2 & P3 & P4 & P5 & P6 --> RT
    RT --> SV
    P1 & P2 & P3 & P4 & P5 & P6 -.-> WB
    P3 & P4 & P5 & P1 -.-> CC
    SV --> CC
    WB --> CC
    CC --> AD
    AD --> PC
    S1 --> B1
    S1 --> B2
    P7 --> B1
    B1 --> CC
    B2 --> HOST[("Tauri host<br/>invoke / event")]
    AD --> HOST
    SV --> AC
    WB --> AC
    CC --> AC
```

要点（均有代码证据）：

1. **唯一构建入口**是 `win.html`（`apps/desktop-web/win.html:13` 引 `/src/win/main.tsx`；`apps/desktop-web/vite.config.ts:122-123` rollup input 仅 `win`）。`public/index.html:11` 只是 meta-refresh 跳转，无 module script，不是第二入口。**[已修复]** 旧 UI 入口 `app.tsx`/`main.tsx` 已在 0.4.2 删除（`public/index.html:5-9` 注释记录 tag `legacy-ui-final`=`7e0ec8f` 可恢复）。
2. **路由是自研 hash 路由**：`win/router.ts` 导出 `go/useRoute/segments`，无 react-router；`main.tsx:173-220` 按 `route.path` 首段决定渲染 login / float / 主壳 / 各页。
3. **service 层名义上存在但有双轨**：`win/service/index.ts:1-12` 注释声称"A–E 五个并行代理只允许从 `../service` 导入契约，不要绕过本层直接 invoke"，但同一 barrel 又导出 `getWinCoreClient`（`singleton.ts:14`），且 `app-service.ts:1526-1533` 注释明确允许"页面可直接 `createWinBridgeApi(getWinCoreClient())` 使用，无需改动 barrel"。这是 D-01/D-02 的制度性来源。
4. **传输层有三套并存**：`win/platform.ts:71-98`（`invokeHost/onHostEvent`，动态 import `@tauri-apps/api/core|event`，异常吞成 `null`/空解绑）、`win/bridge.ts:10-43`（`invokeCmd/winControl`，同样动态 import + 吞错）、`src/shell/adapters/tauri-core.ts:31-61`（`core_dispatch` 信封 + `CoreHandle`）。前两套是 OS 命令/事件通道，第三套是业务 action 通道，但 `bridge.ts:92-98` 的废弃 `coreDispatch` 又把业务通道接到 `getWinCoreClient()`，形成交叉。

### 1.2 目录级依赖图

```mermaid
graph LR
    subgraph win["apps/desktop-web/src/win"]
        MAIN["main.tsx"] --> ROUTER["router.ts"]
        MAIN --> SHELLX["shell.tsx"]
        MAIN --> PAGES["pages/**"]
        MAIN --> THEME["theme.tsx"]
        MAIN --> DEMO["demo.ts"]
        SHELLX --> CONVLIST["shell/conversation-list.tsx"]
        SHELLX --> DRAFT["shell/conversation-draft.ts"]
        SHELLX --> BRIDGE["bridge.ts"]
        SHELLX --> PLAT["platform.ts"]
        SHELLX --> DATA["data.ts（演示 fixture）"]
        PAGES --> SVC["service/**"]
        PAGES --> DATA
        PAGES --> MACOS["macos/**"]
        PAGES --> PLAT
        MACOS --> PLAT
        MACOS --> DATA
        SVC --> SINGLE["service/singleton.ts"]
        SVC --> CORECLI["service/core-client.ts"]
        SVC --> APPSVC["service/app-service.ts"]
        CORECLI --> ADAPT["../../shell/adapters/index.ts"]
    end
    subgraph shell["apps/desktop-web/src/shell（保留）"]
        CONTRACT["core-contract.ts（ACTIONS/类型/newRequest）"]
        ADAPT2["adapters/tauri-core.ts + fixture + unavailable + wasm"]
        PORT["platform/port.ts（PlatformPort，无生产实现）"]
        CURSOR["cursor-store.ts"]
        MODELS["models.ts（零消费者）"]
        LOCK["lock-policy.ts（仅测试）"]
    end
    subgraph lib["apps/desktop-web/src/lib（保留）"]
        HTTP["http.ts 420 行"]
        TRANS["core-transport.ts 1223 行"]
        REG["domain-registry.ts 243 行"]
    end
    APPSVC --> CONTRACT
    CORECLI --> CONTRACT
    ADAPT --> ADAPT2
    ADAPT2 --> PORT
    SVC --> CURSOR
    TRANS --> HTTP
    REG -. 注释引用 .-> CONTRACT
    TRANS -. 仅测试 .-> HTTP
```

依赖方向违规/风险点（详见第 2 节）：

- 页面 → 裸 `CoreClient`/`WinBridgeApi`：`pages/favorites/favorites-api.ts:110,122,132,139,150`、`pages/moments/moments-api.ts:149,169,199,221,231,243,248,256,264,278,296`、`pages/discover/discover-api.ts:41,59,82`、`pages/discover/search-api.ts:50`、`pages/chat/media-api.ts:49,70,80,106`、`pages/chat/members.tsx:158,187`、`pages/chat/group-settings.tsx:93,145,167,182,203`、`pages/settings/settings-real.tsx:439,458,517,527,637`。
- 页面/壳 → 旧传输 `win/bridge.ts`：`win/shell.tsx:5`（`winState/winControl`）、`win/pages/login.tsx:127`（`winControl("close")`）、`win/pages/overlays.tsx`、`win/use-auth-window-sync.ts`（`winResize/winShow/winRestoreStartup`）。
- `win/macos/integration.tsx:16,21,209` 在模块 import 时自建第二个 React root，且 `:95` 直接取进程单例 `getDesktopAppService()`（脱离 Provider）。
- `win/pages/overlays.tsx:15` 以 side-effect import 挂载 `../macos/integration`，使 mac 集成的初始化时机耦合到 overlays 模块加载。
- `win/theme.tsx:21-23` 因 Provider 树顺序（`main.tsx:232-237` ThemeProvider 在 ServiceProvider 之外）改用模块单例 `getDesktopAppService()`，代码注释自认妥协。

### 1.3 唯一真值来源与状态归属

| 状态域 | 名义真值位置 | 实际真值/订阅方式 | 证据 | 问题 |
|---|---|---|---|---|
| 路由（hash） | `win/router.ts` | `useRoute()` 订阅 `hashchange`；`go()` 改 hash | `win/router.ts`；`main.tsx:173-220` | 切 Tab 不写 URL 的子状态（如 settings tab，见 D-15） |
| 鉴权/锁屏 | `DesktopAppService.authStore`（`app-service.ts:452` 类内） | `useAuth()`（`service/react.tsx`）；`main.tsx:45-68` useAuthGate | `app-service.ts:604-739`；`main.tsx:51-63` | 冷启动双重 restore（D-06） |
| 会话列表 | `conversationStore`（`app-service.ts:272` 附近初始态） | `useConversation()`；`shell/conversation-list.tsx:162-166` mount 拉取 | `app-service.ts:741-844` | 切 Tab 重挂重拉（D-07） |
| 消息列表 | `messageStore`（`app-service.ts:283` 附近，`byConv/hasMore/nextCursor`） | `useMessage()`；`pages/chat/messages.tsx:257-266` 按 convId effect | `app-service.ts:891-1066` | loading/error 全局单份（D-19） |
| 联系人 | `contactStore` | `useContact()`；`contacts-real.tsx:242-248` | `app-service.ts:1068-1238` | 详情页 profile/groups 本地 state（D-02 同类） |
| 收藏 | **无 service store** | `useFavoriteList` 页面本地 state + `favorites-api.ts` 裸 client | `favorites-real.tsx:62-112`；`favorites-api.ts:1-6` | 页面级 VM 双轨（D-02） |
| 朋友圈 | **无 service store** | `useMoments` 页面本地 state + `moments-api.ts` | `moments-real.tsx:49`（useMoments）；`moments-api.ts` | 同上；通知中心又一套本地 state（`moments-notifications.tsx:33-40`） |
| 发现/搜索 | **无 service store** | `menu.tsx:45-49`、`search-panel.tsx` 本地 phase + `discover-api/search-api` | `discover/menu.tsx:45-74`；`search-panel.tsx` | 同上 |
| 设置/偏好 | `settingsStore` | `useSettings()` + `usePreferences()`；但 Storage/Autostart/Notify 直连 `WinBridgeApi` | `app-service.ts:1240-1294`；`settings-real.tsx:439-637` | 双轨（D-01）；重复请求（D-15） |
| 窗口/平台 | 无统一 store | `bridge.ts` 命令式 + `platform.ts` 命令式；`use-auth-window-sync.ts` | `bridge.ts:32-78`；`platform.ts:19-49` | 三套传输（D-11） |
| 主题 | `ThemeProvider`（`theme.tsx:31-130`） | 本地 `modeState` + 远程 prefs；`data-wx-platform` 写 `<html>` | `theme.tsx:95-128` | 与 settings 页重复拉 prefs（D-15） |
| 演示开关 | `win/demo.ts` | `?demo=1` query 或 localStorage；`isDemoMode()` 运行时判断 | `win/demo.ts:1-40` | 静态 import 的 fixture 仍进生产包（第 5 节） |

结论：**业务状态的唯一真值在 `DesktopAppService` 的五个 store（auth/conversation/message/contact/settings），但收藏/朋友圈/发现/搜索/小程序/媒体上传六个域实际落在页面本地 VM + 裸 client；平台/窗口状态完全在命令式 bridge/platform 层，无 store。** 这是本域最核心的架构裂缝。

---

## 2. 问题登记表

> 补丁债判定口径：为绕开具体错误/让测试过/兼容旧行为而在错误层级加分支、同一事实多份真值、双轨实现并存 = **是**；正确层级在"建议根治方式"给出。

| ID | 现象 | 根因 | 影响 | 严重度 | 证据（文件:行） | 补丁债 | 建议根治方式 |
|---|---|---|---|---|---|---|---|
| D-01 | service 层双轨：`DesktopAppService`（Provider 上下文）之外，`WinBridgeApi` 以"纯追加"类存在，注释明确允许页面直接 `createWinBridgeApi(getWinCoreClient())` | Wave 0 冻结五域后，群/平台/存储/app 能力以追加类绕过既有类边界，未并入域 store | 页面可绕过 Provider/订阅/错误归一，状态归属分裂；barrel 同时导出 raw client | **P1** | `win/service/app-service.ts:1526-1533`（约定注释）、`:1617`（class WinBridgeApi）；直连点 `pages/settings/settings-real.tsx:439,458,517,527,637`、`pages/chat/members.tsx:187`、`pages/chat/group-settings.tsx:93,145,167,182,203` | 是（在 service 层追加第二出口而非收敛进 DesktopAppService 域） | WinBridgeApi 方法按域并入 `DesktopAppService`（group/platform/storage/app），Provider 统一暴露；barrel 停止导出 `getWinCoreClient`/`createWinBridgeApi`，页面只允许 `useDesktopAppService()` |
| D-02 | 六个页面域直接 `getWinCoreClient().call(...)` 裸调 action，绕过 service | "Wave 1 二级页"临时数据层未回收（favorites-api 头注释自述） | 错误处理/幂等/缓存/订阅各页自写，契约常量不被使用（D-03/D-04） | **P1** | `pages/favorites/favorites-api.ts:110,122,132,139,150`；`pages/moments/moments-api.ts:149,169,199,221,231,243,248,256,264,278,296`；`pages/discover/discover-api.ts:41,59,82`；`pages/discover/search-api.ts:50`；`pages/chat/media-api.ts:49,70,80,106`；`pages/chat/members.tsx:158` | 是（临时页面数据层长期化） | 各域迁入 `DesktopAppService` 对应 slice（favorite/moment/discover/search/media/group），页面只持有 VM hook；裸 client 仅允许出现在 `service/` 内 |
| D-03 | `CoreClient.call(actionId: ActionId)` 的 `ActionId = string`，类型闸门失效 | 契约类型被放宽为 string，裸字面量不被编译期约束 | 拼错 action 名/幽灵 action 无编译错误，只能靠运行时 NOT_IMPLEMENTED | **P1** | `src/shell/core-contract.ts:10`（`export type ActionId = string`）；调用侧裸字面量见 D-02 | 否（但属契约设计缺口） | `type ActionId = keyof typeof ACTIONS`（或 `(typeof ACTIONS)[keyof typeof ACTIONS]` 联合），`call<T>(actionId: ActionId, ...)`；CI 加前端 ACTIONS↔Rust 漂移测试（见第 8 节） |
| D-04 | 幽灵 action：前端裸字面量调用、Rust 已注册，但 `ACTIONS` 常量缺失 | 契约目录 `core-contract.ts` 被标注"shell 只读，本轮不改"，新 action 以字面量先行 | 三方契约表缺项；后续重构/改名无编译保护；文档矩阵与代码漂移 | **P2** | `identity.qr_login.poll`：`win/service/app-service.ts:28`（`QR_LOGIN_POLL_ACTION`）、`:674` 调用、`pages/login/use-qr-login.ts`；Rust `ui/src-tauri/src/core_bridge/domains/identity.inc:714`、`support_state.inc:1045`；`core-contract.ts:199-201` 仅有 create/cancel/switch_account。`notification.list/read`：`pages/moments/moments-api.ts`（listNotifications/markNotificationsRead）；Rust `domains/content.inc:168`、`support_state.inc:1103-1104`；`core-contract.ts:296-307` 内容段无此二项 | 是（以"shell 只读"为由在调用侧绕开契约层） | 补 `qrPoll`/`notificationList`/`notificationRead` 到 ACTIONS 并让全部调用点引用常量；契约文件纳入正常修改流程或显式声明冻结期与替代真值 |
| D-05 | 前端 service 封装了 Rust `STUBBED` action，调用即 NOT_IMPLEMENTED | 封装层未按 support_state 区分实现状态，UI 也未在调用前禁用 | 用户触发后才收到错误；`app.update.check`/`relations.group.qr.get` 无 UI 调用点却保留可调用方法 | **P2** | Rust `support_state.inc:1185`（`app.update.check`）、`:1182`（`relations.group.qr.get`）、`:1180`（`wallet.redpacket.list`）；前端封装 `app-service.ts:1739`（appUpdateCheck）、`:1689`（groupQrGet）；生产调用点扫描：`appInfo/appUpdateCheck/groupQrGet` **零调用**，仅 `storageStatus/storageLocation`（`settings-real.tsx:440`）、`autostartGet`（`:518`）、`notificationShow`（`:637`）有调用 | 否（封装与能力目录未对齐） | service 封装前查 `core_capabilities`/support 状态；STUBBED action 不暴露为可调用方法，UI 以禁用态+原因呈现（参考 `settings-real.tsx:596` 的 UnavailableButton 模式，但理由须真实，见 D-16） |
| D-06 | 冷启动双重 `restore()`，且鉴权决策前主壳已挂载并发请求 | `useAuthGate` 只做 effect 跳转（`main.tsx:51-54`），无 boot gate 渲染层；登录页 mount 后又无条件 restore 一次 | 冷启动重复 `identity.session.restore`；`phase=loading` 时 Shell/会话列表已渲染并发出 `conversation.list`（未认证请求），随后才跳登录，产生闪态与无效请求 | **P2** | `main.tsx:51-54`（gate restore）、`:184-218`（loading 期间仍渲染 Shell+ChatRows）；`pages/login/real-login.tsx:257-264`（登录页 boot effect 再次 `svc.auth.restore()`）；`win/shell/conversation-list.tsx:162-166`（mount 即 list） | 是（用 effect 跳转代替启动门控，错误层级在视图层） | `main.tsx` 在 `auth.phase==="loading"` 时只渲染 BootScreen（不挂 Shell/页面）；restore 唯一入口放在 bootstrap，登录页不再重复调用；restore 结果由 store 缓存 |
| D-07 | 切 Top Tab 卸载重挂列表/内容，返回时重新首屏加载 | `main.tsx:184-210` 按 top 路由条件渲染 `list`/`content`，切走即 unmount；页面级 VM（收藏/朋友圈/发现/联系人）无缓存 | 切页重复请求、骨架屏闪烁、本地滚动/表单状态丢失；service store 虽缓存会话/消息，但页面本地 VM（D-02）无缓存 | **P2** | `main.tsx:184-210`（`list={...}`/`content={...}` 条件挂载）；`shell/conversation-list.tsx:162-166`（mount effect）；`pages/moments/moments-real.tsx:604`（unread 本地 state）、`pages/favorites/favorites-real.tsx:62-112`（useFavoriteList）；`pages/contacts/contacts-real.tsx:242-248` | 否（缺页面生命周期/缓存规范，见第 7 节） | 列表数据统一进 service store（stale-while-revalidate：先渲染缓存再后台刷新）；页面组件用 keep-alive 或在 VM hook 内做模块级缓存；切 Tab 不销毁滚动位置与表单草稿 |
| D-08 | 会话草稿用 DOM 原生 setter + document 捕获监听桥接，且异步回包存在跨会话串稿竞态 | `Composer` 无 draft props（`pages/chat/composer.tsx:135` RealComposer 不接收草稿），`conversation-draft.ts` 在 shell 层用 DOM 桥补位；`cancelled` 常量永不置 true | 快速切换会话时，旧 convId 的 `getDraft` 回包可能写入新会话输入框（草稿污染/串号）；document 级监听与 React 树耦合脆弱 | **P1** | `win/shell/conversation-draft.ts:23-28`（native setter+input 事件）、`:43-56`（document capture listener）、`:61`（`const cancelled = false` 永不翻转）、`:64-73`（旧回包写当前 textarea）、`:79-88`（cleanup 保存）；service 侧已有 `getDraft/saveDraft/clearDraft`（`app-service.ts:846-869`）；Composer 缺口 `pages/chat/composer.tsx:305-310` | 是（为绕开 Composer 缺 props 在 shell 层加 DOM 桥，正确层是组件 props/VM） | 给 `RealComposer` 增加 `draft/onDraftChange/onSaveDraft` props，由 `MessageList`/chat 页经 service 注入；删除 `conversation-draft.ts` DOM 桥；异步回包用 convId+generation 双 guard（参考 `use-qr-login.ts` 的 seq 模式） |
| D-09 | macOS 右键菜单在**真实路径**用 DOM 行下标映射演示 fixture（CHATS/CONTACT_GROUPS_LOCAL），并把多个真实菜单项做成假 toast | 列表行 DOM 无 `data-conv-id/data-user-id`，`context-menu.tsx` 用 `rows.indexOf(row)` 对 fixture 数组取 id；菜单在 isMac 真实态同样安装 | macOS 真实用户右键第 N 个会话会跳到 `/chats/cN`（fixture id，服务端不存在）；联系人同理跳 `/contacts/p-*`；置顶/删除/星标/收藏等点击只弹"演示态"toast，功能不可用 | **P1** | `win/macos/context-menu.tsx:15-16`（import CHATS、CONTACT_GROUPS_LOCAL）、`:48`（PEOPLE 来自 fixture）、`:73-76`（`CHATS[rows.indexOf(row)]` → `go(/chats/${chat.id})`）、`:88-91`（联系人同构）、`:79-82,95,102,106,118,132`（假 toast）、`:141`（`if (!isMac ...) return` 真实态安装） | 是（DOM 下标对 fixture 的兼容 hack，正确层是行 data-id + service action） | 列表行渲染 `data-conv-id`/`data-user-id`，菜单从 `event.target.closest('[data-conv-id]')` 取 id；菜单项接 `svc.conversation.setPinned`/`setMuted`、`svc.contact.setStar` 等已有方法；未实现项显式禁用而非假 toast；Windows 补对等菜单或显式不支持（D-24） |
| D-10 | `mac:menu` 事件被两个订阅者同时消费，`new_chat` 路由分叉且派发无人监听的 `wx:new-chat` | `main.tsx` useMacMenu 与 `macos/integration.tsx` macMenuRoute 各自订阅同一宿主事件；历史上两套菜单路由未合并 | 同一菜单动作触发两次处理；Cmd+N 最终路由取决于监听器注册顺序（integration 先注册 → `/contacts`，main 后注册 → `/chats`），行为不确定；`wx:new-chat` 全仓无监听者 | **P1** | `win/main.tsx:115-135`（onHostEvent("mac:menu")）、`:123-127`（new_chat → go("/chats") + `dispatchEvent("wx:new-chat")`）；`win/macos/integration.tsx:91-95`（onMacMenu）、`:148-151`（`macMenuRoute` new_chat → `/contacts`）、`:72-75`（NEW_CHAT_ROUTE）；`wx:new-chat` 监听者扫描：仅 `main.tsx:126` 派发与测试，无 `addEventListener` | 是（两套菜单控制器并存） | 单一 platform menu controller（shell 层）订阅 `mac:menu`，按 id 分发到唯一路由/动作；删除 `wx:new-chat` 死事件或在会话列表实现监听；菜单事件与快捷键共用同一 action 表 |
| D-11 | 三套宿主/传输封装并存，且废弃 `coreDispatch` 仍在 | `platform.ts`（OS 命令/事件）、`bridge.ts`（窗口命令 + 旧 coreDispatch）、`shell/adapters/tauri-core.ts`（业务信封）各自动态 import/吞错 | 同一 `win_control` 命令两条调用路径（`shell.tsx:30` 走 invokeHost、`:32,52,57,60,63` 走 winControl）；错误语义不一致（null vs ServiceError）；维护者需判断该用哪套 | **P2** | `win/platform.ts:71-98`；`win/bridge.ts:10-43,65-78`；`win/bridge.ts:80-98`（@deprecated coreDispatch，零生产调用，仅定义处 `:92-98`）；`win/shell.tsx:30` vs `:32` | 是（Wave0 冻结保留旧壳 + 新 platform 层叠加） | 收敛为单一 `host/transport` 模块：业务 action 走 CoreClient，OS 命令走 `WindowPort/MenuPort/DialogPort`（落地 `shell/platform/port.ts:56-95`）；删除 `bridge.ts:80-98` 与重复 invoke 包装 |
| D-12 | demo/real 双轨页面实现长期并存（同一 UI 两份 JSX） | 0.4.2 起以 `isDemoMode()` 分支保留像素基线，demo 与 real 组件平行编写 | 双份维护、真实态修复不会同步到 demo 分支；demo 分支的假交互（如 D-13）易被误读为真实能力 | **P2** | `pages/settings.tsx:72-390`（GeneralPaneDemo `:72`、AccountPaneDemo `:271`、PluginsPaneDemo `:338`、AboutPaneDemo `:368`），真实/演示组件在 `:393-408` 按 `isDemoMode()` 切换；`pages/overlays.tsx:201-364`（FloatingWindowDemo）vs `:378-525`（FloatingWindowReal）；`pages/login.tsx:389`（demo 分支门控）；`pages/chat.tsx:121-122`（demo baseMsgs） | 是（演示开关下双实现，同一事实两份真值） | 单一页面组件 + 可注入 fixture 数据源（`CoreHandle` fake 已支持，`core-client.ts:54-58`）；demo 仅作为测试/截图 fixture 或独立入口，不与生产组件同文件双写 |
| D-13 | chat 页 demo 发送 `onSend` 是永不触发的死代码，且含"已发送（本地演示态）"假 toast 文案 | `Composer` 在 demo 下渲染 `DemoComposer`，而 DemoComposer 不调用 `onSend`；chat.tsx 的 onSend 仍按旧契约编写 | 死状态 `extra`/`setExtra` 与误导性文案；后续维护者可能误以为 demo 发送链路存在 | **P3** | `pages/chat.tsx:47`（`const [extra,setExtra]`）、`:122`（`concat(extra)`）、`:207-215`（onSend 追加 + `toast("已发送（本地演示态）")`）；`pages/chat/composer.tsx:24`（DemoComposer `_props`）、`:34-35`（只 toast"演示态不可发送"，不调 onSend）、`:305-310`（demo→DemoComposer，real→RealComposer） | 是（demo 双轨遗留） | 删除 chat.tsx 的 extra/onSend 死分支；DemoComposer 与 RealComposer 统一 props 契约（或彻底分离入口） |
| D-14 | 真实路径残留演示视觉：常驻假红点、硬编码头像、无行为搜索框 | demo 基线视觉直接搬进真实组件，未接数据源；部分控件未实现却保留可交互外观 | 用户看到永远存在的红点/头像/搜索框，点击无反应，误判功能可用 | **P2** | 发现 Tab 常驻红点：`win/shell.tsx:77`（`dot:true`）、`:105`（`{r.dot && <span className="wx-rail__dot"/>}` 无数据条件）；Rail 头像硬编码 `win/shell.tsx:88`（`<Avatar name="Bear">`，未接 auth 账号）；收藏页死搜索 `pages/favorites/favorites-real.tsx:475`（`<Search placeholder="搜索收藏" />` 无 value/onChange，对比 `favorites-real.tsx:127` 卡片）；文章页死搜索 `pages/articles.tsx:25`；发现入口缩略图红点 `pages/discover/menu.tsx:25`（`<Badge dot/>` 无条件） | 是（demo 视觉基线混入真实组件） | 红点/徽标必须绑定 service 未读/角标数据（参考 `shell.tsx:92` chats 已接 `conv.unreadTotal` 的正确写法）；无数据源的搜索框不渲染或接 VM 过滤；头像接 `auth.account` |
| D-15 | 设置页挂载重复拉取 preferences/serverConfig；关闭固定跳 `/chats` 不回来源 | 壳层 `SettingsContent` 与激活 pane 各自发请求；关闭逻辑硬编码路由 | 同一设置页冷启动 2 次 `preferences.get`、2 次 `app.server.config.get`；从 `/contacts` 等进入设置后关闭被强制带到 `/chats`，导航上下文丢失 | **P2** | 壳层请求 `pages/settings.tsx:423`（getPreferences）、`:426`（getServerConfig）；pane 内 `pages/settings/use-preferences.ts:14-18`（挂载再 getPreferences）；`pages/settings/settings-real.tsx:360-364`（ServerConfigSection 再 getServerConfig）；关闭 `pages/settings.tsx:433`（Esc→`go("/chats")`）、`:439`（close→`go("/chats")`） | 否（缺页面级数据缓存与路由历史规范） | 数据请求收敛到 `useSettings()` store（已存在 `app-service.ts:1240-1294`），pane 只订阅；关闭改为 `router.back()` 或记录来源路由；settings tab 同步到 query（当前 `settings.tsx:413-418` 仅本地 state，刷新丢 tab） |
| D-16 | AccountPaneReal"编辑资料"禁用理由与代码事实不符：称 profile/note 未暴露，实际 service 已封装 | 0.4.2 旧矩阵结论残留，service 补齐 `getProfile/setNote` 后未回改 UI 文案与接线 | 真实可用能力被错误禁用，用户无法编辑资料；审计/文档被错误理由误导 | **P2** | 禁用文案 `pages/settings/settings-real.tsx:596`（"relations.profile / note.set 未在桌面 service 暴露"）；实际封装 `win/service/app-service.ts:1190`（getContactProfile）、`:1204`（setContactNote）、接口 `:1489-1491`；联系人详情页已在用（`pages/contacts/contacts-real.tsx:457-506`） | 是（旧矩阵错误结论在错误层级保留为 UI 禁用理由） | AccountPaneReal 接 `svc.contact.getProfile/setNote`（或明确产品上不开放并改写真实原因，如"桌面端暂不支持头像/昵称编辑"），禁止引用不存在的"未暴露" |
| D-17 | 真实设置混入演示默认值：插件开关 `DEFAULT_PLUGIN_STATE`、快捷键 `DEFAULT_SHORTCUTS` | demo 占位默认值未在真实路径移除，与存储 prefs 合并后可写回 | 无后端执行的插件开关被当作真实偏好持久化；快捷键在 prefs 缺失时展示为系统真实快捷键，构成假真值 | **P2** | `pages/settings/settings-real.tsx:724-729`（DEFAULT_PLUGIN_STATE）、`:735`（`{...DEFAULT_PLUGIN_STATE, ...stored}`）、写回 `:738` 附近；`pages/settings/settings-real.tsx:202-209`（DEFAULT_SHORTCUTS）、`:220-224`（valueOf 回退展示） | 是（演示默认值进入真实路径并参与持久化） | 无后端能力的项渲染为"未实现/不可用"（参考 `settings-real.tsx:596` 模式但理由真实）；默认值只允许出现在 demo fixture 数据源 |
| D-18 | About 版本走构建期 `import.meta.env.VITE_APP_VERSION`，已封装的 `app.info` 无 UI 调用 | 运行时桥能力 `WinBridgeApi.appInfo` 未接线；版本双真值（构建 env vs Rust app.info） | 宿主版本/桥版本与前端构建版本可能不一致时无运行时校验；`appInfo` 成为死封装 | **P3** | `pages/settings/settings-real.tsx:763`（`import.meta.env.VITE_APP_VERSION ?? "0.0.0"`）；`win/service/app-service.ts:1734`（appInfo→`app.info`）；Rust 路由 `ui/src-tauri/src/core_bridge/dispatch.inc:121`（`("app",_)`→info_router）；生产调用扫描 `appInfo(` 零命中 | 否（小的双真值） | About 优先展示 `app.info` 返回的桥/宿主版本，env 仅作 web 兜底；或删除未用封装并在文档说明版本来源 |
| D-19 | 消息 store 的 loading/error 为全局单份，无 per-conv 维度 | `messageStore` 只有一个 `loading/error`（`app-service.ts:272` 附近初始态、`:893` pageMessages 置位），`byConv/hasMore/nextCursor` 按会话分桶但状态未分桶 | 快速切换会话/并发分页时后发请求覆盖先发 loading/error；空态判断靠 `messages.length` 兜底（`messages.tsx:405-406`），错误可能跨会话残留 | **P2** | `win/service/app-service.ts:893`（`loading:true,error:null`）、`:911`（成功落 error:null）；`pages/chat/messages.tsx:405-406`（`initialLoading = msgState.loading && messages.length===0`、`initialError = msgState.error && messages.length===0`） | 否（store 形状缺维度） | message slice 增加 `statusByConv: Record<convId,{loading,error,loaded}>` 与 `loadingOlderByConv`；页面按当前 convId 取状态；请求带 generation guard（参考 `use-qr-login.ts`） |
| D-20 | 无统一 AsyncState/ErrorBoundary/重试组件；错误展示与吞错方式各页不同 | 通用 `ui.tsx` 只有 `EmptyState`（`:299-308`），三态组件散在 discover 域（`secondary-ui.tsx`）；无路由级 ErrorBoundary | 每页自写 `if(loading)/if(err)`，重试按钮行为/文案/可访问性不一致；内部错误码直显用户；部分 catch 静默 | **P2** | 无统一组件：`win/ui.tsx:299-308`（仅 EmptyState）；discover 专用 `pages/discover/secondary-ui.tsx:60-120`；错误码直显 `win/shell/conversation-list.tsx:350-353`（`data-testid="wx-conv-error-code"` 渲染 `code`）；`catch {}` 静默 `win/theme.tsx:103-105`（有注释）、`win/platform.ts:80-82`、`win/bridge.ts:16-18`；`secondary-ui.tsx:110-119`（retryable=false 时 if/else 仍渲染重试按钮的同构死分支） | 否（缺统一错误模型，见第 7 节） | 建 `AsyncView`/`ErrorState`/`ErrorBoundary` 与 `ServiceError→用户文案` 映射；catch 必须落 store 错误态或显式降级注释；删除 secondary-ui 死分支 |
| D-21 | 可访问性缺口：大量可点击 div/article 无键盘处理；通用 Modal/Menu/Toast 无 dialog 语义/Esc/focus trap | 通用控件未实现键盘与焦点管理；macOS 专用 MacSheet 已实现但未回灌通用组件 | 键盘用户无法操作 Row/卡片/浮层；弹窗不 trap focus、无 Esc 关闭；Toast 无 aria-live | **P2** | 无 onKeyDown 的 role=button/tabIndex=0：`win/ui.tsx:156,185`（Row）、`win/shell.tsx:156`（ChatRows demo 行）、`win/pages/overlays.tsx:311,479`（float 行）、`pages/favorites/favorites-real.tsx:127`（article）、`pages/contacts/contacts-real.tsx:337`（分组标题可点击但无 role/键盘）；`win/ui.tsx:244-280`（Modal 无 role=dialog/aria-modal/Esc/trap）、`:282-297`（Menu 无 role=menu/键盘/Esc）、`:350-368`（Toast 无 role=status）；对照已合规实现 `win/macos/MacSheet.tsx:73-113`（Esc/Tab trap/焦点还原）；搜索 Tabs 无方向键/aria-controls：`pages/discover/search-panel.tsx:178,183` | 否（MacSheet 证明模式存在但未复用） | 通用 `Modal/Menu/Row` 补齐 ARIA 与键盘；弹窗统一 focus trap/Esc/焦点还原（MacSheet 逻辑上移）；Toast 加 `role="status" aria-live="polite"`；Tabs 补 arrow-key 与 aria-controls |
| D-22 | 主题 token 化总体良好，但断点双轨、弹窗尺寸靠 CSS !important 兜底、少量硬编码色值 | JS `useBreakpoint` 阈值（theme.tsx:143-145）与 CSS `@media`（win.css:379/386/399 等 21 处）手工对齐；设置 Modal 固定 760×660 | 断点漂移风险；440px 紧凑档下设置弹窗依赖 `win.css:403` 的 `width/height:100% !important` 强制全屏，内联样式与样式表打架 | **P3** | JS 断点 `win/theme.tsx:143-145`（1080/760/560）；CSS 断点 `win/win.css:379,386,399`、`pages/chat/chat.css:467-486`、`pages/discover/discover.css:472-499`、`pages/settings/settings.css:159` 等共 21 处 `@media`；固定弹窗 `pages/settings.tsx:486`（width=760 height=660）；兜底 `win/win.css:403`（`width:100%!important;height:100%!important`）；硬编码 hex 30 处（`rg -o "#[0-9a-fA-F]{3,8}" win --glob '*.tsx'`，含 `pages/overlays.tsx:210,395` 重复渐变、`pages/login.tsx:27-53` 内嵌演示 CSS）；token 主文件 `win/tokens.css`（128 行） | 否（断点单一来源缺失） | 断点常量由 JS 生成 CSS 变量或共享 `breakpoints.ts`；弹窗尺寸用 `min(760px,100%-32px)` 而非固定 px+!important；硬编码色值迁入 tokens |
| D-23 | 旧 UI 退役后保留的 `src/lib`（1,886 行）与 `shell/models.ts`、`lock-policy.ts`、`web-platform.ts` 生产零消费 | 0.4.2 退役时"保留"但未标注删除条件/owner；`core-contract.ts` 注释仍引用已不存在的 `scripts/check-core-transport.mjs` | 死代码增加审计/包体/认知成本；失效注释误导；`lib/core-transport.ts` 1,223 行仅被自身测试引用 | **P3** | `src/lib/http.ts`（420 行）、`src/lib/core-transport.ts`（1,223 行）、`src/lib/domain-registry.ts`（243 行）：生产 import 扫描仅 `core-transport.test.ts` 与 lib 内部互引；`src/shell/models.ts` 零消费者；`src/shell/lock-policy.ts` 仅 `lock-policy.test.ts`；`src/shell/platform/web-platform.ts` 仅被 `lib/core-transport.ts` 引用；失效引用 `src/shell/core-contract.ts:250,262`（`scripts/check-core-transport.mjs` 实测不存在）；`win/bridge.ts:92-98` 废弃 coreDispatch 零调用 | 是（退役时保留但无删除计划/标注） | 给保留模块加 `@deprecated`/保留期注释与删除 issue；确认无 CI 引用后删除 lib 与 models/lock-policy/web-platform；core-contract 注释改指现存校验（Rust `ui/src-tauri/tests/catalog_drift.rs`） |
| D-24 | 平台交互无收敛层：`macos/` 9 个生产文件 955 行 TS/TSX + 316 行 css，`windows/` 目录不存在；Windows 差异散落在 14 个文件的 `isMac/isWindows` 分支 | 平台能力以 macOS 优先实现（M1/M2），Windows 仅靠 `platform.ts` 判定 + `bridge.ts` 窗口命令 + `win.css` 注释段；`shell/platform/port.ts` 的 `PlatformPort` 接口（:56-95）无任何生产实现 | 双平台行为不一致（mac 有原生右键菜单/Dock/Sheet/拖拽，Windows 无右键菜单、弹窗走通用 Modal）；分支散落难维护 | **P2** | `find apps/desktop-web/src -type d -name windows` 零结果；`win/macos/`：context-menu.tsx(295)、integration.tsx(210)、host.ts(100)、MacSheet.tsx(149)、dnd.ts(49)、swipe.ts(72)、toast.ts(25)、sheet-keys.ts(55)、macos.css(316)；`isMac/isWindows` 分布 14 文件（`win/platform.ts:22`、`pages/settings.tsx:6`、`main.tsx:5`、`macos/MacSheet.tsx:5`、`shell.tsx:4` 等）；Windows 按钮组 `win/shell.tsx:44-66`；mac 专属 CSS `win/win.css:417-453`；MacSheet 自述"Windows/Web 继续走 ui.tsx 居中 Modal"（`macos/MacSheet.tsx:1-8`）；右键菜单仅 mac 安装 `macos/context-menu.tsx:7,141` | 是（PlatformPort 设计了但未落地，实际走散装 isMac） | 保留 `macos/` 作为 adapter 实现；落地 `PlatformPort`（window/menu/dialog/notification/tray/autostart/files/secrets），新增 `windows/` adapter 或在端口层显式声明不支持；菜单事件/窗口控制/弹窗收敛到 shell 单一 controller（与 D-10/D-11/D-21 联动）；禁止页面直接写 `isMac` 分支 |
| D-25 | 事件订阅失败静默：CoreClient.subscribe 的 ensureCore 失败 `.catch(()=>{})`，续订恢复依赖 onResume 回调 | 传输层把订阅初始化失败吞掉，无 UI 级状态 | 核心懒加载失败/订阅失败时页面可能长期无事件更新且无提示（需结合 ResumeCoordinator 复核，本次未读该协调器） | **P3** | `win/service/core-client.ts:108-126`（`:118-120` 空 catch）；订阅协议 `src/shell/adapters/tauri-core.ts:63-91`（含 gap/ACK 处理）；事件启动 `win/service/app-service.ts:1307-1351` | 否（错误可观测性缺口） | 订阅失败写入事件连接状态 store 并在 UI 显示"连接中断/重连中"；空 catch 至少上报 logger |
| D-26 | 质量闸门信号：`app-service.ts` 1,765 行、`contacts-real.tsx` 812 行已超 800 行硬线；`settings-real.tsx` 784、`moments-real.tsx` 668、`messages.tsx` 611 逼近；`app-service.ts` 上帝对象含两段追加类 | 五域类 + WinBridgeApi 追加类同文件堆叠，靠"纯追加"绕过结构边界；页面文件也偏大 | 单文件认知负荷高、合并冲突密集；"拆文件"可能在替代"改结构"过关（任务提示的闸门线索） | **P2** | 行数实测：`win/service/app-service.ts` 1765、`pages/contacts/contacts-real.tsx` 812、`pages/chat/messages.tsx` 611、`pages/moments/moments-real.tsx` 668、`pages/settings/settings-real.tsx` 784、`win/shell/conversation-list.tsx` 402；`app-service.ts:452`（DesktopAppService）与 `:1617`（WinBridgeApi）同文件；闸门规则（净增长 +55 容差/硬线 800/函数 >60 行 0 个）来自任务基线，**本次未运行闸门，是否豁免/拆分方式未验证** | 是（WinBridgeApi 以追加方式绕过类边界，见 D-01） | 按域拆 `service/domains/{auth,conversation,message,contact,settings,group,platform,storage}.ts`；页面 VM 与视图分离（见第 7 节）；拆分后用闸门复跑确认非"拆文件过关" |
| D-27 | 通知存在两套 UI：路由浮层 `NotificationLayer`（真实态占位）与朋友圈内 `NotificationCenter`（完整实现） | 路由 `?notify=1` 浮层未接真实通知，朋友圈通知中心另起一套 | 同一"通知"概念两个入口、两套状态；`?notify=1` 在真实态只显示"未接入"卡片 | **P3** | `win/main.tsx:219`（`<NotificationLayer open={route.params.get("notify")==="1"}/>`）；`pages/overlays.tsx:15`（import integration）、NotificationLayer 真实态占位在 `pages/overlays.tsx:32,92`（"通知中心当前版本未接入"）；完整实现 `pages/moments/moments-notifications.tsx:33-40`（phase 状态机）、挂载 `pages/moments/moments-real.tsx:665` | 是（双轨通知入口） | 统一通知中心为 shell 级浮层，复用 `notification.list/read`（D-04 补契约）；朋友圈内仅保留入口与未读角标 |
| D-28 | 图片预览路由 `?preview=1` 在真实态打开"由聊天组 G2 实现"的占位 sheet | 全局预览未实现，路由先于能力上线 | 用户从路由/外部入口进入只看到占位；聊天内图片气泡预览能力本次未完整核实（**未验证**：`messages.tsx` 气泡点击是否有 lightbox） | **P3** | `win/main.tsx:220`（ImagePreview open 由 `?preview=1`）；`pages/overlays.tsx:166-185`（MacSheet 占位，`:181` 文案"图片预览由聊天组（G2）实现"） | 否（能力未上线但路由已暴露） | 未实现前不在真实路由渲染入口；或接入统一 lightbox（复用 `media.blob.get`，`core-contract.ts:371`） |

> 说明：D-01/D-02/D-04/D-08/D-09/D-10/D-11/D-12/D-14/D-15/D-16/D-17/D-23/D-24/D-26/D-27 判定**补丁债=是**，共性是"在错误层级加分支/双轨真值/兼容旧行为"；正确层级均在"建议根治方式"给出。其余为设计缺口或整洁度问题。

---

## 3. 页面三态实现现状表（loading / empty / error / retry）

> "实现方式"列：**service store**=经 `useXxx()` 订阅；**页面本地 VM**=页内 useState/useEffect + 裸 client；**无**=该态不存在或仅占位。"统一"列：是否复用统一组件/模型（当前**全部为否或部分**，统一组件缺失见 D-20）。

| 页面 / 组件 | loading | empty | error | retry | 实现方式 | 是否统一 |
|---|---|---|---|---|---|---|
| 会话列表 `shell/conversation-list.tsx`（RealChatRows） | 骨架 `:185`（ConversationSkeleton 定义 `:316`） | 空态 `:189,364-399`（ConversationEmptyState） | 错误态 `:171-178`（code 渲染 `:344-353`） | 有 `:174-177`（onRetry 重拉） | service store（`useConversation`） | 部分（本域最完整，但错误码直显，D-20） |
| 聊天主区 `pages/chat.tsx` | 无自身 loading（委托 MessageList） | 无会话空态 `:196-204` 附近 | 无 | 无 | 路由容器 + 子组件 | 否 |
| 消息列表 `pages/chat/messages.tsx`（RealMessageList） | 首屏骨架 `:405`；历史分页 `loadingOlder`（`:232`） | 无消息空态 `:448` | 首屏错误 `:406,439`；分页错误 `olderError`；单条发送失败重试 `retryingId/retryingServerId` | 首屏错误块重试 `:439-446`；分页重试按钮 `:417`、`onScroll` 触发 `loadOlder`（`:335`）；消息级重试 `svc.message.retrySend/retryServer` | service store + 本地分页 state | 部分（状态最丰富，但全局 error 残留见 D-19） |
| 输入框 `pages/chat/composer.tsx`（RealComposer） | 发送中 busy（本地） | 不适用 | 发送失败 toast（catch 内） | 失败消息级重试在消息列表 | service `message.send` | 否（无统一错误模型） |
| 群成员 `pages/chat/members.tsx` | `loading` `:154` | 成员空列表（本地 data） | `error` `:155,163` | 有（load 重拉 `:160-168`）；加成员错误内联 `:189-194` | 页面本地 state + 裸 `client.call`（`:158`）+ WinBridgeApi（`:187`） | 否（D-02） |
| 群设置 `pages/chat/group-settings.tsx` | `settingsLoading` `:69,625` | 不适用 | `settingsError` `:70,632-634`（仅文案，**未确认重试按钮**：渲染段 `:625-640` 未见 onRetry，标"未验证"） | 未验证（未见重试入口） | 页面本地 state + WinBridgeApi（`:93,145,167,182,203`） | 否 |
| 转发选择器 `pages/chat/forward-picker.tsx` | 加载会话（注释 `:42` 错误写入 conv.error） | 列表空态（复用会话列表） | 错误走 conv.error（`:42` 注释） | 失败不关闭、保留选择供重试（`:67` 注释） | service store | 部分 |
| 通讯录列表 `pages/contacts/contacts-real.tsx`（RealContactsListBody） | 骨架 `:359` | 空态 `:373-377` | 错误 `:361-372`（含重试按钮） | 有 `:365-370` | service store（`useContact`） | 部分 |
| 好友请求面板 `contacts-real.tsx`（RequestsPanel） | loading `:151` | 空态 `:156-158` | 错误 `:159-161` | 有（重试） | service store | 部分 |
| 联系人详情 `contacts-real.tsx`（RealContactsDetail） | 详情骨架 `:519`；profile/groups 各自 loading `:457-466` | 无 | profile 错误 `:688-695`（**无重试按钮**）；共同群错误 `:729-737`（有重试） | 共同群有 `:734`；profile 无 | service store + 本地 profile/groups state | 否（同页重试不一致） |
| 收藏列表 `pages/favorites/favorites-real.tsx`（useFavoriteList） | loading `:62-112`（phase） | 空态（分类空） | error（ServiceError） | 有 reload | **页面本地 VM + 裸 client**（D-02） | 否 |
| 收藏详情弹窗 | 详情 loading | 无 | 详情错误 | 有（弹窗内重试，`favorites-real.tsx` 详情段） | 页面本地 state | 否 |
| 发现服务菜单 `pages/discover/menu.tsx` | `loading` `:46` | 空（无服务） | `error` `:47`；`blocked` `:48`（未实现域） | `reloadKey` 重拉 `:49,74` | 页面本地 VM + `discover-api.ts` | 部分（复用 Secondary* 组件） |
| 搜索面板 `pages/discover/search-panel.tsx` | phase=loading（骨架） | 无结果空态 | phase=error（含重试） | 有（seq 竞态保护） | 页面本地 VM + `search-api.ts:50` | 部分（本域三态较规范） |
| 朋友圈流 `pages/moments/moments-real.tsx`（useMoments 定义于 `:49`） | 首屏/分页 loading | 空态（无动态） | error（feed 错误 + 重试） | 有 reload/loadMore | **页面本地 VM + 裸 client**（D-02） | 否 |
| 朋友圈通知中心 `pages/moments/moments-notifications.tsx` | phase=loading `:34` | 空态 | phase=error/notimpl `:34-40` | 有（全部已读带 seq） | 页面本地 VM + `moments-api.ts` | 部分（复用 Secondary*） |
| 设置-偏好 `pages/settings/use-preferences.ts` | 挂载加载（`useSettings` 快照） | 不适用 | 错误由 `useSettings().error` 暴露（`:3` 注释） | `reload` `:25` | service store | 部分 |
| 设置-存储 `settings-real.tsx`（StorageSection） | `loading` `:429-437` | 不适用 | `error` `:430-437` | 有重试 | 本地 state + WinBridgeApi `:439-440` | 否（D-01） |
| 设置-自启 `AutostartSection` | 无 loading（`status=null` 时 Switch disabled，`:510-525`） | 不适用 | 失败仅 `UnavailableNote`（`:540-541`），**无重试按钮** | 无 | WinBridgeApi `:517-527` | 否 |
| 设置-通知测试 `NotifyTestButton` | busy | 不适用 | 失败 toast/内联 | 无 | WinBridgeApi `:637` | 否 |
| 登录-扫码 `pages/login/real-login.tsx` + `use-qr-login.ts` | boot loading（`:257-261`）；QR 轮询 waiting | 不适用 | boot error（`:250-253`，可重试）；QR error 内联 | boot 重试；QR 取消/重开 | service auth + 本地 qr 控制器 | 部分（状态机完整） |
| 锁屏 `pages/login/lock-screen.tsx` | 解锁 busy | 不适用 | 密码错误内联 | 有（重试输入） | service `auth.unlock` | 部分 |
| 悬浮窗 `pages/overlays.tsx`（FloatingWindowReal） | loading `:467-472` | 空态 | error | 有重试 | service conversation store | 部分 |
| 通知浮层 `NotificationLayer`（overlays.tsx） | 无（真实态直接占位） | "未接入"占位 | 无 | 无 | 无数据源（D-27） | 否 |
| 小程序 `pages/miniapps.tsx`（RealMiniapps） | loading `:124-150` | 空态 | error | 有重试 | 页面本地 VM + `discover-api.ts:59` | 部分 |
| 文章 `pages/articles.tsx` | 无请求 | 不适用 | 真实分支 `:17` 起为占位列表（无数据请求）；列表头 Search 无行为（`:25`，D-14） | 无 | 无（诚实阻塞） | 否（但"未实现"显式占位模式可参考） |

**总体判断**：没有统一三态模型（D-20）；`conversation-list`、`messages`、`contacts`、`search-panel`、`moments-notifications` 各自实现了 loading/empty/error/retry，但组件、文案、重试语义、错误码展示均不一致；收藏/朋友圈/发现/小程序为页面本地 VM（D-02）；设置域多个平台子组件直接走 WinBridgeApi 且重试缺失（自启/通知测试）。

---

## 4. 契约三方对齐表（core-contract.ts × app-service.ts × Rust）

### 4.1 规模与比对方法

- `src/shell/core-contract.ts` 的 `ACTIONS` 共 **151 个键**（脚本正则计数，`core-contract.ts:191-385`）。
- `win/service/app-service.ts`：`DesktopAppService`（`:452-1440`，五域）+ `WinBridgeApi`（`:1617-1765`，群/平台/存储/app 追加）；业务 action 经 `CoreClient.call`（`core-client.ts:83-106`）。
- Rust 侧：总路由 `ui/src-tauri/src/core_bridge/dispatch.inc:90-140`（按 `(head,family)` 前缀分发到子 router）；能力目录 `support_state.inc` 的 `IMPLEMENTED_ACTIONS`（约 `:717-1160`）与 `STUBBED_ACTIONS`（`:1179-1186`）；子 router 实现于 `domains/*.inc` 与 `platform.inc`。
- 脚本集合比对（只读，脚本在 agent 工作区，未写入审计树）结论：**ACTIONS 的 151 个值全部能在 Rust `IMPLEMENTED∪STUBBED` 目录中找到（无目录级缺项）**；`dispatch.inc` 内 match 臂均能在 ACTIONS 找到对应（子 router `domains/*.inc` 的臂未逐文件纳入脚本，**子 router 臂级漂移未验证**，但 `ui/src-tauri/tests/catalog_drift.rs` 存在且 Rust 侧有漂移测试）。

### 4.2 全部不一致项（重点）

| action 名 | core-contract.ts | app-service.ts | Rust 侧 | 判定 |
|---|---|---|---|---|
| `identity.qr_login.poll` | **缺失**（`:199-201` 仅 create/cancel/switch_account） | 裸常量 `app-service.ts:28`、调用 `:674`；`use-qr-login.ts` 亦用字面量 | 已注册 `domains/identity.inc:714`；`support_state.inc:1045`（IMPLEMENTED） | **幽灵 action（前端契约缺项）**，D-04 |
| `notification.list` | **缺失**（内容段 `:296-307` 无） | 未在 app-service 封装；`moments-notifications.tsx` 经 `moments-api.ts` 裸调 | `domains/content.inc:168`；`support_state.inc:1103` | **幽灵 action**，D-04/D-27 |
| `notification.read` | **缺失** | 同上（markNotificationsRead） | `domains/content.inc:168`；`support_state.inc:1104` | **幽灵 action**，D-04 |
| `app.update.check` | 有（`core-contract.ts` 应用段，约 `:380`） | 封装 `WinBridgeApi.appUpdateCheck`（`app-service.ts:1739`），**生产零调用** | **STUBBED** `support_state.inc:1185` | 前端封装了桩 action（D-05）；死封装（D-18 同类） |
| `relations.group.qr.get` | 有（`core-contract.ts:247`） | 封装 `WinBridgeApi.groupQrGet`（`app-service.ts:1689`），生产调用扫描未见 | **STUBBED** `support_state.inc:1182` | 前端封装桩 action（D-05） |
| `wallet.redpacket.list` | 有（`core-contract.ts:258`） | 无封装、win/ 无引用 | **STUBBED** `support_state.inc:1180` | 契约保留但三方中仅契约+Rust 桩；属旧域遗留（见 4.3） |
| `favorite.one` | 有 `core-contract.ts:303` | **未走常量**：`favorites-api.ts:110` 裸字面量 `"favorite.one"`（另有 `:122,132,139,150` 的 favorite.* 裸调） | 路由 `dispatch.inc:107`（favorite→content_router）；IMPLEMENTED 目录 | 三方都存在，但页面绕过契约常量（D-02/D-03） |
| `search.query` | 有 `core-contract.ts:370`（`searchQuery`） | 未在 app-service 封装；`discover/search-api.ts:50` 裸字面量 | 路由 `dispatch.inc:116`（search→search_router） | 同上，常量未被页面使用 |
| `discover.services` / `mini.list` | 有 `core-contract.ts:318,329` | 未封装；`discover-api.ts:41,59` 裸字面量 | `dispatch.inc:111-112`（discover/mini router） | 同上 |
| `media.upload.begin/part/complete` | 有 `core-contract.ts:220-222` | 未在 app-service 封装；`chat/media-api.ts:49,70,80` 裸调 | media_router（`dispatch.inc:100`） | 同上（上传域在页面层） |
| `moment.feed/like/comment/media_url` 等 | 有 `core-contract.ts:296-307` | 未在 app-service 封装；`moments-api.ts:149,169,243,248,256,264,278,296` 裸调 | content_router（`dispatch.inc:106`） | 同上 |
| `platform.autostart.get/set`、`platform.notification.show` | 有 `core-contract.ts:349-351` | `WinBridgeApi` 封装（autostartGet `app-service.ts:1745`、notificationShow `:1757`）；UI 直连 `settings-real.tsx:518,527,637` | 路由 `dispatch.inc:122`（platform→platform_router，实现 `core_bridge/platform.inc`）；IMPLEMENTED（`support_state.inc:843-845` 附近） | 三方一致，但页面绕过 service 直连 WinBridgeApi（D-01） |
| `storage.status/location/cache.clear` | 有 `core-contract.ts:376-378` | `WinBridgeApi` 封装（storageStatus `app-service.ts:1714`、storageLocation `:1718`）；UI 直连 `settings-real.tsx:440,458` | 路由 `dispatch.inc:119`（storage→settings_router） | 同上（D-01） |
| `app.info` | 有 `core-contract.ts:383` | 封装 `app-service.ts:1734`，**生产零调用** | 路由 `dispatch.inc:121`（app→info_router） | 死封装；UI 用 env 版本（D-18） |
| `platform.window.minimize/toggle_maximize/close/fullscreen` | 有 `core-contract.ts:343-346` | **未走 core action**：窗口控制实际走 Tauri 命令 `win_control`（`bridge.ts:32-43`、`shell.tsx:52-63`） | `win_control` 是 Tauri command（非 core_dispatch）；`dispatch.inc` 不涉及 | 契约 action 与实际传输双通道：契约声明了 platform.window.* 但 UI 用 raw IPC（D-11/D-24），需主控确认 Rust 是否实现这些 core action（**未验证**：未在 `platform.inc` 逐臂核对） |

### 4.3 契约覆盖与死常量（桌面 scope）

- 脚本统计：`ACTIONS` 中约 **90 个键在 `win/` 生产代码中无 `ACTIONS.<key>` 引用**（完整清单见审计脚本输出，含 call/video/live/wallet/discover/mini/file/backup/platform-secrets 等旧域）。其中一部分以**裸字符串**被页面使用（favorite.*、search.query、discover.*、mini.*、media.upload.*、moment.*，见 4.2），其余（call/video/live/wallet 大部分、backup、file、platform.secrets/shortcuts/tray/clipboard、syncRange、register、relationTag、report、sticker 等）在桌面 UI 既无常量引用也无裸调用，属旧 UI 退役后保留的跨端契约目录。
- 判定：**契约目录是跨端共享真值（含移动端/服务端对齐用途），不能简单按 win/ 引用删除**；但桌面侧应在文档/类型上标注"桌面未接入"，且页面裸字面量必须改为常量引用（D-02/D-03）。
- Rust 侧漂移防护已存在：`ui/src-tauri/tests/catalog_drift.rs`（任务基线列出）与 `dispatch.inc:10-14` 注释明确"总入口不列举 action，名单唯一来源是各 `*_router` match 臂"。**前端无对等的 ACTIONS↔Rust 漂移测试**；`src/shell/core-contract.ts:250,262` 注释引用的 `apps/desktop-web/scripts/check-core-transport.mjs` 实测不存在（D-23）。

### 4.4 三方一致的主链路（抽样，均有代码）

- 鉴权：`identity.session.restore/login/logout`、`security.lock/unlock`、`identity.qr_login.create/cancel/switch_account`（`core-contract.ts:192-201`；`app-service.ts:604-739`；Rust `dispatch.inc:95-98`）。
- 会话/消息：`messaging.conversations.list`、`messages.page`、`send/retry/recall/forward/read`、`conversation.pin/mute/read_all/ensure`、`draft.get/save/clear`（`core-contract.ts:205-218`；`app-service.ts:741-1066`；Rust `dispatch.inc:99`）。
- 联系人/群：`relations.list/requests.*/block/note/tag/star/profile/common_groups/group.members/kick/settings.*/member.add/remove/announcement.*/remark/qr`（`core-contract.ts:225-247`；`app-service.ts:1068-1238` 与 `WinBridgeApi:1634-1700`；Rust `dispatch.inc:101`）。
- 设置/服务器：`preferences.get/set`、`app.server.config.get/set`、`app.connection.*`（`core-contract.ts:366-370,379-382`；`app-service.ts:1240-1294`；Rust `dispatch.inc:117-121`）。

---

## 5. demo / fixture 残留清单

| 位置 | 内容 | 是否仅在演示开关下 | 是否污染真实路径 |
|---|---|---|---|
| `win/demo.ts:1-40` | `isDemoMode()`：`?demo=1` query 或 localStorage `wxlike_demo=1`；`demo=` 开关唯一判定 | 是（开关本身） | 否（运行时门控），但开关可被任意 URL 开启 |
| `win/data.ts:1-153` | 演示 fixture：CHATS/GROUP_MSGS/SELF_MSGS/GROUP_INFO/GROUP_MEMBERS/CONTACTS 等 | 运行时多数在 `isDemoMode()` 分支使用，但**静态 import 进生产包** | 静态打包残留（包体）；运行时污染见下两行 |
| `win/macos/context-menu.tsx:15-16,48,73-91` | 真实 macOS 右键菜单直接用 `CHATS`/`CONTACT_GROUPS_LOCAL` 做 DOM 下标→id 映射 | **否**：菜单在 `isMac` 真实态安装（`:141`），无 demo 门控 | **是，P1**（D-09）：真实右键跳转 fixture id、假 toast |
| `win/macos/integration.tsx:19,79-81` | `CHATS` 仅用于演示 Dock 角标求和函数 `demoDockBadge`（注释 `:79` 明确"仅 ?demo=1 截图基线"） | 是（函数仅 demo 调用，需确认调用点；本次未逐行追调用链，标"基本确认"） | 否（运行时），静态 import 残留 |
| `win/shell.tsx:7,72-92` | `CHATS` 用于 demo `ChatRows`；真实态 Rail 徽标已接 `conv.unreadTotal`（`:92`） | 是（demo 分支） | 否（运行时）；但 `:74` RAIL 静态 `badge:2` 仅 demo 覆盖，真实态 chats 取 store、其余项无 badge（`:92`） |
| `win/pages/chat.tsx:4,47,121-122,207-215` | GROUP_MSGS/SELF_MSGS/GROUP_INFO + `extra` 演示发送死代码 | 是（`baseMsgs = demo ? ... : undefined`，`:122`） | 运行时否；死代码 D-13 |
| `win/pages/chat/members.tsx:4,33,64,76,85,90` | GROUP_INFO/GROUP_MEMBERS 被文件前部演示组件渲染 | 是（演示组件；真实面板走 `:158` 裸 client + `:187` WinBridgeApi） | 运行时否，静态残留 |
| `win/pages/contacts/contacts-data.ts:2` | `CONTACT_GROUPS_LOCAL`/`CONTACT_INDEX_LETTERS` 等演示数据 | 演示视图 `contacts-view.tsx` 使用；但被 `macos/context-menu.tsx:16` 真实路径引用 | **是（经 D-09）** |
| `win/pages/overlays.tsx:4,201-364` | `CHATS` + `FloatingWindowDemo` 整段演示悬浮窗 | 是（`:197-198` `if(!isDemoMode()) return <FloatingWindowReal/>`） | 否（运行时），双份 JSX 维护债 D-12 |
| `win/pages/login.tsx:1-389` | 演示登录/扫码/手机确认 fixture 组件（FakeQr/PhoneStatusBar 等约 330 行） | 是（`:389` 附近 `isDemoMode()` 门控；真实态 `RealLoginContent`） | 否（运行时），静态打包 |
| `win/pages/settings.tsx:72-390` | GeneralPaneDemo(`:72`)/AccountPaneDemo(`:271`)/PluginsPaneDemo(`:338`)/AboutPaneDemo(`:368`) 等成对演示组件 | 是（`:393-408` 按 demo 切换） | 否（运行时），双轨 D-12；注意 `AboutPaneDemo` 硬编码 v0.3.0（`settings.tsx:376` 附近）仅 demo |
| `win/pages/favorites/favorites-view.tsx`、`contacts/contacts-view.tsx` | 演示收藏/通讯录视图（CONTACT_ENTRIES 等） | 是（`favorites.tsx:26-37`、`contacts.tsx:26-37,49-55` 按 demo 切换） | 否（运行时）；但 `contacts.tsx:39` 的 `ContactsIndexBar` 在真实态也渲染（其跳转依赖 `contacts-real.tsx:380` 的 `contacts-group-${letter}` 锚点，真实态可用；demo 视图锚点缺失时点击无反应，P3） |
| `win/pages/discover/fixtures.ts:1-200` | `DISCOVER_ENTRIES`/`MINI_RECENT/MINE/GAMES/GOV`/`ARTICLE_SOURCES/ARTICLES` 演示数据（200 行） | 是（仅 miniapps/articles 的 demo 分支引用） | 否（运行时），静态 import 进生产包 |
| `win/pages/miniapps.tsx:6,62`、`win/pages/articles.tsx:4,17,129` | 演示组件与 fixture 渲染（MINI_*、ARTICLES） | 是（`if (!isDemoMode()) return <Real/>` 门控，miniapps `:62`、articles `:17,129`） | 否（运行时），双轨 JSX 维护债 D-12 |
| `win/pages/discover/menu.tsx`、`search-panel.tsx` | 无 fixture 依赖，真实态走 `discover-api/search-api`；`secondary-ui.tsx` 为通用三态 | 不适用 | 否（真实路径） |
| `win/pages/moments/moments-real.tsx` | 无 demo fixture 分支（真实实现 + 本地 VM） | 不适用 | 否 |
| `win/service/app-service.ts:24-27` | 注释说明 `identity.qr_login.poll` 未入 ACTIONS 的历史原因（"shell 只读，本轮不改"） | 不适用 | 契约债 D-04 |
| 测试文件 20 个（4,111 行） | `*.test.*` 内 fakeCore/fixture | 仅测试 | 不进生产包（vitest 排除，**未运行测试验证**） |

**残留结论**：运行时真正污染真实路径的只有 **D-09（macOS 右键菜单 fixture 下标映射 + 假 toast）** 与 **D-14（真实组件内无条件假红点/死搜索/硬编码头像）**；其余 fixture 均在 `isDemoMode()` 分支后，但因静态 import 全部进入生产 bundle，且 demo/real 双份 JSX 造成维护债（D-12）。`?demo=1` 可被任意 URL 开启，演示开关本身无鉴权（桌面本地工具，风险低，但需知晓）。

---

## 6. 平台交互收敛评估（macos/ vs windows/）

### 6.1 量化对比

| 维度 | `win/macos/` | `win/windows/` |
|---|---|---|
| 目录是否存在 | 是（`find` 实测 9 个文件 + css） | **否（全仓 `find -type d -name windows` 零结果）** |
| 生产 TS/TSX 行数 | 955 行（context-menu 295、integration 210、MacSheet 149、host 100、dnd 49、swipe 72、toast 25、sheet-keys 55） | 0 |
| 样式 | `macos.css` 316 行 | 0（Windows 样式在 `win.css` 主体，`win.css:1` 注释 "Windows v5"） |
| 测试 | `integration.test.tsx` 162 行 | 0 |
| 同名文件 | —— | **0 个同名文件可比对** |

Windows 平台差异实际散落在：`win/platform.ts:11,24,31,37,45-49`（Platform 类型/判定/`modKey`/`titlebarInset`）、`win/bridge.ts:21-43`（`win_control` 窗口命令，Windows/mac 共用）、`win/shell.tsx:44-66`（`!isMac` 渲染 Windows 风格 pin/min/max/close 按钮组）、`win/win.css:417-453`（`data-wx-platform="macos"` 专属段，Windows 不命中）、`win/pages/settings.tsx`（6 处 isMac 文案/分支）、`win/pages/settings/settings-real.tsx`（4 处）、`win/pages/login/real-login.tsx`（3 处）、`win/pages/chat/composer.tsx`（3 处）、`win/macos/MacSheet.tsx:54,74,115`（仅 mac 渲染 sheet，Windows 走 `ui.tsx` Modal）。

### 6.2 可量化的逻辑重复点

1. **菜单事件双订阅**：`main.tsx:115-135` 与 `macos/integration.tsx:91-95,149-151` 都订阅 `mac:menu`（D-10）；Windows 无原生菜单事件接入（`platform.ts` 无 menu 端口）。
2. **窗口控制双 transport**：`shell.tsx:30` 用 `invokeHost("win_control",{action:"zoom"})`，`:32,52,57,60,63` 用 `winControl()`（`bridge.ts:32-43`）；两者都动态 import 同一 Tauri core（D-11）。
3. **弹窗双实现**：`macos/MacSheet.tsx:37-149`（贴顶 sheet + focus trap + Esc/Return/Tab 循环）与 `win/ui.tsx:244-280`（居中 Modal，无 trap/Esc）；`MacSheet.tsx:1-8` 注释自述"Windows/Web 继续走 ui.tsx 的居中 Modal"。
4. **右键菜单仅 macOS**：`macos/context-menu.tsx:7,141` 自述"Windows/Web 下 installContextMenuDelegation 直接返回，保持浏览器默认行为"；Windows 无对等实现，且 mac 实现本身有 D-09 真实路径污染。
5. **平台能力端口已设计未落地**：`src/shell/platform/port.ts:56-95` 定义了完整 `PlatformPort`（window/notifications/clipboard/files/screenshot/autostart/shortcuts/tray/secrets），但生产代码仅 `tauriBridge()`（`:116-119`）被 `adapters/tauri-core.ts:17,70` 与 `adapters/index.ts:4,27` 使用；**无任何 `PlatformPort` 实现类/适配器**（`web-platform.ts` 仅被死模块 `lib/core-transport.ts` 引用，见 D-23）。

### 6.3 收敛建议：**保留 macos/、合并散落分支、重写 Windows adapter（不是简单合并成一份 if(isMac)）**

- **保留** `win/macos/` 作为 macOS adapter 实现（context-menu/integration/host/MacSheet/dnd/swipe/toast 均为平台专属能力，有测试 `integration.test.tsx`），但其中 `integration.tsx` 的第二 React root（`:205-210`）与菜单路由（D-10）应上移到 shell 控制器。
- **合并**：把 `platform.ts` 的判定/文案、`bridge.ts` 的窗口命令、`shell.tsx` 的 Windows 按钮组、`win.css` 的平台段，统一到 `PlatformPort` 的 `window`/`menu`/`dialog` 端口；`isMac` 散装分支从页面层清除（D-24）。
- **重写/显式声明 Windows**：新增 `win/platform/windows/` adapter 实现 `PlatformPort`（窗口按钮、右键菜单、通知、自启、文件对话框）；若某能力 Windows 暂不支持，端口方法返回 `{ok:false,code:"UNSUPPORTED"}`（接口已定义 `platformFailure/unsupported`，`port.ts:97-106`），UI 据此禁用，而非保留浏览器默认或假 toast。
- **弹窗统一**：将 `MacSheet` 的 focus trap/Esc/焦点还原（`MacSheet.tsx:53-113`）上移为通用 `<Modal>` 能力，mac 仅替换外层容器/动效（与 `MacSheet.tsx:1-8` 注释的设计意图一致）。
- **拖拽区**：`data-tauri-drag-region`（`shell.tsx:37-39`）与 `no-drag`（`win.css:49` 按钮组 `app-region:no-drag`）当前仅标题栏一处；需在 Windows/mac 两 adapter 中统一校验拖拽区与交互控件的 `no-drag` 覆盖（本次静态审计未发现遗漏点，但未运行时验证，标"未验证"）。

---

## 7. 本域目标架构提案

### 7.1 分层与模块边界（目录结构草案）

```
apps/desktop-web/src/
├── win/
│   ├── app/                         # 启动装配（替代 main.tsx 中混杂的 gate/Provider/事件）
│   │   ├── bootstrap.tsx            # 唯一入口：selectCore→createCoreClient→createAppService→Provider
│   │   ├── boot-gate.tsx             # auth.phase=loading 时只渲染 BootScreen（修 D-06）
│   │   └── app-router.tsx            # 路由表 + 顶层 keep-alive/挂载策略（修 D-07）
│   ├── shell/                       # 应用壳（从 win/shell.tsx 拆出）
│   │   ├── app-shell.tsx             # Rail/TitleBar/ListColumn/内容区
│   │   ├── rail.tsx                  # 徽标/红点只绑定 store（修 D-14）
│   │   ├── titlebar.tsx              # 调 WindowPort，不直接 import bridge/platform
│   │   ├── conversation-list.tsx     # 现有 RealChatRows 迁入
│   │   └── conversation-draft.ts   # 删除 DOM 桥（D-08），草稿走 service+props
│   ├── ui/                          # 通用组件（从 win/ui.tsx 拆）
│   │   ├── async-view.tsx            # 统一 AsyncState 渲染（修 D-20）
│   │   ├── error-boundary.tsx
│   │   ├── modal.tsx                 # 含 focus trap/Esc/焦点还原（吸收 MacSheet）
│   │   ├── menu.tsx                  # role=menu/键盘/Esc
│   │   ├── toast.tsx                 # role=status/aria-live
│   │   └── row.tsx                   # role=button + onKeyDown（修 D-21）
│   ├── pages/<domain>/              # 每页 = 视图组件 + VM hook + 本地类型；禁止 import client
│   │   ├── chat/  contacts/  favorites/  discover/  moments/
│   │   ├── settings/  login/  overlays/  miniapps/  articles/
│   │   └── <domain>-view-model.ts   # useXxxViewModel：只调 service 域接口
│   ├── service/
│   │   ├── index.ts                  # 唯一 barrel：useDesktopAppService + 类型；不导出 raw client
│   │   ├── app-service.ts            # 仅组合各域（拆 D-26）
│   │   ├── domains/
│   │   │   ├── auth.ts  conversation.ts  message.ts  contact.ts
│   │   │   ├── settings.ts  group.ts  platform.ts  storage.ts
│   │   │   └── favorite.ts  moment.ts  discover.ts  search.ts  media.ts
│   │   ├── core-client.ts  cursor.ts  errors.ts  react.tsx  singleton.ts
│   ├── platform/                     # 平台适配层（修 D-11/D-24）
│   │   ├── port.ts                   # 复用 src/shell/platform/port.ts 的 PlatformPort
│   │   ├── macos/  windows/  web/    # 三 adapter；macos/ 现有代码迁入
│   │   ├── menu-controller.ts        # 唯一 mac:menu/快捷键分发（修 D-10）
│   │   └── window-port.ts            # win_control 收敛（resize/show/restore/zoom/pin/...）
│   ├── theme/  (theme.tsx + tokens.css + breakpoints.ts)
│   └── demo/                        # fixture 与 demo 入口独立（修 D-12），不与生产组件同文件
└── shell/                           # 跨端保留层（契约/传输/游标）
    ├── core-contract.ts             # ACTIONS 唯一真值（补 D-04），ActionId 收紧（D-03）
    ├── adapters/                    # selectCore/tauri-core/fixture/unavailable/wasm
    └── cursor-store.ts
```

边界规则（建议写入 `docs/architecture/` 与 lint）：

1. `pages/**` 只允许 import `win/service`（`useDesktopAppService`/VM hook）与 `win/ui`、`win/platform`（仅平台能力 hook）；**禁止** import `service/singleton`、`service/core-client`、`win/bridge`、`win/platform` 的 `invokeHost` 裸函数（D-01/D-02/D-11）。
2. `service/domains/**` 是唯一允许调用 `CoreClient.call` 的层；`WinBridgeApi` 取消独立类，方法并入域（D-01）。
3. `platform/**` 是唯一允许 `invoke("win_control", ...)`/`invokeHost`/`onHostEvent` 的层；页面与 shell 只依赖 `PlatformPort` 接口（D-11/D-24）。
4. `shell/core-contract.ts` 是 action 名唯一真值；任何裸字符串 action 字面量在 CI 判红（D-03/D-04）。
5. `demo/` 不得被 `pages/**` 生产组件静态 import；fixture 经 `CoreHandle` fake 注入（`core-client.ts:54-58` 已支持）。

### 7.2 状态管理与页面生命周期规范

- **全局态**（auth/conversation/message/contact/settings/favorite/moment/discover）：全部在 `DesktopAppService` 域 store，形状统一为 `{ items/byId, status, error, loaded, cursor? }`；store 用现有 `Store` 基类（`app-service.ts:218-255` 已有 snapshot/subscribe/set 模式）。
- **页面本地态**（表单、弹窗开关、分页游标、选中项）：留在页面 VM hook，禁止直接发 action；VM 只调 service。
- **路由态**：tab/筛选/选中 id 优先入 hash query（settings tab 修 D-15）；切页不销毁 service store。
- **生命周期**：
  1. 挂载：若 store 已有缓存 → 立即渲染缓存（stale-while-revalidate），后台 `reload`；无缓存才骨架屏（修 D-07/D-19）。
  2. 切会话/切 Tab：请求带 `generation`/`convId` guard（参考 `pages/login/use-qr-login.ts` 的 seq 与 `messages.tsx:257-266`），过期回包丢弃（修 D-08/D-19）。
  3. 卸载：只清本地定时器/订阅/事件监听；不销毁全局 store；草稿保存走 service（`app-service.ts:853`）而非 DOM 桥（D-08）。
  4. 切 Top Tab：列表列与内容区采用 keep-alive 或 VM 模块级缓存，避免 `main.tsx:184-210` 的无条件 unmount/remount（D-07）。
- **冷启动**：`boot-gate` 在 `auth.phase==="loading"` 时不挂 Shell（D-06）；`restore` 唯一入口在 bootstrap，登录页不重复调用。

### 7.3 service / VM 层形状（关键接口签名草案）

```ts
// win/service/domains/types.ts
export type AsyncStatus = "idle" | "loading" | "success" | "error" | "empty";

export interface DomainState<T> {
  status: AsyncStatus;
  items: T[];
  byId?: Record<string, T>;
  error: ServiceError | null;
  loaded: boolean;
  cursor?: string | null;
}

export interface DomainStore<T> {
  snapshot(): DomainState<T>;
  subscribe(listener: () => void): () => void;
  reload(): Promise<void>;
}

// 页面 VM 统一返回形状（修 D-20）
export interface PageViewModel<T> {
  status: AsyncStatus;
  items: T[];
  error: ServiceError | null;
  reload(): Promise<void>;
  loadMore?(): Promise<void>;
  retry(): Promise<void>;
}

// 会话域（合并现有 conversationStore + WinBridgeApi 群能力之外的部分）
export interface ConversationService {
  list(filter?: ConversationFilter, query?: string): Promise<Conversation[]>;
  select(id: string | null): void;
  setFilter(f: ConversationFilter): void;
  setQuery(q: string): void;
  setPinned(id: string, value: boolean): Promise<void>;
  setMuted(id: string, value: boolean): Promise<void>;
  readAll(): Promise<void>;
  getDraft(convId: string): Promise<string>;
  saveDraft(convId: string, text: string): Promise<void>;
  clearDraft(convId: string): Promise<void>;
  ensure(peerUserId: string): Promise<Conversation>;
}

// 消息域：状态按 convId 分桶（修 D-19）
export interface MessageService {
  page(convId: string, before?: string | number | null): Promise<ChatMessage[]>;
  send(convId: string, body: MessageBody, opts?: { clientMsgId?: string; idempotencyKey?: string }): Promise<ChatMessage>;
  retrySend(convId: string, clientMsgId: string): Promise<ChatMessage>;
  retryServer(msgId: string): Promise<void>;
  recall(convId: string, msgId: string): Promise<void>;
  forward(fromConvId: string, msgIds: string[], targetConvIds: string[]): Promise<number>;
  markRead(convId: string): Promise<void>;
  statusFor(convId: string): { loading: boolean; error: ServiceError | null; hasMore: boolean; nextCursor: string | null };
}

// 平台域：WinBridgeApi 的 platform/storage/app 方法并入（修 D-01/D-05）
export interface PlatformService {
  storageStatus(): Promise<WinStorageStatus>;
  storageLocation(): Promise<WinStorageLocation>;
  clearCache(): Promise<{ cleared: number }>;
  appInfo(): Promise<WinAppInfo>;
  autostartGet(): Promise<WinAutostartStatus>;
  autostartSet(enabled: boolean): Promise<{ enabled: boolean }>;
  notifyTest(title: string, body: string): Promise<{ shown: boolean }>;
}

// 群域（原 WinBridgeApi.group* 并入）
export interface GroupService {
  members(groupId: string): Promise<GroupMembersReply>;
  memberAdd(groupId: string, userIds: string[]): Promise<{ added: number }>;
  memberRemove(groupId: string, userId: string): Promise<{ removed: string }>;
  settingsGet(groupId: string): Promise<WinGroupSettings>;
  settingsSet(groupId: string, patch: WinGroupSettingsPatch): Promise<WinGroupSettings>;
  announcementGet/Set(...): Promise<unknown>;
  remarkSet(...): Promise<unknown>;
}

// 页面 VM 示例（收藏，替代 favorites-api.ts 裸 client）
export function useFavoriteViewModel(): PageViewModel<FavoriteItem> & {
  openDetail(id: string): void;
  detail: { status: AsyncStatus; item: FavoriteItem | null; error: ServiceError | null };
};
```

约束：service 方法只抛 `ServiceError`（`errors.ts` 已存在），不返回 `null` 冒充成功（`core-client.ts:9-10,104-105` 已立规）；写操作幂等键由域层用 `stableIdempotencyKey` 生成（`app-service.ts` 现有模式）。

### 7.4 错误与空态统一模型

```ts
// win/ui/async-view.tsx（草案）
export interface AsyncViewProps<T> {
  status: AsyncStatus;
  data?: T;
  error?: ServiceError | null;
  loading?: ReactNode;          // 默认骨架
  empty?: ReactNode;            // 默认 EmptyState + 可选 action
  errorView?: (e: ServiceError, retry: () => void) => ReactNode;
  onRetry?: () => void;
  children: (data: T) => ReactNode;
}
// 规则：
// 1. status==="loading" 且无 data → 骨架；有 data → 渲染 children + 顶部刷新条（不闪空）。
// 2. status==="empty" → 统一空态（图标+文案+主操作），禁止各页自写 if(!items.length)。
// 3. status==="error" → ErrorState（用户文案由 ServiceError.code 映射，不直显 code，修 D-20）。
// 4. 路由级 <ErrorBoundary> 兜底渲染 + 上报；catch 必须落 error 状态或显式降级注释。
```

- 重试：统一 `retry()` 语义（重新执行当前 VM 的 reload，带 generation guard）；分页重试与首屏重试分离（参考 `messages.tsx` 的 `loadOlder` 与首屏 `:442`）。
- 错误码映射：`ServiceError.code`（`errors.ts`）→ 用户可读文案/是否可重试；`NOT_IMPLEMENTED`/`UNSUPPORTED` 渲染禁用态（参考 `settings-real.tsx:596` 的 `UnavailableButton`，但理由必须真实，修 D-16）。
- 空态：区分"无数据"（可引导新建/搜索）与"未实现/无权限"（禁用说明），禁止用空列表掩盖错误（`conversation-list.tsx:164-165` 注释已确立"不吞成空列表"原则，应推广）。

### 7.5 平台适配层

- 复用 `src/shell/platform/port.ts:56-95` 的 `PlatformPort`（已含 window/notifications/files/autostart/shortcuts/tray/secrets），补 `menu`（原生菜单事件订阅/动作分发）与 `dragDrop`（现有 `macos/host.ts:63-69`）端口。
- 三 adapter：`platform/macos/`（迁入现有 `win/macos/*`，保留 `integration.test.tsx`）、`platform/windows/`（新增，实现窗口按钮/通知/自启/文件；不支持项返回 `UNSUPPORTED`）、`platform/web/`（浏览器降级，`platform.ts` 现有 `isHost=false` 分支）。
- 唯一菜单控制器：合并 `main.tsx:115-135` 与 `macos/integration.tsx:91-95,149-151`（D-10）；`wx:new-chat` 死事件删除或接入会话列表。
- 唯一窗口端口：`bridge.ts` 的 `winControl/winResize/winShow/winRestoreStartup/winState` 迁入 `WindowPort`（D-11）；`shell.tsx:30-63` 只调端口。
- 弹窗：`MacSheet` 能力上移通用 `Modal`（focus trap/Esc/焦点还原，D-21），平台差异仅容器样式。
- 拖拽区：shell 统一 `data-tauri-drag-region` 与 `no-drag` 覆盖规则，adapter 负责平台标记（`win.css:41,49,431-432` 现有基础）。

### 7.6 测试策略

1. **契约漂移测试（前端）**：新增 `win/service/contract-drift.test.ts`（或 scripts），断言 `ACTIONS` 值集合 ⊇ 页面裸字面量、`ActionId` 收紧后无裸字符串（D-03/D-04）；与 Rust `ui/src-tauri/tests/catalog_drift.rs` 对齐三方（ACTIONS ↔ dispatch 臂 ↔ support_state IMPLEMENTED/STUBBED）。
2. **service 域单测**：沿用 20 个现有 `*.test.*`（4,111 行）与 `createCoreClient({core:fakeCore})` 注入（`core-client.ts:54-58`）；覆盖幂等键、失败不返回 null、generation guard、并发切会话（D-19）。
3. **页面 VM 三态测试**：每个 VM 覆盖 loading/empty/error/retry/竞态（参考 `search-panel.tsx` 的 seq 保护与 `use-qr-login.ts`）；断言切 Tab 重挂不重复首屏请求（D-07）。
4. **生命周期回归**：切会话草稿不串号（D-08，用 fake timer + 延迟 getDraft 复现）；冷启动 restore 仅一次（D-06）；设置页 preferences/serverConfig 各仅一次（D-15）。
5. **平台 adapter 测试**：macos 菜单事件单订阅（D-10）、右键菜单行 id 来自 data 属性而非 fixture 下标（D-09）、Windows adapter 不支持项返回 UNSUPPORTED（D-24）。
6. **a11y 测试**：通用 Modal/Menu/Row/Toast 的 role/键盘/focus trap（D-21）；MacSheet 已有手动实现，补组件测试。
7. **质量闸门**：`app-service.ts` 拆分后复跑行数/函数长度闸门（D-26）；确认不是"拆文件过关"；demo 静态 import 检查（`pages/**` 不得 import `win/data.ts`，D-12/第 5 节）。

---

## 8. 跨域接口事实（供主控合并 / Rust / 服务端 / CI）

> 本节只列会影响 Rust、服务端、CI 与合并决策的接口级事实；均带代码证据。服务端 `server/src/**` 不在本域只读审计范围内，相关条目明确标"未验证"。

1. **Rust 总路由是前缀分发，不是 action 全量 match**：`ui/src-tauri/src/core_bridge/dispatch.inc:90-140` 的 `route_for` 按 `(head,family)` 选子 router；关键前缀：`identity.qr_login`→qr_router（`:95`）、`messaging`→messaging_router（`:99`）、`relations`→relations_router（`:101`）、`moment/favorite/report/sticker`→content_router（`:106-109`）、`discover`→discover_router（`:111`）、`mini`→mini_router（`:112`）、`search.query`→旧 search_router（`:116`，`search.content/trends` 走 g05，`:114-115`）、`preferences/secrets/storage/backup`→settings_router（`:117-120`）、`app`→info_router（`:121`）、`platform`→platform_router（`:122`，实现 `core_bridge/platform.inc`）、`notification`→g05_content_router（`:134`）、`note`→g05_favorites_router（`:135`）。未命中前缀返回 `unrouted`（`dispatch.inc:144-149`，`BridgeError::NotImpl`）。
2. **锁定策略在 Rust 总入口统一执行**：`dispatch.inc:21-34` 先查 `lock_policy`（Allow/Deny/Locked），策略由 `contracts/lock-policy.json` 编译期 codegen（`dispatch.inc:51-60`）；前端 `src/shell/lock-policy.ts` 仅测试消费（D-23），桌面 UI 锁定态走 `security.lock/unlock`（`core-contract.ts:196-197`）与 `auth.locked`（`main.tsx` LockScreen 覆盖）。
3. **前端裸调用但 Rust 已实现的 action（契约缺项，合并时注意补 ACTIONS）**：`identity.qr_login.poll`（`domains/identity.inc:714`，IMPLEMENTED `support_state.inc:1045`）；`notification.list`/`notification.read`（`domains/content.inc:168`，`support_state.inc:1103-1104`）。
4. **前端已封装但 Rust 为 STUBBED 的 action**：`app.update.check`（`support_state.inc:1185`，前端 `app-service.ts:1734` 零调用）、`relations.group.qr.get`（`:1182`，前端 `app-service.ts:1706` 附近）、`wallet.redpacket.list`（`:1180`，前端无封装）。前端调用 STUBBED 会收到 NOT_IMPLEMENTED（`dispatch.inc` 子 router 行为，**具体错误码未逐臂验证**）。
5. **窗口控制是 Tauri command 而非 core_dispatch action**：`win_control`（`win/bridge.ts:41`，action 集 `pin/minimize/maximize/close/fullscreen/center/resize/show/restore/zoom`，见 `bridge.ts:21-30` 与 `shell.tsx:30` 的 `zoom`）、`win_state`（`bridge.ts:45-47`）；resize 回包结构 `WinResizeResult`（`bridge.ts:50-62`）与 Rust `win_size::apply_resize` 对齐（`bridge.ts:49` 注释）。0.4.3 两档化新增 `winResize/winShow/winRestoreStartup`（`bridge.ts:65-78`），调用顺序约束"先 resize 再 show"（`bridge.ts:69` 注释）。**Rust 侧 `win_control`/`win_size` 实现本次未读，行为细节未验证。**
6. **宿主事件通道**：业务事件 `core://event`（`src/shell/adapters/tauri-core.ts:72`，经 `core_subscribe` 回执 gap/ACK，`:83-86,122-198`）；macOS 菜单 `mac:menu`（`win/macos/host.ts:91-100`，`main.tsx:115` 与 `integration.tsx:93` 双订阅，D-10）；拖拽 `tauri://drag-drop`（`host.ts:63-69`）；通知点击多事件名兼容（`host.ts:76-88`：`notification://click`、`notification://action`、`mac:notification-click`、`plugin:notification|click`）。
7. **前端自定义 DOM 事件契约**：`wx:forward-message`（`pages/chat/messages.tsx:244-251` 监听，`macos/context-menu.tsx` 派发，detail `{convId?,msgId}`）；`wx:new-chat`（`main.tsx:126` 派发，**全仓无监听者**，D-10）；`wx:new-chat`/`wx:focus-search` 在 `main.tsx:123-131` 由 mac 菜单触发，其中 focus-search 有测试引用但生产监听未在本次扫描确认（**未验证**）。
8. **构建/CI 事实**：Vite 单入口 `win.html`（`vite.config.ts:122-123`），`public/index.html` 仅 meta-refresh（`public/index.html:11`）；`VITE_APP_VERSION` 构建期注入（`vite.config.ts:112`）；dev 根路径 302 中间件（`vite.config.ts:57-69`）；Rust 侧漂移测试 `ui/src-tauri/tests/catalog_drift.rs` 存在；前端 `scripts/check-core-transport.mjs` 被 `core-contract.ts:250,262` 注释引用但**文件不存在**（D-23），合并时需确认 CI 是否仍有前端契约校验步骤（**未验证**：未读 `ci/` 与 `package.json` scripts）。
9. **服务端字段事实（未验证项，需主控复核）**：`pages/moments/moments-notifications.tsx:5-8` 注释声称 `notification.list/read` 经 `g05_content_router → POST /api/v1/content/actions/notification.*`，服务端 `crates/features/content/src/notifications.rs` 已装配、游标 `before_seq + unread_count`、"全部已读"需 `up_to_seq` 或 ids；该声明本次未在 `server/src/**` 核对。收藏域 `favorite.*` 经 content_router（`dispatch.inc:107`），`favorites-api.ts:1-6` 注释称 `favorite.update` 桥仅支持 `snapshot_label`，与 `core-contract.ts:304` 的 `favorite.update` 语义需主控与服务端对齐。
10. **0.4.3 窗口两档化落点（[已修复] 确认）**：纯函数 `win/window-size.ts`（440×620 紧凑 / 1180×760 主窗档位判定）、`win/use-auth-window-sync.ts`（登录/已登录冷启动同步，demo 模式 `demoDoneRef` 一次性守卫）、`win/bridge.ts:65-78`（resize/show/restore）、登录/锁屏拖拽条与 `no-drag`（`win.css:41,49`、`shell.tsx:37-39`）。遗留：demo 模式切路由不重算档位（`use-auth-window-sync.ts` demo 分支一次性 guard，P3）。
11. **0.4.2 历史修复在当前代码的确认**：群成员"+"真实添加已接 `relations.group.member.add`（`pages/chat/members.tsx:176-196`，不再是假 toast）；旧 UI 已删、`win.html` 单入口（见 1.1）。`settings-real.tsx` AccountPaneReal 真退出按钮本次**未逐行复核**（任务提示称早已有之，标"未验证"）。
12. **测试规模**：`win/**` 20 个测试文件、4,111 行（`find` 实测）；`macos/integration.test.tsx` 162 行；本次未运行任何测试（只读纪律），测试是否全绿**未验证**。

---

## 附：审计边界与未验证清单

- 未运行 `npm run build`/`vitest`/`cargo`，无运行时证据；所有结论为静态代码证据，行号基于 `9fe3a6d` 工作树。
- 未读 `server/src/**`（服务端字段/路由）、`ui/src-tauri/src/**` 除 `core_bridge/dispatch.inc`、`support_state.inc`、`domains/identity.inc`、`domains/content.inc`、`platform.inc` 片段外的实现；Rust 子 router 臂级漂移、`win_control` 命令实现、`core_capabilities` 实际返回未逐行验证。
- 未读 `ci/`、`package.json` scripts、`vite.config.ts` 全文（仅引用行），CI 闸门实际豁免/阈值未验证（D-26）。
- `pages/chat/group-settings.tsx` 重试按钮、`messages.tsx` 图片 lightbox、`main.tsx` focus-search 生产监听、`settings-real.tsx` 退出按钮为"未验证"项，已在正文标注。
- 审计脚本（契约集合比对）位于 agent 工作区 `extract_contract.py`，未写入审计树；审计树仅新增本文件。
