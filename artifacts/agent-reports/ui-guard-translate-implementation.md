# 桌面翻译 raw IPC → core_dispatch action 迁移实施报告（方案 A）

- 仓库：`/home/user/Doubao/chats/38455306599034882/wt/prefill`，分支 `build/prefill-server`，HEAD `8de24e6`
- 约束：**未做任何 git 写操作**（无 add/commit/push/stash），全部改动留在工作区，由串行提交者处理。
- 结论：**OldUiRetirementTest 6/6 全绿**；桌面 `tsc --noEmit` exit 0；相关 vitest 159 个用例通过（另 1 个 wasm-core 套件因环境缺 `wxlike-core` 构建件无法加载，与本次改动无关）；Rust `cargo check -p wxlike-ui` 在本机因缺 GTK3 头文件 BLOCKED（exit 101，失败于 `gdk-sys` 构建脚本，尚未编译到 `wxlike-ui`）。

---

## 1. 改动文件清单（本次任务，14 个：1 新增 + 13 修改）

### Rust 宿主侧（`ui/src-tauri`）

| 文件 | 状态 | 改动 |
|---|---|---|
| `src/core_bridge/translate_local.inc` | **新增** | `translate_local_router`（7 臂）+ 7 个 `act_translate_local_*` handler + `translate_client`/`translate_domain_error` 辅助；text 入口 `reset_cancel()` |
| `src/core_bridge.rs` | 修改 | 在 `tests.inc` 前 `include!("core_bridge/translate_local.inc");` |
| `src/core_bridge/types.inc` | 修改 | `BridgeError` 新增 `Domain { code: &'static str, message: String, retryable: bool }` 变体 |
| `src/core_bridge/support_state.inc` | 修改 | `code()/message()/retryable()` 三处透传 `Domain`；`IMPLEMENTED_ACTIONS` 追加 7 个 `translate.local.*` |
| `src/core_bridge/domains/discover.inc` | 修改 | `g07_discover_domain_router` 末尾兜底 `_ => translate_local_router(app, state, core, req)`（原 `Err(unrouted)`） |
| `src/lib.rs` | 修改 | `generate_handler!` 删除 7 个 `translate_local::translate_*` 注册；保留 `pub mod translate_local;` 与 `app.manage(TranslationState::new())` |
| `src/translate_local.rs` | 修改 | 删除 7 个 `#[tauri::command]` 函数与 `tauri::State`/`DirectTranslateRequest` 导入；保留 `TranslationState`、3 个 DTO、`From<DirectTranslationError>`、4 个单测；`now_ms` 改 `pub(crate)` 供桥复用 |
| `tests/catalog_drift.rs` | 修改 | `bridge_source()` 显式源码收集白名单追加 `include_str!("../src/core_bridge/translate_local.inc")`（**新增 .inc 必须登记，否则静态对账看不到新 router**） |

### 桌面侧（`apps/desktop-web`）

| 文件 | 状态 | 改动 |
|---|---|---|
| `src/shell/core-contract.ts` | 修改 | `ErrorCode` 联合补 13 个 `TRANSLATION_*`；`ACTIONS` 补 7 个 key；`isErrorCode` 放行 `TRANSLATION_` 前缀；`describeError` 加 `default` 兜底 |
| `src/shell/adapters/tauri-core.ts` | 修改 | `normaliseCode` 保留 `TRANSLATION_` 前缀码，不再塌缩成 `INTERNAL` |
| `src/lib/core-transport.ts` | 修改 | `toApiError` 的 `Record<ErrorCode, …>` 穷尽映射补 13 个域码（tsc 强制） |
| `src/win/pages/chat/translate-sheet.tsx` | 修改 | 4 处 `invoke` 改 `getWinCoreClient().call(ACTIONS.translateLocal*)`；错误码优先读 `ServiceError.rawCode`；取消判定兼容 `TRANSLATION_CANCELLED`/`CANCELLED` |
| `src/win/pages/settings/translate-direct-settings.tsx` | 修改 | 5 处 `invoke` 改 `core.call(ACTIONS.translateLocal*)`（mode.get/set、consent.status/grant/revoke） |

### 文档

| 文件 | 状态 | 改动 |
|---|---|---|
| `ui/README.md` | 修改 | 命令面段补一句**无反引号** prose 说明 7 个能力已收进 `translate.local.*`；**未新增 bullet**（注册表 9 = README 9，门禁双向对账通过） |

> 说明：`git status` 中另有大量与本任务无关的既有改动（`apps/mobile-android/**`、`composition/data-import/**`、`crates/platform/**`、`schema/**`、`docs/**`、`ci/jobs/**`、`.github/workflows/**` 等，共 56 项），是接手前工作区已存在的其他工作流产物，**本次未读取修改、未触碰**。

---

## 2. 七个 action 的 DTO 表

路由命名空间：`translate.local.*`，经 `dispatch.inc:126` 的 `("translate", _) => g07_discover_domain_router` 进入，g07 兜底委托 `translate_local_router`。所有 handler 经 `app.bridge_state::<TranslationState>()` 取组合根唯一托管的 `Arc<DirectTranslationClient<UreqTransport>>`（`lib.rs:80` manage，未动 `crates/ffi`）。

| action id | 入参 `params` | 成功出参 `data` | 失败码（线协议 `error.code`） | handler |
|---|---|---|---|---|
| `translate.local.text` | `text: string`（必填，空串/超长透传内核）；`target: string`（必填）；`source?: string \| null`（缺省/null=自动检测） | `TranslateLocalResultDto { text, sourceLanguage, targetLanguage, confidence:number, provider:string, mode:string }`（camelCase） | 内核 `TRANSLATION_CONSENT_REQUIRED / RATE_LIMITED / INVALID_ARGUMENT / TIMEOUT / CANCELLED / NO_NETWORK / UPSTREAM_RATE_LIMITED / UPSTREAM_UNAVAILABLE / UNAUTHORIZED / BAD_RESPONSE / DISABLED / SERVER_PROXY_UNCONFIGURED / INTERNAL`；缺参/类型错为契约 `VALIDATION`；状态缺失 `NOT_READY` | `act_translate_local_text` |
| `translate.local.consent.status` | 无 | `ConsentStatusDto { granted:boolean, expiresAtMs:number }` | `NOT_READY`；序列化失败 `INTERNAL` | `act_translate_local_consent_status` |
| `translate.local.consent.grant` | `ttlMs?: number`（毫秒，缺省走内核默认 10 分钟） | `{ expiresAtMs: number }` | 内核 `TRANSLATION_*`（grant 错误）/ `NOT_READY` | `act_translate_local_consent_grant` |
| `translate.local.consent.revoke` | 无 | `{ ok: true }` | 内核 `TRANSLATION_*` / `NOT_READY` | `act_translate_local_consent_revoke` |
| `translate.local.mode.get` | 无 | `string`（`local_direct` / `server_proxy` / `off`） | `NOT_READY` | `act_translate_local_mode_get` |
| `translate.local.mode.set` | `mode: string` | `{ ok: true }` | 未知模式 `TRANSLATION_INVALID_ARGUMENT`（对齐旧 `translate_set_mode` 稳定码与中文文案）/ `NOT_READY` | `act_translate_local_mode_set` |
| `translate.local.cancel` | 无 | `{ ok: true }` | `NOT_READY`（协作式取消尽力而为，不把取消本身当错误抛出） | `act_translate_local_cancel` |

### 错误信封（端到端）

1. Rust：内核 `DirectTranslationError` → `BridgeError::Domain { code: error.code(), message: error.user_message(), retryable }`；`retryable` 对 `NO_NETWORK/TIMEOUT/RATE_LIMITED/UPSTREAM_RATE_LIMITED/UPSTREAM_UNAVAILABLE` 置 true，其余 false。
2. `CoreReply::from_result`（`support_state.inc:167-181`）用 `err.code()/message()/retryable()` 组 `CoreError`，`TRANSLATION_*` 原样上线，**不退化成 `INTERNAL`**。
3. 桌面 Tauri 适配器 `normaliseCode` 对 `TRANSLATION_` 前缀放行；`core-client` 把失败转成 `ServiceError`，`rawCode` 保留原始域码（`code` 对未知域码映射为 `UNKNOWN`）。
4. 翻译弹层/设置面板优先读 `ServiceError.rawCode` 做分支与中文兜底。

### 语义保真要点

- **consent 前置 / 滑动限流 / 上游 429·503·超时·无网·401 / 取消 / `SERVER_PROXY_UNCONFIGURED` 不静默回退**：全部由既有内核 `DirectTranslationClient` 承担，handler 只做参数适配与错误信封，未另写 HTTP/翻译实现。
- **取消标志粘性修复**：`act_translate_local_text` 在调用 `translate_now` 前先 `ts.client.reset_cancel()`，新一次翻译开始即清掉上一次的协作式取消标志（旧 raw Tauri 路径从不 reset，取消一次后永久 `CANCELLED`）。
- **两条数据面不混淆**：`translate.*`（g07 服务端代理臂，`authed_json` 打 `/api/v1/translation*`）保持不动；`translate.local.*` 是进程内直连混元的本地数据面，由新碎片承接。
- **路由可达性**：g07 末尾兜底委托 `translate_local_router`；`catalog_drift` 的 `router_reachability` 沿调用边确认 g07 → translate_local_router 可达，7 个臂 owner 与前缀解析一致。

---

## 3. 验证原始输出

### 3.1 门禁 `python3 ci/jobs/tests/test_ci.py OldUiRetirementTest`（6/6 全绿）

```
$ python3 ci/jobs/tests/test_ci.py OldUiRetirementTest
......
----------------------------------------------------------------------
Ran 6 tests in 0.015s

OK
```

基线为 `Ran 6, failures=2`（`test_readme_command_lists_match_registry` 缺 7、`test_only_core_bridge_is_registered` 注册表 16≠9）；迁移后注册表精确为 9（3 个 core bridge + 6 个 NATIVE_PLATFORM_COMMANDS），README 9 条双向相等。

### 3.2 `python3 ci/jobs/compose.py --check --check-live`

```
$ python3 ci/jobs/compose.py --check --check-live
composed ci.yml: 28 jobs
composed release.yml: 8 jobs
check ci.yml: ok
check release.yml: ok
ERROR /home/user/Doubao/chats/38455306599034882/wt/prefill/.github/workflows/ci.yml differs from the composed output; G00 must re-apply it
```

- `--check`（`ci/jobs/generated/ci.yml`、`release.yml` 与 `ci/jobs/**` 源一致）：**ok**。
- `--check-live` 退出码 **1**：`.github/workflows/ci.yml` 与组合输出不一致。**这是接手前工作区既有的 CI 作业改动未重新应用到 live workflow 所致**（`ci/jobs/**`、`.github/workflows/audit.yml`、`ci/jobs/generated/ci.yml` 在本任务开始前已被其他工作流修改，mtime 13:45–13:47 早于本次 compose 运行 13:49；本次未改任何 compose 输入/导出面清单，`--check` 只读不写）。与翻译迁移无关，未代为重新生成（避免越权改动他人在途 CI 改动）。

### 3.3 桌面 `tsc --noEmit`（exit 0）

```
$ cd apps/desktop-web && ./node_modules/.bin/tsc --noEmit
TSC_EXIT=0
```

（首次运行报 `src/lib/core-transport.ts(1131,9): TS2740`：`Record<ErrorCode,…>` 缺 13 个新码；已在 `toApiError` 穷尽表补齐后复跑通过。）

### 3.4 `vitest run --pool=vmThreads`（相关用例）

第一批（settings / core-client / tauri-core / core-transport / wasm-core）：

```
 ✓ src/win/pages/settings/settings.test.tsx (9 tests) 736ms
 ✓ src/win/service/core-client.test.ts (18 tests) 71ms
 ✓ src/shell/adapters/tauri-core.test.ts (18 tests) 24ms
 ✓ src/lib/core-transport.test.ts (78 tests) 19100ms
 ❯ src/shell/adapters/wasm-core.test.ts [ suite 加载失败 ]
 Test Files  1 failed | 4 passed (5)
      Tests  123 passed (123)
```

第二批（其余引用 ErrorCode/ACTIONS 的套件）：

```
 ✓ src/win/pages/login/login.test.tsx
 ✓ src/win/service/app-service.test.ts
 ✓ src/win/service/cursor-resume.test.ts
 ✓ src/win/service/file-chunk.test.ts
 Test Files  4 passed (4)
      Tests  36 passed (36)
```

合计 **159 个相关测试通过**。`wasm-core.test.ts` 套件级失败原因（环境，非本次代码）：

```
Error: Failed to resolve import "wxlike-core" from "src/shell/adapters/wasm-core.ts". Does the file exist?
  File: src/shell/adapters/wasm-core.ts:128:49
    const mod = await (loader ? loader() : import("wxlike-core"));
```

`node_modules/wxlike-core` 是软链 → `packages/wasm-client`，该目录当前为空（WASM 包未构建/未安装），vite 无法解析；与本次改动无关（失败点是外部裸模块 `wxlike-core`，非 `core-contract`）。

另：`node scripts/check-core-transport.mjs` 退出 0（“四份 action 名单同源”，已迁移域零遗留 HTTP；`translate.local.*` 不在其已迁移域前缀清单内，不参与交叉对账）。

### 3.5 Rust `cargo check -p wxlike-ui`（BLOCKED：Linux 缺 GTK3 头文件）

```
$ cargo check -p wxlike-ui
error: failed to run custom build command for `gdk-sys v0.19.0`
  > PKG_CONFIG_ALLOW_SYSTEM_CFLAGS=1 pkg-config --libs --cflags gdk-3.0 'gdk-3.0 >= 3.22'
  Package gdk-3.0 was not found in the pkg-config search path.
  ...
  The system library `gdk-3.0` required by crate `gdk-sys` was not found.
  The file `gdk-3.0.pc` needs to be installed ...
CARGO_CHECK_EXIT=101
```

`pkg-config --exists gdk-3.0/gtk+-3.0` 均 MISSING；构建在依赖 `gdk-sys` 的 build script 阶段失败，**尚未编译到 `wxlike-ui`/`translate_local.inc`**，因此不是代码编译错误。需在带 GTK3 开发头文件的宿主（如 `apt-get install libgtk-3-dev`，或 macOS/Windows 桌面环境）复跑：

```
cargo check -p wxlike-ui
cargo test -p wxlike-ui --test catalog_drift   # 静态对账（含本次新增 include 收集）
```

`catalog_drift.rs` 的静态对账已逐臂人工核对：7 个新臂 owner=`translate_local_router`，经 g07 兜底调用边可达；`IMPLEMENTED_ACTIONS` 与路由臂集合相等；7 个 handler 一臂一函数（不触发共享处理器白名单）；`core-contract.ts` 的 7 个 ACTIONS id 均在 `IMPLEMENTED_ACTIONS`。

---

## 4. 未完成项 / 风险

1. **Rust 编译与 `catalog_drift` 实跑未在本机完成**：GTK3 缺失导致 `cargo check` BLOCKED（exit 101）。代码已按既有 inc 模式与内核 API 签名逐行核对，但最终以 GTK 宿主上的 `cargo check`/`cargo test` 为准。
2. **`wasm-core.test.ts` 套件未跑通**：`packages/wasm-client` 为空、`wxlike-core` 无法解析，属环境缺件；其余 159 个相关 vitest 全绿。
3. **`compose.py --check-live` 退出 1**：`.github/workflows/ci.yml` 是接手前既有漂移（他人在途 CI 改动），非本次引入；`--check` 本身 ok。未代为重新生成。
4. **`TranslateSheet` 仍零引用、未挂载**（诊断报告已确认）：本次仅完成其调用面迁移与 tsc/vitest 覆盖，未在 ChatScreen 挂入口；组件无独立测试。
5. **`contracts/lock-policy.json` 未改**：`translate.local.consent.status`/`mode.get` 为只读，应用锁默认 Locked 时可能回 `UNAUTHENTICATED`；报告将其列为可选项，本次保持默认，避免扩大改动面。
6. 未 commit/push（按要求）；工作区另有 56 项他人在途改动，提交时请只暂存本报告第 1 节列出的 14 个文件。

## 5. 红线遵守

- 未把 7 个命令塞进 `NATIVE_PLATFORM_COMMANDS`（`test_only_core_bridge_is_registered` 绿，精确集合 = 3 core + 6 native）。
- 未修改 `ci/jobs/tests/test_ci.py` 任何断言（仅读取）。
- 未触碰 `crates/ffi/**`（Android JNI 面）。
- 未执行任何 git 写操作；改动全部留在工作区。
