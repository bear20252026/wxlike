# ui (old-UI retirement guard) 失败诊断与翻译命令迁移裁决

- 仓库：`/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 分支 / HEAD：`build/prefill-server` @ `263c0d56c4f4dba271c89d46f9762a6ba5fff95f`（工作区干净，`git status` 无输出）
- 任务性质：**只读诊断**。本次未改任何代码、未 commit；仅运行了只读的 CI 测试与源码阅读，产出本报告。
- 门禁：`ui (old-UI retirement guard)`，CI 定义在 `ci/jobs/build/job.yml:255-265`（`ci/jobs/generated/ci.yml:224-232` 镜像），核心命令 `python3 ci/jobs/tests/test_ci.py OldUiRetirementTest`，其后还跑 `node scripts/check-tauri-host.mjs`。

> 命名更正：任务背景里写的 `translate_consent_state` 在真实注册表中**不存在**；实际注册名是 **`translate_consent_status`**（见 `ui/src-tauri/src/lib.rs:205`）。失败的 7 个命令以注册表为准：
> `translate_cancel`、`translate_consent_grant`、`translate_consent_revoke`、`translate_consent_status`、`translate_get_mode`、`translate_local`、`translate_set_mode`。

---

## 0. 结论速览（TL;DR）

1. **门禁红在两处，且都与"翻译 7 个 raw IPC 命令"直接相关**：
   - `test_only_core_bridge_is_registered`（`ci/jobs/tests/test_ci.py:1544`，断言在 `:1549-1552`）：注册表精确集合 ≠ `core_bridge(3) + NATIVE_PLATFORM_COMMANDS(6)`，多出 7 个 translate 命令。
   - `test_readme_command_lists_match_registry`（方法在 `:1495`，断言在 `:1499`）：7 个 translate 命令未出现在 `ui/README.md`「命令面」清单。
   - 反向幽灵断言 `test_readme_lists_no_phantom_commands`（方法 `:1501`，断言 `:1508-1509`）当前**通过**（README 没有多写）。任务背景所称"1504 断言"实际是该测试方法内的一行注释，真正的反向断言在 `:1508-1509`。
2. **`core_dispatch` 这条路能承载翻译，且证据充分（方案 A 可行，推荐）**：action 是编译期静态 match 表，新增 action 只需"路由臂 + 能力目录 + 前端契约"三处登记；`core_dispatch` 的 handler 签名带 `AppHandle`，可经 `app.bridge_state::<TranslationState>()` 拿到已托管的 `Arc<DirectTranslationClient>`，anon token 缓存、consent TTL、滑动限流、取消标志全部在该 client 内，**无需新建状态、无需改 `core_dispatch` 命令签名、无需动 FFI**。
3. **两个必须显式处理的搬家行为点**（否则会丢语义）：
   - **错误码**：core 桥标准错误信封只透传固定契约码（`BridgeError::code()`，`support_state.inc:7-25`），内核的 `TRANSLATION_*` 稳定码**不会自动到达前端**；需要么给桥加一个携带域码的错误变体/`CoreError.domain_code`，要么在 handler 边界映射到契约码并同步改 TS。
   - **取消标志粘性**：`DirectTranslationClient::cancel()` 置位后，Tauri 命令路径从不调用 `reset_cancel()`（全仓 grep 仅 `direct.rs:730` 定义、`crates/ffi` 封装与测试调用），一次取消后后续请求会在 `direct.rs:791` 直接返回 `TRANSLATION_CANCELLED`。迁到 action 时应在 `translate.local.text` 入口 `reset_cancel()`（或改 per-request 取消句柄），不要把这个既有缺陷原样搬过去。
4. **方案 B（保留 raw IPC）在机械上可让测试变绿，但不是"静默放行"的合法形态**：门禁**没有**专门的签字文件/签字测试；正式流程 = ① `NATIVE_PLATFORM_COMMANDS` 加白、② `ui/README.md` 命令面补 7 条、③ `known-gaps.json` 的 `OLD-UI-RETIREMENT` 台账追加带 **owner 签字 + 架构债任务（owner/期限/退出标准）** 的证据。只做 ①（甚至只改测试）而不做 ②③ 就是被用户裁决明确禁止的"简单塞进宿主例外 / 静默放行"；而且翻译不满足 `NATIVE_PLATFORM_COMMANDS` 的语义准入（该集合注释 `test_ci.py:1530-1534` 限定为"需 WebviewWindow/平台 State 句柄的原生窗口/系统 API"），不能塞进"宿主层原生平台命令"桶，必须单立"业务 raw IPC 临时例外（架构债）"分组。**推荐 A；B 仅在 A 被证明短期不可行时，按完整签字+债流程走。**
5. **README 双向一致性**：A 方案下注册表删掉 7 个命令，README 现有 9 条清单已与注册表相等，**无需新增命令 bullet**（但不得在「命令面」段用反引号裸写 `translate_*`，否则触发幽灵断言）；B 方案下必须在「命令面」段逐字补 7 条反引号 bullet，且不能多写。

---

## 1. 门禁真实失败输出

### 1.1 复跑命令（离线、无需设备）

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
python3 ci/jobs/tests/test_ci.py OldUiRetirementTest 2>&1 | tail -40
# 退出码 1；Ran 6 tests in 0.015s；FAILED (failures=2)
```

完整输出（46 行，已落 `/tmp/oldui_fail.txt`，以下为原文）：

```
...FF.
======================================================================
FAIL: test_only_core_bridge_is_registered (__main__.OldUiRetirementTest.test_only_core_bridge_is_registered)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "/home/user/Doubao/chats/38455306599034882/wt/prefill/ci/jobs/tests/test_ci.py", line 1549, in test_only_core_bridge_is_registered
    self.assertEqual(
AssertionError: Lists differ: ['cor[120 chars]e', 'translate_cancel', 'translate_consent_gra[146 chars]ate'] != ['cor[120 chars]e', 'win_control', 'win_state']

First differing element 7:
'translate_cancel'
'win_control'

First list contains 7 additional elements.
First extra element 9:
'translate_consent_revoke'

  ['core_capabilities',
   'core_dispatch',
   'core_subscribe',
   'mac_focus_window',
   'mac_prefs',
   'mac_set_appearance',
   'mac_set_badge',
-  'translate_cancel',
-  'translate_consent_grant',
-  'translate_consent_revoke',
-  'translate_consent_status',
-  'translate_get_mode',
-  'translate_local',
-  'translate_set_mode',
   'win_control',
   'win_state']

======================================================================
FAIL: test_readme_command_lists_match_registry (__main__.OldUiRetirementTest.test_readme_command_lists_match_registry)
----------------------------------------------------------------------
Traceback (most recent call last):
  File "/home/user/Doubao/chats/38455306599034882/wt/prefill/ci/jobs/tests/test_ci.py", line 1499, in test_readme_command_lists_match_registry
    self.assertFalse(missing, f"注册表命令未出现在 ui/README.md: {sorted(missing)}")
AssertionError: {'translate_set_mode', 'translate_consent_revoke', 'translate_cancel', 'translate_get_mode', 'translate_local', 'translate_consent_status', 'translate_consent_grant'} is not false : 注册表命令未出现在 ui/README.md: ['translate_cancel', 'translate_consent_grant', 'translate_consent_revoke', 'translate_consent_status', 'translate_get_mode', 'translate_local', 'translate_set_mode']

----------------------------------------------------------------------
Ran 6 tests in 0.015s

FAILED (failures=2)
```

### 1.2 用测试自身方法算出的集合（不是目测）

通过 `importlib` 加载 `test_ci.py` 并直接调用 `OldUiRetirementTest()._registered()` / `._readme_listed()`：

- **注册表 `_registered()`：16 个**（`ui/src-tauri/src/lib.rs:186-211` 的 `generate_handler!` 经平衡括号解析）：

  ```
  ['core_capabilities', 'core_dispatch', 'core_subscribe',
   'mac_focus_window', 'mac_prefs', 'mac_set_appearance', 'mac_set_badge',
   'translate_cancel', 'translate_consent_grant', 'translate_consent_revoke',
   'translate_consent_status', 'translate_get_mode', 'translate_local', 'translate_set_mode',
   'win_control', 'win_state']
  ```

- **README「命令面」`_readme_listed()`：9 个**（`ui/README.md` 第 19 行 `## 命令面` 到第 47 行 `## 发布门禁` 之间，反引号裸 snake token，丢弃 `lib.rs`）：

  ```
  ['core_capabilities', 'core_dispatch', 'core_subscribe',
   'mac_focus_window', 'mac_prefs', 'mac_set_appearance', 'mac_set_badge',
   'win_control', 'win_state']
  ```

- **MISSING（注册表 → README，正向断言 `:1499`）= 7 个 translate 命令**；**PHANTOM（README → 注册表，反向断言 `:1508-1509`）= 空集**。

### 1.3 门禁 6 个用例全貌（`OldUiRetirementTest`，`test_ci.py:1435`）

| 用例 | 位置 | 当前状态 | 守什么 |
|---|---|---|---|
| `test_gap_is_registered_and_not_release_blocking` | `:1475-1481` | 绿 | `known-gaps.json` 有 `OLD-UI-RETIREMENT`，`status=open`、`blocks_release=false`、有 `owner/close_when` |
| `test_readme_command_lists_match_registry` | `:1495-1499` | **红** | 注册表每个命令都必须被 README「命令面」覆盖 |
| `test_readme_lists_no_phantom_commands` | `:1501-1509` | 绿 | README 不得列注册表不存在的命令（双向相等） |
| `test_default_host_still_points_to_desktop_web` | `:1511-1521` | 绿 | `frontendDist` 含 `desktop-web`；旧配置/旧构建脚本不存在 |
| `test_old_ui_archive_is_gone` | `:1523-1528` | 绿 | `ui/src`、`ui/dist`、`ui/dist-web`、`scripts/build-web.sh` 不存在 |
| `test_only_core_bridge_is_registered` | `:1544-1552` | **红** | 注册集合精确 = `core_bridge(3)` + `NATIVE_PLATFORM_COMMANDS(6)` |

---

## 2. `core_bridge` 能不能承载翻译？（可行性裁决）

### 2.1 注册模型：编译期静态 action 表，不是动态插件

- 唯一业务入口是 Tauri 命令 `core_dispatch`（`ui/src-tauri/src/commands.rs:15-23`），它同步调用 `core_bridge::dispatch`（`core_bridge/dispatch.inc:1-8`）。
- `dispatch_inner`（`dispatch.inc:15-39`）先过应用锁策略，再用 `route_for`（`dispatch.inc:90-140`）按 `action_id` 的"第一段.第二段"选子路由，各 `*_router` 用 **match 臂静态列举 action**（如 `messaging_router` `:207-233`、`wallet_router` `:304-321`）。
- `Route<R>` 类型是**同步函数指针**：`type Route<R> = fn(&tauri::AppHandle<R>, &AppState, &CoreState, &CoreRequest) -> Result<Value, BridgeError>;`（`core_bridge/support_http.inc:9-10`）。
- 因此"action 是否静态注册"的答案是：**是，编译期静态注册**。新增一个 action 的标准动作是：① 在某个 router 加 match 臂；② 把 action id 加进 `IMPLEMENTED_ACTIONS`（`support_state.inc:807`）或 `STUBBED_ACTIONS`（`:1271`）；③ 前端契约 `core-contract.ts` 的 `ACTIONS` 登记（类型层 `ActionId = string`，`core-contract.ts:10`）。没有运行时动态注册中心，但这正是该桥既有 ~200 个 action 的工作方式，翻译没有特殊障碍。
- **`crates/client` 没有 dispatch 表**：在 `crates/client/src` 全量 grep `dispatch|action_id|IMPLEMENTED_ACTIONS|core_dispatch` 无命中（该 crate 只有 `execute.rs`/`lib.rs`，是 HTTP/QUIC 客户端层）。桌面 action 路由只存在于 `ui/src-tauri/src/core_bridge`。`crates/ffi/src/client/translation.rs` 是 **Android UniFFI 薄封装**（文件头 `:1-24` 明确"Windows 不走本文件"），桌面走 action **不需要改 FFI**；移动端 FFI 与桌面桥共用同一个 `wxlike_translation::DirectTranslationClient` 内核，互不影响。

### 2.2 本地会话状态（anon token / consent TTL / 滑动限流 / 取消）可达

翻译所需的全部进程内状态都在 `DirectTranslationClient` 内（`crates/translation/src/direct.rs:604-645`）：

- **anon 混元 token 缓存**：`HunyuanProvider` 内 `Arc<Mutex<Option<AuthCache>>>`，仅 Rust 内存、不落盘（`direct.rs:7-9` 模块注释）。
- **consent 前置 + TTL**：`LocalConsent` + `MemoryConsentStore`，默认 TTL 10 分钟（`direct.rs:155-213`、`DirectClientConfig::default` `:464-475`）；`grant_consent/consent_status/revoke_consent` 在 `:709-723`。
- **滑动窗口限流**：`LocalRateLimiter` 默认 30 次/分钟/进程（`direct.rs:220-273`、`:468-470`），`translate()` 在发请求前 `limiter.check_at`（`:788`）。
- **取消标志**：`Arc<AtomicBool>`（`direct.rs:611`、`cancel()` `:725-728`）。

桌面侧该 client 已作为 Tauri 托管状态注册一次：`lib.rs:80` `app.manage(translate_local::TranslationState::new())`，`TranslationState { client: Arc<DirectTranslationClient<UreqTransport>> }`（`translate_local.rs:30-54`）。

`core_dispatch` 的 handler 签名虽然没有直接注入 `TranslationState`，但带 `app: &tauri::AppHandle<R>`，可经桥唯一状态访问器取到：

```rust
// support_state.inc:94-112（BridgeStateExt，缺失回 NotReady，不 panic、不惰性 manage）
let ts = app.bridge_state::<crate::translate_local::TranslationState>()?;
let client: &Arc<DirectTranslationClient<UreqTransport>> = &ts.client;
```

`BridgeStateExt` 是 `pub(crate)` trait 且定义在 `core_bridge` 模块内，新增的 `core_bridge/*.inc` 与 `dispatch.inc` 同模块，可直接调用；**不需要改 `core_dispatch` 命令签名，也不需要第二次 `manage`**（符合 `lib.rs:69-81` "唯一注册点"约束）。

结论：**状态可达、单例复用、无第二套实现**。现有 `translate_local.rs` 的 7 个 command 本质就是"薄命令层 + 同一个 client"（`translate_local.rs:1-18` 模块口径），搬到桥里只是把 `#[tauri::command]` 入参换成 `CoreRequest.params` + `app.bridge_state`，业务逻辑仍调 `wxlike_translation`，不重写。

### 2.3 流式返回 SSE 增量：当前不具备，但 raw IPC 路径同样不具备，无行为损失

- `core_dispatch` 是**一元请求/响应**：`CoreRequest`（`types.inc:15-23`）进、`CoreReply`（`types.inc:28-31`）出，`Route` 返回单个 `Result<Value, BridgeError>`，命令面没有 SSE/stream 通道。
- 桥另有 **`core_subscribe` 事件泵**（`commands.rs:35-46`；`emit_core` 在 `support_events.inc:21`，fire-and-forget 发 `core://event` 并进环形日志，支持游标补发）。理论上可做"action 启动任务 → `emit_core("translate.local.chunk", job_id, delta)` → 前端 `core_subscribe` 收增量 → `translate.local.cancel` 取消"。
- 但**翻译内核当前是同步一元 API**：`DirectTranslationClient::translate_now` 返回完整 `DirectTranslation`（`direct.rs:739-748`）；上游混元 SSE 由 `HunyuanProvider` 的 `SseDecoder` 内部拼接成整段（`crates/translation/src/hunyuan.rs:147、239-389`，`delta.content` 在 `:344-345` 被聚合，没有对外回调/流）。
- 现状的 7 个 raw IPC 命令也都是一元返回（`translate_local` 返 `TranslateLocalResultDto`，`translate_local.rs:107-132`），**没有任何 SSE 增量行为**。因此方案 A 迁移不丢流式能力（本来就没有）。若产品后续要"边译边出字"，属于独立增强：内核加流式方法/回调 + 桥 action 发事件 + 前端订阅，两条路径都要新做，不能算本次搬家的阻塞项。

### 2.4 取消语义怎么做

- 映射为独立 action `translate.local.cancel`：handler 取到 `TranslationState` 后调 `client.cancel()`（`direct.rs:726-728`），与现有 `translate_cancel`（`translate_local.rs:180-183`）完全同构；协作式取消在阶段边界生效，进行中的阻塞 HTTP 由 60s 超时兜底（`direct.rs:725` 注释、`DirectClientConfig.timeout_ms=60_000` `:471`）。
- **必须注意的既有缺陷（搬家时不要继承）**：`cancel()` 把 `AtomicBool` 置 true，而 Tauri 命令路径**从不 reset**。全仓 grep `reset_cancel` 仅见 `direct.rs:730` 定义、`crates/ffi/src/client/translation.rs:184-185` 封装、`crates/translation/tests` 与 `crates/ffi/tests`；`ui/src-tauri` 无调用。`translate()` 在发请求前检查该标志（`direct.rs:791-796`），置位后若不 reset，下一次翻译会直接回 `TRANSLATION_CANCELLED`。Android FFI 侧由 Kotlin 在每次请求前 `reset_cancel()`（FFI 封装已暴露），桌面 raw 路径缺这一步。方案 A 应在 `translate.local.text` handler 入口先 `client.reset_cancel()`（或把取消标志改成 per-request 句柄），并补一个桌面桥单测钉住"取消后可再次翻译"。

### 2.5 两个容易在搬家时丢行为的点：锁策略与错误码

#### 2.5.1 应用锁策略（raw IPC 现在绕过，core_dispatch 默认受管）

`dispatch_inner` 在路由前统一执行锁策略（`dispatch.inc:15-39`，Allow/Deny/Locked 臂分别在 `:24/:26/:30`）：`contracts/lock-policy.json` 的 `allow` / `deny` / `deny_prefixes` 经 `build.rs` 编译期 codegen（`dispatch.inc:51-60`）。**`translate.*` 目前不在 `lock-policy.json` 任何列表中**（grep 无命中），因此默认走 `LockPolicy::Locked`：应用锁定时翻译 action 回 `UNAUTHENTICATED`（`dispatch.inc:30-32`）。

- 现状 raw IPC 命令**不经过**这道锁闸门（Tauri command 直接被 invoke）。迁到 `core_dispatch` 后会新增"锁定即拒"行为。
- 取舍：翻译发生在聊天弹层/设置页，通常仅解锁后可达，默认 Locked 与其他业务 action 一致，可接受；若产品要求锁定态也能查 consent/读模式，把只读 action（`translate.local.consent.status`、`translate.local.mode.get`）加入 `contracts/lock-policy.json:7-24` 的 `allow`，写操作按需进 `deny`（`:27` 起）或保持默认。改 JSON 后由 `build.rs` 重新生成常量，无需手改 Rust。

#### 2.5.2 错误码（最关键的语义保真点）

- 现有 raw 命令把内核错误序列化为 `{code,message}` 作为 Tauri reject（`translate_local.rs:82-96`，`From<DirectTranslationError>` 取 `error.code()` 与 `user_message()`），桌面 `translate-sheet.tsx:83-96` 直接读 `e.code`，并按 `TRANSLATION_*` 分支（`translate-sheet.tsx:56-81`）。
- core 桥标准信封的错误码来自 `BridgeError::code()`（`support_state.inc:7-25`），是**固定契约码**（`UNAUTHENTICATED/FORBIDDEN/VALIDATION/RATE_LIMITED/DEPENDENCY_UNAVAILABLE/OFFLINE/CANCELLED/INTERNAL/...`），`CoreError.code` 还是 `&'static str`（`types.inc:33-41`），`CoreReply::from_result`（`support_state.inc:159-173`）只填这些码。**内核的 `TRANSLATION_CONSENT_REQUIRED` / `TRANSLATION_RATE_LIMITED` / `TRANSLATION_TIMEOUT` / `TRANSLATION_NO_NETWORK` / `TRANSLATION_UPSTREAM_*` 等不会自动透传。**
- 两条保真路线：
  - **路线 ①（推荐，码不丢）**：给桥增加一个携带域码的错误变体，例如在 `types.inc:46-75` 的 `BridgeError` 加 `Domain { code: &'static str, message: String }`，在 `support_state.inc:7-25` 的 `code()` 加 `BridgeError::Domain { code, .. } => code`，并在 `message()` 的通配 or 列表（`:27-43`）补上该变体。`DirectErrorCode::code()` 本就返回 `&'static str`（`direct.rs:313-329`），可直接填入。这样 `CoreReply.Err.error.code` 原样是 `TRANSLATION_*`；前端 `ServiceError.rawCode`（`errors.ts:109、124-134`）保留原始码，弹层可继续按 `rawCode` 分支。需同步把 `core-contract.ts:20-33` 的 `ErrorCode` 放宽为 `ErrorCode | string`（或补 `TRANSLATION_*` 联合）。
  - **路线 ②（最小改动，码归并）**：handler 边界把内核错误映射到既有契约码——`CONSENT_REQUIRED→FORBIDDEN`、`RATE_LIMITED/UPSTREAM_RATE_LIMITED→RATE_LIMITED`（`retryable=true`，`support_state.inc:45-47`）、`INVALID_ARGUMENT→VALIDATION`、`CANCELLED→CANCELLED`、`NO_NETWORK/TIMEOUT→OFFLINE`（可重试）、`UPSTREAM_UNAVAILABLE/BAD_RESPONSE→DEPENDENCY_UNAVAILABLE`、`UNAUTHORIZED→UNAUTHENTICATED`、`DISABLED/SERVER_PROXY_UNCONFIGURED/INTERNAL→INTERNAL`（`DISABLED` 也可考虑 `NOT_IMPLEMENTED`，但语义是"功能被关"，建议 `INTERNAL`+中文 message 或新增域码）。静态中文 `user_message()` 放进 `BridgeError` 的 message，UX 文案不丢；但前端 `translate-sheet.tsx:56-81` 的 `TRANSLATION_*` switch 必须改成按契约码/`rawCode` 分支。
- 无论哪条路线，**consent 前置、本地限流、上游 429/503/超时/无网/鉴权的区分都在内核 `translate()`（`direct.rs:751-835`）里，handler 只是适配层，不会因为搬家而改变判定顺序**（off→入参校验→consent→限流→取消→直连/代理）。

### 2.6 可行性总结

**可行。** 静态 action 表 + `AppHandle` 取托管状态 + 复用同一内核，使得"翻译收进 `core_dispatch`"不需要任何架构级改造；主要工作量在 ① 7 个 action 的桥 handler/DTO/目录登记，② 错误码保真方案选择，③ 桌面两个调用方改走 `CoreClient`，④ 过 `catalog_drift.rs` 静态对账。`crates/client` 与移动端 FFI 无需改动。

---

## 3. 方案 A：把翻译收进 `core_dispatch` 的 action（推荐）

### 3.1 action 命名与 DTO（1:1 对应 7 个命令，避开已被占用的 `translate.*` 服务端代理命名）

注意：`translate.text` / `translate.consent.grant` / `translate.consent.revoke` / `translate.data.delete` 这 4 个 action **已存在**，是经 `authed_json` 打我方服务端 `/api/v1/translation*` 的**服务端代理**路径（`core_bridge/domains/discover.inc:130-133`，已登记 `IMPLEMENTED_ACTIONS` 于 `support_state.inc:973-976`）。桌面 `local_direct` 是**进程内直连混元、不经过我方服务器、不要求登录 Bearer** 的另一条数据面，必须用独立前缀 `translate.local.*`，避免与服务端代理臂重名/误路由。

| 旧 raw 命令 | 新 action_id | params（`CoreRequest.params`） | 成功 `data` |
|---|---|---|---|
| `translate_local` | `translate.local.text` | `{ text: string, source?: string\|null, target: string }` | `{ text, sourceLanguage, targetLanguage, confidence, provider, mode }`（复用 `TranslateLocalResultDto`，`translate_local.rs:70-79`） |
| `translate_consent_status` | `translate.local.consent.status` | `{}` | `{ granted: boolean, expiresAtMs: number }`（复用 `ConsentStatusDto`，`:99-104`） |
| `translate_consent_grant` | `translate.local.consent.grant` | `{ ttlMs?: number }` | `{ expiresAtMs: number }`（旧命令直接返 `i64`；信封建议包对象，最小改动也可返数字） |
| `translate_consent_revoke` | `translate.local.consent.revoke` | `{}` | `{ ok: true }`（旧命令返 `()`，信封需 data） |
| `translate_get_mode` | `translate.local.mode.get` | `{}` | `"local_direct" \| "server_proxy" \| "off"`（字符串） |
| `translate_set_mode` | `translate.local.mode.set` | `{ mode: string }` | `{ ok: true }`；未知 mode 回 `VALIDATION` + 中文 message（对齐 `translate_local.rs:171-174`） |
| `translate_cancel` | `translate.local.cancel` | `{}` | `{ ok: true }`（尽力而为，对齐 `:180-183`） |

DTO 全部 camelCase（Rust 侧 `#[serde(rename_all = "camelCase")]` 已具备）；错误统一走 `CoreReply.Err { ok:false, error:{code,message,retryable,request_id,...} }`（`types.inc:28-41`），不再用 Tauri reject。

### 3.2 Rust 侧落点（file:line → 改成什么）

1. **新增桥碎片 `ui/src-tauri/src/core_bridge/translate_local.inc`**（在 `core_bridge.rs:52` 的 `include!("core_bridge/tests.inc");` 之前加一行 `include!("core_bridge/translate_local.inc");`）：
   - 定义 `fn translate_local_router<R: tauri::Runtime>(app, state, core, req) -> Result<Value, BridgeError>`，match 上述 7 个 action id；未命中回 `Err(unrouted(req))`（`unrouted` 见 `dispatch.inc:144-149`）。
   - 7 个 `act_translate_local_*` 薄 handler，签名符合 `Route<R>`（`support_http.inc:9-10`）；统一 `let ts = app.bridge_state::<crate::translate_local::TranslationState>()?;`（`support_state.inc:94-112`）。
   - `translate.local.text`：入口先 `ts.client.reset_cancel()`（修粘性，见 §2.4），再 `ts.client.translate_now(DirectTranslateRequest{...})`；成功 `serde_json::to_value(TranslateLocalResultDto{...})`，失败按 §2.5.2 路线 ①/② 转 `BridgeError`。
   - 其余 6 个直接调 `consent_status/grant_consent/revoke_consent/mode/set_mode/cancel`（`direct.rs:693-728`），返回值包成 `json!({...})`。
   - 注意：`translate.local.*` 是本地直连，**不要**调 `authed_json`/`require_session`（那是服务端代理臂的登录闸门，`support_http.inc:21` 起）；本地直连的"授权"是 consent，不是服务端会话。
2. **路由接入 `ui/src-tauri/src/core_bridge/domains/discover.inc:317`**：把 g07 router 末尾的 `_ => Err(unrouted(req)),` 改为 `_ => translate_local_router(app, state, core, req),`（现有 `translate.text` 等 4 条显式臂 `:130-133` 保留，互不冲突）。这是仓库既有的"旧 router 兜底委托碎片"模式（参照 `dispatch.inc:237-249` `delegate_chat_or_unrouted`、`:379-391`），`catalog_drift.rs` 的前缀可达性测试（`ui/src-tauri/tests/catalog_drift.rs:674-766`）会沿调用边确认 `translate_local_router` 可达。
   - 备选：直接在 `g07_discover_domain_router` match 内加 7 条臂（owner=g07，静态对账更直接），handler 仍放新 inc。二选一，推荐委托式以保持 g07 碎片只做服务端透传。
3. **能力目录 `ui/src-tauri/src/core_bridge/support_state.inc:807` `IMPLEMENTED_ACTIONS`**：在 `:973-976` 现有 4 条 `translate.*` 后追加 7 条 `"translate.local.*"`。否则 `core_capabilities` 不上报且 `catalog_drift.rs:649-655`（已路由未登记）变红。7 个都可真实实现，**不要**放进 `STUBBED_ACTIONS`（`:1271-1278`）。
4. **错误码保真（推荐路线 ①）**：`ui/src-tauri/src/core_bridge/types.inc:46-75` 给 `BridgeError` 加 `Domain { code: &'static str, message: String }`；`support_state.inc:7-25` 的 `code()` 加臂返回该 code，`:27-43` 的 `message()` 通配 or 列表补 `BridgeError::Domain(_, m)`。`CoreReply::from_result`（`:159-173`）无需改即透传。若选路线 ②，则只在新 handler 内做映射，不动枚举。
5. **锁策略（按需）**：`contracts/lock-policy.json:7-24` `allow` 加只读 action（若要锁定态可用）；写操作默认 Locked 即可。改后 `build.rs` codegen 自动重生成（`dispatch.inc:51-60`）。
6. **移除 raw 注册 `ui/src-tauri/src/lib.rs:203-210`**：从 `generate_handler!` 删除 7 个 `translate_local::*` 行。**保留** `:49` `pub mod translate_local;`（DTO/`TranslationState` 仍被桥复用）与 `:80` `app.manage(TranslationState::new())`（桥 handler 依赖该托管状态）。`translate_local.rs` 里 7 个 `#[tauri::command]` 函数可删除或降级为普通函数（桥不再经 Tauri 命令调用）；推荐把 DTO 与 `TranslationState` 保留、命令函数体删除，避免 dead_code 与"仍可被 invoke"的误解。
7. **（建议但非门禁）补桥集成测试**：参照 `ui/src-tauri/tests/catalog_drift.rs:907-989` 的垂直切片写法，钉住 7 个 `translate.local.*` 的路由归属、目录登记与错误码透传；`crates/translation` 内核已有 20+ 离线单测（`direct.rs:855-1288`），桥层只需薄适配测试。

### 3.3 桌面改动点（file:line → 改成什么）

1. **`apps/desktop-web/src/shell/core-contract.ts`**
   - `:193` `ACTIONS` 增加 7 个键，例如 `translateLocalText: "translate.local.text"`、`translateLocalConsentStatus: "translate.local.consent.status"`、`...Grant/Revoke/ModeGet/ModeSet/Cancel`。
   - `:20-33` `ErrorCode` 若走路线 ① 透传 `TRANSLATION_*`，把 `code` 类型放宽为 `ErrorCode | string`（`DomainError.code` 在 `:36`），或显式补 `TRANSLATION_*` 联合。
2. **`apps/desktop-web/src/win/pages/chat/translate-sheet.tsx`**（注意：该文件当前**零引用、未挂载**，全 `apps/desktop-web/src` grep 仅命中自身；仍应迁移以免将来挂载时复活 raw IPC）
   - 删 `:17` `import { invoke } from "@tauri-apps/api/core"`，改用 `createCoreClient()`（`src/win/service/core-client.ts:66`；按该文件头注释，页面应经 `DesktopAppService`，最小改动可直接 `createCoreClient()`）。
   - `:144` `invoke("translate_consent_status")` → `core.call<ConsentStatusDto>("translate.local.consent.status")`；
   - `:176` `invoke("translate_local", {...})` → `core.call<TranslateResultDto>("translate.local.text", { text, source: source ?? null, target: targetLang })`；
   - `:204` `invoke("translate_consent_grant", { ttlMs })` → `core.call("translate.local.consent.grant", { ttlMs })`；
   - `:217` `invoke("translate_cancel")` → `core.call("translate.local.cancel")`。
   - 错误读取从 `e.code`（Tauri reject DTO，`:83-88`）改为 `ServiceError`：`core.call` 失败抛 `ServiceError`（`core-client.ts:105`、`errors.ts:124-134`），原始码在 `e.rawCode`（`errors.ts:109`），展示文案用 `e.message`；`fallbackMessage`（`:56-81`）的 switch 改为按 `rawCode`（路线①）或契约码（路线②）分支；`TRANSLATION_CANCELLED` 判定（`:192-195`）改为 `e.rawCode === "TRANSLATION_CANCELLED"` 或 `e.code === "CANCELLED"`。
   - 成功返回值：`core.call` 已解包 `CoreReply.data`（`core-client.ts:101-102`），不要再取 `.data`。
3. **`apps/desktop-web/src/win/pages/settings/translate-direct-settings.tsx`**（**在线挂载**：`settings-real.tsx:38` import、`:173` `<TranslateDirectSettings />`）
   - `:48` `translate_get_mode` → `core.call<string>("translate.local.mode.get")`；
   - `:55` `translate_consent_status` → `core.call<ConsentStatusDto>("translate.local.consent.status")`；
   - `:75` `translate_set_mode` → `core.call("translate.local.mode.set", { mode: next })`；
   - `:90` `translate_consent_grant` → `core.call("translate.local.consent.grant", { ttlMs: 10*60*1000 })`；
   - `:105` `translate_consent_revoke` → `core.call("translate.local.consent.revoke")`。
   - 该文件 `errorText`（`:31-37`）读 `e.message` 仍适用（`ServiceError.message` 即桥中文 message）；mode.get 成功 data 是字符串，注意 `core.call<string>` 泛型。
4. **`scripts/check-core-transport.mjs`**：其域交叉校验只覆盖 `discover.`/`mini.`/`wallet.`/`call.`/`video.`/`content.`/`file.` 等前缀（`:281-300`，`discover` 的 `actionPrefix: "discover."`），**不覆盖 `translate.`**，故新增 `translate.local.*` 不触发该脚本；若未来要把翻译纳入该守卫，再补一份 domain 配置（可选）。
5. 前端验证：`cd apps/desktop-web && WX_WIN_BUILD=1 npx tsc --noEmit` 与 `npx vitest run`（该页/设置页若有测试需同步改 mock；`translate-sheet` 目前无挂载测试）。

### 3.4 现有语义如何在搬家后保持（不丢行为清单）

- **consent 前置**：仍由 `DirectTranslationClient::translate()` 第 2 步 `consent.check_at`（`direct.rs:785`）在任何网络前执行，未授权/过期回 `TRANSLATION_CONSENT_REQUIRED`（`direct.rs:202-212、315`）；`translate.local.consent.*` 三个 action 直接操作同一 `LocalConsent`（TTL 10 分钟、内存存储，重启重置——与现状一致）。
- **滑动限流**：`translate()` 第 3 步 `limiter.check_at`（`direct.rs:788`），30 次/分钟/进程；`TRANSLATION_RATE_LIMITED` 与上游 `TRANSLATION_UPSTREAM_RATE_LIMITED` 区分保留。
- **错误码/中文文案**：按 §2.5.2 路线 ① 原样透传 `TRANSLATION_*` 与 `user_message()`；路线 ② 至少保留分类与中文 message。
- **取消**：`translate.local.cancel` → 同一 `AtomicBool`；并在 text 入口 reset 修粘性（§2.4），60s 超时兜底不变。
- **模式路由**：`translate.local.mode.set/get` 操作同一 `TranslationMode`（`local_direct/server_proxy/off`，`direct.rs:47-101、693-703`）；`off` 时 `translate()` 回 `TRANSLATION_DISABLED`（`direct.rs:757-762`），`server_proxy` 未配 URL 回 `TRANSLATION_SERVER_PROXY_UNCONFIGURED`（`:825-829`），均不静默回退。
- **token 安全**：anon token 仍只在 Rust 内存，action 响应 DTO 不含 token（`direct.rs:1095` 测试已断言结果无 `token` 字段）；webview 只经 `core_dispatch` 拿结果。
- **锁/鉴权差异**：见 §2.5.1，默认新增锁定闸门（与其他业务 action 一致），如需锁定可用再配 `lock-policy.json`。

### 3.5 必须同步通过的 Rust 静态对账（`cargo test -p wxlike-ui-lib --test catalog_drift`）

`ui/src-tauri/tests/catalog_drift.rs` 静态读 `core_bridge` 拼接源码，A 方案必须满足：

- `capability_catalog_matches_the_dispatch_table`（`:627-662`）：路由臂集合 == `IMPLEMENTED_ACTIONS ∪ STUBBED_ACTIONS`，且两表互斥、目录无重复。
- `prefix_table_routes_every_router_arm`（`:674-766`）：`translate.local.*` 臂所在 router 必须能从 `route_for` 的 `("translate", _) => g07_discover_domain_router`（`dispatch.inc:126-128`）经调用边到达（委托式接法天然满足）；反向要求 `translate` 前缀至少有臂（已有 4 条服务端代理臂）。
- `no_action_is_listed_in_both_the_entry_and_a_router`（`:775-800`）：`route_for` 只许出现域前缀，不许写 `translate.local.text` 这类点分 action（现状已合规，勿在总入口列举）。
- `shared_handlers_are_deliberately_registered`（`:805-844`）：若一个 handler fn 服务多条 action（如共用 consent handler），必须进 `VETTED_SHARED_HANDLERS`（`:80-96`）并在 `shared_handlers.rs` 有逐条副作用证明；建议一臂一 fn 以规避。
- `every_action_the_ui_dispatches_is_accounted_for`（`:850-877`）：`core-contract.ts` `ACTIONS` 里新增的每个 id 必须在 Rust 目录/stub 中登记（只查 TS→Rust 单向，Rust 多出的 action 不报错，但建议双向对齐）。
- `capabilities_advertise_exactly_the_catalog`（`:881-896`）：`core_capabilities().actions` 必须逐字等于 `IMPLEMENTED_ACTIONS`。

---

## 4. 方案 B：保留 raw IPC，按门禁补齐"owner 签字 + 架构债登记"

### 4.1 门禁到底需要什么形态的登记？（实测：没有专门签字文件）

- `OldUiRetirementTest` 共 6 个用例（§1.3），**没有任何一个读取 sign-off 文件或签字字段**。`test_gap_is_registered_and_not_release_blocking`（`test_ci.py:1475-1481`）只校验 `known-gaps.json` 中 `OLD-UI-RETIREMENT` 的 `status=open`、`blocks_release=false`、`owner` 非空、`close_when` 非空。
- 门禁注释（`test_ci.py:1530-1534`）对例外流程的原文要求是："除此之外新增任何 raw IPC 命令都会让本测试失败；**新增条目必须同步 `ui/README.md`「命令面」与 OLD-UI-RETIREMENT 台账，并经 owner 签字**。"
- 仓库里"签字"的既有形态是**台账 evidence 文本 + owner 字段 + 同提交评审**，不是独立机检文件：`known-gaps.json:133` 已记录 2026-12-09 对 `win_*`/`mac_*` 的"explicit bounded exception … (owner sign-off deviation)"，`owner` 字段为 `G10`（`:128`）。`docs/` 下的"签字"多为验收表（如 `docs/mobile-native/acceptance-map.md:140-142`、`docs/ops/pg-cutover-runbook.md:325-344`），与本门禁无关；`docs/old-ui-retirement.md:307-311`（§7.6）明确要求 README 清单与注册表逐字相等、台账保持 open，`:336` 强调"严禁为了让文档/注释通过而修改 `test_ci.py` 的断言"。

因此方案 B 的"正式流程"由**三个同步落地点 + 一个真实签字 + 一个可追踪债务**构成，缺一即退化为静默放行：

1. **白名单（机械变绿 `test_only_core_bridge_is_registered`）**：`ci/jobs/tests/test_ci.py:1535-1542` `NATIVE_PLATFORM_COMMANDS` 加入 7 个名字。注意该集合的语义准入（`:1530-1534`）是"需 Tauri 注入 WebviewWindow / 平台 State 句柄并直接调原生窗口/系统 API"，**翻译不满足**（它只用 `TranslationState` 里的进程内 client，无窗口句柄、无系统 API）。所以**不能**把翻译混进现有"宿主层原生平台命令"注释桶，必须在集合内/旁以独立、有界、带债编号的分组注释标明"业务 raw IPC 临时例外（非宿主原生）"，并写明退出条件。
2. **README 命令面（变绿 `:1499` 且不触发 `:1508`）**：`ui/README.md:19-45`「命令面」段新增一个**独立分组**（建议放在 `:43` 原生命令之后、`:45` 之前），7 条反引号 bullet 逐字等于注册名；标题/说明要如实写成"业务能力临时 raw IPC 例外（架构债，owner 签字，限期 re-home 到 `core_dispatch`）"，不得冒用 `:31` "宿主层原生平台命令"的定性。
3. **台账 + 签字 + 债务（变绿 `:1475` 并满足"owner 签字"）**：`ci/jobs/policy/known-gaps.json` 的 `OLD-UI-RETIREMENT`（`:127-135`）：
   - `owner` 已是 `G10`（`:128`），签字人应是该 owner（或其书面授权人），在 `evidence`（`:133`）追加一条带**日期、签字人、批准 commit/PR、理由、债务任务 id、负责人、期限、退出标准**的记录，仿照 2026-12-09 例外的写法但明确这是"业务能力临时例外"而非宿主原生例外；
   - `status` 保持 `open`、`blocks_release` 保持 `false`（`test_ci.py:1478-1479` 强制）；
   - 架构债任务必须可追踪：可在 `evidence` 写明任务 id（如 `TRANSLATE-RAW-IPC-DEBT`）+ owner + 目标日期 + 退出标准（"7 个命令 re-home 到 `translate.local.*` action、从 `NATIVE_PLATFORM_COMMANDS` 与 README 删除、`OldUiRetirementTest` 仍绿"）；也可新增一个独立 gap 条目（如 `id: "TRANSLATE-RAW-IPC-DEBT"`，`status: open`、`blocks_release: false`、`owner/task/close_when` 齐全）做机器可读债务——`test_gap_is_registered...` 只查找 `OLD-UI-RETIREMENT`，额外 gap 不影响该测试。
   - 可选但建议：在 `docs/security/release-reviews/` 或 `docs/release/` 落一份 sign-off 证据文件（门禁不读它，但是流程证据，便于审计）；**没有**这个文件不影响测试，但"签字"必须真实落在台账 evidence 与评审记录里，不能口头放行。

### 4.2 方案 B 是否等于用户禁止的"静默放行"？

- **只做第 1 步（改 `NATIVE_PLATFORM_COMMANDS` 或只改测试）而不做 README/台账/签字/债务 = 静默放行**，且同时违反：用户裁决（"不能简单把 7 个命令塞进 `NATIVE_PLATFORM_COMMANDS` 当宿主例外"）、`test_ci.py:1530-1534` 注释的同步要求、`ui/README.md:29`（"前端业务动作必须走 `core_dispatch` 的 action 面，不能直接加 raw IPC"）、`known-gaps.json:134` `close_when`（"67 个旧命令 dropped from source or re-homed behind core_dispatch actions"）。此形态**不可走**。
- **完整 B（三件套 + 真实 owner 签字 + 有期限/退出标准的架构债）不是"静默"**：它是门禁注释与 2026-12-09 先例（`known-gaps.json:133`）所预设的"显式、有界、owner 签字偏差"通道，测试会绿、台账可审计。但它仍是**对架构规则的临时偏离**：翻译是纯业务能力、且方案 A 已被证明可行（§2、§3），因此 B 只能作为"A 短期确实无法落地"时的兜底，不能作为首选，也不得把它包装成"宿主原生命令"。

---

## 5. `ui/README.md` 命令面清单与对账测试的双向一致性（1495 / 1501 断言）

解析规则（`test_ci.py:1483-1493`）：只取 `ui/README.md` 中 `## 命令面` 到 `## 发布门禁` 之间的文本，用正则 `` `([a-z_][a-z_0-9]*)` `` 抽取反引号内**纯小写 snake 标识符**，丢弃 `lib.rs`。因此：

- 反引号里的 `translate_local` 会被当成命令名；点分 action 名 `` `translate.local.text` `` 因含 `.` **不匹配**该正则（不会被抽取），写在该段是安全的。
- 正向断言（`:1495-1499`）：`注册表 - README清单 = ∅`；反向断言（`:1501-1509`）：`README清单 - 注册表 = ∅`。两者合起来要求**该段反引号 snake 清单与 `generate_handler!` 注册名逐字相等**。

### 方案 A 实施后 README 怎么改

- 注册表删除 7 个 translate 命令后剩 9 个（3 core + 6 native），README 现状 `:25-43` 恰好列这 9 个，**命令 bullet 无需增删**，两条断言自动满足。
- 可在 `ui/README.md:29` 后补一句散文说明："翻译等业务能力经 `core_dispatch` 的 `translate.local.*` action 提供，不再注册 raw IPC。"——**不要**在「命令面」段用反引号裸写 `translate_local`/`translate_consent_*` 等旧名（会被反向断言判为幽灵命令）；若要写 action 名，用点分形式或不加反引号。
- `ui/README.md:16` 新旧边界表中"67 个命令已移除"等历史描述位于 `## 命令面` 之前（`:9-17`），不参与 `_readme_listed` 抽取，可保留；如数字过时可顺手更新但非门禁要求。

### 方案 B 实施后 README 怎么改

- 注册表保留 16 个，必须在 `ui/README.md:19-45` 段内**逐字补 7 条**反引号 bullet：`translate_cancel`、`translate_consent_grant`、`translate_consent_revoke`、`translate_consent_status`、`translate_get_mode`、`translate_local`、`translate_set_mode`（顺序不限，集合相等即可）。
- 不能多写任何未注册名（反向断言 `:1508`），也不能把 action 名/`translate.local.*` 混进该 bullet 清单（点分不被抽取，但若写成裸 snake 会成幽灵）。
- 同步把 `:31-36` 的"宿主层原生平台命令"定性改为"原生平台命令 + 业务 raw IPC 临时例外（架构债）"两组，避免语义误导；`:35-36` 要求的"同步 `test_ci.py` 的 `NATIVE_PLATFORM_COMMANDS` 与 OLD-UI-RETIREMENT 台账"必须同时完成。

---

## 6. 逐文件改动清单（file:line → 改成什么）

### 方案 A（推荐）

| 文件:行 | 改动 |
|---|---|
| `ui/src-tauri/src/lib.rs:203-210` | 从 `generate_handler!` 删除 7 个 `translate_local::*` 注册；保留 `:49` `pub mod translate_local;` 与 `:80` `app.manage(TranslationState::new())` |
| `ui/src-tauri/src/core_bridge.rs:52` 前 | 新增 `include!("core_bridge/translate_local.inc");` |
| `ui/src-tauri/src/core_bridge/translate_local.inc`（新增） | `translate_local_router` + 7 个 `act_translate_local_*` handler；经 `app.bridge_state::<TranslationState>()` 取 client；text 入口 `reset_cancel()`；错误按路线①/②映射；DTO 复用 `translate_local.rs` |
| `ui/src-tauri/src/core_bridge/domains/discover.inc:317` | 末尾 `_ => Err(unrouted(req))` 改为 `_ => translate_local_router(app, state, core, req)`（保留 `:130-133` 四条服务端代理臂） |
| `ui/src-tauri/src/core_bridge/support_state.inc:973-976` 后 | `IMPLEMENTED_ACTIONS` 追加 7 条 `translate.local.*`（勿放 STUBBED） |
| `ui/src-tauri/src/core_bridge/types.inc:46-75` + `support_state.inc:7-25,27-43` | （路线①）新增 `BridgeError::Domain { code, message }` 并在 `code()/message()` 透传 `TRANSLATION_*` |
| `contracts/lock-policy.json:7-24`（按需） | 若锁定态需只读翻译，把 `translate.local.consent.status`/`mode.get` 加入 `allow`；否则不改（默认 Locked） |
| `ui/src-tauri/src/translate_local.rs:107-183` | 7 个 `#[tauri::command]` 函数删除或降级为普通函数；保留 `TranslationState`（`:30-54`）与 DTO（`:70-104`） |
| `apps/desktop-web/src/shell/core-contract.ts:193` | `ACTIONS` 增加 7 个 `translate.local.*` 键；`:20-33` `ErrorCode` 放宽（路线①） |
| `apps/desktop-web/src/win/pages/chat/translate-sheet.tsx:17,144,176,204,217` | 去 `invoke`，改 `core.call` 7 个 action；错误改读 `ServiceError.rawCode/code`；`fallbackMessage` 改码表 |
| `apps/desktop-web/src/win/pages/settings/translate-direct-settings.tsx:48,55,75,90,105` | 5 处 `invoke` 改 `core.call`（mode.get/status/set/grant/revoke）；返回值按信封 data 解包 |
| `ui/README.md:29` 后 | 可选散文说明翻译走 `translate.local.*`；**不得**在命令面段裸写旧 snake 命令名 |
| `ci/jobs/policy/known-gaps.json:133` | 可选追加"翻译 7 命令已 re-home 到 core_dispatch"证据；gap 保持 open（close_when 还含通话/秘密聊天等） |
| `ui/src-tauri/tests/catalog_drift.rs` | 无需改（静态扫描自动覆盖）；建议新增翻译垂直切片测试（参照 `:907-989`） |

### 方案 B（仅在 A 短期不可行时，且必须完整）

| 文件:行 | 改动 |
|---|---|
| `ci/jobs/tests/test_ci.py:1535-1542` | `NATIVE_PLATFORM_COMMANDS` 加 7 个名字；**独立分组注释**标明"业务 raw IPC 临时例外（架构债）"，不得混入宿主原生语义 |
| `ui/README.md:19-45` | 新增独立"业务 raw IPC 临时例外（架构债，owner 签字）"分组，逐字列 7 条反引号 bullet；改写 `:31-36` 定性说明 |
| `ci/jobs/policy/known-gaps.json:127-135` | `evidence`（`:133`）追加 2026-12-13 签字记录：owner G10、签字人/日期/批准 commit、理由、债务任务 id/负责人/期限/退出标准；`status=open`、`blocks_release=false` 不变；可新增独立 debt gap |
| `docs/security/release-reviews/` 或 `docs/release/`（可选） | 落一份 sign-off 证据文件（门禁不读，审计用） |
| 禁止项 | 只改白名单/测试而不补 README、台账、签字、债务 = 静默放行，**不可走**；不得把翻译伪装成 `win_*`/`mac_*` 同类宿主原生命令 |

---

## 7. 实施后 `OldUiRetirementTest` 如何变绿（6 个用例）

**方案 A（删 raw 注册 + 加 action）：**

1. `test_gap_is_registered_and_not_release_blocking`（`:1475`）：不动 `known-gaps.json` 的 `OLD-UI-RETIREMENT`（仍 open/owner/close_when）→ 绿。
2. `test_readme_command_lists_match_registry`（`:1495`）：注册表 = 9（3 core + 6 native），README 清单 = 9，`missing=∅` → 绿。
3. `test_readme_lists_no_phantom_commands`（`:1501`）：README 未新增裸 snake 命令，`phantom=∅` → 绿。
4. `test_default_host_still_points_to_desktop_web`（`:1511`）：未动 `tauri.conf.json`/旧脚本 → 绿。
5. `test_old_ui_archive_is_gone`（`:1523`）：未动 `ui/src` 等 → 绿。
6. `test_only_core_bridge_is_registered`（`:1544`）：注册集合精确等于 `core_bridge + NATIVE_PLATFORM_COMMANDS`（9 个）→ 绿。

> 注意：`OldUiRetirementTest` 只跑 Python 门禁；A 方案还必须单独过 `cargo test -p wxlike-ui-lib --test catalog_drift`（action 臂↔目录↔前缀↔TS 契约，§3.5）与 `cargo build`/`cargo clippy`，以及前端 `tsc`/`vitest`，否则 CI 的 web-v2/desktop 作业会红。

**方案 B（保留 raw IPC + 完整登记）：**

1. gap 用例：台账保持 open/`blocks_release=false`/owner/close_when → 绿（evidence 追加不影响断言）。
2. README 正向：补 7 条后 `missing=∅` → 绿。
3. README 反向：7 条均在注册表，`phantom=∅`（不得多写）→ 绿。
4/5. 宿主/归档用例不受影响 → 绿。
6. `NATIVE_PLATFORM_COMMANDS` 加 7 个后集合相等（16 = 3 + 6 + 7）→ 绿。

---

## 8. 未决项与边界声明

- **未改代码、未 commit**：本次仅运行 `python3 ci/jobs/tests/test_ci.py OldUiRetirementTest`（只读）与源码阅读；报告写在仓库外的 `artifacts/agent-reports/`，不进入 `wt/prefill` git 工作区。
- **未跑 cargo / 前端构建**：`catalog_drift.rs`、`build.rs` codegen、`tsc`/`vitest` 的结论来自静态阅读与既有测试文本，实施时需实跑验证；本环境未执行 Rust 编译（任务限定离线门禁）。
- **待 owner 决策的点**：
  1. 错误码走路线 ①（扩展 `CoreError` 透传 `TRANSLATION_*`，保真但动共享契约）还是路线 ②（映射契约码 + 改 TS switch，改动小但丢原始码）；
  2. 锁定态是否允许翻译只读 action（决定是否改 `contracts/lock-policy.json`）；
  3. `translate-sheet.tsx` 当前未挂载，是否在本次一并迁移并重新挂载，还是仅迁移在线的设置面板；
  4. 若走方案 B，owner `G10` 的真实签字人/日期/债务期限需由 owner 填写，本报告不能代签。
- **事实更正**：任务背景中的 `translate_consent_state` 实际为 `translate_consent_status`；"1504 断言"实际反向断言在 `test_ci.py:1508-1509`（`:1504` 为注释）。
- 参考既有迁移报告线索：`translate-sheet.tsx:13` 注释提到 `artifacts/agent-reports/translate-direct-report.md`（本目录当前未见该文件，可能在他处或未随分支带入），不影响本裁决。
