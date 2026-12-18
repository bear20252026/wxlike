# 14 · 质量门双层口径与本阶段基线（决策记录）

> 决策时间：2026-12-13。适用于 `build/prefill-server` 分支的 `audit` job。
> 背景：CI run `49058091942` 的 `audit` job 红在 C10 quality metrics，
> 但实测该步骤**没有设置 `CI_BASE_SHA`**，脚本默认解析到 `origin/main`（`b821c9e`），
> 扫的是整分支 582 文件 / 19 提交 / +58778 行的累计 diff；同一条命令用
> `CI_BASE_SHA=8f2fe96` 跑是 EXIT=0、全 0 增量。

## 1. 双层口径

| 层 | 基线 | 用途 | 是否阻断 |
| --- | --- | --- | --- |
| 增量（分支日常） | `8f2fe96`（本阶段基线，`CI_BASE_SHA` 显式钉住） | PR / push 的日常评审，只看本阶段新增改动 | 阻断 |
| 全量（合并/发布） | `origin/main`（当前 `b821c9e`） | 独立的 full audit job，持续跑 | 阻断**合并与发布**，不用增量绿冒充 |

规则：

1. 两个层都**不改阈值、不加 allowlist**。`--slack 5` 保持不变。
2. 全量层的红灯是分支级真实债务，登记为**合并阻塞**，只能靠热点真实重构消除。
3. 分支级债务里，`cognitive_total` 与 `impl_blocks_total` 是**跨文件求和**指标：
   纯拆文件不会让它们下降（决策点总数、`impl` 块总数不变）。这两项要过，只能靠
   真实降复杂度/合并 `impl`，不能靠拆文件假装。
4. **`audit` 只扫 Rust**（`crates/**`、`server/src/**`、`ui/src-tauri/src/**` 下的 `.rs`）。
   `apps/mobile-android/**/*.kt` 不在本门范围内；`PagesA.kt` 2189 行、`旧D合集.kt` 1219 行
   属于 **Android 架构债（D7）**，由拆页任务单独跟踪，不许混进 `audit` 的解释里。

## 2. 本阶段红灯的真实构成（`--slack 5`，相对 `origin/main`）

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

## 4. 为什么只保留单一 `gate` context（#593 门禁定性，2026-12-18 实测）

> 本节由 audit-gov 线按 core 线 PR #601 的交接补写；事实均在 `230a187` 只读核实。
> 结论：**不把 `performance`、`mobile-android` 等另加为分支保护 required context**，
> 分支保护只认 `gate` 一个 context，skip 语义由 `ci/jobs/build/gate.py` 统一解释。

### 4.1 两个易混作业的真实状态

- **`performance` 是 tier 性 skipped，不是 pending 卡住**：
  `ci/jobs/performance/job.yml:5` 的 job 级条件为
  `(needs.select.outputs.rust == 'true' || needs.select.outputs.ci == 'true') && needs.select.outputs.full_tier == 'true'`。
  quick PR（`full_tier=false`）下该条件不满足，作业为 `skipped`；`gate.py` 的
  `select_skips_job()` 把这种 `full_tier` 全局 AND 门跳过判为 **explained skip**，
  不会让 `gate` 变红。
- **`mobile-android` 是全量硬跑，不是步骤内自检跳过**：
  `ci/jobs/mobile-android/job.yml` **没有 job 级 `if`**，也没有 step 级
  `if` / `continue-on-error` / allowlist；它真跑 cargo-ndk 三 ABI 交叉编译、
  `testDebugUnitTest`（硬断言 `tests>0`，否则 failure）、`assembleDebug` 与 APK
  三 ABI `.so` 断言，缺任一输入立即 `exit 1`（fail-closed）。它已在
  `ci/jobs/policy/required-checks.json` 的 `required` 列表与 `ci/jobs/audit/job.yml`
  的 `gate.needs` 中；core 线 PR #601 上实测约 10m1s pass。
- 对照：`mobile-ios` 同样无 job 级 `if`，但**非阻断**（不在 `required-checks.json`
  / `gate.needs`）；非 macOS 时 `xcodebuild`/xcframework 步骤走 step 级 skip。
  旧 Flutter `android`/`ios` 作业已删除（`ci/jobs/mobile/job.yml`、
  `ci/jobs/mobile-release/job.yml` 在 `230a187` 为 `jobs: {}`，P2-8 / ADR-29），
  不再是 `if: false`。

### 4.2 现行单一 gate + 解释性聚合

- 分支保护（`main`）`required_status_checks.contexts=["gate"]`（app_id=15368，
  2026-12-18 `gh api` 只读核实）；`gate` 作业 `if: always()`，`needs` 聚合
  `required-checks.json` 中的作业（含 `performance`、`mobile-android`，不含 `mobile-ios`）。
- `ci/jobs/build/gate.py` 的裁决：`success` 为绿；`skipped` **仅在可解释时为绿**——
  要么是 C0 `select` 路径选择跳过（`select_skips_job`），要么登记在
  `ci/jobs/policy/disabled-jobs.json` 的显式退役；**未解释的 skip 判红**，
  从而关闭"作业被静默跳过却假绿"的口子。`gate` 失败时日志会列出
  `required jobs are not green` 与 `path-selected skips`。

### 4.3 为什么不把每个作业都加为分支保护 required context

1. **GitHub 官方语义：skipped 的 required check 不阻断合并。**
   - *About status checks*："A job that is skipped will report its status as 'Success'.
     It will not prevent a pull request from merging, even if it is a required check."
     （`skipped` 在依赖检查中按 success 处理。）
   - *About protected branches*："Required status checks must have a `successful`,
     `skipped`, or `neutral` status before collaborators can make changes to a protected branch."
   - 来源（访问日期 2026-12-18）：
     - <https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/collaborating-on-repositories-with-code-quality-features/about-status-checks>
     - <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches>
2. 因此把 `performance`（quick PR 必 skip）或 `mobile-android`（全量硬跑）各自加为
   分支保护 required context，并不会比单一 `gate` 提供更强的保证：skip 在分支保护层
   本就不阻断，而真正的"未解释 skip / 失败"裁决已由 `gate.py` 统一完成。
3. 双轨（分支保护 contexts + `gate.py`）会让"路径/tier 跳过"与"失败"在两个层面重复
   表达，容易在 quick PR 上产生歧义或误判；单一 `gate` context 让分支保护只回答
   "聚合门是否绿"，`gate.py` 负责"绿得是否可解释"，职责清晰。
4. 若未来要让某作业（如 `mobile-android`）在分支保护层也独立可见，应先确认其在所有
   PR tier 下都不会 skip（它当前确实无 job 级 `if`），并同步更新 `required-checks.json`、
   `gate.needs` 与本文；但这属于门禁策略变更，需 owner 拍板，本线不擅自改分支保护。
  诊断见 `artifacts/agent-reports/pg-census-triage.md`。
