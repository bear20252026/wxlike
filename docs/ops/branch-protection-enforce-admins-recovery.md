# main 分支 `enforce_admins` 恢复操作手册（只读诊断 + 可执行方案）

- 仓库：`bear20252026/wxlike`
- 目标分支：`main`（默认分支）
- 诊断基准：`origin/main` = `230a187`（2026-12-18 实测）
- 诊断方式：`gh api` 只读查询；**本手册与 `scripts/gh-branch-protection/` 下脚本均未对仓库设置做任何写操作**。
- 适用 API 版本：GitHub REST `2022-11-28`（`?apiVersion=2022-11-28`），访问日期 2026-12-18。

> 本手册只交付**方案 + 可 dry-run 的脚本**。真正执行 `POST/DELETE/PUT` 写操作需要仓库 **admin/owner** 权限，且必须由有权限的人在拍板后执行；audit-gov 线不代执行、不 merge、不改仓库设置。

---

## 1. 现状证据（2026-12-18 只读实测）

### 1.1 经典分支保护（branch protection）

命令：

```bash
gh api repos/bear20252026/wxlike/branches/main/protection
```

关键字段（`--jq` 精简输出）：

```json
{
  "enforce_admins": false,
  "required_status_checks": {
    "strict": true,
    "contexts": ["gate"],
    "app_id": 15368
  },
  "required_linear_history": true,
  "allow_force_pushes": false,
  "allow_deletions": false,
  "required_conversation_resolution": false,
  "required_signatures": false,
  "lock_branch": false,
  "required_pull_request_reviews": null
}
```

解读：

- `enforce_admins.enabled = false`：**管理员当前不受分支保护规则约束**（可绕过 `gate`、线性历史等）。这正是本次要恢复的开关。
- 必需状态检查 `gate`（`strict=true`，GitHub Actions App `app_id=15368`）仍在；`required_linear_history=true`；禁止 force push / 删除分支。
- `required_pull_request_reviews = null`：当前**没有**强制 PR 审批人数要求（但 `gate` 检查仍必需）。

### 1.2 仓库 Rulesets

命令：

```bash
gh api repos/bear20252026/wxlike/rulesets
```

结果：`[]`（**没有任何 repository ruleset**）。因此当前保护完全来自经典 branch protection，不存在 ruleset 与经典保护叠加的情况。

### 1.3 为什么当前是 `false`（重要背景，恢复前必读）

`docs/direct-docs-merge.md`（生效 2026-12-18，用户指示）明确记录：

> 为允许管理员直接推送文档，`main` 分支保护的 `enforce_admins` 已由 `true` 改为未启用（`DELETE .../protection/enforce_admins`）。`required_status_checks`（`strict=true, contexts=["gate"]`）与 `required_linear_history` 对普通推送/代码 PR 仍保持原样。

即：**`enforce_admins=false` 是为"纯说明文档直推 main"有意设置的，不是误关。** 恢复 `true` 前必须确认团队已接受以下冲突：

1. 重新启用后，**管理员直推 `main` 也会被 `gate` 必需检查与线性历史约束**；`docs/direct-docs-merge.md` 描述的"纯文档 `git push origin HEAD:main` 直推"将被服务端拒绝（除非该次推送的 SHA 已有绿 `gate`，而直推通常不经过 PR/CI）。
2. 纯文档改动的合规路径应改为：**开 docs PR → `gate` 对 docs-only 分类放行 → squash merge**（见 §4 的"docs/** 豁免"正确层次）。
3. 若仍需保留"管理员紧急直推文档"的能力，正确做法不是长期关闭 `enforce_admins`，而是用 **ruleset 的 `bypass_actors`（actor 维度、可审计、`bypass_mode=pull_request`）** 授予指定 break-glass 团队/集成，见 §3.3。

---

## 2. 方案 A（推荐，最小可逆）：重新打开经典 `enforce_admins`

### 2.1 官方端点与方法（按 docs.github.com 原文，勿用错方法）

GitHub REST 文档 **"Set admin branch protection"**：

- 启用：`POST /repos/{owner}/{repo}/branches/{branch}/protection/enforce_admins`
- 停用：`DELETE /repos/{owner}/{repo}/branches/{branch}/protection/enforce_admins`

> 注意：任务书初稿曾写 `gh api -X PUT .../enforce_admins`。**现行文档中 `enforce_admins` 子资源用 `POST` 启用 / `DELETE` 停用**；`PUT /repos/{owner}/{repo}/branches/{branch}/protection` 是"整体更新分支保护"的另一个端点（其请求体里的 `enforce_admins` 是布尔字段）。对 `.../enforce_admins` 子资源发 `PUT` 会得到 405。本仓 `docs/ci-triggers.md`、`docs/direct-docs-merge.md` 里旧的 `-X PUT .../enforce_admins -f enabled=true` 写法已在本次文档订正中标注为过时。

依据（访问日期 2026-12-18，API 版本 2022-11-28）：

- **Set admin branch protection / Update branch protection** — <https://docs.github.com/en/rest/branches/branch-protection?apiVersion=2022-11-28>
- **About protected branches** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches>

### 2.2 用脚本执行（默认 dry-run，不写）

脚本：[`scripts/gh-branch-protection/enforce-admins.sh`](../../scripts/gh-branch-protection/enforce-admins.sh)

```bash
# 1) 只读查看当前状态（默认动作，不写）
bash scripts/gh-branch-protection/enforce-admins.sh status

# 2) dry-run 打印将要执行的命令（不发写请求）
bash scripts/gh-branch-protection/enforce-admins.sh enable

# 3) 确认无误后，由 admin 显式加 --execute 真正执行
bash scripts/gh-branch-protection/enforce-admins.sh enable --execute

# 回滚（重新关闭管理员强制）
bash scripts/gh-branch-protection/enforce-admins.sh disable --execute
```

脚本行为：

- `status`：`GET .../protection` 并打印 `enforce_admins` 布尔值。
- `enable`：默认只打印 `gh api -X POST .../enforce_admins`；加 `--execute` 才真正 POST。
- `disable`：默认只打印 `gh api -X DELETE .../enforce_admins`；加 `--execute` 才真正 DELETE。
- 不修改其它保护字段（`gate`、线性历史、禁 force push 等保持不变）。

### 2.3 执行前检查清单（admin）

1. 已备份当前保护配置：`gh api repos/bear20252026/wxlike/branches/main/protection > /tmp/main-protection.before.json`。
2. 确认 `gate` 检查对 **docs-only PR** 能绿（见 §4.1），避免启用后纯文档 PR 被卡死。
3. 通知团队：`enforce_admins=true` 后管理员也必须让新 SHA 有绿 `gate` 才能进 `main`。
4. 确认 `docs/direct-docs-merge.md` 的"直推 main"流程已被 docs PR 流程取代（或按 §3.3 配置 break-glass）。

### 2.4 回滚

```bash
bash scripts/gh-branch-protection/enforce-admins.sh disable --execute
# 等价：gh api -X DELETE repos/bear20252026/wxlike/branches/main/protection/enforce_admins
```

回滚后即恢复 §1.1 的 `false` 状态。

---

## 3. 方案 B（可选，现代化迁移）：用 Repository Ruleset 表达"管理员也被强制"

若希望用 ruleset 统一表达（ruleset 与经典保护会**叠加取并集**，建议二选一为主，避免双重配置困惑），提供模板：

- [`scripts/gh-branch-protection/ruleset-main.json`](../../scripts/gh-branch-protection/ruleset-main.json)

### 3.1 模板字段来源（全部按 docs.github.com 原文，不自创字段）

依据（访问日期 2026-12-18）：

- **Create a repository ruleset（REST）** — <https://docs.github.com/en/rest/repos/rules?apiVersion=2022-11-28>
- **Available rules for rulesets** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets>
- **Creating a ruleset for a repository** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/creating-a-ruleset-for-a-repository>
- **About rulesets** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets>

模板用到的字段（均在 REST 文档 schema 内）：

- 顶层：`name`、`target: "branch"`、`enforcement: "active"`（`disabled` / `active` / `evaluate`）、`bypass_actors`、`conditions`、`rules`。
- `conditions.ref_name.include` / `exclude`：分支 ref 模式，`~DEFAULT_BRANCH` 表示默认分支。
- `bypass_actors[]`：`actor_type` ∈ `Integration` / `OrganizationAdmin` / `RepositoryRole` / `Team` / `DeployKey`；`actor_id`（`OrganizationAdmin` 除外）；`bypass_mode` ∈ `always` / `pull_request` / `exempt`。
- `rules[]`：
  - `pull_request`，`parameters`：`allowed_merge_methods`、`require_code_owner_review`、`require_last_push_approval`、`required_approving_review_count`、`required_review_thread_resolution`、`required_reviewers`。
  - `required_status_checks`，`parameters`：`strict_required_status_checks_policy`、`do_not_enforce_on_create`、`required_status_checks[{context, integration_id}]`。
  - `required_linear_history`、`deletion`、`creation`、`update`（`update.parameters.update_allows_fetch_and_merge`）。

### 3.2 为什么模板里 `bypass_actors: []`

`enforce_admins` 的语义是"管理员也受保护约束"。在 ruleset 里对应做法是**不把仓库 admin 角色放进 `bypass_actors`**（空数组 = 没有任何 actor 可绕过）。模板据此设置。

> 模板里 `pull_request` 规则设 `required_approving_review_count: 0`：含义是"变更必须走 PR（PR-only），但不强制审批人数"，以最小改动对齐当前经典保护（当前 `required_pull_request_reviews=null`）。若团队希望强制至少 1 人审批，把该值改为 `1` 并按需打开 `require_code_owner_review` 等；注意这会新增合并约束，需团队拍板。

> 注意：ruleset 的 `bypass_actors` 是 **actor 维度**（某个 Team / Integration / RepositoryRole 能否绕过），**不是文件路径维度**。不要误以为把某个 actor 加进 `bypass_actors` 就能"只豁免 `docs/**`"——它对该 actor 的所有改动生效（`bypass_mode=pull_request` 时仅限 PR 合并场景，且会写审计记录）。

### 3.3 可选 break-glass（默认不启用）

若确实需要一个可审计的紧急文档通道，**由 admin 手动**在 `bypass_actors` 中加入指定 Team/Integration（示例，`actor_id` 必须替换为真实 ID，可用 `gh api repos/bear20252026/wxlike/teams` 或 `gh api orgs/bear20252026/teams` 查询）：

```json
"bypass_actors": [
  {
    "actor_type": "Team",
    "actor_id": 1234567,
    "bypass_mode": "pull_request"
  }
]
```

- `bypass_mode: "pull_request"`：该 actor 仅能在 PR 合并时绕过规则（仍需走 PR，且 GitHub 会记录 bypass 审计）；`"always"` 则可直接推送绕过，风险更高，不建议用于文档豁免。
- 这**不是** `docs/**` 路径豁免，只是"指定 actor 在 PR 场景可绕过"。路径级豁免见 §4。

### 3.4 应用 / 查看 / 删除（admin 执行，本线不代执行）

```bash
# 先 dry-run 校验 JSON 合法（不发请求）
python3 -m json.tool scripts/gh-branch-protection/ruleset-main.json >/dev/null && echo "json ok"

# 真正创建（admin；建议先在 GitHub UI 或用 evaluate 模式演练）
gh api -X POST repos/bear20252026/wxlike/rulesets \
  --input scripts/gh-branch-protection/ruleset-main.json

# 查看
gh api repos/bear20252026/wxlike/rulesets

# 删除（用返回的 ruleset id）
gh api -X DELETE repos/bear20252026/wxlike/rulesets/<RULESET_ID>
```

> 建议先把 `enforcement` 设为 `"evaluate"` 观察一段时间（只评估不拦截），确认 `gate` 上下文与 `integration_id=15368` 匹配后再改 `"active"`。模板默认 `"active"` 是目标态，admin 可自行改为 `evaluate` 演练。

---

## 4. 关于"`docs/**` 豁免"的正确写法（重点，避免自创字段）

任务书要求"含 `docs/**` 豁免的正确写法"。经核对 docs.github.com 现行 ruleset 语法，**branch ruleset 的 `conditions` 只支持 `ref_name`（分支名），不支持按文件路径（`docs/**`）作为条件**。因此不存在"在 ruleset `conditions` 里写 `docs/**` 就豁免必需检查"的字段。正确的分层做法如下。

### 4.1 真正的路径豁免发生在"检查层"：`gate` 对 docs-only PR 放行

本仓 `gate` 是必需状态检查（`contexts=["gate"]`）。`gate` 由 `.github/workflows/ci.yml` 的 `gate` job 与 `ci/jobs/build/gate.py` 聚合；`security.yml` 另有 docs-only 分类（`classify` → `docs_only`）。纯文档 PR 命中 `ci/jobs/policy/paths.json` 的 ignore 路径时，深作业被解释性跳过，`gate` 仍为绿。因此**启用 `enforce_admins` 后，docs-only PR 不需要 ruleset 路径豁免即可合并**——这是仓库已有的、被 CI 测试锁定的机制，而不是在 ruleset 里发明路径字段。

> 执行前应实测一条 docs-only PR 确认 `gate` 为绿（或在 `evaluate` 模式下观察），不要仅凭文档推断。

### 4.2 `bypass_actors`：actor 维度，不是路径维度

见 §3.3。它能让指定 Team/Integration 在 PR 场景绕过规则并留审计，但**不能限定为 `docs/**`**。任何声称"`bypass_actors` 可按 `docs/**` 路径豁免"的写法都是对语法的误用。

### 4.3 `required_reviewers.file_patterns`：审批路由（不是检查豁免）

`pull_request` 规则的 `required_reviewers[]` 支持 `file_patterns`（按文件路径模式把审批要求路由给指定 Team）。它解决的是"`docs/**` 由文档组审批"，**不是**"跳过 `gate` 必需检查"。字段原文见 REST rules 文档 `pull_request.parameters.required_reviewers`。

### 4.4 `file_path_restriction`：方向相反的 push 限制规则

ruleset 另有 `file_path_restriction` 规则（`parameters.restricted_file_paths` / `ignored_file_paths`），用于**限制**可推送的文件路径（push rule），它不是"合并时豁免必需状态检查"的机制，不要用它来实现 docs 豁免。

### 4.5 结论

- 想要"docs-only 改动不被重门禁卡住"：依赖 **§4.1 检查层 docs-only 分类 + 绿 `gate`**，无需改 ruleset。
- 想要"指定人/机器人在紧急 PR 上可绕过"：用 **§3.3 `bypass_actors`（actor 维度、`pull_request` 模式、可审计）**。
- 想要"docs 改动由文档组审批"：用 **§4.3 `required_reviewers.file_patterns`**。
- **不要**在 `conditions` 里自创 `file_path`/`paths` 字段，也不要把 `bypass_actors` 误当路径豁免。

---

## 5. 授权与边界

- 执行 §2/§3 的写操作需要仓库 **admin/owner**（经典保护与 ruleset 均要求管理员权限）。
- 本线（audit-gov）只产出本手册、dry-run 脚本与 ruleset 模板；**未执行任何 `POST/PUT/DELETE` 写操作，未 merge，未改门禁基线，未批量关闭 issue**。
- 若选择方案 B 且与经典保护同时存在，两者规则取并集；建议明确以哪一套为准并在团队内同步，避免双重保护导致的合并阻塞。

## 6. 依据清单（docs.github.com，访问日期 2026-12-18）

1. **Update branch protection / Set admin branch protection（REST，API 2022-11-28）** — <https://docs.github.com/en/rest/branches/branch-protection?apiVersion=2022-11-28>
2. **About protected branches** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches>
3. **Repository rulesets（REST，API 2022-11-28）** — <https://docs.github.com/en/rest/repos/rules?apiVersion=2022-11-28>
4. **Available rules for rulesets** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets>
5. **Creating a ruleset for a repository** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/creating-a-ruleset-for-a-repository>
6. **About rulesets** — <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets>
7. **Managing environments for deployment**（环境自动创建/管理员配置边界，任务 2 引用）— <https://docs.github.com/en/actions/deployment/targeting-different-environments/using-environments-for-deployment>
