# 当前架构与实况（2027-01-02）

> 基线：`origin/main @ cfc475aa`（2027-01-02，PR `#736` 合入后）。本文是把 `#736` 合入后的真实状态与目标架构逐项对齐的**唯一现状文档**；旧 Phase 1 审计 `00`–`11` 已从现行树移除（Git 历史可查），`12` 仅保留重定向。
>
> 口径：本文是**静态核对 + 已有 CI/issue 证据**，不是生产验收；行号/数量以该基线为准，改动代码后应同步更新对应条目。执行顺序见 [roadmap.md](roadmap.md)。Plan B 硬约束见本文 §11。

## 1. 一句话结论

工程纪律与若干局部能力是扎实的（fail-closed 启动守卫、安全默认、真实 PG 测试、诚实的 known-gaps）。到 `cfc475aa`，代码侧主干已基本收敛：实时统一 wire v3 一条握手路径、Android/iOS 单核 `WxlikeClient` 单库、通话收进单一 `/api/call/*` 入口、服务端请求路径迁到原生 async 存储端口、旧同步桥 `StorageSqlExec`/`legacy_sync` 清零。**剩余不是"再补几套实现"，而是 Plan B 的硬删除收口与非代码签收**：旧 `sqlstore`/`platform/src/storage` 待删桥、桌面 `core_bridge` 待解散进 `client-core`、服务端 SQLite 默认退到本地/测试、生产 PG 拓扑与备份窗口 DBA/ops 签收、移动端真机/签名证据。完成条件以**旧轨删除、单一运行时、生产接线**为准（见 §11 与 [roadmap.md](roadmap.md)）。

## 2. 目标的“完成态”是什么

| 维度 | 完成态（单一真值） | 当前状态 |
| --- | --- | --- |
| 服务端 DB | PostgreSQL 唯一生产库；组合根 1 个共享 `PgPool`；原生 async sqlx；单 migrations 目录 | **代码侧收口、生产签收待做**：默认 SQLite（本地单节点/测试）；A2 已将 media/video/admin/commerce/platform 请求路径迁到统一原生 async 存储端口，旧 `StorageSqlExec`/`legacy_sync` 与同步 `block_on`/`spawn_blocking` 桥已删除；媒体对象字节按 `migrations/0009` 入 PG `media.media_object_blob`，消息信箱/归档/搜索/离线/视频/投递 outbox/媒体元数据与对象均 PG 闭环；`wxlike-pg-runtime::SharedPg` 由组合根显式创建一次并注入各域；`pg_stack_blockers()` 仍保留生产拓扑/备份窗口签收项，本地只能 opt-in |
| 实时接入 | 单一 MqHub 收口 QUIC + `/ws`；客户端统一 `client-core::Session` + `EventSource` + wire v3 | 服务端 MqHub 模式正确；**v2 `Hello` 直连已退役（2026-12-25），QUIC `Client`、`transport-client` 与移动 FFI 统一走 v3（ClientHello+Hello→HelloAck+Auth）**；Web 已改回调推送唤醒（2026-12-25 去掉 20ms 轮询）；桌面由单一 `client_core::Session` 负责收发、持久 outbox 与重连补发（共享 `EventSource`，建连后 `Subscribe`+按会话 `Resume`），旧桌面 outbox/接收泵已删除 |
| 客户端核心 | 桌面/Web/Android/iOS 共用一个 Rust 核心、一套本地库、OS 密钥链 | **移动端已完成单核**：`CoreHandle`/`CoreGateway` 已删除，Android/iOS 只走 `WxlikeClient` + 单个 `wxlike.db`，已接 protocol v3 实时 EventSink 与群管理；桌面接收走共享 `EventSource`，`AppState` 已持有 `client_core::Session` 并接管五类带幂等键 HTTP 发送（旧 `messages.db`/outbox/接收泵仍保留兼容）；桌面 `NativeCore::open` 默认 `OsSecrets`（OS keyring 优先 + AEAD 文件兜底）；macOS Keychain / Windows Credential Manager 已在 GitHub runner 通过（run 51961696309）；Android Keystore 与 iOS Keychain 已通过 UniFFI `SecretStore` 接入 Rust `Secrets` seam（冷启动优先 Rust `restore_session()`），无真机证据 |
| 通话 | 一套信令走实时连接，媒体 LiveKit SFU | **部分达成**：服务端通话 HTTP handler 已合并到 `crates/platform/src/call/{mod,room,signaling}.rs` 单一 `/api/call/*` 路由入口（2026-12-26，组合根只 merge `call::routes()`）；桌面 `callrtc` 死引擎（专用线程 + 300ms 轮询）已删除；LiveKit 服务端引擎/凭证签发已接线（`WXLIKE_RTC_ENGINE=livekit` + `/api/call/{conv}/livekit-token`），compose rtc profile 含 LiveKit SFU/coturn，desktop-web 已用 `livekit-client@2.26.3` 真实入房/订阅/自动重连/断开（`livekit-stage.tsx`），2026-12-26 真实 SFU 弱网（抖动/丢包）与 30s 断网重连证据已记录（`docs/ops/rtc-weaknet-drill.md`，`RTC-WEAK-NET` 关闭）；1v1 状态变更已经 EventSink/MqHub 瞬态 `call.signal` 直投对端，desktop-web 通话面板随事件刷新（4s 轮询已删）；剩余公网 coturn/NAT 部署验收，str0m 仅冷备 |
| 契约与 UI | `contracts/` 生成四端类型/动作/错误码；每屏 8 状态；未实现显示 `Unavailable(reason)` | 契约与 codegen 已存在；`OLD-UI-RETIREMENT` 已于 2026-12-26 关闭（desktop-web 补齐 calls/secret chat/local history/wallet/redpacket/video/favorites/session management 对等） |
| 运维 | `/ready`（DB+MQ）、请求 `trace_id`、MqHub 优雅排空、共享媒体对象存储、OS 密钥链 | **2026-12-25 大部分达成**：`/ready`（DB+MQ）、请求级 `trace_id`（日志/错误信封/响应头）、MqHub 优雅排空（删除 `MqHub::leak()`）、PG 媒体对象字节入库、桌面 `NativeCore::open` 默认 `OsSecrets`（keyring 优先 + AEAD 加密文件兜底），2026-12-27 起直接接 keyring-core + 各平台 store（macOS Keychain / Windows Credential Manager / 纯 Rust Linux zbus Secret Service 6.9.0，修复 RUSTSEC-2026-0724），2026-12-26 GitHub runner 上 macOS/Windows 真实钥匙串往返测试通过（run 51948407734，见 `docs/ops/secrets-os-backed.md`）；剩余：生产多实例部署/故障切换/回滚演练签收、移动端真机与签名证据、Android Keystore/iOS Keychain 接入 Rust `Secrets` seam（两端壳侧持久化已具备，iOS 2026-12-27 补齐 Keychain 会话凭据恢复/续期回写） |
| 交付与仓库 | 单一主线文档/计划；无重复运行时/旧协议/归档死重 | 2026-12-25 已删 `archive/`、Dart 工具链/生成器/`.dart` 产物（仓库 `.dart`=0）、`artifacts/agent-reports` 与旧 zip；**2026-12-29 已清理 `docs/full-platform-delivery` 49 个文件**（`entry_seed.csv` 迁 `composition/`、`upstream_manifest.json` 迁 `third_party/reviews/`），同步删除 `check_delivery_checksums.py`、progress snapshot/dashboard 脚本与测试，CI 不再跑旧进度快照检查 |

## 3. 服务端：A2 原生 async 存储端口已收口，余生产签收

**已落地的事实**

- `wxlike-server` 组合根包含内嵌回环 admin（`WXLIKE_ADMIN_HTTP`，默认 `127.0.0.1:8090`）；公网 router 不再挂 `/api/admin/*`。
- `#734`/`#735` 把 publishing、commerce backoffice、mini/service 运行时投影、原生 async publishing 仓储、退款域内双人阈值与迁移演练落地；`/api/miniapps`、`/api/services` 不再用空目录/假字段。
- PG 在 `pg_stack_blockers()` 非空时 fail-closed（`server/src/message_backend.rs:129` 起）；`pg_partial_opt_in` 只能用于本地/测试，不能用于多实例生产。
- `known-gaps.json` 4 个 open gap：`G00-04-PG`、`MOBILE-DEVICE-EVIDENCE`、`SECRETS-OS-BACKED`、`MOBILE-NATIVE-SHELLS`（`READINESS-ENDPOINT`、`OBS-TRACE-ID` 已于 2026-12-25 关闭；`DART-BINDGEN-RETIRED` 同批关闭；`OLD-UI-RETIREMENT` 与 `RTC-WEAK-NET` 于 2026-12-26 关闭）。

**已收口（2026-12-25 第二批，分支 `arch/converge-ffi-storage`）**

- `MessageStorePort` 补齐 `sender_of`、`reset_member_snapshot`、`sync_plan`、`conversation_prefs`，PG/SQLite 两端都有实现；`recall_channel_message`、`sync_mailbox_members`/`sync_channel_members`、`conv_sync` 已全部改走端口。
- `Platform` 删除 `sqlite_mailbox` 字段、`with_message_store` 与 `message_store()` 过渡桥；SQLite 与 PG 都只通过同一个 `MessageStorePort` 实例访问信箱。死代码 `append_ephemeral`/`fetch_ephemeral` 已删除。
- 测试同步迁移到端口：SQLite 端口等价测试 + PG env-gated 集成测试覆盖新增方法。

**剩余阻塞项（`server/src/message_backend.rs` `pg_stack_blockers()`，生产签收/门禁台账非空）**

1. **已收口（不再列为 blocker）**：媒体对象字节已从节点本地目录迁入 PG `media.media_object_blob`（根迁移 `migrations/0009_media_object_blob.sql` + `crates/features/media/src/store_pg.rs::PgObjectStore` + `MediaService::open_pg` 接线）；上传暂存与转码工作目录只是节点级 scratch，不再是对象真相。hub `delivery_outbox` 已按 M040 迁入 PG，`GovernanceLinks` 已走共享 PG 池。
2. **多实例 PG 生产签收与同步桥收口（剩余 blocker）**：2026-12-26 已在本机真实 PostgreSQL 14.25 上实跑并修复物理备份/恢复、PITR、流复制主备切换（`scripts/pg_failover_drill.sh`）、逻辑回滚（`scripts/pg_rollback_drill.sh`）与停写窗口演练；设备本地手动未读/本机删除墓碑仍不在 `MessageStorePort` 与服务端会话列表读写路径（无对应写接口，不是双写缺口）。2026-12-26 又在本机 PG 14.25 上同时拉起两个真实 server 实例（共享同一 PG 库、各自 HTTP/QUIC 端口与 sidecar），暴露并修复了并发启动补 DDL 的死锁（`PostgresPool::execute_script` 改为事务内 `pg_advisory_xact_lock`，回归测试 `pg_execute_script`），修复后两实例同时 healthy，A 实例注册/好友申请/发消息在 B 实例可读（unread=1、history 返回该消息；见 `docs/ops/pg-multi-instance-drill.md`；该演练使用内存 MQ/发现态兜底，非生产）。A2 同步桥迁移已完成（请求路径改原生 async 存储端口，旧 `StorageSqlExec`/`legacy_sync` 清零）；尚未完成的是生产拓扑/生产备份窗口的 DBA/ops 签收。因此 PG 仍只能本地 opt-in，不能作为生产唯一库。

**同步/双轨现状**

- 服务端仍默认 SQLite（`WXLIKE_DB` 未设置时为文件库，生产 `:memory:` fail-closed 但不等于 PG）；`G00-04-PG` 仍 OPEN。
- **组合根显式共享连接池（2026-12-26 收口）**：`crates/pg-runtime`（`wxlike-pg-runtime::SharedPg`）已删除按 DSN 的全局注册表；组合根 `server/src/stack/mod.rs::prepare_stack_runtime` 只调用一次 `SharedPg::connect(url)`，把同一个 `PgPool`/`SharedPg` 显式注入 platform/message/history/offline/content/video/commerce/discovery/catalog/mini。`SharedPg` 自身持有连接池与同步桥 runtime，clone 只增引用计数；最后一个句柄在 async 上下文中析构时把专属 runtime 移到短命 OS 线程关闭，避免 `Cannot drop a runtime in a context where blocking is not allowed`。独立 `open()` 测试入口也会在仓储内保留 `SharedPg` 生命周期；生产组合根的 `PgPool` 构造只走 `crates/pg-runtime` 本身。剩余两个独立建池的 **测试/工具入口** 还在仓储层：`crates/features/commerce/src/pg/mod.rs:43` 的 `PgBackend::open`（`PgPoolOptions::new().connect(..)`）与 `crates/ledger/src/repo/pg/mod.rs` 的 `PgLedgerRepo::open`（`PgPool::connect_lazy`）；它们将在 B1.3 收进 `#[cfg(test)]` 或改由组合根注入 `SharedPg`，不属于生产运行路径。
- `crates/platform/src/storage.rs` 的 `PostgresPool` 现为 `SharedPg` 薄包装，不再自建 runtime/连接上限；请求路径统一走原生 async `StorageConnection` 端口（PG 原生 await，SQLite 阻塞闭包端口），`startup_block_on` 仅用于组合根启动探活与 schema 守卫。
- **A2/B2/B3 收口（2027-01-01）**：A2 的 `StorageSqlExec`/`legacy_sync` 清零，media/video/admin/commerce/platform/relations/identity 请求路径全部走原生 async 存储端口；剩余 `block_on` 仅 `pg-runtime::startup_block_on`（启动/schema 守卫）、`mcp` stdio 同步入口、测试/示例与 FFI 运行时边界。B2 桌面单路径：`AppState` 只持有进程内唯一 `client_core::Session`，发送/接收/持久 outbox/补发全部由 Session 负责，旧 `messages.db`/outbox/接收泵已删除，Session 未就绪 fail-closed 无回退。B3 移动端 `SecretStore`（Android Keystore/iOS Keychain）接入 Rust `Secrets` seam；Android GitHub runner 真实构建三 ABI `.so`、263 个 JVM 单测、42,475,771 字节 debug APK（sha256 `a1e4d5fa…`）；iOS Swift 壳因 Linux 环境无 Xcode/macOS 只能跑静态守卫与绑定校验（`build-rust.sh` 在 Linux fail-closed），无真机/签名证据，`SECRETS-OS-BACKED`/`MOBILE-NATIVE-SHELLS`/`MOBILE-DEVICE-EVIDENCE` 保持 open。生产 PG 拓扑/备份窗口与 coturn 公网 NAT/TLS 仅保留配置/模板与预检脚本，尚未公网签收。
- **HTTP 成员快照路径已去同步桥（2026-12-29 部分收口）**：社区入群/建频道/踢人、群建群/拉人/踢人/退群、邀请 token 直入群与入群审批通过的 HTTP handler 改用 `PendingMemberSnapshot` 快照任务，在 async handler 中直接 `.await` 信箱端口（`reset_member_snapshot`），不再从请求路径经 `block_on_message_port` 同步等待；同步 API 包装也已统一 `.await` 信箱端口，生产与同步路径不再经 `block_on_message_port`。新增 `crates/platform/tests/mailbox_members.rs::http_membership_mutations_refresh_mailbox_snapshot` 覆盖各 HTTP 变更后快照一致；账户注销清理在同一事务内收集剩余群/频道成员并提交后 `.await` 重置信箱快照（`account_deletion_resets_group_and_channel_mailbox_snapshots`），注销用户不再残留在扇出名单；HTTP/同步删除频道后也会清空该频道的信箱成员快照（`deleting_channel_clears_its_mailbox_snapshot`）。
- `server/src` 中 `spawn_blocking` 仅剩显式 CPU/OS 阻塞边界（二维码图像解码、小程序引擎、本地 SQLite/归档 stores、截图/转码等），不用于 PG 请求路径；`crates/platform/src/storage.rs` 请求路径已无 `block_on`。
- **部署链路与本地真实 PG 演练（2026-12-26）**：`docker-compose.yml`、`containers/server/compose.prod.yml`、`deploy/production/wxlike.env.example` 已暴露 `WXLIKE_STORAGE`/`WXLIKE_PG_URL`（PG 当前仍需 `WXLIKE_PG_PARTIAL_OPT_IN=1`，compose healthcheck 改为 `/ready`）；`backup.sh` 支持 SQLite 与 PG `pg_dump --format=custom`，`pg-backup.sh`（`pg_basebackup` + `pg_verifybackup`）与 `pg-restore-drill.sh` 已在本机真实 PostgreSQL 14.25 实跑通过，并修复了 `pg-basebackup` manifest 布尔序列化 bug 与恢复脚本 `psql` 参数 bug；`scripts/pg_pitr_drill.sh`、`scripts/pg_failover_drill.sh`（流复制主备故障切换，RTO 575ms）、`scripts/pg_rollback_drill.sh`（逻辑回滚，RTO 159ms）与 `scripts/pg_stop_write_window.sh` 均实跑通过；两个真实 server 实例并发启动/跨实例身份-关系-消息读写的非生产演练也通过（修复启动 DDL 死锁，`docs/ops/pg-multi-instance-drill.md`）。生产拓扑/生产备份窗口的 DBA/ops 签收仍未完成，`docs/ops/pg-cutover-runbook.md` 仍不是已签收的生产割接记录。
- **MqHub 运行时隔离已收口（A3，2026-12-28）**：`#735` 曾在 `seq_concurrency_api` 中用串行锁并把 Tokio `worker_threads` 4→8 掩盖同步 DB 饥饿；A3 已把生产热路径上的同步调用全部移出 Tokio worker：`server/src/stack/hub.rs`（设备/策略/规则/群成员）、`server/src/history/mod.rs` 的 token 查询、`crates/net/src/mq_hub/{handshake,session}.rs` 的认证与逐帧吊销检查、`crates/net/src/offline.rs` 的 SQLite 离线队列全部 `spawn_blocking`（`JoinError` 按原 fail-open/fail-closed 语义处理，不静默吞错）；`seq_concurrency_api` 删除 `SERIAL_TEST_LOCK` 并恢复 4 worker，新增跨平台端到端投递预算 p95≤10s / p99≤15s（GitHub windows-latest 首轮 50 路并发实测 p95=5.56s，预算留出 Windows 文件 SQLite 落盘抖动余量，但仍远低于 worker 饿死时的 60s 请求超时/挂死），超预算直接测试失败。本地 2026-12-28 实跑（debug，文件 SQLite 同步后端）：50 路并发 n=50 p95=265ms p99=270ms max=270ms；单发送者 50 路节流 n=19 p95=165ms p99=165ms max=165ms，原有连续 seq / HTTP 历史与推送集合一致 / 19 放行+31 个 429 断言全部保留，`2 passed; 0 failed`（详见 `docs/bench/a3_mqhub_concurrency.md`）。

**判断**：代码侧节点本地 sidecar（媒体对象字节、历史归档、搜索、离线、视频、投递 outbox）已全部 PG 闭环，消息端口与连接池也已闭环（组合根显式 1 个共享 `PgPool`）；A2 请求路径已迁原生 async 存储端口，旧同步桥已删除。2026-12-26 已在本机真实 PostgreSQL 14 完成恢复/PITR/主备切换/逻辑回滚/停写窗口演练；剩余 blocker 仅生产拓扑与备份窗口签收（非代码），因此仍不能宣称 PG 已是生产唯一库。

## 4. 客户端：共享核心已建，但生产应用大多绕开

| 层/应用 | 实时传输 | 协议/循环 | 是否用 `client-core::EventSource` |
| --- | --- | --- | --- |
| 桌面 `ui/desktop-core` | 直连 QUIC v3（`Client::connect_verified` + TOFU，`ClientHello{device_id:"desktop-tauri", protocol:3}` + `Hello`→`HelloAck`+`Auth`；建连后 `Subscribe{["conv:*"]}` + 按本地游标逐会话 `Resume`） | `client_core::Session` 单一驱动事件订阅/持久 outbox/重连补发（共享 `EventSource`） | 是；`AppState` 只持有进程内唯一 `client_core::Session` 与 `client.db`，旧 `messages.db`/outbox/接收泵已删除 |
| 浏览器/WASM `crates/client-web` | `web_sys::WebSocket` `/ws` | wire v3（`ClientHello protocol 3` + `Subscribe` + 按会话 `Resume`）；回调入队后 `Waker` 直接唤醒 `next()`，无定时轮询（2026-12-25） | 是 |
| FFI `WxlikeClient`（唯一移动内核） | `tokio-tungstenite` `/ws`，经 `transport-client::spawn_realtime` | **2026-12-25 已切 protocol v3**：`ClientHello{device_id, protocol:3}` + `Hello{token}`→`HelloAck`/`Auth`→`Subscribe`→按会话游标 `Resume`；`EventSink` 每 sink 有界队列分发；Android/iOS 登录后 `startRealtime` 已接线 | 是 |
| 桌面通话 | 无本地媒体循环（`ui/src-tauri/src/callrtc` 已删除，`wxlike-rtc` 依赖已移除） | 仅 `desktop-core` 的 `call.*` HTTP 控制面动作转发到服务端 `/api/call/*` | 不适用 |

**关键事实**

- `QuicEventSource` 已在 `client-native`/`transport-client` 提供；桌面 `AppState` 持有进程内唯一 `client_core::Session`，入站事件由 `Session::subscribe` 驱动、出站/补发/重连全由 Session 负责（B2 单路径完成，旧自建接收泵/ outbox 线程已删除）。`SendFlightGate` 因无生产调用方已在 HEAD 删除（`crates/client-core/src/outbox_kernel.rs:17-21`）；FFI 发送路径的粗粒度 `send_lock: Mutex<()>` 也已在 2026-12-26 退役，改为会话级读/写屏障（发送持读锁可并发、登出清空持写锁）+ 按 outbox `task_id` 的 Weak 表发送闸（同任务互斥、不同任务不串行）。
- **2026-12-25 移动单核收口已完成**：`crates/ffi/src/core_handle/`、`CoreHandle`/`SecretsCallback` 导出与相关测试全部删除，`EventSink`/`Sinks` 抽到根 `events.rs`；iOS 删除 `CoreGateway.swift`/`ActionCatalog.swift` 与旧帧模型，只打开 `WxlikeClient` 和唯一 `wxlike-client/wxlike.db`（启动时清理旧 `wxlike-core`）；Android 清掉 `CoreFailure` 的 `CoreHandle.dispatch` 分支。
- 两端均已注册 `EventSink`（`subscribeEvents`）并在登录/恢复凭证后调用 `startRealtime()`（protocol v3，断线自动重连）；`WxlikeClient` 新增类型化 `groupCreate/groupRename/groupInfo`（`POST /api/groups` + `Idempotency-Key`、`PUT/GET /api/groups/{id}`），Android `GroupManagePolicy` 恒可用，`CoreRepository` 有真实封装。
- Android 独立 `SessionRefreshCoordinator` 已于 #685 删除，401 静默续期改为 `SessionRequestRetry`/`SessionRestoreCoordinator` 经 `SessionRefreshTrigger` 调用 FFI `refresh_session()`（单飞/代数/轮换状态机在 `crates/client-core::refresh_kernel` + `crates/ffi/src/client/session_refresh.rs`）；服务端 `wxlike-push` 已按平台路由：Android→FCM HTTP v1、iOS→APNs（`WXLIKE_APNS_*` 提供 .p8/KeyID/TeamID/BundleID，ES256 JWT 本地签发缓存，HTTP/2 经镜像内 curl，缺凭据回落 Noop，payload 仅发送者/会话 id）；2026-12-26 壳侧也已接：Android `WxlikeFirebaseMessagingService` 获取/刷新 FCM token 并经 `AppContainer.submitPushToken` → FFI `registerPushToken(platform="android")`，高优先级 data 消息在壳内展示本地通知（Android 13+ 动态申请通知权限；Firebase 由 `WXLIKE_FCM_APP_ID/API_KEY/PROJECT_ID/SENDER_ID` 构建注入、缺省不初始化）；iOS `AppDelegate` 注册 APNs（platform=ios）并用 PushKit（platform=ios_voip，服务端 APNs VoIP 路由 `<topic>.voip` / `apns-push-type: voip`）驱动 CallKit 来电上报，接听/挂断回调留给媒体层（未设置接听处理器时 `fail()` 不假装接通）；2026-12-27 iOS 壳补齐 Keychain 会话凭据持久化：登录写入 Keychain、冷启动经 FFI `set_session_credentials` 恢复三槽、access 过期走 FFI `refresh_session` 并回写新凭证、退出清理，失败经 `sessionPersistenceError` 在连接页如实展示；业务网关新增 `runAuthorized` 对等 Android `SessionRequestRetry`：首次 401 → FFI `refresh_session()`（Rust 单飞/轮换）→ 新凭证覆盖写回 Keychain → 原调用重试恰好一次，瞬时失败保留凭证并抛临时不可用，`logout_required` 清 Keychain 条目后上抛 401（静态守卫通过，未做 Xcode 编译/真机）。仍缺：iOS 真实 Xcode 编译/签名/真机证据、真机 FCM/APNs 凭据与端到端推送/CallKit 实机验收、客户端 LiveKit 媒体接入；`MOBILE-NATIVE-SHELLS` 保持 open（发布仍 unsupported）。
- UniFFI 工程风险仍在：`crates/ffi/regenerate.sh` 产出的 cdylib 约 162 MB（4 核约 10+ 分钟）并竞争 Cargo `target/` 锁；`apps/mobile-android/.gitignore` 仍忽略 `app/src/main/jniLibs/**/*.so`，但 Gradle `preBuild` 已挂 `checkNativeLibs`（2026-12-25），缺任一 ABI 的 `.so` 时在打包前直接失败并提示 `build-android-so.sh`，不再产出运行时 `UnsatisfiedLinkError` 的 APK；CI `mobile-android` 强制三 ABI 构建、拷入并校验 APK 内 `libwxlike_ffi.so`；剩余 release 签名链与真机证据。
- 发送/幂等：桌面带 `idempotency_key` 的五类消息（text/image/voice/file/sticker）统一走 HTTP `POST /api/conv/{conv}/send` 幂等发送（服务端支持 file/sticker 并校验媒体归属、大小/digest、sticker 图片类型）；HTTP 传输失败先同键重放确认，仍不可达才用同一 key 派生的 `messaging_quic_fallback_msg_id(key,user,conv)=sha256(key|user|conv)[..16]`（与服务端 `idempotent_msg_id` 一致）回退 QUIC，跨通道同键不产生重复消息；服务端明确拒绝不回退。无幂等键的直发已移除：`act_messaging_send` 用 `messaging_effective_key` 规整请求键（缺失时由 conv_id + client_msg_id 派生，两者皆空直接拒绝），五类消息全部走同一幂等路径。本地回显按 kind 构造 voice/file/sticker 的 `MsgBody::Custom`，与 QUIC 回显同形。Web 端 `WebSocketEvents` 已由“20ms 轮询队列”改为回调 `Waker` 推送唤醒，保持 wire v3 与按会话 `Resume`；桌面接收泵已走共享 `QuicEventSource` 并发送 `Subscribe`/`Resume`，`AppState` 已持有进程内 `client_core::Session` 并让五类带幂等键 HTTP 发送优先走 Session，旧 messages.db/outbox/接收泵已删除，桌面发送/接收/补发统一经 `client_core::Session`（B2 单路径完成）。`SendFlightGate` 已因无生产调用方在 HEAD 删除（剩余 `Mutex<()>` 粗锁在 FFI）。

## 5. 通话（RTC）：单一 `/api/call/*` + 实时 `call.signal` 通知 + LiveKit SFU/TURN

- `crates/platform/src/call/` 是唯一通话 HTTP API 入口：`mod.rs::routes()` 合并多人房间 `room.rs`（`/api/call/{conv}/*`）与 1v1 会话 `signaling.rs`（`/api/call/invite`、`/api/call/session/{id}`、`/api/call/{id}/accept|decline|hangup`、`/api/call/ice`），组合根只挂一次 `call::routes()`（2026-12-26）；1v1 详情已从 `cs_` 前缀分派拆为独立路由，不再有一个 handler 走两种状态。**2026-12-26 实时信令收敛**：1v1 `invite/accept/decline/hangup` 提交成功后经 `Platform::emit` 发瞬态 `call.signal` 信封，MqHub 把 `typing/rtc-signal/call.signal/live.*` 全部走在线直投分支（不归档、不占会话 seq、不为离线用户停放）；desktop-core 将 `call.signal` 映射为独立 UI 事件（不产生消息气泡/未读），desktop-web `CallPanelModal` 订阅 `call.signal` 刷新房间状态并删除 4s HTTP 轮询；房间 `/api/call/{conv}/signal` 队列接口仅为兼容保留、不再被桌面轮询。剩余：公网 coturn/NAT 部署验收。LiveKit 服务端已接线（见下），desktop-web 已接 `livekit-client` SDK 入房/重连，compose rtc profile 提供 SFU/coturn 编排。
- 桌面 `ui/src-tauri/src/callrtc` 死引擎已于 2026-12-25 整体删除（专用 OS 线程、10ms UDP/str0m、300ms HTTP 信令轮询及 `call://rtc` 死事件随之消失）；`ui/src-tauri` 与 `ui/desktop-core` 均移除 `wxlike-rtc` 依赖和 `audio` feature，`store_orphan_events.rs` 守卫断言 `callrtc/` 不得回流。桌面仅保留 `core_bridge::call::*` 对服务端 `/api/call/*` 的 HTTP 控制面转发。
- **2026-12-26 LiveKit 服务端接线**：`Platform` 持有 `EngineGate` 与 LiveKit 签发配置，房间创建改用 `Room::through_gate`（不再绕过单一在线引擎闸）；`WXLIKE_RTC_ENGINE=livekit` 时要求 `WXLIKE_LIVEKIT_URL/API_KEY/API_SECRET` 齐全（缺失 fail-closed），新增 `POST /api/call/{conv}/livekit-token`（成员校验 → `member_command` 落设备席位 → `prepare_access` 六道裁决 → 服务端签 JWT，服务端静音降级 `canPublish=false`；str0m 房间明确 409 拒绝，不混用引擎）。默认仍为 `WXLIKE_RTC_ENGINE=str0m` 兼容画像，生产需显式切 `livekit`；2026-12-26 在真实 `livekit-server 1.14.1` + `livekit-client@2.26.3` 浏览器端完成弱网（120ms±60ms 抖动、8% 丢包：jitter 0.051s、packetsLost 19、FPS 20→7→20）与 30s 断网重连演练，并验证内嵌 TURN 签发凭据可分配 `typ relay` 候选（`docs/ops/rtc-weaknet-drill.md`）；`RTC-WEAK-NET` 关闭。剩余：公网 coturn/NAT 部署验收。

## 6. 运维、安全与生命周期

- **启动/探针（2026-12-25 关闭）**：新增 `GET /ready`（`server/src/feature_apps.rs`），同时探测数据库（SQLite `SELECT 1` / PG 共享池 `health()`）与 MQ hub（`HubHandle::is_ready()`，优雅关停开始即摘流）；任一失败返回 503 并给出 `database`/`mq` 分项；`server/tests/readiness.rs` 2 测试、`graceful_shutdown` 3 测试通过。`READINESS-ENDPOINT` 已关闭。
- **可观测（2026-12-25 关闭）**：`crates/api/src/trace.rs` 的最外层 `trace_context` 中间件接受/生成 `x-request-id`（`x-trace-id` 亦可），放入 `tracing` 的 `http_request` span，响应头回写 `x-request-id`，非 2xx JSON 错误信封注入同一 `trace_id`；`crates/api` 4 个单测 + `server/tests/readiness.rs` 覆盖错误信封同 id。`OBS-TRACE-ID` 已关闭。
- **密钥（桌面 OS 后端已实跑，移动端仅壳侧持久化）**：`NativeCore::open` 默认改用 `OsSecrets`（OS keyring 优先，Linux 无 D-Bus 快速跳过，AEAD `secrets-file.json` 加密兜底，不再写明文 `secrets.tsv`）；`OsSecrets` 实现 Rust `Secrets` 端口（二进制用 `hex:` 编码），单测证明缓存密钥写入 OS keyring 而非明文文件；桌面 `core_bridge` 同用 `OsSecrets`，`secrets_os_backed` 为运行时探测。2026-12-27 起桌面密钥改走 keyring-core + 各平台 store（Linux zbus-secret-service-keyring-store 2 → zbus 6.9.0 修复 RUSTSEC-2026-0724，macOS/Windows 仍用原生 Keychain/Credential Manager），macOS Keychain / Windows Credential Manager 真实往返测试在 GitHub runner 通过（run 51948407734 / 51961696309，见 `docs/ops/secrets-os-backed.md`），并加了 3 秒超时降级保护锁链场景。Android Keystore 与 iOS Keychain（2026-12-27 补齐会话凭据加密落盘、冷启动恢复、过期经 FFI 续期回写）已通过 UniFFI `SecretStore` 接入 Rust `Secrets` seam；无移动真机/runner 证据（Android CI 真实 debug APK 构建已过，iOS 仍缺 macOS/Xcode 构建），`SECRETS-OS-BACKED` 保持 open。
- **MqHub 生命周期（2026-12-25 完成）**：删除 `MqHub::leak()`/`HubLease`；`MqHub::shutdown_with_grace` 注销路由 → 取消 accept 循环 → 关闭连接 `TaskTracker` 并等待存活连接泵退出（有 grace 超时，超时后 abort）→ 关闭 endpoint；`Stack::shutdown` 在 HTTP 排空后按剩余预算关闭 hub。`server/tests/graceful_shutdown.rs` 覆盖 SIGTERM 退出 0 与停止接受连接。
- **多实例（2026-12-25 代码闭环，2026-12-26 本地真实 PG 演练通过）**：媒体对象字节已入 PG `media.media_object_blob`（`PgObjectStore`），不再写节点本地对象目录；上传暂存/转码工作目录仍为节点级 scratch（进行中上传需会话粘滞，不影响已发布对象跨实例读取）。本地 PG14 已完成物理恢复/PITR/流复制主备切换/逻辑回滚/停写窗口实跑；生产环境 DBA/ops 签收仍待完成。
- **桌面宿主例外面已清零（2026-12-26）**：`ui/src-tauri/src/lib.rs` 的 `generate_handler!` 只注册 `core_dispatch`/`core_subscribe`/`core_capabilities`，不再有任何 raw IPC；`ci/jobs/tests/test_ci.py` 的 `NATIVE_PLATFORM_COMMANDS` 为空集合并由双向 README 守卫钉死。原 `win_control`/`win_state` 的窗口控制（含存档、两档尺寸策略、锁定态白名单与全部窗口动作）已迁入 `ui/desktop-core/src/core_bridge/platform/{win_control,win_size}.rs`，经 `platform.window.control` action 暴露；原 `mac_prefs`/`mac_set_appearance`/`mac_set_badge`/`mac_focus_window` 已迁入 `platform.mac.*` action 与 `CoreState.mac_prefs`。desktop-web 的 `win/bridge.ts`、`win/macos/host.ts`、`win/theme.tsx`、`win/shell.tsx` 全部改走 typed CoreClient；`ui/src-tauri/src/win.rs`、`win/gate.rs`、`win_size.rs` 已删除。
- **桌面通知依赖去 zbus 5（2026-12-27）**：`ui/src-tauri`/`ui/desktop-core` 移除 `tauri-plugin-notification 2.x`（其固定 `zbus 5.19.0`，命中 `RUSTSEC-2026-0724` 且无修复版），`platform.notification.permission/request` 保持桌面 `granted` 语义，`platform.notification.show` 改为直接调用 `notify-rust 4.19`（`zbus 6.9.0`），`capabilities/default.json` 去掉 `notification:default`。
- **Tauri/glib 告警已关闭（2026-12-25）**：`ui/src-tauri/Cargo.toml`/`Cargo.lock` 为 tauri 2.13.1、gtk 0.19.0、glib 0.22.11（高于 `RUSTSEC-2024-0429` 修复线 0.20.0）；`ci/jobs/policy/known-gaps.json` 的 `OLD-UI-RETIREMENT` evidence 与 `security/advisory-policy/advisories.json` 已同步更新，不再把该公告列为 Linux 桌面风险。

## 7. 仓库体量、门禁与流程

- 受跟踪文件 **3,178**，workspace **45** 个 crate（新增 `crates/pg-runtime` 作为唯一 PG 池/runtime 所有者）；2026-12-25 已删 `archive/`（flutter-mobile/sfu/server）、Dart 生成器与产物（`.dart` 0 个）、`artifacts/agent-reports` 90 个文件及 3 个已提交旧 zip；2026-12-29 清掉旧交付目录 `docs/full-platform-delivery` 49 个文件，契约检查与 CI 门禁改指向 `composition/entry_seed.csv` 和当前架构文档。
- 20+ 静态守卫能抓局部回归（生产 unwrap/expect 0、ffi 零 axum、ADR-28 局部范围、native-shell 前向闸），但**抓不到“子系统通过单测/门禁却从未接入生产”**：`QuicEventSource`、`WxlikeClient.start_realtime`、LiveKit sidecar 都是例子；`batch/684-3b5` 只过静态门禁且未编译/未测试，不能按完成计。
- **质量门禁策略（2026-12-25 重构期）**：`scripts/quality-gate.py` 中所有代码形态/复杂度/体量/里程碑指标统一只输出警告（`!`），不再阻断；硬阻断只保留不变量守卫（依赖图/分层/孤儿、`unwrap/expect=0`、`.inc=0`、FFI 导出面、契约权威源）。`--strict`/`--trend-strict` 保留为兼容参数，不再把任何指标变成退出码 1；指标阈值仍保留用于趋势展示，重构期不再据此机械拆分。
- **CI 移动门禁现状（校正旧说法）**：`mobile-android` 已在 `required-checks.json` 与 `gate.needs`，当 `select.mobile=true`（`crates/ffi/**`、`apps/mobile-android/**`、`apps/mobile-ios/**`）或 `full_tier=true` 时运行，并硬断言 debug APK 内三 ABI 的 `libwxlike_ffi.so`；`mobile-ios` 只有非阻断契约/静态预检（不在 `gate.needs`，macOS 构建步骤在非 macOS/缺 Xcode 时 skip）。只改 `server/**` 不触发 `mobile=true`，仍可能在 quick PR 中跳过移动端编译验证。
- **外部阻塞口径**：2026-12-25 已切换到含 `workflow` scope 的账号 token（验证 scopes 包含 `repo`、`workflow` 等），`.github/workflows/**` 可直接推送，不再需要域主代推；真实外部项仍是签名证书、真机/TCC、runner 容量与产品决策。
- `known-gaps` 4 个 open（`G00-04-PG`、`MOBILE-DEVICE-EVIDENCE`、`SECRETS-OS-BACKED`、`MOBILE-NATIVE-SHELLS`；`READINESS-ENDPOINT`、`OBS-TRACE-ID`、`DART-BINDGEN-RETIRED`、`OLD-UI-RETIREMENT`、`RTC-WEAK-NET` closed）；PR #736 为本分支载体，`#683` CLOSED、`#684` OPEN、`#668` OPEN（OPEN issue 数量不在此固化）。`docs/parallel-tracks.md` 的“新增 crate 优先”旧规则已于本次文档清理废止（见 [roadmap.md](roadmap.md)）。

## 8. 根因：为什么双轨一直存在

1. **旧并行规则优化“互不冲突的新增”，不优化“改热点并删除旧轨”**：`docs/parallel-tracks.md` 原文写明“能开新 crate 就别往既有文件里塞”，热点文件（`platform/lib.rs`、`server/src/lib.rs`、`mq_hub/`、`storage.rs`、`client-core`）被避开，45 个 crate 与多套适配器由此增长。
2. **计划本身多轨**：旧 `10-migration-roadmap.md`（0.4.3 基线）、“域切片” `#668`、RFC `#571` 两个方向、`parallel-tracks.md` 同时存在，执行者可以对每套规则各取所需，却没有人对最终架构收敛负责。
3. **“零回归渐进”没有硬切换与删除期限**：PG 移植期间 SQLite 保默认，迫使每域双后端并催生 `PostgresPool` 同步桥；桥一建就被同步调用方依赖成永久承重墙。
4. **范围过载**：IM、E2EE、朋友圈、视频、直播、钱包/电商、小程序、RTC、管理、四端并行，串行的集成/删除瓶颈被饿死。
5. **门禁奖励拆分而非删除**：文件/函数行数门禁诱发机械拆文件与包装层，未度量“双轨数/生产调用点数”。
6. **外部阻塞被当成长期借口**：签名证书、真机与 runner 容量仍真实；`workflow` scope 已于 2026-12-25 恢复，但签名证书、真机与 runner 容量仍不应成为业务代码/测试收口停摆的借口。

## 9. 已核对的“易误读口径”

- 旧文档中的 `57.7%` 双轨债是 0.4.3 基线 `9fe3a6d` 的审计数字，不是 HEAD 的实时统计；双轨结构仍存在，但当前度量用本文可复核计数。
- README 曾写“18 个职责组、100 张任务卡”，不是 18 个 workflow；当前 `.github/workflows` 为 7 个文件（`ci.yml` 27 个 job）。
- `SendFlightGate` 已删除；`call://rtc` 已冻结/不再发射；**Android 与 iOS 现在都已是 `WxlikeClient` 单核单库**，`CoreHandle` 已不存在；wire v3 已在 `transport-client`（含 QUIC `Client`）/FFI/Web 落地，服务端 v2 `Hello` 已退役。
- `docs/security/*`、`docs/patches/*` 中引用的旧 Phase 1 架构审计 00–11 已不再存在于现行文档树；它们只是历史证据引用，现行结论以本文与 [roadmap.md](roadmap.md) 为准。

## 10. 对《Synchronous SQLite Code vs. Async PostgreSQL》问题清单的核对（2026-12-25）

| # | 附件条目 | 核对结果（基线 `7732bea8`） |
| --- | --- | --- |
| 1 | 同步 SQLite 代码 vs 异步 PostgreSQL / 专属 runtime 桥 | **已收口（2027-01-01）**：生产 PG 池统一到 `crates/pg-runtime::SharedPg`（组合根显式注入）；请求路径迁到统一原生 async 存储端口，旧同步桥/`StorageSqlExec`/`legacy_sync` 清零；`block_on` 仅剩启动/schema 守卫、MCP stdio、测试/FFI 边界 |
| 2 | SQLite 默认 vs 多实例 PG 割接 | **代码侧基本收口 + 本地真实 PG 演练通过**：消息信箱端口已补齐，媒体对象字节已入 PG `media.media_object_blob`（`migrations/0009` + `PgObjectStore`），`pg_stack_blockers()` 仅保留生产拓扑/备份窗口签收项（同步桥已收口）；`docker-compose.yml`/`containers/server/compose.prod.yml`/`deploy/production/wxlike.env.example` 已补 `WXLIKE_STORAGE`/`WXLIKE_PG_URL`，`backup.sh`/`pg-backup.sh`/`pg-restore-drill.sh` 已在本机 PG14 实跑，`pg_pitr_drill.sh`/`pg_failover_drill.sh`/`pg_rollback_drill.sh`/`pg_stop_write_window.sh` 全部通过（生产签收待做） |
| 3 | UniFFI + 移动工具链现实 | **主要问题已在 PR #736 修复，关键 CI job 已绿**；`CoreHandle`/Dart/Flutter 归档已删除，Android/iOS 均为 `WxlikeClient` 单核单库并接 wire v3 实时，群管理有类型化 FFI，Android Gradle `preBuild` 已加 `.so` 缺库预检；剩余真实签名/真机证据与推送 |
| 4 | HTTP + QUIC 双通道 / 幂等 | **部分收口**：带幂等键的五类消息已统一 HTTP 幂等 + 同键重放/同键 QUIC 回退，跨通道不重复；无键直发已移除（全部消息必须带有效幂等键，缺失请求键时由 conv_id+client_msg_id 派生，否则拒绝），桌面接收已走共享 `QuicEventSource` 并发送 `Subscribe`/`Resume`，`AppState` 已持有进程内 `client_core::Session`，发送/接收/补发统一经 Session（B2 单路径完成，旧 messages.db/outbox/接收泵已删除）；本地存储唯一性已下沉到统一 schema v2 的部分唯一索引（`idx_local_messages_conv_msg_uniq`，ADR-004），桌面 `LocalStore::append` 依赖 DB `ON CONFLICT DO NOTHING` 并由跨连接回归测试覆盖；v2 `Hello` 握手与 v2 控制帧分支已于 2026-12-25 删除，所有传输统一 v3 握手。`SendFlightGate` 已因无生产调用方在 HEAD 删除，FFI 发送侧改为会话读写屏障 + 按任务发送闸（不再有全局串行锁）；桌面 `NativeCore::open` 已改用 `OsSecrets`（keyring 优先 + AEAD 文件兜底），不再默认 `FileSecrets` 明文 `secrets.tsv` |
| 5 | str0m vs LiveKit SFU | **服务端接线完成，端到端仍部分**：`/api/call/*` 已合并到单一 `call::routes()`（1v1 详情拆为 `/api/call/session/{id}`）；2026-12-26 接入 `EngineGate` + `Room::through_gate` 与 `POST /api/call/{conv}/livekit-token`（成员/设备席位/`prepare_access`/JWT 签发/静音降级，`WXLIKE_RTC_ENGINE=livekit` 三件套 fail-closed）；1v1 状态变更经 MqHub 瞬态 `call.signal` 直投，desktop-web 已删 4s 轮询改为事件刷新；desktop-web SDK/真实 SFU 弱网重连演练已完成（`RTC-WEAK-NET` 2026-12-26 关闭），剩余公网 coturn/NAT 部署验收；桌面 `callrtc` 死引擎已于 2026-12-25 删除，不再链接 `wxlike-rtc` |
| 6 | 单 IPC / Tauri 原生 API / 上游告警 | **零 raw IPC 已达成，告警台账已更新**；窗口控制与 `mac_*` 已收进 `platform.window.control` / `platform.mac.*` action，`NATIVE_PLATFORM_COMMANDS` 为空集合；desktop-web 功能对等已于 2026-12-26 补齐（calls/secret chat/local history/wallet/redpacket/video/favorites/session management），`OLD-UI-RETIREMENT` 关闭；实际 Tauri 2.13.1、gtk 0.19.0、glib 0.22.11 已高于修复线，`known-gaps.json` 与 `advisories.json` 已同步，不再引用 Tauri 2.12.7 + glib 0.18.5 的 `RUSTSEC-2024-0429` |
| 7 | 并行轨道文件所有权 / 门禁奖励拆分 | **诊断成立，规则已废止**；`parallel-tracks.md` 已改为废止声明、旧“新增 crate 优先”规则失效；57.7% 是 0.4.3 基线 `9fe3a6d` 的旧审计数字，不能作为 HEAD 指标 |
| 8 | CI / token / 签名阻塞 | **token 已恢复 workflow scope**（2026-12-25 验证，工作流文件可直接推送）；`mobile-android` 已在 `required-checks.json` 与 `gate.needs` 且校验三 ABI APK，只有 `mobile-ios` 是非阻断且不在 `gate.needs`；签名证书、真机证据、runner 容量仍真实；仅改 `server/**` 不触发 `mobile=true` 的残余风险仍在 |

> 附件的旧文档引用（`00-summary.md`、`08-target-architecture.md`、`10-migration-roadmap.md`、`11-external-blockers.md`、`parallel-tracks.md`）已随本次文档收口失效，现行依据只保留本文与 [roadmap.md](roadmap.md)。

## 11. Plan B 硬约束（不可绕过，取代"服务端长期保留 SQLite 默认"的隐式偏移）

> 来源：架构 RFC `#668` 的 Plan B 严格收敛路线，Wave B0 见 `#737`。以下四条是后续所有 PR 的不变量；任何收口方案不得违反，也不得以"渐进兼容"为由长期保留旧轨。

1. **服务端最终 PG-only**：生产服务端唯一数据库是 PostgreSQL；**禁止新增**服务端 SQLite 代码、第二套服务端 SQL 方言，或新的 SQL 字符串改写器。现存服务端 SQLite 仅退到本地单节点开发与测试，随 Plan B 推进退出生产路径。
2. **旧存储层为待删除对象**：`crates/sqlstore` 以及 `crates/platform/src/storage/port.rs`、`crates/platform/src/storage/pg_upsert.rs` 均是 Plan B 的待删除对象；新代码不得再向这些旧桥/旧方言层接线。
3. **桌面 `core_bridge` 必须解散**：`ui/desktop-core/src/core_bridge/` 要逐步解散进 `client-core`，最终删除整个 `ui/desktop-core/`；桌面不得长期平行保留第二套桌面核心。
4. **门禁保持反 Goodhart**：保留 `SMALL_CHANGE_MAX_LINES = 5000`（`ci/jobs/build/select_targets.py`）作为快车道行数阈值；`quality-gate.py` 的代码形态/复杂度/体量/风格指标保持**纯观测**（warning，不阻断），硬阻断只留给行为与安全不变量（见 `#657`）。不得为过门禁机械拆文件、加 wrapper、写假默认值或放宽守卫。
