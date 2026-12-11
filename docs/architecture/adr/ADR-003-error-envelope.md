# ADR-003 · 统一错误信封，禁止"用空值表示失败"

- **状态**：Accepted（Phase 1 设计，未实施）
- **日期**：2026-12-11
- **相关**：`08 §4`、`10 S1-3`、`06 RC-2`

## 背景

四层错误模型各自为政：

| 层 | 现状 | 证据 |
|---|---|---|
| Rust | `BridgeError` 有 `From<String>` 启发式分类；IO 错误被映射成 `NotImpl` | `support_state.inc:42-72`、`platform.inc:871-883` |
| 桌面 | 传输层把失败吞成 `null`/`false` | `platform.ts:80-82`、`bridge.ts:16-18,41-43` |
| Android | `runCatching{}.getOrNull()`，`onFailure` 常缺 | `PagesA.kt:145-154`、`PagesD.kt:1491` |
| 服务端 | `mount_common.rs:31-37` 已统一标签（**正面范式**，应推广） | `03 §5` |

后果：用户看到空白或假数据；日志里没有可聚合的错误码；重试逻辑靠猜。

## 决策

**唯一信封**：`{code, message, retriable, details?, trace_id}`。

- `code` 命名 `DOMAIN_REASON`（`AUTH_TOKEN_EXPIRED`、`VALIDATION_FIELD_REQUIRED`、`PERMISSION_NOT_MEMBER`…），定义在 `contracts/error-codes.json`，四端生成枚举。
- `retriable` 由契约定义，不由调用方猜。
- `message` 是**给用户的人话**，不含内部路径/堆栈；技术细节进 `details`（仅 debug 构建可见）或日志。
- Rust 删除 `From<String>` 兜底分类，改显式变体；删除"IO → NotImpl"这类错配。
- 纪律：`catch` 必须三选一（落 UI 错误态 / 落结构化日志 / 显式降级并注释）；空 catch 一律红。

## 后果

**正面**：错误可聚合、可统计、可跨端一致；重试按钮有依据；日志可脱敏。

**负面/成本**：需要一次性梳理全部错误点并归类（工作量集中在 `support_state.inc`、`platform.inc`、`server` 各 handler）；错误码会成为**兼容性契约**，改码要按 API 版本走。

**风险**：错误码细化过度（几百个码）会导致文案维护爆炸。控制粒度：**每个用户可感知的失败原因一个码**，内部原因合并到 `INTERNAL`。

## 替代方案（已否决）

| 方案 | 否决理由 |
|---|---|
| 保留字符串错误，只加 `retriable` 标记 | 无法生成枚举，UI 仍靠字符串匹配 |
| 用 HTTP status 当唯一错误码 | 客户端本地错误（文件、窗口、IPC）没有 HTTP 语义 |
| 直接透传 `anyhow` 链 | 泄漏内部实现，且无法跨语言 |

## 验收

1. 所有错误序列化后形状一致（契约测试）。
2. `rg "catch\s*\(?[^)]*\)?\s*\{\s*\}"` 在生产代码为 0（白名单显式列）。
3. 前端无 `null` 表示失败的路径（`core-client` 层测试）。
