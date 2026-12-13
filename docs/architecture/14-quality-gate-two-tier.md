# 14 · 质量门口径：唯一全量验收 + dev-only 快速反馈（决策记录）

> 决策时间：2026-12-13。适用于 `build/prefill-server` 分支的 `ci.yml` audit job 与
> `.github/workflows/audit.yml`。
>
> **【2026-12-13 口径修正，优先级最高】** 早先"增量层 `CI_BASE_SHA=8f2fe96` 阻断、
> 全量层只阻断合并"的**双层阻断方案作废**。现在只有**一个验收口径**：`origin/main`
> 全量 diff 的 `python scripts/quality-gate.py --diff --slack 5`（`ci.yml` 的 `audit` job
> 中 C10 阻断步，**不设** `CI_BASE_SHA`，脚本回退 `origin/main`）。`8f2fe96` 只允许作为
> **dev-only 快速反馈**（`ci.yml` 的 `quality-gate-fast` job，`continue-on-error`、不进
> `gate.needs`），**不是交付/合并证据**。本文第 1、4 节按新口径描述；第 2、3 节是当时的
> 红灯归因与同批次裁决存档，其中"增量阻断"的旧表述以第 1 节为准。

## 1. 口径：一个验收层 + 一个开发辅助层

| 层 | 基线 | 入口 | 是否阻断 | 性质 |
| --- | --- | --- | --- | --- |
| **验收（唯一）** | `origin/main`（当前 `b821c9e`） | ① `ci.yml` `audit` job 的 C10 步骤（PR 合并门，required job、进 `gate.needs`）；② `.github/workflows/audit.yml` 的 `full-quality-audit`（`workflow_dispatch` 手动 / 被 release 的 `audit-gate` 以 `workflow_call` 调用） | **阻断**：C10 在 required `audit` job 内；`full-quality-audit` 无 `continue-on-error`，被 release `audit-gate` 调用时红即失败 | 交付 / 合并 / 发布证据 |
| 开发辅助（**非验收**） | `8f2fe96`（本阶段开发基线） | `ci.yml` `quality-gate-fast` job（`continue-on-error: true`，**不进** `gate.needs`、**不进** `required-checks.json`） | **不阻断**，红灯仅在 job 列表可见 | dev-only fast feedback |

规则：

1. 唯一验收命令是 `python scripts/quality-gate.py --diff --slack 5`，**不设** `CI_BASE_SHA`
   （`resolve_diff_base()` 优先读环境变量，未设置时回退 `origin/main`，再回退本地 `main`）。
   **不改阈值、不加 allowlist、不改 `--slack 5`。**
2. **禁止**让任何"增量绿"（`CI_BASE_SHA=8f2fe96` 或其它固定开发基线）出现在合并/发布门位置：
   不得进 `gate.needs`、不得进 `ci/jobs/policy/required-checks.json`、不得作为 release 阻断依据。
   `quality-gate-fast` 是唯一允许的 `8f2fe96` 落点，且必须在 job 名、步骤名、注释里显式标注
   dev-only / NOT acceptance。
3. `full-quality-audit` 必须**可手动触发、结果可见、不掩盖**（无 `continue-on-error`）。
   它与 `ci.yml` C10 跑同一条命令、同一基线；区别只是入口：C10 随 PR CI 自动跑，
   `full-quality-audit` 供合并/发布前手动复跑，并随 release 的 `audit-gate` 被调用。
4. 全量红灯是分支级真实债务，登记为**合并/发布阻塞**，只能靠热点真实重构消除；
   逐项可勾选台账见 `artifacts/agent-reports/quality-gate-full-reds.txt`。
5. 分支级债务里，`cognitive_total` 与 `impl_blocks_total` 是**跨文件求和**指标：
   纯拆文件不会让它们下降（决策点总数、`impl` 块总数不变）。这两项要过，只能靠
   真实降复杂度 / 合并 `impl`，不能靠拆文件假装。
6. **`audit` 只扫 Rust**（`crates/**`、`server/src/**`、`ui/src-tauri/src/**` 下的 `.rs`）。
   `apps/mobile-android/**/*.kt` 不在本门范围内；`PagesA.kt` 2189 行、`PagesD.kt` 1219 行
   属于 **Android 架构债（D7）**，由拆页任务单独跟踪，不许混进 `audit` 的解释里。

> 与 release 既有质量门的关系：`release.yml` 另有一个 `quality-gate` job
> （`python scripts/quality-gate.py`，**无 `--diff` 的全量模式**，含里程碑与复用守卫），
> 与本单 `full-quality-audit`（`--diff --slack 5` 对齐 `origin/main`）互补，互不替代。

## 2. 本阶段红灯的真实构成（`--slack 5`，相对 `origin/main`）

> 本节为 2026-12-13 全量红灯归因存档；最新逐项台账（指标 / 当前值 / 允许值 / 文件:行，
> 可勾选）以 `artifacts/agent-reports/quality-gate-full-reds.txt` 为准。

- 5 个标量超容错：函数 >60 行 +8、魔法数字 +26、认知总量 +619、`impl` 总数 +42、`impl` 峰值 +8。
- 5 个名单红灯：新增 3 个 >100 复杂度函数（`client/.../handlers.rs::build_send_body`、
  `history/conv_search.rs::search`、`history/handlers.rs::send_message`）、
  2 个新认知热点（`redpackets.rs::create_red_packet`、`uploads.rs::upload_start`）。
- 21 项文件体量：16 个文件增长超 55 行；3 个新文件越过 800 行硬线
  （`translation/direct.rs`、`translation/hunyuan.rs`、`discovery_mount.rs`）。

完整归因与拆分方案见 `artifacts/agent-reports/quality-gate-triage.md`。

## 3. 同批次另外两条 CI 红的裁决

- **`ui (old-UI retirement guard)`**：不走"把 7 个 translate 命令塞进
  `NATIVE_PLATFORM_COMMANDS`"这条路。翻译是业务能力，收进 `core_dispatch` 的 action；
  若短期不可行，必须补齐 `NATIVE_PLATFORM_COMMANDS` + `ui/README.md` 命令面 +
  `known-gaps.json` 的 OLD-UI-RETIREMENT 台账（含 owner 签字/债务任务/期限/退出标准）
  三件套，否则就是静默放行。诊断见 `artifacts/agent-reports/ui-guard-translate-triage.md`。
- **`pg-migration`**：采用 A1——`call_session` 作为服务端运行期信令状态表，进显式 runtime
  清单从导入计划剔除；`group_mentions` 保留在导入计划（历史 @ 台账不可完整重建，丢弃即数据损失），
  census 断言改 **108**，并把 skipped 集合锁成精确清单（理由非空）。
  同时补 PG 侧 `group_mentions` 的列/主键/索引形状断言，以及 `users` 视图与 `identity_user`
  缺失的 `gender/region/phone` 三列——只改数字不算修完。
  诊断见 `artifacts/agent-reports/pg-census-triage.md`。

## 4. 怎么跑、怎么升级基线、怎么退场（与实现对齐）

### 4.1 怎么跑

**验收口径（全量，`origin/main`）——本地：**

```bash
# 不设 CI_BASE_SHA：脚本回退 origin/main（当前 b821c9e）
python3 scripts/quality-gate.py --diff --slack 5
# 等价的显式写法：
CI_BASE_SHA=origin/main python3 scripts/quality-gate.py --diff --slack 5
```

重构消账前该命令为 **EXIT=1**（红灯台账见 `artifacts/agent-reports/quality-gate-full-reds.txt`）；
逐项消账后必须 **EXIT=0**。不得用下面的 fast 命令的绿替代它。

**dev-only 快速反馈（`8f2fe96`，非验收）——本地：**

```bash
CI_BASE_SHA=8f2fe9661bdf4e740291ecef3b4df733c5d240dd \
  python3 scripts/quality-gate.py --diff --slack 5
```

**CI 入口：**

- PR 合并门：`ci.yml` 的 `audit` job → `C10 quality metrics (incremental, base+5 tolerance)`
  步骤（`python scripts/quality-gate.py --diff --slack 5`，无 `CI_BASE_SHA`，阻断）。
- 手动全量凭证：GitHub Actions → `audit` workflow → `full-quality-audit`
  （`workflow_dispatch`）；release 流程的 `audit-gate` 以 `workflow_call` 调用同一 workflow。
- 开发快反馈：`ci.yml` 的 `quality-gate-fast` job（随 PR 的 select 结果运行，
  `continue-on-error: true`，失败不拖垮 ci.yml 总体结论，红灯仍可见）。

### 4.2 怎么升级基线

- **验收层基线 = `origin/main`，不在仓库里写死 SHA。** `resolve_diff_base()` 在未设置
  `CI_BASE_SHA` 时依次回退 `origin/main`、`main`；`origin/main` 前进后验收口径自动跟随，
  无需改 CI 文件。CI 的 `audit` job 与 `full-quality-audit` 都会先 `git fetch origin main:main`
  再校验 `origin/main` 可用。**不要**把验收 C10 步骤钉成某个固定 SHA——那会重蹈把
  `8f2fe96` 误当验收口径的覆辙。
- **dev-only 快反馈基线 `8f2fe96` 是开发期固定点**，唯一功能落点是
  `ci/jobs/audit/job.yml` 中 `quality-gate-fast` job 的 `env.CI_BASE_SHA`（注释同步写明）。
  阶段推进、想让快反馈覆盖更多新增时：
  1. 修改该 job 的 `CI_BASE_SHA`（建议填 40 位完整 SHA）与上方注释；
  2. 该文件是 compose 片段，必须重新渲染：
     `python3 ci/jobs/compose.py --output-dir ci/jobs/generated`；
  3. 把渲染产物同步到活的工作流：`cp ci/jobs/generated/ci.yml .github/workflows/ci.yml`
     （`compose.py --check-live` 校验片段 = `ci/jobs/generated/` = `.github/workflows/` 三处一致）；
  4. 跑 `python3 ci/jobs/compose.py --check --check-live` 与
     `python3 ci/jobs/audit/check_pins.py` 确认无漂移、action 仍钉版本。
- 升级 fast 基线**不改变验收口径**，也不允许用 fast 的增量绿替代 `origin/main` 全量绿。

### 4.3 怎么退场

- **dev-only fast（`quality-gate-fast`）退场**：当不再需要开发期增量快反馈（例如阶段结束、
  全量门已稳定成为唯一日常反馈）时，从 `ci/jobs/audit/job.yml` 删除整个 `quality-gate-fast`
  job，按 4.2 的步骤 2–4 重新渲染、同步并校验；同时删除本文 4.1/4.2 中对应描述。
  删除前确认没有文档或脚本引用该 job 名。
- **全量独立通道（`full-quality-audit`）退场**：它是合并/发布前的手动凭证，也是 release
  `audit-gate`（`uses: ./.github/workflows/audit.yml`）的一部分。只有当 PR ci.yml 的 C10
  阻断步已稳定覆盖同一 `origin/main` 全量口径、且 release 不再需要独立 audit 复跑时，才可从
  `.github/workflows/audit.yml` 删除该 job；删除后 `cargo-audit` job 仍在，`audit-gate` 仍成功，
  但必须同步确认 release 质量门（含 `release.yml` 的 `quality-gate` job）已覆盖该口径，并更新
  本文档。**任何情况下都不得用 `continue-on-error` 把全量红灯藏起来。**
- **验收口径本身不退场**：`origin/main` 全量 `--diff --slack 5` 是长期门禁；阈值与 allowlist
  的变更走独立评审，不在本单范围。
