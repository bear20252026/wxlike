# docs/ 文档分层索引（现行 / 归档）

> 本文件是 `docs/` 的入口索引（2026-12-03 重构）。仓库文档按 **现行规范 / 进行中台账 /
> 留根时点报告 / 留根历史规划（外部引用）/ 已归档 / 工具数据目录** 分层，避免把历史快照误读成当前实现。
>
> **当前事实的权威来源**：代码本身、[`code-quality-audit.md`](code-quality-audit.md)（质量总账）、
> [`architecture-boundaries.md`](architecture-boundaries.md)（新旧并存边界）、
> `scripts/progress_snapshot.py`（UI v2 进度）、`scripts/unwrap-baseline.json`（unwrap 基线）。
> 历史文档里出现的数字只属于当时快照，**当前生产代码 `unwrap/expect` 为 0**。

---

## 0. 现行阅读最小集（一眼该读哪几篇）

新接手 / 复核现状时，先读这 14 篇规范 + 第 2 节 PG 台账，即可覆盖当前架构与在途迁移：

1. [architecture-boundaries.md](architecture-boundaries.md) — 四处新旧并存边界（storage 端口化、UI v2、adminx、SQLite/PG 双栈），带代码符号锚点
2. [code-quality-audit.md](code-quality-audit.md) — 质量总账：探针/门禁口径、unwrap 清零勘误、文件体量门禁（第九节）
3. [adminx.md](adminx.md) — 现行管理面 adminx（#683 起嵌入 `wxlike-server` 进程、独立回环端口，只读平台库 + 共享平台句柄 + RBAC/MFA）
4. [threat-model.md](threat-model.md) — E2EE 威胁模型（只覆盖 E2EE，不宣称覆盖全部安全面）
5. [ai-command-surface.md](ai-command-surface.md) — IM 的 AI 命令面（命令/MCP tools 计数与代码同源，测试锁定）
6. [platform-facades.md](platform-facades.md) — Platform 门面归属表
7. [platform-surface.md](platform-surface.md) — `Platform` 公开面收缩记录
8. [domain-repo-rules.md](domain-repo-rules.md) — 旧仓储规则迁移：domain 只留规则，repo 只留 SQL
9. [hub-auth.md](hub-auth.md) — 长连接身份：凭据，不是 `user_id`
10. [api.md](api.md) — HTTP 契约片段
11. [video-control-plane.md](video-control-plane.md) — 视频面：播放面与控制面（issue #7/#8）
12. [mobile-support.md](mobile-support.md) — 移动端发布支持状态
13. [mobile-acceptance.md](mobile-acceptance.md) — Zone B 真机验收清单（未真机验证项不得算已验收）
14. [feature-reachability.md](feature-reachability.md) — 特性域可达性账（issue #295 · G00 · P1）

> 第 2 节的 6 篇 PG 迁移台账是**进行中**工作，G00-04 仍 open，不属于"已完成规范"。

---

## 1. 现行规范与架构（优先阅读）

| 文档 | 作用 |
| --- | --- |
| [architecture-boundaries.md](architecture-boundaries.md) | 四处新旧并存边界：storage 端口化、UI v2、adminx、SQLite/PG 双栈；每条带代码符号锚点 |
| [code-quality-audit.md](code-quality-audit.md) | 质量总账：探针/门禁口径、unwrap 清零勘误、文件体量门禁（第九节） |
| [adminx.md](adminx.md) | 现行管理面 adminx（#683 起嵌入 `wxlike-server` 进程、独立回环端口，只读平台库 + 共享平台句柄 + RBAC/MFA） |
| [threat-model.md](threat-model.md) | E2EE 威胁模型（只覆盖 E2EE，不宣称覆盖全部安全面） |
| [platform-facades.md](platform-facades.md) | Platform 门面归属表 |
| [platform-surface.md](platform-surface.md) | `Platform` 公开面收缩记录 |
| [domain-repo-rules.md](domain-repo-rules.md) | 旧仓储规则迁移：domain 只留规则，repo 只留 SQL |
| [hub-auth.md](hub-auth.md) | 长连接身份：凭据，不是 `user_id` |
| [api.md](api.md) | HTTP 契约片段 |
| [video-control-plane.md](video-control-plane.md) | 视频面：播放面与控制面（issue #7/#8） |
| [ai-command-surface.md](ai-command-surface.md) | IM 的 AI 命令面（命令/MCP tools 计数与代码同源，测试锁定） |
| [mobile-support.md](mobile-support.md) | 移动端发布支持状态 |
| [mobile-acceptance.md](mobile-acceptance.md) | Zone B 真机验收清单（未真机验证项不得算已验收） |
| [feature-reachability.md](feature-reachability.md) | 特性域可达性账（issue #295 · G00 · P1） |

## 2. 存储 / PostgreSQL 迁移台账（进行中，G00-04-PG 仍 open）

| 文档 | 作用 |
| --- | --- |
| [g00-04-storage-port.md](g00-04-storage-port.md) | Storage 端口与 `StorageProfile` 第一步；批次 14/15 现状与剩余 SQLite-only 链 |
| [g00-04-s2-m011-identity-compat.md](g00-04-s2-m011-identity-compat.md) | S2 · M011 身份兼容层与第一批 repo trait |
| [g00-04-s2-pg-target-dialect.md](g00-04-s2-pg-target-dialect.md) | S2 · PG 目标表集合口径修正（2026-11-21） |
| [g00-04-s3-m019-m022-pg-coverage.md](g00-04-s3-m019-m022-pg-coverage.md) | S3 · M019–M022 消息/关系/序列号 PG 覆盖与 parity 测试 |
| [g00-04-s4-data-import.md](g00-04-s4-data-import.md) | S4 · SQLite → PostgreSQL 数据导入工具链 |
| [g06-pg-recon-2026-11-21.md](g06-pg-recon-2026-11-21.md) | G06 / PG 迁移侦察报告（2026-11-21） |

> 迁移未完成：`integration-requests/G00/G00-04.yaml` 仍为 `UNBLOCKED_READY`，S2–S6 待办；
> 剩余 SQLite-only 链与受控错误语义见 [architecture-boundaries.md](architecture-boundaries.md) §1、§4。

## 3. 留根的时点 / 阶段报告（历史快照，因外部引用或 CI 锁定暂留 `docs/` 根）

这些是特定日期/阶段的报告，**反映当时状态**；其中结论若与第 1 组或代码冲突，以现行来源为准。
它们本可归档，但因下表"留根原因"无法在本轮权限内同步改引用，故保留在根目录并显式标注。

| 文档 | 说明 | 留根原因（不可在本轮移动） |
| --- | --- | --- |
| [audit-report.md](audit-report.md) | 已完成项审计报告 | `crates/video/src/live.rs` 注释引用（Rust 本轮不改） |
| [g14-delivery.md](g14-delivery.md) | G14 交付说明：管理后台与运营闭环 | `crates/admin/migrations/0001_g14_ops.down.sql`、`crates/admin/tests/g14_common/mod.rs` 注释引用；IR `G14/G14-02.yaml`、`G14/176-admin-authn-order.yaml` 引用 |
| [p3-mailbox.md](p3-mailbox.md) | P3 信箱（mailbox）已有与缺失 | `crates/platform/src/domain/read.rs`、`crates/platform/tests/read_mailbox.rs` 注释引用 |
| [p4-report.md](p4-report.md) | P4 交付报告：运营合规 + 资金账本 + 通话房间 | 仓库根 `README.md` 第 435 行链接（根 README 不在本轮可写范围） |
| [p5-report.md](p5-report.md) | P5 进度报告：直播控制面 + 小程序包签名（第一增量）；含"未在真机验证"锁定表述 | CI `ci/jobs/tests/test_docs_truth.py` 锁定文件路径与关键表述 |

## 4. 留根的历史规划 / 任务 / 交接 / 参考（外部硬引用，暂留 `docs/` 根）

同类历史规划文档已归档到第 5 节；以下 9 篇因被**代码注释、仓库根 README、THIRD-PARTY-NOTICES 或 .github 模板**
引用，移动会制造本轮无法修复的断链，故保留根目录。它们是历史材料，**不代表当前完成度**；
UI v2 实际进度只认 `scripts/progress_snapshot.py`。

| 文档 | 性质 | 留根原因 |
| --- | --- | --- |
| [task-assignment.md](task-assignment.md) | 外包任务书 / 通用规范（历史） | `crates/admin/src/lib.rs` 模块注释引用 `docs/task-assignment.md` §5 |
| [WORK_BREAKDOWN.md](WORK_BREAKDOWN.md) | 原始 14 WP 任务分解（历史） | `crates/platform/src/domain/users.rs`、`crates/platform/src/lib.rs` 注释引用；仓库根 `README.md` 第 49 行链接 |
| [parallel-tracks.md](parallel-tracks.md) | 并行开发契约（历史） | `crates/admin/src/lib.rs` 模块注释引用 `docs/parallel-tracks.md` 轨道 A |
| [handover-2026-11-10.md](handover-2026-11-10.md) | 历史交接清单（11-10） | 仓库根 `README.md` 接手入口链接；`full-platform-delivery/teams/G02.md` 引用 |
| [handover-2026-11-19.md](handover-2026-11-19.md) | 历史交接清单（11-19） | 仓库根 `README.md` 接手入口链接；`g06-pg-recon-2026-11-21.md` 引用 |
| [handover-r5.md](handover-r5.md) | R5 交接清单（历史） | 仓库根 `README.md` 接手入口链接；`handover-2026-11-10.md` 引用 |
| [miniprogram-blueprint.md](miniprogram-blueprint.md) | 小程序自研运行时方案（历史蓝图） | `THIRD-PARTY-NOTICES.md` 第 136 行引用 |
| [reference-mirror.md](reference-mirror.md) | 参考仓库 Tier 0 总表（调研材料） | `THIRD-PARTY-NOTICES.md` 第 57 行链接；IR `G00/reference-tier0-additions.yaml` 引用 |
| [reference-quickmap.md](reference-quickmap.md) | 参考项目快速查表（调研材料） | `.github/PULL_REQUEST_TEMPLATE.md` 第 9 行链接（.github 模板不在本轮可写范围） |

> 上述 9 篇属参考 / 任务 / 交接证据，遵循"归档不删除"原则；仅因外部引用暂留根。
> 待对应外部文件（代码注释、根 README、THIRD-PARTY-NOTICES、PR 模板）由 owner 同步后可再归档。

## 5. 已归档文档（`docs/archive/`，冻结 / 历史）

归档目录索引见 [archive/README.md](archive/README.md)。它包含：

- **86 篇 `audit-*.md`**：2026-10 ~ 2026-12 各轮安全 / 质量审计当时快照（只用于追溯，不代表现状）。
- **12 篇 2026-12-03 第二轮迁入的历史规划 / 时点 / 合同文档**（本轮从 `docs/` 根移入，引用已同步改写）：

| 归档文档 | 原性质 / 归档原因 |
| --- | --- |
| [master-blueprint.md](archive/master-blueprint.md) | 旧总蓝图（ADR-1~24、产品/技术树、路线表）；现行边界以第 1 节 architecture-boundaries 为准 |
| [feature-comparison.md](archive/feature-comparison.md) | 2026-10 WP 视角功能对照底稿（已被 feature-gap-matrix 扩展终版取代） |
| [feature-gap-matrix.md](archive/feature-gap-matrix.md) | 2026-10 四产品九域差距矩阵（时点快照） |
| [wechat-parity-matrix.md](archive/wechat-parity-matrix.md) | 旧微信功能对照矩阵（时点调研） |
| [wechat-scene-gap.md](archive/wechat-scene-gap.md) | 旧微信场景差距库（时点调研；IR G06 引用已改指 archive） |
| [reference-projects.md](archive/reference-projects.md) | 参考项目调研（2026-11-05 许可口径修订前的历史记录） |
| [mars-network-assessment.md](archive/mars-network-assessment.md) | Tencent Mars 弱网/保活调研（IR G03 引用已改指 archive） |
| [task-ureq3-migration.md](archive/task-ureq3-migration.md) | 旧 ureq3 迁移任务单（已完成的历史任务） |
| [outsourcing-contract.md](archive/outsourcing-contract.md) | 外包合同及附件清单（历史合同证据，归档不删除） |
| [p3-communities.md](archive/p3-communities.md) | P3 社群层阶段报告（时点快照；`api.md` 链接已改指 archive） |
| [security-audit-2026-10-22.md](archive/security-audit-2026-10-22.md) | 2026-10-22 深度安全审计报告（时点快照） |
| [task-order-audit-fixes.md](archive/task-order-audit-fixes.md) | 外包审计修复批次任务单（第四轮审计之后的历史批次） |

> 归档≠删除：以上文件仍在仓库内可追溯，仅从"现行阅读集"移出。冻结 archive 内部少量历史相对链接
> （如旧 `../teams/`、已删除代码文件的链接）为当时快照原貌，不代表当前可点达；本轮不回改冻结内容。

## 6. 目录与仓库其他位置的相关台账

| 路径 | 内容 |
| --- | --- |
| [archive/](archive/README.md) | 86 篇审计快照 + 12 篇第二轮迁入历史文档（共 98 篇内容文档 + 本目录 README）；只用于追溯 |
| [bench/](bench/) | 质量探针 `quality_probe.py`、基线 `quality-baseline.json`、豁免 `quality-allowlist.json` 与 WP 笔记；门禁脚本在 `../scripts/quality-gate.py`（本轮归质量门禁代理，未改动） |
| [full-platform-delivery/](full-platform-delivery/README.md) | 历史设计包（101 卡蓝图骨架，测试锁定"历史设计包/不是当前实现状态"）；其中 `tasks.json`、`group-assessment.json`、`progress-snapshot.json` 被 `scripts/progress_snapshot.py` 读取作为进度数据源 |
| [`../integration-requests/`](../integration-requests/README.md) | 120 份集成请求 YAML；机读状态索引 [`index.json`](../integration-requests/index.json) 与 [`INDEX.md`](../integration-requests/INDEX.md) |
| `../scripts/progress_snapshot.py` | UI v2 进度权威源（`python3 scripts/progress_snapshot.py`） |
| `../scripts/unwrap-baseline.json` | unwrap 护栏基线（当前 `total: 0`）；护栏 `../scripts/count_unwraps.py` |
| `../ci/jobs/tests/test_docs_truth.py` | CI 文档真实性测试（锁定 adminx/p5/threat-model/ai-command-surface 与 fpd 两篇） |

## 7. 文档维护纪律

1. **新增现行规范**：在本 README 第 1/2 节登记并使用相对链接；新增后确认目标文件存在。
2. **审计/历史快照归档**：已完成、只作历史记录的文档移入 [`archive/`](archive/README.md)；
   移动前必须 `grep -rn "<文件名>"` 全仓（含 `ci/jobs/tests/`、`crates/`、`scripts/`、仓库根 `README.md`、
   `THIRD-PARTY-NOTICES.md`、`.github/`、`integration-requests/`、代码注释），并同步改写引用
   （含 IR YAML 内的 `docs/...` 文本路径）；移动后复跑 `python3 -m unittest ci.jobs.tests.test_docs_truth`。
3. **外部硬引用不强行移动**：若文档被 `.rs`/`.sql` 注释、仓库根 README、`THIRD-PARTY-NOTICES.md`、
   `.github/` 模板引用，而本轮无权改这些文件，则**保留根目录**并在第 3/4 节注明原因，不得制造断链。
4. **时点报告不升格为现状**：第 3/4/5 节文档的数字与结论以其发布日期为准；与现行来源冲突时以
   第 1 节、代码和脚本输出为准。
5. **链接纪律**：本索引与各文档使用相对路径；移动文件后用链接检查确认无新增断链（冻结 archive 内
   历史原貌断链除外）。
6. **不改代码的文档任务**：本轮文档收敛不修改任何 `.rs`/`.sql`；若发现代码侧遗留入口，只在
   [architecture-boundaries.md](architecture-boundaries.md) §3.2 记录并给清理建议，由对应 owner 处理。

---

## 8. 2026-12-18 audit-gov 治理台账与操作手册（在途；待拍板项见各文）

| 文档 | 作用 |
| --- | --- |
| [ops/branch-protection-enforce-admins-recovery.md](ops/branch-protection-enforce-admins-recovery.md) | `main` 分支保护 `enforce_admins=false` 的只读证据、恢复方案（POST 启用 + Ruleset JSON 模板 + 默认 dry-run 脚本 [`../scripts/gh-branch-protection/enforce-admins.sh`](../scripts/gh-branch-protection/enforce-admins.sh)）；**只交方案与脚本，不代改仓库设置** |
| [ops/issue-ledger-2026-12-18.md](ops/issue-ledger-2026-12-18.md)（[CSV 全量](ops/issue-ledger-2026-12-18.csv)） | 110 条 open issue × 357 条 merged PR 交叉台账：建议关闭 11 条（**待拍板，本 PR 不执行 close**）、建议保留 25、待人工确认 43、无 PR 证据 31 |
| [release/release-pipeline-diagnosis-2026-12-18.md](release/release-pipeline-diagnosis-2026-12-18.md) | release.yml run=0、production-release 404、缺 TAURI secrets、provenance 9 CRITICAL、advisories RC=4 的逐条根因 + 修复步骤 + 授权矩阵 |

---

## 附：2026-12-03 本轮减量前后

- `docs/` Markdown 总数 **171 → 171**（移动不删除；`find docs -name '*.md' | wc -l`）。
- `docs/` 根目录文档 **47 → 35**（12 篇移入 `archive/`）。
- `docs/archive/` **87 → 99**（86 篇 audit 快照 + archive/README + 本轮 12 篇）。
- 处理方式：**归档 12**（移动 + 引用改写）、**保留 14**（第 3/4 节，外部硬引用或 CI 锁定）、
  其余 20 篇为现行规范 / 在途台账，另 README 索引自身 1 篇；**未删除任何文档**。
