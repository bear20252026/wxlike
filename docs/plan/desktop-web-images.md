# desktop-web 图片消息 UI 与服务器地址设置页 — 实施与自检记录

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

- 仓库：`/home/user/Doubao/chats/38455306599034882/wxlike-audit`，HEAD `985d08d`（未 commit、未 push）
- 范围：仅 `apps/desktop-web/src/features/**`；未改 `src/shell/**`、`src/lib/**`、`src/app.tsx`（并行 agent 负责，会话期间这些文件有其在途改动）
- 契约：`/home/user/.doubao/agent_mode/workspace/desktop-bridge-contract.md`（media.blob.get / app.server.config.* / app.connection.* 字段一字不差）

## 一、改动清单

### 新增

| 文件 | 作用 |
|---|---|
| `src/features/chat/image-preview.tsx` | 选图后发送前预览态：缩略图 + 文件名/大小 + 取消/发送（`data-testid="image-preview"` / `-cancel` / `-send` / `-thumb`） |
| `src/features/chat/media-blob.ts` | `media.blob.get` 客户端分片拼装（8MiB/片、offset/length、eof）、base64→bytes、按 `media_id` 的 Promise 缓存（失败清缓存可重试）、错误码→中文原因映射 |
| `src/features/chat/media-image.tsx` | 图片消息渲染组件：加载骨架、失败显式文案、缩略图、点击大图（portal lightbox，Esc/遮罩关闭）；objectURL 在卸载/切换 media_id 时 revoke |
| `src/features/chat/media-blob.test.ts` | 分片拼接、eof、空片保护、三类错误码、缓存复用/失败重试、不同 id 分别拉取、base64 解码（7 例） |
| `src/features/chat/media-image.test.tsx` | 成功渲染+大图、NOT_IMPLEMENTED 失败态、UNAUTHENTICATED/VALIDATION/OFFLINE 文案、同 id 缓存只拉一次、卸载 revoke（7 例） |
| `src/features/chat/composer-image.test.tsx` | 预览态流转：选图先预览且不发起上传、取消干净、确认后才 upload+`messaging.send` 且 body 为 `kind:"image"`、NOT_IMPLEMENTED 失败不发送且预览保留（3 例） |
| `src/features/settings/server-settings-page.tsx` | 服务器地址设置页，导出 `export function ServerSettingsPage({ onClose }: { onClose?: () => void }): JSX.Element` |
| `src/features/settings/server-settings-page.test.tsx` | 地址校验、配置预填+状态字段、校验失败不发请求、保存成功 onClose、服务端 VALIDATION 失败内联提示、立即重连、无 onClose 独立渲染（7 例） |

### 修改

- `src/features/chat/composer.tsx`
  - 图片按钮改为 `pickImage()`：`useApp().platform.files.open({ accept:"image/*", multiple:false })` 单图选择 → 进入 `pendingImage` 预览态（≤20MiB 读一次字节生成本地缩略图，更大文件退化为图标占位）；**确认后**才走既有 `upload.ts`（`media.upload.begin/part/complete`）→ `ACTIONS.messageSend` 发 `{kind:"image", media_id, name, size, mime}`。
  - 普通文件按钮保留“选择即上传发送”（`pickFile()`），语音路径不变。
  - `uploadAndSend` 改为返回 `Promise<boolean>`：成功才清预览；失败（含 NOT_IMPLEMENTED、上传取消、messageSend 失败）保留预览态，可重试或取消；上传进度条/取消沿用既有 UI，取消时 abort 并清掉预览与缩略图 URL，不卡 uploading。
  - 卸载时 revoke 预览缩略图 objectURL。
- `src/features/chat/message-row.tsx`
  - `body.kind==="image"` 由占位图标改为 `<MediaImage mediaId name size testId={`msg-image-${msg_id}`} />`；缺 `media_id` 的异常图片显式渲染“图片不可用：消息缺少 media_id”，不画空白/成功。
- `src/features/chat/chat-view.tsx`
  - 图片点击由 `MediaImage` 内部 lightbox 承接；`playMedia` 改为只承接语音/文件的“尚未接入”如实提示，删除“宿主未挂载 blob 读取接口”的旧文案。
  - 历史分页（`loadOlder` → `mergeMessages` → `MessageRow`）天然走同一渲染链路，分页加载的旧图片同样按 media_id 拉取渲染，未只处理最新一页。
- `src/features/settings/settings-page.tsx`
  - 新增“服务器与连接”标签页（`server`）挂载 `<ServerSettingsPage />`；该页自带标题，故对 server 标签隐藏外层 PageHeader 避免重复。

### 未修改（刻意说明）

- `src/features/chat/chat-page.tsx`：`ChatsPage` 是纯组合（`ConversationList` + `ChatView`），图片渲染与历史分页均在 `ChatView → MessageRow → MediaImage` 内闭环，无需改动。
- `src/shell/**`、`src/lib/**`、`src/app.tsx`：并行 agent 负责，未触碰。

## 二、契约字段映射

### media.blob.get（`media-blob.ts` / `media-image.tsx`）

- 请求：`{ media_id, offset, length }`，`length` 固定 8MiB（`MEDIA_BLOB_MAX_CHUNK`），循环到响应 `eof:true`；偏移按实际解码字节推进。
- 响应：`{ media_id, mime, size, base64, eof }`；`base64` 解码拼接为 `Uint8Array` → `new Blob([bytes],{type:mime})` → `URL.createObjectURL`。
- 错误：`NOT_IMPLEMENTED`→“媒体读取接口尚未接入（NOT_IMPLEMENTED）…”；`UNAUTHENTICATED`→“登录已失效…”；`VALIDATION`→“图片不存在或已被服务端删除”；`OFFLINE`/`FORBIDDEN` 各有文案；其余回退服务端 message。
- 缓存：模块级 `Map<media_id, Promise<MediaBlob>>`，并发复用；失败 `delete` 缓存允许重试。

### app.server.config.* / app.connection.*（`server-settings-page.tsx`）

- `app.server.config.get` → 预填 `base_url`，展示 `default_base_url` 与 `source`（default/saved/env）。
- 客户端校验：非空、`http://`/`https://` 前缀、含主机名、无尾斜杠；非法直接内联 VALIDATION 错误，不发请求。
- `app.server.config.set` `{ base_url }` → 成功 toast + 刷新状态 + `onClose?.()`；失败（含服务端 VALIDATION）用 `InlineError` 如实展示，不调 onClose。
- `app.connection.status` → 状态徽标（online 已连接 / offline 离线 / connecting 连接中 / unknown 状态未知）+ `base_url` + `attempts` + `last_error` + `last_event_at_ms`。
- “立即重连” → `app.connection.reconnect`，成功后乐观置 connecting 并刷新状态。
- 无 `onClose` 时整页可独立渲染（首次填写），文案明确“只修改客户端连接地址，不会在本机部署或启动服务端”，并说明地址存 Rust 侧 SQLite kv、不写 localStorage。

## 三、自检真实输出

### 1. TypeScript

命令：`cd apps/desktop-web && npx tsc --noEmit`

- 最终结果：**0 error**（会话中途并行 agent 的 `src/shell/platform/tauri-platform.ts` 曾有 2 个在途错误，最终已由其修复；本任务新增/修改的 `src/features/**` 全程无类型错误）。

### 2. 单元测试

命令：`npx vitest run src/features`（要求命令原样执行）

- 默认 worker 池在本机 VM 上 worker 启动缓慢（单 worker 启动约 26–33s），本轮出现 7 个 `[vitest-pool-runner]: Timeout waiting for worker to respond` / `Failed to start forks worker` 的**基础设施超时错误**，不是断言失败；已跑完的 **11 个测试文件 / 88 个用例全部 passed，0 failed**。
- 为排除 worker 启动超时干扰，另用串行稳定模式复跑全量：

命令：`npx vitest run src/features --pool=forks --no-file-parallelism --reporter=dot`

```
 Test Files  18 passed (18)
      Tests  159 passed (159)
   Duration  626.88s
```

- 18 个文件 = 原有 14 个 + 本次新增 4 个；新增 24 个用例全部通过（media-blob 7、media-image 7、composer-image 3、server-settings-page 7）。
- 既有 `chat.test.tsx`、`upload.test.ts`、`forward-dialog.test.ts`、`settings.test.tsx` 等无大面积变红；`settings.test.tsx` 仅有的 stderr（HTMLMediaElement.load 未实现、ConversationList act 警告）为 jsdom 既有噪声，用例本身通过。

### 3. raw IPC 禁令

命令：`grep -rn 'invoke(' src/features`

- 输出为空（exit 1，无匹配）。features 内一律走 `useCoreAction()` / `useApp().platform`，无 `invoke("...")` 字面量。

### 4. 其他

- 未执行 `npm ci` / `npm install` / `npm run build`（按要求避免与并行 agent 抢 dist）。
- 未 `git commit`、未 `git push`；`git log --oneline -1` 仍为 `985d08d`。
- 行尾：仓库实际为 LF（`git ls-files --eol` 显示 `i/lf w/lf`），新增/修改文件均保持 LF，未整文件重排、未跑格式化器。

## 四、联调注意（交给 Rust/桥侧）

- 桥当前可能对 `media.blob.get`、`app.server.config.*`、`app.connection.*` 回 `NOT_IMPLEMENTED`：前端已按失败态渲染（图片显示“图片不可用：…NOT_IMPLEMENTED”，设置页显示内联错误/状态错误），不会把失败画成成功；桥落地后无需改前端即可生效。
- `media.blob.get` 单次上限 8MiB，前端按 8MiB 分片循环；若服务端实际单包更小，前端以响应 `base64` 解码长度推进偏移，兼容。
- 图片 objectURL 为组件级生命周期，卸载/切换会话即 revoke；字节级缓存按 media_id 常驻模块内存（同一媒体不重复拉取），会话边界如需释放可调用 `clearMediaBlobCache()`（当前未在 shell 会话边界挂载，避免越界改 shell）。

## 五、联调收尾修订（守卫报红 + 写死地址）

1. **守卫正则误命中本地 setter**：`scripts/check-core-transport.mjs` 第 66 行禁止旧传输的正则含 `\bsetBaseUrl\(`，命中 `server-settings-page.tsx` 的 useState setter。已将 setter 改名为 `setBaseUrlDraft`（声明 + 3 处调用，状态变量 `baseUrl` 不变）；**未改守卫脚本、未加白名单**。
2. **清除写死的默认地址**：组件输入框 placeholder 与 `server-settings-page.test.tsx` 全部夹具/断言中的 `127.0.0.1:8099` 替换为中性示例（`https://im.example.com`，合法 http 用例保留 `http://im.example.com`，ftp/尾斜杠拒绝用例同步换主机名）。`grep -rn "127.0.0.1:8099" src/features` 输出为空。
3. **复跑结果（2026-12-05，vm，forks 串行）**：
   - `npx tsc --noEmit`：0 error。
   - `npx vitest run src/features --pool=forks --no-file-parallelism`：**18 文件 / 159 用例全部 passed**（Duration 285.19s）。
   - `npx vitest run src/lib/core-transport.test.ts --pool=forks --no-file-parallelism`：**1 文件 / 78 用例全部 passed**（含原 3 条守卫用例，Duration 22.32s）。
   - `grep -rn "127.0.0.1:8099" src/features`：无输出；`grep -rn 'setBaseUrl(' src/features`：无输出。
4. 仍未 commit、未 push、未跑 `npm run build`。

## 六、第四轮：业务页 resume 接线 + features 侧锁定反馈

> 范围仍限定 `apps/desktop-web/src/features/**`；shell 的 `resume-registry.ts`、`lock-policy.ts` 由并行 agent 提供（签名按契约冻结，未自建替代品）。未 commit/push、未跑 `npm run build`。

### 1. 逐页接 `useResumeOnReconnect`（复用挂载时既有刷新函数，不复制请求逻辑）

| 页面 | 注册 id | 复用的既有函数 | 恢复时重拉的 action（与挂载一致） |
|---|---|---|---|
| 钱包 `commerce/WalletPage.tsx` | `wallet-page` | `refresh()`（`ports.accounts()` + `ports.ledger(undefined, 50)`） | `wallet.balance.get`、`wallet.ledger.page`（limit 沿用首页 50，不自编 cursor） |
| 文件 `files/FilesPage.tsx` | `files-page` | `refresh()`（`ports.list()`） | `file.list` |
| 小程序 `mini/MiniAppsPage.tsx` | `mini-apps-page` | `refresh()`（`ports.list()`） | `mini.list` |
| 视频/直播 `video/ChannelsPage.tsx` | `video-channels-page` | 抽出的 `refreshFeed()` + 既有 `refreshLive()`，`Promise.all` 并发 | `video.feed`（按当前 tab，参数照抄原 effect）+ 直播状态 `live.state` |

- 只有挂载中的页面会被 shell registry 调用（`useResumeOnReconnect` 挂载注册/卸载注销）；handler 失败由 registry `allSettled` + toast 汇总，页面自身 `refresh` 的 catch 也会在页面内 Banner 显示错误，不吞错。
- **先拉成功再替换**：钱包/文件/视频/小程序的 refresh 均为请求成功后才 `setState`；失败保留上一次数据。小程序页原先通用失败会 `setApps([])`，已改为仅在 404/501（G08 未开通）时清空，瞬态失败保留旧目录。

**未接的页面及原因（按“只重拉挂载时已发的 action、不臆造参数”）：**

- **通话 `calls/CallPanel.tsx`（call.state）第四轮当时未注册，第五轮已补齐接入**：第四轮时 CallSession 尚无状态应用通道；第五轮新增 `CallSession.applyState` 并在 CallPanel 注册 `useResumeOnReconnect("call-panel")`，详见第七节。
- **小程序 `mini.grants` 未接**：`MiniAppApi.grants()` 存在但全仓无调用方，MiniAppsPage 挂载只拉 `mini.list`，也没有授权列表 UI；不新增挂载请求。后续授权管理 UI 接入时把 `ports.grants()` 并入 `refresh` 即可。
- **视频 `video.meta` 未接**：`VideoApi.meta()` 存在，但 ChannelsPage 从未调用（`VideoPlayer` 的 `meta` 为可选 prop，页面未传），故 resume 只重拉 `video.feed` 与直播状态。
- 其余纯展示/设置页（联系人、内容、发现、搜索、设置子页等）不在本轮指定清单，且多数无挂载业务拉取，未注册。

### 2. features 侧锁定反馈（直接调 PlatformPort 的分支前置拦截）

新增 `src/features/shared/lock-guard.ts`：

- 复用 shell `lock-policy.ts` 的运行时锁定源 `isSessionLocked()`（AppProvider 把会话投影 `session.phase === "locked"` 注册进去）与纯策略 `lockDecision()` / `lockDenyReason()`；不自行解析 FORBIDDEN 错误文案（dispatch 失败仍由 shell store 统一转锁屏）。
- 命令式 `lockedPlatformDeny(actionId)`：锁定且策略 `deny` 时返回“锁定状态下不可用：<原因>，请先解锁”，否则 `null`；渲染期 `useLockGuard()` 用于按钮 `disabled` + `title`。未注册锁定源（纯组件单测）时 fail-open，不臆造锁定。

已覆盖的直接平台调用点（deny 时不发起调用，页面内提示/按钮禁用）：

| 位置 | action | 处理 |
|---|---|---|
| `chat/composer.tsx` 选图/选文件 | `platform.file.pick` | 点击前置 toast 拦截；两个按钮 `disabled` + `title` 原因 |
| `files/FilesPage.tsx` 上传入口 | `platform.file.pick` | label/input `disabled` + `title`；`startUpload` 内再兜底拦截（含拖拽） |
| `files/FilesPage.tsx` 下载 | `platform.file.save` | 处理器前置 `setError`；DotMenu 项 `disabled`+`title` |
| `files/FilesPage.tsx` 分享 | `platform.clipboard.write` | 同上 |
| `chat/chat-view.tsx` 复制消息 | `platform.clipboard.write` | 处理器前置 toast |
| `settings/notification-section.tsx` 测试通知 | `platform.notification.show` | 处理器前置 toast |
| `settings/platform-section.tsx` 剪贴板检查 | `platform.clipboard.write` | `run` 回调内前置 toast |
| `settings/platform-section.tsx` 测试通知 | `platform.notification.show` | 同上 |
| `settings/security-section.tsx` 备份保存 | `platform.file.save` | 处理器前置 toast（在 backupCreate 之前） |
| `settings/security-section.tsx` 备份导入 | `platform.file.pick` | 处理器前置 toast |
| `content/FavoritesPage.tsx` 复制/分享 | `platform.clipboard.write` | 处理器前置 `setError`（legacy `lib/platform` 通道，命令式守卫，兼容直接渲染测试） |
| `content/MomentsPage.tsx` 复制朋友圈 | `platform.clipboard.write` | 同上 |

- `content/ui.tsx` 的 `DotMenu` 扩展可选 `disabled` / `title`（禁用项不触发 `onSelect`，带 `disabled:opacity-40` 样式）。
- allow 类（通知 permission/request、自启、快捷键、托盘角标、`app.connection.reconnect`、`app.server.config.get` 等）不拦截；protected 业务数据由 shell 切锁屏，features 不自行渲染业务 UI。
- 锁定态的解锁入口由 shell `features/auth/lock-screen.tsx` 与全局锁屏承担，features 不重复造解锁流程。

### 3. 测试与自检（2026-12-05，vm，forks 串行）

- 新增 `src/features/resume-wiring.test.tsx`（3 例）：真实 `resume-registry` 挂载注册，`notifyResume` 后钱包 balance+ledger 各重拉一次；resume 失败时页面内 Alert 显示原因且旧余额保留；视频页 feed+liveState 各重拉一次。
- 新增 `src/features/shared/lock-guard.test.ts`（4 例）：未锁定 fail-open；锁定+deny 返回含原因与“请先解锁”的中文提示（file/clipboard/notification）；锁定+allow 放行（重连/配置读取/通知权限）；protected 业务 action 不在平台守卫拦截。
- `npx tsc --noEmit`：**0 error**。
- `npx vitest run src/features --pool=forks --no-file-parallelism`：**20 文件 / 166 用例全部 passed**（Duration 648.12s；全量跑在测试类型微调前，微调仅改测试 mock 类型，两个新文件随后单独复跑通过）。
- `npx vitest run src/lib/core-transport.test.ts --pool=forks --no-file-parallelism`：**1 文件 / 78 用例全部 passed**（守卫无回归）。
- `grep -rn 'invoke(' src/features`：无输出；`grep -rn "127.0.0.1:8099" src/features`：无输出。
- 仍未 commit、未 push、未跑 `npm run build`；未改 `src/shell/**`、`src/lib/**`、`src/app.tsx`。

## 七、第五轮：通话页 onResume 真正接线（call-panel）

> 范围仍限定 `apps/desktop-web/src/features/**`；未 commit/push、未跑 `npm run build`、未改 `src/shell/**`、`src/lib/**`、`src/app.tsx`。

### 1. CallSession 状态应用通道（`calls/session.ts`）

- 新增 `applyState(state: CallState | null | undefined)`：只合并服务端确实返回且类型正确的字段到 `CallSnapshot`：
  - `state`（core-transport 投影枚举 idle/active/locked）→ `serverState`，并在 `state === "locked"` 时置 `locked=true`（active/idle 是明确的非锁定值）；
  - `participants`（含 `audio_muted/video_muted/hand_raised`，原样存数组；不把他人静音误当本端 `micMuted`，因为会话层不知道当前用户 id）；
  - `recording`（布尔）。
- 缺失或类型不符的字段保留本地原值；整包无可应用字段（null/空对象/类型全错）时 `console.warn` 一次（实例级 `stateWarned`），**不用默认值覆盖真实状态、不臆造本地 phase**；phase 仍由 start/join/信令泵驱动。
- `CallSnapshot` 新增可选 `serverState/locked/recording/participants`（初始均为 undefined，不造状态）。

### 2. 类型对齐（`calls/model.ts`，不用 any）

- `CallParticipant` 改为服务端 `ParticipantView`（`crates/platform/src/domain/call.rs`）真实字段：`user/role/audio_muted/video_muted/hand_raised/joined_at`；原 `muted_audio/muted_video/device/state` 与线上形状不符，已纠正。
- `CallState` 对齐 core-transport `call.state` 路由的投影返回：`{ conv, state, participants, recording? }`；移除 state 响应不返回的 `capacity`（capacity 仅用于 start 请求体，`CallPorts.start(conv, capacity?)` 签名保留）。

### 3. CallPanel 注册 resume（`calls/CallPanel.tsx`）

- 注册 `useResumeOnReconnect("call-panel", ...)`；hook 位于所有 early return 之前，挂载即注册、卸载注销。
- **活跃守卫**：仅当 `session.snapshot.phase` 为 `ringing/connecting/connected` 时，用当前 `conv` 调 `ports.state(conv)`（与 `CallApi.state` 既有调用一致，不臆造 call_id/cursor）并 `session.applyState(remote)`；`idle/ended` 直接 return，**不凭空发起通话**。
- 成功后清掉旧 error；失败 `setSnap` 写入 `describeCallError(err)`，由活跃视图既有 `Banner tone="error"` 显示，不吞错。

### 4. 测试

- `calls/calls.test.tsx` 新增 3 例会话级：活跃会话合并参与人/录制/locked；无可应用字段（`{}`/null）保留已有状态且 warn 仅一次；字段类型错误时对应字段保留旧值、不被默认值覆盖。
- 新增 `calls/calls-resume.test.tsx`（3 例，真实 `resume-registry` + `notifyResume`）：idle 时不调 `call.state`；connected 时以当前 conv 调 state 且 `applyState` 收到同一对象；resume 失败时面板内错误 Banner 可见。

### 5. 当时未接、第八轮已补齐的两项

- **mini.grants**：第四/五轮时无授权列表 UI；**第八轮已补「权限与授权」面板并接 resume，见第八节**。
- **video.meta**：第四/五轮时无详情入口；**第八轮已补「播放信息」弹窗并接 resume，见第八节**。

### 6. 自检（2026-12-05，vm，forks 串行）

- `npx tsc --noEmit`：**0 error**。
- `npx vitest run src/features/calls --pool=forks --no-file-parallelism`：**2 文件 / 20 用例全部 passed**。
- `npx vitest run src/features --pool=forks --no-file-parallelism`：**21 文件 / 172 用例全部 passed**（Duration 330.98s；较第四轮 +1 文件、+6 用例；`src/features` 为 `src/features/calls src/features` 的超集过滤，calls 已包含在内）。
- `grep -rn 'invoke(' src/features`、`grep -rn "127.0.0.1:8099" src/features`：均无输出。
- 仍未 commit、未 push、未跑 `npm run build`；未改 `src/shell/**`、`src/lib/**`、`src/app.tsx`。

## 八、第八轮：mini.grants / video.meta 真实入口与 resume

> 范围仍限定 `apps/desktop-web/src/features/**`；未 commit/push、未跑 `npm ci`/`npm run build`、未改 `src/shell/**`、`src/lib/**`、`src/app.tsx`。桥契约只读核对：`ui/src-tauri/src/core_bridge/mini.inc`、`video.inc`；前端封装 `features/mini/api.ts`、`features/video/api.ts`。

### 1. 契约核对（以桥实现为准，不臆造字段）

- **mini.grants**：`mini.grants` action 参数 `app_id` 可选（`GET /api/mini-grants[?app_id=]`），桥把 `{items:[MiniGrant]}` 信封透传，core-transport `MINI_ROUTES` 投影为裸数组；`MiniAppApi.grants(appId)` 已兼容数组与 `{items}`。`mini.grant`（POST `{app_id,scopes}`→MiniGrant）与 `mini.revoke`（DELETE `/api/mini-grants/{app_id}`→204）在桥与 `MiniAppApi` 中均真实存在。
- **video.meta**：`video.meta` action 必传 `video_id`（`GET /api/video/{id}`），桥原样透传 `VideoMeta`（core-transport 无投影）；`VideoApi.meta(videoId)` 返回 `{video_id,source_size,duration_ms,width,height,video_codec,audio_codec,transcode?,renditions?}`。feed 条目 `video_id` 由服务端 `VideoView.id` 映射而来，是真实标识，无需造假 id。

### 2. mini.grants 授权面板（`features/mini/GrantsDialog.tsx`，新增）

- 入口：`MiniAppsPage` 每张卡片三点菜单新增「权限与授权」，打开 `GrantsDialog`，按当前 `app.app_id` 调 `ports.grants(app_id)`。
- 展示：只渲染 `MiniGrant` 真实字段——`scopes`（标签）、`granted_at`、`expires_at`（时间戳原值展示，不猜秒/毫秒单位）；成功且为空时显示真实空状态「该应用暂无已授予权限」。
- 失败态：404/501（G08 未开通/未挂载）显示明确中文原因，其余走 `errorText`；失败时 `grants=null`，**不渲染空列表冒充“没有授权”**。
- 撤销/授予：`mini.revoke` 已由卡片菜单「撤回授权」（RevokeDialog，按应用整体撤回）承担；`mini.grant` 新增 scope 需要授权选择器。本面板只读展示，**不放假按钮**，面板内文案如实说明撤销走卡片菜单。
- resume：弹窗挂载时注册 `useResumeOnReconnect("mini-grants-panel", loadGrants)`，handler 复用同一 `loadGrants`（挂载拉取与 resume 共用，不复制请求）；弹窗关闭即卸载注销，注册按“面板打开且有 app_id”条件进行。

### 3. video.meta 播放信息弹窗（`features/video/VideoMetaDialog.tsx`，新增）

- 入口：`ChannelsPage` 每条 feed 卡片播放器下方新增「播放信息」按钮（testid `feed-meta-<video_id>`），打开 `VideoMetaDialog`，用该条真实 `video_id` 调 `ports.meta`。
- 展示：仅渲染 meta 实际返回字段——时长（`duration_ms`→m:ss）、分辨率（`width×height`）、源文件大小（`source_size` 自适应 B/KB/MB/GB）、视频/音频编码、转码清晰度（`renditions` 的 height/bandwidth）；meta 不返回作者/播放数，不占位编造（作者/点赞在 feed 条目本身）。
- 失败态：弹窗内 `Banner tone="error"` 显示原因，正文不渲染；成功才替换旧 meta。
- resume：弹窗挂载时注册 `useResumeOnReconnect("video-meta", loadMeta)`，复用同一 `loadMeta`；关闭即注销。

### 4. 测试（新增 2 文件 5 例，真实 resume-registry + notifyResume）

- `mini/grants-dialog.test.tsx`（3 例）：打开按 app_id 拉取并列出 scope/时间戳；notifyResume 后 grants 再拉一次（共 2 次，参数仍为 app_id）；失败显示错误且无列表；成功空数组显示空状态。
- `video/meta-dialog.test.tsx`（2 例）：打开按 video_id 拉取并展示时长/分辨率/大小/编码/清晰度；resume 重拉；失败显示 Banner 且无正文。

### 5. 自检（2026-12-06，vm，forks 串行）

- `npx tsc --noEmit`：`src/features/**` **0 error**；全量 tsc 当时仅剩并行 agent 正在改的 `src/shell/store.tsx` 2 个 TS6133 未使用变量（非本范围，未改动 shell）。
- `npx vitest run src/features/mini src/features/video --pool=forks --no-file-parallelism`：**3 文件 / 14 用例全部 passed**（video.test 9 + grants 3 + meta 2）。
- `npx vitest run src/features --pool=forks --no-file-parallelism`：后台全量复跑时，并行 shell agent 同时在跑 `src/shell` 测试，资源竞争导致 5 个文件 `Failed to start forks worker / Timeout waiting for worker to respond`（worker 启动超时，**基础设施错误、0 断言失败**；其余 18 文件 / 145 用例 passed）。超时文件为 calls/media-blob/lock-guard/forward-dialog 等非本轮 mini/video 改动，且在既往轮次已单独跑绿；按本轮“太长则至少跑 mini/video 相关目录 + tsc”的口径，以 mini/video 定向结果（3 文件 / 14 例全绿）为准。
- `grep -rn 'invoke(' src/features`：无输出。
- 仍未 commit、未 push、未跑 `npm ci`/`npm run build`；未改 `src/shell/**`、`src/lib/**`、`src/app.tsx`。
