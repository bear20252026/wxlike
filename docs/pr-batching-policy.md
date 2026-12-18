# 小改动累计合并约定（减少频繁 PR 与推送）

> 生效：2026-12-18（用户指示）｜目的：减少 PR 数量、CI 重跑与无效排队

## 规则

1. **代码改动 < 100 行的零散小改动不单独开 PR**：先留在本地分支 / worktree 累计 commit，与同一主题/同一模块的后续小改动凑成一个逻辑批次（累计 ≥ 100 行，或达到一个完整可交付单元）后再一次性推送并开 PR。
2. **减少 push 频率**：本地可累计多个 commit 后一次 `git push`；避免每改一行就 push 触发新一轮 CI（`concurrency.cancel-in-progress` 会取消旧 run，反复 push 只会浪费排队与 runner）。
3. **例外**：紧急线上/阻塞修复、用户明确要求立即合并的改动，可以不受 100 行限制单独走 PR；纯说明文档仍按 `docs/direct-docs-merge.md` 直推 `main`，不走 PR。
4. **不降低验证要求**：累计后的 PR 仍须 CI `gate` 全绿后 squash 合并；小改动（< 5000 行且不命中全量触发路径）自动走「小改动快车道」（见 `docs/ci-triggers.md`）——继续保留 fmt、改动包 clippy/test、contract、audit、unwrap、pg-integration、gate。
5. 禁止为了凑行数把无关改动硬塞进一个 PR，也禁止把未验证的代码直推 main。