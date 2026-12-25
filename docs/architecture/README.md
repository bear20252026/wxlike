# 架构文档入口

> 本目录的现行权威只有三篇：本页（导航/目标摘要）、[current-state.md](current-state.md)（截至 2026-12-25 的实况）、[roadmap.md](roadmap.md)（现行路线图与验收参考，不是审批门，阶段可并行）。
> 旧 Phase 1 审计 `00`–`11`、旧迁移路线 `10`、RFC 分轨设计 `15`/`16`、`14` 已从现行树移除（`12` 仅保留重定向）；历史原文在 Git 历史中，不再作为现状或计划依据。

## 目标（一句话版）

单一 `wxlike-server`（PG 唯一生产库、单共享 `PgPool`、原生 async sqlx、Redis/NATS MQ 路由、MqHub 同时服务 QUIC + `/ws`、内嵌回环 admin、LiveKit SFU）＋单一共享 Rust 客户端核心（`wire` → `transport-client` → `client-core` → `client-native`/`client-web`，四端薄壳由 `contracts/` 生成物驱动）＋单一 wire v3（`ClientHello{device_id}` + `Subscribe` + 按会话 `Resume`）＋统一运维面（`/ready`、`trace_id`、OS 密钥链、S3 媒体、MqHub 优雅排空）。

## 当前状态（摘要，详见 current-state.md）

- 目标方向成立且仍在坚持；已落地 admin 内嵌、原生 async PG 仓储（publishing/commerce/content 等）、浏览器 wire v3、PG fail-closed 启动守卫、诚实 `known-gaps`。
- **核心问题仍是双轨蔓延，但 2026-12-25 已大幅收口**：服务端默认 SQLite、只剩 1 条外部验证类 `pg_stack_blockers()`（媒体对象字节已入 PG，多实例部署/故障切换/回滚演练待签收），PG 池与同步桥 runtime 已统一为进程级共享 `SharedPg`，`block_on`/`spawn_blocking` 同步桥仍在；客户端已统一 `WxlikeClient` 单核单库 + wire v3 实时，但桌面 outbox/发送仍自建 1 秒线程未接 `client-core::Session`；通话双 HTTP API + 未接线 LiveKit；运维 `/ready`（DB+MQ）、请求 `trace_id`、MqHub 优雅排空已落地，桌面 OS 密钥链默认走 `OsSecrets`，真实实机/签名证据仍缺。
- 旧 `docs/parallel-tracks.md` 的“新增 crate 优先”规则已废止；统一按 [roadmap.md](roadmap.md) 的 Phase 0 + A–D 执行。

## 文档清单

| 文档 | 性质 |
| --- | --- |
| [current-state.md](current-state.md) | **现行实况**：目标 vs 实际、可复核计数、阻塞项、根因、易误读口径 |
| [roadmap.md](roadmap.md) | **现行路线图与验收参考**（非审批门/非串行闸门）：建账、A 服务端单栈、B 桌面/Web 单核、C 删重复/死重、D 扩展；阶段可按依赖并行 |
| [adr/](adr/) | 架构决策记录（ADR-001…008）。ADR 是决策背景，不是完成状态；完成状态只看 current-state/roadmap |
| [13-ffi-binding-pitfalls.md](13-ffi-binding-pitfalls.md) | 专项记录：UniFFI 绑定/生成物踩坑（长期有效） |
| [17-native-shell-boundary.md](17-native-shell-boundary.md) | 专项规则：原生壳与 Rust 权责边界；`scripts/check-native-shell.py` 的规则依据 |

> 其他目录入口见 [docs/README.md](../README.md)。历史审计、旧 handover、旧 `docs/plan/*` 实施记录均标注为历史资料，不得当作现行架构或计划引用。