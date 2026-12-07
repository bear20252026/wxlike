# 架构决策记录（ADR）索引

本目录存放**独立成文**的 ADR。仓库历史上的 ADR 并不都在本目录：

- **ADR-1 ~ ADR-24**：以决策表形式记录在
  [`docs/archive/master-blueprint.md`](../archive/master-blueprint.md)
  「第二部分：架构决策记录」。
- **ADR-26 / ADR-28**：以静态守卫脚本头注释形式落地，见
  [`scripts/adr28_async_db_guard.py`](../../scripts/adr28_async_db_guard.py)
  与 `scripts/guard_scope_guard.py`。
- **ADR-29（2026-11-15）**：移动端路线转向的决策记录分散在
  [`docs/mobile-support.md`](../mobile-support.md)、
  [`docs/full-platform-delivery/teams/G13.md`](../full-platform-delivery/teams/G13.md)
  顶部退役声明、[`ci/jobs/policy/disabled-jobs.json`](../../ci/jobs/policy/disabled-jobs.json)
  与 `crates/ffi/src/core_handle.rs` 的 D1/D3 注释中；当时未单独建文件。
- **ADR-11**（Flutter 统一基座）已被 ADR-29 取代，见 master-blueprint 修订标注。

## 本目录

| 编号 | 标题 | 状态 |
|---|---|---|
| [ADR-30](ADR-30-native-mobile-shells.md) | 移动端原生 Kotlin/Swift 壳 + 共享 Rust core（构建/CI/契约/证据收口） | Accepted（决策锁定；壳与绑定并行实现中，验证状态以 release-manifest 为准） |

> 编号连续性：ADR-29 之后为 ADR-30。新增 ADR 顺延编号，文件名使用
> `ADR-<编号>-<kebab-case-标题>.md`，正文含「状态 / 日期 / 背景 / 决策 /
> 验证边界 / 后果 / 参考」小节。
