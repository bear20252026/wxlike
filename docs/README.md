# docs/ 文档索引

> 更新：2026-12-28｜基线：`origin/main @ 1b1e8070`
>
> **唯一权威入口**：[`architecture/current-state.md`](architecture/current-state.md)（当前实况）与 [`architecture/roadmap.md`](architecture/roadmap.md)（现行路线图与验收参考，非审批门）。其余文档分为“现行专题”和“历史资料”；历史资料中的数字/计划不代表现状，仅作背景阅读。

## 1. 现行：架构与计划（先读）

| 文档 | 用途 |
| --- | --- |
| [architecture/README.md](architecture/README.md) | 架构文档入口与目标摘要 |
| [architecture/current-state.md](architecture/current-state.md) | 截至 2026-12-28 的目标 vs 实况、可复核指标、阻塞项与根因 |
| [architecture/roadmap.md](architecture/roadmap.md) | 现行路线图与验收参考（不是审批门）：Phase 0 建账、A 服务端单栈、B 桌面/Web 单核、C 删重复/死重、D 扩展；阶段可按依赖并行 |
| [architecture-boundaries.md](architecture-boundaries.md) | 现行架构边界摘要（旧长文已收口到 current-state/roadmap，本路径保留兼容引用） |
| [architecture/adr/](architecture/adr/) | ADR-001…008 决策记录（历史决策背景，不是完成度） |
| [adr/](adr/README.md) | 后续 ADR（当前含 ADR-30 原生移动壳与绑定收口） |

> 已从现行树移除的冲突/过期文档：`architecture/00`–`11`（旧 Phase 1 审计与旧路线）、`architecture/14`（旧质量门基线）、`architecture/15`–`16`（RFC #571 分轨设计）；`architecture/12` 仅保留到 current-state 的重定向。`parallel-tracks.md` 已降级为废止声明（“新增 crate 优先”不再有效）。历史原文可在 Git 历史与 GitHub issue 中追溯。

## 2. 现行：专题规范与操作文档

| 文档 | 用途 |
| --- | --- |
| [adminx.md](adminx.md) | 管理面：进程内回环 admin（`127.0.0.1:8090`）、RBAC/MFA 与平台令牌边界 |
| [mobile-support.md](mobile-support.md) / [mobile-acceptance.md](mobile-acceptance.md) | 移动端发布支持状态；真机验收清单（未真机验证不得算验收） |
| [mobile-native/README.md](mobile-native/README.md) | 原生移动壳边界/验收/缺口/发布清单 |
| [threat-model.md](threat-model.md) | E2EE 威胁模型（仅覆盖 E2EE，不宣称覆盖全部安全面） |
| [security/image-vuln-triage.md](security/image-vuln-triage.md) | 镜像漏洞分诊与豁免台账（当前安全运维） |
| [api.md](api.md) / [api-versioning-policy.md](api-versioning-policy.md) | HTTP 契约片段与 `/api/v1` 版本策略 |
| [hub-auth.md](hub-auth.md) | 长连接身份：凭据而非 `user_id` |
| [domain-repo-rules.md](domain-repo-rules.md) / [platform-facades.md](platform-facades.md) / [platform-surface.md](platform-surface.md) | 旧平台仓储/门面/公开面的收敛规则 |
| [feature-reachability.md](feature-reachability.md) | 特性域可达性账（含历史结论与后续更正，按文中“当前判定”阅读） |
| [ai-command-surface.md](ai-command-surface.md) / [video-control-plane.md](video-control-plane.md) | AI 命令面与视频控制面专题（计数由测试锁定） |
| [postgres-test-isolation.md](postgres-test-isolation.md) | 本地 PG 测试隔离 helper |
| [bench/a3_mqhub_concurrency.md](bench/a3_mqhub_concurrency.md) | Phase A3：MqHub 热路径 offload、`seq_concurrency_api` 去串行锁与投递 p95/p99 预算实测（2026-12-28） |
| [architecture/13-ffi-binding-pitfalls.md](architecture/13-ffi-binding-pitfalls.md) | UniFFI 生成/绑定踩坑记录 |
| [architecture/17-native-shell-boundary.md](architecture/17-native-shell-boundary.md) | 原生壳与 Rust 权责边界（`scripts/check-native-shell.py` 依据） |
| [old-ui-retirement.md](old-ui-retirement.md) | 旧 UI 退役台账（`OLD-UI-RETIREMENT` 2026-12-26 关闭；历史行号以标注为准） |

**流程与 CI（现行）**

- [direct-docs-merge.md](direct-docs-merge.md)：纯文档改动（仅 `docs/**`、`**/*.md` 等）直接提交 `main`，不进 PR/CI；混入代码必须走 PR。
- [pr-batching-policy.md](pr-batching-policy.md)：大批量少次数、≤5000 行、每批 1 PR/1 CI/1 squash。
- [ci-triggers.md](ci-triggers.md)：触发分类、快车道与全量矩阵；实现见 [`ci/jobs/README.md`](../ci/jobs/README.md)。

**运维与发布（现行）**

- [ops/pg-cutover-runbook.md](ops/pg-cutover-runbook.md)：SQLite → PG 19 割接演练/前置检查（生产割接未执行）。
- [ops/branch-protection-enforce-admins-recovery.md](ops/branch-protection-enforce-admins-recovery.md)：`main` 保护恢复方案。
- [release/version-tracks.md](release/version-tracks.md)：桌面/Android/iOS/Flutter-legacy 版本轨策略。
- [ops/issue-ledger-2026-12-18.md](ops/issue-ledger-2026-12-18.md)、[ops/ci-optimization-design-2026-12-19.md](ops/ci-optimization-design-2026-12-19.md)、[ops/merge-queue-evaluation-2026-12-19.md](ops/merge-queue-evaluation-2026-12-19.md)、[ops/kotlin-logic-burndown-2026-12-19.md](ops/kotlin-logic-burndown-2026-12-19.md)：带日期的治理/评估台账（结论以文件标注状态为准，未启用项不是现行制度）。

## 3. 历史资料（只作证据，不是现状/计划）

| 路径 | 性质 |
| --- | --- |
| [archive/](archive/README.md) | 冻结审计/旧规划快照（含 2026-10–12 的多轮审计），不反映 HEAD |
| ~~full-platform-delivery/~~ | 2026-10-24 冻结设计包（18 组 101 卡、旧 Flutter/str0m 设计）；**2026-12-29 已清理**，入口种子迁至 `composition/entry_seed.csv`、上游锚点迁至 `third_party/reviews/upstream_manifest.json`，原文在 Git 历史 |
| [handover-2026-11-10.md](handover-2026-11-10.md)、[handover-2026-11-19.md](handover-2026-11-19.md)、[handover-r5.md](handover-r5.md) | 历史交接快照（已加历史横幅；外部索引仍有引用，故留根） |
| [plan/](plan/) | 历史实施记录/模块契约（13 篇，代码注释与 integration-requests 仍引用；**不是现行计划**，现行只有 `architecture/roadmap.md`） |
| [WORK_BREAKDOWN.md](WORK_BREAKDOWN.md)、[task-assignment.md](task-assignment.md) | 早期任务分解/外包任务书（历史，外部注释引用） |
| [parallel-tracks.md](parallel-tracks.md) | 已废止的旧并行轨道契约（仅保留路径兼容；旧规则不再有效） |
| [audit-report.md](audit-report.md)、[code-quality-audit.md](code-quality-audit.md)、[p4-report.md](p4-report.md)、[p5-report.md](p5-report.md)、[release-0.4.2.md](release-0.4.2.md)、[release-evidence.md](release-evidence.md) | 时点审计/交付/发布报告（数字属于当时快照） |
| [win-action-matrix.md](win-action-matrix.md)、[win-real-demo-inventory.md](win-real-demo-inventory.md)、[win-service-contract.md](win-service-contract.md)、[ui-v5-macos-spec.md](ui-v5-macos-spec.md)、[ui-v5-win-spec.md](ui-v5-win-spec.md)、[legacy-ui-manifest.txt](legacy-ui-manifest.txt) | 旧桌面 UI/宿主阶段材料（Windows v5/旧壳） |
| [bench/](bench/) | 质量探针/基线数据与 WP 笔记（工具数据目录；脚本在 `scripts/quality-gate.py`） |
| [blockers/](blockers/)、[patches/](patches/)、[security/closure-0.5.0.md](security/closure-0.5.0.md)、[security/findings-13.md](security/findings-13.md) | 时点阻塞/补丁/安全整改证据；其中的旧 Phase 1 架构文档引用已随 00–11 移除而失效，仅作历史引用 |
| [release/0.5.0-evidence.md](release/0.5.0-evidence.md)、[release/release-pipeline-diagnosis-2026-12-18.md](release/release-pipeline-diagnosis-2026-12-18.md)、[release/p3-signing-preflight-checklist.md](release/p3-signing-preflight-checklist.md)、[release/workflow-patch-android-release.md](release/workflow-patch-android-release.md) | 历史发布证据/诊断（当前发布状态以 CI/代码为准） |
| [g00-04-*.md](g00-04-storage-port.md)、[g06-pg-recon-2026-11-21.md](g06-pg-recon-2026-11-21.md)、[g14-delivery.md](g14-delivery.md)、[ops/dependency-upgrade-ledger-2026-12-19.md](ops/dependency-upgrade-ledger-2026-12-19.md)、[ops/ci-proposals/](ops/ci-proposals/README.md) | 历史迁移/依赖/未激活提案（提案不生效） |
| [reference-mirror.md](reference-mirror.md)、[reference-quickmap.md](reference-quickmap.md)、[miniprogram-blueprint.md](miniprogram-blueprint.md)、[desktop-messaging-idempotency.md](desktop-messaging-idempotency.md)、[p3-mailbox.md](p3-mailbox.md) | 参考/历史设计材料（被外部通知/注释引用） |

## 4. 文档维护纪律

1. 现状事实记录在 `architecture/current-state.md`，路线与验收参考记录在 `architecture/roadmap.md`；其他专题可保留并在本页索引，描述现状/计划时与这两篇保持一致即可，不要求为每个 PR 绑定 Phase 或条目。
2. 新的历史报告移入 `archive/` 或在文件头加“历史快照 + 基线 SHA + 不代表现状”横幅；避免历史内容被误当作现行计划。
3. 删除/移动文档前先 `grep` 全仓（代码注释、`ci/jobs/tests/`、`.github/`、`integration-requests/`、`THIRD-PARTY-NOTICES.md`）；有硬引用又无法同步改代码时，保留短重定向/废止声明，不保留旧冲突内容。
4. 纯文档改动按 [direct-docs-merge.md](direct-docs-merge.md) 直接提交 `main`；混入任何代码/脚本/配置按仓库规则走 PR 并由 `gate` 判定。
5. 技术数字（文件数、crate 数、blockers、池数量、open gaps）更新时在 HEAD 上核对并注明日期/基线。