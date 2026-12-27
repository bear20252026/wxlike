# CI 触发与 PR 桌面/E2E 门禁（r42/ci，粗粒度桥接方案）

本文件说明 `ci.yml` 的事件分层、PR 门禁覆盖范围、`push: main` 触发的外部阻塞与
等价保护。控制面代码在 `ci/jobs/build/select_targets.py`，工作流由
`ci/jobs/compose.py` 从 `ci/jobs/workflows/ci.workflow.yml` + `ci/jobs/*/job.yml`
生成到 `ci/jobs/generated/ci.yml`，再同步到 `.github/workflows/ci.yml`。

> **2026-12-19 注**：本轮 CI 优化批次已落地并改动了 workflow/fragment（`on:` 新增每日 `schedule`、audit 拆分、test 分片、pg-migration 归并、Gradle 缓存、mobile fragment 退役等），**当前事实以文末 §6「2026-12-19 CI 优化批次落地更新」为准**；下文 §1–§5 保留 r42/ci 时期的历史语境。
>
> **当前落地形态（硬约束，r42/ci 时期历史）**：本机 token 只有 `gist, read:org, repo`，**没有
> `workflow` scope**，任何对 `.github/workflows/**` 的 `git push` 都会被远端整体
> 拒绝（见第 4 节原文）。因此 r42/ci 的 PR 门禁**只改 Python 控制面**
> （`ci/jobs/build/select_targets.py`、`ci/jobs/lib/gitdiff.py`、
> `ci/jobs/build/gate.py`、`ci/jobs/tests/test_ci.py`），**不改动**
> `.github/workflows/ci.yml`、`ci/jobs/generated/**` 与各 fragment（它们与基线
> `7e0ec8f` 字节一致，`python3 ci/jobs/compose.py --check --check-live` 通过）。
> PR 默认 fail-safe 输出 `full_tier=true`（ubuntu+windows）**复用基线 workflow
> 既有的 `full_tier` AND 门**让深作业运行；命中第 1.1 节「小改动快车道」时输出
> `full_tier=false`、`platforms=["ubuntu-latest"]`，同样复用既有 `full_tier` AND 门
> 跳过深作业（`gate` 判为 explained skip）。快车道只改 Python 控制面，不新增
> workflow 消费的 select output。
>
> 原先更精细的 `pr_tier` + 动态 `desktop_matrix` + workflow `if` 改法
> （PR 只跑 linux+windows 打包、不跑 macOS）已完整存档为
> [`docs/patches/ci-pr-tier-proper.patch`](patches/ci-pr-tier-proper.patch)，
> 待 `workflow` scope 到位后应用（见第 3 节）。

## 1. 事件 → tier 语义（当前落地）

| 事件 | tier | `full_tier` | `platforms`（test/native 动态矩阵） | 深作业 |
| --- | --- | --- | --- | --- |
| `pull_request`（默认 fail-safe：行数未知/不满足快车道） | `full`（粗粒度） | `true` | `ubuntu-latest` + `windows-latest` | 经既有 `full_tier` AND 门打开（域标志满足时） |
| `pull_request`（小改动快车道，条件见 1.1） | `quick` | `false` | `ubuntu-latest` | 经既有 `full_tier` AND 门跳过（`gate` 判为 path-selected） |
| `push` | `quick` | `false` | `ubuntu-latest` | 深作业关闭；full-trigger 路径（`Cargo.lock`/`contracts/**` 等）升级 `full` |
| `workflow_dispatch` / `workflow_call` / `schedule` / 未知 | `full` | `true` | Ubuntu + Windows + macOS | 全部运行 |

- **PR 默认走 fail-safe `full`，满足条件才收窄到 `quick` 快车道**：
  `tier_for("pull_request")` 默认返回 `("full", PR_PLATFORMS)`（`full_tier=true`、
  ubuntu+windows）；`apply_tier` 仅在显式传入真实 `base...head` 行数且
  `is_small_change` 成立时把 PR 收窄为 `("quick", ["ubuntu-latest"])`、
  `full_tier=false`（见 1.1）。基线 workflow 里 `desktop`/`desktop-package`/
  `e2e`/`native`/`doc`/`wasm`/`wasm-browser`/`pg-migration`/`coverage`/`image`/
  `ingest-image`/`performance` 的 `if` 都含 `full_tier == 'true'`：默认 full 层
  打开（还受各自域标志 AND 约束，见第 2 节），快车道则因 `full_tier=false` 被跳过。
- **`mobile-android`/`mobile-ios` 是 OR 形态门（#633/`ce84299`，2026-12-19 复核）**：
  二者 job 级 `if` 为 `mobile == 'true' || full_tier == 'true'`，**不**在上面的
  `full_tier` AND 列表内；`mobile=true`（ffi/mobile 路径）或 `full_tier=true` 任一成立
  即运行，二者皆 false（docs-only、纯 CI 元数据等）才跳过。`gate.py::select_skips_job`
  对该 OR 组镜像同一语义（任一标志为 true 即应运行，全部非 true 才是合法路径跳过）。
- **`platforms` 只收窄 `test`/`native`**：这两个 job 的矩阵是
  `os: ${{ fromJSON(needs.select.outputs.platforms) }}`（已核对基线 workflow），
  所以 PR 给 `[ubuntu-latest, windows-latest]` 会让 `test`/`native` 只跑两腿。
  `desktop-package` 的矩阵在基线 workflow 里是**静态三腿 `include`**
  （ubuntu / windows / macos），**不受 `platforms` 控制**，粗粒度方案无法在不改
  workflow 的前提下去掉 macOS 腿（见 2.6）。
- **`push` 保持 `quick` 是有意取舍**：PR 已在同一棵树（merge SHA）上跑过桌面/E2E，
  合并后的 push run 只做廉价 Linux 复验；依赖清单/契约等 full-trigger 路径仍会
  经 `apply_tier` 升级 `full`。
- `workflow_dispatch` / `workflow_call` / `schedule` 的 `full` 语义未改动；
  full-trigger paths 的升级逻辑（`apply_tier` 里 `result["full"]` → `full` +
  `FULL_PLATFORMS`）保留。
- **`gate.py` 的最小修正（必要）**：基线 `select_skips_job` 把 `full_tier` 也放进
  OR 循环，依赖“`full_tier=true` ⇒ 所有域标志都为 true”的旧不变量（基线 full 层
  命中 full-trigger 时 `classify` 会把所有 target 置 true）。粗粒度 PR 是
  `full_tier=true` 但域标志按路径选取（例如 CI-only PR 的 `desktop=false`），
  旧逻辑会把 `desktop` 的合法域跳过误判成“未解释跳过”而让 gate 变红。修正后
  `full_tier` 被当作纯 AND 门（显式 `"false"` 关闭；为 `"true"`/缺失时不单独满足
  域 OR 组），其余域标志仍按 OR 镜像 `(rust || ci) && full_tier`。兜底标志表与
  `GateMappingParityTest` 同源对账保持通过。

### 1.1 PR 小改动快车道（`quick`，仅 `pull_request`）

仅 `pull_request` 事件启用。**全部**满足下列条件才进入快车道，任一不满足都回落
默认 fail-safe `full`：

1. 分类未命中 `full_matrix_triggers`（`Cargo.toml`/`Cargo.lock`/`rust-toolchain*`/
   `.cargo/**`/`deny.toml`/`clippy.toml`/`_typos.toml`/`contracts/**`/
   `crates/types/**`/`composition/data-import/**`，见 `ci/jobs/policy/paths.json`）；
2. 没有 unclassified path（未被任何 target/ignore 规则识别的路径）；
3. `result["full"] == False` 且 `workspace_full == False`；
4. 变更行数已知且**严格小于 5000 行**：`git diff --numstat <base>...<head>` 的
   added+deleted 之和，4999 行及以下走快车道，5000 行及以上走完整矩阵。**不限制文件数**。

- **行数来源与 fail-safe**：`ci/jobs/lib/gitdiff.py::diff_numstat` 统计
  added+deleted；numstat 无法统计、纯二进制（`-`）、解析失败或 git 失败时返回
  `None`，一律按“行数未知”回落 `full`。`apply_tier(result, event_name,
  changed_lines=None)` 的 `changed_lines` 默认 `None`，保持旧调用方/测试的默认
  full 行为；只有 `select_targets.py` 的 `main()` 在真实 `base...head` diff 时才传
  行数，`--changed-file`/`--changed-files-file` 夹具不传。
- **快车道输出**：`tier="quick"`、`full_tier=false`、`platforms=["ubuntu-latest"]`；
  `clippy`/`test` 仅对 changed packages 跑（单平台，`--manifest-path` 循环）。
  `small_change`/`changed_lines` 只写入结果 JSON，**不**写入 `GITHUB_OUTPUT`
  （`--github-output` 键集合不变：六个 target、`full`、`full_tier`、`platforms`、
  `packages`、`workspace_full`、`reason`），也不新增 workflow 消费的 select output。
- **跳过的 deep 作业**（`full_tier=false` 的既有 AND 门，`gate.py` 判为
  path-selected explained skip）：`native`、`doc`、`wasm`、`wasm-browser`、
  `pg-migration`、`coverage`、`image`、`ingest-image`、`e2e`、`performance`、
  `desktop`、`desktop-package`。
- **仍运行的作业**：`fmt`、改动包 `clippy`/`test`、`contract`、`audit`、`unwrap`、
  `pg-integration`（rust 变更时）、`ui`/`web-v2` 等按既有域标志运行的作业，以及恒跑的
  `gate`。**`mobile-android`/`mobile-ios` 自 #633（`ce84299`，2026-12-19 复核）起受
  job 级 `if: mobile == 'true' || full_tier == 'true'` 门控**：快车道 `full_tier=false`
  且 `mobile=false`（如 docs-only、纯 CI 元数据、非 `crates/ffi/**`/`apps/mobile-*`
  路径的小改动）时二者被路径跳过（`gate.py` 按 OR 组判为合法 skip）；仅当
  `mobile=true`（`crates/ffi/**`、`apps/mobile-android/**`、`apps/mobile-ios/**`）或
  `full_tier=true` 时运行。
- **local workspace-only 调整可走快车道**：仅增补本地 workspace 成员或 path 包
  （`full_trigger_overrides` 对 `Cargo.toml`/`Cargo.lock` 全返回 `False`，
  `full=False`、`workspace_full=False`）时不升级 full；真实 registry 依赖图变化
  （`workspace_full=true`）则不是小改动。
- **如何强制完整矩阵**：变更 ≥5000 行；触碰 full-matrix trigger 或 unclassified
  路径（即使只改 1 行也升级 `full` + 三平台 `FULL_PLATFORMS`）；真实 workspace
  依赖图变化（`workspace_full=true`）；或维护者用 `workflow_dispatch` 手动跑完整
  矩阵。本次**未实现 `ci:full` PR label 逃生口**，不要假定存在该 label。完整三平台
  与 deep 作业的常规覆盖仍由 `workflow_dispatch` / release 流程承担。
- **流程政策**：纯说明文档（仅 `docs/**`、`*.md` 等 `paths.json` ignore 路径，不含
  代码/配置/脚本/workflow/契约）不走 PR、不进 CI，直接推送 `main`，见
  [`docs/direct-docs-merge.md`](direct-docs-merge.md)；零散代码小改动应先在本地累计
  凑批（≥100 行或完整可交付单元）再一次性 push + 开一个 PR，见
  [`docs/pr-batching-policy.md`](pr-batching-policy.md)。本快车道针对正常 PR
  （含“代码+文档”混合 PR，仍走 PR + `gate`），不替代上述流程约定。

## 2. PR 现在会跑哪些 job（逐个列，基于基线 workflow 真实 `if`）

> 本节 2.1–2.6 描述**默认 fail-safe full 层**（`full_tier=true`）的 PR；命中
> 1.1 快车道的小改动 PR 走 `quick`（`full_tier=false`、ubuntu 单平台），deep 作业
> 被既有 `full_tier` AND 门跳过，实际作业范围见 1.1 与 2.7。

下列 `if` 以 `230a187`（2026-12-18 实测）的 `ci/jobs/*/job.yml` 片段与 `compose.py` 生成的 `.github/workflows/ci.yml` 为准（早期 r42/ci 稿曾基于 `7e0ec8f`；下文 §3/§4 中出现的 `7e0ec8f` 是历史补丁出处，保留不改）：

> **2026-12-19 更新（P3-6，依据 #633 / `ce84299`）**：下表 `mobile-android`/`mobile-ios` 两行已从「无 job 级 `if`」改为 `if: needs.select.outputs.mobile == 'true' || needs.select.outputs.full_tier == 'true'`（与 `ci/jobs/mobile-android/job.yml`、`ci/jobs/mobile-ios/job.yml`、`ci/jobs/generated/ci.yml` 一致）；其余 job 的 `if` 仍以 `230a187` 片段为准。

| job | 基线 `if`（`needs.select.outputs.*`） |
| --- | --- |
| `fmt` / `clippy` / `test` | `rust == 'true'`（`test` 矩阵 `fromJSON(platforms)`） |
| `native` / `doc` / `wasm` / `wasm-browser` / `pg-migration` | `rust == 'true' && full_tier == 'true'`（`native` 矩阵 `fromJSON(platforms)`） |
| `ui` | `ui == 'true' \|\| desktop == 'true'` |
| `web-v2` | `ui == 'true'`（**不含 `full_tier`**） |
| `contract` | `contract == 'true' \|\| rust == 'true'` |
| `audit` | `rust == 'true' \|\| ci == 'true'` |
| `coverage` | `(rust == 'true' \|\| contract == 'true') && full_tier == 'true'` |
| `unwrap` | `rust == 'true' \|\| contract == 'true'` |
| `desktop` | `(desktop == 'true' \|\| ui == 'true') && full_tier == 'true'` |
| `desktop-package` | `(desktop == 'true' \|\| ui == 'true') && full_tier == 'true'`；**静态三腿矩阵** |
| `e2e` / `image` / `ingest-image` / `performance` | `(rust == 'true' \|\| ci == 'true') && full_tier == 'true'` |
| 旧 Flutter `android` / `ios` / `android-release` / `ios-release` | **已删除**（P2-8 / ADR-29）：`ci/jobs/mobile/job.yml`、`ci/jobs/mobile-release/job.yml` 在 `230a187` 已是 `jobs: {}`，**不再是 `if: false`**；旧 `apps/mobile` 已 `git mv` 到 `archive/flutter-mobile/`。原生壳见 `mobile-android` / `mobile-ios` |
| `mobile-android` | **`if: needs.select.outputs.mobile == 'true' \|\| needs.select.outputs.full_tier == 'true'`（#633/`ce84299` 起，2026-12-19 复核）**；job 内仍是 fail-closed 硬门禁（无 step 级 `if` / `continue-on-error` / allowlist）：真跑 cargo-ndk 三 ABI 交叉编译、`testDebugUnitTest`（硬断言 `tests>0`）、`assembleDebug` 与 APK 三 ABI `.so` 断言，缺输入即 `failure`；仍在 `ci/jobs/policy/required-checks.json` 与 `gate.needs`（core 线 PR #601 实测约 10m1s pass）。被 job 级 `if` 跳过（`skipped`）时，`gate.py::select_skips_job` 按 mobile/full_tier OR 组判定：任一标志为 true 即应运行，全部非 true 才是合法路径跳过（#633 实证 run `50365395382`：`mobile-android`/`mobile-ios` 均 `skipped`、`gate` success）。**历史语境**：#633 之前该 job 无 job 级 `if`，docs-only / 纯 CI 元数据 PR 也会恒跑整条 Gradle/Kotlin/NDK 构建（见下方 2026-12-18 #593 复核段） |
| `mobile-ios` | **`if: needs.select.outputs.mobile == 'true' \|\| needs.select.outputs.full_tier == 'true'`（#633/`ce84299` 起，与 mobile-android 同形；2026-12-19 复核）**，但**非阻断**（不在 `required-checks.json` / `gate.needs`）：绑定生成等跨平台步骤在 Linux 真跑且 fail-closed，`xcodebuild` / xcframework 仅在 macOS + Xcode + 工程齐备时执行，非 macOS 走 step 级 skip 并写 `GITHUB_STEP_SUMMARY`，不伪造产物；job 被 `if` 跳过时同样由 `gate.py` OR 组判为合法路径跳过。**历史语境**：#633 之前同样无 job 级 `if` |
| `gate` | `if: always()` |

> **2026-12-18 复核（#593 门禁定性，历史语境保留）**：`performance` 在 quick PR（`full_tier=false`）上是 **tier 性 skipped**（`ci/jobs/performance/job.yml:5` 的 `full_tier == 'true'` 条件）；当时 `mobile-android` 因**无 job 级 `if`** 而**全量硬跑**；二者都不是 pending 卡住。仓库现行做法是**单一 `gate` context** + `ci/jobs/build/gate.py` 解释性聚合 skip，**不**把这两个另加为分支保护 required context；依据与理由见 [`ci/jobs/README.md`](../ci/jobs/README.md) 的门禁矩阵/C0 说明（旧 `architecture/14-quality-gate-two-tier.md` 已随 Phase 1 旧文档清理移除）。
>
> **2026-12-19 更新（#633 / `ce84299`，P3-6）**：上句「`mobile-android` 全量硬跑（无 job 级 `if`）」已过时——`mobile-android`/`mobile-ios` 均已加 `if: mobile == 'true' || full_tier == 'true'`，非 mobile 且非 full_tier 的 PR（docs-only、纯 CI 元数据等）会被路径跳过；`mobile-android` 仍为 required 硬门禁（job 内 fail-closed 步骤不变），`mobile-ios` 仍非阻断。`performance` 的 tier 性 skipped 定性不变。

### 2.1 Rust 代码 PR（`rust=true`，`ui/desktop/ci/contract=false`）

**会跑**：`fmt`、`clippy`、`test`（ubuntu+windows 两腿，`full_tier=true` 时走
`cargo test --workspace --locked` 全量工作区测试）、`native`（ubuntu+windows 两腿）、
`doc`、`wasm`、`wasm-browser`、`contract`、`audit`、`coverage`、`unwrap`、
`image`、`ingest-image`、`e2e`、`performance`、`mobile-android`、`mobile-ios`、`gate`。
其中 `mobile-android`/`mobile-ios` 在本节默认 full 层经 `full_tier=true` 的 OR 分支打开
（#633 起 `mobile || full_tier`）；若该 PR 命中 1.1 快车道（`full_tier=false`）且
`mobile=false`，二者改为 skipped，见 §2.7。

**会跳过**：`ui`、`web-v2`（`ui=false`）、`desktop`、`desktop-package`
（`desktop||ui=false`），以及已删除的旧 Flutter `android/ios` 作业（P2-8，见上表）。

> 注意：**纯 Rust PR 在粗粒度方案下不会跑 `desktop`/`desktop-package`**，因为这两个
> job 的 `if` 额外 AND 了 `desktop||ui` 域标志。这是“不改 workflow”的硬限制，
> 精细补丁（第 3 节）才会让 PR 无条件覆盖桌面家族。

### 2.2 UI / 桌面 PR（`ui=true` 或 `desktop=true`）

在 2.1 的基础上（若同时有 `rust/ci`），额外打开：`ui`、`web-v2`、`desktop`
（`ui/src-tauri` Rust 单测 + `win_shell_e2e`）、`desktop-package`（**静态三腿**：
ubuntu/deb-appimage、windows/nsis-msi、macos-aarch64）。若 `rust/ci` 也为 true，
2.1 的重作业（`e2e`/`performance`/`image`/`pg-migration`/`coverage`/`native`/
`wasm` 等）同样打开。

### 2.3 CI-only PR（`ci=true`，`rust/ui/desktop=false`，例如 #474）

**会跑**：`audit`、`e2e`、`performance`、`image`、`ingest-image`
（`(rust||ci) && full_tier`）。

**会跳过**：`test`/`native`/`doc`/`wasm`/`wasm-browser`/`pg-migration`/`coverage`
（无 `rust/contract`），以及 `desktop`/`desktop-package`/`web-v2`（无 `ui/desktop`）。

> 即粗粒度方案在 CI-only PR 上会拉起 docker/负载类重作业，却**不会**拉起桌面打包
> （域 AND 不满足）。这同样是不改 workflow 的限制；精细补丁把 `pr_tier` 接进
> desktop/e2e 的 `if` 后才修正。

> 注（2026-12-19，#633）：本节描述默认 fail-safe full 层（`full_tier=true`），
> `mobile-android`/`mobile-ios` 会经 `full_tier=true` 的 OR 分支一并运行；若 CI-only PR
> 命中 1.1 快车道（`full_tier=false`、`mobile=false`），二者跳过，见 §2.7。

### 2.4 代价：`full_tier=true` 会连带打开的重作业

> 本节描述默认 full 层；快车道（`full_tier=false`）下这些 deep 作业全部跳过，见 2.7。

`full_tier` 是所有深作业共享的全局 AND 门。对 `rust`/`ci` PR，下列基线 full 层
重作业会被一并拉进 PR：

- `performance`（服务构建 + 负载预算）
- `pg-migration`（Postgres service + 迁移/恢复演练）
- `image` / `ingest-image`（docker buildx 两镜像 + 冒烟 + trivy）
- `coverage`（`cargo llvm-cov` 工作区覆盖率 + 增量门禁）
- `native`（ubuntu+windows 工作区构建）
- `doc`、`wasm`、`wasm-browser`（文档 / wasm-pack / 浏览器测试）
- `mobile-android`（#633 起经 `full_tier=true` 的 OR 分支打开；full 层仍跑三 ABI
  交叉编译 + 单测 + APK 断言，#633 前 run `50359031514` 实测 578s；非 mobile 小改动
  快车道下跳过，见 §2.7）

也就是说，粗粒度 PR 门禁在代码 PR 上**接近一次完整 release/full gate**，而不是
“桌面 + E2E 下限”。

**墙钟估算（非实测）**：基线 Linux quick PR 约 8 分钟量级（任务背景给出；本机无法
跑真实 GitHub runner）。粗粒度 PR 新增上述 PG/docker/覆盖率/wasm/负载 + 桌面打包
（含 macOS 腿）等并行作业，关键路径大概率是 `desktop-package` 的 Windows/macOS
打包、`image`/`ingest-image` 的 buildx、`pg-migration` 与 runner 排队，估算
**约 35–70 分钟**（取决于 runner 容量、rust/npm/docker 缓存命中与排队），不是各
job 时长简单相加。这是用户明确要求的“不能只靠 Linux quick tier”，故照实施；
真实数字以首次 PR run 的 timing 为准，可用 `gh run view <run-id>` 复核并回填本节。

### 2.5 能否只用既有字段把范围压到“desktop 家族 + e2e”？（已核对：不能）

逐个核对基线 `if` 的 AND/OR 形状：

- `e2e`、`performance`、`image`、`ingest-image` 的条件**完全同形**：
  `(rust || ci) && full_tier`。**没有任何既有输出能把 e2e 与 performance/image/
  ingest-image 区分开**——它们共享 `rust/ci` 域标志与同一个 `full_tier` 门。
- `pg-migration`/`native`/`doc`/`wasm`/`wasm-browser` 是 `rust && full_tier`；
  `coverage` 是 `(rust||contract) && full_tier`。
- `desktop`/`desktop-package` 是 `(desktop || ui) && full_tier`；`web-v2` 只看 `ui`。
- `platforms` 只喂 `test`/`native` 的 `fromJSON` 矩阵，**不参与任何 job 的 `if`**，
  无法用来开关作业。
- 既有 select 输出仅 `rust/contract/ui/mobile/desktop/ci/full/full_tier/platforms/
  packages/workspace_full/reason`。唯一的全局 tier 杠杆是 `full_tier`：置 `false`
  会把 desktop/e2e 一起关掉；置 `true` 会把所有域标志满足的重作业一起打开。

结论：**在不改 workflow 的前提下，无法用既有字段只选 desktop 家族 + e2e 而关闭
performance/pg/image/coverage/native/wasm**。要做这种精细收窄，必须改 workflow
`if`（引入 `pr_tier` 等新标志），即第 3 节存档的补丁——而那需要 `workflow` scope。

补充：1.1 快车道用 `full_tier=false` 一次性关闭全部 deep 作业（含 desktop/e2e），
是已落地的粗粒度收窄；本节讨论的“保留 desktop 家族 + e2e、仅关闭其余重作业”的
精细组合仍未实现，需第 3 节补丁。

### 2.6 `desktop-package (macos-aarch64)` 被取消的如实风险

- 基线 `desktop-package` 矩阵是**静态三腿**（ubuntu / windows / **macos-latest**）。
  粗粒度 PR 在 `ui/desktop=true` 时会让 **macOS 腿也跑**。
- 上一轮真实发生过 `desktop-package (macos-aarch64)` 因 runner 争用被系统取消
  （见仓库外 `deliverable-0.4.1/docs/D-main-gate-trigger-blocker.md` 与历史 run）。
- `gate.py` 把矩阵腿被取消上报的 `abandoned` 视为非绿（`test_abandoned_matrix_leg_blocks`
  固化了该行为）：**一条被系统取消的 macOS 腿会让 `gate` 变红、阻塞 PR**，即使
  linux/windows 两腿都成功。这**不是“偶发、忽略即可”**——它是真实的合并阻塞/抖动源。
- 不改 workflow 就无法把 macOS 腿从 PR 静态矩阵里摘掉。当前可做的缓解：
  1. 对被取消的腿/整个 workflow 做 re-run（`gh run rerun <run-id> --failed`）；
  2. 应用第 3 节精细补丁（`desktop_matrix` 动态下发，PR 仅 linux+windows），从根上
     把 macOS 移出 PR 矩阵（需 `workflow` scope）；
  3. macOS 打包的发布覆盖仍由 `workflow_dispatch` full gate / release
     `workflow_call` 承担；
  4. `main` 保护必需 `gate` context（`strict=true`）+ 线性历史；**`enforce_admins` 自 2026-12-18 起为 `false`**（为纯文档直推有意关闭，见 [`direct-docs-merge.md`](direct-docs-merge.md)）。恢复管理员强制的方案与 dry-run 脚本见 [`ops/branch-protection-enforce-admins-recovery.md`](ops/branch-protection-enforce-admins-recovery.md)；恢复后 PR 必须绿 `gate` 才能合并。
- 如实交代：粗粒度桥接方案在 UI/桌面 PR 上**包含一条易被 runner 争用取消的 macOS
  打包腿**，这是“不改 workflow 也能落地”的已知代价，并非宣称 PR 已干净覆盖 macOS。

### 2.7 快车道（`quick`）PR 的实际作业范围

命中 1.1 条件的 PR 输出 `full_tier=false`，下列 deep 作业因 `if` 含
`full_tier == 'true'` 被跳过，`gate.py` 的 `select_skips_job` 把这些跳过判为
path-selected（explained skip），不会让 `gate` 变红：`native`、`doc`、`wasm`、
`wasm-browser`、`pg-migration`、`coverage`、`image`、`ingest-image`、`e2e`、
`performance`、`desktop`、`desktop-package`。

仍按既有域标志运行：`fmt`、改动包 `clippy`/`test`（ubuntu 单平台、`--manifest-path`
循环）、`contract`、`audit`、`unwrap`、`pg-integration`（rust 变更时）、`ui`、
`web-v2` 等；`gate` 恒跑。**`mobile-android`/`mobile-ios` 在快车道下默认跳过**
（#633 起 job 级 `if: mobile == 'true' || full_tier == 'true'`；快车道 `full_tier=false`，
非 mobile 路径 PR 的 `mobile=false`，OR 组全非 true → `gate.py` 判为合法路径跳过；
仅当改动 `crates/ffi/**`、`apps/mobile-*` 使 `mobile=true` 时才在快车道运行）。
`desktop-package` 的静态三腿矩阵在 `full_tier=false` 时整体不进入，因此快车道不产生
macOS 打包腿。

> 快车道是“不改 workflow、只复用既有 `full_tier` AND 门”的控制面收窄；它关闭的是
> 全部 deep 作业，并不提供 2.5 所述“只选 desktop 家族 + e2e”的精细组合——后者仍需
> 第 3 节存档补丁（`workflow` scope 到位后）。

## 3. 精细升级方案（`workflow` scope 到位后）：`ci-pr-tier-proper.patch`

- 补丁：[`docs/patches/ci-pr-tier-proper.patch`](patches/ci-pr-tier-proper.patch)
  （683 行，`git diff 7e0ec8f f5044b6` 导出；已在干净基线 `7e0ec8f` 上
  `git apply --check -p1` 通过）。
- 内容（上一版完整设计，已从当前分支历史中替换为粗粒度方案，仅以补丁存档）：
  - `select_targets.py`：`pull_request` → 新 tier `pr`、`pr_tier=true`、
    `platforms=[ubuntu,windows]`、新增 `desktop_matrix=[linux,windows]` 输出与
    `desktop_matrix_for()`；`push` 保持 `quick`；dispatch/call/schedule 仍 `full`。
  - workflow/fragment：`desktop`/`desktop-package`/`e2e`/`web-v2` 的 `if` 接入
    `full_tier || pr_tier`；`desktop-package` 矩阵改为 `fromJSON(desktop_matrix)`
    （PR = linux+windows，full = 再加 macos-aarch64）。
  - `gate.py`：tier AND 门泛化到 `full_tier`/`pr_tier`，兜底标志表同步。
  - `ci/jobs/tests/test_ci.py`：PR→`pr`/desktop/e2e/desktop-package 断言、
    push/dispatch 断言、路径过滤不降级回归、gate 场景；`ci/jobs/README.md` 同步。
- 目标态：PR 真跑 `desktop`、`desktop-package`（**仅 linux+windows**）、`e2e`、
  `web-v2` 与 `test(ubuntu+windows)`，**不跑** macOS 打包腿，也不把
  performance/pg-migration/image/coverage/native/wasm 整体塞进 PR。
- 应用步骤（拿到有 `workflow` scope 的凭据后；补丁基于基线 `7e0ec8f`，若已合入
  粗粒度方案，`select_targets.py`/`gate.py`/`test_ci.py` 可能需要 rebase 冲突解决）：

  ```bash
  git apply --check -p1 docs/patches/ci-pr-tier-proper.patch   # 干净基线可直接 check
  git apply -p1 docs/patches/ci-pr-tier-proper.patch
  python3 ci/jobs/compose.py --output-dir ci/jobs/generated      # 重新生成
  cp ci/jobs/generated/ci.yml .github/workflows/ci.yml           # 同步 live
  python3 ci/jobs/compose.py --check --check-live
  PATH=/home/user/.cargo/bin:$PATH python3 -m unittest discover -s ci/jobs/tests
  ```

  注意该补丁会改 `.github/workflows/ci.yml` 与 `ci/jobs/generated/**`，**推送时同样
  需要 `workflow` scope**（与第 4 节同一阻塞）。

## 4. `push: main` 触发：外部阻塞与可应用补丁

### 现状

`.github/workflows/ci.yml` 的 `on:` 只有 `pull_request` / `workflow_dispatch` /
`workflow_call`，顶部注释写明“main 只接受 PR 合并，合并后不再重复跑”。`concurrency`
已存在：`group: ci-${{ github.workflow }}-${{ github.ref }}` + `cancel-in-progress: true`。

### 实测拒绝证据（本机 token 无 `workflow` scope）

本机 GitHub 凭据是 OAuth App token，scope 仅 `gist, read:org, repo`，**没有 `workflow`**。
上一轮实测任何对 `.github/workflows/**` 的 `git push` 都被远端拒绝（原文）：

```
! [remote rejected] HEAD -> tmp/wfscope-probe
  (refusing to allow an OAuth App to create or update workflow `.github/workflows/ci.yml` without `workflow` scope)
```

因此本轮**不尝试 push workflow 改动、不反复重试、不请求/猜测凭据、不用 admin API 绕过**；
`push: main` 触发以可直接 `git apply` 的补丁交付：

- 补丁：[`docs/patches/ci-push-main-trigger.patch`](patches/ci-push-main-trigger.patch)
  （仅给 `.github/workflows/ci.yml` 的 `on:` 增加 `push: branches: [main]`，不动
  `concurrency`；在 `7e0ec8f` 与当前 r42/ci HEAD 上 `git apply --check -p1` 均通过）。
- 仓库外一致文档：`deliverable-0.4.1/docs/D-main-gate-trigger-blocker.md`
  （含同一 diff、`enforce_admins` 现状与回滚命令）。

### 应用命令（拿到有 `workflow` scope 的凭据后）

```bash
# 1) dry-run 检查（不写盘）
git apply --check -p1 docs/patches/ci-push-main-trigger.patch

# 2) 正式应用
git apply -p1 docs/patches/ci-push-main-trigger.patch

# 3) YAML 解析自检
python3 -c "import yaml; yaml.safe_load(open('.github/workflows/ci.yml')); print('yaml ok')"
```

### 应用后会发生什么

- 每次 push 到 `main` 都会触发 `ci.yml`；与现有 `concurrency` 叠加后，同一 ref 的连续
  push 会自动取消旧 run，不会堆积。
- `push` 事件当前 tier 是 `quick`（见第 1 节）：push run 默认跑 Linux 快集；若该次
  push 命中 full-trigger 路径（`Cargo.lock`/`contracts/**`/`crates/types/**` 等），
  `apply_tier` 会升级到 `full`。若 owner 要求 push:main 也跑桌面/E2E 下限，把
  `tier_for("push")` 改为 `full`（或引入 `pr` 层）并同步 `ci/jobs/tests/test_ci.py`。
- **两个必须同步的后续**（否则 `compose --check-live` 与 CI 单测会红）：
  1. `ci.yml` 是生成产物。把同一个 `push:` 块镜像到源 base
     `ci/jobs/workflows/ci.workflow.yml` 的 `on:`，然后
     `python3 ci/jobs/compose.py --output-dir ci/jobs/generated` 并把
     `ci/jobs/generated/ci.yml` 同步到 `.github/workflows/ci.yml`，使
     `python3 ci/jobs/compose.py --check --check-live` 通过。
  2. `ci/jobs/tests/test_ci.py` 的 `CiWorkflowTriggerTest` 目前断言 `push` 不存在；
     应用补丁后把该断言改为期望 `push.branches == ["main"]`（并更新类 docstring），
     否则 `python3 -m unittest discover -s ci/jobs/tests` 会失败。

### scope 到位前的等价保护（不需要 `workflow` scope）

1. **`enforce_admins` 当前为 `false`（2026-12-18 只读复核）**：`main` 分支保护仍要求
   `required_status_checks = { strict: true, contexts: ["gate"] }` 与 `required_linear_history=true`，
   但 `enforce_admins.enabled=false`（只读 `gh api repos/bear20252026/wxlike/branches/main/protection`
   复核：`enforce_admins=false`、contexts=`['gate']`、strict=True）。这是为纯文档直推有意关闭
   （见 [`direct-docs-merge.md`](direct-docs-merge.md)），**不是**“已核实为 true”。

   恢复管理员强制（连 owner 也必须让新 SHA 有绿 `gate` 才能进 main）的完整方案、ruleset 模板与
   dry-run 脚本见 [`ops/branch-protection-enforce-admins-recovery.md`](ops/branch-protection-enforce-admins-recovery.md)。
   注意现行 REST 端点：启用用 **POST**、停用用 **DELETE**（`PUT` 用于整个 protection 更新，
   对 `.../enforce_admins` 子资源发 PUT 会 405）：

   ```bash
   # 只读复核
   gh api repos/bear20252026/wxlike/branches/main/protection
   # 启用（admin；建议先用 scripts/gh-branch-protection/enforce-admins.sh enable 做 dry-run）
   gh api -X POST repos/bear20252026/wxlike/branches/main/protection/enforce_admins
   # 回滚（关闭管理员强制）
   gh api -X DELETE repos/bear20252026/wxlike/branches/main/protection/enforce_admins
   ```

2. **手动 full gate**：合并后如需复验 main，用 `workflow_dispatch` 跑 `ci.yml`
   （`tier=full`，三平台全矩阵）：

   ```bash
   gh workflow run ci.yml --ref main
   ```

3. **PR 门禁本身已覆盖桌面/E2E（粗粒度，见第 2 节）**：在默认 full 层、域标志满足时
   `desktop`、`desktop-package`、`e2e`、`web-v2` 会在 PR 上真实运行；纯 Rust/CI-only
   PR 的桌面家族覆盖缺口与 macOS 腿风险见 2.1/2.3/2.6，精细补丁（第 3 节）补齐。
   命中 1.1 快车道的小改动 PR 走 `quick`，`desktop`/`e2e` 等 deep 作业随
   `full_tier=false` 跳过（见 2.7），本条描述的是默认 fail-safe full 层。

## 5. 相关文件

- 控制面（本轮改动）：`ci/jobs/build/select_targets.py`（`tier_for` / `apply_tier` /
  `is_small_change` 快车道判定）、`ci/jobs/lib/gitdiff.py`（`diff_numstat` 行数统计）、
  `ci/jobs/build/gate.py`（`full_tier` AND 门与兜底标志表）、
  `ci/jobs/tests/test_ci.py`（默认 fail-safe full、快车道阈值/输出、gate 场景、
  workflow 字段依赖回归）。
- 工作流（**本轮未改，与基线一致**）：`.github/workflows/ci.yml`、
  `ci/jobs/generated/ci.yml`、`ci/jobs/workflows/ci.workflow.yml`、
  `ci/jobs/*/job.yml`、`ci/jobs/build/web_v2.job.yml`。
- 补丁：`docs/patches/ci-pr-tier-proper.patch`（精细升级，需 workflow scope）、
  `docs/patches/ci-push-main-trigger.patch`（push:main 触发，需 workflow scope）。
- 仓库外：`deliverable-0.4.1/docs/D-main-gate-trigger-blocker.md`、
  `deliverable-0.4.1/docs/patches/README.md`。

## 6. 2026-12-19 CI 优化批次落地更新（当前事实）

> 本节是 2026-12-19 批次（#639 A1–A4 + CI 优化报告 §6 deferred 全项）合并后的**当前事实**；
> 前文 §1–§5 保留 r42/ci 时期的历史语境（其中「workflow 未改」「`on:` 只有
> pull_request/workflow_dispatch/workflow_call」「`audit` 单 job」「test 单腿循环」等表述已过时）。
> 事实源：`ci/jobs/workflows/ci.workflow.yml`、`ci/jobs/generated/ci.yml`、`ci/jobs/*/job.yml`、
> `ci/jobs/policy/paths.json`、`ci/jobs/policy/required-checks.json`、`ci/jobs/build/gate.py`。

### 6.1 触发事件（`ci.workflow.yml` `on:`）

- `pull_request`：显式 `types: [opened, synchronize, reopened]`（与 GitHub 默认一致；draft PR 在
  `opened` 即触发，required `gate` 不缺）。
- `workflow_dispatch` / `workflow_call`：保留。
- `schedule: - cron: '17 18 * * *'`（UTC 18:17 = 北京 02:17，每日 1 次全矩阵巡检；遵循「大批量、
  少次数」，不恢复 `push: main`）。`schedule` 无 `base.sha`/`before`，`select` 走 first-run
  fallback（`--changed-file unclassified/first-run`）→ 未分类 full；`tier_for('schedule')` 固定
  `full` / `FULL_PLATFORMS`（三平台）。
- `push` 仍**不触发** ci.yml。

### 6.2 选路与路径分类（#639 A1–A4）

- `paths.json`：`security/**`、`tests/security/**` 从 ignore 移入 `full_matrix_triggers`；
  `schema/proposals/**`、`ui/src-tauri/**` 进 `full_matrix_triggers`；`contract`/`mobile` 去掉
  `archive/flutter-mobile/**`（移除后未分类 → fail-safe 升级 full 矩阵）。
- **反向依赖闭包**：quick 档 `packages` 不再只是改动文件最近的 manifest，而是
  `workspace_impact.reverse_dependency_closure` 的传递闭包（tomllib 解析根 `Cargo.toml`
  members/exclude、`workspace.dependencies` path、各包 `dependencies`/`build-dependencies`/
  `dev-dependencies`/`target.*.dependencies` 的 path 与 `workspace=true`）；图解析失败 →
  `full_reason` → 升级 `full`/`FULL_PLATFORMS`（fail-safe）。
- **删除文件**：`gitdiff.changed_files` 去掉 `--diff-filter=ACMR`（D/T 等状态也进入分类）。
- 未新增 workflow 消费的 select output；`SMALL_CHANGE_MAX_LINES=5000` 未变。

### 6.3 作业变化

- **audit 拆分（优化 5）**：单 `audit` 拆为 `audit-python`（`if: rust == 'true' || ci == 'true'`，
  纯 Python/静态守卫：quality-gate --diff、check_domain_sql、guard_scope_guard、
  progress_snapshot、check_pins（--pins-only + 全量）、check_integration_requests、compose
  --check --check-live、`ci/jobs/tests` + `scripts/tests`、check-native-shell）与
  `audit-rust`（`if: rust == 'true'`：typos、cargo deny、cargo metadata 根/desktop、
  dep_graph_guard、cargo audit 根/desktop）。`gate.needs` 与
  `ci/jobs/policy/required-checks.json` 同步为 `audit-python` + `audit-rust`（均 required）。
- **gate 表达式解析（优化 8）**：`gate.py` 对手写 `if:` 做词法 + 递归下降 AST 解析
  （`&&`/`||`/`==`/`!=`/`!`/括号/字符串/函数/点路径），`full_tier_is_top_level_or` 判定
  `full_tier` 是否处在顶层 OR 组；解析失败且作业若被 skip 则 fail-closed（判未解释 → gate 红）；
  新增 `test_ci_gate_audit.py` 的 gate↔required parity / gate.needs 可达性 / 无
  `continue-on-error` 守卫测试。
- **test 分片（优化 4）**：`test` matrix 增加 `shard: [0, 1]`，显示名 `test (<os>, shard <n>)`；
  quick 档 changed-package 列表由 `ci/jobs/build/shard_packages.py` 轮转分片并行（并集=全部、
  交集为空；空分片显式成功，坏 JSON 非 0）；full 档仅 shard 0 跑一次
  `cargo test --workspace --locked`，shard 1 为显式 no-op（不重复全量），且
  `runs-on` 固定改到 `ubuntu-latest`，避免 no-op 腿占用 macOS/Windows runner
  排队后被容量取消、连带拖红 gate。`gate` 仍按 job id
  `test` 聚合，job 结果取所有 matrix 腿汇总。
- **pg-migration 迁移归并（优化 3）**：full 档 `pg-migration` 内联的 M010–M024 DDL + 断言步骤
  归并为调用 quick 档同款 `scripts/pg_apply_migrations.sh`（`APPLY_ASSERTS=1`），单一事实源；
  并补齐原 full 档缺失的 M026–M028 与对应断言（不删任何迁移/断言，幂等重跑保留）。
- **mobile-android Gradle 缓存（优化 2）**：`setup-java` 后接
  `gradle/actions/setup-gradle@v4`（SHA `ed408507eac070d1f99cc633dbcf757c94c7933a`，已入
  `ci/jobs/policy/action-pins.json`）；仅加缓存，断言步骤不变。
- **npm cache 例外（优化 7）**：`mobile-android`/`mobile-ios` 无 `package.json`/lockfile、不跑
  `npm ci`（node 仅跑 `scripts/mobile/verify-bindings.mjs --skip-build`，只用内置模块），
  故**有意不启用** `cache: npm`（fragment 注释与 `ci/jobs/README.md` 标明，测试锁定）。
- **fetch-depth 收窄（优化 9）**：`contract`、`release` 两 job 去掉 `fetch-depth: 0`
  （脚本无 git 历史依赖）；`audit-python`/`audit-rust`/`build` 等仍需历史的 job 保持全量。
- **空 fragment 退役（优化 9）**：`ci/jobs/mobile/job.yml` 删除，`ci.workflow.yml` fragments
  去掉 `mobile`（同目录 `check_apk.py`/`check_ipa.py`/`check_device_evidence.py` 保留）。
- **`mobile-apk.yml` paths 过滤（优化 9）**：`push.branches: [main]` 下加 `paths`
  （`apps/mobile-android/**`、`crates/**`、`Cargo.toml`、`Cargo.lock`、`rust-toolchain*`、
  `.cargo/**`、`scripts/mobile/**`、`.github/workflows/mobile-apk.yml`），排除 `server/**`、
  `apps/mobile-ios/**`、`ci/jobs/mobile-android/**` 等；`workflow_dispatch` 保留。
- **merge queue（优化 6）**：**本轮不启用、未做任何分支保护写操作**；仅新增只读设计评估
  [`docs/ops/merge-queue-evaluation-2026-12-19.md`](ops/merge-queue-evaluation-2026-12-19.md)。
