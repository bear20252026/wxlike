# desktop-web shell 接线做实：平台能力 / 服务器配置 / 断线重连

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

- 仓库：`/home/user/Doubao/chats/38455306599034882/wxlike-audit`
- 基线 HEAD：`985d08d`（开工时工作树仅 `apps/desktop-web/src/shell/core-contract.ts` 为用户预改，已保留，未重命名其中任何 `ACTIONS` 常量与 `PlatformFeatureFlags` 类型）
- 范围：仅 `apps/desktop-web/src/shell/**`、`src/lib/**`、`src/app.tsx`、`src/main.tsx`、构建配置。**未改 `src/features/**`**（并行 agent 正在改图片消息 UI 与服务器设置页）；`src/main.tsx` 与 `vite.config.ts` 经核对无需改动，保持原样。
- 约束：不新增 `invoke("platform_*")` raw IPC；不把 `NOT_IMPLEMENTED` 渲染成成功；不编造连接状态；不改测试阈值；不 `git commit` / `push`；不跑 `npm ci`/`npm install`。

---

## 1. 改动清单

### 1.1 修改文件（`git diff --numstat`，最终字节、按 HEAD 行尾对齐后）

| 文件 | +/− | 说明 |
| --- | --- | --- |
| `src/shell/platform/tauri-platform.ts` | 317/113 | 全部平台能力改走 `CoreHandle.dispatch(ACTIONS.platformXxx, params)`；错误码映射；能力缓存与派生；快捷键改订阅 `platform.shortcut`；文件分块读取；screenshot 诚实 UNSUPPORTED |
| `src/shell/store.tsx` | 234/4 | 服务器配置状态/动作、连接状态与 `connectionEpoch`、能力快照、`ConnectionManager` 挂载、订阅/bootstrap 效果拆分、恢复补拉、连接类错误分流、`sessionBoundary("server-switch")` |
| `src/shell/app-shell.tsx` | 53/1 | 顶部 `ConnectionBanner`（真实 connecting/offline）、状态栏 `server-settings-entry` 真实入口、窗口控件按能力响应式、`server_settings` 纳入 rail 路由 |
| `src/app.tsx` | 24/6 | 按 core 异步创建平台端口；挂载并行 agent 的 `ServerSettingsPage`；首启引导优先渲染；快捷键/托盘效果改为响应式能力 |
| `src/shell/platform/detect.ts` | 8/2 | `detectPlatform(core?: CoreHandle)`，有 core 时返回 `createTauriPlatform(core)` |
| `src/shell/adapters/tauri-core.ts` | 5/3 | `capabilities()` 透传 `platform` 段；`subscribe` 始终发 `core_subscribe { cursor }`（适配器传输边界，非 `platform_*` raw IPC） |
| `src/shell/router.tsx` | 5/0 | 新增 `server_settings` 路由 `#/settings/server`（authenticated） |
| `src/lib/http.ts` | 4/2 | `baseUrl()` 删除两处写死的 `http://127.0.0.1:8099`，非浏览器/无 location 时返回 `""`（桌面地址由 `app.server.config.*` 走桥持久化） |

### 1.2 新增文件

| 文件 | 行数 | 说明 |
| --- | --- | --- |
| `src/shell/connection-manager.ts` | 177 | 不依赖 React 的退避重连器：500ms 起、2×、上限 30s、±20% 抖动；归一 `app.connection` 事件；经最小 `ConnectionStore` 接口回写 store |
| `src/shell/server-setup.tsx` | 95 | 首启服务器地址引导全屏页（testid：`server-setup-guide/input/save/retry/connection/error`），不依赖并行 agent 的 features 组件 |
| `src/shell/platform/tauri-platform.test.ts` | 184 | 12 个单测：探测前 pending、refresh 派生、secrets 判定、最小化/错误码映射、剪贴板参数、文件分块读取、screenshot 不发 dispatch、通知权限归一 |

### 1.3 保持不变的契约面（并行 agent 依赖）

- `src/shell/platform/port.ts` 的 `PlatformPort` 接口签名**一字未改**（`capabilities()` 仍为同步方法；`tauriBridge/invokeFailure/platformFailure` 导出保留）。`createTauriPlatform` 返回的 `TauriPlatformPort extends PlatformPort`，仅额外暴露 `refreshCapabilities()`。
- `useCoreAction()`（`src/shell/hooks.ts`）**签名未动**，并行 agent 的设置页与 features 继续靠它 dispatch。
- `src/shell/core-contract.ts` 中用户预加的全部 `platform.*` / `media.blob.get` / `app.server.config.*` / `app.connection.*` `ACTIONS` 常量与 `PlatformFeatureFlags` 类型**未重命名、未改动**。

---

## 2. 四件事落地

### 2.1 清除 raw IPC（硬约束）

旧 `tauri-platform.ts` 中 `invoke("platform_window"/"platform_notify"/"platform_pick_file"/"platform_secret_get"/"platform_read_file_chunk"/"platform_autostart_*"/"platform_shortcut_*"/"platform_tray_badge"/"platform_screenshot"/"platform_clipboard_write"/"platform_save_file"/"platform_notification_*")` 全部删除，统一经闭包内 `dispatchPlatform(action, params)`：

- 每次调用包 `request_id`，走 `core.dispatch(ACTIONS.platformXxx, params)`；
- `CoreResponse.ok` 映射为 `PlatformResult.ok`；`ok:false` 按 `error.code` 映射：
  - `NOT_IMPLEMENTED` / `DEPENDENCY_UNAVAILABLE` → `UNSUPPORTED`，并带上桥返回的 `message`（不吞错、不伪装成功）；
  - `CANCELLED` → `CANCELLED`；
  - `FORBIDDEN` → `DENIED`；
  - 其余 → `FAILED`；
  - dispatch 抛异常同样转 `FAILED`，不允许未捕获或假成功。
- 快捷键不再走 `platform_shortcut_*` raw invoke，改为 `core.subscribe(null, …)` 监听 `platform.shortcut` 事件后在前端分发。
- 文件选择 DTO 映射为 `PickedFile`；`bytes()/read()` 走 `platform.file.read_chunk`（8MiB 分块、`eof` 终止），不再有 `platform_read_file_chunk` raw invoke。
- 通知 permission/request 把桥结果码归一为 `PermissionState`（`DENIED→denied`、`CANCELLED→prompt`、其余 `unsupported`）。
- 契约 platform 域**没有 screenshot action**：`screenshot.capture` 直接返回 `UNSUPPORTED`，不做 raw invoke 兜底。

自查：`grep -rn 'invoke("platform' src` 退出码 1（无匹配）。`tauri-core.ts` 内保留的 `invoke("core_subscribe")` / `invoke("core_capabilities")` 是 `CoreHandle` 适配器自身的桥传输实现，不属于被禁的 `platform_*` raw IPC。

### 2.2 `capabilities()` 不再说谎

- 构造平台端口时异步 `refreshCapabilities()` 探测一次；同步 `capabilities()` 读闭包缓存，**探测完成前**返回 `pendingCapabilities()`：所有 flag `{ supported:false, reason:"尚未探测核心能力" }`，`secrets` 为 `{ supported:false, storage:"none" }`，绝不乐观默认 `true`。
- `deriveCapabilities(raw)` 从 `core_capabilities.platform` 段逐 flag 派生：
  - 缺失该 flag → `supported:false`，reason“核心能力清单未报告…”；
  - 显式 `false` → `supported:false`，reason“…不可用”；
  - `true` → `supported:true`。
- `secrets.storage`：仅当 `secrets_os_backed === true` 才报 `{ supported:true, storage:"os_keychain" }`；否则按 `file` / `none` 如实报（无 OS 钥匙串时不谎称 `os_keychain`）。
- `tauri-core` 适配器 `capabilities()` 透传 `raw.platform`，使派生有真实数据来源。

### 2.3 服务器地址配置 + 切换 + 首启填写

- store 新增 `serverConfig` / `serverSetupRequired` 状态与 `loadServerConfig` / `saveServerConfig`：
  - 启动先 `dispatch app.server.config.get`；失败或桥未实现（返回 null）时**不伪造默认地址**。
  - 保存走 `dispatch app.server.config.set { base_url }`；成功后先 `sessionBoundary("server-switch")` 清掉旧服务器的会话/消息/联系人/未读/本地缓存（`SessionBoundaryReport` 可观察），再 `bootstrap()` 重新拉取，**不沿用旧服务器缓存**。
- 首启引导：`bootstrap()` 先读 config；当投影失败且为连接类错误（`OFFLINE` / `DEPENDENCY_UNAVAILABLE` / retryable）且 `serverConfig.source === "default"` 时置 `serverSetupRequired:true`，`AppView` 优先渲染 `ServerSetupGuide`（`src/shell/server-setup.tsx`，自带输入/保存/重试/连接状态/错误提示）。若 `config.get` 本身失败（无法确认 source），走诚实错误屏，不弹引导。
- 真实设置入口：
  - 路由 `server_settings` → `#/settings/server`（authenticated）；
  - `app.tsx` 的 `case "server_settings"` 挂载并行 agent 落地的 `ServerSettingsPage`（`src/features/settings/server-settings-page.tsx`，导出签名 `{ onClose?: () => void }`，已核对匹配）；
  - `app-shell.tsx` 状态栏新增 `server-settings-entry` 按钮作为真实导航入口（非死链）。

### 2.4 断线重连

- 新增 `src/shell/connection-manager.ts` 的 `ConnectionManager`（不依赖 React，经 `ConnectionStore` 最小接口回写）：
  - 退避：500ms 起、2× 倍增、上限 30s、±20% 抖动；
  - `handleDispatchFailure` 仅对 `OFFLINE` / `DEPENDENCY_UNAVAILABLE` / retryable 触发退避重连；
  - `handleConnectionEvent` 归一 `online/connecting/offline`（兼容 `connected/reconnected/up`、`reconnecting`、`disconnected/down`）；
  - `start()` 先 `app.connection.status` 探一次（桥未实现时保持 `unknown`，不编造在线）；`attemptReconnect()` 发 `app.connection.reconnect`，ok 但未 online 则继续退避等事件。
- store 接线：
  - `applyEvent` 新增 `app.connection` case 转发给 manager sink；
  - `noteConnectionRecovered` 置 `connection.phase=online`、`connectionEpoch+1` 并 toast；`noteConnectionOffline` 在状态转换时 toast（成功/失败都有可观察痕迹，不允许“什么都没发生但显示正常”）；
  - `AppProvider` 挂载 manager 并 `start()`；
  - 事件订阅 effect 依赖加入 `connectionEpoch`：恢复时 cleanup 后用新 cursor 重新 `core_subscribe`（tauri-core 适配器始终发 `core_subscribe { cursor }`）；
  - 恢复 effect：`connectionEpoch>0 && session.phase==="authenticated"` 时 `loadWorkspace()` 补拉会话列表/未读/联系人/申请/偏好；
  - `bootstrap` 拆为独立 effect（仅依赖 core/store/boundaryGeneration），避免离线瞬态重跑 bootstrap 打错误屏。
- UI：`app-shell.tsx` 的 `ConnectionBanner` 仅在 `connecting/offline` 显示，`data-testid="connection-banner"`、`data-phase` 为真实阶段，文案带第 N 次尝试与 `lastError`；`online/unknown` 不占位、不假装正常。

---

## 3. 一号目标链路核对（登录/注册/恢复/会话/聊天/发文本/未读）

结论：**均走 `core_dispatch` / `core_subscribe`，未发现 fixture 或 `lib/http` 旧 fetch 路径残留。**

- `grep -rn "request(\|fetch(" src/features/auth src/features/chat` 无匹配。
- `src/features/auth`：`login-page.tsx` 用 `ACTIONS.login`（5 处）、注册走 `ACTIONS.register`（2 处）、`restore-page.tsx` 走 `ACTIONS.restore`、`qr-login-page.tsx` 走 `ACTIONS.qrCreate/qrSwitchAccount/qrCancel`、`lock-screen.tsx` 走 `ACTIONS.unlock`、`logout` 走 `ACTIONS.logout`；均经 `useCoreAction()`/`core.dispatch`。
- `src/features/chat`：`chat-page`/`conversation-list`/`chat-view`/`composer`/`message-row` 全部经 core：`messagesPage`、`messageSend`（6 处）、`messageRead`、`messageRetry/Recall/Forward`、`conversationPin/Mute`、`draftSave/draftGet`、`mediaUploadBegin/Part/Complete/Cancel`、`mediaBlobGet`。
- 会话列表与未读：会话列表由 store `loadWorkspace()` 经 `ACTIONS.conversationsList` 拉取；未读总数由 store 汇总 `conversations[].unread`，并由 `unread.updated` 事件增量更新；`messageRead` 上报已读。聊天页未读/消息投影来自 core 事件订阅，不是本地 fixture。
- 桌面端旧 HTTP 兜底 `src/lib/http.ts` 仅作为遗留传输模块保留（守卫 ledger 内），其 `baseUrl()` 已不再写死端口；auth/chat 业务域不调用它。

---

## 4. 自检结果（均为最终字节上真实运行）

工作目录：`apps/desktop-web`。

### 4.1 `npx tsc --noEmit`

```
TSC_PASS（退出码 0，无类型错误）
```

### 4.2 `npx vitest run`（用户指定原样命令，全量并行，真实跑完）

```
 Test Files  1 failed | 29 passed (30)
      Tests  3 failed | 308 passed (311)
   Duration  487.52s（jsdom 30 次创建，环境慢但本次无 worker 启动错误）
```

3 条失败全部位于 `src/lib/core-transport.test.ts` 静态守卫用例，**非本任务改动引入**，归因见第 5 节。其余 308 条全绿，含本任务新增 `tauri-platform.test.ts` 12 条。

> 备注：本机 jsdom 并行 worker 在更早的批次里曾出现启动超时；本次原样 `npx vitest run` 已完整跑完。为定位覆盖，另用 `--no-file-parallelism` 分批串行跑过全部 30 个测试文件，结果与全量一致（仅上述 3 红）。未改任何测试阈值。

### 4.3 `npm run build`

```
✓ 1807 modules transformed.
dist/index.html                             1.11 kB │ gzip:  0.68 kB
dist/assets/wxlike-core_bg-*.wasm          520.66 kB │ gzip: 185.06 kB
dist/assets/wxlike-core-*.js                17.42 kB │ gzip:   5.53 kB
dist/assets/wasm-core-*.js                   2.27 kB │ gzip:   1.16 kB
dist/assets/index-*.css                     45.41 kB │ gzip:   9.01 kB
dist/assets/index-*.js                      621.72 kB │ gzip: 191.43 kB
✓ built in 6.75s
```

`dist/` 非空（index.html + assets js/css/wasm），构建通过（仅 chunk >500kB 的既有体积提示，非错误）。

### 4.4 `node ../../scripts/check-tauri-host.mjs --require-built`

```
OK: 默认桌面宿主 = 新 UI，桥在双 CSP 交集下存活，产物已就位
HOST_EXIT=0
```

### 4.5 `grep -rn 'invoke("platform' src`

无任何输出，退出码 1（为空）。

### 4.6 `grep -rn "127.0.0.1:8099" src`

仅出现在测试与并行 agent 的一个 placeholder：

- `src/features/settings/server-settings-page.test.tsx`（8 处，测试夹具，允许）；
- `src/lib/core-transport.test.ts:884`（测试 localStorage 夹具，允许）；
- `src/shell/session-boundary.test.tsx:44`（测试夹具，允许）；
- `src/features/settings/server-settings-page.tsx:230` 的 `placeholder="http://127.0.0.1:8099"`——**并行 agent 的生产文件**，仅为输入框示例占位符，不是实际连接默认值（真实默认地址来自 `app.server.config.get` 的 `default_base_url`）。因 `features/**` 不在本任务可改范围，未代为修改，在此显式标记，建议并行 agent 换成非端口示例或移除。

本任务负责的 `src/shell/**`、`src/lib/**`、`src/app.tsx`、`src/main.tsx` 生产代码中**零** `127.0.0.1:8099`。

---

## 5. 已知红测与归因（非本任务引入，未改阈值）

`src/lib/core-transport.test.ts` 78 条中 3 红（75 passed），失败用例：

1. `今天判定为绿：七域全 core，零遗留违例（条数来自扫描，不是写死的常量）`
2. `七域全 core：阻塞名单为空，已迁移域只许「经公共 request() 走核心」这一种用法`
3. `注入通道本身是活的：只加一行注释 → 依旧判绿，违例条数一字不变`

根因（`node scripts/check-core-transport.mjs --json` 实证）：

```
problems = [
  "shell 域 features/settings 本应只用 CoreHandle，却碰了遗留出口：{\"legacy_token\":3}"
]
```

3 条 `legacy_token` 精确指向并行 agent 新增的 `src/features/settings/server-settings-page.tsx` 中本地 useState setter `setBaseUrl(...)`（约 109 / 150 / 224 行），被守卫正则 `/\bsetBaseUrl\(/` 误判为遗留 `lib/http.ts` 的 `setBaseUrl` 出口调用。该文件为未跟踪新文件（`git status` 中 `??`），在 HEAD `985d08d` 干净树上不存在，故这 3 红由并行 agent 的在途文件引入，**与本任务改动无关**。

- 本任务 `src/shell/**`、`src/app.tsx`、`src/main.tsx` 对守卫 `problems` 零贡献。
- `src/lib/http.ts` 命中 6 条 `violations`（`baseUrl/setBaseUrl/saveSession/direct_fetch/legacy_base` 等），均为**遗留 HTTP 传输模块自身**（HEAD 第 331 行已有 `fetch(baseUrl() + path, …)`），属守卫 ledger 记录的旧出口，不在阻塞 `problems` 内；本任务对该文件仅删除写死端口默认值（4/2），未新增任何 fetch。
- 建议并行 agent 将该本地 setter 改名（如 `setBaseUrlState`）以避开守卫正则；`features/**` 按分工不由本任务修改，故只记录、不代改。

---

## 6. 跨 agent 依赖与待联调

1. **Rust 桥（ui/src-tauri，并行进行中）**：`platform.*`、`media.blob.get`、`app.server.config.*`、`app.connection.*` 桥可能暂时回 `NOT_IMPLEMENTED`。前端已按“失败不当成功”处理：平台能力降级为 `UNSUPPORTED`（带桥 message）、`config.get` 失败走诚实错误屏、`app.connection.status` 未实现保持 `unknown`、重连失败持续退避并显示真实 banner。桥落地后需联调一次真实 dispatch/事件。
2. **服务器设置页（features 并行）**：`ServerSettingsPage` 已落地且 props 与 `{ onClose?: () => void }` 匹配；shell 已提供 `#/settings/server` 路由与状态栏入口。若其导出/props 后续变化，需同步 `src/app.tsx` 的 `case "server_settings"`。
3. **`useCoreAction()` 与 `PlatformPort`**：签名均未动，并行 features 可继续按原方式 dispatch / 选文件读文件。
4. **重连 cursor 说明**：契约 `app.connection` 事件 payload 为 `{state,base_url,attempts,last_error,last_event_at_ms}`，**不含 cursor 字段**。恢复时 `core.subscribe(null, …)` → tauri-core 适配器发 `core_subscribe { cursor:null }`，由桥按最新位点续推；若桥要求持久化 cursor 续传，需在契约/事件中补 cursor 字段后再接线。
5. **首启引导与设置页关系**：`ServerSetupGuide` 是 shell 自有全屏页（不依赖 features），用于 `source=="default"` 且连不上的首启；进入主界面后用户可经状态栏入口打开 `ServerSettingsPage` 切换服务器，二者都走同一套 `app.server.config.get/set` + `sessionBoundary("server-switch")`。

---

## 7. 行尾处理说明（与任务提示的差异，已用 git 证据校正）

任务提示称“源文件是 CRLF，改文件时保持 CRLF”。但本检出实测为**逐文件混合行尾**，且 `core.autocrlf` 未设置（false）：

- HEAD 为 **LF**：`app.tsx`、`shell/router.tsx`、`shell/app-shell.tsx`、`shell/adapters/tauri-core.ts`、`shell/platform/detect.ts`、`shell/platform/tauri-platform.ts`；
- HEAD 为 **CRLF**：`shell/store.tsx`、`lib/http.ts`、`shell/core-contract.ts`（用户预改，未触碰）；
- 未改动文件（`main.tsx`、`features/auth/login-page.tsx`、`shell/ui.tsx` 等）工作树均为 LF。

为避免“整文件重排”（提示明确禁止），最终按**每个文件的 HEAD 行尾**逐一对齐：6 个 LF 文件去 CR，`store.tsx`/`http.ts` 保持 CRLF；3 个新增文件采用与 `shell/platform` 目录多数文件一致的 LF。对齐后 `git diff --numstat` 恢复为内容级改动（如 `app.tsx 24/6`、`router.tsx 5/0`），不再是整文件 470/452 的行尾噪声。若父 agent 侧统一要求 CRLF，可在评审后用一次纯 EOL 归一提交处理，但那会产生整文件 diff，故未在本任务内做。

---

## 8. 未做事项

- 未 `git commit`、未 `git push`（按要求）。
- 未运行 `npm ci` / `npm install`（node_modules 已就绪）。
- 未修改 `src/features/**` 任何文件、未改测试阈值、未跑格式化器。
- 未对 Rust 侧与并行 features 侧做联调（桥/设置页仍在并行开发）；联调与 3 条守卫红测的最终消除依赖第 5、6 节的并行改动。

---

## 9. 第三轮：cursor 续订（真实 core_subscribe 续订）

背景：Rust 桥已完成 `emit_core` 每条事件带对象形态 `cursor: {stream_id, cursor}`、`support_subscribe.inc` 的 `subscribe()` 支持按 `EventCursor` 补发，并在补不出时回 `gap:true + reason + refetch + replayed + 回执 cursor`。此前前端固定发 `{cursor:null}` 且把 `core_subscribe` 返回值丢弃，本轮补齐。

### 9.1 改动文件（均在 `src/shell/**`）

- `core-contract.ts`
  - `EventEnvelope` 增加 `cursor?: EventCursor`（Rust 发对象，不是字符串）。
  - 新增 `ResumeAck`，字段照 Rust 实际返回：`subscribed / stream_id / cursor / head / replayed / replayed_from / replayed_to / gap / reason / refetch`。
  - 新增 `ResumeUnavailable`（`{unavailable:true,code,message?}`）、`ResumeResult = ResumeAck | ResumeUnavailable`、`SubscribeOptions { onResume? }`。
  - `CoreHandle.subscribe` 增加可选第三参 `options?: SubscribeOptions`（wasm/unavailable/fixture 实现因参数可选无需改签名即兼容）。
- `adapters/tauri-core.ts`
  - `subscribe()` 不再 `invoke(...).catch(()=>{})` 丢回执：`await invoke("core_subscribe",{cursor})` 后经 `parseResumeAck` 归一，调 `options.onResume`。
  - 兼容裸回执与 `{ok:true,data}` 包裹；`NOT_IMPLEMENTED`/invoke 异常 → `unavailable(code)`（网络类 `SUBSCRIBE_FAILED`）；回执缺 `cursor` → `BAD_ACK`。**绝不伪造 `gap:false`**。
- `cursor-store.ts`（新增）：sessionStorage 键 `wxlike-core-cursor:<serverBaseUrl>::<accountId>`，提供 `loadStoredCursor / saveStoredCursor / clearStoredCursor(scope?)`；无参 clear 扫掉本前缀全部键；存储不可用/坏 JSON 静默降级。
- `store.tsx`
  - `AppStore` 私有 `lastCursor` 内存字段 + `getLastCursor / rememberCursor / clearLastCursor / hydrateCursor`。
  - `applyEvent` 顶部记 `event.cursor`；`session.state` 投影落地后按正确服务器+账号 scope 再持久化一次（登录事件在投影落地前账号还是 anon）。
  - `sessionBoundary`（logout/account-switch/lock/server-switch）调 `clearLastCursor()`，内存 + sessionStorage 全清。
  - `loadWorkspace` 开头 `hydrateCursor(target)`（同服务器+账号刷新页面可回填；边界已清则读不到）。
  - `handleResume(core, result)`：`unavailable` → 写 `resumeStatus`、toast“续订能力不可用（老桥未返回 core_subscribe 回执），已全量刷新”、`loadWorkspace`；`gap=true` → `rememberCursor(ack.cursor)` 重置位点、`planRefetch` 分类、带 reason 中文的 toast、`loadWorkspace` 全量补拉；`gap=false` → 记 `resumed` 状态与 `replayed`，不弹缺口 toast。
  - 抽出 `subscribeCoreEvents(core, store, generation)`：**一律带 `store.getLastCursor()`（没有才 null）**，事件按代次过滤，`onResume` 转发 `store.handleResume`；`AppProvider` 订阅 effect 改用它，断线恢复 `connectionEpoch` 变化重订阅时不再固定 null。
- `adapters/fixture/fixture-core.ts`：`subscribe` 记录 `lastSubscribeCursor/lastSubscribeOptions`；`emit()` 每条事件带 `cursor`；新增测试钩子 `lastSubscribeCursor() / lastSubscribeOptions() / emitResumeAck(ack) / emitResumeUnavailable(code?)`。
- 测试（新增 17 个用例）：`cursor-store.test.ts`（6）、`cursor-resume.test.ts`（6）、`adapters/tauri-core.test.ts` 订阅回执（5）。

### 9.2 lastCursor 存哪、何时写/读/清

- **内存**：`AppStore.lastCursor`（最近一条事件游标 / 回执 cursor）。
- **持久化**：`sessionStorage`，键按 `服务器 base_url + 账号 user_id` 隔离；只用会话级存储，避免跨标签/长期残留。
- **写入**：每条 `core://event` 的 `envelope.cursor`；`handleResume` 收到的 `ack.cursor`（桥确认的最新位点，gap 与否都先记住）。
- **读取/发送**：`subscribeCoreEvents` 在每次订阅（首启、`boundaryGeneration` 边界、`connectionEpoch` 断线恢复）时取 `store.getLastCursor()`，无则发 `null`。
- **清除**：`sessionBoundary` 统一清内存并扫掉 `wxlike-core-cursor:` 前缀全部 sessionStorage 键——服务器切换/退出/切号/锁定都不串。
- **刷新页面回填**：`loadWorkspace` 时 `hydrateCursor(target)` 从 sessionStorage 读回；若已被边界清掉则为 null（桥按最新位点订阅，安全降级）。

### 9.3 gap 各 reason 的处理（中文文案）

| reason | 含义 | 前端处理 |
| --- | --- | --- |
| `stream_reset` | 核心进程重启过，事件流重置 | toast“核心进程重启过，事件流已重置”，重置到 `ack.cursor`，`loadWorkspace` 全量补拉 |
| `journal_truncated` | 补发窗口已滚过，早期事件无法补放 | toast“补发窗口已滚过，早期事件无法补放”，同上 |
| `invalid_cursor` | 游标不可信 | toast“游标不可信，已改为全量重新同步”，同上 |
| `cursor_ahead` | 游标超前于核心日志 | toast“游标超前于核心日志，已改为全量重新同步”，同上 |
| 其它/ null | 通用缺口 | “事件补发存在缺口”，同上 |

`refetch` 清单经 `planRefetch` 映射到 `ACTIONS` 目录：shell 工作区四格（`conversationsList / relationsList / requestsIncoming / preferencesGet`）由 `loadWorkspace` 直接覆盖；映射到其它业务域（钱包/通话/视频/内容/文件/发现/小程序）的项 shell 不臆造参数 dispatch，交给对应页面在可见时刷新；未映射 action 同样落到 `loadWorkspace` 兜底。toast 会带 `refetch.length` 与识别出的核心 action 数。

### 9.4 不可用面不吞错

- 老桥 `NOT_IMPLEMENTED`、`core_subscribe` invoke 失败、回执形状无法解析：适配器回 `onResume({unavailable:true,code})`，store **不伪造 `gap:false`**，写 `resumeStatus.kind="unavailable"` 并 toast 明示“续订能力不可用，已全量刷新”，随后 `loadWorkspace`。
- 正常 `gap=false`：写 `resumeStatus.kind="resumed"`（含 `replayed`），不弹缺口 toast；断线恢复的“连接已恢复，正在补拉”toast 仍由 `noteConnectionRecovered` 发出，两条痕迹不冲突。

### 9.5 自检（最终字节真实运行）

- `npx tsc --noEmit`：PASS。
- `npx vitest run src/shell --pool=forks --no-file-parallelism`：**9 文件 / 65 用例全过**。
- `npx vitest run src/lib/core-transport.test.ts --pool=forks --no-file-parallelism`：**1 文件 / 78 用例全过**；`node scripts/check-core-transport.mjs --json` 的 `problems=[]`，本轮新增代码 `violations=0`（第一轮记录的 features/settings 3 条命名碰撞已被并行 agent 修复，守卫恢复全绿）。
- 附加回归（fixture 被 features 共用）：`features/auth`、`features/chat`、`features/settings/server-settings-page`、`features/contacts` 共 5 文件 / 30 用例全过。
- `npm run build`：PASS（`dist/assets/index-*.js` 625.97 kB，built in 6.55s，仅既有 chunk 体积提示）。
- 新增 17 个用例：`cursor-store.test.ts` 6、`cursor-resume.test.ts` 6、`tauri-core.test.ts` 订阅回执 5；三个测试文件合计 28 用例全过。

### 9.6 还没覆盖 / 已知边界

- **非 shell 工作区域的定向 refetch**：钱包/通话/视频/内容/文件/发现/小程序等 `refetch` 项目前统一由 `loadWorkspace` 覆盖 shell 四格，其它域需各自页面提供带参 loader 才能严格按清单定向补拉；shell 不臆造参数。
- **connection-manager 不直接订阅**：它只负责 `app.connection.reconnect` 与退避；真正的 `core_subscribe` 重订在 `AppProvider` effect（`connectionEpoch` 变化），已带 `lastCursor`。
- **持久化范围**：游标用 sessionStorage（标签会话级，随标签关闭清除）；若要求跨标签/浏览器重启续传，需改 localStorage 或依赖桥侧 journal（Rust 核心侧已保留补发日志，前端 sessionStorage 仅作本次会话快速续传）。
- **真机联调未做**：本轮用 fixture 与 tauri-core 单测覆盖回执解析/失败映射/gap 分类；真实 Rust 桥的 gap 补发、`replayed` 计数与 `app.connection` 恢复时序需在桥联调时验证。
- 未 `git commit`/`push`；未改 `src/features/**`（`adapters/fixture/fixture-core.ts` 属 `src/shell/adapters`，在允许范围内）；未跑 `npm ci`。

---

## 10. 第四轮：cursor 持久化对齐 + resume registry + 锁定态 UI

> 契约来源：`/home/user/.doubao/agent_mode/workspace/desktop-bridge-contract.md` 第四轮追加章节（一、resume registry；二、锁定态前端；三、cursor 跨重启）。只改 `src/shell/**` 与 `src/app.tsx`。

### 10.1 第 1 项：cursor 与桥持久化对齐

- **回执字段**：`ResumeAck` 新增可选 `persisted?: boolean`（桥侧水位是否落 SQLite；缺省视为未知，不臆造 true）。`reason` 中文解释补两条：`journal_lost`=持久层缺失或损坏、历史事件确实补不出来；`retention_expired`=已超出事件保留窗口。
- **进程重启不跳过刷新**：sessionStorage 里仍留旧 cursor 时，桥回 `journal_lost`/`stream_reset`（或 `retention_expired`/`invalid_cursor`/`cursor_ahead`）+ gap，`handleResume` 一律先 `rememberCursor(ack.cursor)` 把位点重置到桥确认值，再 `loadWorkspace` 全量补拉；新增 `HARD_RESET_REASONS` 集合，即使回执 `gap` 标志缺失，只要 reason 属于硬重置集合也强制全量，杜绝“本地有 cursor 就跳过刷新”。
- **换服务器冷订阅（前端半）**：`saveServerConfig` 成功 → `sessionBoundary("server-switch")` → `clearLastCursor()`（内存 + sessionStorage 前缀全清）并置 `forceColdSubscribe`；下一次 `subscribeCoreEvents` 经 `consumeColdSubscribe()` 一次性消费该标志，**首次订阅固定发 `null`（冷订阅）**，随后 `bootstrap`/`loadWorkspace` 全量拉会话与未读，不沿用旧服务器缓存。
- **桥持久水位缺口登记（不自造 action）**：契约没有提供“按服务器清持久游标水位”的 action，前端不编造。当前依赖桥侧 `app.server.config.set` 成功后重建 Http 基址、丢弃旧 hub 连接并清水位（契约 §三）；前端的保守对齐就是上面的“换服务器首次订阅一律 null + 全量刷新”。**若后续桥新增 `app.server.config.clear_watermark`（或同类）action，应在 `saveServerConfig` 成功路径补一次调用**，并在本节更新。
- 退出/换号/锁定同样走 `sessionBoundary` 清游标 + 冷订阅，不同服务器/账号游标不串。

### 10.2 第 2 项：resume registry（基础设施）

- 新文件 `src/shell/resume-registry.ts`，签名按契约第一节冻结：`ResumeReason`（七种）、`ResumeContext { refetch, reason }`、`ResumeHandler`、`registerResumeSubscriber(id, handler): () => void`、`useResumeOnReconnect(id, handler): void`、`notifyResume(ctx): Promise<void>`。
- **注册语义**：`Map<id, handler>`；同一 id 重复注册替换旧 handler 并 `console.warn`；返回的注销函数只在 map 当前 handler 仍是本次注册时删除（旧注销不会误删替换后的新 handler）。
- **错误面**：`notifyResume` 用 `Promise.allSettled`，单条 handler 失败不中断其它订阅者；失败逐条 `console.error`，并经 `__setResumeToastSink`（AppProvider 挂载时注入 `store.toast`）汇总提示“有 N 个页面刷新失败，请手动刷新”，不静默。无订阅者时直接 resolve。
- **hook**：`useResumeOnReconnect` 用 `useRef` 包最新 handler，effect 仅依赖 `id` 注册一次，避免每次渲染重注册；卸载自动注销。
- **store 接线（先刷新后通知）**：
  - `handleResume` 的 gap 路径：`await loadWorkspace(core)` 落地新 store 后，`notifyResume({ reason: toResumeReason(ack.reason), refetch: ack.refetch })`；unavailable（老桥/坏回执）路径同样在全量刷新后以 `reason:"unknown"` 通知。
  - gap=false（正常续上）记录 `lastResumeContext`（reason/refetch）但不广播；断线恢复路径由 AppProvider 的 `connectionEpoch` effect 在 `await store.loadWorkspace(core)` 后调 `store.notifyReconnectResume()`（每个 epoch 仅一次，`recoveryNotifyEpoch` ref 去重），无回执时保守发 `unknown`。
  - 只有**已挂载**订阅者会被调用；features 各页按契约表（钱包/通话/视频/文件/小程序）在挂载时注册，shell 不臆造参数。本轮未改 `src/features/**`。

### 10.3 第 3 项：锁定态 UI 与平台操作策略

- 新文件 `src/shell/lock-policy.ts`，文件头注明“镜像 `ui/src-tauri/src/core_bridge/dispatch.inc::lock_policy`，改一边必须改另一边”。
  - `lockDecision(actionId): "allow"|"deny"|"protected"`：allow 22 条（窗口 4 个、托盘角标、通知 permission/request、自启 get/set、快捷键 register/unregister、`app.server.config.get`、`app.connection.status/reconnect`、`security.unlock/lock`、`identity.session.projection/restore/logout`、`secrets.status`、`app.info`、`app.capabilities`）；deny 9 条（`platform.notification.show`、`platform.secrets.*`、`platform.file.*`、`platform.clipboard.write`、`app.server.config.set`）；其余 protected。
  - `lockDenyReason(actionId): string | null`：返回中文原因（剪贴板/文件/密钥/通知展示/服务器写入），由调用方拼“请先解锁”。
  - 运行时 `isSessionLocked()` 来源由 AppProvider 注册 `() => store.getSnapshot().session.phase === "locked"`；未注册/异常按未锁定处理（fail-open 给桥裁决）。
- **store 错误处理**：`handleError` 在 `FORBIDDEN` 且 `session.phase === "locked"` 时不走通用 toast，改为 `raiseLockPrompt(actionId, message)` 写 `lockPrompt` 状态；`useCoreAction` 把 actionId 透传给 `handleError`。
- **解锁入口（不重画锁屏）**：`src/app.tsx` 新增 `LockPromptHost`（挂在 AppProvider 内、AppView 之后）：锁定提示条展示桥原文案与 action，“前往解锁”按钮 `navigate({id:"lock"})` 复用既有 `features/auth/lock-screen.tsx`；解锁成功（投影回到 authenticated）自动清提示，也可手动关闭。shell 不实现口令表单。
- **平台操作前置拦截**：`tauri-platform.ts` 的 `dispatchPlatform` 在发 dispatch 前查 `isSessionLocked() && lockDecision(actionId)==="deny"`：直接返回 `PlatformFailure{code:"DENIED", message:"锁定状态下不可用：<reason>，请先解锁"}`，不发请求、不显示成网络/参数错误；allow 动作（窗口 4 个、托盘角标、通知权限、自启、快捷键等）正常 dispatch；若 allow 动作仍被桥回 `FORBIDDEN`（前后端策略漂移），按 DENIED + 桥原文案返回并 `console.warn("[lock-policy] ... 漂移")`；protected 不适用平台操作（仅 deny 短路，其余交给桥裁决）。

### 10.4 自检（最终字节真实运行）

- `npx tsc --noEmit`：PASS。
- `npx vitest run src/shell src/lib/core-transport.test.ts --pool=forks --no-file-parallelism`：**12 文件 / 162 测全过**（守卫 78 测仍全绿）。
- 全量回归 `npx vitest run --pool=forks --no-file-parallelism`：**36 文件 / 353 测全过**。
- `npm run build`：PASS（`dist/index.html` 1.11 kB，`assets/index-*.js` 633.12 kB、css 46.18 kB、wasm 520.66 kB，9.61s，仅既有 chunk 体积提示）。
- `grep -rn 'invoke("platform' src`：为空（exit 1）；生产代码无 `127.0.0.1:8099` 写死。
- 新增 18 个用例：`lock-policy.test.ts` 5、`resume-registry.test.ts` 6、`cursor-resume.test.ts` +2（journal_lost 全量、换服务器冷订阅）、`platform/tauri-platform.test.ts` +5（锁定 deny 短路、allow 放行、漂移 warn、未锁定不拦截）。

### 10.5 还没覆盖 / 已知边界

- **未与真实 Rust 桥联调**：`persisted` 字段、`journal_lost`/`retention_expired` 真机回执、桥侧“换服务器清水位”的时序与 `app.server.config.set` 后重订阅行为，需桥联调验证；当前由 fixture/单测覆盖前端契约形状与分支。
- **resume registry 仅完成 shell 基础设施与 store 接线**：features 各页面（钱包/通话/视频/文件/小程序）的 `useResumeOnReconnect` 注册由对应域后续接入；未在本轮改 `src/features/**`。
- **锁定提示条是轻量 banner**：真正锁屏仍由 `features/auth/lock-screen.tsx` 在 `phase==="locked"` 时全屏渲染；若 `FORBIDDEN` 先于 `session.state` locked 事件到达，banner 先可见并可跳转，全屏锁屏待投影翻转。
- **换服务器清水位依赖桥**：前端无显式清水位 action（见 10.1 缺口登记），当前以冷订阅 null + 全量刷新保守对齐。
- 未 `git commit`/`push`；未跑 `npm ci`；`src/app.tsx` 属本轮允许路径，其余改动均在 `src/shell/**`。

---

## 11. 第五轮：显式清水位、锁策略单一来源、锁定提示早到竞态

> 本轮只改 `src/shell/**`（含新增测试）；`src/app.tsx` 经核对无需改动（第四轮 `LockPromptHost` 已能展示合并后的文案）；`tsconfig.json` 无需改（`resolveJsonModule` 第一轮已开）；未碰 `src/features/**`，未 commit/push。

### 11.1 第 1 项：`app.connection.watermark.clear` 显式清水位

- `core-contract.ts`：`ACTIONS.connectionWatermarkClear = "app.connection.watermark.clear"`；参数 `{ scope?: "current" | "all" }`；回执类型 `ConnectionWatermarkClearData { cleared: boolean; scope: "current"|"all"; watermarks: number; events: number; server: string|null }`，字段对齐 Rust 持久层（`ui/src-tauri/src/store.rs::core_scope_clear/core_all_scopes_clear`、`core_bridge/support_persist.inc::clear_persisted_scope/clear_all_persisted_scopes`）。**截至本轮 Rust `dispatch.inc::act_app_connection` 尚未路由该 action**（当前落 `unrouted`），老桥会回 `NOT_IMPLEMENTED`；前端按冻结形状落类型并对失败诚实降级，不伪造成功。
- **调用时机与 scope 选择**：`saveServerConfig` 在 `app.server.config.set` 成功之后、`sessionBoundary("server-switch")` 与 `bootstrap` 之前 `await clearServerWatermark(core)`，固定传 **`scope:"all"`**。理由：换服务器意味着旧服务器事件流整体作废，`all` 覆盖旧/新及任何残留 scope，不依赖前端猜测桥内归一化 scope 键；且 `app.server.config.set` 服务端本身已清 old/new 两个 scope（`server.inc`），显式调用是双保险。若后续 Rust 只支持 `current`，只需改 `clearServerWatermark` 内一处 scope 常量。
- **报告落盘**：`SessionBoundaryReport` 新增可选 `watermarkClear?: WatermarkClearReport`（`attempted/ok/scope/cleared/watermarks/events/server/code/message`）；`sessionBoundary(reason, extra?)` 第二参透传，异步 purge 回写报告时经 `...report` 保留该字段。
- **失败语义（不静默、不回滚已生效的切服务器）**：清水位失败不回滚已持久化且桥已 `set_server` 的 config.set，但报告 `ok:false` 并弹 error toast“服务器地址已保存，但持久水位未显式清理（<code/message>），已按冷订阅处理”；随后 `sessionBoundary` 清 `lastCursor` 并置 `forceColdSubscribe`，下一次订阅发 `null` + 全量刷新。成功且 `watermarks+events>0` 时弹 info toast“已清理旧服务器持久水位（N 条游标、M 条事件）”。
- **登出/换号**：继续走既有 `sessionBoundary`（清内存游标 + 冷订阅）；桥侧 `identity.session.logout`/`qr_login.switch_account` 已调 `clear_all_persisted_scopes`（`support_persist.inc`）。前端不把异步 dispatch 塞进同步的 `sessionBoundary`（避免事件路径与既有测试抖动）；若后续要统一收口，可在边界内 best-effort 调一次 `scope:"all"`。
- **多窗口**：store 游标是 per-webview 的；本窗口清理后 `clearLastCursor()` + 强制冷订阅发 `null`。其它窗口下一轮带旧游标订阅时，桥回 `stream_reset`/`journal_lost` + gap，走第三/四轮既有全量刷新，无需跨窗口信号。
- 本节取代 10.1 中“前端没有独立清水位 action、不自造”的缺口登记：契约新增该 action 后已在换服务器路径显式调用；桥未实现期间的降级行为即上述冷订阅兜底。

### 11.2 第 2 项：锁策略改消费 `contracts/lock-policy.json` 单一来源

- 重写 `src/shell/lock-policy.ts`：`import policy from "../../../../contracts/lock-policy.json"`（`apps/desktop-web/src/shell` 到仓库根 `contracts/` 实际为 **4 级** `..`；任务消息里的 3 级只到 `apps/`，已按真实相对位置算准）。用 `policy.allow` 建 `Set`、`policy.deny` 建 `Map<action,reason>`、`policy.deny_prefixes` 建前缀表；**导出签名保持不变**：`LockDecision`、`lockDecision(actionId)`、`lockDenyReason(actionId)`、`setLockStateSource`、`isSessionLocked`（运行时锁定源保留）。
- 文件头注释改为“来源：`contracts/lock-policy.json`，禁止本地再写一份清单”；deny 原因直接用 JSON 文案，前后端同一句话（如剪贴板“锁定状态下不可写剪贴板”、切服务器“锁定状态下不可切换服务器（会作废当前解锁会话）”）。
- `tsconfig.json` 已开 `resolveJsonModule: true`（本轮未改任何其它严格度选项）；JSON 在 `src` 之外，靠 import 图纳入编译，`tsc` 通过。
- 守卫 `node ../../scripts/check-lock-policy.mjs` 与 `--strict-frontend` 均 EXIT=0：脚本识别到本文件已 `import policy from ...contracts/lock-policy.json` 而跳过硬编码扫描；当前 JSON 为 `allow=23`（含第五轮新增 `app.connection.watermark.clear`）、`deny=9`、`deny_prefixes=2`。
- `lock-policy.test.ts` 重写为直接遍历 JSON 断言（不再在测试里另抄一份清单），并逐字校验每条 deny 原因等于 JSON 文案；`tauri-platform.ts` 无需改（仍按 `lockDecision/lockDenyReason/isSessionLocked` 消费，前置 deny 短路与 allow 漂移 warn 保持第四轮行为）。

### 11.3 第 3 项：锁定提示早到竞态 `pendingLockDenial`

- `AppState` 新增 `pendingLockDenials: PendingLockDenial[]`（`{actionId,message,atMs}`），`initialState=[]`。
- `handleError` 的 `FORBIDDEN` 改为**显式分支**（不靠文案匹配；锁定错误绝不走通用网络/参数错误 toast）：
  - 当前已 `locked`：`presentLockDenials([...pending, 本次])` 合并成一条 `lockPrompt`（N>1 时文案为“锁定状态下有 N 个操作被拒绝：<首条原因>”，N=1 用原文案），随后清空 pending；
  - 当前非 `locked`：`queueLockDenial` 按 `actionId::message` 去重入队，**不弹 banner、不落普通 toast**，并启动 15s 兜底定时器。
- **投影钩子集中在私有 `set()`**：`session.phase` 发生变化时调 `handleSessionPhaseTransition(next)`：进入 `locked` → 合并 pending 为一次提示；回到 `authenticated`（解锁）→ 清定时器并丢弃 pending，不重复弹、不补弹。`applyEvent`/`refreshSession`/`bootstrap` 所有 session 写入都经 `set()`，无需逐处埋点。
- **15s 兜底**：定时器到期仍未进入 locked → `expirePendingLockDenials` 清空队列、`console.warn("[lock] FORBIDDEN 但会话未进入锁定态，按普通错误处理一次：...")`，并按普通 error toast 处理一次（这是显式兜底分支，不是锁定错误走通用 toast）；定时器触发后置 null，只兜底一次。
- **与会话边界协同**：`sessionBoundary("lock")` 保留 pending（紧接着的 locked 投影要合并）；`logout`/`account-switch`/`server-switch` 清空 pending 与定时器（新会话不背旧拒绝）。
- `src/app.tsx` 的 `LockPromptHost` 无需改：第四轮已渲染 `lockPrompt.message` 与“前往解锁”按钮（`navigate({id:"lock"})`，复用 `features/auth/lock-screen.tsx`，shell 不重画锁屏）；合并后的 N 条文案直接展示。

### 11.4 自检（最终字节真实运行）

- `npx tsc --noEmit`：PASS（`TSC_EXIT=0`）。
- `npx vitest run src/shell src/lib/core-transport.test.ts --pool=forks --no-file-parallelism`：**14 文件 / 169 测全过，`VITEST_EXIT=0`**（2026-12-06 06:59 运行，Duration 290s；含 `core-transport` 78 测、`lock-denial-race` 4、`watermark-clear` 2、`lock-policy` 6、`cursor-resume` 8、`tauri-platform` 17 等）。
  - 说明：本轮中途并行 agent 的 `cargo test`/features 测试占满资源时，forks worker 冷启动偶发 `Timeout waiting for worker to respond`（vitest 硬编码 `START_TIMEOUT=60s`，非断言失败）；待并行任务结束、机器空闲后同一条命令复跑全绿。单文件 `--pool=forks` 探测与最终合并跑均通过。
- `node ../../scripts/check-lock-policy.mjs` 与 `node ../../scripts/check-lock-policy.mjs --strict-frontend`：均 EXIT=0（`allow=23 deny=9 deny_prefixes=2`；前端文件因 `import policy from ...contracts/lock-policy.json` 被识别为已迁移）。
- `grep -rn 'invoke("platform' src`：为空（无新增 raw IPC）。
- 新增测试：`lock-denial-race.test.ts` 4 个（入队去重+locked 合并、解锁/回 authenticated 丢弃、15s 兜底一次+warn、已锁定立即提示）、`watermark-clear.test.ts` 2 个（成功 scope=all+报告+冷订阅、NOT_IMPLEMENTED 失败警告+冷订阅）；`lock-policy.test.ts` 重写为 6 个 JSON 驱动用例。

### 11.5 还没覆盖 / 已知边界

- **Rust 桥 action 尚未落地**：`app.connection.watermark.clear` 在本轮 Rust `dispatch.inc` 未路由（底层清理函数已存在）；前端按冻结回执形状编码，老桥 `NOT_IMPLEMENTED` 走“警告 + 冷订阅”降级。待 Rust 落地后需联调核对真实字段名（`cleared/scope/watermarks/events/server`）与 `scope:"all"` 的实际解析（是否清全部 scope）。
- 未与真实 Rust 桥联调；`src/features/**` 未改；未 `git commit`/`push`；`tsconfig.json` 与 `src/app.tsx` 本轮均无需改动。
- 清水位固定 `scope:"all"` 的取舍见 11.1；若桥语义改为仅当前服务器，收敛点在 `clearServerWatermark`。

## 12. 第六轮：锁策略构建期 codegen 强制 + watermark.clear 账号级 scope

> 本轮只写 `apps/desktop-web/**`、新建 `scripts/gen-lock-policy-ts.mjs`、`.gitignore` 加一行；未碰 `ui/src-tauri/**` 与 `scripts/check-lock-policy.mjs`（Rust 桥子代理并行修改中）。未 `git commit`/`push`，未跑 `vite build`（避免与 Rust 编译抢机器），自检用 `npx tsc --noEmit`。

### 12.1 第 1 项：锁策略改构建期强制（TS 侧 codegen）

- **唯一事实源仍是 `contracts/lock-policy.json`**（`version:1`，allow=23 / deny=9 / deny_prefixes=2，reason 中文原句不改写）。新增仓库根生成器 `scripts/gen-lock-policy-ts.mjs`：读 JSON → 校验 → 写 `apps/desktop-web/src/generated/lock-policy.ts`。
  - 生成物导出 `LOCK_POLICY_VERSION`（`1 as const`）、`LOCK_ALLOW`（`as const` 字符串元组）、`LOCK_DENY`（`{action,reason}[] as const`）、`LOCK_DENY_PREFIXES`（`{prefix,reason}[] as const`），并派生 `LockAllowAction` / `LockDenyAction` / `LockDenyReason` / `LockDenyPrefix`；文件头带 `// @generated` 与“改策略只改 contracts/lock-policy.json”。
  - 校验失败一律 `process.exit(1)`：JSON 非法、`version!=1`、allow/deny/deny_prefixes 非数组或元素字段类型错、空字符串/空前缀、各数组重复项、`allow ∩ deny` 精确交集非空。已用 `/tmp` 沙箱副本验证：坏 version、重复+交集+空前缀均 EXIT=1 并逐条打印原因；合法最小集 EXIT=0 且落盘。
- **生命周期接线**：`apps/desktop-web/package.json` 新增 `prebuild` 与 `pretypecheck`，均执行 `node ../../scripts/gen-lock-policy-ts.mjs`。`build = npm run typecheck && vite build`：`npm run build` 先跑 `prebuild`，其内 `npm run typecheck` 又触发 `pretypecheck`，生成器幂等跑两次（可接受）；pre 脚本直接是 `node` 命令而非 `npm run typecheck`，**不会无限递归**。已用 `npm run typecheck` 实测钩子先于 tsc 执行。
- **生成物不入库**：`.gitignore` 仅新增一行 `apps/desktop-web/src/generated/`（未动其它行）。理由：生成物由 JSON 确定性产出，入库会“漂移”（JSON 改了但 TS 生成物没重新提交）；不入库后**缺失即 tsc 失败**，把“忘记生成”从运行时/评审期提前到编译期。已实测 `git check-ignore` 命中。
- **消费侧**：`src/shell/lock-policy.ts` 删除 `import policy from "../../../../contracts/lock-policy.json"`，改为只从 `../generated/lock-policy` 取 `LOCK_ALLOW/LOCK_DENY/LOCK_DENY_PREFIXES` 重建 `Set/Map/前缀表`；`lockDecision` / `lockDenyReason` / `setLockStateSource` / `isSessionLocked` 导出签名与判定顺序（allow → deny 精确 → deny 前缀 → protected）完全不变，`tauri-platform.ts` 等消费方无需改动。
- **测试不放宽**：`lock-policy.test.ts` 改为 import 生成物常量，显式断言 `LOCK_POLICY_VERSION===1`、`LOCK_ALLOW` 长度 23、`LOCK_DENY` 长度 9、`LOCK_DENY_PREFIXES` 长度 2，且 `app.connection.watermark.clear` 在 `LOCK_ALLOW` 内；逐字 reason、前缀族、protected、运行时锁定源 fail-open 用例全部保留。

### 12.2 第 2 项：watermark.clear 改账号级 scope（前端侧）

- **回执类型**：`shell/core-contract.ts` 的 `ConnectionWatermarkClearData` 在 `cleared/scope/watermarks/events/server` 基础上新增 `account: string | null`、`scopes: number`；注释明确 scope 键为 `server_base_url + "\n" + account_user_id`（账号未知段为 `-`），`current`=当前 server+当前账号（scopes=1），`all`=跨账号全清（server/account=null，scopes=真实不同 scope 数）。`watermarks/events/server/cleared/scope` 字段名保留。
- **报告与调用**：`shell/store.tsx` 的 `WatermarkClearReport` 同步新增 `account: string | null`、`scopes: number`；`clearServerWatermark` 由 `scope:"all"` 改为 **`scope:"current"`**。
  - **为什么换服务器不再用 `all`**：`app.server.config.set`（Rust `config.set`）已在切基址前按“旧服务器 + 新服务器 × 当前账号”清过对应 key，前端这次 `watermark.clear` 是对当前 server+账号 key 的二次确认；而 `all` 在第六轮语义里是**跨账号全清**，换服务器场景不该连带清掉其它账号的水位。
  - **归一化不编造**：成功分支读真实 `account`（非 string → `null`）、`scopes`（非 number → `0`），`watermarks/events/server` 同样按类型兜底；失败/异常分支统一回 `account:null, scopes:0`。
  - **toast 带真实值**：成功且确有清理行数时提示“已清理当前账号持久水位（N 条游标、M 条事件、K 个 scope[，账号 <account>]）”，数字全部来自桥回执；`NOT_IMPLEMENTED`/传输异常的“服务器地址已保存，但持久水位未显式清理（…），已按冷订阅处理”降级口径与“不回滚已生效 config.set + 强制冷订阅”不变。
- **测试同步**：`watermark-clear.test.ts` 成功用例断言下发 params 为 `{scope:"current"}`、回执 `account:"user-alpha"/scopes:1` 透传到 `sessionBoundary.watermarkClear`、toast 含真实条数/scope/账号；新增异常类型用例（account 给数字、scopes 给字符串、watermarks/events 给错类型）断言归一化为 `null/0` 不编造；`NOT_IMPLEMENTED` 错误分支仍断言 `config.set` 响应 `ok:true` 不被推翻、报告 `scope:"current"/code:"NOT_IMPLEMENTED"`、`getLastCursor()` 为 null 且 `consumeColdSubscribe()` 为 true（强制冷订阅兜底）。

### 12.3 自检（最终字节真实运行）

- `node ../../scripts/gen-lock-policy-ts.mjs`：`GEN_EXIT=0`，生成 `allow=23 deny=9 deny_prefixes=2`。
- `npx tsc --noEmit`：`TSC_EXIT=0`；`npm run typecheck`（经 `pretypecheck` 自动跑生成器）：`NPM_TYPECHECK_EXIT=0`。
- **删生成物反证**：删除 `src/generated/lock-policy.ts` 后 `npx tsc --noEmit` 真实失败，`TSC_DEL_EXIT=2`，报 `TS2307: Cannot find module '../generated/lock-policy'`（`lock-policy.ts` 与测试各一处），证明无静默回退；重新运行生成器后 tsc 复绿（`TSC_RESTORE_EXIT=0`）。
- `npx vitest run src/shell/lock-policy.test.ts src/shell/watermark-clear.test.ts --pool=forks --no-file-parallelism`：**2 文件 / 9 测全过，`VITEST_EXIT=0`**（lock-policy 6、watermark-clear 3，Duration 30s；机器空闲、无 cargo/rustc 并发）。
- 生成器非法输入沙箱：坏 version / 重复项 / allow∩deny / 空前缀均 EXIT=1；合法最小集 EXIT=0。
- 未跑 `npm run build`（vite 打包）、未跑全量 vitest、未 commit/push；`grep -rn 'invoke("platform' src` 仍为空（本轮未新增 raw IPC）。

### 12.4 还没覆盖 / 剩余具体代码缺口

- **Rust 桥侧账号级落地与联调（并行子代理领地，前端未改）**：`app.connection.watermark.clear` 需按第六轮契约实现 `current`（server=当前基址、account=当前账号、scopes=1、只清该 key）与 `all`（server/account=null、scopes=实际不同 scope 数、跨账号全清），并保证持久层不可用/写失败仍回 `NOT_IMPLEMENTED` 而非 `cleared:false`；前端已按冻结形状编码，联调时核对真实字段名与 `account/scopes` 取值。
- `scripts/check-lock-policy.mjs` 的 codegen 断言改造由 Rust 子代理负责（本轮按约束未触碰）；前端侧已不再 import JSON，其旧的“前端直接读 JSON”识别口径需由该脚本同步更新。
- 本轮仅串行跑了 `lock-policy` 与 `watermark-clear` 两个测试文件；`src/shell` 全量与 `src/lib/core-transport.test.ts` 未在本轮复跑（第五轮 14 文件/169 测基线在，本轮改动集中在这两文件与类型/生成器，tsc 全量通过）。
- 未与真实 Rust 桥联调；`src/features/**` 未改；未 `git commit`/`push`；`tsconfig.json` 本轮无需改动（生成物在 `src` 内自动纳入编译）。

## 13. 第七轮 A：登出/换号账号级清理可观测（A2）+ 锁策略校验共享（A3）

> 本轮只写 `apps/desktop-web/**` 与 `scripts/gen-lock-policy-ts.mjs`；`scripts/lock-policy/validate.mjs`（父级已写好的唯一校验器）与 `scripts/check-lock-policy.mjs`、`ui/src-tauri/**` 均只读/由并行 agent 负责。未 `git commit`/`push`，未跑 `vite build`，自检用 `npx tsc --noEmit`。

### 13.1 A2：登出/换号发 `scope:"account"`（切换前账号）

- **契约扩三值**：`ConnectionWatermarkClearData.scope` 由 `"current"|"all"` 扩为 `"current"|"all"|"account"`；新增 `ConnectionWatermarkClearParams { scope; account? }`（`scope:"account"` 时带 `account`，缺省桥用当前账号，账号未知 → VALIDATION）。`WatermarkClearReport.scope` 同步扩三值，`account/scopes` 字段保留。
- **store 实现**：
  - 新增 `clearAccountWatermark(core, account)`：发 `{scope:"account", account}`，成功按回执归一化（`scopes` 非 number→0、`server` 非 string→null，`account` 回执缺失回退到本次明确请求的旧账号），失败/异常返回 `ok:false` 并保留 `code/message`，不抛。
  - 新增 `clearAccountWatermarkForBoundary(core, reason, prevAccount)`：仅 `logout/account-switch` 且**能拿到切换前账号**时发请求；`core` 缺失或旧账号为空时**绝不发空 account**（`console.warn` 后返回 null，报告 `watermarkClear=null`）。失败不阻断边界，弹一次醒目 `error` toast（“登出/换号时账号水位未显式清理（…），已按强制冷订阅处理”）。
  - **时序与接线**：
    - 事件主路径 `applyEvent(event, core?)`（`subscribeCoreEvents` 已把 `core` 传入）：`session.state` 的 `signed_out`/账号切换分支先用 `accountOf(this.state.session)` 取**切换前快照** `previous`，同步 `sessionBoundary` 落报告后，经 `scheduleAccountWatermarkPatch` 异步补发 `scope:"account"`，落地后按 `generation` 守卫回写同一份 `SessionBoundaryReport.watermarkClear`；不阻塞登出。
    - 可 await 的 `refreshSession(core)`（401/407 刷新）在 `sessionBoundary` 前用 `currentAccount()`（dispatch 投影前捕获）取旧账号并 await 清理，结果直接进报告；`loadWorkspace(core)` 的“投影未经过 session.state 直接恢复成另一个人”分支用 `this.workspaceFor`（边界置空前的旧账号）补发。
    - 换服务器路径**保持 `scope:"current"` 不变**（第六轮口径：`config.set` 已按 old+new×当前账号清过，current 为二次确认；`all` 是跨账号全清，换服务器不用）。
  - **冷订阅复用既有标记**：`sessionBoundary` 本就对 logout/account-switch 置 `forceColdSubscribe=true`，本轮未新造状态机；失败分支同样强制冷订阅兜底。
- **竞态修复**：`sessionBoundary` 内异步 `purge.then` 原先用闭包旧 `report`（`watermarkClear:null`）整体回写，会覆盖 applyEvent 路径异步补丁；改为 `...(current ?? report)` 保留当前 state 里已回写的 `watermarkClear`（generation 守卫不变）。
- **测试**：`watermark-clear.test.ts` 新增 4 个 A2 用例（共 7 测）：logout 成功断言 params `{scope:"account",account:"user-old"}`、报告真实 `scopes/account`、投影落 `signed_out`、冷订阅；account-switch 断言用**旧账号**（非新账号）、reason 与切换后投影；logout 失败断言不阻断、`ok:false/code`、warning toast、冷订阅；无旧账号时不发空 account 且 `watermarkClear=null`。既有 3 个 server-switch（current）用例不放宽。

### 13.2 A3：TS 生成器收敛到共享校验器

- `scripts/gen-lock-policy-ts.mjs` 删除自带的版本/重复/交集/空串/前缀等判定，改为 `import { loadAndValidate } from "./lock-policy/validate.mjs"`；校验失败打印 `result.errors` 并 `process.exit(1)`。生成物内容与导出名完全不变（`LOCK_POLICY_VERSION/LOCK_ALLOW/LOCK_DENY/LOCK_DENY_PREFIXES` + `LockAllowAction/LockDenyAction/LockDenyReason/LockDenyPrefix`，`// @generated` 头保留）。
- 唯一规则表现在由 `scripts/lock-policy/validate.mjs` 提供（Rust `build.rs` 与 TS 生成器同源）；`scripts/check-lock-policy.mjs` 的“断言 build.rs/gen 都引用共享校验器且无第二份规则表”由 Rust 子代理负责，本轮未触碰。

### 13.3 自检（最终字节真实运行）

- `node ../../scripts/gen-lock-policy-ts.mjs`：`GEN_EXIT=0`（allow=23 deny=9 deny_prefixes=2）；`npx tsc --noEmit`：`TSC_EXIT=0`（CRLF 恢复后复跑仍 0）。
- 删 `src/generated/lock-policy.ts` 后 `npx tsc --noEmit` 真实失败 `TSC_DEL_EXIT=2`（两处 `TS2307 Cannot find module '../generated/lock-policy'`），重新生成后恢复。
- A3 非法输入 `/tmp` 副本（复制 generator + validate.mjs，不动仓库 JSON）：`version=2` 与 `allow` 重复均 `EXIT=1` 并打印共享校验器原因；合法最小集 `EXIT=0` 且落盘。
- `npx vitest run src/shell/watermark-clear.test.ts --pool=forks --no-file-parallelism`：**7 测全过，`VITEST_EXIT=0`**；`src/shell/session-boundary.test.tsx` 回归 **8 测全过，`VITEST_EXIT=0`**（验证 purge.then 回写改动未破坏真渲染退出/换号）。
- 未跑 `npm run build`（vite 打包）、未跑全量 vitest、未 commit/push；`grep -rn 'invoke("platform' src` 仍为空。

### 13.4 还没覆盖 / 剩余具体代码缺口

- **Rust 桥 A2 账号级落地与联调（并行子代理领地，前端未改）**：`app.connection.watermark.clear` 需实现 `account`（该账号在所有 server 的 scope，`server=null/account=<id>/scopes=真实 distinct 数`，`params.account` 缺省当前账号、未知 → VALIDATION），并保证 `current/account/all` 三值语义与失败仍回 `NOT_IMPLEMENTED`（不回 `cleared:false`）；前端已按冻结形状编码，待联调核对真实字段。
- `scripts/check-lock-policy.mjs` 对“gen 脚本 import 共享校验器、无第二份规则表”的断言由 Rust 子代理落地；本轮按约束未改该脚本。
- 本轮仅串行复跑 `watermark-clear`（7）与 `session-boundary`（8）；`src/shell` 全量与 `src/lib/core-transport.test.ts` 未在本轮复跑（tsc 全量通过，改动集中在 store 边界/清水位与类型）。
- 事件路径 `applyEvent(event, core)` 的 core 由 `subscribeCoreEvents` 传入；`src/features/**` 未改（设置页退出按钮仍直接 dispatch `identity.session.logout`，清理靠随后的 session.state 事件触发）。未与真实 Rust 桥联调；未 `git commit`/`push`。
