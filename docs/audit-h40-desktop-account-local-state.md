# H-40：桌面/浏览器账号本地态的边界清理

审计基线 `60895e18`。本批次处理 H-40 在**当前可达生产面**上的剩余问题：
旧桌面/旧 Web 已被 C-02 退役，当前桌面/浏览器入口是
`apps/desktop-web` + `crates/client-web`。H-23 已修内存工作区的代次污染，
本批次补上 IndexedDB、outbox、浏览器缓存密钥与设备 id 的边界清理。

## 文件与改动

- `crates/client-web/src/lib.rs`
  - 新增 WASM 出口 `WxlikeCore::clear_local_state()`：调用
    `Session::ports().store.purge()`，清空 IndexedDB 的 `kv` 与 `events`
    两个 store。`kv` 里同时包含 outbox、游标与敏感缓存密文。
  - 失败会作为 `JsValue` 拒绝，不吞成成功。
- `apps/desktop-web/src/shell/core-contract.ts`
  - `CoreHandle` 增加可选 `clearLocalState()`。测试替身可以不实现；
    真实 WASM 宿主必须实现，否则会话边界只能清 localStorage。
- `apps/desktop-web/src/shell/adapters/wasm-core.ts`
  - 适配 `instance.clear_local_state()`；旧产物没有该方法时明确抛错。
- `apps/desktop-web/src/lib/http.ts`
  - 新增 `clearAccountLocalStorage()`：删除 `wxlike.`（核心缓存密钥）、
    `wxlike-web-`（设备 id 与遗留会话）、`wxlike-server`（旧服务器地址）。
  - 与 `clearLegacySession()` 分开：后者的 `clearedKeys` 读数保持原语义，
    新清理单独记在 `localStateKeys`。
- `apps/desktop-web/src/shell/platform/web-platform.ts`
  - 新增 `clearBrowserSecretCache()`：清 `sessionStorage` 的
    `wxlike.session.` 前缀（浏览器 `secrets` 的持久层），并清模块内存
    `memorySecrets` 兜底。否则新账号仍能按同一个 key 读到旧账号的 secret。
- `apps/desktop-web/src/lib/core-transport.ts`
  - 新增 `purgeAccountLocalState()`：先同步清 localStorage 与浏览器 session
    secret 缓存，再 await 核心 `clearLocalState()`，返回
    `{ keys, secretsCleared, core, error? }`。
- `apps/desktop-web/src/shell/store.tsx`
  - `sessionBoundary` 在 `resetCoreSession()` 后**同步**清 localStorage 账号键
    与 session/内存 secret，再把核心 IndexedDB 清理的 Promise 存进
    `accountPurge`。核心清理串行执行，避免上一个账号的清空晚到、把新账号
    刚写回的数据又抹掉。报告先写 `localStatePurged=false`，落地后补
    `localStateKeys` / `localStateSecrets` / `localStatePurged` / `localStateError`。
  - `loadWorkspace()` 在真正 dispatch 前 `await accountPurge`；如果本次加载
    本身发现账号变化，会先触发边界再等待，不会先读新工作区、后清旧本地态。
  - `awaitAccountPurge()` 给测试与组合根一个可等待的读数口。
  - 没有边界时 `accountPurge` 为 `null`，不引入额外微任务，保留原有
    “loadWorkspace 同步发起四路请求”的时序（H-23 的 race 用例仍成立）。

## 覆盖到的 H-40 证据点

| H-40 原证据 | 当前状态 |
|---|---|
| `ui/src-tauri/.../store.rs` 共用 `messages.db`、logout 只清 KV | C-02 后旧 UI 命令不在 `generate_handler!`；当前桌面不再走该路径。本批次清当前桌面的 IDB/outbox。 |
| `ui/src/web/local.ts` IndexedDB 不按账号隔离 | 旧 Web 源码已删除；当前 WASM 核心的 IDB 在边界被 `purge`。 |
| `ui/src-tauri/app_state.rs` secret-state 失败按非 secret | 旧命令不可 invoke；新桌面没有该降级路径。浏览器 `secrets` 的 `sessionStorage`/内存缓存按 H-40 清空（秘密聊天前端仍未接，见 `OLD-UI-RETIREMENT`）。 |
| `ui/src/api.ts` logout 不清 token/WS/IndexedDB/outbox | 当前桌面 `sessionBoundary` 清 localStorage 账号键 + IDB/outbox；事件订阅按 `boundaryGeneration` 重订阅。 |
| 切账号复用固定 Olm device identity | 旧 `store.rs` 路径不可 invoke；浏览器设备 id 在边界被删除，sessionStorage 的 secret 缓存也被清，下一次连接生成新 id。 |

## 验证

- `npm run typecheck`：通过。
- `npx vitest run src/lib/core-transport.test.ts`：78 passed；新增
  `purgeAccountLocalState：清 localStorage 账号键，并等核心清 IndexedDB`。
- `npx vitest run src/shell/session-boundary.test.tsx`：8 passed；新增
  `H-40：loadWorkspace 会等 IndexedDB 清理完成才发第一枪`。
- `npx vitest run src/shell/session-race.test.tsx`：2 passed（H-23 时序未回退）。
- `npm test`：23 files / **271 passed**（jsdom，含 H-23 race 与全量 feature 测试）。
- `cargo check -p wxlike-client-web --target wasm32-unknown-unknown --all-targets --locked`：通过。

## 边界（不冒充的部分）

- 没有双账号真机/真实浏览器 IndexedDB 端到端：本机没有浏览器自动化环境，
  验收落在真渲染 store 单测 + WASM 编译检查。`purge` 本身是现成的
  `LocalStore` 端口实现；secret 缓存清理在 jsdom 的 sessionStorage 上断言。
- 旧 `ui/src-tauri` 里的旧命令函数仍留在源码做迁移参考，但**未注册**为
  Tauri command；`ui/src` 旧前端、旧构建脚本与产物按 C-02 已不存在。
- 新桌面的秘密聊天（E2EE）前端仍未接；H-40 只关“旧入口/本地态隔离”，
  `OLD-UI-RETIREMENT` 的功能等价仍 open。

## 结论

H-40 在**当前可达生产面**关闭：桌面/浏览器的退出、切号、换服务器都会先清
localStorage 账号键、sessionStorage/内存 secret 与核心 IndexedDB/outbox，
再允许新账号读取工作区；边界连续发生时核心清空串行，不会出现“旧账号的清空
晚到、把新账号写回的数据抹掉”。

旧 `ui/src-tauri` 的旧命令仍留在源码做迁移参考但未注册，旧 `ui/src` 按 C-02
已删除；这两部分是 H-40 原证据里不可达的历史面，不冒充“已删除旧逻辑”。
