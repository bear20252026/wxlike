# 00 · WxLike 架构审计与目标架构 · 总报告（Phase 1）

- **基线**：`origin/main @ 9fe3a6d`（0.4.3，PR #479）
- **审计方式**：6 条并行只读审计线 + 1 条合并去重 + 总控交叉验证（抽样直读代码）
- **纪律**：**未改动任何业务代码、未开 PR、未合并、未跑构建**；只写了 `docs/architecture/` 下 12 份文档
- **结论**：当前问题的主体**不是 165 个孤立 bug，而是 8 个架构根因在四个端的重复表现**；其中 57.7% 的条目属于补丁债。按症状逐页修会持续复发，按根因治理可一次消除多端重复缺陷。

---

## 1. 一页结论

| 维度 | 事实 |
|---|---|
| 审计覆盖 | 桌面新 UI `apps/desktop-web/src/win/**`（100 文件 / 21,631 行）、Rust 宿主 `ui/src-tauri/**`（65 文件 / 14,114 行）、服务端 `server/**`（31 文件 / 8,443 行）+ `crates/**`、Android v2（32 个 kt / 44 页，**WIP 未入库**）、CI/发布、横切 QA/安全/债务 |
| 问题规模 | 165 条原始 → **111 条去重 IR**（待修 105 + 已修复留痕 6） |
| 严重度 | **P0 = 2**、P1 = 39、P2 = 52、P3 = 18 |
| 补丁债 | **64 / 111 = 57.7%**（五条判定：错误层级加分支 / 多份真值 / 双轨并存 / 假数据假成功 / 为过测试复制逻辑） |
| 状态 | 已修复 6、仍存在 90、**未入库 WIP 14**、未验证 1 |
| 8 个根因 | RC-1 状态模型缺失、RC-2 错误模型各自为政、RC-3 契约靠人维护、RC-4 双轨无收敛、RC-5 真值/幂等无契约、RC-6 安全靠自觉、RC-7 生命周期竞态、RC-8 门禁防静态不防行为 |
| 目标架构 | 5 个平面（契约 / 呈现 / 宿主 / 服务 / 保障），契约升级为编译输入（`08`） |
| 重构路线 | 8 个阶段 / 约 38 个 PR，依赖顺序 RC-3→RC-1/2→RC-5→RC-6→RC-7→RC-4→RC-8（`10`） |
| 外部阻塞 | 9 项 OPEN + 1 项**本轮解除**（公众号路由其实存在），其中 CI 改动被 `workflow` scope 卡死（`11`） |

---

## 2. 现状架构（as-is）

### 2.1 总体

```mermaid
flowchart TB
  subgraph 桌面
    P["win/pages 44 视图"] --> S["win/service<br/>app-service 1765 行 + WinBridgeApi 追加类"]
    S --> CC["shell/adapters/tauri-core<br/>CoreClient.call"]
    P -. 10+ 处绕过 .-> CC
    AP["*-api.ts × 6<br/>裸 getWinCoreClient"] --> CC
  end
  subgraph Rust宿主
    CC --> D["core_bridge/dispatch.inc<br/>133 臂（唯一路由，正确）"]
    D --> H["域 handler .inc"]
    H --> ST["store.rs local_messages<br/>主键(conv,seq,msg) + 非唯一索引"]
    H --> N["HTTP / QUIC 双通道"]
    W2["win_control<br/>第二命令面，绕锁"] --> WIN["窗口/平台"]
    D --> WIN
  end
  subgraph 服务端
    N --> R["server 路由（无版本前缀）"]
    R --> G["authorize_conv / actor 注入（正确）"]
    G --> DB["crates/platform 存储"]
    DB --> IDEM["idempotency 表<br/>裸 key PK / 事后落库"]
  end
  subgraph Android
    A["ui/v2 44 页<br/>仅 3 文件接 repo"] --> REPO["CoreRepository → FFI"]
    REPO --> N
  end
```

### 2.2 关键数据流（发一条消息）

```
页面 → service（或裸 client）→ CoreClient.call("messaging.send")
  → dispatch.inc → messaging.inc
     ├─ 带 idempotency_key 的 text/image → HTTP POST /api/conv/{conv}/send
     │     └─ 服务端 idempotent_msg_id(key,user,conv) + 事务；重放返回原消息
     └─ file/voice/sticker 或无 key → QUIC
  → LocalStore::append（应用层按 (conv,msg_id) 判重）→ 本地库（无唯一约束）
  → 事件 message.created → 前端
```

**已修复的真实 bug**（0.4.2）：HTTP 回显 seq 硬编码 0 + 主键含 seq → 同 msg_id 两行；修在客户端判重 + `next_seq()`。
**仍存在的隐患**：唯一性仍在应用层（`store.rs:90-95`，主控已复核）；HTTP 失败无条件回退 QUIC，两通道幂等键不互通（`R-03`）；服务端重放返回体 seq 与首次是否一致未验证（`IR` 未验证项）。

### 2.3 事件流现状

| 事件 | 发射点 | 订阅点 | 问题 |
|---|---|---|---|
| `core://event`（统一信封） | Rust 事件泵 + 游标补发（资产） | `tauri-core.ts:87-90` 单一适配器 | 契约无 schema 版本化 |
| `mac:menu` | 原生菜单 | **两处**：`main.tsx:115` + `integration.tsx:93` | 双订阅、Cmd+N 路由分叉、`wx:new-chat` 无监听者 |
| `call://rtc` | 3 个发射点 | **0** | 孤儿事件 |
| `group.members.updated` 等 | 域 handler | 各页面自行 listen | 无统一 controller，清理不彻底 |

### 2.4 契约四方现状（RC-3 的实物证据）

| 消费方 | 现状 | 是否由契约生成 |
|---|---|---|
| 桌面 `core-contract.ts` ACTIONS | 手写，`ActionId = string` | 否 |
| Rust `dispatch.inc` | 133 臂手写 | 否 |
| `support_state.inc` `IMPLEMENTED_ACTIONS` | 428 条手写 | 否 |
| FFI `ConversationRow` | 6 字段 | 否 |
| server 路由 | 手写 | 否 |
| `contracts/`（8 域 contract.json + 4 actions.yaml + 事件信封 schema） | **存在且被 tools/mini-sdk 消费** | — 但 `catalog_drift.rs` **不引用它** |

结论：**不是"没有契约"，而是"契约没有成为运行时真值"**。

---

## 3. 两个 P0（先修，无争议）

| IR | 问题 | 证据 | 影响 |
|---|---|---|---|
| **IR-001** | 钱包/红包幂等行在业务事务**提交之后**才独立落库 | `crates/platform/src/domain/wallet.rs:243-248`（`store_idem` 独立 `with_tx`）与 `:267-289`（扣款/红包另一个 `with_tx`），注释自认崩溃窗口；**主控已复核** | 进程在"扣款成功→写幂等"之间崩溃，重试重复扣款；并发同键双发红包 |
| **IR-002** | `platform.file.read_chunk` 接受任意路径裸 `File::open`，无目录/句柄约束，IO 错误还映射成 `NotImpl` | `ui/src-tauri/src/core_bridge/platform.inc:865-890`（**主控已复核**）；自定义 command 不受 capabilities 约束 | 安全可利用：IPC 可读任意用户文件（已改判 P1→P0，留痕在 `07 §1-E9`） |

> 说明：服务端**未发现可直接利用的 IDOR P0**。会话/消息主链路确实调用 `authorize_conv`（`handlers.rs:191`），actor 只信 session 表（`mount_common.rs:13-21`），这是全仓做得最对的一块，目标架构里保留并推广。

---

## 4. 五个最重要的架构判断

**判断 1：白屏不是 bug，是范式。**
Android 44 页里只有 `ChatsPage` 有完整三态；其余 41 页无异步状态建模，37 页是纯 demo。桌面同理：只有 `EmptyState`，没有 `AsyncView`。0.4.3 修的是**一页**，不是**一类**。→ 这就是 RC-1，治理方式是 ADR-002 的 8 状态模型，不是继续逐页打补丁。

**判断 2：契约不是"文档缺失"，是"真值分裂"。**
`contracts/` 有 8 个域契约、事件信封 schema、版本清单，还被 `tools/contract-version`、`mini-sdk` 消费；但 `catalog_drift.rs` 引用的却是手写 `dispatch.inc` 与 428 条 `IMPLEMENTED_ACTIONS`。结果是同一个能力有五种说法，`mini.host.*` 登记为"已实现"、运行时返回 `NotImpl`。→ RC-3，ADR-001/006。

**判断 3：0.4.2 的消息去重修复是"正确的补丁"，但不是"正确的架构"。**
修复本身有效（7 条写入路径都汇聚 `append`），但唯一性停在应用层，注释明确写了"用非唯一索引是为了老库迁移不失败"。跨进程/空 msg_id/异 seq 仍可绕过。→ RC-5，ADR-004：唯一性下沉 DB + 版本化迁移。

**判断 4：双轨不是历史包袱，是当前的演进方式。**
双 service、三传输、双命令面、双 Android、双 iOS、双 installer、六源版本——每一处都能举出"新轨上线、旧轨没删"的具体文件。修一处忘另一处（kick/remove 校验已漂移）是必然结果。→ RC-4，ADR-005：新能力只许一条轨，收敛即删除。

**判断 5：门禁在防"漏登记"，不防"假实现"。**
`catalog_drift`、`check-core-transport` 都是静态名单对账；`bridge_no_fake_success.rs` 是唯一的行为测试，但没推广。更严重的是 `gate.needs` 只有 23 项，**`mobile-android` / `mobile-ios` / `ingest-image` 不在其中**（主控已复核）——Android 端目前等于零门禁；镜像扫描是 `exit-code: 0` + `--fail-on none`。→ RC-8，ADR-008。

---

## 5. 本轮纠正的四个错误前提（重要）

| # | 此前的说法 | 复核结果 | 影响 |
|---|---|---|---|
| E1 | "Android v2 在 main 上，0.4.3 已修 ChatsPage" | **v2 全部 32 个 kt 只在用户未跟踪工作区**（`wxlike-audit`，HEAD `7e0ec8f` = 0.4.1），main 无 v2 包、无 junit 依赖 | 14 条 A 类问题状态改为"未入库 WIP"，不能算线上缺陷 |
| E2 | "服务端无 official/publisher 路由，公众号域被阻塞" | **路由存在**：`crates/features/content/src/http.rs:93-109`（create/list/get/follow/unfollow 等 7 个）；旧结论只搜了 `server/src/**` | 公众号域从"外部阻塞"降级为"未接线"，`11` 里标 RESOLVED |
| E3 | "ci.yml 有 push/tag 触发，main full gate 自动跑" | **没有**；触发只有 `pull_request` / `workflow_dispatch` / `workflow_call`，main full gate 均为手动 dispatch | 路线图里每个合并后都要手动 dispatch 并留 run id |
| E4 | "`48533244623` attempt1 被容量取消" | 经 API 复核实为 **success**；真正被取消的是 `48591986318` attempt1 与 `macos-installer 48591994808` 前两次 | 容量问题仍成立（3 次取消），但归因要精确 |

另有两条小勘误：`01 D-23` 称 `scripts/check-core-transport.mjs` 不存在 → 实际存在（758 行）；`06` 说 `src/features/` 在磁盘存在 → main 上不存在（是用户树停在 0.4.1 导致的误判）。旧 UI 在 main **零残留**（117 行 manifest 逐条核对，0 个仍存在）。

---

## 6. 目标架构（摘要，详见 `08`）

五平面：**契约平面**（唯一真值）→ **呈现平面**（页面只依赖 VM/service）→ **宿主平面**（统一 IPC 中间件、句柄令牌、DB 约束、事件总线）→ **服务平面**（actor 注入 + 三原语守卫 + 事务内幂等 + seq 单源）→ **保障平面**（行为契约 + 跨端快照 + 安全负向 + a11y + 发布证据）。

六条不变量：契约单一源、页面不碰传输、错误一种形状、状态一种语义、唯一性由存储保证、假数据不进程生产路径。

八状态：`Idle / Loading / Refreshing / Ready<T> / Empty / Failed<E> / FailedWithStale<E> / Unavailable<R>`。其中 `FailedWithStale` 与 `Unavailable` 是现状完全缺失、且直接对应 0.4.3 两个缺陷的两个状态。

---

## 7. 保留 / 重写 / 删除 / 合并（摘要，详见 `09`）

| 决策 | 数量 | 代表 |
|---|---|---|
| **KEEP** | 18 | 单路由 `dispatch.inc`、`lock-policy` 编译期 codegen、secrets AEAD、事件游标补发、actor 注入 + `authorize_conv`、`ChatsPage` 状态机、`gate.py` 解释性 skip |
| **REWRITE** | 19 | `app-service.ts` 拆域、页面状态层、`BridgeError` 显式化、能力探针、DB 唯一约束 + 迁移、资金幂等进事务、seq 单计数器、`WxNav` |
| **DELETE** | 10 | `docs/patches/*.patch`、`wx:new-chat` 死事件、`conversation-draft.ts` DOM 桥、`WxStateBanner`/`WxStubPage`、`push→quick` 死分支、`IMPLEMENTED_ACTIONS` |
| **MERGE** | 12 | `WinBridgeApi`→域 service、`win_control`→`platform.window.*`、`member.remove`→`kick`、六源版本→`version.json`、双 iOS 单轨、旧 Android `ui/`→v2 |

一句话：**视图保留、地基重写、双轨合并、假货清除。**

---

## 8. 重构路线（摘要，详见 `10`）

| 阶段 | 主题 | PR | 阻塞 |
|---|---|---|---|
| S0 | 文档入库 | 1 | 否 |
| S1 | 契约与错误地基（RC-3/RC-2） | 5 | 否 |
| S2 | 桌面状态与 service（RC-1/RC-4） | 6 | 否 |
| S3 | Rust 存储与安全（RC-5/RC-6） | 5 | 否 |
| S4 | 服务端一致性（含资金 P0） | 4 | 否 |
| S5 | Android 入库与收敛 | 5 | 需用户 WIP 平移授权 |
| S6 | 双轨收敛 | 3 | 否 |
| S7 | 门禁与发布（RC-8） | 5 | **workflow scope** |
| S8 | 能力补齐 | 4 | 证书 / 真机 / 发布源 |

**建议 Phase 2 的第一批 10 个 PR**（不依赖任何外部阻塞）：
`S0-1` 文档入库 → `S1-1` actions.yaml+TS 生成 → `S1-3` error-codes 四端 → `S4-1` 资金幂等进事务（P0）→ `S3-2` 句柄令牌（P0）→ `S3-1` 唯一索引+迁移 → `S1-4` 能力探针 → `S2-1` AsyncView 组件 → `S2-2` service 拆域 → `S1-5` 四方漂移测试。

---

## 9. 外部阻塞（详见 `11`）

OPEN 9 项：`workflow` scope（卡住全部 CI 改动）、Windows 代码签名证书、Apple Developer ID + 公证、Windows 真机安装授权、macOS TCC 屏幕录制、`mini.install` 分发模型、`app.update` 发布源、runner 容量、本地工具链缺口。
**已解除 1 项**：服务端 official/publisher 路由（E2）。

---

## 10. 审计的边界（不装的诚实）

1. 全程未运行构建与测试（只读纪律），所有"现状行为"结论来自代码与 CI 历史，运行时行为未实测。
2. 12 条条目因证据不足单列在 `07 §6`，未混入确定结论。
3. `docs/win-action-matrix.md` 的 82 项由脚本逐行复核为 **A45 / B15 / C9 / L12 / 演示 1**（服务端相关 69 项），但 B 表 50 项未脚本复算。
4. 服务端 `groups_admin`/friends/社区域层鉴权、`risk_mw` 限流阈值未逐行读；`callrtc` 的 FFI/unsafe 未审。
5. 本轮**没有**任何"修复后"的运行时证据——因为本轮不做修复。

---

## 11. 文档索引

| 文件 | 内容 |
|---|---|
| `01-desktop-win-ui.md` | 桌面新 UI：现状架构、28 条 D、三态矩阵、契约三方表、平台收敛评估、目标提案 |
| `02-tauri-bridge.md` | Rust 宿主与桥：24 条 R、命令边界表、panic 清单（生产 0 处）、窗口状态机、事件契约、存储现状 |
| `03-server-api.md` | 服务端：31 条 S、路由契约总表、IDOR 专节、幂等/seq 专节、82 项对齐（A45/B15/C9/L12/演示1） |
| `04-android-v2.md` | Android v2：28 条 A、44 页三态矩阵、demo 清单、生命周期、三方契约 |
| `05-ci-release-quality.md` | CI/发布：20 条 C、gate 覆盖矩阵、19 skipped 归因、签名链、版本六源、可靠性 |
| `06-qa-security-debt.md` | 横切：34 条 Q、跨端同构缺陷矩阵、假成功/静默失败清单、a11y 计数、技术债 Top20、**8 个根因聚类** |
| `07-issue-register.md` | **统一登记表**：111 条 IR（111 行主表 + 40 条 P0/P1 先行清单 + 165→IR 全量映射） |
| `08-target-architecture.md` | 目标架构：五平面、六不变量、契约生成、错误信封、8 状态、存储/安全/发布 |
| `09-keep-rewrite-delete-merge.md` | 去留清单（KEEP 18 / REWRITE 19 / DELETE 10 / MERGE 12） |
| `10-migration-roadmap.md` | 8 阶段 38 PR：依赖图、验收、回滚、风险、里程碑 |
| `11-external-blockers.md` | 外部阻塞 9 OPEN + 1 RESOLVED |
| `adr/ADR-001…008` | 八条架构决策记录 |

---

## 12. Phase 1 完成声明

- ✅ 只读审计完成（6 域 + 横切 + 合并去重 + 交叉验证）
- ✅ 现状架构图 / 依赖图 / 数据流 / 事件流
- ✅ 问题登记表（111 条，含现象/根因/影响/严重度/证据/补丁债/根治方式）
- ✅ 目标架构（分层、契约、错误、状态、生命周期、平台、存储、测试、发布）
- ✅ 保留/重写/删除/合并清单
- ✅ 分阶段路线（PR 序列、依赖、验收、回滚、风险）
- ✅ 外部阻塞单列
- ✅ **未改任何业务代码、未开 PR、未合并**

**按要求停在 Phase 1 结束处，等 MainAgent 确认后再进 Phase 2 重构。**
