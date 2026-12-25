# wxlike

跨平台 IM 与超级应用架构研究仓库：**一个 Rust 服务端 + 一个共享 Rust 客户端核心 + 契约驱动的多端薄壳**。

> 当前状态：**架构收敛进行中，不是完成态，也不是可直接上线的生产系统。**
> 本页只做入口与现状摘要；任何与代码冲突的描述，以代码、CI 和 [`docs/architecture/current-state.md`](docs/architecture/current-state.md) 为准。

**当前权威文档（先读这两篇）**

- [当前架构与实况](docs/architecture/current-state.md) — 2026-12-25 对 `main @ 1b1e8070` 的核对：已落地能力、双轨问题、风险与口径。
- [架构收敛路线图](docs/architecture/roadmap.md) — 现行方向与验收参考（不是审批门或串行闸门，阶段可并行）：建账 + Phase A 服务端单栈、Phase B 桌面/Web 单核、Phase C 删重复/死重、Phase D 扩展。
- [文档索引](docs/README.md) — 现行文档、专题文档与历史资料的边界。

## 目标架构

- **服务端**：单一 `wxlike-server` Rust 二进制，内嵌仅回环可达的 `wxlike-admin`；PostgreSQL 为唯一生产数据库（单共享 `PgPool` + 原生 async sqlx）；Redis/NATS 承载 MQ 路由；单一 MqHub 同时服务 QUIC 与 Axum `/ws`，共用 `wxlike-wire` 二进制帧、会话鉴权与离线/投递链路；LiveKit SFU sidecar 承载通话媒体。
- **客户端**：桌面（Tauri + React）、Web（React + WASM）、Android（Kotlin/Compose）、iOS（Swift）共享 `wxlike-client-core`、`wxlike-transport-client`、`wxlike-wire` 与 `contracts/` 单一真源；本地 SQLite/IndexedDB 仅作缓存与发件箱，密钥由 OS 密钥链/Keystore 保护。
- **通话与实时**：客户端统一一种线协议（v3：`ClientHello{device_id}` + `Subscribe` + 按会话 `Resume`），通话信令收敛到现有实时连接，媒体走 LiveKit，不再用独立的 300ms HTTP 轮询信令栈。
- **运维**：`/ready` 检查 DB/MQ，请求带 `trace_id`，MqHub 优雅关停排空连接，媒体字节迁往 S3 兼容对象存储；`contracts/` 生成各端类型/动作/错误码，未实现能力统一 `Unavailable(reason)`，生产路径零 demo/mock 回退。

## 当前实况摘要（2026-12-25，`main @ 1b1e807`）

**已经成立的部分**

- `wxlike-server` 以单一二进制组合根运行，admin 已改为进程内回环监听（`127.0.0.1:8090`），公网 router 不再挂 `/api/admin/*`。
- 原生 async PG 仓储在 publishing/commerce/content 等域持续落地（#734、#735）；`/api/miniapps`、`/api/services` 已改为读真实发布域数据，不再用空目录或假字段。
- 浏览器端已完成 wire v3 二进制握手与逐会话续传；PG 启动在 `pg_stack_blockers()` 非空时 fail-closed，不会静默退回 SQLite。
- `ci/jobs/policy/known-gaps.json` 诚实登记 9 个 open gap；#683 已关闭，#684 仍 OPEN。

**仍未解决的核心问题（详见 current-state.md）**

- **双轨蔓延**：服务端仍默认 SQLite，PG 被 3 条 `pg_stack_blockers()` 阻塞；生产源码仍有 12 处独立创建 PgPool，`crates/platform/src/storage.rs` 用专属 Tokio runtime + `block_in_place` 包装同步 DB，`server/src` 仍有 55 处 `spawn_blocking`。
- **客户端没有真正共享一个核心**：桌面 `ui/desktop-core` 自持 QUIC 接收泵/outbox 线程；浏览器走 wire v3；FFI `WxlikeClient` 走 v1/v2 `Hello{token}`；`CoreHandle` 是另一套 EventSource 运行时；iOS 同时打开两个 FFI 核心与两个 SQLite 文件，Android 单核但未接实时（无 `start_realtime`/`subscribe_events` 调用）。
- **RTC 双轨**：桌面通话仍每 300ms HTTP 轮询信令；`crates/platform` 同时存在多方与 1v1 两套通话 HTTP API；LiveKit 已选定但未接线。
- **运维未收口**：无 `/ready`、无全链路 `trace_id`、`FileSecrets` 明文默认、`MqHub::leak()` 关停不排空连接、媒体字节与 `GovernanceLinks` 仍节点本地。
- **工作流自相矛盾**：本文档清理前，仓库同时存在多套互相冲突的计划/并行规则；本轮已把旧架构审计 00–11、旧迁移路线、RFC 分轨设计移出现行集（`architecture/12` 仅留重定向），旧并行规则废止，统一到 `roadmap.md`。

仓库规模约 3,484 个受跟踪文件（`archive/flutter-mobile` 154、`archive/sfu` 10、`artifacts/agent-reports` 90，均属待清死重）；workspace 共 44 个 crate；当前 87 个 OPEN issue、0 个 OPEN PR。

## 仓库结构（顶层）

| 路径 | 说明 |
| --- | --- |
| `server/` | `wxlike-server` 组合根：HTTP/QUIC/MqHub、挂载各域、内嵌回环 admin |
| `crates/` | 44 个工作区成员：`wire` / `transport-client` / `client-core` / `client-native` / `client-web` / `ffi`、`platform`、`net`/`mq`/`push`、`features/*`、`ledger`/`commerce`/`publishing` 等 |
| `ui/` | `src-tauri` 桌面宿主 + `desktop-core`（Tauri 桌面业务层；当前仍是待收敛的直连 QUIC 实现） |
| `apps/` | `desktop-web`（React 19 + Vite，新桌面壳入口）、`mobile-android`（Kotlin/Compose）、`mobile-ios`（Swift 脚手架）、`admin` |
| `contracts/` | 跨端契约与生成输入（TS/Rust/Kotlin/Swift 动作、类型、错误码） |
| `migrations/` | 根 PostgreSQL 迁移（`0005`–`0008` 及后续）；`crates/admin/migrations` 为 admin SQLite 测试迁移 |
| `ci/` + `.github/workflows/` | 7 个 workflow 文件 + `ci/jobs/**` job 片段与生成器 |
| `docs/` | 文档入口：[`docs/README.md`](docs/README.md) |

## 本地开发

> 云主机不承担 Rust 编译；开发机需先确认本机 Rust/Node 工具链。以下命令与现有脚本保持一致，具体环境变量见 `server/src/main.rs` 顶部注释与 `docs/ops/`。

```bash
# 服务端配置自检（打印解析后的配置后退出，不绑定端口）
cargo run -p wxlike-server -- --check

# 桌面 Web 前端
cd apps/desktop-web
npm ci
npm run dev     # Vite dev server，端口 5183
npm run build   # tsc --noEmit + vite build → dist/
```

- 服务端默认是 SQLite 路径；PG 全栈启动在 3 条 `pg_stack_blockers()` 清零前会 fail-closed，本地演练见 `docs/ops/pg-cutover-runbook.md`。
- 代码/配置改动按 [`docs/pr-batching-policy.md`](docs/pr-batching-policy.md) 走 PR 与 `gate`；纯文档改动按 [`docs/direct-docs-merge.md`](docs/direct-docs-merge.md) 直接提交 `main`。
- 文档与代码冲突时，不得改写历史来掩盖；更新 `current-state.md` 或 `roadmap.md` 并附代码/CI 证据。

## 许可与参考项目

**AGPL-3.0-only**（2026-10-18 起，原 GPL-3.0）。第三方来源与许可边界见 [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md)；本项目不含任何腾讯代码进入分发物。