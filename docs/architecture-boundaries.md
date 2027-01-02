# 架构边界摘要（现行）

> 旧长文（2026-12-03 的“四处新旧并存”快照）已收口到 [`architecture/current-state.md`](architecture/current-state.md) 与 [`architecture/roadmap.md`](architecture/roadmap.md)。本路径保留是因 `integration-requests/index.json` 与历史文档仍引用它；内容不再单独演进。

## 现行边界原则

1. **契约唯一真值**：`contracts/` 生成类型/动作/错误码；UI 壳不得自行定义第二套业务真值或策略。
2. **服务端分层**：`server/` 只做组合根与挂载；域逻辑在 `crates/features/*` 与核心 crates；`crates/platform` 是待收敛的旧数据面，不新增依赖它的业务规则。
3. **存储边界**：目标是 PG 唯一生产库 + 单共享 `PgPool` + 原生 async sqlx；当前双轨（SQLite 默认、3 条 `pg_stack_blockers()`、同步 `block_on`/`spawn_blocking`）是 Phase A 的清理对象，不是可模仿范式。
4. **客户端边界**：`wire` → `transport-client` → `client-core` → `client-native`/`client-web`；原生壳（Kotlin/Swift）只做呈现/OS 集成，详见 [`architecture/17-native-shell-boundary.md`](architecture/17-native-shell-boundary.md)。
5. **旧轨不得新增**：禁止再建平行 crate/adapter 绕过热点文件；新路径落地必须删除旧路径（[`architecture/roadmap.md`](architecture/roadmap.md) 第 0 节）。

## 当前真实缺口（详见 current-state.md）

- 服务端：SQLite/PG 双栈、进程级共享 `SharedPg`（单池单 runtime，2026-12-25）、同步 `block_on` 桥与 `server/src` `spawn_blocking`、节点本地媒体/`GovernanceLinks`。
- 客户端：4 套实时路径、v1/v2 与 v3 两套握手、`desktop-core` 绕过 `client-core::Session`/`EventSource`、iOS 双 FFI 核心双库、Android 单核未接实时。
- 通话：300ms HTTP 轮询 + `call.rs`/`call_signaling.rs` 双 API + LiveKit 未接线。
- 运维：缺 `/ready`、`trace_id`、MqHub 优雅排空，默认 `FileSecrets`。

PG 割接演练步骤见 [`ops/pg-cutover-runbook.md`](ops/pg-cutover-runbook.md)；待收口的 migration 台账与历史证据见 [`README.md`](README.md) 第 3 节。