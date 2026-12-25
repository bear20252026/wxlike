# 平台集成 E 段（G00 / G01-03 / G16）离线可执行交付与阻塞清单

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围：本文件只覆盖 E 段剩余 PARTIAL/SEAM 卡——**G00-01~05、G01-03（SEAM）、G16-01~05**。
> 写权限：`composition/**`、`contracts/common/**`、`ci/**`、`deploy/**`、`tests/e2e/**`、
> `tools/**`、`packages/wasm-client/**`、`integration-requests/G00|G01|G16/**`、本文件（新建）。
> **未改** `ui/src-tauri/**`、`apps/**`、`crates/**`、`server/**`、`contracts/lock-policy*`、
> `scripts/**`、根 `Cargo.toml`；不 reset、不覆盖他人未提交改动、不 commit/push。
> 契约唯一真相：`contracts/**` 与 `desktop-bridge-contract.md` 第七节「全量交付的文件所有权与注册协议」。
> 基线：HEAD `985d08d`，工作树含大量他人未提交改动；本批脚本在该脏树上自检。

> **2026-12-18 时效校正（基准 `origin/main` `230a187`）**：本文是 2026-12-06 的 E 段交付快照，
> 其中 G16-03"原生 spike 未落地 / `apps/mobile-android` 工程缺失"的判断已过时：现行原生 Android 壳
> **`apps/mobile-android`** 已存在（260 个受跟踪 `.kt`，`.github/workflows/mobile-apk.yml` 构建签名 APK），
> iOS 为 **`apps/mobile-ios`** 源码脚手架（无 `.xcodeproj`、从未构建，见 `apps/mobile-ios/NOT_BUILT.md`）。
> 文中旧路径 `apps/mobile/android`、`apps/mobile/ios` 已批量更正为上述现行路径；`ci/jobs/mobile-release/job.yml`
> 顶部亦记录了 Flutter 树迁移至 `archive/flutter-mobile/`。移动端权责边界见
> [`../architecture/12-code-map-and-boundaries.md`](../architecture/12-code-map-and-boundaries.md) §0.1。

---

## 0. 本次落地结论（先看）

- **能落代码的已落代码**，每条新脚本都有 `ci/` 或 `tools/` 入口，且在当前工作树实跑过：
  - **G00**：组合根装配模块（真实 include/注册位置说明 + 可测 `CompositionRoot`）、
    契约版本清单校验脚本、集成请求积压清点脚本、入口总账校验、文件所有权校验、G00 聚合入口；
    G00-04（服务端数据库生产迁移）**明确不做**，落成可执行阻塞登记 IR。
  - **G01-03（SEAM）**：`packages/wasm-client` 构建 + 无浏览器 Node headless 加载冒烟闭环
    （`wasm-pack` 构建脚本 + `smoke.mjs` + `ci/run-wasm-client.sh`），产物缺失/实例化失败如实非零退出。
  - **G16**：离线 CI 门禁聚合 runner、跨系统/移动云构建预检（无 SDK/凭据 fail-with-reason）、
    e2e/故障/容量本地 runner、可观测/恢复检查脚本；云 job 定义仍以 `ci/jobs/**/job.yml` 为准。
- **不能落的写成可执行阻塞项**：G00-04 的 PG 生产迁移（本轮不做 PG）、G01-03 的真实浏览器双账号验收、
  G16-02/03 的 docker/tauri/webkit/cargo-ndk/Android SDK/iOS macOS+签名凭据、G16-04/05 的真实 server/
  设备/PG/备份环境。阻塞均有具体缺项与解除条件，**不把 NOT_RUN/阻塞表述成完成**。
- **自检真实 exit code 见 §6**。需要特别说明：`ci/run-local-gates.sh` 全量 `--quick` 在当前脏树为 **rc=1**，
  失败项来自**他人未提交 WIP（`apps/**` 类型错误、`ui/src-tauri/**` 格式/lint、`server/**` 编译错误）**
  与**本机缺 webkit2gtk/gtk 链接库**，不是本批 runner 的脚本 bug；runner 机制（捕获、分类、汇总、退出码）
  已用可独立运行的子集与合成签名验证。

---

## 1. 入口总览与统一退出码

### 1.1 统一退出码语义（所有新 runner 一致）

| rc | 含义 |
|----|------|
| `0` | 全部适用检查 PASS（或清点类脚本默认只报告、不阻断） |
| `1` | 有真实 FAIL：漂移 / 编译 / 类型 / 断言 / 套件失败 |
| `2` | 用法错误，或清点脚本 `--fail-on-parse-error` 命中 YAML 解析错误 |
| `3` | NOT_RUN / fail-with-reason：缺工具链、SDK、凭据、平台或真实环境；**不是通过** |

> 说明：`3` 只用于「本机/本轮客观跑不了」并打印具体缺项；脚本自身异常（未捕获异常、参数解析 bug）
> 不属于 `3`，自检中未出现。

### 1.2 入口清单

| 入口 | 覆盖卡 | 作用 | 本轮实测 rc |
|------|--------|------|-------------|
| `bash ci/run-g00-gates.sh [--skip-rust] [--fail-on-backlog]` | G00-01/02/03/05 | G00 六步聚合（注册点/版本/总账/所有权/积压/Rust 测试） | **0** |
| `python3 tools/composition/check_registration_map.py` | G00-03 | 校验 `composition/registration-map.json`（8 注册点） | **0**（8/8） |
| `python3 tools/contract-versions/check_versions.py` | G00-03 | 校验 `contracts/common/contract-versions.json` ↔ 代码常量 | **0**（6/6） |
| `python3 tools/entry-ledger/validate_ledger.py` | G00-01 | 入口总账/平台矩阵/种子/unsupported 替代路径校验 | **0**（346 条） |
| `python3 tools/ownership/check_owners.py [--strict]` | G00-02 | 所有权无二义校验（27 entries / 51 展开模式） | **0**（18 WARN） |
| `python3 tools/integration-backlog/list_backlog.py [--group G00,G01,G16] [--fail-on-backlog] [--fail-on-parse-error]` | G00-05 | 清点 `integration-requests/**/*.yaml` 未处理清单 | **0**（默认清点） |
| `bash ci/run-wasm-client.sh [--build] [--runtime]` | G01-03 | wasm 产物 headless 冒烟 / 重建 / 运行时探针 | 默认 **0**；`--runtime` **3** |
| `bash ci/run-local-gates.sh [--quick\|--full] [--only a,b] [--skip a,b]` | G16-01 | 离线门禁聚合（8 个 gate） | 子集 **0**；全量 **1**（见 §4.1/§6） |
| `bash ci/run-cross-builds.sh list\|server\|desktop\|android\|android-release\|ios\|all` | G16-02/03 | 跨系统/移动构建预检 + 同源真实命令 | `list` **0**；各构建目标与 `all` **3** |
| `bash ci/run-e2e-local.sh [--suite e2e\|fault\|perf\|all] [--build]` | G16-04 | e2e/故障/容量本地 runner | e2e **0**、perf **0**；`all` 前序 **0** |
| `bash ci/run-observability-checks.sh [all\|health\|metrics\|logs\|recovery] [--require-live] [--drill ...]` | G16-05 | 健康/指标/日志/恢复检查 | `all` **3**（无 live 环境） |
| `python3 tools/observability/check_log_fields.py <file...>` | G16-05 | JSONL 时间戳/level/关联 ID 字段检查 | 好文件 **0** / 坏文件 **1** |

---

## 2. G00 逐卡落点

### 2.1 G00-01｜入口总账与范围冻结 —— 机器校验已落，人工展开/真实域验收仍在产品与前端组

**落地**
- `composition/entries.json`（既有，346 条 = 329 product + 17 showcase）与
  `contracts/common/entries.schema.json`（既有）由 `tools/entry-ledger/validate_ledger.py` 校验：
  entry_id 唯一、product 入口无未分配项、平台矩阵枚举有记录、`unsupported` 能力必须带 `alternative_path`
  （禁止用禁用按钮完成最终验收）、331 个 `onClick` 种子全部登记（`seed csv rows=331; registered seed_id=331`）。
- 聚合入口 `ci/run-g00-gates.sh` 第 3 步。

**本轮实测**：`validate_ledger.py` rc=0；`run-g00-gates.sh` rc=0。

**剩余具体缺口（不按百分比）**
1. 任务单要求的「逐一运行 10 个桌面页 + 27 个手机页，展开按钮/右键/长按/回车/拖拽/系统返回」属**人工/真机交互验收**，
   本轮只落机器可校验的总账与矩阵，未替代逐页走查；UI v2 新增 37 页（桌面 10、手机 27）中无 handler 的
   国家码、协议隐私链接、搜索地点、导航图标、状态搜索、转账更多/支付方式、订阅号搜索更多、个人码更多及
   showcase 设备/页面选择器，仍需前端组补 handler 与用例。
2. 每条入口的成功/空结果/参数错误/未授权/超时断网/取消、写操作重复提交、DB 迁移草稿与回滚、个人数据最小权限与
   日志脱敏等验收用例，需在对应域卡（G01~G11 等）以真实域实现补齐；mock 不得用于最终集成验收。

### 2.2 G00-02｜纯移动拆分与文件所有权 —— 无二义校验器已落；物理搬迁受写权限限制未做，18 条 WARN 待裁决

**落地**
- `tools/ownership/check_owners.py` 读 `composition/owners.json`（既有，27 entries / 51 展开模式）与
  `CODEOWNERS.proposal`，校验：登记路径无二义、owner 非空、CODEOWNERS 提案有同前缀规则、字面根存在。
- 结果：**0 error，18 warning**（`--strict` 可把 WARN 升级为 rc=1）。

**18 条 WARN 的具体性质（需 G00 裁决，非脚本 bug）**
- 9 条「CODEOWNERS 提案无同前缀规则」：`db/**`(G02)、`crates/platform/src/message*.rs`/`mailbox*.rs`/`sync*.rs`(G03)、
  `crates/platform/src/scan*.rs`(G07)、`deny.toml`(G16)、`licenses/**`(G17)，以及 **G11 缺 `@group-G11` 规则**。
- 9 条「登记路径字面根不存在于当前工作树」：`crates/platform/src/{accounts,security}.rs`(G02)、
  `crates/platform/src/{mailbox,message,sync}`(G03)、`crates/platform/src/scan`(G07)、
  `crates/platform/src/ledger`(G06)、`crates/platform/src/video`(G04)、`db`(G02)、`licenses`(G17)。
  根因是 `owners.json` 的 v1 拆分计划路径（如 `crates/platform/**`、`db/**`）与当前工作树实际 crate 重排不一致，
  需 G00 按现状对齐路径或在物理拆分后回填。

**剩余具体缺口**
1. 任务单要求的串行物理拆分 `ui/src-tauri/src/lib.rs`、`ui/src/ui.ts`、`platform/db.rs`、`client/execute.rs`
   **本轮明确未做**：`ui/src-tauri/**`、`apps/**`、`crates/**` 均在禁改清单；只交付所有权校验器与 WARN 清单。
2. 拆分后的兼容转发层、搬移前后关键 API fixture 与既有测试等价性，需 R1/前端/服务端 owner 在各自可写目录执行，
   并经 `integration-requests/G00/G00-02.yaml` 由 G00 串行合入。

### 2.3 G00-03｜契约版本与组合根冻结 —— 装配模块/清单/版本校验已落；真实串行注册受写权限限制未执行

**落地（均在授权写路径）**
1. `composition/composition-root.rs`（**新建，自包含 std-only**，`rustc --edition 2021 --test` 独立编译，6 个测试全过）：
   - `RegistrationPoint / CrateRegistration / ActionRegistration / CompositionRoot`，重复 crate/重复 action 装配期报错，
     提供有序 `plan()` 与 `render_plan()`，供 G00 串行执行与对账。
   - 头注释写明**六类真实注册位置与 owner**（领域代理不得直接改，只能写 IR 由 G00/R1/W1 串行注册）：
     1. 根 `Cargo.toml` `[workspace] members`（G00；新 crate 先落 `crates/<name>/Cargo.toml`，**不改 members**）；
     2. `ui/src-tauri/src/lib.rs` 的 `mod ...;`（R1）；
     3. `ui/src-tauri/src/core_bridge/dispatch.inc` 每个 action 一条 match 臂（R1）；
     4. `apps/desktop-web/src/shell/core-contract.ts` 的 `ACTIONS` 映射（W1）；
     5. `server/src/lib.rs`（或 `server/src/<domain>_mount.rs`）服务端挂载（服务端 owner）；
     6. `composition/action-registry.rs` 挂进 `crates/types`（REQ-G01-01-mount-registry，目标 `crates/types/src/lib.rs`）。
2. `composition/action-registry.rs`（**修改**）：新增 `pub const COMPOSITION_ENVELOPE_VERSION: u8 = 1`
   及对齐测试（7 个测试全过），与 `contracts/common/envelope.schema.json` 的 `version.const=1` 对齐。
3. `composition/registration-map.json`（**新建，8 个注册点**）+ `tools/composition/check_registration_map.py`：
   校验文件存在、present 锚点可在文件中找到、id 唯一、owner 非空；`status=pending-*` 只校验文件存在。本轮 **8/8 consistent**。
4. `contracts/common/contract-versions.json`（**新建，6 条配对 + 域契约扫描**）+
   `tools/contract-versions/check_versions.py`：校验 `contracts` 下版本与代码常量一致，失败 exit≠0。本轮 **6/6 entries consistent, 0 error**。

**三条版本线（避免误判为同一版本）**
- 跨面契约 `contract-v1` / `1.0`：`crates/types/src/contract.rs` `CONTRACT_VERSION=1.0`、`SCHEMA_VERSION="contract-v1"`
  ↔ `tools/codegen/contract.lock.json` `/contract=1.0`、`/schema_version=contract-v1` ↔ `envelope.schema.json` title。
- 组合根抽象信封 `v1`：`composition/action-registry.rs::COMPOSITION_ENVELOPE_VERSION=1` ↔
  `envelope.schema.json` `/properties/version/const=1`。
- 服务端/浏览器 wire `v2`：`crates/wire/src/lib.rs::PROTOCOL_VERSION=2` 为唯一真值
  （#685 起 `wxlike-core` 与 `wxlike-client-web` 共用 `wxlike-wire`，不再有浏览器镜像常量）。
- 入口总账 schema `entries-v1`：`composition/entries.json` 与 `contracts/common/entries.schema.json` 的
  `contract_version=entries-v1`。
- 域契约（calls/identity/media 等）各自版本号由扫描器核对；无 `/transport/request/version` 的非版本化域契约
  （content/favorites/relations/search/security）记 NOTE 跳过，不报错。

**剩余具体缺口**
1. **真实注册未执行**：根 `Cargo.toml` members、`ui/src-tauri/**`、`apps/**`、`crates/**`、`server/**` 均禁改，
   本轮只交付装配模块、注册清单、版本校验器与注册协议说明；把新 crate/action 真正挂进上述六处需对应 owner
   按 `integration-requests/G00/G00-03.yaml`（及各卡 IR）在波次收口时串行完成。
2. G00-03 验收要求的「JS 大整数/未知字段/未知枚举/旧协议 fixture 确定行为、同一 action 不重复注册、未授权命令全表面拒绝」
   中，重复注册已由 `CompositionRoot` 与 `action-registry` 单测覆盖；跨表面（HTTP/WS/QUIC）未授权拒绝与旧协议兼容
   fixture 需在服务端/客户端真实接线后由对应域测试证明，本轮不声称已完成。

### 2.4 G00-04｜服务端数据库生产迁移 —— 本轮明确不做（阻塞，不得假装完成）

**决策**：E 段（离线门禁 / 组合根 / WASM 加载闭环 / CI 本地 runner）**不包含 PostgreSQL 生产切库**。
已落可执行阻塞登记 `integration-requests/G00/G00-04-e-segment-blocker.yaml`（`status: blocked-out-of-scope`），
G00-04 在 `progress-snapshot.json` 维持 **PARTIAL**。

**具体缺项（6 项，解除前不得宣称生产迁移完成）**
| ID | 缺项 | 为何本轮阻塞 |
|----|------|--------------|
| `PG-PROD-TOPOLOGY` | 生产 PG 连接池/事务/时间/锁策略统一 + 非 root 只读根 fs 部署拓扑（协同 G16-02） | 无生产 PG 实例、部署环境与凭据；本地 SQLite 冒烟不能替代 |
| `PG-REAL-19-RUN` | 真实 PostgreSQL 19.0 稳定版全量迁移 + 域 repo `#[ignore]` 测试实跑记录 | 本轮无持久 PG19 服务与真实数据集；CI service container 冒烟只证 DDL/导入/恢复 |
| `PG-SHADOW-RECONCILE` | 影子读对账（SQLite 旧库 ↔ PG）、ID/seq/密文/余额/附件引用一致性导入与摘要核对 | 需真实旧库快照与双读窗口；导入工具已有但未在生产数据执行 |
| `PG-CUTOVER-WINDOW` | 停写切换窗口测量、可回退快照、禁止跨库临时双写与多 hub 各自 SQLite 事实库 | 涉及线上停写与资金数据，需发布窗口与值班演练（G16-05） |
| `PG-BACKUP-RESTORE-DRILL` | PG 物理备份/PITR 恢复演练在真实 PG 上的 RPO/RTO 实测 | 无 PG 实例与对象存储；SQLite restore-drill ≠ PG 恢复演练 |
| `PG-REPOS-REMAINING` | 剩余约 51 个旧 SQLite repo 切到 PG（`ci/jobs/policy/known-gaps.json` G00-04-PG 持续登记） | 域 owner 逐个迁移 + 真实 PG 测试，属 W2 波次 |

**已存在但不等于生产完成的资产**：PG 迁移链 M010-M025、`composition/data-import/` 导入器、
CI PG 冒烟 `ci/jobs/build/pg_platform_tests.sh`/`pg_data_import_*.sh`/`pg_restore_drill.sh`、
`deploy/production/backup.sh`/`restore-drill.sh`（SQLite 路径可跑）。
**解除条件**：稳定 PG19 实例（或 CI 持久 service container）+ 脱敏生产/准生产数据集；G16-02 拓扑与 G16-05 演练就绪；
影子读对账与停写方案经 G00 评审、回滚快照与资金分录保护到位；域 repo 迁移与 `#[ignore]` 测试在 PG 全绿。
解除后验证命令见该 IR `how_to_verify_when_unblocked`。

### 2.5 G00-05｜集成节奏、容量与发布标准 —— 积压清点已落；流程文件与生产 SLO 未新建/未实测

**落地**
- `tools/integration-backlog/list_backlog.py`：宽容解析异构 `integration-requests/**/*.yaml`（历史 IR 格式不完全统一），
  输出文件级与嵌套 PENDING/REVIEW/解析错误清单；默认 rc=0 只清点，`--fail-on-backlog` 有 PENDING 时 rc=1，
  `--fail-on-parse-error` 有 YAML 解析错误时 rc=2（解析错误默认只报告，因 G03/G05 历史坏文件在本批授权范围外）。
- 聚合进 `ci/run-g00-gates.sh` 第 5 步（`--fail-on-backlog` 可升级为阻断）。
- 既有 `docs/full-platform-delivery/integration-rhythm.md` 与 `ci/jobs/audit/check_integration_requests.py` 继续作为节奏/格式门禁。

**剩余具体缺口**
1. 任务单计划的 `composition/release-gates.md`、`composition/merge-train.yaml`、`composition/capacity-profile.json`
   本轮**未新建**（非 E 段硬性代码项，且容量 profile 需真实机型/数据集/SLO 实测）；合并队列在最新 main 重跑、
   发布清单可追溯到 CI 运行/签名产物/设备证据等流程要求，需 G00 在 W0–W5 持续补齐。
2. 容量基线仅有本机 debug 二进制的本地 perf 证据（见 §4.4，400 请求 / 604.31 rps / error 0），
   **不是生产 SLO**；冻结机型/数据集/消息延迟/内存/冷启动并由实测调整属 G16-04 真机与 G16-05 生产演练。
3. 全量功能发布要求「入口全 ACCEPTED 且外部阻塞为 0」：当前仍有 G00-04、G01-03 浏览器验收、G16 云/设备/PG 等
   外部阻塞（见 §5），发布清单必须诚实列未完成入口，不得标全量 ACCEPTED。

---

## 3. G01-03｜Rust WASM 网页可运行闭环（SEAM）—— 构建/加载脚本化已关，浏览器双账号验收仍阻塞

### 3.1 落地（`packages/wasm-client/**`、`tools/wasm-client/**`、`ci/run-wasm-client.sh`）

1. `tools/wasm-client/build.sh`：预检 `cargo/rustc/wasm-pack` 与 `wasm32-unknown-unknown` target（缺则 **exit 3**
   fail-with-reason），调用既有 `scripts/build-wasm.sh`（`wasm-pack build crates/client-web --target web
   --out-dir packages/wasm-client --release`，自带产物完整性检查），构建后自动跑 headless 冒烟。
2. `tools/wasm-client/smoke.mjs`（Node 内置 `WebAssembly`，**不依赖浏览器**）：
   - 校验 `package.json` 的 `main/types/files` 与落盘文件一致；
   - 校验 wasm magic `\0asm` 与非空、JS glue 可导入；
   - `initSync({module: bytes})` 实例化成功；
   - 校验 `WxlikeCore.new` + 8 个核心方法、`WxlikeSubscription` 导出面与 `wxlike-core.d.ts` 一致。
   - 退出码：**0** 通过 / **1** 实例化失败 / **2** 产物缺失 / **3** `--runtime` 缺浏览器 API（NOT_RUN）。
3. `ci/run-wasm-client.sh`：默认对现有产物跑冒烟；`--build` 走 `build.sh`；`--runtime` 透传运行时探针；`--help`。
4. 阻塞登记 `integration-requests/G01/G01-03-e-segment.yaml`（`status: headless-load-closed-browser-acceptance-blocked`）。

**本轮实测**：默认冒烟 **rc=0**（产物 `wxlike-core_bg.wasm=520660B`、`wxlike-core.js=41920B`、
`wxlike-core.d.ts=6577B`，导出面完整）；`--runtime` **rc=3**（Node 无全局 `indexedDB`，如实 NOT_RUN）；
`--build` 在前序后台实跑 **rc=0**（wasm-pack 构建 + 冒烟通过）；产物缺失路径机制为 rc=2。

### 3.2 headless 冒烟证明什么 / 不证明什么

- **证明**：产物二进制合法且可被 JS 运行时实例化（导入解析满足）；导出类/方法形状与 `.d.ts` 一致；
  包描述与落盘文件一致，不存在「package.json 指向空/缺失产物」的假成功。
- **不证明**：真实浏览器内的 IndexedDB / fetch / WebSocket / WebCrypto / Web Locks、双账号实时收发、
  刷新重放、离线 outbox 重放、订阅回调与 shutdown 释放。**不得把 Node 加载冒烟等同于网页端可运行验收。**

### 3.3 剩余具体缺口（浏览器验收，解除前 G01-03 维持 SEAM/PARTIAL）

1. headless Chromium + `wasm-pack test --headless`（或 Playwright/Puppeteer）依赖；
2. 可启动的 `wxlike-server`（`target/debug/wxlike-server` 或 docker compose）与测试账号；
3. 浏览器侧 IndexedDB 持久化与 Web Locks 租约的自动化断言（含 private 模式失败、配额、页面冻结恢复、跨 tab 互斥）；
4. 双账号消息/已读/撤回/重连 e2e 用例（`tests/e2e` 目前以 Tauri 原生桥为主）；
5. G10 桌面端/网页消费方接入 `packages/wasm-client` 的真实页面——`G01-03-R2` 已登记 wasm-browser job 与
   `client-web` 源码，但 **desktop-web 打包入口仍需接线**（`apps/**` 禁改，由 W1/G10 执行）。

解除后验证：`bash ci/run-wasm-client.sh --build` → `wasm-pack test --headless --chrome crates/client-web`
→ 启动 server 后跑 `ci/run-e2e-local.sh --suite e2e` 双账号套件（详见 IR `how_to_verify_when_unblocked`）。

---

## 4. G16 逐卡落点

### 4.1 G16-01｜统一云 CI 门禁与缓存 —— 离线聚合 runner 已落；云 Actions 与缓存/覆盖率门槛仍在 ci/jobs

**落地**：`ci/run-local-gates.sh` 把可离线执行的门禁串成一个 runner，全部调用仓库内真实检查器，不做假绿：

| gate | 实际命令 | 缺依赖行为 |
|------|----------|------------|
| `cargo-fmt` | `cargo fmt --all -- --check` | 缺 cargo → 3 |
| `cargo-clippy` | `--quick`：`cargo clippy --locked --manifest-path ui/src-tauri/Cargo.toml -- -D warnings`；`--full`：`--workspace --all-targets` | 缺 cargo → 3 |
| `cargo-check` | 同上 manifest/workspace 的 `cargo check` | 缺 cargo → 3 |
| `tsc` | `npm --prefix apps/desktop-web run typecheck` | 缺 `node_modules/.bin/tsc` → 3 |
| `lock-policy` | `node scripts/lock-policy/validate.mjs contracts/lock-policy.json` | 缺 node → 3 |
| `catalog-drift` | `cargo test --locked --manifest-path ui/src-tauri/Cargo.toml --test catalog_drift` | 缺 cargo → 3；链接缺系统库签名归类 NOT_RUN |
| `contract-drift` | `ci/jobs/contract/check_contracts.py` + `tools/contract-versions/check_versions.py` + `crates/types/fixtures/run_conformance.mjs` | 缺 python/node → 3 |
| `ir-audit` | `ci/jobs/audit/check_integration_requests.py` | 缺 python3 → 3 |

用法：`bash ci/run-local-gates.sh [--quick|--full] [--only a,b] [--skip a,b]`；退出码 0 全过 / 1 有 FAIL / 3 有 NOT_RUN 且无 FAIL。
runner 对输出做捕获与缺依赖签名分类（`unable to find library`、`cannot find -l`、`error: linker`、`no such subcommand`、
`webkit2gtk/libgtk-3/cargo-ndk/wasm-pack` 等），命中则把该 gate 记 NOT_RUN(3)，避免把「本机跑不了」误报成「代码失败」。

**本轮实测（当前脏树，`--quick` 全量，前序后台实跑；runner 重构仅改输出捕获/分类，未改各 gate 命令）**

| gate | 结果 | 根因归属（非本 runner bug） |
|------|------|------------------------------|
| cargo-fmt | **FAIL(1)** | 脏树他人未格式化 Rust 代码（`cargo fmt --check` 真实漂移） |
| cargo-clippy | **FAIL(101)** | `ui/src-tauri/build.rs:28` `doc-lazy-continuation` 被 `-D warnings` 拒绝；`ui/src-tauri/**` 禁改 |
| cargo-check | **PASS** | — |
| tsc | **FAIL(2)** | `apps/desktop-web/src/features/chat/conversation-list.tsx(96,33) Pin`、`(97,32) BellOff`、`secret-chat.tsx(69,36) convId 未用`；`apps/**` 禁改 |
| lock-policy | **PASS** | — |
| catalog-drift | 前序 **FAIL(101)**，本轮起按签名归类 | 链接缺 `-lgdk-3/-lwebkit2gtk-4.1/-lgtk-3/-latk-1.0/-lsoup-3.0/-ljavascriptcoregtk-4.1`（本机缺 GTK/webkit 开发库）；日志同时显示 `wxlike-server` lib `E0004 CatalogError::Persistence(_)` 未覆盖（`server/**` 禁改）。装齐系统库的 CI 上应真实编译/测试，若 E0004 仍在则 FAIL |
| contract-drift | **PASS** | check_contracts + 版本 6/6 + types fixture |
| ir-audit | **FAIL(1)** | `integration-requests/G03/G03-desktop-chat-blocks.yaml`（flow mapping）、`G05/G05-registration-round2.yaml`（block collection）历史 YAML 解析错误；在本批授权组之外 |

> 说明：重构后 `catalog-drift` 的最终 runner rc 未在本轮自检窗口内取得（完整编译超过 240s 超时，未跑到链接阶段）；
> 分类正则已用前序真实链接错误日志验证命中。`--only lock-policy,contract-drift` 本轮 **rc=0**，证明重构后 runner 正常。
> 全量聚合因 fmt/clippy/tsc/ir-audit 仍有真实 FAIL，聚合 rc=1 符合设计（不做假绿）。

**剩余具体缺口**
1. 云 CI 的缓存按锁/工具链隔离、最小权限、action pin SHA、安全路径覆盖率门槛与关键模块 `unwrap` 阻断，
   仍由 `ci/jobs/**/job.yml` 与 `ci/jobs/compose.py` 承担；本 runner 是本机离线镜像，不替代 GitHub Actions。
2. 上述 5 类 FAIL 需对应 owner 在禁改目录修复（`apps/**`、`ui/src-tauri/**`、`server/**`、G03/G05 IR），
   本批不越界修改；修复后用 `bash ci/run-local-gates.sh --quick` 复跑。

### 4.2 G16-02｜服务端和桌面跨系统构建 —— 预检/真实命令已落；本机无 docker/tauri/webkit，云 job 活跃

**落地**：`ci/run-cross-builds.sh`
- `server`：预检 `docker`，通过后执行与 `ci/jobs/server/job.yml` 同源命令
  `docker build -f containers/server/Dockerfile -t wxlike-server:local .` → `containers/server/verify-image.sh`
  → `containers/server/smoke.sh`（带 `WXLIKE_SMOKE_EVIDENCE`）。
- `desktop`：预检 `cargo/node/npm`、`tauri-cli`（或 `apps/desktop-web/node_modules/.bin/tauri`）、
  `pkg-config` 探测 `webkit2gtk-4.1/4.0`、`apps/desktop-web/node_modules`；通过后 `npm --prefix apps/desktop-web run build`
  → `cargo tauri build --manifest-path ui/src-tauri/Cargo.toml`。
- `list` 打印 job 映射；`all` 顺序跑 server/desktop/android/ios 并汇总（有 FAIL→1，仅 NOT_RUN→3）。

**本轮实测**：`list` **rc=0**；`server`/`desktop`/`all` 均 **rc=3**（fail-with-reason，打印具体缺项）。

**剩余具体缺口（无 SDK/无 docker）**
- 本机无 docker daemon → server 镜像构建/冒烟只能在带 docker 的 CI/部署机执行（云定义 `ci/jobs/server/job.yml` 活跃）。
- 本机缺 tauri-cli 与 webkit2gtk/gtk 开发库（`libwebkit2gtk-4.1-dev`/`libgtk-3-dev`），desktop 原生打包链不全；
  npm 依赖已在但不足以完成 `cargo tauri build`（云定义 `ci/jobs/desktop/job.yml` 活跃）。
- G16-02 验收项「三系统服务启动→登录→发送→重启恢复、Docker 非 root/secret 镜像层、桌面安装/卸载/更新与恶意更新签名拒绝、
  FFmpeg 依赖封装与 NOTICE 可重现」需 Linux/Win/macOS 云 runner 与签名证书，本机不声称完成。

### 4.3 G16-03｜Android/iOS 云构建、签名与设备证据 —— 预检与同源命令已落；无 SDK/凭据/macOS，云 job 当前退役态

**落地**：`ci/run-cross-builds.sh android|android-release|ios`
- `android`：预检 `cargo`、`java`、`cargo-ndk`、`ANDROID_HOME/ANDROID_SDK_ROOT`、
  rust target `aarch64-linux-android`（另建议 armv7/x86_64）、`apps/mobile-android` 原生工程；
  通过后执行 `cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o apps/mobile-android/app/src/main/jniLibs build -p wxlike-ffi --release`。
- `android-release`：在 android 预检之上再要求云 secret
  `ANDROID_KEYSTORE_BASE64 / ANDROID_KEYSTORE_PASSWORD / ANDROID_KEY_ALIAS / ANDROID_KEY_PASSWORD / ANDROID_CERT_SHA256`。
- `ios`：仅 macOS（`uname -s=Darwin`）+ `xcodebuild` + `apps/mobile-ios` 工程 +
  `APPLE_CERTIFICATE_BASE64 / APPLE_CERTIFICATE_PASSWORD / APPLE_PROVISIONING_PROFILE_BASE64 / APPLE_TEAM_ID`；
  Linux 直接 rc=3。

**云 job 现状（2026-12-06 核对 `ci/jobs`）**
- `ci/jobs/mobile/job.yml` 的 flutter APK 作业当前 `if: false`（ADR-29 D1「−Dart」退役过渡）；活跃原生路径是 cargo-ndk 交叉编译 wxlike-ffi。
- `ci/jobs/mobile-release/job.yml` 的 `ios-release` 当前 `if: false`，因 `apps/mobile-ios` 工程缺失（fail-closed）。

**本轮实测**：`android`/`android-release`/`ios`/`all` 均 **rc=3**，缺项逐条打印（android 缺 cargo-ndk/Android SDK/NDK/
target/原生工程；release 缺 5 个签名 secret；ios 非 macOS 且缺工程与 4 个 Apple 凭据）。

**剩余具体缺口（无云凭据/无 SDK/无 macOS）**
1. Android：cargo-ndk、Android SDK/NDK、三 ABI rust target、`apps/mobile-android` 原生工程（G16-03 原生 spike 未落地）；
   release 签名 5 个云 secret；真机安装/升级保留缓存、符号文件与版本对应、推送/来电/WebView/权限真机覆盖。
2. iOS：macOS + Xcode、`apps/mobile-ios` 工程、4 个 Apple 签名/描述文件凭据；archive/TestFlight ready artifact 与设备证据。
3. 无签名环境可产 unsigned 测试品，但**发布 Gate 仍阻塞**；测试账号资料不得进产物。

### 4.4 G16-04｜端到端、故障与容量门禁 —— 本地 runner 已落，e2e/perf 本轮实跑通过；跨端真机与故障 seed 待环境

**落地**：`ci/run-e2e-local.sh [--suite e2e|fault|perf|all] [--build] [--evidence-dir DIR]`
- `e2e` → `tests/e2e/ci.sh`（happy/error/timeout/restart + 故障/权限套件，自管 server 生命周期，端口 18099）；
- `fault` → runner 起停 server（端口 18098、随机 admin token、临时 DB/media）后跑 `tests/fault/run.py --suite all`；
- `perf` → `tests/perf/run.py --server-bin ... --budgets ci/jobs/performance/budgets.json`（自行 spawn server 采 `/health`）；
- 缺 server 二进制（`target/debug/wxlike-server` 或 `WXLIKE_SERVER_BIN`，可 `--build`）/python 依赖 → **NOT_RUN(3)**；套件真实失败 → **FAIL(1)**。

**本轮实测（当前 debug 二进制）**
- `--suite e2e` **rc=0**，证据 `tests/e2e/evidence/local/e2e/{smoke,errors,timeout,migration,privileges,restart-*}.json`。
- `--suite perf` **rc=0**，`tests/e2e/evidence/local/perf/performance.json`：400 请求、`throughput_rps=604.31`、
  `error_rate=0.0`；`health_p95=0.38ms`（预算 300）、`send_p95=15.48ms`（预算 1500）、`history_p95=1.37ms`（预算 800），均在预算内。
- `--suite fault` 与 `--suite all` 在前序后台实跑 **rc=0**（fault 证据 `migration.json/privileges.json/restart.json`；
  all 末行 `local e2e: all RUN and PASS`）。本轮复跑后确认无残留 `wxlike-server` 进程、18098/18099 端口已释放。

**剩余具体缺口**
1. 任务单要求「至少两账号两设备交叉覆盖桌面/Web/Android/iOS」：本机 e2e 以 Tauri 原生桥 + 本地 server 为主，
   跨端/真机与 Web 双账号（见 G01-03 §3.3）需设备与浏览器环境。
2. 消息杀进程与重连、资金回调重放、小程序越权、RTC 弱网、数据迁移失败等故障 seed 的完整注入与外部供应商专门 stage，
   需对应故障脚本/依赖与隔离环境；`tests/fault` 已能跑本地子集，不等于全部故障域覆盖。
3. 容量的延迟/内存/耗电需标准数据集与真机测量；本机 debug 数据仅作离线基线，超预算阻断卡以 CI/真机预算为准。

### 4.5 G16-05｜生产可观测、恢复与发布演练 —— 检查脚本已落；无 live 环境/PG/备份时如实 NOT_RUN

**落地**
- `tools/observability/check_log_fields.py`：检查 JSONL 每行时间戳、level、关联 ID（request/trace/operation）字段；
  好文件 rc=0、缺字段 rc=1（`--strict-nonjson` 可把非 JSON 行升级）。
- `ci/run-observability-checks.sh [all|health|metrics|logs|recovery]`：
  - `health`：GET `/health`，无环境默认 NOT_RUN，`--require-live` 时不可达即 FAIL；
  - `metrics`：GET `/metrics`（需 `WXLIKE_ADMIN_TOKEN`，缺 token/服务 → NOT_RUN，200 且含 `wxlike_` 前缀才 PASS）；
  - `logs`：跑字段检查 + 既有 `deploy/production/check-log-redaction.py` 密钥脱敏扫描（缺 `--log-file` → NOT_RUN）；
  - `recovery`：静态核对 `deploy/runbooks/{backup-restore,incident,rollback,migration,release}.md` 与
    `deploy/production/{backup.sh,restore-drill.sh,up.sh,check-log-redaction.py,observability.md}` 齐备且脚本可执行；
    `--drill --backup DIR` 实跑 `restore-drill.sh`（缺备份目录/sqlite3/PG → NOT_RUN）。

**本轮实测**：`all` **rc=3**（无运行中 server、无日志文件、无备份目录；`recovery-static` 子项 PASS）；
`logs` 喂合规 JSONL **rc=0**（并联动脱敏扫描）；`health --require-live` 不可达 **rc=1**；
`check_log_fields.py` 好文件 0 / 坏文件 1。

**剩余具体缺口（无真实环境）**
1. 无运行中的 `wxlike-server`、无 `/metrics` 管理员令牌、无真实 JSON 日志文件 → health/metrics/logs 只能 NOT_RUN；
   需在 staging/生产启动后用 `--base-url/--admin-token/--log-file` 复跑。
2. 恢复演练：SQLite `restore-drill.sh` 可在有备份目录 + sqlite3 时跑；**PG 物理/PITR 恢复演练需要 PG 实例与对象存储**，
   与 G00-04 同一阻塞（§2.4），RPO/RTO 实测未做。
3. 任务单要求的消息延迟/积压/ACK 年龄、交易差异、上传失败、RTC 质量、模型预算告警等指标与告警规则，
   以及镜像 digest、SBOM、签名证明、回滚手册绑定版本、发布清单含所有平台门禁结果，属云发布与生产环境交付，
   本轮只提供检查入口与静态齐备性核对，不声称已演练。

---

## 5. 阻塞总表（不做 PG / 无云凭据 / 无 SDK / 无真实环境）

| 阻塞类 | 涉及卡 | 具体缺项 | 解除方式（摘要） |
|--------|--------|----------|------------------|
| **不做 PG（本轮范围外）** | G00-04、G16-05 | 生产 PG19 实例、生产拓扑/非 root 部署、影子读对账、停写切换窗口、PG 备份/PITR 与 RPO/RTO、约 51 个 repo 迁移 | 见 §2.4 六项与解除条件；IR `G00-04-e-segment-blocker.yaml` |
| **无云凭据** | G16-03 | Android `ANDROID_KEYSTORE_BASE64/PASSWORD/KEY_ALIAS/KEY_PASSWORD/CERT_SHA256`；iOS `APPLE_CERTIFICATE_BASE64/PASSWORD/PROVISIONING_PROFILE_BASE64/TEAM_ID` | 在 mobile-release 受保护环境配置 secret，云 runner 复跑 |
| **无 SDK / 平台** | G16-02 | docker daemon；tauri-cli、webkit2gtk/gtk 开发库、`apps/desktop-web/node_modules` | 装 Docker Engine；`libwebkit2gtk-4.1-dev libgtk-3-dev` + tauri-cli + `npm ci` |
| **无 SDK / 工程** | G16-03 | cargo-ndk、Android SDK/NDK、`aarch64-linux-android` target、`apps/mobile-android` 工程；macOS+Xcode、`apps/mobile-ios` 工程 | 装 Android SDK/NDK 与 cargo-ndk、补原生工程；iOS 仅 macOS 云 runner |
| **无真实运行环境** | G16-04、G16-05、G01-03 | 运行中 server、测试账号、浏览器自动化、JSON 日志、真实备份目录、真机/跨端设备、外部供应商 stage | 起 server / 提供 staging 与设备 / 备备份与日志 / 配供应商 |
| **脏树他人 WIP（非本批阻塞但阻断全量绿）** | G16-01 | `apps/**` tsc 错误、`ui/src-tauri/**` fmt/clippy、`server/**` E0004、G03/G05 IR 解析错误 | 对应 owner 在禁改目录修复后复跑 `run-local-gates.sh` |

> 所有 `exit 3` 与 `blocked-out-of-scope` IR 都是**可执行阻塞项**：打印/登记了具体缺什么、在哪条命令复跑、
> 解除条件是什么；不是「待办占位」，也不是假绿。

---

## 6. 自检台账（2026-12-06，HEAD 985d08d + 当前未提交改动，vm/linux）

### 6.1 本轮会话实跑（脚本未再改动其逻辑，除 `run-local-gates.sh` 输出分类增强）

| 命令 | 真实 rc | 关键输出 |
|------|---------|----------|
| `bash ci/run-g00-gates.sh` | **0** | registration 8/8；versions 6/6；ledger 346（329+17）、seed 331；owners 0 error/18 WARN；composition rustc 测试 PASS |
| `bash ci/run-wasm-client.sh` | **0** | wasm 520660B / js 41920B / d.ts 6577B；WxlikeCore.new+8 方法、WxlikeSubscription |
| `bash ci/run-wasm-client.sh --runtime` | **3** | `NOT_RUN: --runtime 需要 IndexedDB`（Node 无全局 indexedDB） |
| `bash ci/run-cross-builds.sh list` | **0** | 打印 job→预检映射 |
| `bash ci/run-cross-builds.sh all` | **3** | `cross-builds: NOT_RUN (missing SDK/creds/platform; no fake green)` |
| `bash ci/run-observability-checks.sh all` | **3** | 无 live 环境；`recovery-static` PASS |
| `bash ci/run-local-gates.sh --only lock-policy,contract-drift` | **0** | `local gates: all PASS` |
| `python3 tools/integration-backlog/list_backlog.py --group G00,G01,G16` | **0** | 默认清点（含 G01 嵌套 pending） |
| `python3 tools/ownership/check_owners.py` | **0** | 27 entries / 51 patterns / 0 error / 18 warning |
| `bash ci/run-e2e-local.sh --suite e2e` | **0** | `[PASS] e2e`，证据 `tests/e2e/evidence/local/e2e/` |
| `bash ci/run-e2e-local.sh --suite perf` | **0** | 400 请求 / 604.31 rps / error 0.0；p95 均在预算内 |

### 6.2 前序自检（同工作树，结论仍有效）

| 命令 | 真实 rc | 说明 |
|------|---------|------|
| `python3 tools/composition/check_registration_map.py` | **0** | 8/8 points consistent |
| `python3 tools/contract-versions/check_versions.py` | **0** | 6/6 entries consistent, 0 error |
| `python3 tools/entry-ledger/validate_ledger.py` | **0** | 346 条、331 种子、unsupported 替代路径校验通过 |
| `python3 tools/ownership/check_owners.py` | **0** | 18 WARN（见 §2.2） |
| `rustc --edition 2021 --test composition/composition-root.rs` | **0** | 6 tests passed |
| `rustc --edition 2021 --test composition/action-registry.rs` | **0** | 7 tests passed |
| `bash ci/run-wasm-client.sh --build` | **0** | wasm-pack 构建 + headless 冒烟通过（后台 task-46） |
| `node tools/wasm-client/smoke.mjs`（产物缺失场景） | **2** | 产物缺失如实报错 |
| `bash ci/run-cross-builds.sh server/desktop/android/android-release/ios` | **3** | 各目标 fail-with-reason |
| `bash ci/run-observability-checks.sh logs`（合规 JSONL） | **0** | 字段 + 脱敏扫描通过 |
| `bash ci/run-observability-checks.sh health --require-live`（不可达） | **1** | 强制 live 时失败 |
| `python3 tools/observability/check_log_fields.py`（好/坏文件） | **0 / 1** | 字段检查正反例 |
| `bash ci/run-e2e-local.sh --suite all` | **0** | e2e+fault+perf 全 RUN PASS（fault 证据 migration/privileges/restart.json） |
| `bash ci/run-local-gates.sh`（全量 `--quick`，重构前） | **1** | fmt/clippy/tsc/ir-audit 真实 FAIL；catalog-drift 链接缺库 FAIL(101)；cargo-check/lock-policy/contract-drift PASS |

> 脚本自身质量：7 个 shell 脚本 `bash -n` 全过；6 个 Python 脚本 `py_compile` 全过；`smoke.mjs` `node --check` 通过。
> 自检后确认无残留 `wxlike-server` 进程，18098/18099 端口已释放。Rust 相关改动仅用 `rustc --test` 校验本批自包含模块，
> 未对禁改 crate 做 `cargo check` 之外的改动；`cargo check`（ui/src-tauri manifest）在前序全量门禁中 PASS。

---

## 7. 剩余具体缺口（按 owner，不含百分比）

**G00**
1. G00-01：37 页人工/真机交互展开与各入口六类用例、真实域验收（产品/前端/各域 owner）。
2. G00-02：按现状对齐 `owners.json` v1 路径与 `CODEOWNERS.proposal`（含补 G11 规则、消除 18 WARN）；
   串行物理拆分 `ui/src-tauri/src/lib.rs`、`ui/src/ui.ts`、`platform/db.rs`、`client/execute.rs`（R1/前端/服务端，禁改目录）。
3. G00-03：把组合根/action-registry 真正注册进根 Cargo.toml members、`ui/src-tauri`、`dispatch.inc`、
   `core-contract.ts`、`server/src/lib.rs`、`crates/types`（G00/R1/W1/G01-01 串行，走 IR）；跨表面未授权拒绝与旧协议兼容 fixture。
4. G00-04：PG 生产迁移六项缺项（§2.4），本轮明确不做。
5. G00-05：新建 `release-gates.md`/`merge-train.yaml`/`capacity-profile.json`；生产 SLO 与真机容量实测；发布清单诚实列阻塞入口。

**G01-03**
6. 浏览器双账号闭环（IndexedDB/WebLocks/fetch/WS/WebCrypto）、`wasm-pack test --headless`、desktop-web 打包接线（§3.3）。

**G16**
7. G16-01：修复脏树 `apps/**` tsc、`ui/src-tauri/**` fmt/clippy、`server/**` E0004、G03/G05 IR 解析错误；云 CI 缓存/权限/pin SHA/覆盖率门槛。
8. G16-02：docker、tauri-cli、webkit2gtk/gtk 开发库；Win/macOS/Linux 桌面签名/更新/恶意更新拒绝与三系统启动→登录→发送→重启恢复。
9. G16-03：Android SDK/NDK/cargo-ndk/工程与 5 个签名 secret；iOS macOS/Xcode/工程与 4 个 Apple 凭据；真机设备证据。
10. G16-04：两账号两设备跨端 e2e、杀进程/重连/资金回调重放/越权/RTC 弱网/迁移失败故障 seed、真机性能与耗电。
11. G16-05：live server/metrics/JSON 日志/真实备份；PG 物理/PITR 恢复与 RPO/RTO；告警规则、镜像 digest/SBOM/签名/回滚绑定版本。

---

## 8. 复跑命令（离线，vm/linux）

```bash
cd /home/user/Doubao/chats/38455306599034882/wxlike-audit
export PATH="$HOME/.cargo/bin:$PATH"

# G00 聚合（注册点/版本/总账/所有权/积压/Rust 测试）
bash ci/run-g00-gates.sh

# G01-03 wasm 闭环（默认冒烟；--build 重建；--runtime 探针）
bash ci/run-wasm-client.sh
bash ci/run-wasm-client.sh --build

# G16-01 离线门禁（子集快速验证 / 全量）
bash ci/run-local-gates.sh --only lock-policy,contract-drift
bash ci/run-local-gates.sh --quick            # 全量；当前脏树预期 rc=1（见 §4.1）

# G16-02/03 跨系统与移动构建预检（缺 SDK/凭据 → rc=3）
bash ci/run-cross-builds.sh list
bash ci/run-cross-builds.sh all

# G16-04 e2e/故障/容量（缺二进制 → rc=3；--build 可构建 server）
bash ci/run-e2e-local.sh --suite e2e
bash ci/run-e2e-local.sh --suite perf
bash ci/run-e2e-local.sh --suite all

# G16-05 可观测/恢复（无 live 环境 → rc=3；logs 需 --log-file）
bash ci/run-observability-checks.sh all
bash ci/run-observability-checks.sh logs --log-file <server.jsonl>
bash ci/run-observability-checks.sh recovery --drill --backup <DIR>   # 需真实备份 + sqlite3/PG
```

---

## 9. 本批新增/修改文件（均在授权写路径，未 commit）

**修改（1）**
- `composition/action-registry.rs`（加 `COMPOSITION_ENVELOPE_VERSION=1` 与对齐测试）

**新增（21）**
- G00：`composition/composition-root.rs`、`composition/registration-map.json`、
  `contracts/common/contract-versions.json`、`tools/composition/check_registration_map.py`、
  `tools/contract-versions/check_versions.py`、`tools/integration-backlog/list_backlog.py`、
  `tools/entry-ledger/validate_ledger.py`、`tools/ownership/check_owners.py`、
  `ci/run-g00-gates.sh`、`integration-requests/G00/G00-04-e-segment-blocker.yaml`
- G01-03：`tools/wasm-client/smoke.mjs`、`tools/wasm-client/build.sh`、`ci/run-wasm-client.sh`、
  `integration-requests/G01/G01-03-e-segment.yaml`
- G16：`ci/run-local-gates.sh`、`ci/run-cross-builds.sh`、`ci/run-e2e-local.sh`、
  `tools/observability/check_log_fields.py`、`ci/run-observability-checks.sh`、
  `integration-requests/G16/G16-e-segment-local-runners.yaml`
- 文档：`docs/plan/platform.md`（本文件）

> 运行产物（非手写交付）：`tests/e2e/evidence/local/{e2e,fault,perf}/` 证据 JSON、
> `packages/wasm-client/` 下 wasm-pack 构建产物（`wxlike-core_bg.wasm`/`.js`/`.d.ts`）、
> `/tmp/final-*.log` 自检日志；均未纳入提交。
