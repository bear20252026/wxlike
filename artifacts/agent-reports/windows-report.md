# Windows/macOS 桌面壳缺口修复报告（build/prefill-server 工作树）

- 工作根：`/home/user/Doubao/chats/38455306599034882/wt/prefill`（分支 `build/prefill-server`）
- 执行环境：Linux 云主机 `vm`（**无法构建/运行 Windows Tauri 安装包，也无法构建/运行 macOS .app/.dmg**）
- 本轮职责：代码 + 版本 + 自测证据 + 本报告；**未执行任何 git add/commit/push/checkout/reset/stash**（提交由另一代理负责，构建由另一代理跑 CI）。
- 结论先行：
  1. **P0 release blocker（紧凑窗口 Rail 消失）已在 Windows/macOS 共享样式一次修掉**，并补了组件/CSS 契约/手势/真实浏览器布局证据；版本统一升到 **0.6.0**（避开 Android 0.5.2）。
  2. 原 10 项缺口代码与测试均已落地；其中缺口 1 实测 6 passed，其余新增 vitest 因本机 worker 池环境故障**未能在本轮复跑**（详见“验证证据与环境限制”，未伪造通过）。
  3. 扫码/同步域按要求**本轮未动**，单列 `BLOCKED（由扫码/同步代理接管）`。
  4. 所有桌面安装包均为**内部 unsigned 包**，本轮未签名、未公证、未声称公开发布。

> 工作树中存在大量**非本代理**的并行改动（`apps/mobile-android/**`、`crates/**`、`server/**`、`docs/**`、`contracts/**`、`schema/**`、根 `Cargo.lock`、`scripts/qa/**` 等，见 `git status`）。本报告“需提交文件”只认领 `apps/desktop-web/**`、`ui/src-tauri/**`、`artifacts/agent-reports/` 中本轮新增/修改的文件；其余请各属主分别提交，勿混入本报告提交。

---

# RAIL-RELEASE（P0 release blocker，最高优先级）

## 1. 现象与根因（已核实，非视觉小问题）

- 用户截图：紧凑窗（约 440×620，DPR2，截图 1412×1510）进入「全部收藏」时，最左侧竖向主导航 Rail 整条消失，只剩标题 + 空态；宽窗（1550×1518）同页正常。小模式下无法切换聊天/通讯录/收藏/发现 → **导航不可达**。
- 根因（共享样式，Windows/macOS 共用）：`apps/desktop-web/src/win/win.css` 旧 `@media (max-width: 759px)` 段内 `.wx-rail { display: none; }`；同段还把 `.wx-list` 拉满、`data-pane` 单栏切换、`.wx-rightpanel` 隐藏。`≤559px` 段旧写法 `.wx-body{flex-direction:column}` 还会把 Rail 压成顶部横条。
- 组件侧排除：`shell.tsx:257` 为 `{rail !== false && <Rail active={active} />}`，`shell.tsx:113` 始终渲染 `<nav className="wx-rail">`；`main.tsx` 挂载 `AppShell` 时**未传** `rail={false}`（契约脚本断言锁定）。故收藏页不是被 `rail={false}` 主动关闭，**纯 CSS 问题**。

## 2. 改动 file:line（共享 CSS，Windows/macOS 两边共用，不写平台专用补丁）

### 2.1 共享样式 `apps/desktop-web/src/win/win.css`（Windows + macOS 同时生效）

- `win.css:385-387`：段头注释锁死语义——历史 `display:none` 是 P0 根因，**禁止再在紧凑档隐藏 Rail**。
- `win.css:388-414` `@media (max-width: 759px)`（覆盖 560–759 档）：
  - `win.css:391-399` `.wx-rail`：`width:56px; flex:0 0 56px; padding:8px 0 6px; overflow-y:auto; overflow-x:hidden; min-height:0; scrollbar-width:none`；`win.css:400` 隐藏 webkit 滚动条；`win.css:401-403` 头像 36px、项 40px、spacer 弹性。
  - `win.css:405-406` `.wx-list{flex:1 1 0;min-width:0}`、`.wx-content{flex:1 1 0;min-width:0}`，杜绝 flex 子项撑破产生横向滚动。
  - `win.css:407-408` **保留** `data-pane` 单栏切换：`[data-pane="content"] .wx-list{display:none}`、`[data-pane="list"] .wx-content{display:none}`。
  - `win.css:409-410` 右面板在紧凑档隐藏/抽屉化（原逻辑保留）。
- `win.css:415-426` `@media (max-width: 559px)`（覆盖 360–559 档）：
  - `win.css:419` `.wx-body{flex-direction:row}` **锁回左栏竖排**（旧 `column` 会把 Rail 压成顶栏）；
  - `win.css:420` `.wx-rail{width:52px;flex-basis:52px}`（360–559 更窄一档，仍为图标竖栏）。
- 宽窗基线未改：`>759px` 仍走基础 token（实测 1180 宽 Rail=64px、list=264px、content=852px，见 §5）。
- 变量决策（回应“如需要调整 `--wx-rail-w`”）：**未改** `tokens.css:17` `--wx-rail-w:64px`（宽窗基线）与 `tokens.css:18` `--wx-rail-w-md:56px`；compact 档在 `win.css:391-399`（56px）与 `win.css:420`（52px）用显式宽度 + `flex:0 0` 锁定窄栏，避免 compact 继承基础 64px 或被中段媒体查询变量覆盖产生不确定性；宽窗 `>759px` 仍走 `var(--wx-rail-w)`=64px，视觉基线不变。

### 2.2 macOS 平台特定改动（仅在共享修复之上加锁/手势保护，无双真值）

- `apps/desktop-web/src/win/macos/macos.css:11-17`：新增可见性锁
  `html[data-wx-platform="macos"] .wx-rail { display: flex; }`，注释说明 Rail 位于 `.wx-titlebar` 下方的 `.wx-body`（wx-app grid 第二行），**不与左上角 traffic lights 重叠**；标题栏左 inset 78px（`macos.css:440-452`）只作用于 titlebar 自身。
- `apps/desktop-web/src/win/macos/swipe.ts:46-47`：注释锁——紧凑档 `.wx-rail` **不得**加入 wheel 排除列表；本监听挂在 `window` 上，Rail 是普通 flex 子项、不拦截 wheel 冒泡，若把 Rail 加入排除会导致在导航栏上滑动返回失效。监听本体 `swipe.ts:74` 未改。
- macOS 红绿灯安全区结论：Rail 从 titlebar 下方开始（grid 第二行），无需给 Rail 顶部额外留交通灯高度；`macos.css:449-452` 已为 titlebar 留 78px 左 inset。**此布局未在真实 macOS 渲染验证（本机 Linux），需 macOS CI 截图复核**（见 §8 构建风险）。

### 2.3 Shell 组件核查（未改逻辑，仅确认主 Shell 始终有导航）

- `apps/desktop-web/src/win/shell.tsx:113-145`：`<nav className="wx-rail">` 渲染头像 + 聊天/通讯录/收藏/发现 + 手机/更多，选中态、`wx-rail__badge` 未读徽标（`shell.tsx:136`）、`title` tooltip（`shell.tsx:142,145`）均保留。
- `apps/desktop-web/src/win/shell.tsx:257`：`{rail !== false && <Rail active={active} />}`；`main.tsx` 未传 `rail={false}`（契约脚本断言）。收藏页不会主动关 Rail。

## 3. 自动化回归测试（vitest + 现有测试风格）

> 诚实状态：下列 vitest 用例**已写好且 `tsc` 类型检查通过、eslint 通过**，但本机 vitest worker 池本轮确定性 60s 超时（见 §7.3 与 `rail-test-env-blocked.txt`），**未能在本机复跑**；用例名与断言如下，待 worker 恢复或 CI 复跑。另附**本机可实跑的替代证据**（node 源码契约 16/16 PASS、Chromium 真实共享 CSS 布局/点击测量），它们不能替代 vitest 运行时结果。

### 3.1 `apps/desktop-web/src/win/shell/rail-compact.test.tsx`（新增，7 用例）

组件可达性（jsdom + Testing Library，Provider 挂载）：
1. `Rail 渲染主导航与六个入口，点击通讯录/收藏改变 hash 路由`（`rail-compact.test.tsx:73`）
2. `AppShell 在 pane=content（收藏等非聊天页）仍渲染 Rail，未被 rail=false 关闭`（`:91`）
3. `pane=list（聊天列表）同样保留 Rail`（`:101`）

CSS 源契约（读真实 `win.css`/`macos.css` 文本断言）：
4. `≤759 媒体段不再 .wx-rail{display:none}，固定 56px 窄栏且内部纵向滚动`（`:117`）
5. `≤559 媒体段保持 .wx-body 为 row，不把 Rail 压成顶部横条`（`:127`）
6. `macOS 共享样式加可见性锁：data-wx-platform=macos 下 .wx-rail 强制 display:flex`（`:134`）
7. `jsdom 占位：documentElement 不出现 scrollWidth>clientWidth（真实布局见 chromium 证据）`（`:140`）

### 3.2 `apps/desktop-web/src/win/macos/swipe-rail.test.ts`（新增，2 用例，macOS 手势不被 Rail 拦截）

1. `在 .wx-rail__item 上双指右滑仍触发返回 /chats（Rail 不拦截）`（`swipe-rail.test.ts:34`）
2. `纵向主导的 wheel 不触发返回（不影响 Rail 纵向滚动）`（`:49`）

### 3.3 本机已实跑的替代/补充证据（非 vitest，明确区分）

- **node 源码契约**：`artifacts/agent-reports/rail-css-contract.mjs` → `16/16 PASS`，输出存 `rail-css-contract.txt`。覆盖：全文件真实规则无 `.wx-rail{display:none}`（剥离注释后扫描，避免把修复说明注释误判）、759 档 56px/flex/overflow-y/min-width:0/data-pane 切换、559 档 row+52px、macOS 锁、swipe 注释锁、Shell `rail!==false`、main 未传 `rail={false}`。
- **Chromium 真实共享 CSS 布局**（见 §5）：`rail-layout-evidence.txt`、`rail-click-evidence.txt`、`rail-evidence-*.png`。
- 复跑命令：
  ```bash
  cd apps/desktop-web
  npx vitest run src/win/shell/rail-compact.test.tsx src/win/macos/swipe-rail.test.ts
  node ../../artifacts/agent-reports/rail-css-contract.mjs
  ```

## 4. 两档宽度 + 四页面覆盖口径

- 宽度档：**560–759**（实测 600 CSS px）、**360–559**（headless 最小视口宽被钳到 500 CSS px，落在同一 `≤559` 规则档，实测 500）、宽窗 **1180×760** 不回归（实测 1180×673，headless 高度亦被钳）。
- 页面：收藏（`pane=content`）、聊天（`pane=list`）、通讯录、设置——组件测试覆盖 `pane=content/list` 与六入口点击改 hash；通讯录/设置入口在 Rail 上为同一组 `onClick={() => go(...)}`（`shell.tsx:129-145`），点击 harness 六入口（含通讯录 `/contacts`、更多→`/settings`）均验证 hash 改变。**四页面在真实 WebView2/WKWebView 的逐页截图需 CI 补**（本机 Linux 不渲染 Tauri 窗口，见 §8）。
- 高度不足：矮高度用例（500×213）实测 Rail `scrollHeight=336 > clientHeight=181`，`internallyScrollable=true`，且文档级 `scrollWidth==clientWidth=500`（无页面级横滚），证明 Rail 内部滚动而非溢出。

## 5. 真实浏览器布局/点击证据（Linux Chromium，非 Tauri 产物，如实说明）

**截图如何产生**：本机 `/usr/local/bin/chromium`（无 playwright/puppeteer）。静态 harness `artifacts/agent-reports/rail-layout-harness.html` 用 `<link rel="stylesheet" href="../../apps/desktop-web/src/win/win.css">` 引用**真实共享样式**，复刻 `.wx-app/.wx-body/nav.wx-rail/.wx-list/.wx-content` 结构，内联脚本输出 `RAIL_LAYOUT` JSON；用 `chromium --headless --no-sandbox --disable-gpu --window-size=W,H --dump-dom` 测量并 `--screenshot` 出图。点击 harness `rail-click-harness.html` 给六个 Rail 项绑定真实 `click → location.hash=data-to`，输出 `RAIL_CLICK`。
**这是 Linux Chromium 对共享 CSS 的浏览器布局验证，不是 Windows WebView2 / macOS WKWebView / Tauri 运行产物，也不是 .msi/.app 截图。**

布局断言（`rail-layout-evidence.txt`，过滤 `RAIL_LAYOUT {` 行；日志中一行脚本源码噪声 `RAIL_LAYOUT " + JSON.stringify(out);` 可忽略）：

| 场景 | 视口(CSS px) | Rail display/width | overflowY | 文档 scrollWidth==clientWidth | 内容区宽 | 备注 |
|---|---|---|---|---|---|---|
| 440×620 收藏(≤559) | 500×533* | flex / **52** | auto | 500==500 ✅ | content 448 | list 隐藏 |
| 600×700 收藏(560–759) | 600×613 | flex / **56** | auto | 600==600 ✅ | content 544 | list 隐藏 |
| 360×640 收藏(≤559) | 500×553* | flex / 52 | auto | 500==500 ✅ | content 448 | 同 ≤559 档 |
| 440×620 聊天列表(pane=list) | 500×533 | flex / 52 | auto | 500==500 ✅ | list 448 | content 隐藏 |
| 440×300 矮高度 | 500×213* | flex / 52 | auto | 500==500 ✅ | content 448 | Rail 内部可滚 336>181 ✅ |
| 1180×760 宽窗不回归 | 1180×673 | flex / **64**(base) | visible | 1180==1180 ✅ | list264/content852 | 宽窗基线不变 |

\* headless 最小视口宽被钳到 500、高度按窗口装饰钳制；440/360 与 500 同属 `≤559` 规则档，规则已被覆盖，但精确 440/360 像素值建议 CI 复核。

点击断言（`rail-click-evidence.txt`，500×533）：`railDisplay=flex, railWidth=52, allClickedChangedHash=true`，六入口依次 `#/chats、#/contacts、#/favorites、#/discover、#/phone、#/more`，`horizontalOverflow=false, scrollWidth=clientWidth=500`。

截图（Chromium 浏览器渲染，非 Tauri）：`rail-evidence-mini-500.png`、`rail-evidence-compact-600.png`、`rail-evidence-wide-1180.png`，已目视确认左栏完整、无页面级横滚。

## 6. 版本统一（与清单第 6 项合并，唯一权威来源，0.5.1 → 0.6.0）

避开 Android 独立版本 `0.5.2`（`apps/mobile-android/app/build.gradle*` versionName/versionCode 未动）。Windows/macOS 桌面 coherent 版本统一为 **0.6.0**，五处一次性对齐：

| 文件 | 位置 | 前 | 后 |
|---|---|---|---|
| `apps/desktop-web/package.json` | `:3` `"version"` | 0.5.1 | **0.6.0** |
| `apps/desktop-web/package-lock.json` | 根 `:3` 与 `packages[""]` `:9` | 0.5.1 | **0.6.0**（两处） |
| `ui/src-tauri/Cargo.toml` | `:3` `version` | 0.5.1 | **0.6.0** |
| `ui/src-tauri/tauri.conf.json` | `:4` `"version"` | 0.5.1 | **0.6.0** |
| `ui/src-tauri/Cargo.lock` | `:9120-9121` `name="wxlike-ui"` | 0.5.1 | **0.6.0** |

权威口径（已写入代码注释与关于页）：运行时权威 = `ui/src-tauri/Cargo.toml` version → Rust `app.info` 的 `CARGO_PKG_VERSION`；前端构建常量 = `apps/desktop-web/package.json` version → vite define 注入 `VITE_APP_VERSION`（`vite.config.ts`）；`tauri.conf.json` 同步。关于页 `settings-real.tsx:869-925`（`AboutPaneReal`）挂载即调 `appInfo()`，成功显示 `app.info` 版本并标注来源，失败/空回退 `FALLBACK_BUILD_VERSION = import.meta.env.VITE_APP_VERSION`（`settings-real.tsx:873`），UI 标注来源与 commit，不伪造。

## 7. 验证证据与环境限制

### 7.1 typecheck（已跑）
`cd apps/desktop-web && npx tsc --noEmit`（日志 `/tmp/tc-rail2.log`）：**仅剩 1 个预存错误**
`src/win/service/app-service.ts(490,73) TS2345`：用户未提交的 `register()` 方法已加入 `AuthActions` 接口，但 `:490` 的 `bindDomain(...)` 对象字面量尚未绑定 `register`。**本轮未触碰该绑定、未 revert/清理用户未提交改动**；本轮新增/修改的其余文件 tsc 全部通过。该预存错误需用户/属主补绑定后 `npm run typecheck` 才全绿。

### 7.2 eslint（已跑）
对本轮全部 28 个改动 TS/TSX 文件执行 `npx eslint`，**exit 0、无告警无错误**（含两个新增测试文件）。

### 7.3 vitest worker 池环境故障（如实记录，未伪造通过）
17:45 起 forks/threads/vmForks 池对任意测试文件（含无关 `cursor-store.test.ts`）在恰好 60.03s 报 `[vitest-pool-runner]: Timeout waiting for worker to respond`；`--poolOptions.threads.singleThread` 被 CLI 拒绝；清缓存/前后台/管道/`--no-cache` 均无效；无残留 node 进程、`ulimit -u=unlimited`、`ulimit -n=20480`、83 进程、内存充足。详见 `rail-test-env-blocked.txt`。
- **基线**（本轮改动前 `/tmp/baseline-test.log`）：`npm run test` = **281 passed**，27/28 文件通过；唯一失败 `src/shell/adapters/wasm-core.test.ts`（缺 `wxlike-core` 包，环境性，与本轮无关）。
- **缺口 1** `members.test.tsx` 6 用例于 17:39 实测全部通过（worker 池劣化前）。
- 其余新增/改动 vitest（rail-compact、swipe-rail、shell/rail、context-menu、favorites-storage、notification-pipeline、group-settings、settings、integration、overlays）**已写好、tsc/eslint 通过，但本轮未复跑**；待 worker 恢复或 CI 执行，命令见 `rail-test-env-blocked.txt` 与 §3.3。

### 7.4 cargo
本轮仅改 `ui/src-tauri/Cargo.toml`/`Cargo.lock` 版本号，**无 Rust 代码改动**，未跑 `cargo check`（本机 Linux 可跑但非 Windows/macOS 产物验证；如需可 `cargo check -p wxlike-ui`）。Windows/macOS 安装包走 CI。

## 8. 构建产物状态（Windows / macOS 分开，均为内部 unsigned）

| 平台 | 代码/版本状态 | 本地产物 | CI 产物状态 | 签名/公证 |
|---|---|---|---|---|
| **Windows** | 共享 CSS + 版本 0.6.0 就绪 | 本机 Linux **无法**产 .msi/NSIS .exe | `windows-installer.yml` 仅 `workflow_dispatch` 产出 .msi/NSIS .exe（注释写明不复用签名 secrets）→ **BLOCKED 于 CI 构建（另一代理跑）** | **内部 unsigned 包**，未签名，不得声称已签名发布 |
| **macOS** | 共享 CSS + `macos.css` 锁 + `swipe.ts` 注释 + 版本 0.6.0 就绪 | 本机 Linux **无法**产 .app/.dmg，**未伪造 macOS 截图/产物** | 现有 Tauri bundle 能力走 macOS CI → **BLOCKED 于 macOS CI 构建（另一代理跑）** | **内部 unsigned 包**，无签名/公证，不得声称已公证公开版 |

macOS 额外待 CI 复核：① 紧凑窗 Rail 与左上角 traffic lights 不重叠（代码上 Rail 在 titlebar 下方 grid 第二行，理论不重叠，需真实 WKWebView 截图）；② `swipe.ts` 边缘返回手势在 Rail 区域不被吞（已有 `swipe-rail.test.ts` 待复跑 + 真机手势复核）；③ `macos.css` 后续若加覆盖必须保持 `.wx-rail{display:flex}` 可见（已加注释锁）。

## 9. 需提交文件清单（按目录，仅本轮认领；提交由另一代理执行）

### 9.1 `apps/desktop-web/`（代码 + 测试 + 版本）
- 共享/平台样式：`src/win/win.css`、`src/win/macos/macos.css`、`src/win/macos/swipe.ts`
- Shell/主入口：`src/win/shell.tsx`、`src/win/main.tsx`
- 服务：`src/win/service/app-service.ts`（**含用户未提交的 register WIP，勿 revert**）
- macOS 菜单/窗口：`src/win/macos/host.ts`、`src/win/macos/integration.tsx`、`src/win/macos/context-menu.tsx`
- 页面：`src/win/pages/chat/members.tsx`、`src/win/pages/chat/group-settings.tsx`、`src/win/pages/chat/messages.tsx`、`src/win/pages/contacts/contacts-real.tsx`、`src/win/pages/favorites/favorites-real.tsx`、`src/win/pages/overlays.tsx`、`src/win/pages/settings/settings-real.tsx`、`src/win/shell/conversation-list.tsx`
- 新增测试：`src/win/shell/rail-compact.test.tsx`、`src/win/macos/swipe-rail.test.ts`、`src/win/shell/rail.test.tsx`、`src/win/macos/context-menu.test.ts`、`src/win/pages/favorites/favorites-storage.test.tsx`、`src/win/pages/notification-pipeline.test.ts`
- 改动测试：`src/win/pages/chat/members.test.tsx`、`src/win/pages/chat/group-settings.test.tsx`、`src/win/pages/settings/settings.test.tsx`、`src/win/macos/integration.test.tsx`、`src/win/pages/overlays.test.tsx`
- 版本：`package.json`、`package-lock.json`

### 9.2 `ui/src-tauri/`（版本对齐，无 Rust 逻辑改动）
- `Cargo.toml`、`Cargo.lock`（仅 `wxlike-ui` 版本行）、`tauri.conf.json`
- 注意：仓库**根 `Cargo.lock` 也处于 M 状态，但那是其他代理 `crates/**` 改动所致，不属于本报告**，提交时勿混入。

### 9.3 `artifacts/agent-reports/`（本轮证据与本报告）
- `windows-report.md`（本文件）
- `rail-layout-harness.html`、`rail-layout-evidence.txt`、`rail-click-harness.html`、`rail-click-evidence.txt`
- `rail-css-contract.mjs`、`rail-css-contract.txt`、`rail-test-env-blocked.txt`
- `rail-evidence-mini-500.png`、`rail-evidence-compact-600.png`、`rail-evidence-wide-1180.png`
- 同目录 `android-report.md`、`qa-report.md`、`logs/` 为并行代理产物，非本轮认领。

### 9.4 明确不要混入本报告提交
`apps/mobile-android/**`、`crates/**`、`server/**`、`docs/**`、`contracts/**`、`schema/**`、根 `Cargo.lock`、`scripts/qa/**`、`docs/full-platform-delivery/**` 等均为其他代理/用户并行改动（见 `git status`），由属主分别提交。

## 10. 构建风险（判断）

1. **vitest worker 池本机故障**：新增测试未在本机复跑，CI/worker 恢复后需先跑 `rail-compact`、`swipe-rail` 及 §7.3 清单；若有断言失败需修，不能为变绿放宽断言。
2. **预存 typecheck 红**：`app-service.ts:490` register 未绑定（用户 WIP）会让 `npm run typecheck` exit 2；提交前需属主补绑定，否则 CI typecheck 红（非本轮引入，但会挡发布流水线）。
3. **共享 CSS 影响双平台**：`win.css` 为 Windows/macOS 共用，紧凑档改动已用 Chromium 布局 + 契约锁定，宽窗基线有 1180 证据；仍建议 CI 在真实 WebView2/WKWebView 各跑 440/560/759/1180 四宽度 + 收藏/聊天/通讯录/设置四页截图。
4. **macOS 红绿灯/手势**：代码层面 Rail 在 titlebar 下方、手势监听在 window 级不拦截 Rail，但需 macOS CI 真机/模拟器复核重叠与边缘返回。
5. **版本源漂移风险**：已五处对齐 0.6.0；后续若再改版本，必须同时改 `package.json`/`package-lock.json`(根+packages)、`Cargo.toml`、`tauri.conf.json`、`ui/src-tauri/Cargo.lock`，并以 `app.info` 为运行时权威。
6. **unsigned 内部包**：Windows/macOS 均无签名/公证，仅内部 workflow 产出；不得对外声称已签名/公证/公开发布。
7. **headless 视口钳制**：本机 Chromium 最小宽 500、高度被钳，440/360 精确像素与矮高度需 CI 补测；规则档（≤559）已覆盖。

---

# 原 10 项缺口逐项（代码 + 测试 + 状态）

> 测试结果口径：缺口 1 实测通过；其余 vitest 因 §7.3 worker 池故障本轮未复跑（tsc/eslint 已过），不写“已通过”。

## 缺口 1：群成员移除（真实桥 + 二次确认 + 乐观回滚）
- 改动：`apps/desktop-web/src/win/pages/chat/members.tsx`
  - `:152` `removeTarget` 状态；`:159` `canRemoveMember`（owner/admin、非 owner、非自己）；`:230-249` 确认后乐观摘除 → `groupMemberRemove(convId,user_id)`（`:239`，DELETE `/api/groups/{g}/members/{u}`）→ 成功 `load()` 刷新，失败快照回滚 + 真实错误；`:313` 成员行按钮（div role=button 合法嵌套），头像右上红 ×；`:427-435` `role="alertdialog"` 二次确认。
- 测试：`members.test.tsx` 6 用例（本轮新增移除 3 例：群主移除→二次确认→成功刷新；失败回滚+真实错误；普通成员不渲染入口；另有添加 3 例）。**17:39 实测 6 passed**。

## 缺口 2：群可见性 public/private（读 + 乐观切换 + 回滚 + 权限禁用）
- 改动：`apps/desktop-web/src/win/pages/chat/group-settings.tsx`
  - `:79-82` visibility/Busy/Error 状态；`:105` 挂载从 `s.visibility` 读；`:163-171` `onToggleVisibility` 乐观切换 + 失败回滚；public/private 分段控件（`aria-pressed`），`writable.visibility=false` 禁用，错误 `alert`。Rust 侧 `relations.inc:684/695` 已返回 visibility/writable。
- 测试：`group-settings.test.tsx` 新增 3 例（读 private 切换公开调 settings.set 成功回显；失败回滚+错误；writable=false 禁用不发请求），另含置顶/免打扰/群名禁用/公告/添加成员等既有用例共 12 例。**本轮未复跑（worker 池）**。

## 缺口 3：成员面板“+”接真实添加（核验既有实现）
- 现状：`members.tsx:268-336` 已是真实内联添加编辑器，提交调 `groupMemberAdd`（user_ids 数组），非演示 toast；`members.test.tsx` 已有 2 个添加用例（成功提示+刷新、失败显示真实原因）。本轮核验确认**先前代码已修复**，未重写。

## 缺口 4：全局快捷键注册/注销/冲突回显
- 改动：`apps/desktop-web/src/win/service/app-service.ts:1796-1810` 新增 `shortcutRegister/shortcutUnregister`，走 `ACTIONS.platformShortcutRegister/Unregister` 幂等种子（`platform.inc:211-228`，成功回 `{registered:true}`，冲突经 `platform_plugin_err`）。
- UI：`pages/settings/settings-real.tsx:219-294` `GlobalShortcutManager`，默认 `CmdOrCtrl+Shift+K`；注册成功才置 `registeredAcc`（`:292-294`），失败回显回滚、不标记已注册；注销调 `shortcutUnregister`（`:251-265`）；无 GET 接口不臆造系统态；挂在 ShortcutsPaneReal 顶部。
- 测试：`settings.test.tsx` 新增 2 例（注册成功显示本次会话已注册、注销调 unregister；冲突/失败回显真实错误且不调注销）。**本轮未复跑**。

## 缺口 5：Rail 头像接 auth.account（真实态不硬编码 Bear）
- 改动：`shell.tsx:82-104` `RailAccountAvatar`（有 `account.avatar` 显 `<img>`、`onError` 回退首字母；无头像直接首字母）；`shell.tsx:119` 真实态用 `auth.account`，演示态保留 `<Avatar name="Bear">` 基线。
- 测试：`shell/rail.test.tsx` 3 例（真实无头像用 name 首字母、不渲染硬编码 Bear；有 avatar 渲染图片+失败回退；演示态保留 Bear）。**本轮未复跑**。

## 缺口 6：版本口径统一（并入 RAIL-RELEASE §6，0.6.0 唯一权威）
- 改动：`settings-real.tsx:869-925` `AboutPaneReal` 重写为挂载调 `appInfo()`（`app.info=CARGO_PKG_VERSION` 运行时权威），失败/空回退 `VITE_APP_VERSION`（`:873`），UI 标注来源与 commit（`:905-915`）。
- 测试：`settings.test.tsx` 新增 2 例（app.info=9.9.9 优先并标注来源；空响应回退构建常量不伪造）。**本轮未复跑**。
- 版本五处对齐 0.6.0 见 RAIL-RELEASE §6。

## 缺口 7：new_chat 重复订阅收敛（单一 macOS 菜单处理路径）
- 改动：
  - `main.tsx` 删除整个 `useMacMenu`（含 `/chats` + 无人监听的 `wx:new-chat` 广播、find/close_window 重复订阅）及调用，import 收窄为仅 `PLATFORM`；`main.tsx:107` 注释指明唯一路径在 `macos/integration.tsx`。
  - `macos/host.ts:66` 新增 `hostCloseWindow()`（`invokeHost("win_control",{action:"close"})`）。
  - `macos/integration.tsx:84` `focusChatSearchInput()`（广播 `wx:focus-search` +120ms 后 focus `.wx-search input`）；`:96` `macMenuExtraAction(id)`（find→focus-search、close_window→close-window，其余 null）；`:177-179` onMacMenu effect 改为单一处理路径（macMenuRoute 路由 + extra 副作用）。
- 测试：`macos/integration.test.tsx` 新增/更新（`macMenuExtraAction` 纯函数、find 广播、close_window 调 hostCloseWindow、new_chat 不广播 `wx:new-chat` 且 go(`/contacts`) 等共 9 例）。**本轮未复跑**。

## 缺口 8：入站消息系统通知管线（真桥 + 去重/免打扰/聚焦 + 诚实送达）
- 新增：`pages/notification-pipeline.ts`
  - 纯决策 `decideIncomingNotification`：仅 in、前台聚焦当前会话不弹、muted 不弹、同会话 3000ms 去重；`previewText`；`IncomingMessageNotifier` 控制器：start 时 seedSeen 历史不补弹、订阅 message/conversation store、scan 增量、emit 调 `notifySystem` 并 onCard；桥失败 `card.systemDelivered=false` 不伪造送达。
- UI：`pages/overlays.tsx:139` `useIncomingNotifications`（svc.message/svc.conversation、`createWinBridgeApi(getWinCoreClient()).notificationShow` `:149`、`document.hasFocus`、卡片队列最多 3）；`:165` `RealNotifyCard`（8s 自动消失、点击 go(`/chats/${convId}`)、系统失败诚实提示）；`:37,:65` 替换原 `notification-empty` 空态。
- 测试：`notification-pipeline.test.ts` 15 例（决策表 6 + preview 1 + 控制器 8：成功、桥失败、去重、免打扰、聚焦、历史不补弹、outgoing、stop）；`overlays.test.tsx` 重写为 Provider 挂载（无消息不渲染/不调桥、open=false 不渲染、演示态保留）。**本轮未复跑**。

## 缺口 9：macOS 右键菜单接真实 core action（去下标映射 bug + 禁用原因）
- 改动：`macos/context-menu.tsx` 整体重写：
  - 删除 CHATS/CONTACT_GROUPS_LOCAL 下标映射 bug；`:109` 经 `getDesktopAppService()` 单例取 deps（try/catch 兜底 null）。
  - 纯构建函数：`:117 buildChatRowMenu`（聊天行接 select/go、`message.markRead`、`conversation.setPinned/setMuted` 按 snapshot 状态切 label；删除会话无桥→disabled+title 原因）、`:172 buildContactMenu`（go(`/contacts/${id}`)、`contact.setStar`）、`:206 buildFavMenu`（打开直接 `card.click()`、复制标题、saveViaHost、取消收藏 dispatch `wx:remove-favorite`）、`:237 buildMessageMenu`（复制、收藏 `addFavoriteNote`、引用禁用[无桥/事件]、转发保留 `wx:forward-message`、撤回仅 outgoing 且非 RECALLED 调 `message.recall`）；runAction 成功才 toast、失败透传 error。
  - DOM data 属性：`shell/conversation-list.tsx` 行 `data-conv-id`、`pages/contacts/contacts-real.tsx` 行 `data-user-id`、`pages/favorites/favorites-real.tsx` article `data-fav-id`、`pages/chat/messages.tsx` 气泡 `data-direction/data-state`。
  - `favorites-real.tsx:409-410` 新增 `wx:remove-favorite` 监听，走 useFavoriteList 乐观删除 + 失败回滚/toast。
- 测试：`macos/context-menu.test.ts` 新增 10 例（聊天行真实 id 置顶/免打扰/已读、删除禁用原因、无 id 演示行写禁用；联系人星标；收藏打开 click/取消 dispatch、无 id 禁用；消息 outgoing 撤回/转发/收藏、incoming 与无 msgId 撤回/转发禁用、引用恒禁用）。**本轮未复跑**。

## 缺口 10：收藏用量口径（不伪造容量数字）
- 改动：`pages/favorites/favorites-real.tsx:540-548` `FavoritesStorageReal` 明确文案“收藏内容保存在服务端；当前桥未提供收藏容量/用量统计，故不展示占用数字”，并注释 `storage.status` 的 cache/media/message/total_bytes 是**本机缓存**字节、非收藏占用，不展示 MB/GB。演示态 `favorites-view.tsx:69-70` 的“72.0M/1.9G”仅在 `isDemoMode()` 下作为 fixture 基线保留（真实态不渲染）。
- 测试：`pages/favorites/favorites-storage.test.tsx` 1 例（含“服务端/未提供收藏容量用量”文案且无 MB/GB 数字）。**本轮未复跑**。

---

# 补充：BLOCKED 系统审计（保持禁用 + 可见原因 + 缺失层注释）

以下能力**桥/服务端/插件/签名源缺失**，本轮不伪造可用，均为 disabled + title/可见文案 + 代码注释标注缺失层：

| 能力 | 位置 file:line | 缺失层 / 原因 |
|---|---|---|
| 群改名 | `pages/chat/group-settings.tsx:415-428`（注释 `:67`） | 服务端无改名路由（`PUT /api/groups/{id}` 未挂载），不发假请求 |
| 群二维码 | `pages/chat/group-settings.tsx:667-681` | 服务端无群二维码/载荷接口，桥 `groupQrGet` 返回 `NOT_IMPLEMENTED`（二维码域另归扫码/同步代理，见下节） |
| 小程序安装 | `pages/miniapps.tsx:208-210` | 桥无 `mini.install`；服务端安装接口因安装包二进制下载 + sha256 校验通道缺失返回 501；已安装应用走真实 `mini.uninstall` |
| 公众号/文章 | `pages/articles.tsx:127-153` | 桥无 `articles/publishers` 分支，整页明确“当前版本未实现”占位，不白屏 |
| 应用内更新 | `pages/settings/settings-real.tsx:918-921` | 未集成 `tauri-plugin-updater`（无签名校验/静默安装通道，离线不能加 crate）+ 服务端无桌面发布源；桥 `app.update.check` 结构化 `NOT_IMPLEMENTED` |
| 存储位置迁移 | `settings-real.tsx:603` | 桥无 `storage.location.set`，仅支持查看真实路径与清理 cache/ |
| 资料编辑 | `settings-real.tsx:698` | `relations.profile/note.set` 未在桌面 service 暴露 |
| 开机自启 | `settings-real.tsx:643` | 依赖平台自启桥返回 `supported`，不可用时诚实提示 |

---

# 已划归扫码/同步代理，本轮未动（BLOCKED（由扫码/同步代理接管））

按用户最高优先级约束，以下 QR/扫码登录与账号同步/游标逻辑**本轮未修改任何代码**（`git status` 中 `crates/features/identity/src/qr_login.rs`、`server/src/identity_mount.rs` 的 M 状态为扫码/同步代理并行改动，非本代理所为），统一标记：

- **BLOCKED（由扫码/同步代理接管）**：identity QR action 全链路——`crates/features/identity/src/qr_login.rs`（含 `/api/qr/tickets`→`/api/qr/login`、`qr_challenge`/`qr_content`）、`server/src/identity_mount.rs`。
- **BLOCKED（由扫码/同步代理接管）**：桌面扫码登录 UI/状态——`apps/desktop-web/src/win/pages/login/real-login.tsx`、`apps/desktop-web/src/win/pages/login/use-qr-login.ts`、`apps/desktop-web/src/win/pages/login.tsx`、`apps/desktop-web/src/win/pages/login/login.test.tsx`。
- **BLOCKED（由扫码/同步代理接管）**：桥契约 `apps/desktop-web/src/win/shell/core-contract.ts` 中 `identity.qr_login.*` ACTIONS（及 `shell/adapters/*-core.ts` 对应适配）。
- **BLOCKED（由扫码/同步代理接管）**：群/个人二维码与“扫一扫”入口（含 `group-settings.tsx` 群二维码展示，本轮仅在 BLOCKED 审计节标注，未改其逻辑）。
- **BLOCKED（由扫码/同步代理接管）**：任何账号同步/游标逻辑——`apps/desktop-web/src/win/service/cursor.ts`、`cursor-resume.test.ts`、`app-service.ts` 中同步/游标段（本轮仅在 `app-service.ts` 增加快捷键方法，未触碰同步段）。

> 本轮在 `app-service.ts` 的改动仅限缺口 4 的 `shortcutRegister/shortcutUnregister`（`:1796-1810`），未改 QR/同步/游标。

---

# 复跑命令汇总

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill/apps/desktop-web
npx tsc --noEmit                      # 预期仅剩 app-service.ts:490 预存 register 错误
npx eslint <本轮改动 TS/TSX>          # 已实测 exit 0
npx vitest run src/win/shell/rail-compact.test.tsx \
  src/win/macos/swipe-rail.test.ts src/win/shell/rail.test.tsx \
  src/win/macos/context-menu.test.ts src/win/pages/favorites/favorites-storage.test.tsx \
  src/win/pages/notification-pipeline.test.ts \
  src/win/pages/chat/members.test.tsx src/win/pages/chat/group-settings.test.tsx \
  src/win/pages/settings/settings.test.tsx src/win/macos/integration.test.tsx \
  src/win/pages/overlays.test.tsx      # 待 worker 池恢复/CI 复跑
node ../../artifacts/agent-reports/rail-css-contract.mjs   # 已实测 16/16 PASS
# Chromium 布局/点击（Linux 浏览器 CSS 验证，非 Tauri 产物）
chromium --headless --no-sandbox --disable-gpu --window-size=440,620 --dump-dom \
  "file://$PWD/../../artifacts/agent-reports/rail-layout-harness.html?pane=content"
```

# 未完成/交接要点

1. 待 vitest worker 池恢复或 CI 复跑 §7.3 清单并回填真实结果；若失败需修，不得放宽断言。
2. 待属主补 `app-service.ts:490` 的 `register` 绑定以消除预存 typecheck 红（本轮严禁代改用户 WIP）。
3. Windows `.msi/NSIS` 与 macOS `.app/.dmg` 均走 CI（内部 unsigned），由另一代理跑构建；macOS 需补真实红绿灯/手势/四页截图，Windows 需补 WebView2 四宽度四页截图。
4. 提交时严格按 §9 目录认领，勿混入 mobile/crates/server/docs/根 Cargo.lock 等并行改动。
5. 本报告所有“已验证”均区分了：vitest 实测（仅基线 + 缺口1）、tsc/eslint 实测、node 契约实测、Chromium 浏览器布局实测；**未把未执行的 vitest 写成通过，未伪造 Tauri/macOS/Windows 截图或产物，未声称签名发布**。

---

# QA 全量复跑修复（9 个真实失败归零，发布阻塞解除）

> 触发：QA 用 threads 池顺序跑 34 文件 330 用例，321 passed / 9 failed。本轮在云主机 vm 复跑时 threads/forks 池因宿主机高负载（load≈10.8/4 核）命中 vitest 硬编码 `START_TIMEOUT=60s`（`node_modules/vitest/dist/chunks/index.*.js:5143`）worker 握手超时；改用 `--pool=vmThreads`（另一套 90s 启动超时）可稳定跑通。QA 机 threads 池不受影响。**未 skip 任何用例、未放宽断言。**

## A. 9 个失败的根因与改动

| # | 失败用例（QA 行号） | 根因判定 | 改动 file:line | 修复 |
|---|---|---|---|---|
| 1–7 | `notification-pipeline.test.ts` 纯决策 2 条（约 `:101`、`:116`）+ 控制器 5 条（约 `:157/:173/:189/:209/:221`） | **实现缺陷（非断言错）**：`decideIncomingNotification` 把哨兵 `lastNotifyAt=0`（从未通知）当成近期时间戳，确定性小时钟 `now=1000` 时 `1000-0<3000` 误判 `deduped`，首条消息不 emit，控制器 `notifySystem/onCard` 0 次调用（5 条连锁）。生产 `Date.now()` 巨大值掩盖了首条，但函数契约对 `lastNotifyAt=0` 错误，且小时钟/相对时钟下会真实漏发。 | `apps/desktop-web/src/win/pages/notification-pipeline.ts:88-93`（条件改为 `input.lastNotifyAt > 0 && input.now - input.lastNotifyAt < input.dedupMs`，并加注释说明哨兵语义） | 修实现，未改测试断言；`lastNotifyAt=200,now=1000` 仍正确 deduped，`lastNotifyAt=0` 首条放行 |
| 8 | `settings.test.tsx:257` 期望 `/v0\.5\.1-/` 实得 `v0.0.0` | **配置缺口 + 断言过期双重**：① vitest 加载 `vitest.config.ts`（非 `vite.config.ts`），后者 `:107-112` 的 `import.meta.env.VITE_APP_VERSION` define 未在 vitest 配置中，导致 `settings-real.tsx:873` 回退 `0.0.0`；② 断言硬编码旧版 `0.5.1`，版本已升 0.6.0。 | `apps/desktop-web/vitest.config.ts:9-19`（补 `readFileSync` 读 package.json + `define["import.meta.env.VITE_APP_VERSION"]`，与 vite.config 同源）；`settings.test.tsx:26`（`import pkg from "../../../../package.json"`）、`:261-262`（期望值由 `pkg.version` 派生并转义正则，不再硬编码）；`settings-real.tsx:871` 注释版本口径更新为 0.6.0 | 测试环境注入真实构建常量（非伪造），断言与真实来源一致且发版不漂移 |
| 9 | `context-menu.test.ts:117` `findItem(...,"取消星标").disabled` 期望 `false` 实得 `undefined` | **实现缺陷（菜单项省略字段）**：`buildContactMenu` 启用分支的星标项未写 `disabled`，读取为 `undefined`；星标接线本身正确（`setStar(id,!starred)`，`context-menu.tsx` 原 `:197-201`）。 | `apps/desktop-web/src/win/macos/context-menu.tsx:120-128`（新增 `withExplicitDisabled` 归一化 HOF，非分隔符项统一 `disabled: Boolean(it.disabled)`）；`:131/:186/:220/:251` 四个构建函数改 `*Raw`；`:305-308` 导出归一化包装 | 所有菜单项始终带显式布尔 `disabled`；星标可用分支确认接 `contact.setStar`（测试点击断言 `setStar("u1",false)`） |

## B. 复跑原始结果（vmThreads 池，云主机 vm）

目标三文件（`./node_modules/.bin/vitest run --pool=vmThreads <files>`）：
- `src/win/pages/notification-pipeline.test.ts`：**15 passed (15)**，Duration 136.19s（环境慢，测试本体 120ms）。
- `src/win/macos/context-menu.test.ts`：**9 passed (9)**，Duration 59.21s。
- `src/win/pages/settings/settings.test.tsx`：**9 passed (9)**，Duration 78.59s（仅既有的 React `act(...)` 异步 state 警告，非失败）。

全量（`./node_modules/.bin/vitest run --pool=vmThreads`，日志归档 `artifacts/agent-reports/qa-fix-full-vmthreads.log`）：
- **Test Files：34 passed | 1 failed (35)**；**Tests：341 passed (341)**；Duration 89.60s；0 个 worker 超时 / 0 个 Unhandled Error。
- 唯一 failed suite：`src/shell/adapters/wasm-core.test.ts` —— `Failed to resolve import "wxlike-core"`（缺预构建 wasm 包）。**属本地环境差异，按 QA 要求未修**。CI 已确认具备：`.github/workflows/ci.yml:391-407` 桌面作业在 `npm ci` 前执行 `bash scripts/ci-prepare-wasm-client.sh`（wxlike-core 为 `file:` 依赖），随后 `npm run typecheck/lint/build/test`；`windows-installer.yml:20` 与 `macos-installer.yml:29` 均设 `WX_WIN_BUILD=1`（让 vite 把 wxlike-core 设为 external，见 `macos-installer.yml:25-26` 注释）。

## C. 静态检查

- `./node_modules/.bin/tsc --noEmit`：**exit 0**（本轮全部改动后复跑；此前 `app-service.ts:490` 预存 register 错误已不在，属属主侧修复，本轮未触碰该绑定）。
- `./node_modules/.bin/eslint vitest.config.ts src/win/pages/notification-pipeline.ts src/win/pages/settings/settings.test.tsx src/win/pages/settings/settings-real.tsx src/win/macos/context-menu.tsx --max-warnings 0`：**exit 0，无告警**。

## D. 本轮改动文件（仅 `apps/desktop-web/**`）

- `apps/desktop-web/vitest.config.ts`
- `apps/desktop-web/src/win/pages/notification-pipeline.ts`
- `apps/desktop-web/src/win/pages/settings/settings.test.tsx`
- `apps/desktop-web/src/win/pages/settings/settings-real.tsx`（仅注释）
- `apps/desktop-web/src/win/macos/context-menu.tsx`

未改 `crates/**`、`server/**`、`apps/mobile-android/**`、`docs/**`，未做 git 提交。
