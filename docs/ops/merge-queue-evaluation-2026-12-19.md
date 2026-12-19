# Merge Queue 设计评估（2026-12-19，仅评估留档 · 本轮不启用）

> **状态：设计评估 / 留档，不是启用方案。**
>
> 用户明令「**不许碰分支保护 / 不执行任何 protection 写操作**」。因此本轮：
>
> - **不启用 merge queue**，不修改 `main` 分支保护、不做任何仓库设置写操作；
> - **不 push、不调用任何 GitHub 写 API**（`gh pr/issue`、protection POST/PUT/DELETE 等一律不做）；
> - 只做**只读复核**（`gh api GET`、`curl -L` 官方文档）与**本地文档撰写**。
>
> 本文把机制、现状、收益、风险、分阶段落地清单与回滚方式写清，供 owner 授权后实施；
> 所有「启用 / 改保护」步骤均标注 **【待授权 · 本轮禁止执行】**。
>
> 关联文档：
> - [`docs/ops/ci-optimization-design-2026-12-19.md`](ci-optimization-design-2026-12-19.md)
>   的 **P2-5**（strict 下 rebase 全量重跑、无 merge queue）与 **优化 6**（merge queue 评估）；
> - [`docs/ci-triggers.md`](../ci-triggers.md) §2.6（`enforce_admins` 现状）、§4（`push: main`
>   触发补丁与 scope 阻塞）；
> - [`docs/ops/branch-protection-enforce-admins-recovery.md`](branch-protection-enforce-admins-recovery.md)
>   （`enforce_admins` 恢复方案与 dry-run 脚本）。
>
> 基线：`origin/main = f4f28a47`（2026-12-19）；工作分支 `batch-ci-docs`，仅本地 commit。

---

## 1. 结论与前提

1. **本轮不启用 merge queue、不写分支保护。** 本文是 P2-5 / 优化 6 的细化评估，落地需
   owner 明确授权 **admin 权限**（分支保护写）+ **`workflow` scope**（改 `.github/workflows/**`
   与 `ci/jobs/generated/**`），并按 §6 分阶段走正常 PR + `gate`。
2. **现状不需要紧急启用**：`main` 保护 `strict=true` + 唯一 required context `gate` +
   线性历史，PR 门禁本身是绿的；merge queue 解决的是 **strict 带来的 rebase 重跑墙钟与
   runner 消耗**（P2-5），不是门禁缺陷。设计文档 §4.4 已明确「**不得通过关 strict、跳测试或
   `continue-on-error` 规避**」，merge queue 是被评估的合规缓解路径之一。
3. **启用前必须先完成代码侧准备**（§6 阶段 1）：`merge_group` 触发、select 的
   base/head 取值、`tier_for("merge_group")` 显式策略、gate 单测与文档；否则队列 run 要么
   不触发 required check 导致队列卡死，要么落 fail-safe 全矩阵浪费 runner（见 §3）。
4. 本文所有实测数字均来自 2026-12-19 的**只读** `gh api` / `curl` 复核，命令见 §9；
   队列本身的时长/分钟消耗**尚无实测**，需授权后用首个队列 run 回填（§5.2）。

---

## 2. 现状（只读可复核，2026-12-19）

### 2.1 `main` 分支保护（`gh api GET`，只读）

```bash
gh api repos/bear20252026/wxlike/branches/main/protection \
  --jq '{strict:.required_status_checks.strict,contexts:.required_status_checks.contexts,enforce_admins:.enforce_admins.enabled,linear:.required_linear_history.enabled,merge_queue:.required_merge_queue}'
```

2026-12-19 实测返回（只读）：

| 字段 | 值 | 含义 |
| --- | --- | --- |
| `required_status_checks.strict` | `true` | 合并前要求分支与 `main` 最新（strict 模式），`main` 前进后旧 PR 会 `BEHIND`，需 rebase 并重跑 CI |
| `required_status_checks.contexts` | `["gate"]` | **唯一** required context 是 `gate`（`gate` job 聚合 `ci/jobs/policy/required-checks.json` 的 22 个非 gate job） |
| `enforce_admins.enabled` | `false` | 管理员不受保护强制（2026-12-18 起为纯文档直推有意关闭，见 [`docs/ci-triggers.md`](../ci-triggers.md) §2.6/§4） |
| `required_linear_history.enabled` | `true` | 要求线性历史（merge method 选择需与之兼容，见 §4.2） |
| `required_merge_queue` | `null`（字段缺省/无启用配置） | **未启用 merge queue**；最终以仓库 Settings UI 为准，本轮不做写操作 |

> 注：经典分支保护 REST 响应中 merge queue 字段的暴露形式以官方 API 为准；`null`/缺省与
> 「未启用」一致。启用动作是分支保护设置里的 **Require merge queue**（§6 阶段 2）。

### 2.2 CI 触发面与 select / gate 控制面

- **workflow 事件**：`ci/jobs/workflows/ci.workflow.yml` 的 `on:` 仅
  `pull_request` / `workflow_dispatch` / `workflow_call`；live `.github/workflows/ci.yml`
  一致（YAML 中为 `pull_request: null` 等，即默认 types）。**无 `push`、无 `merge_group`**
  （`push: main` 触发补丁仍存档于 [`docs/patches/ci-push-main-trigger.patch`](../patches/ci-push-main-trigger.patch)，
  待 `workflow` scope；与本评估相互独立）。
- **concurrency**：`group: ci-${{ github.workflow }}-${{ github.ref }}` +
  `cancel-in-progress: true`（`ci.workflow.yml`）。PR 事件 `github.ref=refs/pull/<n>/merge`
  对同一 PR 稳定，连续 push 取消旧 run（设计文档 §4.3/P3-5 已实证）。
- **select 的 base/head 取值**（`ci/jobs/build/job.yml` 的 `select` job env）：

  ```yaml
  env:
    BASE_SHA: ${{ github.event.pull_request.base.sha || github.event.before }}
    HEAD_SHA: ${{ github.event.pull_request.head.sha || github.sha }}
  ```

  `BASE_SHA` 为空或全零时，select 走 `no usable base sha; forcing the full matrix`
  分支，以 `--changed-file unclassified/first-run` 触发 classify fail-safe（全部 target 置真、
  `full=true`）。
- **`tier_for` 无 `merge_group` 分支**：`ci/jobs/build/select_targets.py:38-63` 仅显式处理
  `pull_request`（默认 coarse full + ubuntu/windows）与 `push`（quick），其余事件
  （含 `merge_group`、`workflow_dispatch` 等）落到默认 `return "full", list(FULL_PLATFORMS)`
  （三平台）。
- **gate 聚合事件无关**：`ci/jobs/audit/job.yml` 的 `gate` job 为 `if: always()`，
  `needs` 22 个 job（`audit/job.yml:142-164`）；`ci/jobs/build/gate.py` 只读
  `NEEDS_JSON` / `SELECT_JSON` / `required-checks.json`，**不区分 `github.event_name`**，
  理论上 `merge_group` run 可复用同一套聚合，但需实测 check 上报（§3.4）。

### 2.3 痛点（P2-5 摘要）与 run 证据

- **strict=true 的代价**：`main` 前进后，已开 PR 需 rebase 到最新 `main` 才能合并；
  GitHub Actions **不按 tree hash 复用历史 run 结果**，rebase 后新 SHA 触发完整 ci。
  设计文档 P2-5 记录 #606 等 PR 曾因 `main` 前进出现 `BEHIND` 需 rebase 重跑（android 线实测）。
- **实测 run（只读 `gh api`，2026-12-19 复核）**：

  | run id | 分支/事件 | 结论 / 墙钟 | 关键 job 时长（秒） | 说明 |
  | --- | --- | --- | --- | --- |
  | [`50365395382`](https://github.com/bear20252026/wxlike/actions/runs/50365395382) | `up-ci-if` / `pull_request` | success，137s（18:53:43→18:56:00Z） | audit 59、select 5、gate 7；`mobile-android`/`mobile-ios` 均 skipped 0s，其余 job 全 skipped | #633 门控 + quick 车道实证：CI-only 小改动仅跑 audit/select/gate，gate 绿 |
  | [`50359031514`](https://github.com/bear20252026/wxlike/actions/runs/50359031514) | `up-core2` / `pull_request` | success，17m16s（18:18:53→18:36:09Z） | mobile-android 578、test(ubuntu) 443、pg-integration 400、clippy 208、mobile-ios 135、audit 53、gate 12 | **#633 合入前分支**（head `e5597d5`，早于 `ce84299` 18:56:25Z）；mobile 时长不代表 #633 后行为，test/pg/clippy 时长可作 quick 车道参考 |
  | [`50364787928`](https://github.com/bear20252026/wxlike/actions/runs/50364787928) | `up-gov-deps` / `pull_request` | **cancelled**，取消前 21m11s（18:50:20→19:11:31Z） | test(windows) 1234 cancelled、coverage 992、image 964、test(macos) 902 cancelled、desktop-package win/linux 841 cancelled、test(ubuntu) 810、native(win) 805、native(macos) 644、mobile-android 620、pg-integration 487、pg-migration 446、native(ubuntu) 422 | full-tier 时长分布参考（cancelled run，仅作量级，不作通过时长承诺）；与设计文档 §5.2/附录 A 一致 |

- **定性**（设计文档 §4.4）：strict 是有意的合并前最新性要求，**不建议放松**；缓解路径为
  缓存（优化 4）、merge queue（优化 6，本文）、批次合并（2026-12-19 政策）、
  `workflow_dispatch` 手动 full gate 合并后复验。

---

## 3. 机制设计评估

### 3.1 触发机制：必须新增 `merge_group` 事件

- GitHub 官方明确：**workflow 必须监听 `merge_group` 事件**，否则 PR 入队后 required
  status check 不会被触发上报，**合并会因 required check 缺失而失败**（见 §8 链接 2 原文要点）。
- `merge_group` 事件在 PR 被加入 merge queue、生成 merge group 时触发，活动类型当前仅
  `checks_requested`；它与 `pull_request` / `push` 是**相互独立**的事件。
- 队列运行在 GitHub 为队列创建的**临时分支**上：`refs/heads/gh-readonly-queue/{base_branch}`
  （本仓库即 `gh-readonly-queue/main/pr-<n>-<sha>`），其 SHA 与 PR 头部分支不同；
  `GITHUB_SHA` = merge group 的 SHA，`GITHUB_REF` = merge group ref（官方文档 §8 链接 1/2/4）。
- 对本仓库的含义：
  1. `ci/jobs/workflows/ci.workflow.yml` 的 `on:` 需加 `merge_group:`（compose 重生成 +
     同步 `.github/workflows/ci.yml` + `SHA256SUMS`，属阶段 1 代码 PR，**本轮不做**）；
  2. 队列 run 与 PR run 是不同 `github.ref`，现有 `concurrency` group 按 ref 隔离，
     不会与 PR/main run 互相取消（详见 §5.3 风险 2）；
  3. 队列临时分支上的 checkout、secrets、permissions 需与普通 PR run 一致（`contents: read`
     等），否则 select/checkout 失败会让队列条目失败出队。

### 3.2 select 的 `BASE_SHA` / `HEAD_SHA` 必须显式处理 merge_group 语义

**现状表达式在 `merge_group` 下的行为（设计推演，未改代码）**：

- `github.event.pull_request` 在 `merge_group` 事件下为空对象，
  `github.event.pull_request.base.sha` 取不到值；
- `github.event.before` 是 `push` 等事件的字段，`merge_group` 载荷的基线/头部 SHA 在
  `github.event.merge_group.base_sha` / `github.event.merge_group.head_sha`，
  因此 `github.event.before` 同样为空；
- 结果 `BASE_SHA=""` → select job 走 `no usable base sha; forcing the full matrix`
  fail-safe 分支：**能跑、不会错误变绿，但每次队列 run 都全 target + full 矩阵**，
  5000 行快车道与路径选路在队列 run 上失效，runner 浪费明显。

**建议表达式（阶段 1 实施，本文仅设计）**：

```yaml
env:
  BASE_SHA: ${{ github.event.merge_group.base_sha || github.event.pull_request.base.sha || github.event.before }}
  HEAD_SHA: ${{ github.event.merge_group.head_sha || github.event.pull_request.head.sha || github.sha }}
```

要点：

- `merge_group.base_sha` = 目标分支（`main`）基线 SHA；`merge_group.head_sha` = 队列合并
  提交 SHA；`base...head` diff 即该队列条目相对 `main` 的改动。
- 多 PR 同组（merge group 含多个 PR）时，`base...head` 是**组合改动**，classify 结果可能
  比单个 PR 更宽（更易触发 full），方向上是安全的 fail-safe；需在单测中固化。
- `github.event.merge_group` 在非 `merge_group` 事件下为 null，对 `.base_sha` 取值返回
  null 不报错，`||` 继续回落到 `pull_request` / `before`，不影响现有 PR/push/dispatch。
- `HEAD_SHA` 即便不显式取 `merge_group.head_sha`，`github.sha` 在队列 run 也等于 merge group
  SHA；显式写出是为了可读性与与 BASE 对称。
- 需补单测：`merge_group` 事件下 base/head 正确解析、字段缺失时回落与空值 fail-safe、
  组合 diff 的行数统计（`ci/jobs/tests/test_ci.py`，阶段 1）。

### 3.3 `tier_for("merge_group")` 需要显式策略（当前隐式落 full 三平台）

现状 `tier_for` 无 `merge_group` 分支，默认 `("full", FULL_PLATFORMS)`（ubuntu+windows+macos
三平台）。这在功能上安全（队列验证偏全量），但属于「隐式默认」，且可能浪费 runner。
候选策略：

| 策略 | 做法 | 优点 | 代价 / 风险 | 建议 |
| --- | --- | --- | --- | --- |
| A. 保守 full | 显式 `tier_for("merge_group") → ("full", FULL_PLATFORMS)`，队列 run 恒全矩阵 | 语义最稳，与「合并提交按最新 main 全量验证」一致；实现简单、易测 | 每个队列条目接近 full-tier 时长（见 §5.2），runner 分钟消耗高 | **首期建议**：先显式化消除歧义 + 单测，灰度稳定后再评估 B |
| B. 复用 PR 选路 | `merge_group` 视同 `pull_request`，按 `base...head` 行数/路径走 quick/full（含 5000 行快车道） | 省 runner，队列 run 与入队 PR 选路一致 | 多 PR 组合 diff 可能改变分类；需单测 + 真实队列 run 灰度；`mobile` OR 门与 `full_tier` 耦合需一并验证 | 阶段 3 评估，不进首期 |
| C. 混合 | 队列 run 至少 `full_tier=true`（保证深作业打开），但 `platforms` 按改动收窄 | 兼顾覆盖与分钟数 | 需改 tier/platform 组合语义与 gate 判定，复杂度高 | 暂不采用 |

无论选哪种，`gate.py` 事件无关的聚合逻辑不变；但 **gate 在 merge_group run 上的 skip 解释**
（尤其 mobile OR 组、`full_tier` AND 门）必须用 merge_group 形态的 `SELECT_JSON` 补单测。

**与 5000 行快车道的交互**：若选策略 B，队列 `base...head` 为组合 diff，多 PR 组更容易
达到 5000 行而自动回落 full（安全方向）；单 PR 组应与该 PR 的 pull_request run 选路一致，
需测试断言。首期策略 A 下快车道在队列 run 不生效（恒 full），属有意保守。

### 3.4 `gate` 在 merge_group 下的 required check 语义

- `main` 保护唯一 required context 是 **`gate`**；merge queue 要求所有 required status
  checks 在**队列合并提交（临时分支 head SHA）**上成功上报。
- `gate` job 为 `if: always()` + `needs` 22 项，`gate.py` 不区分事件，理论上 merge_group run
  会产出同名 `gate` check run；但启用前必须实测确认：
  1. merge_group run 中 `gate` 的 conclusion 为 `success`（含 `select_skips_job` 解释的
     skipped 聚合），check run 名称与保护 `contexts=["gate"]` **精确一致**；
  2. 队列临时分支上的 `gate` check 能被 merge queue 识别为该 merge group 的 required check
     （GitHub Actions 原生支持；第三方 CI 需额外跑在 `gh-readonly-queue/**` 分支树）；
  3. 若 workflow 未监听 `merge_group`，`gate` 不产生 → 队列条目永远等不到 required check，
     表现为队列卡住/合并失败（官方明确警告，§3.1）。
- **不要在启用队列时顺手新增 required context**：当前保护只有 `gate`；任何新增 required
  check 都必须先验证其在 merge_group run 上稳定上报，否则队列会被卡死。

---

## 4. 流程变更与 strict 交互

### 4.1 启用后的合并流程（【待授权 · 本轮禁止执行】，仅描述）

1. PR 的 `pull_request` run 上 `gate` 绿（入队前仍需满足现有 required checks）。
2. 有 write 权限的用户将 PR 加入队列（Merge when ready / 队列入口）；GitHub 在临时分支
   `gh-readonly-queue/main/pr-<n>-<sha>` 上把该 PR 改动与最新 `main`（及队列内已排队 PR）
   组合，触发 `merge_group` run。
3. 队列 run 的 `gate` 绿 → 队列按配置的 merge method 把合并提交合入 `main`；
   `gate` 红或 required check 失败 → 该 PR **自动出队**（官方：queue automatically removes
   the pull request），`main` 不受影响，修复后重新入队。
4. 队列参数（官方设置项，§8 链接 1）：
   - **Merge method**：`merge` / `rebase` / `squash`；
   - **Build concurrency**：同时派发的 `merge_group` webhook 数（1–100），限制并发 CI 构建；
   - **Status check timeout**：等待 CI 上报的超时，超时视为失败；
   - **Merge limits**：同一组合并的 PR 数下限/上限（1–100）及等待超时；
   - **Only merge non-failing pull requests**：是否只合入检查全绿的 PR。

### 4.2 与 `strict=true`、线性历史的交互

- 官方原文要点（§8 链接 1）：merge queue 提供与 **Require branches to be up to date before
  merging**（即 strict）相同的收益，但**不要求 PR 作者手动 rebase 并等待检查**；队列在
  「最新目标分支 + 队列内已排队 PR」的组合上验证后再合并。
- 因此启用队列后，strict 所要求的「PR 分支最新」由队列在合并提交上的重新验证承接；
  两者在分支保护 UI 中的并存/协同关系以启用时 GitHub 官方界面与**测试仓库实测**为准
  （本轮不写、不实测，不臆断 UI 互斥关系）。
- **线性历史兼容**：`required_linear_history=true`。若队列 merge method 选 `merge`
  （产生 merge commit），可能与线性历史保护冲突；授权后应优先评估 `rebase`/`squash`
  并在测试仓库验证，避免队列合并被线性保护拒绝。
- **`enforce_admins=false` 现状**：当前管理员可绕过保护；启用队列后队列要求对非管理员
  合并生效，是否对 admin 同样强制取决于 `enforce_admins`。授权启用时应一并决定是否恢复
  `enforce_admins`（方案见 [`branch-protection-enforce-admins-recovery.md`](branch-protection-enforce-admins-recovery.md)），
  并留存决策记录。

### 4.3 失败出队、重入队、取消与重试语义

- **失败出队**：队列 run 失败（`gate` 红、required check 失败、status timeout）→ PR 自动
  移出队列，队列继续处理后续条目；修复并 push 到 PR 分支后需**重新入队**（队列不自动重试
  同一失败条目，除非 GitHub 侧提供相应设置；以官方文档/实测为准）。
- **concurrency 取消**：现有 group 按 `github.ref` 隔离，每个队列条目 ref 唯一，正常不会被
  其他条目取消；但同一队列条目重试/重跑共享 ref，`cancel-in-progress: true` 可能取消旧
  run。启用后需实测该行为，必要时为 `merge_group` 细化 group（§5.3 风险 2）。
- **手动 rerun**：队列 run 可在 Actions 页面 rerun；若 rerun 后 `gate` 绿，队列是否自动继续
  以 GitHub 队列行为为准，需在测试仓库确认。
- **超时**：runner 排队严重时 status check timeout 会把条目判失败出队，需结合 runner 容量
  调大超时或提高 Build concurrency / runner 配额。

---

## 5. 收益、量化估算与风险成本

### 5.1 收益

1. **消除 main 前进后的手动 rebase + 全量重跑**（P2-5 核心痛点）：队列在合并提交上验证
   一次，替代「rebase 后 PR run 一次 + 合并后再复验」的重复劳动；作者无需为 main 前进反复
   rebase。
2. **减少合并后重复验证**：队列在「最新 main + 已排队 PR」组合上验证，降低不兼容改动合并
   后才暴露的概率（官方：ensure checks pass on latest target branch and queued PRs）。
3. **与批次合并政策契合**：2026-12-19「大批量、少次数」批次政策（[`docs/pr-batching-policy.md`](../pr-batching-policy.md)）
   下多个 PR 成组入队、按序验证合并，队列天然提供组合验证与串行化。
4. **不放松门禁**：`gate` 仍是唯一 required context，队列 run 与 PR run 同一套 fail-closed
   聚合；不引入 `continue-on-error`、不跳测试。

### 5.2 量化估算（基于本仓库实测 run；队列时长尚无实测）

- **quick 快车道（#633 后非 mobile 小改动）**：run `50365395382` 墙钟 **137s**，但该 run 是
  CI-only 轻量改动（仅 audit 59s + select/gate，其余全 skip），**不代表含 Rust 测试的 quick
  PR**；含 Rust 的 quick 参考 run `50359031514`（#633 前分支）墙钟 **17m16s**，其中
  test(ubuntu) 443s、pg-integration 400s、clippy 208s。
- **full tier**：run `50364787928`（cancelled，取消前 21m11s）并行 job 时长分布：
  test(windows) 1234s（cancelled）、coverage 992s、image 964s、test(macos) 902s（cancelled）、
  desktop-package win/linux 841s（cancelled）、test(ubuntu) 810s、native(win) 805s、
  native(macos) 644s、mobile-android 620s、pg-integration 487s、pg-migration 446s、
  native(ubuntu) 422s（cancelled run 仅作量级参考，非通过时长）。
- **估算逻辑（非承诺）**：merge queue 每合并一个 PR 增加一次队列 run（首期策略 A 保守 full，
  量级接近 full-tier 并行关键路径），但可减少 main 前进后 PR rebase 重跑次数与合并后人工
  复验；**净收益取决于 main 前进频率、PR 排队密度、runner 容量与队列并发设置**。
- **runner 分钟数**：队列 run 与 PR run 并行消耗 Actions 分钟；Build concurrency（1–100）
  限制并发，失败出队/重试会额外消耗。**授权后必须用首个真实队列 run 的
  `gh run view <run-id>` 回填墙钟、job 时长与分钟消耗**，本文不把估算当结论。

### 5.3 风险 / 成本清单

1. **select base/head 语义落空**：`merge_group` 下现有表达式取不到 base → fail-safe 全矩阵
   （能跑但浪费）；显式取值（§3.2）与单测完成前不应假设队列选路正确。
2. **concurrency 与取消语义**：现 group 按 `github.ref` 隔离，队列临时 ref 唯一、默认不与
   其他 run 互取消；但同条目重试共享 ref，`cancel-in-progress: true` 的影响需实测，必要时
   为 `merge_group` 单独设计 group（如追加事件段），并补测试。
3. **workflow 必须跑在 merge_group 分支树**：未监听 `merge_group` 或 checkout/secrets/
   permissions 不兼容会导致 required check 不上报、队列卡死（官方明确警告）。
4. **required checks 计数 / 名称**：保护仅 `gate` 一个 context；merge_group run 的 check 名
   必须精确匹配；新增 required context 前必须验证其在队列 run 稳定上报。
5. **取消 / 重试 / 超时**：失败自动出队、status timeout 出队、concurrency 取消、手动 rerun
   的联动需在测试仓库灰度；队列条目与 PR 合并状态的联动（mergeable、自动合并）需验证。
6. **5000 行快车道交互**：策略 B（复用 PR 选路）下组合 diff 可能改变行数/路径分类；首期
   建议策略 A 保守 full，策略 B 待阶段 3。
7. **runner 分钟与排队**：队列 run 增加分钟消耗与排队等待；Build concurrency、status
   timeout、merge limits 需按 runner 配额调参，避免队列积压。
8. **admin 授权与审计**：启用/修改队列属分支保护写操作，需 **admin** 权限；当前本机 token
   scope 仅 `gist, read:org, repo`（见 [`docs/ci-triggers.md`](../ci-triggers.md) §4），
   **无 workflow scope、无 admin 写权限**，且本轮用户明令零写操作；任何启用都需 owner
   显式授权并留存请求/响应审计。
9. **`enforce_admins=false`**：管理员可绕过保护；队列是否约束 admin 取决于该设置，授权时
   一并决策（§4.2）。
10. **线性历史 / 合并方式**：`required_linear_history=true` 与队列 merge method
    （merge/rebase/squash）的兼容性需核对，避免队列合并被拒。
11. **与并行批次线的协调**：schedule 巡检、audit 拆分、test 分片、pg 分层、Gradle/npm
    cache、mobile-apk paths 等改动在其他 worktree 并行推进；`merge_group` 触发与 select
    表达式改动应在这些线收口、rebase 到最新 `main` 后再实施，避免冲突与重复验证。
12. **流程变更成本**：队列改变合并交互（入队、等待、出队、重入队），需向贡献者同步操作
    说明；初期可能因配置/超时/runner 容量产生排队与出队抖动，需灰度与回滚预案（§7）。

### 5.4 需要 admin 授权的操作清单（本轮一律不执行）

- [ ] 在 `main` 分支保护中启用 **Require merge queue**（Settings → Branches → main protection，
      或授权后用官方 REST 写端点；本轮不调用任何写 API）。
- [ ] 配置队列参数：merge method、Build concurrency、Status check timeout、Merge limits、
      Only merge non-failing PRs。
- [ ] 确认 required contexts 仍为 `["gate"]`，并验证 merge_group run 上报 `gate` success。
- [ ] 决定是否同步恢复 `enforce_admins`（见 branch-protection-enforce-admins-recovery.md）。
- [ ] 授权具备 `workflow` scope 的凭据推送 `.github/workflows/**` 与 `ci/jobs/generated/**`
      （当前 token 无此 scope，见 ci-triggers.md §4）。

---

## 6. 分阶段落地清单（待授权；本轮仅完成阶段 0）

> 硬约束：本批次（`batch-ci-docs`）**只改两个文档**（`docs/ci-triggers.md` 与本文件），
> 不改 `ci/**`、`.github/**`、`scripts/**`。以下阶段 1/2 是**未来授权后的实施清单**，
> 不在本批次执行。

### 阶段 0：本轮已完成（零 GitHub 写）

- [x] 只读 `gh api GET` 复核 `main` 保护（strict/contexts/enforce_admins/linear/merge_queue）。
- [x] 只读 `gh api` 复核 run `50365395382` / `50359031514` / `50364787928`。
- [x] `curl -L` 核验官方文档链接 HTTP 200（§8）。
- [x] 静态阅读 `ci/jobs/build/job.yml`、`select_targets.py`、`gate.py`、`ci.workflow.yml`、
      `required-checks.json`、`audit/job.yml`。
- [x] 产出本评估文档；本地 commit 到 `batch-ci-docs`，**不 push**。

### 阶段 1：代码与测试准备（正常 PR；需 `workflow` scope 才能推送 workflow/generated）

1. `ci/jobs/workflows/ci.workflow.yml` 的 `on:` 增加 `merge_group:`（活动类型默认
   `checks_requested`，按需显式声明）；`python3 ci/jobs/compose.py --output-dir ci/jobs/generated`
   重生成，同步 `.github/workflows/ci.yml` 与 `ci/jobs/generated/SHA256SUMS`；
   `python3 ci/jobs/compose.py --check --check-live`。
2. `ci/jobs/build/job.yml` select 的 `BASE_SHA`/`HEAD_SHA` 表达式增加 `merge_group` 取值
   （§3.2），保持 PR/push/dispatch 回落不变。
3. `ci/jobs/build/select_targets.py` 的 `tier_for` 增加显式 `merge_group` 分支（首期策略 A：
   `("full", FULL_PLATFORMS)`；策略 B 待阶段 3），同步 docstring 与
   `ci/jobs/tests/test_ci.py`。
4. gate 单测：merge_group 事件下 gate 聚合（事件无关性）、select 空 base fail-safe、
   mobile/full_tier OR 门在 merge_group 输出下的 skip 判定；`test_ci.py` 新增用例。
5. 文档：更新 `docs/ci-triggers.md` §1 事件表/§4（merge_group 触发与队列语义）、把本评估
   状态从「评估」更新为「已启用/已回滚」；跑
   `python3 -m unittest discover -s ci/jobs/tests` 全绿（云主机禁编译，至少跑
   `test_docs_truth.py` 与 `test_ci.py`）。
6. 先在**测试仓库 / fork** 验证：merge_group run 真实触发、`gate` 上报、失败出队、
   取消/重试/超时语义，再动本仓库保护。

### 阶段 2：需 admin 授权的分支保护 / 队列启用（写操作，必须 owner 明确批准）

1. 先只读存档当前保护配置（`gh api GET .../protection` 输出落盘），作为回滚基线。
2. 【待授权 · 本轮禁止执行】在 `main` 分支保护启用 **Require merge queue**（UI 或授权后的
   REST 写端点；本轮不调用）。
3. 配置队列参数（§4.1）：merge method（与 linear 兼容，优先评估 rebase/squash）、
   Build concurrency、Status check timeout、Merge limits、Only merge non-failing PRs。
4. 确认 required checks 仍为 `["gate"]`，用一个低风险 PR 走完整
   「入队 → merge_group run → gate 绿 → 合并 / 失败出队」流程。
5. 观察首个队列 run 的 `gh run view` 时长与分钟消耗，回填 §5.2；确认 concurrency、
   超时、重入队行为符合预期。

### 阶段 3：稳定与优化（可选）

- 评估 `tier_for("merge_group")` 从策略 A（保守 full）切到策略 B（复用 PR 选路 + 5000 行
  快车道），补灰度、单测与回滚。
- 评估 concurrency group 对 merge_group 重试的细化、队列参数（并发/超时/合并上限）调优。
- 视 runner 容量评估队列与批次合并政策的协同（入队节奏、批量大小）。

---

## 7. 回滚方式（授权实施时同步准备）

1. **关闭队列**：【待授权 · 本轮禁止执行】在 `main` 分支保护取消 **Require merge queue**，
   恢复到阶段 2 前只读存档的 `strict=true` / `contexts=["gate"]` / `enforce_admins=false` /
   `linear=true` 状态（保护写操作由 admin 执行并留审计）。
2. **回滚代码**：revert 阶段 1 的 PR（`merge_group` 触发、select 表达式、`tier_for` 分支、
   测试与文档），重新 compose 生成 + 同步 `SHA256SUMS`，跑 `ci/jobs/tests` 全绿。
3. **流程恢复**：关闭队列后 PR 恢复普通 `pull_request` 合并；队列中残留条目由 GitHub 自动
   移出或按官方行为处理（以启用时官方文档为准），不影响已合并到 `main` 的提交。
4. **无数据迁移**：merge queue 仅改变合并触发与保护配置，不涉及仓库数据/历史改写；回滚不
   影响已合并提交。
5. 回滚后在 `docs/ops/` 记录回滚时间、操作人与原因，并把本文件状态更新为「已回滚」。

---

## 8. 官方依据（2026-12-19 用 `curl -L` 核验 HTTP 200）

1. **Managing a merge queue**（启用入口、队列设置、失败自动出队、临时分支
   `gh-readonly-queue/{base}`、与 strict 收益对比）：
   <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue>
   —— **200**（含 `#required-status-checks` 锚点亦 200）。
2. **Events that trigger workflows**（`merge_group` 事件；必须监听否则 required check 不上报、
   合并失败；`GITHUB_SHA`/`GITHUB_REF` 语义）：
   <https://docs.github.com/en/actions/writing-workflows/choosing-when-your-workflow-runs/events-that-trigger-workflows>
   —— **200**（`#merge_group` 锚点亦 200）。
3. **Webhook events and payloads**（`merge_group` / `checks_requested` / `merge_group` 对象与
   head SHA 检查语义）：
   <https://docs.github.com/en/webhooks/webhook-events-and-payloads>
   —— **200**。
4. **About protected branches**（strict = Require branches to be up to date before merging；
   strict 会要求更多构建）：
   <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches>
   —— **200**。
5. **Workflow syntax for GitHub Actions**（`concurrency`、`if`、`needs`、`github.event`）：
   <https://docs.github.com/en/actions/reference/workflow-syntax-for-github-actions>
   —— **200**。

> 备注：核验中以下两个候选 URL 返回 **404**，**未采用**：
> `.../configuring-pull-request-merges/about-merge-queues`（404）、
> `.../managing-protected-branches/troubleshooting-required-status-checks`（404）。
> 官方文档结构可能调整，授权实施前应再次 `curl -L` 复核并以最新页面为准。

---

## 9. 只读复核命令（可复现，本轮实际执行）

```bash
# main 保护（只读 GET；本轮未做任何 POST/PUT/DELETE）
gh api repos/bear20252026/wxlike/branches/main/protection \
  --jq '{strict:.required_status_checks.strict,contexts:.required_status_checks.contexts,enforce_admins:.enforce_admins.enabled,linear:.required_linear_history.enabled,merge_queue:.required_merge_queue}'

# 参考 run 元数据与 job 时长（只读）
for rid in 50365395382 50359031514 50364787928; do
  gh api "repos/bear20252026/wxlike/actions/runs/$rid" \
    --jq '"\(.id) \(.head_branch) \(.event) \(.conclusion) \(.created_at) \(.updated_at)"'
  gh api "repos/bear20252026/wxlike/actions/runs/$rid/jobs?per_page=100" \
    --jq '.jobs[]|select(.started_at!=null and .completed_at!=null)|"\((.completed_at|fromdateiso8601)-(.started_at|fromdateiso8601))s\t\(.conclusion // .status)\t\(.name)"'
done

# 官方链接 HTTP 状态（curl -L）
for u in \
 "https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue" \
 "https://docs.github.com/en/actions/writing-workflows/choosing-when-your-workflow-runs/events-that-trigger-workflows" \
 "https://docs.github.com/en/webhooks/webhook-events-and-payloads" \
 "https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches" \
 "https://docs.github.com/en/actions/reference/workflow-syntax-for-github-actions" ; do
  curl -sL -o /dev/null -w "%{http_code}  $u\n" -A "Mozilla/5.0" --max-time 25 "$u"
done
```

---

## 10. 本轮边界与未完成项

- **已做**：只读复核（保护 / run / 官方链接）、静态代码阅读、本评估文档撰写、
  `docs/ci-triggers.md` 的 P3-6 mobile 漂移修正（同批次另一文档）。
- **未做（硬约束）**：任何 GitHub 写操作（push、PR/issue、protection 写）、
  `ci/**` / `.github/**` / `scripts/**` 改动、真实 `merge_group` run（需授权 + workflow scope）、
  队列时长/分钟消耗实测。
- **待 owner 拍板**：是否进入阶段 1（代码 PR）与阶段 2（admin 启用队列）；在授权前本文仅作
  设计留档，不代表队列已启用或即将启用。
