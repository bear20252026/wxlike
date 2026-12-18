# 架构审计与目标设计（Phase 1）导航

本目录为 Phase 1 只读架构审计与目标设计文档集，基线 `origin/main @ 9fe3a6d`（0.4.3）：12 份审计/设计文档 + 8 份 ADR；工单结论以 `07-issue-register.md` 为准。

> **当前工作树（2026-12-13）的代码地图、目标分层与迁移顺序，见 [12-code-map-and-boundaries.md](12-code-map-and-boundaries.md)。** 00–11 是旧基线审计，读现状时以 12 为准。

## 审计与设计文档（12）

- **[00-summary.md](00-summary.md)**：总报告——8 个架构根因、111 条去重 IR 与一页结论。
- **[01-desktop-win-ui.md](01-desktop-win-ui.md)**：桌面新 UI（win + 保留 shell/lib）审计，D-01…D-28。
- **[02-tauri-bridge.md](02-tauri-bridge.md)**：Tauri/Rust 宿主与 core bridge 审计，R-01…R-24。
- **[03-server-api.md](03-server-api.md)**：服务端 `server/**` 与相关 crates 审计，S-01…S-31。
- **[04-android-v2.md](04-android-v2.md)**：Android v2（32 kt/44 页，WIP 未入库）审计，A-01…A-28。
- **[05-ci-release-quality.md](05-ci-release-quality.md)**：CI/发布/质量体系审计，C-01…C-20 与 gate 聚合器实测。
- **[06-qa-security-debt.md](06-qa-security-debt.md)**：跨端 QA/安全/技术债与根因聚类，Q-01…Q-34、RC-1…RC-8。
- **[07-issue-register.md](07-issue-register.md)**：统一工单底表，165 条去重为 111 IR，含跨审计勘误 E1…E8。
- **[08-target-architecture.md](08-target-architecture.md)**：目标架构顶层设计，8 根因各对应一条决策与验收。
- **[09-keep-rewrite-delete-merge.md](09-keep-rewrite-delete-merge.md)**：模块/资产 KEEP/REWRITE/DELETE/MERGE 去留清单。
- **[10-migration-roadmap.md](10-migration-roadmap.md)**：分阶段重构路线：PR 序列、依赖、验收、回滚、风险。
- **[11-external-blockers.md](11-external-blockers.md)**：外部阻塞清单（凭据/授权/他人决策）及状态。

## RFC 演进设计（#571 方向 1）

- **[15-rfc571-direction1-transport-ffi.md](15-rfc571-direction1-transport-ffi.md)**：RFC #571 方向 1（传输层拆分 + Android FFI 实时长连接 + 端侧共享内核）设计/验收文档：PR #576、#578、#580 均已合并（文档 PR #584 开放中）的依赖边界、FFI 事件协议、outbox/续期共享内核、验收对账、Android 真机步骤与分阶段回滚边界。

## RFC 演进设计（#571 方向 3）

- **[16-rfc571-direction3-relations-convergence.md](16-rfc571-direction3-relations-convergence.md)**：RFC #571 方向 3 阶段 2b 收尾文档：platform relations SQL 经 `RelExec` 薄端口收敛到 `wxlike_relations`（24 个 `*_via`；PR #581/#585/#587/#588/#590/#592/#594/#595 均已合并）的等价性范式、测试与 CI、刻意不做的剩余项及原因，以及 `arch_hotspots.py` 阶段 3 度量基线。

## 架构决策记录（ADR，8）

- **[ADR-001](adr/ADR-001-contract-single-source.md)**：契约作为唯一真值，其余由生成。
- **[ADR-002](adr/ADR-002-async-state-model.md)**：统一异步状态模型（8 状态），替代四端各自写法。
- **[ADR-003](adr/ADR-003-error-envelope.md)**：统一错误信封，禁止用空值表示失败。
- **[ADR-004](adr/ADR-004-storage-uniqueness-migration.md)**：唯一性由存储保证 + 版本化迁移。
- **[ADR-005](adr/ADR-005-no-dual-track.md)**：禁止追加式双轨并存，收敛必须带删除期限。
- **[ADR-006](adr/ADR-006-capability-probe.md)**：能力状态由运行时探针产生，不靠手写登记表。
- **[ADR-007](adr/ADR-007-android-v2-land-as-is.md)**：Android v2 以“原样平移”入库，不重写。
- **[ADR-008](adr/ADR-008-ci-tiers-and-triggers.md)**：CI 分层与触发模型，含 workflow scope 现实处置。

## 建议阅读路径

先读 [00](00-summary.md) 建立全局 → [07](07-issue-register.md) 工单底表（含勘误）→ [08](08-target-architecture.md) 目标架构 → [10](10-migration-roadmap.md) 落地路线；去留判断查 [09](09-keep-rewrite-delete-merge.md)，外部依赖查 [11](11-external-blockers.md)，域内细节回查 01–06，设计取舍查 `adr/`。

## 变更声明

本轮为 docs-only 提交：仅新增/修订 `docs/architecture/**`，**未改任何代码或配置**，未 push、未开 PR；文中 `file:line` 均指向基线 `9fe3a6d`，保持原样。
