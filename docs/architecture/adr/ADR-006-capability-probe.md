# ADR-006 · 能力状态由运行时探针产生，不靠手写登记表

- **状态**：Accepted（Phase 1 设计，未实施）
- **日期**：2026-12-11
- **相关**：`08 §2.3`、`10 S1-4`、`02 R-12`、`06 RC-3`

## 背景

`support_state.inc` 维护 `IMPLEMENTED_ACTIONS`（428 条）与 STUBBED 两张手写登记表，`dispatch.inc` 是唯一路由表，`catalog_drift.rs` 要求每条路由臂都被登记。

问题在于 `catalog_drift` 只做**名单对账**，不验证**行为**：

- `mini.host.*`、秘密聊天等标 `implemented`，运行时返回 `NotImpl`（`02 R-12`，本轮已由域审计交叉核对）；
- `relations.group.qr.get`、`app.update.check` 恒 `NOT_IMPLEMENTED`，但 UI 侧已封装甚至显示为可用（`01 D-05`）；
- Android 设置页自己维护第三份 `REAL/PARTIAL/DEMO` 硬编码表（`04 PagesD.kt:1509-1540`），与桥不一致。

于是"测试绿"只证明名单没漏，不证明功能存在。

## 决策

1. 删除手写 `IMPLEMENTED_ACTIONS`；`contracts/capabilities.json` 记录**声明状态**（`implemented`/`partial`/`unavailable` + reason key）。
2. 新增 `capability_probe`：对每个 action 用**最小合法入参**调用一次（隔离 state / dry-run，禁止打真服务端），产出 `{action: {status, reason}}` 快照。
3. 三方一致性由 CI 断言：
   - 声明 `implemented` → 探针不得返回 `NotImpl`；
   - 声明 `unavailable` → 必须返回可读 `reason`（非空、不含内部路径）；
   - 快照变更必须在 PR 里显式提交（diff 可见）。
4. UI 的能力门控**只读**探针结果/生成的 `capabilities.json`，禁止页面里再写能力表。

## 后果

**正面**："假实现"无法隐藏；UI 的禁用态与真实能力一致；矩阵文档变成生成物，不再手工维护（`docs/win-action-matrix.md` 82 项的漂移问题一并解决）。

**负面/成本**：探针需要为每个 action 构造合法入参（约 400 条，工作量大，但可批量生成最小骨架）；有副作用的 action（发送消息、扣款）必须用隔离库与 dry-run 标志。

**风险**：探针误报（例如某 action 依赖登录态）→ 探针必须能注入 fake session，否则会出现"假不可用"。这是本 ADR 实施时最需要盯的点。

## 替代方案（已否决）

| 方案 | 否决理由 |
|---|---|
| 保留手写表，加 code review 检查 | 已失败多轮（428 条里已有名实不符） |
| 用 `grep NotImpl` 静态扫描 handler | 无法覆盖"handler 走了一半才返回 NotImpl"与"条件分支未实现" |

## 验收

1. 任意 action 从 `implemented` 改 `unavailable` 而未改 handler → CI 红（或反向）。
2. 探针快照与人工抽查一致（抽样 ≥20 条）。
3. Android 设置页删除硬编码能力表，改读生成物。
