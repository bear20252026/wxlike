# 收敛执行计划（唯一现行计划）

> 生效：2026-12-25｜基线：`origin/main @ 1b1e8070`｜状态文档：[current-state.md](current-state.md)
>
> 本文是**唯一现行执行计划**，取代旧 `docs/architecture/10-migration-roadmap.md`、`docs/parallel-tracks.md` 的轨道规则，以及把 RFC `#571` 两个方向当作并行施工图的读法（`#571` 作为设计与历史讨论保留在 GitHub issue）。与本文冲突的旧计划不再具有执行效力。

## 0. 执行原则（先于任何代码批次）

1. **先删旧轨，再算完成**：任何“新路径已落地”的 PR，必须同时把旧路径从生产调用点删除，或者给出同一 issue 下的删除子任务与硬期限；没有生产调用点的新代码不算交付。
2. **热点文件单 owner 串行**：`crates/platform/src/storage.rs`、`crates/platform/src/lib.rs`、`server/src/lib.rs`、`server/src/message_backend.rs`、`crates/net/src/mq_hub/**`、`crates/client-core/**`、`crates/transport-client/**`、`client-web/src/ws.rs`、`ui/desktop-core/src/app_state/**`、`ui/src-tauri/src/callrtc/**` 由阶段 owner 串行修改；禁止为了避开冲突另起 parallel crate/adapter。
3. **一个指标必须下降**：每个收敛 PR 至少让下列一项实算下降或持平并附证据：`pg_stack_blockers` 条数、生产 PgPool 构造数、生产路径 `block_on`/`spawn_blocking`、客户端实时栈数、FFI 核心数、wire 握手分支数、open known-gaps、死重目录/文件数。**不接受**“拆小文件/加 wrapper”作为进展。
4. **完成定义**：代码在 `main`、生产入口真实调用、旧路径已删除、对应失败关闭/并发/负载/端到端测试在 CI 跑绿（含 `gate`）；静态守卫通过只是必要条件，不是完成。
5. **冻结范围**：Phase A–C 全绿前，G02–G15 的新功能卡（含移动原生扩展、LiveKit 接线、小程序/直播/电商新面）不启动；允许的只有为收敛服务的清理、修复与测试。
6. **单一计划账本**：`#668` 重写为 Phase A–D 的执行追踪 issue，`#684` 并入 Phase A；所有新 PR 标题/描述必须指向本计划某个 Phase 与条目。旧 phase/旧 handover 不再作为任务来源。

## 1. Phase 0：冻结与建账（先做，不写新功能）

- 将本 `roadmap.md` / `current-state.md` 发布为唯一入口；旧架构审计 `00`–`11`、旧路线 `10`、RFC 分轨 `15`/`16` 从现行树移除（`12` 仅保留重定向；Git 历史与 issue 可追溯）。
- 重写 `#668`：列出本文所有基线计数、Phase 条目、owner、退出条件；`#684` 只保留为 Phase A 的阻塞子项。
- 把 `batch/684-3b5 @ 7d0da2da` 重新归类为 **Phase A2 的未验证候选**（未编译、未测试、无 PR，不算交付）。
- 更新 `ci/jobs/policy/known-gaps.json` 中已过时的外部阻塞口径：`B1 workflow scope` 已被 HEAD 的 workflow 改动超越，不再作为客户端 CI 收口借口；真实外部项保留（签名证书、真机/TCC、runner 容量、产品决策）。

**退出条件**：`#668` 有最新执行账本；不存在第二份互相冲突的现行计划/并行规则；所有新工作暂停，只按本计划领取任务。

## 2. Phase A：服务端单栈与稳定性（P0）

### A1 清零 PG 全栈阻塞

- 在 `MessageStorePort`/PG 实现中补齐 `recall_channel_message`、`sync_mailbox_members`/`sync_channel_members(reset_member_snapshot)`、`conv_sync(sync_plan)`、`wallet append_ephemeral` 等剩余路径。
- 关闭节点本地 sidecar 残留：`delivery_outbox`、`GovernanceLinks` 迁入 PG（共享 schema），media 对象字节迁往 S3 兼容对象存储。
- 对齐设备本地语义：PG 手动未读、本机删除墓碑、会话偏好/成员快照/五层 sync 指令/管理员撤回；跨实例测试覆盖。
- `WXLIKE_DB` 的 PG 模式成为唯一生产配置；SQLite 仅保留本地单节点开发/测试；PG 启动守卫的 partial opt-in 不得在生产使用。
- **部署链路接入 PG**：`docker-compose.yml`、`containers/server/`、`deploy/**` 补齐 `WXLIKE_STORAGE=postgres` 与连接配置；`deploy/production/backup.sh` 增加 PG base backup + WAL/PITR 归档与恢复演练，不再只有 SQLite `.backup`；`docs/ops/pg-cutover-runbook.md` 从演练文档升级为可执行割接清单。

**退出条件**：`pg_stack_blockers()` 长度为 0；`G00-04-PG` 关闭；无 partial opt-in 时 PG 全栈可启动；多实例 PG E2E 覆盖消息/治理/媒体元数据/离线；compose/容器/deploy 清单与备份恢复演练通过。

### A2 单共享 PgPool + 去 sync-over-async

- 组合根创建 1 个 `PgPool` 并以 `Arc<PgPool>`/引用注入所有 service/feature；删除所有 feature 自建 `PgPoolOptions::new`/`PgPool::connect`（当前 12 处：commerce、content、content favorites、discovery、ledger、message archive/store、net offline、platform storage、service-catalog、server mini、video）。
- 清零生产请求路径的 `PostgresPool::block_on` / `block_in_place`；将 commerce、ledger、platform storage 以及 identity/sessions/devices/keys/recovery、relations 剩余同步 SQL（`server/src/relations_mount/repo/*`、`server/src/identity_mount/legacy/*`、`crates/platform/src/domain/identity/repo/*`）迁为 `sqlx::PgPool` 原生 async，并删除旧同步双后端代码与 `StorageSqlExec` 方言重写桥。
- 只保留根 `migrations/` 单一 PG 迁移链；admin SQLite 迁移只用于本地测试。

**退出条件**：生产源码 `PgPool` 构造 = 1；请求路径 `block_on` = 0；`server/src` 中为同步 DB 服务的 `spawn_blocking` 清零（或逐项登记不可消除的 OS 阻塞并说明）；identity/relations/platform 旧同步 SQL 文件删除；`cargo check/clippy/test` 与 PG 集成/迁移 job 全绿。

### A3 MqHub 运行时隔离与并发证明

- 任何 DB/文件/同步依赖都不得在 MqHub 的 Tokio worker 上同步执行；不能靠测试串行锁或提高 `worker_threads` 掩盖。
- 恢复 `#735` 中被串行化的两个 `seq_concurrency_api` 用例并发语义，移除单纯为掩盖饥饿而做的 worker 数调整（若保留调参需给出独立基准依据）。
- 增加多实例/并发负载测试：50 路并发 + 同步 DB 压测下 MqHub 投递 p95/p99 与 WS/QUIC 不断流，结果写入 CI 预算。

**退出条件**：原并发断言不改写；压测可复现且 p95/p99 在预算内；不存在靠串行锁、提高 worker 线程数或其他临时规避掩盖并发缺陷。

### A4 运维与生命周期收口

- `/ready`：检查 DB 与 MQ（Redis/NATS 配置时）健康；`/health` 只做存活。
- 请求 `trace_id`：入口生成/透传，日志与错误信封携带，测试覆盖。
- MqHub 优雅关停：替换 `MqHub::leak()` 的“只注销路由”路径，关闭监听、排空/超时终止存活 QUIC/WS 连接与 Hub 任务，进程可正常退出。
- 关闭 `OBS-TRACE-ID`、`READINESS-ENDPOINT`；`SECRETS-OS-BACKED` 在 Phase B 完成（桌面端）。

**退出条件**：新增 `/ready` 与 `trace_id`、关停排空测试绿；open known-gaps 中这 2 项关闭；文档同步。

## 3. Phase B：桌面端 + Web 收敛到单核单协议（P0）

- **B1 统一 wire v3**：`crates/transport-client` 成为唯一握手/重连/游标语义实现：`ClientHello{device_id, protocol:3}` + `Subscribe` + 按会话 `Resume`；退役 v1/v2 `Hello{token}` 路径；`client-web/src/ws.rs` 与原生/桌面共用同一套帧/版本/重连逻辑。
- **B2 桌面端接入共享核心**：`ui/desktop-core` 改用 `client-core::Session` + `EventSource`（QUIC 走 `QuicEventSource` 或合并后的统一实现），删除自定义 `recv_pump_loop`、独立 1 秒 outbox OS 线程与重复本地状态层；发送/重连/租约/幂等只保留一套。
- **B3 幂等与密钥**：HTTP/QUIC 跨通道统一幂等键，服务端与客户端本地存储均以 DB 唯一约束兜底；桌面密钥迁 OS 密钥链/Keystore，`FileSecrets` 不再是默认；关闭 `SECRETS-OS-BACKED`。
- **B4 核心 IM 对等**：`apps/desktop-web` 新壳完成核心 IM 页面与 8 状态模型，未实现能力显示 `Unavailable(reason)`，生产零 demo/mock 回退；逐步关闭 `OLD-UI-RETIREMENT`。
- **B5 宿主边界收口**：`ui/src-tauri` 的 `NATIVE_PLATFORM_COMMANDS`（`win_control`/`win_state`/`mac_prefs`/`mac_set_appearance`/`mac_set_badge`/`mac_focus_window`）维持有界例外，补与 `core_dispatch` 一致的锁策略/错误信封测试；guard 拒绝新增 raw IPC，确需新增须 owner 签字并同步 `ui/README.md` 与 `ci/jobs/tests/test_ci.py`。

**退出条件**：生产客户端实时栈从 4 套降为 1 套；wire 只有 v3 一条握手路径；桌面与 Web 均使用 `client-core::Session`+`EventSource`；`desktop-core` 不再自持 QUIC 泵/outbox 线程；OS 密钥链与幂等测试通过；raw-IPC 例外全部受同一锁策略/错误信封测试约束且无新增例外。

## 4. Phase C：删除重复与死重（P0/P1）

- **C1 一个移动 FFI 核心**：以 `WxlikeClient`（现有 Android 单核与业务 typed FFI）收编所需 `CoreHandle` 动作面，iOS 停止双开 `CoreHandle` + `WxlikeClient`，合并为单核单 SQLite；删除另一套 FFI 运行时外壳与相关适配。Android 因删 `CoreHandle` 丢失的通用写动作（`GroupManagePolicy` 的建群/群改名当前固定 `NOT_IMPLEMENTED`）必须在同一波由类型化 FFI 导出，或给出明确产品决策并写入 known-gaps；本地 Android debug 构建前 preflight 须断言 `jniLibs` 三 ABI `.so` 存在（CI 已有 APK 内三 ABI `.so` 断言）。
- **C2 通话单轨**：合并 `/api/call/{conv}/*` 与 1v1 `/api/call/invite–hangup` 为一套 API 族（去掉 `cs_` 前缀分流），信令收敛到 MqHub 现有实时连接；删除桌面 300ms HTTP 轮询与冻结的 `call://rtc` 死路径。
- **C3 仓库减重**：删除 `archive/flutter-mobile/`（154 文件）、`archive/sfu/`（10 文件）、`artifacts/agent-reports/`（90 文件）、已提交 zip（`design/ui-v2/ui-design-v2-source.zip`、历史 handoff zip 在解除测试/校验依赖后移除）及无人引用的旧协议/旧适配器；对禁止回归的路径加静态守卫。
- **C4 文档防回潮**：现行文档只保留 `README.md`、`docs/README.md`、`docs/architecture/{README,current-state,roadmap}.md` 与确认仍有效的专题/运维文档；新文档若描述现状/计划，必须更新本文或 `current-state.md`，不得新建平行计划。

**退出条件**：存在单个移动 FFI 核心；Android 原 CoreHandle 通用动作有真实落地或明确产品决策，不存在因删核新增的 `NOT_IMPLEMENTED` 静默回归；通话只有一个信令路由族且无 300ms 轮询；死重目录/zip 删除并有防回潮守卫；扫不到重复运行时/旧协议入口。

## 5. Phase D：扩展（只有 A–C 全绿才启动）

- 原生 iOS/Android 壳接入实时（`start_realtime`/`subscribe_events`）、APNs/FCM 推送（不泄露明文）、设备签名与 CallKit/前台服务；关闭 `MOBILE-NATIVE-SHELLS`、`MOBILE-DEVICE-EVIDENCE`。
- LiveKit SFU sidecar 接线（媒体/令牌/弱网回退），关闭 `RTC-WEAK-NET`；删除 str0m 冷备或只保留为明确测试/开发模式。
- 次级超级应用模块（小程序、直播、电商等）按契约与 8 状态模型推进；每个新面必须先满足本计划第 0 节的原则。

**退出条件**：真实设备/外部服务证据、CI 覆盖每发布平台；不得以“代码已写/单测绿”替代。

## 6. 当前进度快照（2026-12-25）

| 项目 | 状态 |
| --- | --- |
| `#683`（admin 内嵌/发布域） | CLOSED（#735 已合入 `1b1e8070`） |
| `#684`（3B 残留） | OPEN；3B-5 仅在 `batch/684-3b5 @ 7d0da2da`，未编译/未测试/无 PR；归入 Phase A2 |
| `#668`（架构收敛总 issue） | OPEN；待按本文重写为唯一执行账本 |
| Phase A | **当前起点**：A1 的 3 条 `pg_stack_blockers()` → A2 单 PgPool/去同步桥 |
| Phase B–D | 未开始；在 Phase A 退出条件达成前不并行启动 |

## 7. 立即执行顺序（下一步）

1. 发布本文档，冻结新功能，重写 `#668` 并挂接 `#684`。
2. Phase A1：按 `server/src/message_backend.rs:129-159` 三条 blocker 逐项拆子任务（每条需要代码、PG 测试、删除对应 SQLite 路径三件套）。
3. Phase A2：先做组合根单 `PgPool` + identity/relations/platform 同步桥去化（与 `3B-5` 合并为一波，不再单独宣称 3B-5 完成）。
4. A1–A4 退出条件全绿后，才进入 Phase B（桌面 + Web 单核/单协议）。