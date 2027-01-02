# 架构收敛路线图（方向与验收参考）

> 生效：2027-01-02｜基线：`origin/main @ cfc475aa`｜状态文档：[current-state.md](current-state.md)
>
> 本文记录方向、候选工作项和“怎么判断真的完成”，**不是审批清单、开工许可或串行闸门**。旧 `docs/architecture/10-migration-roadmap.md`、`docs/parallel-tracks.md` 的轨道规则，以及把 RFC `#571` 两个方向当作并行施工图的读法已废止（`#571` 作为设计讨论留在 GitHub issue）。事实变化时更新 current-state，方向变化时直接改本文即可。Plan B 硬约束见 §0.1。

## 0. 工作原则（只保留少量真正重要的）

1. **一个边界最终只有一条生产链路**：同一职责不要让两套实现长期都接生产。可以新建模块、crate、适配器或过渡层，但引入替代实现时要说清楚旧路径怎么退场（同一 PR 或后续 issue 均可），并有人跟进到完成；不以删除行数/文件数作为唯一进度。
2. **用事实判断完成**：生产入口真实调用、旧路径的生产调用点归零或有明确退场条件、对应测试/CI/运行证据成立。拆文件、加 wrapper、新增 crate 本身既不加分也不扣分；必要的拆分和适配器可以存在，只要不是用来逃避接口收敛。
3. **共享热点直接改**：需要改共享文件就直接改共享文件，通过小批量 PR 和正常 review 解决冲突。不设“热点文件单 owner 串行”或“禁止触碰”，也不要为了避开冲突复制一套平行实现。旧 `parallel-tracks.md` 的“新增 crate 优先”规则已废止。
4. **允许并行与探索，不冻结功能**：阶段编号用于讨论和排优先级，不是准入门槛。独立功能、原型、体验/性能优化可以随时推进，只要不把临时方案变成新的第二套生产标准；如果依赖尚未统一的边界，先做接口决策或隔离实验。技术底线仍然有效：fail-closed、迁移可回滚、真机/外部证据不造假。
5. **文档是地图不是审批机关**：PR 不必绑定某个 Phase 或条目；路线、优先级和拆分方式可以随现实调整，直接更新本文或 current-state/issue 即可。

## 0.1 Plan B 硬约束（严格收敛，不可绕过）

> RFC `#668` 的 Plan B 路线（Wave B0–B3，`#737`–`#741`）。以下四条取代旧的"服务端长期保留 SQLite 默认 + 双 SQL 改写器 + 桌面平行核心"隐式偏移；后续 PR 必须以旧轨删除、单一运行时、生产接线为完成条件。

1. **服务端最终 PG-only**：生产服务端唯一数据库是 PostgreSQL；禁止新增服务端 SQLite 代码或新的 SQL 方言字符串改写器。现存服务端 SQLite 只用于本地单节点开发与测试，随 Wave 推进退出生产路径。
2. **旧存储层待删**：`crates/sqlstore` 与 `crates/platform/src/storage/port.rs`、`crates/platform/src/storage/pg_upsert.rs` 是待删除对象；新代码不得再向这些旧桥接线。
3. **桌面核心收敛**：`ui/desktop-core/src/core_bridge/` 必须解散进 `client-core`，最终删除 `ui/desktop-core/`；桌面不保留第二套平行核心。
4. **门禁反 Goodhart**：保持 `SMALL_CHANGE_MAX_LINES = 5000`；`quality-gate.py` 的风格/形状/体量指标纯观测（warning 不阻断），硬阻断只卡行为与安全不变量（`#657`）。

## 1. Phase 0：现状与账本对齐（可与其他工作并行）

- 保持 `roadmap.md` / `current-state.md` 为现状/路线的入口；旧架构审计 `00`–`11`、旧路线 `10`、RFC 分轨 `15`/`16` 已从现行树移除（`12` 仅保留重定向；Git 历史与 issue 可追溯）。
- 重写 `#668`：列出基线计数、工作项、依赖和验收参考；`#684` 作为 Phase A2 的阻塞子项。
- 把 `batch/684-3b5 @ 7d0da2da` 归类为 **Phase A2 的未验证候选**（未编译、未测试、无 PR，不算交付）。
- 更新外部阻塞口径：`workflow scope` 已于 2026-12-25 恢复（工作流文件可直接推送），不再作为业务代码/测试收口借口；真实外部项保留（签名证书、真机/TCC、runner 容量、产品决策）。

**完成线索**：`#668` 有最新账本；没有第二份互相冲突的现行计划文档；其他工作照常推进。

## 2. Phase A：服务端单栈与稳定性

### A1 清零 PG 全栈阻塞

- ~~补齐 `MessageStorePort` 剩余路径~~（2026-12-25 完成：`sender_of`/`reset_member_snapshot`/`sync_plan`/`conversation_prefs` 已进端口，`Platform` 删除 `sqlite_mailbox`/`with_message_store`，`append_ephemeral` 死代码删除）。
- ~~关闭 media 节点本地对象字字节残留~~（2026-12-25 完成：根迁移 `migrations/0009_media_object_blob.sql` + `crates/features/media/src/store_pg.rs::PgObjectStore`，`MediaService::open_pg` 将 canonical 对象字节写入 `media.media_object_blob`；上传暂存/转码工作目录保留为节点级 scratch。`delivery_outbox` 已按 M040 迁入 PG，`GovernanceLinks` 已走共享 PG 池）。
- 完成真实多实例 PG 部署/故障切换/回滚演练并签收（当前 `pg_stack_blockers()` 唯一剩余项）。
- 对齐设备本地语义：PG 手动未读、本机删除墓碑写语义；跨实例测试覆盖。
- 目标配置：PG 是生产默认/唯一生产库；SQLite 只保留本地单节点开发与测试；生产使用 `WXLIKE_PG_PARTIAL_OPT_IN` 的路径应关闭。
- **部署链路接入 PG（配置与脚本已落，未实跑签收）**：`docker-compose.yml`、`containers/server/compose.prod.yml`、`deploy/production/wxlike.env.example` 已补 `WXLIKE_STORAGE`/`WXLIKE_PG_URL`（PG 仍需 `WXLIKE_PG_PARTIAL_OPT_IN=1`）；`deploy/production/backup.sh` 支持 PG `pg_dump --format=custom`，新增 `pg-backup.sh`（`pg_basebackup`+`pg_verifybackup`）与 `pg-restore-drill.sh`（离线校验），`deploy/runbooks/backup-restore.md` 已补 PG 口径。剩余：真实 PG/多实例环境实跑并记录 RTO/RPO，`docs/ops/pg-cutover-runbook.md` 升级为签收后的割接清单。

**验收参考**：`pg_stack_blockers()` 长度为 0；`G00-04-PG` 关闭；无 partial opt-in 时 PG 全栈可启动；多实例 PG E2E 覆盖消息/治理/媒体对象字节与元数据/离线；compose/容器/deploy 清单与备份恢复演练在真实环境通过。

### A2 单共享 PgPool + 去 sync-over-async

- ~~删除 feature 自建 `PgPoolOptions::new`/`PgPool::connect`~~（2026-12-25 完成：新增 `crates/pg-runtime::SharedPg`，按 DSN 全进程复用 1 个 `PgPool` 与 1 个同步桥 runtime；commerce、content、favorites、discovery、ledger、message archive/store、net offline、platform storage、service-catalog、server mini、video 生产请求路径全部改走共享池，生产组合根的 `PgPool` 构造只在 `crates/pg-runtime`。残留的 `PgBackend::open`（`crates/features/commerce/src/pg/mod.rs:43`）与 `PgLedgerRepo::open` 是测试/工具入口，B1.3 收进 `#[cfg(test)]` 或改由组合根注入 `SharedPg`）。~~隐式 DSN 注册表改组合根显式注入~~（2026-12-26 完成：`server/src/stack/mod.rs::prepare_stack_runtime` 只创建一次 `SharedPg` 并显式注入各域，移除按 DSN 的全局注册表；单进程 1 个 `PgPool`/1 个同步桥 runtime）。
- 2027-01-01 收口：A2 已完成 media/video/admin/commerce/platform 请求路径原生 async 存储端口迁移（旧 `StorageSqlExec`/`legacy_sync` 与同步 `block_on`/`spawn_blocking` 桥清零；剩余 `block_on` 仅启动/schema 守卫、MCP stdio、测试/FFI 边界）；B2 桌面端单路径完成（唯一 `client_core::Session`，发送/接收/持久 outbox/补发全由 Session 负责，旧 `messages.db`/outbox/接收泵删除，未就绪 fail-closed）；B3 移动端 Rust `Secrets` seam 已接 Android Keystore/iOS Keychain，Android CI 真实产出三 ABI `.so` + 263 JVM 单测 + 42,475,771 字节 debug APK，iOS 仍受 macOS/Xcode/真机证据限制；生产 PG 拓扑/备份窗口与 coturn 公网 NAT/TLS 签收仍未完成（仅配置/模板/预检脚本）。
- ~~清理生产请求路径的 `PostgresPool::block_on` / `block_in_place`；将 commerce、ledger、platform storage 以及 identity/sessions/devices/keys/recovery、relations 剩余同步 SQL（`server/src/relations_mount/repo/*`、`server/src/identity_mount/legacy/*`、`crates/platform/src/domain/identity/repo/*`）迁为 `sqlx::PgPool` 原生 async，并删除旧同步双后端代码与 `StorageSqlExec` 方言重写桥。~~（2027-01-01 完成：请求路径统一原生 async 存储端口，SQL 适配文件已改 async，旧同步桥与 `StorageSqlExec`/`legacy_sync` 清零；只保留启动/schema、MCP stdio、测试/FFI 显式同步边界。）
- ~~HTTP 成员快照路径的 sync-over-async 桥~~（2026-12-29 起收口，2027-01-01 核对同步包装也已统一 async：新增 `PendingMemberSnapshot` 快照任务，社区入群/建频道/踢人（`crates/platform/src/{communities,perms}.rs`）与群建群/拉人/踢人/退群（`server/src/relations_mount/http/groups.rs`）及邀请 token 直入群/入群审批通过（`server/src/relations_mount/http/groups_admin.rs`）的 HTTP handler 改为在 offload 内收集快照任务、`.await` 后直接调信箱端口 `reset_member_snapshot`，生产请求路径不再经 `block_on_message_port`；同步 API 路径同样 `.await` 信箱端口，残留注释已清理。回归覆盖见 `crates/platform/tests/mailbox_members.rs::http_membership_mutations_refresh_mailbox_snapshot`；账户注销清理也会在提交后重置受影响群/频道的信箱快照（`account_deletion_resets_group_and_channel_mailbox_snapshots`），删除频道后同步清空该频道快照（`deleting_channel_clears_its_mailbox_snapshot`）。
- 只保留根 `migrations/` 单一 PG 迁移链；admin SQLite 迁移只用于本地测试。

**验收参考**：生产源码 `PgPool` 构造 = 1；请求路径 `block_on` = 0；`server/src` 中为同步 DB 服务的 `spawn_blocking` 清零（或逐项登记不可消除的 OS 阻塞并说明）；identity/relations/platform 旧同步 SQL 文件删除；`cargo check/clippy/test` 与 PG 集成/迁移 job 全绿。（2027-01-01 核对：请求路径 `block_on` 仅剩启动/schema、MCP stdio、测试/FFI 边界，其余项全绿）

### A3 MqHub 运行时隔离与并发证明

- ~~MqHub 的 Tokio worker 上不应同步执行 DB/文件操作~~（2026-12-28 完成：MqHub 热路径查询全部移入 `spawn_blocking`——`server/src/stack/hub.rs` 的 `PlatformDevices`/`PlatformPolicy`（含原子 `check_and_record` + `record` + `moderate_for_send`）/`PlatformRules`/`PlatformMembership`，`server/src/history/mod.rs` 的 token 查询，`crates/net/src/mq_hub/handshake.rs` 的 Hello 认证，`crates/net/src/mq_hub/session.rs` 的逐帧吊销检查，以及 `crates/net/src/offline.rs` 的 `SqliteOffline` 全部 `OfflineStore` 方法；`JoinError` 保持原 fail-open/fail-closed 语义，panic 不静默放行）。
- ~~恢复 `#735` 中被串行化的两个 `seq_concurrency_api` 用例并发语义，移除单纯为掩盖饥饿而做的 worker 数调整~~（2026-12-28 完成：删除 `SERIAL_TEST_LOCK` 及串行守卫，两个 `#[tokio::test]` 恢复 `worker_threads = 4` 并允许测试 harness 并行执行；原 50 路并发、单发送者 19 放行/31 个 429、连续 seq 与 HTTP/推送集合一致断言未放宽）。
- ~~增加多实例/并发负载测试：50 路并发 + 同步 DB 压测下 MqHub 投递 p95/p99 与 WS/QUIC 不断流，结果写入 CI 预算~~（2026-12-28 完成：`seq_concurrency_api` 在真实起栈 + 文件 SQLite 同步后端下记录从 HTTP 发送发起到只读 watcher 收到帧的端到端延迟，新增 `DELIVERY_P95_BUDGET_MS = 10000` / `DELIVERY_P99_BUDGET_MS = 15000`（跨平台预算：GitHub windows-latest 首轮 50 路并发实跑 p95=5.56s，预算仍远低于 worker 饿死时的 60s 请求超时/挂死），超预算断言失败；原有断言全部保留。本地 debug 实跑：50 路并发 n=50 p95=265ms p99=270ms max=270ms，单发送者 50 路节流 n=19 p95=165ms p99=165ms max=165ms，`2 passed; 0 failed`，见 `docs/bench/a3_mqhub_concurrency.md`）。

**验收证据（2026-12-28）**：`cargo fmt --all -- --check` 通过；`cargo test --offline -p wxlike-server --test seq_concurrency_api -- --nocapture` 2 passed（两次 `[delivery-budget]` 打印均在预算内）、`cargo test --offline -p wxlike-net --lib` 52 passed、文档守卫 `test_docs_truth`（8）与 `test_progress_snapshot`（11）通过；生产热路径无串行测试锁、无为掩盖饥饿提高的 worker 线程数，原并发断言不改写。详见 `docs/bench/a3_mqhub_concurrency.md`。

### A4 运维与生命周期收口

- ~~`/ready`~~（2026-12-25 完成：检查 DB + MQ hub 是否在接流量，503 分项，compose healthcheck 已切换；`READINESS-ENDPOINT` 关闭）。
- ~~请求 `trace_id`~~（2026-12-25 完成：最外层中间件写入 tracing span、响应头 `x-request-id` 与非 2xx 错误信封 `trace_id`；`OBS-TRACE-ID` 关闭）。
- ~~MqHub 优雅关停~~（2026-12-25 完成：删除 `MqHub::leak()`/`HubLease`，取消 accept、关闭并等待连接 TaskTracker（带 grace 超时）、关闭 endpoint；`graceful_shutdown` 3 测试通过）。
- 桌面 OS 密钥链（Phase B 已做）：`NativeCore::open` 默认 `OsSecrets` + `Secrets` 端口单测通过；macOS Keychain / Windows Credential Manager 已在真实 runner 通过（run 51948407734 / 51961696309）。Android Keystore / iOS Keychain 已有壳侧会话凭据持久化（iOS 2026-12-27 补齐 Keychain 恢复/续期回写），但未接入 Rust `Secrets` seam 且无真机证据，`SECRETS-OS-BACKED` 保持 open。

**验收参考**：新增 `/ready` 与 `trace_id`、关停排空测试绿；open known-gaps 中这 2 项关闭；文档同步。

## 3. Phase B：桌面端 + Web 收敛到单核单协议

- **B1 统一 wire v3（握手已单轨）**：`crates/transport-client` 已成为唯一握手/重连/游标语义实现：`ClientHello{device_id, protocol:3}` + `Hello`→`HelloAck`/`Auth` + `Subscribe` + 按会话 `Resume`（2026-12-25 落地，FFI/移动端已接）；QUIC `Client::connect_verified` 也已改发 v3 `ClientHello{device_id:"desktop-tauri"}` + `Hello` 并等 `Auth`；服务端删除 v2 `Hello` 首帧与 v2 控制帧分支，`MIN_SUPPORTED=3`，旧握手/`ClientHello protocol=2` 直接 `HelloReject`（2026-12-25）；`client-web` 去掉 20ms 轮询改为回调 `Waker` 唤醒（2026-12-25）。
- **B2 桌面端接入共享核心（Session 单路径已完成）**：`AppState` 持有进程内唯一 `client_core::Session`，入站事件由 `Session::subscribe` 驱动，出站/补发/重连/幂等全由 Session 负责，旧自建接收泵、独立 outbox 线程与重复本地状态层已删除。剩余 Plan B 工作是按 §0.1 第 3 条把 `ui/desktop-core/src/core_bridge/` 解散进 `client-core`，最终删除整个 `ui/desktop-core/`。
- **B3 幂等与密钥（发送侧已统一，桌面密钥默认已接 OS 后端，本地唯一约束已下沉）**：带 `idempotency_key` 的 text/image/voice/file/sticker 已统一走 HTTP 幂等发送 + 同键重放/同键 QUIC 回退（2026-12-25），服务端 `idempotent_msg_id` 与客户端 `messaging_quic_fallback_msg_id` 同算法；无幂等键直发路径已移除（`act_messaging_send` 经 `messaging_effective_key` 派生/校验，键与 `client_msg_id` 均空直接拒绝，测试 `messaging_effective_key_derives_and_rejects_missing` 钉死）。桌面 `NativeCore::open` 默认改 `OsSecrets`（keyring 优先 + AEAD 加密文件兜底，不再写明文 `secrets.tsv`），`OsSecrets` 实现 `Secrets` 端口且有缓存密钥入 keyring 单测。2026-12-26 修复 keyring 3 未开平台 feature 导致全平台落 memory mock 的生产缺陷；2026-12-27 为修复 RUSTSEC-2026-0724 改为 keyring-core + 各平台 store（macOS apple-native-keyring-store、Windows windows-native-keyring-store、Linux zbus-secret-service-keyring-store 2 → zbus 6.9.0），并移除桌面 tauri-plugin-notification 2.x（改直接调用 notify-rust 4.19，避开 zbus 5.19）；GitHub runner 的 Windows Credential Manager 与 macOS Keychain 真实往返测试通过（run 51948407734，`docs/ops/secrets-os-backed.md`）。客户端本地存储唯一约束兜底已于 2026-12-28 收口：统一 schema v2 迁移去重后建部分唯一索引 `idx_local_messages_conv_msg_uniq(conv_id, msg_id) WHERE msg_id <> ''`（ADR-004），桌面 `LocalStore::append` 删除应用层"先查后插"改为直接 `INSERT ... ON CONFLICT DO NOTHING` 依赖数据库约束，并新增跨连接重复写入/空 `msg_id` 豁免回归测试（`ui/desktop-core/src/store/messages.rs::unique_constraint_tests`）。**剩余仅移动端**：Android Keystore/iOS Keychain 尚未接入 Rust `Secrets` seam 且无真机/runner 证据（`SECRETS-OS-BACKED` 仍 open）。
- **B4 核心 IM 对等**：`apps/desktop-web` 新壳完成核心 IM 页面与 8 状态模型，未实现能力显示 `Unavailable(reason)`，生产零 demo/mock 回退；逐步关闭 `OLD-UI-RETIREMENT`。
- **B5 宿主边界收口**：`ui/src-tauri` 的 `NATIVE_PLATFORM_COMMANDS`（`win_control`/`win_state`/`mac_prefs`/`mac_set_appearance`/`mac_set_badge`/`mac_focus_window`）保持有界例外，补与 `core_dispatch` 一致的锁策略/错误信封测试；新增 raw IPC 需在 `ui/README.md` 与 `ci/jobs/tests/test_ci.py` 同步登记并说明为何不能走 `core_dispatch`。

**验收参考**：生产客户端实时栈从 4 套降为 1 套；wire 只有 v3 一条握手路径；桌面与 Web 均使用 `client-core::Session`+`EventSource`；`desktop-core` 不再自持 QUIC 泵/outbox 线程；OS 密钥链与幂等测试通过；raw-IPC 例外全部受同一锁策略/错误信封测试约束且无未登记的例外。

## 4. Phase C：删除重复与死重

- **C1 一个移动 FFI 核心（2026-12-25 基本完成）**：`CoreHandle`/`CoreGateway`/`SecretsCallback` 与 `core_handle` 模块已删除，`EventSink` 抽到根 `events.rs`；Android/iOS 只走 `WxlikeClient` + 单 SQLite；新增类型化群管理 `groupCreate/groupRename/groupInfo`，Android `GroupManagePolicy` 不再 `NOT_IMPLEMENTED`；两端已接 `subscribeEvents`/`startRealtime`（wire v3）。本地 Android debug 构建前 `.so` preflight 已于 2026-12-25 落到 Gradle `preBuild`/`checkNativeLibs`（CI 已有 APK 三 ABI 断言）；剩余真机/签名/推送证据。
- **C2 通话单轨（实时信令与 LiveKit 已接，余公网 NAT 验收）**：已删除桌面 `ui/src-tauri/src/callrtc` 死引擎（专用 OS 线程 + 300ms HTTP 轮询 + 冻结的 `call://rtc` 事件）及桌面两 crate 的 `wxlike-rtc` 依赖；已消除 `call::state` 按 `cs_` 前缀分派两种状态（1v1 详情改走独立 `/api/call/session/{id}`）；2026-12-26 将两族 handler 合并到 `crates/platform/src/call/{mod,room,signaling}.rs`，组合根只挂一个 `call::routes()`，1v1 状态变更经 EventSink/MqHub 瞬态 `call.signal` 直投并删去 desktop-web 4s 轮询；LiveKit 服务端凭证/引擎闸与真实 SFU 弱网重连演练已完成；剩余公网 coturn/NAT 部署验收。
- **C3 仓库减重（2026-12-29 完成）**：已删除 `archive/`（flutter-mobile/sfu/server）、Dart 工具链/产物、`artifacts/agent-reports` 与旧 zip；**本轮删除 `docs/full-platform-delivery` 全部 49 个文件**，`entry_seed.csv` 迁至 `composition/entry_seed.csv`、`upstream_manifest.json` 迁至 `third_party/reviews/upstream_manifest.json`；删除 `check_delivery_checksums.py`、`progress_snapshot.py`、`progress_dashboard.py` 与对应测试及 CI 步骤；契约检查、entry-ledger、发布版本 lint、issue 模板与当前文档引用同步改指。旧适配器清理仍未有新的收口。
- **C4 文档维护**：现状/路线更新到 `current-state.md` / `roadmap.md`；可以新增专题或实验文档，只要在 `docs/README.md` 索引并注明与现行事实的关系，不需要为写文档先申请。

**验收参考**：存在单个移动 FFI 核心；Android 原 CoreHandle 通用动作有真实落地或明确产品决策，不存在因删核新增的 `NOT_IMPLEMENTED` 静默回归；通话只有一个信令路由族且无 300ms 轮询；死重目录/zip 删除并有防回潮守卫；扫不到重复运行时/旧协议入口。

## 5. Phase D：扩展（按依赖随时启动）

- 原生 iOS/Android 壳接入实时（`start_realtime`/`subscribe_events`）、APNs/FCM 推送（不泄露明文）、设备签名与 CallKit/前台服务；关闭 `MOBILE-NATIVE-SHELLS`、`MOBILE-DEVICE-EVIDENCE`。**依赖**：C1 的单 FFI 面与 wire v3 实时接口明确了就可以推进，不必等 A/B 全绿。
- LiveKit SFU sidecar 接线（媒体/令牌/弱网回退），关闭 `RTC-WEAK-NET`；删除 str0m 冷备或只保留为明确测试/开发模式。**依赖**：C2 的通话信令单轨决策落地。
- 次级超级应用模块（小程序、直播、电商等）按契约与 8 状态模型推进；涉及尚未统一的边界时先对齐接口，不要求等其他 Phase 完成。

**验收参考**：真实设备/外部服务证据、CI 覆盖每发布平台；单测/代码存在不等于发布验收。

## 6. 当前进度快照（2027-01-02，基线 `cfc475aa`）

| 项目 | 状态 |
| --- | --- |
| `#683`（admin 内嵌/发布域） | CLOSED（已合入 main，基线 `cfc475aa`） |
| `#684`（3B 残留） | OPEN；3B-5 仅在 `batch/684-3b5 @ 7d0da2da`，未编译/未测试/无 PR；归入 Phase A2 |
| `#668`（架构收敛总 issue） | OPEN；Plan B 严格收敛路线（§0.1），Wave B0 见 `#737` |
| Phase A | A1 `pg_stack_blockers()` 仅保留生产拓扑/备份窗口签收项（代码/本地 PG 演练已闭环）；A2 已完成（2027-01-01：原生 async 存储端口，去 `StorageSqlExec`/同步桥）；**A3 已完成（2026-12-28：MqHub 热路径 offload、`seq_concurrency_api` 去串行锁/恢复 4 worker、p95/p99 投递预算与本地实测）**；A4 `/ready`/`trace_id`/MqHub 优雅排空已完成 |
| Phase B | 可与 A 并行；wire v3/客户端统一不依赖服务端 PG，可先做接口设计与小范围落地 |
| Phase C | C1/C2 可在 FFI/RTC 接口决策后启动；C3 死重清理可随时做 |
| Phase D | 在 C1 统一 FFI + v3 实时接口、C2 信令单轨决策后推进；不要求 A/B 全绿 |

## 7. 下一步建议（不是许可或前置条件）

1. 更新 `#668` 账本并挂接 `#684`；其他工作照常推进。
2. Phase A1：只剩真实多实例 PG 部署/故障切换/回滚演练签收；部署配置与备份脚本已补，需在真实 PG 环境执行并登记 RTO/RPO。
3. Phase A2：已完成（2027-01-01）。共享 `PgPool`/组合根显式注入、identity/relations/platform 原生 async 存储端口、旧同步桥与 `StorageSqlExec` 清零；剩余仅生产拓扑/备份窗口签收与 coturn 公网 NAT/TLS 等非代码项。
4. 可并行启动 B1（wire v3 统一）与 C1（移动 FFI 收口设计）；A/B/C 的接口边界不冲突时可同时推进，共享文件按正常小批量 PR 合并。
