# archive/sfu —— 已归档的 SFU 媒体转发 crate（wxlike-sfu）

> 归档时间：2026-12-20（issue #671 Phase 0 架构地基，独立 PR）。
> 状态：**冷备（cold archive）**。本目录已从根 `Cargo.toml` 的 workspace members
> 移除，`Cargo.lock` 中 `wxlike-sfu` 包块也已删除；**不参与 `cargo build/test`**，
> 仅保留源码历史供回溯。

## 为什么归档

- G09 通话媒体平面（WebRTC/SFU）在 0.6.0 范围冻结，真实媒体路径延后；
  `crates/sfu`（`str0m` 实现的多人 UDP 转发）当前没有任何 workspace 依赖方
  （归档前已 grep 确认：除自身外无 Cargo.toml 依赖，Cargo.lock 无反向依赖）。
- Phase 0 双轨冻结（见 `CONTRIBUTING.md`）先把「测而未接 / 无依赖」的媒体面移出
  活跃 workspace，避免它继续被依赖图守卫、CI 分类与文档当作在构建成员。

## 内容

- `Cargo.toml` / `src/`：原 `crates/sfu` 的 crate 清单与实现（`lib.rs`、`live.rs`）。
- `tests/`：`join_guards`、`live_cohost_guards`、`live_room`、`media_gates`、
  `receive_budget`、`three_party` 等真 UDP 验收测试（历史证据，不再运行）。

## 如何恢复（仅在媒体平面正式立项时）

1. `git mv archive/sfu crates/sfu` 移回活跃目录；
2. 在根 `Cargo.toml` 的 `workspace.members` 加回 `"crates/sfu"`；
3. 恢复 `scripts/dep_graph_guard.py` 的 `ENTRY_CRATES`、
   `scripts/dep_graph_baseline.json` 与 `ci/jobs/tests/test_ci.py` 的期望成员；
4. 用 `cargo metadata --locked` 重建/校验 `Cargo.lock`，并在 CI 恢复其测试。

归档前的历史提交可通过 `git log -- crates/sfu` 查看；本目录由 `git mv` 保留 rename 历史。
