# 架构决策记录索引（Phase 1，ADR-001…008）

> 这些是 0.4.3 基线设计的决策记录，**不是完成度声明**。当前实况与执行计划分别以 [../current-state.md](../current-state.md)、[../roadmap.md](../roadmap.md) 为准；后续新增 ADR 见 [docs/adr/README.md](../../adr/README.md)。

| 编号 | 标题 | 状态注记 |
| --- | --- | --- |
| [ADR-001](ADR-001-contract-single-source.md) | 契约作为唯一真值，其余由生成 | Accepted（设计）；落地状态见 current-state |
| [ADR-002](ADR-002-async-state-model.md) | 统一异步状态模型（8 状态） | Accepted（设计）；落地状态见 current-state |
| [ADR-003](ADR-003-error-envelope.md) | 统一错误信封，禁止用空值表示失败 | Accepted（设计）；落地状态见 current-state |
| [ADR-004](ADR-004-storage-uniqueness-migration.md) | 唯一性由存储保证 + 版本化迁移 | Accepted（设计）；落地状态见 current-state |
| [ADR-005](ADR-005-no-dual-track.md) | 禁止追加式双轨并存，收敛必须带删除期限 | **自 2026-12-25 起作为 roadmap 第 0 节强制约束执行** |
| [ADR-006](ADR-006-capability-probe.md) | 能力状态由运行时探针产生，不靠手写登记表 | Accepted（设计）；落地状态见 current-state |
| [ADR-007](ADR-007-android-v2-land-as-is.md) | Android v2 原样平移入库，不重写 | Accepted（设计）；历史执行记录 |
| [ADR-008](ADR-008-ci-tiers-and-triggers.md) | CI 分层与触发模型 | Accepted（设计）；以现行 `ci/jobs/**` 与 `docs/ci-triggers.md` 为准 |