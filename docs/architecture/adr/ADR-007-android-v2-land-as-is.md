# ADR-007 · Android v2 以"原样平移"入库，不重写

- **状态**：Accepted（Phase 1 设计，未实施）
- **日期**：2026-12-11
- **相关**：`08 §3`、`10 S5`、`04 勘误`

## 背景

本轮审计发现一个关键前提错误（已在 `04` 与 `07` 勘误）：

- Android v2 的 32 个 Kotlin 文件（44 个页面 Composable）**不在 `origin/main`（9fe3a6d）上**，而是用户本地工作区的**未跟踪文件**；
- 用户工作区 `wxlike-audit` 的 HEAD 是 `7e0ec8f`（0.4.1），`git status` 为 2 modified + 15 untracked；
- **0.4.1 → 0.4.3 之间，`apps/mobile-android`、`crates/ffi`、`crates/types` 零改动**（主控复核 `git diff --stat 7e0ec8f 9fe3a6d`），因此 v2 的 FFI 契约假设在 main 上依然成立。

v2 的质量现状（`04 §2`）：44 页里只有 `ChatsPage` 有完整三态；3 个文件接真 repo；零 ViewModel、零 `rememberSaveable`；`ChatsPageStateTest` 8 例是脏树未提交。

## 决策

1. **第一步只做平移**：把用户未跟踪的 v2 文件与测试**原样**提交入库（不改语义、不重构），让"代码在仓库里"这件事先成立。用户本地保留原目录不动。
2. **第二步补工程化**：`junit` 依赖、`testDebugUnitTest`、lint/detekt、CI 构建（CI 部分受 ADR-008 的 workflow scope 阻塞）。
3. **第三步再重构**：`UiState<T>` + ViewModel 逐页迁移（ADR-002），一次一页、带测试。
4. **第四步删旧**：v2 全量可用后删旧 `ui/` 包（ADR-005）。

**禁止**：在平移 PR 里顺手"优化" v2 代码——那会让用户无法用 `git diff` 确认自己的 WIP 是否被改动。

## 后果

**正面**：v2 不再只存在于一台机器上；后续重构有基线和测试；用户 WIP 零风险。

**负面/成本**：平移会把"未完成状态"（37 页纯 demo）带进 main，短期内 main 上的 Android 是"一半真一半假"。缓解：平移 PR 同时在 `capabilities.json` 里把这些页面标 `partial`，并在 CI 里加"demo 引用扫描"（`buildDemo*` 只允许出现在 `preview/`）。

**替代方案（已否决）**：让 v2 继续留在本地直到完成——已证明不可行（换机器/CI/审计都看不到它，本轮审计差点按"main 有 v2"得出错误结论）。

## 验收

1. 平移 PR 的 diff 与用户本地 `git status` 中 v2 文件**逐字节一致**（用 `sha256sum` 对比清单）。
2. 平移后 `assembleDebug` 成功，APK 可安装。
3. `ChatsPageStateTest` 8 例在 CI 跑绿。
4. `buildDemo*` 在 `ui/` 生产路径引用数为 0。
