# 08 · WxLike 目标架构（Phase 1 顶层设计）

> 基线：`origin/main @ 9fe3a6d`（0.4.3）。本文不是"理想架构欣赏"，而是**从已审计的 165 条原始问题里反推出来的收敛方案**：8 个根因（RC-1…RC-8，见 `06 §10`）各对应一条设计决策，每条决策都写明"现状哪里错、正确层级在哪、怎么验收"。
>
> 本文只做设计，不改代码。落地顺序见 `10-migration-roadmap.md`，去留决策见 `09-keep-rewrite-delete-merge.md`，工单底表见 `07-issue-register.md`。

---

## 0. 设计目标与不变量

### 0.1 三条产品级目标

| 目标 | 可验收含义 |
|---|---|
| **一个事实，一处定义** | 任何"能力是否存在、字段叫什么、错误码是什么、状态怎么显示"，在仓库里只有一个可执行真值；其余位置由生成或测试强制对齐，不靠人记。 |
| **失败必须可见** | 不存在"假成功 / 静默降级成 demo / 空列表掩盖错误"。做不到就是 `Unavailable`，并且 UI 上有理由、有出口。 |
| **换端不改语义** | 同一功能在桌面与 Android 上，状态语义、错误码、空态语义、重试语义一致；差异只在平台能力与视觉实现。 |

### 0.2 六条架构不变量（任何 PR 都不得违反）

1. **I-1 契约单一源**：action 名、参数 schema、错误码、能力状态、字段投影，只在 `contracts/` 定义一次；`core-contract.ts` / `dispatch.inc` / FFI / server 路由 / Android 模型都是**产物**，不是真值。
2. **I-2 页面不碰传输**：UI 层（页面/组件）不得直接 `invoke` / `CoreClient.call` / `fetch`；只能依赖 service/VM 接口。
3. **I-3 错误只有一种形状**：跨进程/跨端只有 `{code, message, retriable, details?, trace_id}`；禁止用 `null`、`false`、空数组表示失败。
4. **I-4 状态只有一种语义**：`Idle | Loading | Refreshing | Ready<T> | Empty | Failed<E> | Unavailable`；`Ready` 与 `Empty` 必须可区分，`Unavailable` 必须带原因。
5. **I-5 唯一性由存储保证**：任何"不能重复"的事实（消息、幂等键、账号 scope）必须有 DB 约束，应用层判重只做优化不做正确性。
6. **I-6 假数据不进程生产路径**：demo/fixture 只能在显式注入的 fake core 下存在；生产构建里静态不可达。

---

## 1. 总体分层

```
┌──────────────────────────────────────────────────────────────────────┐
│ L5 工程保障平面   gate / 契约漂移 / 行为契约 / 安全负向 / a11y / 发布证据 │
├──────────────────────────────────────────────────────────────────────┤
│ L4 呈现平面       桌面 win/**（pages→VM→service）    Android（Screen→VM→Repo）│
├──────────────────────────────────────────────────────────────────────┤
│ L3 契约平面       contracts/（action·schema·error·capability·projection）│
├──────────────────────────────────────────────────────────────────────┤
│ L2 宿主能力平面   Tauri IPC 中间件 / 窗口·文件·通知·凭据 / 本地库 / 事件总线 │
├──────────────────────────────────────────────────────────────────────┤
│ L1 服务权威平面   server/ + crates/（路由→域→存储；鉴权/幂等/事务/审计）    │
└──────────────────────────────────────────────────────────────────────┘
```

```mermaid
flowchart TB
  subgraph L4[呈现平面]
    D["桌面 win/**<br/>pages → VM → service"]
    A["Android<br/>Screen → VM → Repository"]
  end
  subgraph L3[契约平面 contracts/]
    C1["actions.yaml<br/>action 名+参数 schema"]
    C2["error-codes.json<br/>错误码+retriable+文案 key"]
    C3["capabilities.json<br/>能力矩阵（生成物+行为校验）"]
    C4["projections.json<br/>字段投影（会话/消息/联系人）"]
  end
  subgraph L2[宿主能力平面]
    I["IPC 中间件<br/>鉴权/沙箱/信封/panic 兜底"]
    W["窗口与平台能力<br/>WindowPort/PlatformPort"]
    S["本地库<br/>唯一约束+版本化迁移"]
    E["事件总线<br/>去重+游标+订阅生命周期"]
  end
  subgraph L1[服务权威平面]
    R["路由层<br/>actor 注入"]
    DM["领域层<br/>鉴权/幂等/事务"]
    P["持久层<br/>约束+迁移+审计"]
  end
  D --> C1
  A --> C1
  C1 --> I
  C1 --> R
  I --> W
  I --> S
  I --> E
  R --> DM --> P
  DM -. 同一契约 .-> C3
  C2 -. 生成 .-> D
  C2 -. 生成 .-> A
  C4 -. 生成 .-> D
  C4 -. 生成 .-> A
```

**关键点（与现状的差别）**：契约平面现在处于"文档存在但不参与运行时"的状态（`06 RC-3`：`contracts/` 有 8 个域 `contract.json` + 4 个 `actions.yaml`，但 `catalog_drift.rs` 不引用它，桌面 `ACTIONS` 与 Rust 路由也不由它生成）。目标架构把它抬成**唯一的编译输入**。

---

## 2. L3 契约平面：单一源与四方对齐（根治 RC-3）

### 2.1 契约源内容

| 文件 | 定义什么 | 生成什么 | 谁校验 |
|---|---|---|---|
| `contracts/actions.yaml` | action 名、入参 schema、出参 schema、幂等语义（`none/client_key/server_key`）、锁级别、所需平台能力 | 桌面 `ACTIONS` 常量与 `ActionId` 联合类型；Rust `dispatch` 臂注册表（含 handler 名）；服务端路由清单；Android `CoreAction` 常量 | 四方漂移测试 + 未注册臂编译失败 |
| `contracts/error-codes.json` | 错误码、`retriable`、用户文案 key、HTTP 映射、是否可重试 | TS `ServiceError` 联合类型；Rust `BridgeError` 变体（禁 `From<String>`）；Kotlin `CoreFailure` 密封类；服务端 `ApiError` 枚举 | 生成物 + 禁裸字符串测试 |
| `contracts/capabilities.json` | 每个 action 的实现状态（`implemented` / `partial` / `unavailable`）+ 阻塞原因 key | 桌面能力门控；Android 设置页能力表；`docs/win-action-matrix.md` | **运行时探针**（见 2.3） |
| `contracts/projections.json` | 跨端共享数据结构（`Conversation`、`Message`、`Contact`…）的字段与"缺失语义" | TS 类型、Rust FFI 结构、Kotlin 模型 | 字段快照测试 |

### 2.2 四方对齐测试（替代现在的单向静态对账）

现状 `catalog_drift.rs` 只做"路由臂 ↔ 登记表"的**名单对账**（`02 R-12`：`IMPLEMENTED_ACTIONS` 428 条里 `mini.host.*`、秘密聊天登记为 IMPL 但运行时 `NotImpl`）。目标：

```
actions.yaml ──生成──> 桌面 ACTIONS ──字面量扫描──> 页面/VM 实际调用
     │                      │
     ├──生成──> Rust 臂 ────┤  ① 名单一致（已有）
     │                      │  ② 字面量合法（新增：TS 侧 ActionId 联合类型 + 禁裸字符串）
     ├──生成──> FFI 类型 ───┤  ③ 字段投影一致（新增：快照）
     └──生成──> server 路由 ─┘  ④ 行为一致（新增：见 2.3）
```

验收：删除某个 action 的 handler 而不改 `actions.yaml` → CI 红；在页面写裸字符串 action → TS 编译失败；`actions.yaml` 标 `implemented` 但运行时返回 `Unavailable` → CI 红（行为契约）。

### 2.3 能力真值 = 运行时探针，不是登记表

```rust
// 目标：能力回执由 handler 的真实行为产生，禁止手写 IMPLEMENTED 名单
pub struct CapabilityProbe { action: &'static str, status: CapabilityStatus, reason: Option<Reason> }

// 生成一个 core.capabilities action：返回 { action -> {status, reason} }
// 单测里对每个 action 用最小合法入参调用一次，断言：
//   status==Implemented  =>  不返回 BridgeError::NotImpl
//   status==Unavailable  =>  必须返回可读 reason（不得为空/不得泄露内部路径）
```

这条直接杀掉"桩当能力"（`02 R-12`、`04 A-07`、`03 §7` 的"本地 JSON 冒充目录"）。

### 2.4 字段投影：不做"各自裁剪"

现状 `ConversationRow` 只有 6 字段，Android 用"群聊·N人/单聊/发送队列 N 条"合成预览、`time=""`（`04 A-14`），而桌面投影更丰富 → 同一条会话两个端显示不同真相。目标：`projections.json` 定义 `Conversation` 的**必需字段**与**缺失语义**（`last_message: null 表示真的没有消息`，`unread: -1 表示未知 → UI 显示"未知"而不是 0`，见 `04 A-13`）。任何端缺字段必须在生成时显式声明 `partial`，由 UI 渲染"不支持"而非编造。

---

## 3. L4 呈现平面：统一状态模型（根治 RC-1 / RC-2 的呈现面）

### 3.1 跨端状态语义（唯一真值）

| 状态 | 语义 | 桌面渲染 | Android 渲染 |
|---|---|---|---|
| `Idle` | 尚未请求 | 不渲染内容区 | 不渲染 |
| `Loading` | 首屏无缓存 | 骨架屏 | 骨架/进度 |
| `Refreshing` | 有缓存，后台刷新 | 内容 + 顶部细进度条，**不清空** | 内容 + 下拉指示 |
| `Ready<T>` | 有数据 | 内容 | 内容 |
| `Empty` | 请求成功且确实为空 | 空态（图标+文案+主操作） | 同语义 |
| `Failed<E>` | 请求失败且无可用缓存 | 错误态（人话+重试） | 同语义 |
| `FailedWithStale<E>` | 刷新失败但有旧数据 | 旧数据 + toast/横幅"刷新失败，重试" | 同语义 |
| `Unavailable<R>` | 能力未实现/无权限 | 禁用态 + 真实原因 | 同语义 |

> 现状缺口：桌面只有 `EmptyState`（`win/ui.tsx:299-308`），无 `AsyncState`；Android 44 页里只有 `ChatsPage` 有完整状态机（`04 A-03`）；`ChatsPage` 修复后仍有 `FailedWithStale` 缺口（`04 A-21`：刷新失败在已有列表时被丢弃）。**这 8 个状态就是 `FailedWithStale` 存在的理由。**

### 3.2 两条硬规则

**规则 1：空态 ≠ 错误态 ≠ 未实现。**
- 成功但 0 条 → `Empty`，给"去通讯录/发起会话"这类**真实出口**。
- 请求失败 → `Failed`，给人话原因 + 重试。
- 能力没有 → `Unavailable`，给"为什么没有"（来自 `capabilities.json` 的 reason key）。
- 禁止：`items == null → demo`（`04 A-05`/`A-28`）、`catch {}`（`Q-05`）、`if (err) {}` 空块。

**规则 2：有缓存时刷新失败不得清空。**
这条同时是桌面 `D-07`（切 Tab 重挂重拉）与 Android `A-21` 的根因解。实现上就是 `Refreshing` 与 `FailedWithStale` 两个状态，禁止把"刷新"复用成"首载"。

### 3.3 分层与依赖方向（两端同构）

```
桌面：page(tsx) → view-model hook → service domain → core client → IPC
       ↑ 禁止 page 直接 import core-client / bridge / singleton
Android：Screen(Compose) → ViewModel(StateFlow<UiState<T>>) → Repository → Core(FFI)
       ↑ 禁止 Screen 直接调 Repository；禁止 remember 持有业务状态
```

现状对照：桌面 `app-service.ts` 1765 行 + `WinBridgeApi` 追加类双轨，10+ 处页面绕过 Provider（`01 D-01`）；6 个域用本地 `*-api.ts` 裸 `getWinCoreClient().call`（`01 D-02`）。Android v2 零 ViewModel、零 `rememberSaveable`，44 页里仅 3 个文件接真 repo（`04 A-01/A-02`）。

### 3.4 页面生命周期契约（根治 RC-7）

| 时机 | 必须做 | 禁止做 |
|---|---|---|
| 首次挂载 | 有缓存 → 立即渲染 + 后台 `reload`；无缓存 → `Loading` + 一次性请求 | 无条件清空 store 再拉 |
| 切会话/切 Tab | 请求带 `generation`/`convId` guard，过期回包丢弃 | 用全局 loading 覆盖整页 |
| 卸载 | 取消在途请求、解绑订阅、清定时器 | 销毁全局 store；把草稿写进 DOM（`01 D-08` 的 `cancelled=false` 永不置位串稿竞态） |
| 事件订阅 | 每类事件**唯一** controller，注册幂等、自动解绑 | 多组件各自 `listen` 同一事件（`01 D-10` 的 `mac:menu` 双订阅） |
| 冷启动 | `auth.phase === loading` 时只渲染 BootScreen；`restore` 只在 bootstrap 调一次 | 登录页再调一次 `restore`（`01 D-06`） |

---

## 4. 错误模型（根治 RC-2）

### 4.1 唯一信封

```json
{ "code": "AUTH_TOKEN_EXPIRED", "message": "登录已过期，请重新登录",
  "retriable": false, "details": {"field": "phone"}, "trace_id": "01H..." }
```

| 层 | 允许的错误来源 | 禁止 |
|---|---|---|
| 服务端 | `ApiError` 枚举 → HTTP status + 信封 | 裸字符串、把内部路径/堆栈塞 message |
| Rust IPC | `BridgeError` 显式变体 → 信封 | `From<String>` 启发式分类（`02 R-13`）、把 IO 错误映射成 `NotImpl`（`platform.inc:871-883` 现状） |
| 桌面 | `ServiceError`（生成自 `error-codes.json`） | 返回 `null`/`false` 表示失败（`platform.ts:80-82`） |
| Android | `CoreFailure` 密封类（生成） | `runCatching{}.getOrNull()` 吞错（`04 A-04/A-10`） |

### 4.2 错误码分层（命名规则）

`DOMAIN_REASON`，全大写下划线，`DOMAIN ∈ {AUTH, VALIDATION, PERMISSION, NOT_FOUND, CONFLICT, RATE_LIMIT, NETWORK, UNAVAILABLE, INTERNAL}`。
`retriable` 由契约定义，不由调用方猜。UI 只做两件事：按 `code` 取文案 key、按 `retriable` 决定是否给重试按钮。

### 4.3 纪律（写进 lint / 评审清单）

- `catch` 必须三选一：落 UI 错误态、落结构化日志（redact 后）、显式降级并注释原因。空 catch 一律红。
- 日志分级 + PII redact：手机号、token、`secrets.tsv` 内容、文件绝对路径不得进 info 级。
- IPC handler 里禁止 `unwrap`：现状生产代码 0 处（`02 §4` 已核实，25 处全在 `#[cfg(test)]`）——这条要**保持**，并用 clippy lint 锁死。

---

## 5. L2 宿主能力平面

### 5.1 IPC 中间件（补 capability 管不到的地方）

现状：`capabilities/default.json` 只管 Tauri 内置命令，自定义 `#[tauri::command]` 不受其约束 → `platform.file.read_chunk` 可读任意路径（`R-04`，已复核 `platform.inc:865-890`）；`win_control` 是绕过锁策略与统一信封的第二命令面（`R-05`）。

目标：**所有 IPC 命令走同一中间件**：

```rust
fn dispatch(cmd: Command, args: Args, state: &State) -> CoreReply {
    // 1. 锁策略（lock-policy 已在 build.rs 编译期生成，扩展覆盖 win_control）
    // 2. 参数校验（schema 来自 contracts/actions.yaml 生成）
    // 3. 能力门控（capabilities.json）
    // 4. 执行 + catch_unwind 兜底（panic → INTERNAL，不崩 app）
    // 5. 统一信封 + trace_id
}
```

文件类命令必须走**句柄令牌**：`file.open(path) -> handle`（只允许用户通过系统对话框选择的路径或 app data 目录），后续 `read_chunk(handle, offset, len)` 只认句柄，不认路径。

### 5.2 存储：唯一约束 + 版本化迁移（根治 RC-5 的存储面）

现状（我已复核）：`local_messages` 主键 `(conv_id, seq, msg_id)`，`(conv_id,msg_id)` 只有非唯一索引，注释自认"去重在 append 内做"（`store.rs:90-95`）→ 跨进程/空 `msg_id`/异 seq 仍可重复；且 `user_version` 只做过 0→1 一次迁移，备份要求 schema 完全相等（`02 R-17`）。

目标：

```sql
-- v2 迁移（示例）
CREATE UNIQUE INDEX IF NOT EXISTS ux_local_messages_conv_msg
  ON local_messages(conv_id, msg_id) WHERE msg_id <> '';
-- 迁移前置：先跑一次去重归并（保留最早 seq，其余标记 dup_of），再建唯一索引
PRAGMA user_version = 2;
```

迁移框架规则：`migrations/NNN_*.sql` 只增不改、每步幂等、启动时按 `user_version` 顺序执行、失败回滚并保留备份；**备份兼容不要求 schema 相等**，改为"读取时按列名映射 + 缺失列取默认"。

### 5.3 幂等：键跨通道唯一，歧义先查后发

现状：HTTP 失败 `Ok(None)` 无条件回退 QUIC，两通道幂等键不互通（`R-03`），存在双发窗口。

目标：一个 `send` 只有一个幂等键，先落在本地 outbox（`(conv_id, idem_key)` 唯一），HTTP/QUIC 都从 outbox 取同一键；通道失败先按键查服务端是否已收，再决定重发。outbox 泵有退避、上限、可观测计数。

### 5.4 事件总线

- 事件契约（`type`、`aggregate_id`、`seq`、`payload` schema 版本）进 `contracts/`。
- 发射侧去重键 `(type, aggregate_id, msg_id/seq)`；订阅侧唯一 controller。
- 现状孤儿事件 `call://rtc`（三个发射点零订阅，`02 R-15`）→ 要么接 UI，要么删除。

### 5.5 窗口生命周期

现状 `restore` 无显示器交集校验、越界不回中、无 DPI 监听（`R-06`），`visible(false)` 后前端加载失败则永久隐藏无 Rust 兜底（`R-08`）。

目标：窗口状态机由 Rust 单一持有，规则：
1. 尺寸只有两档（auth 440×620 / main 1180×760，0.4.3 已实现），但**主窗尺寸可被用户改并记忆**；
2. `restore` 必须与当前显示器 `available_geometry` 求交，越界回中；DPI 变化监听并重算；
3. 启动 `visible(false)` + 前端 ready 信号 + **超时兜底 show**（比如 3s 强制 show 并记录错误）；
4. `win_control` 并入 `platform.window.*`，共用锁与信封。

---

## 6. L1 服务权威平面

### 6.1 分层与鉴权

现状正面事实：会话/消息主链路确实调用 `authorize_conv`（`server/src/history/handlers.rs:191`），actor 只信 session 表（`mount_common.rs:13-21`），未发现可直接利用的 IDOR P0（`03 §4`）。保留这套。

目标：
- 每个 mount 强制 `actor_of()`；禁止从 body/query 读 `user_id`（静态扫描规则）。
- 资源级守卫统一为 `authorize(user, resource, action)` 三个原语：`may_read_conv` / `may_write_conv` / `may_admin_group`；新路由必须声明守卫，未声明编译失败或测试红。
- 弱口修正：匿名 `GET /api/profile/{id}` 收敛为"仅返回公开字段"或要求登录（`03 S-01`）。

### 6.2 幂等与事务（P0 面）

现状：钱包/红包幂等行在业务事务**之后**落库（我已复核 `domain/wallet.rs:243-248` 与 `267-287` 是两个 `with_tx`），崩溃窗口与并发双请求可双扣款（`S-05/S-06`）；建群幂等表裸 `key` 无 user 维度，跨用户可重放（`S-04/S-17`）。

目标（统一模式）：

```
BEGIN
  INSERT INTO idem(user_id, key, request_hash, state='in_progress')
    ON CONFLICT (user_id, key) DO NOTHING        -- 抢锁
  -- 若冲突：读已有行，比较 request_hash，不一致 → CONFLICT；一致 → 返回已存 response（或等待 in_progress 完成）
  <业务写：扣款/建群/发消息>
  UPDATE idem SET response=..., state='done'
COMMIT
```

约束：`idem` 主键 `(user_id, key)`、`request_hash` 列、TTL 清理任务；`in_progress` 行有租约超时，避免死锁。

### 6.3 seq 与一致性

现状两套 seq（会话内 seq 与全局 rowid），空信箱回退把全局 rowid 当会话 seq（`S-07`），发送响应不带 seq（`S-02`）。

目标：**一个会话只有一个 seq 计数器，由 DB 在事务内递增**（`UPDATE conversations SET next_seq = next_seq + 1 RETURNING next_seq`），发送响应必须带 `seq`；归档与信箱镜像在同一事务内（`S-03` 现在失败只 `eprintln`）。

### 6.4 可观测性

结构化日志（JSON）+ 请求 `trace_id`（贯穿 IPC → 服务端）+ 关键业务计数（发送成功/失败、幂等命中、重连、越权拒绝）+ 审计日志（管理操作：踢人、改群设置、删消息）。

### 6.5 API 版本化

现状路由无版本前缀。目标：新契约走 `/api/v1/*`，旧路径保留别名一个版本周期；破坏性字段变更必须新增字段而非改语义（`unread: -1` 这种"魔数语义"一律改为可选字段 + 显式缺失）。

---

## 7. 平台适配层

| 平台 | 现状 | 目标 |
|---|---|---|
| macOS | `win/macos/*`（context-menu/integration/host/MacSheet） | 迁入 `platform/macos/`，实现 `PlatformPort`；菜单事件唯一订阅 |
| Windows | **没有 `windows/` 目录**，平台差异散落 14 个文件（`01 D-24`） | 新增 `platform/windows/`，能力不支持的显式返回 `UNSUPPORTED` |
| Web | `platform.ts` 的 `isHost=false` 分支 | `platform/web/`，只读降级 |
| Android | v2 无主题抽象、无 `configChanges`、无暗色（`A-16`） | Material3 主题 + `WxColor` 语义 token；`configChanges` 或 `rememberSaveable` 二选一明确 |

`PlatformPort` 接口（复用 `src/shell/platform/port.ts` 已有形状，补 `menu` / `dragDrop` / `window`）：

```ts
interface PlatformPort {
  readonly kind: "macos" | "windows" | "web";
  window: { resize, show, restore, zoom, pin, state, onStateChange };
  menu: { onAction(cb): Unsubscribe };
  files: { pick, save, readChunk(handle), dropZone };
  notifications: { show, permission };
  autostart: { get, set };
  secrets: { get, set, delete };
}
```

---

## 8. 测试策略（根治 RC-8）

```
        ┌ 行为契约（假成功/桩副作用/错误信封）   ← 新增，最高价值
        ├ 跨端契约快照（projections/error-codes/actions）
        ├ 安全负向（越权/路径穿越/CSP/凭据）
        ├ 竞态与幂等（并发发送/切会话/登出）
   ┌────┴ 集成/E2E（关键用户路径，跨端）
   ├ 模块单测（VM/域/store/守卫）
   └ 静态（类型/lint/契约漂移/a11y 扫描/死代码）
```

硬性要求：
1. **每个 P0/P1 问题必须带一条回归测试**（先红后绿），否则不许合并。
2. **行为契约测试**推广 `bridge_no_fake_success.rs` 的模式：`capabilities=implemented` 的 action 必须真的不返回 `NotImpl`。
3. **Android 必须进 CI**（现状 `mobile-android` 不在 `gate.needs`，等于零门禁），至少 `assembleDebug` + `testDebugUnitTest` + lint。
4. **跨端一致性测试**：同一 action 在桌面与 Android 的字段投影快照必须来自同一 `projections.json` 生成物。

---

## 9. 版本与发布策略

| 项 | 现状 | 目标 |
|---|---|---|
| 版本真值 | 六源手改（仅 5 个有 CI 检查，漏 `ui/src-tauri/Cargo.toml:3` 与 `Cargo.lock:9121`） | 单一 `version.json` → 生成六处；CI 校验生成物未被手改 |
| 触发模型 | 只有 `pull_request` / `workflow_dispatch` / `workflow_call`；**无 push/tag/schedule** | main push 跑 full tier；tag 触发 release；nightly 跑 heavy（性能/容量） |
| 必检集 | `gate.needs` 23 项，`mobile-android`/`mobile-ios`/`ingest-image` 不在内 | 客户端构建进 gate；`ingest-image` 要么进 gate 要么删 |
| 签名 | Windows Authenticode / macOS Developer ID+公证**均未接**（脚本零 workflow 引用） | 有证书：签名+公证+`spctl`/`signtool verify` 断言；无证书：**显式产出 `-unsigned` 命名 + 证据文件标注**，禁止静默当成功 |
| 证据链 | 人工整理 `evidence/*` | CI 自动产出 `SHA256SUMS` + run id + artifact 清单，随 release 上传 |
| 容量取消 | 取消 → gate 红 → 人工 rerun（0.4.3 出现 3 次） | 区分 `cancelled_by_capacity` 与真失败；自动单次重试 + 告警；matrix 瘦身 |

---

## 10. 与现状的差异总表

| 维度 | 现状（9fe3a6d） | 目标 | 主要根因 |
|---|---|---|---|
| 契约真值 | `contracts/` 存在但不参与运行时；桌面/Rust/FFI/server 各自维护 | 生成式单一源 + 四方漂移 + 行为校验 | RC-3 |
| 状态模型 | 桌面只有 `EmptyState`；Android 44 页仅 1 页完整 | 8 状态语义统一，`AsyncView` / `UiState<T>` | RC-1 |
| 错误 | `From<String>` 启发式、`null` 当失败、空 catch | 统一信封 + 生成枚举 + 纪律 lint | RC-2 |
| service 层 | `app-service.ts` 1765 行 + 追加类双轨 + 9 文件裸 client | 域化 service，页面只依赖 VM | RC-4 |
| 本地存储 | 应用层判重、非唯一索引、无版本化迁移 | DB 唯一约束 + 迁移框架 | RC-5 |
| 安全 | 任意路径读、`win_control` 绕锁、明文 `secrets.tsv` | IPC 中间件 + 句柄令牌 + 钥匙串 | RC-6 |
| 事件/生命周期 | `mac:menu` 双订阅、81 useEffect/50 清理、孤儿事件 | 唯一 controller + 队列/取消 | RC-7 |
| 门禁 | 静态名单对账；Android 零 CI；签名未接 | 行为契约 + 客户端进 gate + 签名证据 | RC-8 |

---

## 11. 架构验收标准（Phase 2 结束时必须能证明）

1. `actions.yaml` 改一个 action 名 → 桌面、Rust、FFI、server、Android 五处**编译失败**，改完生成器后全部自动对齐。
2. 任意页面写裸 action 字符串 → TS 编译失败；任意页面 `import` 传输层 → lint 红。
3. `capabilities=implemented` 的 action 全部通过运行时探针；不存在"登记 IMPL 但返回 NotImpl"。
4. 删除 demo/fixture 目录后，生产构建仍能通过（证明生产路径不依赖假数据）。
5. 并发发送同一幂等键 100 次（跨 HTTP/QUIC/两进程）→ 服务端与本地库均只有一条。
6. 断网后刷新列表 → 已有数据不清空，出现"刷新失败"横幅与重试；空数据 → 空态而非白屏。
7. 登出 → 停泵、断连、按账号清库清内存、导航回登录，全程无残留 token。
8. `gate` 覆盖 Android 构建与单测；一次全绿能证明的内容被写进 `docs/architecture/ci-coverage.md`。
9. 无证书环境产出的安装包文件名与证据文件都显式标注 `unsigned`。
10. `docs/architecture/` 的图与代码一致：CI 里有脚本校验 mermaid 中的模块列表与目录结构。

---

## 附：证据索引

本文引用的关键事实，出处如下（详细 `file:line` 见各域报告）：

| 事实 | 出处 |
|---|---|
| `platform.file.read_chunk` 任意路径读 | `02 R-04`；`ui/src-tauri/src/core_bridge/platform.inc:865-890`（主控已复核） |
| `local_messages` 无唯一约束 | `02 R-01`；`ui/src-tauri/src/store.rs:90-95`（主控已复核） |
| 资金幂等在业务事务后落库 | `03 S-05/S-06`；`crates/platform/src/domain/wallet.rs:243-248,267-287`（主控已复核） |
| `mobile-android` 不在 gate | `05 C-01`；`ci/jobs/generated/ci.yml`（主控已复核：gate.needs 23 / jobs 27） |
| 触发只有 PR/dispatch/call | `05 C-02`（主控已复核：`on: [pull_request, workflow_dispatch, workflow_call]`） |
| 公众号路由其实存在 | `03 §6`；`crates/features/content/src/http.rs:93-104`（主控已复核，旧结论作废） |
| 桌面 only-EmptyState、Android 仅 1 页完整 | `01 D-20`、`04 A-03` |
| `IMPLEMENTED_ACTIONS` 428 条名实不符 | `02 R-12` |
| Android v2 从未进 main | `04 勘误`；`wxlike-audit` HEAD `7e0ec8f` 全部未跟踪 |
