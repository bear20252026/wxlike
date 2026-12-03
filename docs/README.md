# docs/ 文档分层索引

> 本文件是 `docs/` 的入口索引（2026-12-03 建立）。仓库文档按"**现行规范 / 进行中台账 /
> 时点快照 / 规划参考 / 归档与工具数据**"分层，避免把历史审计快照误读成当前实现。
>
> **当前事实的权威来源**：代码本身、[`code-quality-audit.md`](code-quality-audit.md)（质量总账）、
> [`architecture-boundaries.md`](architecture-boundaries.md)（新旧并存边界）、
> `scripts/progress_snapshot.py`（UI v2 进度）、`scripts/unwrap-baseline.json`（unwrap 基线）。
> 历史文档里出现的"70 处 unwrap"等数字只属于当时快照，**当前生产代码 `unwrap/expect` 为 0**。

---

## 1. 现行规范与架构（优先阅读）

| 文档 | 作用 |
| --- | --- |
| [architecture-boundaries.md](architecture-boundaries.md) | 四处新旧并存边界：storage 端口化、UI v2、adminx、SQLite/PG 双栈；每条带代码符号锚点 |
| [code-quality-audit.md](code-quality-audit.md) | 质量总账：探针/门禁口径、unwrap 清零勘误、文件体量门禁（第九节） |
| [adminx.md](adminx.md) | 现行管理面 adminx（独立进程 `wxlike-admin`，只读平台库 + 写转发 + RBAC/MFA） |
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

## 3. 审计与阶段报告（时点快照，保留在根目录）

这些是特定日期/阶段的报告，**反映当时状态**；其中结论若与第 1 组或代码冲突，以现行来源为准。

| 文档 | 说明 |
| --- | --- |
| [audit-report.md](audit-report.md) | 已完成项审计报告；**保留在 `docs/` 根**，因 `crates/video/src/live.rs` 注释引用（Rust 本轮不改） |
| [security-audit-2026-10-22.md](security-audit-2026-10-22.md) | 深度安全审计报告（2026-10-22） |
| [g14-delivery.md](g14-delivery.md) | G14 交付说明：管理后台与运营闭环 |
| [p3-communities.md](p3-communities.md) | Zone C：社群层（社区/频道/话题）阶段报告 |
| [p3-mailbox.md](p3-mailbox.md) | P3 信箱（mailbox）已有与缺失 |
| [p4-report.md](p4-report.md) | P4 交付报告：运营合规 + 资金账本 + 通话房间 |
| [p5-report.md](p5-report.md) | P5 进度报告：直播控制面 + 小程序包签名（第一增量）；含"未在真机验证"锁定表述 |
| [task-order-audit-fixes.md](task-order-audit-fixes.md) | 外包任务单：审计修复批次（第四轮审计 + Tier 0 基准之后） |

## 4. 蓝图 / 功能对照 / 任务与交接（规划与参考）

> 多为设计与调研材料，部分是历史规划；**不代表当前完成度**。UI v2 实际进度只认
> `scripts/progress_snapshot.py`（101 卡：35 LANDED / 53 PARTIAL / 1 SEAM / 12 RETIRED）。

- 蓝图与方案：[master-blueprint.md](master-blueprint.md)、[miniprogram-blueprint.md](miniprogram-blueprint.md)
- 功能对照与差距：[feature-comparison.md](feature-comparison.md)、[feature-gap-matrix.md](feature-gap-matrix.md)、
  [wechat-parity-matrix.md](wechat-parity-matrix.md)、[wechat-scene-gap.md](wechat-scene-gap.md)
- 参考项目：[reference-projects.md](reference-projects.md)、[reference-quickmap.md](reference-quickmap.md)、
  [reference-mirror.md](reference-mirror.md)、[mars-network-assessment.md](mars-network-assessment.md)
- 任务与轨道：[task-assignment.md](task-assignment.md)、[WORK_BREAKDOWN.md](WORK_BREAKDOWN.md)、
  [parallel-tracks.md](parallel-tracks.md)、[task-ureq3-migration.md](task-ureq3-migration.md)
- 交接清单（历史时点）：[handover-2026-11-10.md](handover-2026-11-10.md)、
  [handover-2026-11-19.md](handover-2026-11-19.md)、[handover-r5.md](handover-r5.md)
- 合同：[outsourcing-contract.md](outsourcing-contract.md)

## 5. 归档与工具数据目录

| 路径 | 内容 |
| --- | --- |
| [archive/](archive/README.md) | **86 篇冻结的 `audit-*.md` 历史快照**（2026-10 ~ 2026-12 各轮审计），含分组索引；只用于追溯，不代表现状 |
| [bench/](bench/) | 质量探针 `quality_probe.py`、基线 `quality-baseline.json`、豁免 `quality-allowlist.json` 与 WP 笔记；门禁脚本在 `../scripts/quality-gate.py` |
| [full-platform-delivery/](full-platform-delivery/README.md) | 历史设计包（101 卡蓝图骨架，测试锁定"历史设计包/不是当前实现状态"）；其中 `tasks.json`、`group-assessment.json`、`progress-snapshot.json` 被 `scripts/progress_snapshot.py` 读取作为进度数据源 |

## 6. 仓库其他位置的相关台账

- 集成请求（120 份 yaml + 去重/状态校准台账）：[`../integration-requests/README.md`](../integration-requests/README.md)
- UI v2 进度权威源：`../scripts/progress_snapshot.py`（`python3 scripts/progress_snapshot.py`）
- unwrap 护栏基线：`../scripts/unwrap-baseline.json`（当前 `total: 0`）；护栏 `../scripts/count_unwraps.py`
- CI 文档真实性测试：`../ci/jobs/tests/test_docs_truth.py`

## 7. 文档维护纪律

1. **新增现行规范**：在本 README 第 1/2 节登记并使用相对链接。
2. **审计快照归档**：已完成、只作历史记录的 `audit-*.md` 移入 [`archive/`](archive/README.md)；
   移动前必须 `grep -rn "<文件名>"` 全仓（含 `ci/jobs/tests/`、`README`、`integration-requests/`、
   代码注释）并同步改写引用；移动后复跑 `python3 -m unittest ci.jobs.tests.test_docs_truth`。
3. **时点报告不升格为现状**：第 3/4 节文档的数字与结论以其发布日期为准；与现行来源冲突时以
   第 1 节、代码和脚本输出为准。
4. **链接纪律**：本索引与各文档使用相对路径；新增 markdown 链接后确认目标存在，避免断链。
5. **不改代码的文档任务**：本轮文档收敛不修改任何 `.rs`；若发现代码侧遗留入口，只在
   [architecture-boundaries.md](architecture-boundaries.md) §3.2 记录并给清理建议，由对应 owner 处理。
