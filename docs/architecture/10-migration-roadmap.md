# 10 · 分阶段重构路线（PR 序列 / 依赖 / 验收 / 回滚 / 风险）

> 原则：**先立地基，再换零件。** 契约与错误模型是一切的地基（否则每拆一个模块都在制造新的双真值）；状态层与 service 层次之；存储约束与安全边界必须在"双轨收敛"之前完成，否则收敛过程会把双写问题放大。
>
> 排期依赖顺序来自 `06 §10` 的根因依赖：**RC-3 → RC-1/RC-2 → RC-5 → RC-6 → RC-7 → RC-4 → RC-8**。

---

## 0. 不可违反的工程约束

| 约束 | 来源 | 对路线的影响 |
|---|---|---|
| 禁止 admin bypass；分支保护 `{enforce_admins:true, strict:true, contexts:["gate"]}` | 用户明确要求 + 仓库设置 | 每个 PR 必须 gate 一次绿；strict 要求先 rebase 到最新 main |
| `.github/workflows/**` 推送被拒（token 无 `workflow` scope） | 已多次验证 | **所有 CI 改动进入"阻塞轨道"**，见 §7 |
| main 无 push/tag 触发，full gate 靠 `workflow_dispatch` | `05 C-02`（主控复核） | 合并后必须手动 dispatch full gate 并留证据 |
| 不得触碰用户 16 项 Android WIP（2 modified + 14 untracked） | 用户明确要求 | Android 相关 PR 只能"平移"用户文件，不得改写其内容语义 |
| 质量闸门：净增 +55 容差、硬线 800 行、函数 >60 行 0 个 | 仓库脚本 | 拆 service 时注意"拆文件≠过关"，每步都要有结构变化 |
| 本机无 clippy / 无 libwebkit2gtk / 无签名工具 | 环境事实 | 这些校验只能在 CI 做，PR 描述里必须给 CI run id |

---

## 1. 阶段总览

```mermaid
flowchart LR
  S0["S0 准备<br/>文档入库+契约骨架"] --> S1["S1 契约与错误地基<br/>RC-3 / RC-2"]
  S1 --> S2["S2 桌面状态与 service<br/>RC-1 / RC-4(桌面)"]
  S1 --> S3["S3 Rust 存储与安全<br/>RC-5(存储) / RC-6"]
  S1 --> S4["S4 服务端一致性<br/>RC-5 / S-04..07"]
  S3 --> S5["S5 Android 入库与收敛<br/>A 类 + RC-1(移动)"]
  S2 --> S6["S6 双轨收敛<br/>RC-4"]
  S4 --> S6
  S5 --> S6
  S6 --> S7["S7 门禁与发布<br/>RC-8（阻塞轨道）"]
  S7 --> S8["S8 能力补齐<br/>（阻塞轨道）"]
```

| 阶段 | 主题 | PR 数 | 是否被外部阻塞 | 结束标志 |
|---|---|---|---|---|
| S0 | 准备 | 1 | 否 | `docs/architecture/` 入库 |
| S1 | 契约与错误地基 | 5 | 否 | 生成式契约生效，四方漂移测试绿 |
| S2 | 桌面状态与 service | 6 | 否 | 页面零裸调用，8 状态统一 |
| S3 | Rust 存储与安全 | 5 | 否 | DB 约束 + 句柄令牌 + 能力探针 |
| S4 | 服务端一致性 | 4 | 否 | 资金幂等零窗口，seq 单源 |
| S5 | Android 入库与收敛 | 5 | 部分（需用户 WIP 平移授权） | v2 入库且 44 页统一状态模型 |
| S6 | 双轨收敛 | 3 | 否 | 单 service / 单命令面 / 单 Android UI |
| S7 | 门禁与发布 | 5 | **是（workflow scope）** | 客户端进 gate、签名显式 |
| S8 | 能力补齐 | 4 | **是（证书/真机/发布源）** | 缺口功能可用或显式 Unavailable |

**合计约 38 个 PR。** 每个 PR 都要求：一个目的、一条回归测试（P0/P1 必带）、一次 gate 绿、一段回滚说明。

---

## 2. S0 准备（1 PR）

### PR S0-1 `docs(architecture): 架构审计与目标设计入库`

- **范围**：本轮 7 份文档 + ADR 入 `docs/architecture/`；不动代码。
- **依赖**：无。
- **验收**：`git diff --stat` 只含 `docs/**`；gate 绿（docs-only 走轻档）。
- **回滚**：revert 单提交，零风险。
- **风险**：docs-only PR 在 PR tier 会跳过大部分 job（`05 C-10` 已指出 218 个 CI 测试都没跑）——接受，但合并后手动 dispatch full gate 一次。

---

## 3. S1 契约与错误地基（5 PR，最高优先）

> 这一阶段**不改变任何用户可见行为**，只把"真值"从人脑搬到文件。所有 PR 都必须能证明"行为等价"。

### PR S1-1 `feat(contracts): actions.yaml 成为唯一 action 源（TS 侧）`

- **改动**：新建 `contracts/actions.yaml`（从现有 `core-contract.ts` ACTIONS + `dispatch.inc` 臂 + `support_state.inc` 三方 diff 生成初稿）；新增 `scripts/gen-contract.mjs`；生成 `apps/desktop-web/src/win/contract/actions.gen.ts`；`core-contract.ts` 改为 re-export。
- **关键动作**：先把三方差异导出成清单（幽灵 action / 断头 action），**逐条裁决**（保留/删除/标 unavailable），裁决结果进 PR 描述。
- **依赖**：S0-1。
- **验收**：① 生成物与旧 `ACTIONS` 集合差异 = 裁决清单，无意外增减；② 现有前端测试全绿；③ `ActionId` 收紧为联合类型后 `tsc --noEmit` 通过（若报错，说明存在裸字符串，逐条修）。
- **回滚**：`core-contract.ts` 恢复手写常量，删生成物；无运行时影响。
- **风险**：收紧 `ActionId` 会暴露大量裸字符串（`01 D-03`）→ 单独提交"机械化替换"，不要和数据层改动混在一个 PR。

### PR S1-2 `feat(contracts): Rust 臂表由 actions.yaml 生成（等价性测试）`

- **改动**：`dispatch.inc` 的臂表改由 build.rs 生成（保留 handler 函数不动）；新增 `tests/action_parity.rs` 断言"生成臂集合 == actions.yaml 声明集合"。
- **依赖**：S1-1。
- **验收**：`cargo test --lib` 通过；`catalog_drift` 与新的 parity 测试同时绿；对 `implemented` 全量 action 跑一次最小入参冒烟（可用 fake state）。
- **回滚**：恢复手写 `dispatch.inc`（生成物与手写版并存一个 PR 周期，用 feature 开关选择）。
- **风险**：`dispatch.inc` 有 133 臂 + 6 个子路由，生成器必须支持"前缀分发"，否则会破坏现有路由语义。**先做只读生成 + diff 对比，确认零差异后再切换。**

### PR S1-3 `feat(contracts): error-codes.json 与四端错误枚举`

- **改动**：抽 `error-codes.json`（code / retriable / 文案 key / HTTP 映射）；生成 TS `ServiceError` 联合类型、Rust `BridgeError` 显式变体、Kotlin `CoreFailure`、服务端 `ApiError`。
- **重点**：Rust 删除 `From<String>` 启发式分类（`02 R-13`）；把 `platform.inc` 里"IO 错误 → `NotImpl`"这类错配改成正确变体。
- **依赖**：S1-1。
- **验收**：① 四端编译通过；② 新增 `error-envelope.test` 断言所有错误序列化后都是 `{code,message,retriable,details?,trace_id}`；③ 前端不再有 `catch {}`（`rg` 计数 = 0，白名单显式列出）。
- **回滚**：错误码映射表可回退到旧字符串映射（保留一个 `legacy_map` 函数）。
- **风险**：错误码改变会影响 UI 文案分支 → 先做"新旧码并存映射"，再切 UI。

### PR S1-4 `feat(contracts): capabilities.json + 运行时能力探针`

- **改动**：删 `support_state.inc` 的 `IMPLEMENTED_ACTIONS` 手写表（428 条），改为 `capability_probe.rs`：对每个 action 跑最小合法入参，产出 `{action: {status, reason}}` 快照；`core.capabilities` 返回该快照。
- **依赖**：S1-2。
- **验收**：① 探针快照与人工裁决表一致（差异必须逐条解释）；② `bridge_no_fake_success.rs` 扩展到全部 `implemented`；③ 不存在"标 implemented 但返回 NotImpl"（`02 R-12` 的 `mini.host.*`、秘密聊天会在这里暴露）。
- **回滚**：恢复手写表（保留文件一个周期）。
- **风险**：探针需要可构造的 fake state；某些 action 有副作用（发送消息、扣款）→ 探针必须用 dry-run/隔离库，**绝不能打真服务端**。

### PR S1-5 `chore(ci): 四方契约漂移测试 + 裸 action lint`

- **改动**：`tests/contract_drift.rs`（ACTIONS ↔ 生成臂 ↔ FFI ↔ server 路由）；前端 `no-restricted-imports` 规则（页面禁 import `core-client`/`bridge`/`singleton`）；`rg` 裸 action 字面量检查。
- **依赖**：S1-1…S1-4。
- **验收**：故意改坏一处（改 action 名不改 yaml）→ CI 红；页面 import 传输层 → lint 红。
- **回滚**：规则降级为 warn。
- **风险**：一次性全量收紧会让现存量报警淹没真实问题 → **分两步**：先 warn 出清单，再按域清零，最后改 error。

---

## 4. S2 桌面状态与 service（6 PR）

### PR S2-1 `feat(win/ui): AsyncView / ErrorBoundary / Modal / Menu / Toast`
- 建立 8 状态渲染组件（`08 §3.1`），`EmptyState` 保留为 `AsyncView` 的默认空态。
- 验收：组件测试覆盖 loading/refreshing/empty/failed/failedWithStale/unavailable 六态 + 焦点陷阱 + Esc；a11y 断言 role/label。
- 回滚：纯新增，零风险。

### PR S2-2 `refactor(win/service): app-service 拆域 + WinBridgeApi 合并`
- 1765 行拆成 `domains/*`；`WinBridgeApi` 方法并入对应域；`service/index.ts` 成为唯一 barrel（不导出 raw client）。
- 验收：`app-service.ts` ≤ 200 行且只做组合；现有 20 个 `*.test.*` 全绿；新增"页面不得 import singleton"的临时 eslint warn 清单（记录当前 10+ 处）。
- 回滚：保留 `legacy-app-service.ts` 一个周期，通过 index 切换。
- 风险：这是本阶段最大的一步。**按域拆成 4 个提交（auth/conversation/message/contact → group/settings → platform/storage → favorite/moment/discover/search/media），每个提交独立可回滚。**

### PR S2-3 `refactor(win/pages): 页面接 VM（第一批：chat / conversation-list / contacts）`
- 验收：这三页零裸 `call`；切会话不串稿（D-08 回归用例）；切 Tab 不重复首屏请求（D-07 用例）。
- 回滚：单页回退旧实现（保留旧组件一个周期）。

### PR S2-4 `refactor(win/pages): 页面接 VM（第二批：settings / favorites / moments / discover / search / media）`
- 顺带修 `settings` 重复请求与"关闭硬跳 `/chats`"（`01 D-15`）、收藏页假红点（`D-14`）。
- 验收：每页均有三态测试；`rg "createWinBridgeApi"` 在 `pages/**` 计数 = 0。

### PR S2-5 `refactor(win/platform): PlatformPort + macos 迁入 + windows adapter`
- `mac:menu` 单订阅；右键菜单行 id 改数据属性（`D-09`）；windows adapter 不支持项返回 `UNSUPPORTED`。
- 验收：菜单事件订阅计数 = 1（测试用 spy）；右键真实会话跳转正确 id。

### PR S2-6 `chore(win): demo/fixture 迁出生产路径 + 删 DOM 草稿桥`
- `data.ts`/`fixtures.ts` → `win/demo/`；删 `conversation-draft.ts`；加 eslint 规则禁 `pages/**` import `demo/**`。
- 验收：生产构建产物中不含 demo 字符串（构建后 grep）；草稿跨会话用例绿。

---

## 5. S3 Rust 存储与安全（5 PR）

### PR S3-1 `feat(store): 版本化迁移框架 + local_messages 唯一索引`
- 先做**去重归并**（保留最早 seq，重复行写 `dup_of` 并标记隐藏），再建 `UNIQUE INDEX ... WHERE msg_id <> ''`；`user_version` 2。
- 验收：构造含重复行的老库 → 迁移后只剩一条且可见；并发 append 同 `msg_id` 只有一个成功（测试用两连接）。
- 回滚：迁移前自动备份；提供 `down` 脚本（删索引、恢复 dup 行可见）。
- 风险：用户老库可能已有重复行 → **必须先归并再建索引**，顺序不能反。

### PR S3-2 `feat(platform): 文件读改句柄令牌`
- `file.open(path) -> handle`（路径白名单：系统对话框选择 / app data / 用户显式授权目录），`read_chunk(handle, offset, len)`。
- 验收：`read_chunk("/etc/passwd")` 类测试必须失败；前端所有调用点改句柄。
- 回滚：保留旧命令但默认 deny（feature flag）。

### PR S3-3 `refactor(win): win_control 并入 platform.window.*`
- 统一锁策略、统一信封、统一参数校验；pin/max/fullscreen 交互纳入状态机。
- 验收：`win_control` 命令名不再存在（或仅别名转发）；`win_size.rs` 6 个纯函数测试 + 新增多显示器/DPI 用例。

### PR S3-4 `fix(messaging): outbox 单幂等键 + 歧义先查后发`
- HTTP/QUIC 共用 outbox 键；失败先按键查服务端；outbox 泵退避/上限/计数。
- 验收：断网发送 → 恢复后只落一条（服务端 + 本地）；人为制造 HTTP 超时后 QUIC 重发 → 仍一条。

### PR S3-5 `chore(bridge): 删 IMPLEMENTED 手写表 + 孤儿事件处置`
- 依赖 S1-4；`call://rtc` 接 UI 或删除；事件契约版本化进 `contracts/`。
- 验收：事件订阅表与发射表一一对应（无孤儿）。

---

## 6. S4 服务端一致性（4 PR）

### PR S4-1 `fix(wallet): 幂等进事务（P0）`
- `(user_id,key)` 唯一 + `request_hash` + `in_progress/done` 状态 + 租约超时；扣款/红包/转账全部改"事务内先占位"。
- 验收：并发 100 次同键 → 只扣一次；杀进程在"扣款后写幂等前" → 重试不重复扣（注入故障点测试）。
- 回滚：保留旧路径双写一个周期？**不行**——资金路径不允许双轨。回滚只能是 revert 整个 PR + 数据修复脚本。
- 风险：**这是全仓最高危的改动**，必须在预发环境用真实 DB 跑一遍并发测试。

### PR S4-2 `fix(history): 会话 seq 单计数器 + 响应带 seq + 归档事务`
- 验收：并发发送 50 条 → seq 连续无洞无重；空信箱不再回退全局 rowid（`S-07` 回归）；归档失败可见（不再只 `eprintln`）。

### PR S4-3 `feat(server): 守卫三原语 + profile 弱口收敛`
- `may_read_conv` / `may_write_conv` / `may_admin_group`；新路由未声明守卫则测试红；`GET /api/profile/{id}` 收敛。
- 验收：越权矩阵测试（A 用户读 B 会话/群/资料）全 deny。

### PR S4-4 `feat(api): /api/v1 版本化与旧路径别名`
- 验收：旧路径仍可用（别名），响应头带 `Deprecation`；OpenAPI/契约清单同步。

---

## 7. S5 / S6 / S7 / S8

### S5 Android（5 PR，需用户 WIP 平移授权）
- **S5-1**：把用户未跟踪的 v2 文件**原样平移**入库（不修改语义）+ 补 `junit` 依赖 + `ChatsPageStateTest` 入库；加 `mobile-apk` 触发（**阻塞：workflow scope**，可先只入库代码）。
- **S5-2**：`UiState<T>` + ViewModel 逐批迁移（chat → contacts/me/newfriends → 设置页 15 个）。
- **S5-3**：导航 saveable + 暗色主题 + `configChanges`。
- **S5-4**：删旧 `ui/` 包 + 删 `WxMock` 生产引用 + 删死组件。
- **S5-5**：QR 真编码、MePage 真实身份、钱包/存储/通话改 `Unavailable`。
- **验收总纲**：44 页三态矩阵全绿（`04 §2` 的表变成测试清单）；APK 可构建（本机工具链 `/home/user/toolchains/*`）。

### S6 双轨收敛（3 PR）
- 单 service / 单命令面已在 S2/S3 完成；这里收尾：删 `WinBridgeApi` 残壳、删 `platform.ts` 旧传输、iOS 单轨、`docs/ci-triggers.md` 重写。

### S7 门禁与发布（5 PR，**全部阻塞于 workflow scope**）
- 版本单源 → gate.needs 扩客户端 → 签名接 release（无证书显式 `-unsigned`）→ 证据自动化 → 触发模型（push/tag/nightly）。
- **落地方案（阻塞解除前）**：改动先落 `ci/jobs/**` 片段 + `generated/`，把 `.github/workflows/*.yml` 的 diff 作为 patch 交给用户手动推；或由用户提供带 `workflow` scope 的 token。

### S8 能力补齐（4 PR，**外部阻塞**）
- 群改名 `PUT /api/groups/{id}`、群二维码、mini 安装包分发+sha256、`app.update.check`（updater 插件 + 发布源）。

---

## 8. 每阶段的门禁与证据要求

| 阶段结束 | gate | 额外证据 |
|---|---|---|
| S1 | PR gate 绿 | 三方/四方差异裁决清单；行为等价证明（测试数不降） |
| S2 | PR gate + vitest 全绿 | 每页三态测试清单；`rg` 裸调用计数前后对比 |
| S3 | PR gate + `cargo test --lib` | 迁移前后库快照；并发测试日志 |
| S4 | PR gate + server 集成测试 | 并发/故障注入报告；越权矩阵结果 |
| S5 | PR gate + APK 构建 | 44 页矩阵截图或测试清单；APK sha256 |
| S6 | PR gate | 残留双轨扫描为零 |
| S7 | full gate（手动 dispatch） | 签名验证输出；`SHA256SUMS` + run id |
| 每个 PR 合并后 | **手动 dispatch main full gate** | run id 写进 PR 评论（因为 main 无 push 触发） |

---

## 9. 风险登记（按影响排序）

| # | 风险 | 触发条件 | 缓解 | 兜底 |
|---|---|---|---|---|
| R1 | 资金幂等改造引入新缺陷 | S4-1 事务重排 | 预发真实 DB 并发 + 故障注入；灰度 | revert + 数据修复脚本 |
| R2 | 唯一索引迁移在有重复行的老库上失败 | S3-1 | 先归并后建索引；迁移前备份；dry-run 报告 | 回滚迁移，保留非唯一索引 |
| R3 | 拆 service 造成大范围回归 | S2-2/S2-3 | 按域 4 个提交；旧实现保留一周期；每步测试 | 单域回退 |
| R4 | 契约生成器与手写臂不等价 | S1-2 | 先只读生成 + diff，零差异再切换 | 恢复手写 |
| R5 | Android v2 平移与用户 WIP 冲突 | S5-1 | 原样平移、不改语义；先备份用户工作区 | 用户本地保留原分支 |
| R6 | CI 改动无法推送 | S7 全部 | 提前确认 workflow scope；否则 patch 交付 | 用户手动推 |
| R7 | gate 被容量取消当失败 | 每次 full gate | 已发生 3 次（0.4.3）；S7 里改为分类+自动重试 | 手动 rerun + 记录 |
| R8 | 质量闸门诱导"拆文件过关" | S2-2 | 每步要求结构变化 + 重复块检测 | 评审拒绝纯搬移 PR |

---

## 10. 里程碑与版本建议

| 版本 | 内容 | 判据 |
|---|---|---|
| **0.5.0-arch** | S0+S1+S3-1/S3-2 | 契约生成生效、DB 唯一约束上线、能力探针可查 |
| **0.6.0-unify** | S2+S4+S6 | 桌面单 service、8 状态统一、资金幂等零窗口 |
| **0.7.0-mobile** | S5 | Android v2 入库、44 页统一状态模型、进 CI |
| **0.8.0-gate** | S7 | 客户端进 gate、签名显式、证据自动化 |
| **0.9.0-parity** | S8 | 群改名/二维码/mini/updater 可用或显式 Unavailable |

> 版本号只是里程碑标签，不承诺日期——每个里程碑以"验收标准全部为真"为准，不以时间为准。
