# 当前架构与实况（2026-12-25）

> 基线：`origin/main @ 1b1e8070`（2026-12-25）。本文是把 `#735` 合入后的真实状态与目标架构逐项对齐的**唯一现状文档**；旧 Phase 1 审计 `00`–`11` 已从现行树移除（Git 历史可查），`12` 仅保留重定向。
>
> 口径：本文是**静态核对 + 已有 CI/issue 证据**，不是生产验收；行号/数量以该基线为准，改动代码后应同步更新对应条目。执行顺序见 [roadmap.md](roadmap.md)。

## 1. 一句话结论

工程纪律与若干局部能力是扎实的（fail-closed 启动守卫、安全默认、真实 PG 测试、诚实的 known-gaps），但**几乎每个核心子系统仍同时存在新旧两套实现**：服务端 SQLite/PG 双栈 + sync-over-async、客户端四套实时路径、FFI 两个核心、通话两套 HTTP 信令 + 未接线 LiveKit、移动端未接实时/推送。问题不是“还差几个 PR”，而是缺少以**旧轨删除、单一运行时、生产接线**为完成条件的执行计划——这正是 [roadmap.md](roadmap.md) 要解决的。

## 2. 目标的“完成态”是什么

| 维度 | 完成态（单一真值） | 当前状态 |
| --- | --- | --- |
| 服务端 DB | PostgreSQL 唯一生产库；组合根 1 个共享 `PgPool`；原生 async sqlx；单 migrations 目录 | **未达成**：默认 SQLite；PG 被 3 条 `pg_stack_blockers()` 阻塞；生产源码 12 处独立建池；仍有 `block_on`/`spawn_blocking` 桥 |
| 实时接入 | 单一 MqHub 收口 QUIC + `/ws`；客户端统一 `client-core::Session` + `EventSource` + wire v3 | 服务端 MqHub 模式正确；**客户端 4 套实时栈并存**、两套握手方言 |
| 客户端核心 | 桌面/Web/Android/iOS 共用一个 Rust 核心、一套本地库、OS 密钥链 | **未达成**：桌面自持 QUIC/outbox 泵；iOS 双 FFI 核心双 SQLite；Android 单核但未接实时 |
| 通话 | 一套信令走实时连接，媒体 LiveKit SFU | **未达成**：300ms HTTP 轮询 + `call.rs`/`call_signaling.rs` 双轨；LiveKit 未接线；str0m 冷备 |
| 契约与 UI | `contracts/` 生成四端类型/动作/错误码；每屏 8 状态；未实现显示 `Unavailable(reason)` | 契约与 codegen 已存在；desktop-web 对等与 `OLD-UI-RETIREMENT` 仍未完成 |
| 运维 | `/ready`（DB+MQ）、请求 `trace_id`、MqHub 优雅排空、S3 媒体、OS 密钥链 | **未达成**：无 `/ready`、无全链路 `trace_id`、`FileSecrets` 默认、`MqHub::leak()`、节点本地媒体/`GovernanceLinks` |
| 交付与仓库 | 单一主线文档/计划；无重复运行时/旧协议/归档死重 | 本文清理后文档收口；代码死重与 `archive/flutter-mobile`、`archive/sfu`、`artifacts/agent-reports` 等仍待 Phase C |

## 3. 服务端：PG 已推进，但仍被同步桥和双后端拖住

**已落地的事实**

- `wxlike-server` 组合根包含内嵌回环 admin（`WXLIKE_ADMIN_HTTP`，默认 `127.0.0.1:8090`）；公网 router 不再挂 `/api/admin/*`。
- `#734`/`#735` 把 publishing、commerce backoffice、mini/service 运行时投影、原生 async publishing 仓储、退款域内双人阈值与迁移演练落地；`/api/miniapps`、`/api/services` 不再用空目录/假字段。
- PG 在 `pg_stack_blockers()` 非空时 fail-closed（`server/src/message_backend.rs:129` 起）；`pg_partial_opt_in` 只能用于本地/测试，不能用于多实例生产。
- `known-gaps.json` 9 个 open gap：`G00-04-PG`、`OBS-TRACE-ID`、`READINESS-ENDPOINT`、`MOBILE-DEVICE-EVIDENCE`、`RTC-WEAK-NET`、`SECRETS-OS-BACKED`、`MOBILE-NATIVE-SHELLS`、`DART-BINDGEN-RETIRED`、`OLD-UI-RETIREMENT`。

**阻塞项（`server/src/message_backend.rs:129-159`）**

1. **消息操作未全量端口**：`recall_channel_message`、`sync_mailbox_members`/`sync_channel_members(reset_member_snapshot)`、`conv_sync(sync_plan)`、`wallet append_ephemeral` 等仍只走具体 SQLite `MessageStore`；PG 模式下这些路径受控不可用/跳过。
2. **节点本地 sidecar 残留**：hub `core::Store` 的 `delivery_outbox` 在 PG 模式随 `storage=None` 停用；`GovernanceLinks` 治理链接仍是节点本地 SQLite/文件，多实例读不一致；media 对象字节仍节点本地。
3. **设备本地语义不完整**：全量会话偏好/成员快照/五层 sync 指令/管理员撤回未进 `MessageStorePort`；PG 设备本地手动未读、本机删除墓碑仍是默认值，跨实例语义未对齐。

**同步/双轨现状**

- 服务端仍默认 SQLite（`WXLIKE_DB` 未设置时为文件库，生产 `:memory:` fail-closed 但不等于 PG）；`G00-04-PG` 仍 OPEN。
- 生产源码仍有 **12 处**独立建池：`PgPoolOptions::new` 11 处 + `PgPool::connect` 1 处（`crates/ledger` 中另有 2 处仅测试用未计）；各自设置 `max_connections(8/10)`，不是组合根单共享池。
- `crates/platform/src/storage.rs` 的 `PostgresPool` 自建专属 Tokio runtime：multi-thread 内用 `block_in_place(|| runtime.block_on(...))`，current-thread 用额外线程兜底，连接上限硬编码 8（`storage.rs:194-259`）。
- `server/src` 中 `spawn_blocking` 命中 **55 处**；`crates/platform/src` 约 **29,435 行**（整个 `crates/platform` 含测试约 64,606 行）。
- `#735` 为了避免同步 DB 饿死 MqHub 的异步投递，曾在测试中把两个重型用例串行化并把 Tokio `worker_threads` 从 4 提到 8；这是**症状压制**，不是并发架构修复（见 roadmap Phase A3 的退出条件）。

**判断**：PG 不是“还差 10% 的小尾巴”；剩余 3 条是消息语义/多实例一致性/设备语义的结构性缺口，而 12 个池与同步桥会让任何“已 PG 化”的声明失真。

## 4. 客户端：共享核心已建，但生产应用大多绕开

| 层/应用 | 实时传输 | 协议/循环 | 是否用 `client-core::EventSource` |
| --- | --- | --- | --- |
| 桌面 `ui/desktop-core` | 直连 QUIC（`Client::connect_verified` + TOFU） | 自定义 `recv_pump_loop`（`app_state/events.rs`）+ 1 秒 OS 线程 `run_outbox_pump`（`app_state/hub.rs`） | 否；只借用了 `outbox_kernel` 的常量/刷新判定等零散片段 |
| 浏览器/WASM `crates/client-web` | `web_sys::WebSocket` `/ws` | wire v3（`ClientHello protocol 3` + `Subscribe` + 按会话 `Resume`），20ms 轮询桥接 | 是 |
| FFI `WxlikeClient` | `tokio-tungstenite` `/ws`，经 `transport-client::spawn_realtime` | v1/v2 `Hello{token}`，`crates/transport-client/src/realtime.rs:280`，无 `device_id`/`Resume` | 否 |
| FFI `CoreHandle` | `NativeCore → RealtimeEventSource → spawn_realtime` | 专用 `wxlike-core` OS 线程 + 每 sink 的 `wxlike-sink` 线程 + `poll()` 队列 | 是 |
| 桌面通话 `ui/src-tauri/src/callrtc` | 专用 `wxlike-call` OS 线程 + 10ms UDP/str0m | 每 300ms HTTP 轮询 `/api/call/{conv}/signal`（`event_loop.rs:95`） | 否 |

**关键事实**

- `QuicEventSource` 已在 `client-native`/`transport-client` 提供，但 `ui/desktop-core` 无引用（0 命中）；`SendFlightGate` 因无生产调用方已在 HEAD 删除（`crates/client-core/src/outbox_kernel.rs:17-21`），FFI 仍用粗粒度 `send_lock: Mutex<()>`。
- iOS `apps/mobile-ios/WxlikeMobile/App.swift:69,75` 同时启动 `CoreHandle`（CoreGateway）与 `WxlikeClient`（WxlikeClientGateway），各自一个数据目录/SQLite 文件。
- Android 已删除 `CoreHandle/CoreGateway`（生产只有 `WxlikeClient` 单核，`WxlikeCore.kt`），但 `apps/mobile-android` 与 `apps/mobile-ios` 均 **没有任何 `start_realtime`/`subscribe_events` 调用**；Android 仍有独立的 Kotlin `SessionRefreshCoordinator`，未接 FCM，iOS 未接 APNs/CallKit，且 iOS 当前仍是未编译签名的脚手架。
- 发送/幂等仍不对称：桌面文本/图片带 `idempotency_key` 走 HTTP，文件/语音/贴纸或降级走 QUIC；本地唯一性历史上靠应用层约束。

## 5. 通话（RTC）：双 HTTP API + 300ms 轮询 + 未接线 LiveKit

- `crates/platform/src/call.rs`：多方房间 `/api/call/{conv}/*` + HTTP 信令轮询；`crates/platform/src/call_signaling.rs`：1v1 `/api/call/invite`–`hangup`，两者共同占用 `/api/call/{conv}` 头部，并在 `call.rs:69-75` 用 `cs_` 前缀 hack 分流。
- 桌面 `callrtc` 仍每 300ms 轮询；`call://rtc` 事件已在 `callrtc/event_loop.rs:49,208` 冻结、不再发射（并有守卫测试），不是活链路，但仍是未收敛的死路径。
- ADR-25 选定 LiveKit 作为生产 RTC 引擎，但 sidecar 编排/凭证/信令接线未完成；生产仍走 str0m“冷备”路径（`crates/rtc/docs/engine-decision.md`）。

## 6. 运维、安全与生命周期

- **启动/探针**：只有 `/health` 存活探针，没有检查 DB+MQ 的 `/ready`（`READINESS-ENDPOINT` open）。
- **可观测**：无请求级 `trace_id` 贯穿日志/错误信封（`OBS-TRACE-ID` open）。
- **密钥**：`CoreHandle::open` 默认仍用 `FileSecrets`（磁盘十六进制明文 `secrets.tsv`）；OS 密钥链/keystore 只是接缝（`SECRETS-OS-BACKED` open）。
- **MqHub 生命周期**：`server/src/stack/mod.rs:104` 使用 `MqHub::leak()` + `HubLease`；关停只注销路由，不排空存活 QUIC/WS 连接与 Hub 任务，依赖进程退出清理。
- **多实例**：媒体对象字节与 `GovernanceLinks` 仍节点本地，阻断无状态多实例部署。

## 7. 仓库体量、门禁与流程

- 受跟踪文件 **3,484**，workspace **44** 个 crate；死重：`archive/flutter-mobile` 154 文件、`archive/sfu` 10 文件、`artifacts/agent-reports` 90 文件，另有已提交 zip（`design/ui-v2/ui-design-v2-source.zip` 等）与 `docs/full-platform-delivery/archives/*.zip`。
- 20+ 静态守卫能抓局部回归（生产 unwrap/expect 0、ffi 零 axum、ADR-28 局部范围、native-shell 前向闸），但**抓不到“子系统通过单测/门禁却从未接入生产”**：`QuicEventSource`、`WxlikeClient.start_realtime`、LiveKit sidecar 都是例子；`batch/684-3b5` 只过静态门禁且未编译/未测试，不能按完成计。
- `known-gaps` 9 个 open；当前 87 个 OPEN issue、0 个 OPEN PR；`#683` CLOSED，`#684` OPEN，`#668` OPEN。`docs/parallel-tracks.md` 的“新增 crate 优先”旧规则已于本次文档清理废止（见 [roadmap.md](roadmap.md)）。

## 8. 根因：为什么双轨一直存在

1. **旧并行规则优化“互不冲突的新增”，不优化“改热点并删除旧轨”**：`docs/parallel-tracks.md` 原文写明“能开新 crate 就别往既有文件里塞”，热点文件（`platform/lib.rs`、`server/src/lib.rs`、`mq_hub/`、`storage.rs`、`client-core`）被避开，44 个 crate 与多套适配器由此增长。
2. **计划本身多轨**：旧 `10-migration-roadmap.md`（0.4.3 基线）、“域切片” `#668`、RFC `#571` 两个方向、`parallel-tracks.md` 同时存在，执行者可以对每套规则各取所需，却没有人对最终架构收敛负责。
3. **“零回归渐进”没有硬切换与删除期限**：PG 移植期间 SQLite 保默认，迫使每域双后端并催生 `PostgresPool` 同步桥；桥一建就被同步调用方依赖成永久承重墙。
4. **范围过载**：IM、E2EE、朋友圈、视频、直播、钱包/电商、小程序、RTC、管理、四端并行，串行的集成/删除瓶颈被饿死。
5. **门禁奖励拆分而非删除**：文件/函数行数门禁诱发机械拆文件与包装层，未度量“双轨数/生产调用点数”。
6. **外部阻塞被当成长期借口**：签名证书、真机与 runner 容量仍真实；但旧的 workflow scope 阻塞（B1）在 HEAD 已被实际 workflow 改动超越，不应再阻止 CI 收口。

## 9. 已核对的“易误读口径”

- 旧文档中的 `57.7%` 双轨债是 0.4.3 基线 `9fe3a6d` 的审计数字，不是 HEAD 的实时统计；双轨结构仍存在，但当前度量用本文可复核计数。
- README 曾写“18 个职责组、100 张任务卡”，不是 18 个 workflow；当前 `.github/workflows` 为 7 个文件（`ci.yml` 27 个 job）。
- `SendFlightGate` 已删除；`call://rtc` 已冻结/不再发射；Android 是 `WxlikeClient` 单核，iOS 才是双核双库。
- `docs/security/*`、`docs/patches/*` 中引用的旧 Phase 1 架构审计 00–11 已不再存在于现行文档树；它们只是历史证据引用，现行结论以本文与 [roadmap.md](roadmap.md) 为准。