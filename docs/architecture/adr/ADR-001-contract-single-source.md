# ADR-001 · 契约作为唯一真值，其余由生成

- **状态**：Accepted（Phase 1 设计，未实施）
- **日期**：2026-12-11
- **相关**：`08 §2`、`10 S1`、`06 RC-3`、`IR` 中"契约矩阵人工维护"一组

## 背景

仓库里"一个能力是否存在"有**五份互相独立的说法**：

1. `apps/desktop-web/src/shell/core-contract.ts` 的 `ACTIONS`（手写，且 `ActionId = string` 使类型闸门失效）；
2. `ui/src-tauri/src/core_bridge/dispatch.inc` 的 133 条路由臂；
3. `support_state.inc` 的 `IMPLEMENTED_ACTIONS`（428 条手写）；
4. `crates/ffi` 的 `ConversationRow` 等 FFI 结构；
5. `server/` 与 `crates/features/*` 的路由。

`contracts/` 目录**存在**（8 个域 `contract.json`、4 个 `actions.yaml`、事件信封 schema），但 `catalog_drift.rs` 不引用它，桌面与 Rust 也不由它生成——契约文档与运行时注册表是**两套真值**。后果：`IMPLEMENTED_ACTIONS` 里 `mini.host.*`、秘密聊天标 `implemented` 但运行时返回 `NotImpl`（`02 R-12`）；桌面有幽灵 action（Rust 已注册、`ACTIONS` 缺项）。

## 决策

`contracts/` 升级为**编译输入**，五处消费方全部改为生成物：

- `contracts/actions.yaml` → 桌面 `actions.gen.ts`（含 `ActionId` 联合类型）、Rust 臂表、server 路由清单、Android `CoreAction`；
- `contracts/error-codes.json` → 四端错误枚举（见 ADR-003）；
- `contracts/capabilities.json` → 能力状态（见 ADR-006）；
- `contracts/projections.json` → 跨端字段投影（含"缺失语义"，如 `unread: -1 = 未知`）。

同时提供**四方 + 行为**漂移测试：名单一致（已有）+ 字面量合法（新增）+ 字段快照（新增）+ 运行时行为（新增）。

## 后果

**正面**：改一个 action 名，五处编译失败，改 yaml 后全部自动对齐；裸字符串 action 在 TS 编译期就被拦住；"登记 IMPL 但没实现"无法再隐藏。

**负面/成本**：需要写生成器（TS/Rust/Kotlin/JSON 四种输出）；生成物会进仓库（可读性变差，需 `.gitattributes` 标记 `linguist-generated`）；首次对齐会暴露大量历史差异，必须逐条裁决（这正是 S1-1 的主要工作量）。

**不做会怎样**：每次改能力都靠人记三处，`catalog_drift` 只能防"漏登记"，防不了"登记错"。这类问题在 0.4.x 已经复发多轮。

## 替代方案（已否决）

| 方案 | 否决理由 |
|---|---|
| 只加强 `catalog_drift.rs` 的静态对账 | 治标：名单对了但行为仍可假 |
| 以 Rust `dispatch.inc` 为唯一源，反向生成前端 | Rust 不是能力语义的最佳表达处（缺参数 schema、缺 UI 文案 key） |
| 以服务端 OpenAPI 为唯一源 | 桌面有大量本地能力（窗口/文件/通知/自启），不属于服务端 |

## 验收

1. 删除任一 handler 而不改 `actions.yaml` → CI 红。
2. 页面写裸 action 字符串 → `tsc` 失败。
3. `contracts/` 的 schema 变更触发四端生成物 diff，未提交生成物 → CI 红。
