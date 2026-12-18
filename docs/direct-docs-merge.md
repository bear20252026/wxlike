# 纯说明文档直接合并约定

> 生效：2026-12-18（用户指示）｜范围：`docs/**`、`**/*.md` 等纯说明文档

## 规则

- **纯说明文档改动不走 PR / CL，不进 CI，直接提交 `main`**（例如 `docs/**`、根目录/子目录 `*.md`、`design/**` 等 `ci/jobs/policy/paths.json` 的 `ignore` 路径）。
- 只要改动里混入了**任何**代码、配置、脚本、测试、workflow、契约或构建文件（`crates/**`、`server/**`、`scripts/**`、`ci/**`、`.github/**`、`Cargo.*`、`contracts/**` 等），就不再是纯文档，必须走正常 PR 流程并由 `gate` 判定。
- 代码 PR 的规则不变：`gate` 仍是唯一必需检查（`strict=true`），仍需 CI 绿后 squash 合并；小改动（变更行数 < 5000 行且未命中全量触发路径）走「小改动快车道」（见 `docs/ci-triggers.md`）。

## 直接合并步骤

1. 从最新 `origin/main` 建/切分支（或 detached），只改文档文件。
2. 自检改动路径全部是文档：

   ```bash
   git diff --name-only origin/main...HEAD
   ```

3. 直接推送：

   ```bash
   git push origin HEAD:main
   ```

## 配套设置与回滚

- 为允许管理员直接推送文档，`main` 分支保护的 `enforce_admins` 已由 `true` 改为未启用（`DELETE /repos/bear20252026/wxlike/branches/main/protection/enforce_admins`）。`required_status_checks`（`strict=true`, `contexts=["gate"]`）与 `required_linear_history` 对普通推送/代码 PR 仍保持原样。2026-12-18 只读复核：`enforce_admins.enabled=false`、`contexts=["gate"]`、`strict=true`、rulesets 为空。
- 这是流程约定而非技术强制：管理员 token 技术上也能绕过代码检查，**禁止**用于代码改动；只允许纯文档直推。
- **冲突提示**：一旦恢复 `enforce_admins=true`，管理员直推 `main` 也会被必需 `gate` 检查与线性历史约束，本文件的"纯文档直推 main"流程将被服务端拒绝；届时纯文档应改走 docs PR（`gate` 对 docs-only 分类放行）。恢复方案、ruleset 模板与 dry-run 脚本见 [`ops/branch-protection-enforce-admins-recovery.md`](ops/branch-protection-enforce-admins-recovery.md)。
- 如需恢复对管理员的强制约束（现行 REST 用 **POST** 启用；`PUT` 是整个 protection 更新端点，对子资源发 PUT 会 405）：

  ```bash
  # 建议先 dry-run：bash scripts/gh-branch-protection/enforce-admins.sh enable
  gh api -X POST repos/bear20252026/wxlike/branches/main/protection/enforce_admins
  # 回滚（再次关闭）：
  gh api -X DELETE repos/bear20252026/wxlike/branches/main/protection/enforce_admins
  ```