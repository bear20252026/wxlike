# CI 全链路优化设计审计报告（2026-12-19）

- 审计域：`ci/jobs/**`（控制面 + fragments + 生成产物）、`.github/workflows/*.yml`、`docs/ci-triggers.md`、`ci/jobs/README.md`、`ci/jobs/tests/test_ci.py`
- 审计基线：`origin/main` = `a81b3c5`（2026-12-19，含已合入的 **#633 `ce84299`** 与批次政策 `a81b3c5`）。报告中所有 `file:line` 均对应该基线；#633 合入前的旧行为单独标注「pre-#633」。
- 审计方式：**只读静态审计 + `gh api` 拉取真实 run/job 时长**；云主机未执行任何 cargo/gradle/npm 构建，未改任何代码/配置/CI 文件。
- 交付形态：本文件为**纯文档新增**（`docs/ops/`）。按 2026-12-19「大批量、少次数」批次政策，本线先在 `up-ci-opt` worktree 本地 commit 累计、**不 push、不开 PR**；是否按 `docs/direct-docs-merge.md` 直推 main 由编排统一裁定（见 §9）。
- 硬约束遵守：**不放松门禁、不改阈值、不跳测试、不加 `continue-on-error`**；所有结论带证据（`file:line` 或 run id）。本报告只做设计与审计，可选低风险 PR 本轮 deferred（§8）。

---

## 0. 执行摘要

### 0.1 P0/P1 结论

- **未发现 P0**：没有发现门禁被绕过、required context 缺失、`continue-on-error` 滥用、或 cancelled/failure 被误判为绿的正确性缺陷。`gate.py` 对 `cancelled/abandoned/timed_out/failure` 一律 fail-closed（`ci/jobs/build/gate.py:31` 的 `GREEN_RESULTS` 仅含 `success/skipped`，`gate.py:190` 的 `not_green` 把其余结果判红）。
- **P1-1（已由 #633 修复，`ce84299`）**：pre-#633 的 `mobile-android`/`mobile-ios` **无 job 级 `if`**，在纯 CI/文档/无关 PR 上恒跑，单 job 墙钟 9.2–10.1 min（run `50361273305` 555s、`50359119244` 604s、`50359031514` 578s）。#633 加 `if: mobile == 'true' || full_tier == 'true'`（`ci/jobs/mobile-android/job.yml:38`、`ci/jobs/mobile-ios/job.yml:32`），并由 `gate.py` 的 OR 形态识别（`gate.py:113-175`）与 `paths.json` 补路径（`ci/jobs/policy/paths.json:48-52`）闭环。**端到端实证**：#633 自身 PR run `50365395382` 中 `mobile-android`/`mobile-ios` 均 `skipped`、`gate` `success`。
- **P1-2（已由 #633 修复，`ce84299`）**：`.github/workflows/mobile-apk.yml`（手写、不经 compose）在 #602 升级 AGP 9.5.3（需 Gradle ≥9.6.0）/compileSdk 37.1 后仍下载 Gradle 8.11.1、装 `platforms;android-35`/`build-tools;35.0.0`，导致 push main 的 run `50363827882` **failure**（日志：`Minimum supported Gradle version is 9.6.0. Current version is 8.11.1`）。#633 改为 `./gradlew`（working-directory `apps/mobile-android`）+ `platforms;android-37.1` + `build-tools;36.0.0` + `ndk;27.2.12479018`，apksigner 指向 36.0.0。**本审计不在自己的 PR 中重复修改 `mobile-apk.yml`**（该文件属 #633 域，已合入）。

### 0.2 ROI 前 5 优化项（详见 §6）

| 排名 | 优化项 | 证据 | 预期收益（估算，需实测回填） | 风险 | 状态 |
| --- | --- | --- | --- | --- | --- |
| 1 | **mobile 两 job 路径门控**（`mobile||full_tier` + gate OR + paths 补全） | run `50361273305`/`50359119244`/`50359031514`；run `50365395382` 实证 skip+gate 绿 | 非 mobile PR 关键路径 **−9~12 min**（mobile-android 555–604s + mobile-ios 105–135s） | 低（已合入，门禁未放松，gate 仍解释 skip） | **已修（#633）** |
| 2 | **mobile-android 接入 Gradle 依赖缓存**（`gradle/actions/setup-gradle` 或 `actions/cache` 缓存 `~/.gradle`） | 全仓无 `setup-gradle`/Gradle cache（grep 无命中）；`ci/jobs/README.md:231` 自认「No Gradle cache is configured yet」；job 555–644s | 冷 Gradle 依赖/配置 **−1~3 min/次**（估算，需 run 实测） | 低-中（仅缓存，不改门禁；键设计防污染） | 候选低风险 PR，**本轮 deferred（批次政策）** |
| 3 | **quick 档 `pg-integration`（400s/6.7min）与 `pg-migration` 迁移回放去重/分层** | run `50359031514` pg-integration 400s；`ci/jobs/pg-integration/job.yml:51-55` 每次全量回放 M010–M024+断言；`pg-migration` 同脚本另跑（`ci/jobs/build/job.yml:319-404`） | quick 档 **−2~4 min**（先测迁移脚本耗时占比再定） | 中（迁移是全局契约，**不得跳迁移/不得减断言**，只做分层与缓存） | 待拍板（需先度量） |
| 4 | **`test (ubuntu)` 443s 新瓶颈：缓存命中率核对 + changed-package 分片并行** | run `50359031514` test-ubuntu 443s（#633 后非 mobile 小改动墙钟≈8min，test 成最长腿）；`ci/jobs/build/job.yml:124-140` 顺序 `--manifest-path` 循环 | 关键路径 **−1~3 min**（分片并行，不跳测试） | 中（分片需保证包覆盖完整、缓存键不抖动） | 待拍板（先看缓存命中日志） |
| 5 | **`audit` 拆分 Python 快守卫 vs cargo 重审计** | run `50361273305` audit 53s；`ci/jobs/audit/job.yml:19-52` ci-only 也装 rustup + `cargo deny/audit/metadata`（含 ui/src-tauri 重复 metadata/audit） | ci-only PR **−20~40s**（估算），并缩短 audit 关键路径 | 低（纯 job 拆分，须同步 `gate.needs`/`required-checks.json`/compose） | 候选 PR，本轮 deferred |

> 其余项（merge_group 队列、fetch-depth 收窄、npm cache 补齐、concurrency queue 评估、gate↔required parity 测试、OR 启发式 AST 化）见 §6，按 ROI 排序。

---

## 1. 基线实测数据（run id + job 时长 + 证据）

> 时长口径：`gh api .../actions/runs/<id>/jobs` 的 `started_at→completed_at`（job 在 runner 上的执行秒数，**不含排队**）；墙钟为用户侧复核值（含排队/调度），标注「用户侧」。下列数字由本审计用 `gh api` 重新拉取核对（2026-12-19）。

### 1.1 用户给定基线（已独立复核 job 时长）

| Run | 分支/事件 | 墙钟（用户侧） | 关键 job 时长（gh api 实测） | 说明 |
| --- | --- | --- | --- | --- |
| `50361273305` | `up-dependabot` / PR，head `9df3434`，success，2026-12-18T18:31Z | 12.4 min | mobile-android **555s**、mobile-ios **129s**、audit 53s、gate 9s、select 5s；其余 `skipped` | 仅改 `.github/dependabot.yml`+docs；pre-#633 mobile 恒跑，纯 CI 配置改动被拖到 12min |
| `50359031514` | `up-core2` / PR（quick tier），head `e5597d5`，success，18:18Z | 17.3 min | mobile-android **578s**、test(ubuntu) **443s**、pg-integration **400s**、clippy 208s、mobile-ios 135s、audit 53s、fmt 18s、contract 14s、gate 12s、unwrap 9s、select 6s | quick 档仍跑 mobile-android（pre-#633 无 if）；test/pg 为 Rust 侧瓶颈 |
| `50359119244` | `up-gov-sourceaudit` / PR，head `088c286`，success，18:19Z | 16.6 min | mobile-android **604s**、mobile-ios 105s、gate 8s、select 7s；其余 `skipped` | 仅 mobile 两 job 在跑（pre-#633），纯审计/文档类改动被拖 16.6min |

**复核结论**：用户侧数字与 `gh api` job 时长一致；pre-#633 的主要矛盾是 **mobile-android 9–10min 恒跑**，#633 已从触发面修掉（见 §0.1 P1-1、§4 优化项 1）。

### 1.2 补充 run（#640/#641、#633 自身、mobile-apk 失败、concurrency 取消）

| Run | 分支/事件 | 关键 job 时长 / 结论 | 用途 |
| --- | --- | --- | --- |
| `50364285184` | PR #640 `up-web-deps`（OPEN，依赖分支未 rebase，pre-#633 workflow） | mobile-android 592s、mobile-ios 133s、web-v2 94s、select 8s、gate 7s | web 依赖 PR 仍被 mobile 拖尾；佐证 #633 前的常态 |
| `50364787928` | PR #641 `up-gov-deps`（OPEN，full tier，pre-#633 workflow） | native(macos) **644s**、mobile-android 620s、pg-integration 487s、pg-migration 446s、native(ubuntu) 422s、desktop 395s | full tier 关键路径由 native(macOS)/mobile/pg/desktop 并行腿构成；单 job 时长不可相加，墙钟取最长腿+排队 |
| `50365395382` | PR #633 `up-ci-if`（head `1699c0f`，已合入 `ce84299`） | select `success`；**mobile-android `skipped`、mobile-ios `skipped`**；gate `success` | **#633 门控端到端实证**：CI-only PR（`mobile=false`、`full_tier=false`）正确跳过 mobile 且 gate 接受 skip |
| `50363827882` | `main` / **push**，mobile-apk，**failure** | 日志 `Minimum supported Gradle version is 9.6.0. Current version is 8.11.1`（用户侧提供，结论经 `gh api` 复核为 failure） | P1-2 证据；#633 已修（`ce84299`） |
| `50363767781`、`50363147855` | `up-ci-if` / ci，`cancelled` | 同 ref 连续 push 旧 run 被取消 | concurrency `cancel-in-progress` 有效（见 §5-B3） |
| `50360904496` | `up-dependabot` / ci，`cancelled` | 同上 | 同上 |
| `50360033161` | `up-web2` / ci，`cancelled` | 同上 | 同上 |
| `50359130052` | `dependabot/cargo/uniffi-0.33.0` / ci，`cancelled` | 同上 | 同上 |
| `50363356573`、`50363338899`、`50363323212`、`50361976339`、`50361473273` | `main` / mobile-apk，`cancelled` | main 连续 push 时旧 mobile-apk run 被取消 | mobile-apk 自带 concurrency（`.github/workflows/mobile-apk.yml:19`）同样生效 |

> 说明：#640/#641 为 OPEN 依赖打包 PR，其 run 基于未 rebase 的旧 workflow（pre-#633），用于补充 **full tier 各 job 时长分布**，不代表 #633 合入后的门控行为。

---

## 2. 现状数据流图（select → if gates → gate 聚合）

### 2.1 端到端数据流

```mermaid
flowchart TD
    A["PR / workflow_dispatch / workflow_call<br/>(ci.workflow.yml:9-12; 无 push、无 merge_group)"] --> B["select job<br/>ci/jobs/build/job.yml:2-37<br/>checkout fetch-depth:0 (L23)"]
    B --> C["select_targets.py<br/>--base/--head (L36) 或 --changed-file 强制 full (L34)"]
    C --> D["lib/gitdiff.py diff_numstat (L138-164)<br/>workspace_impact.py full_trigger_overrides"]
    C --> E["GITHUB_OUTPUT:<br/>rust/contract/ui/mobile/desktop/ci<br/>full/full_tier/platforms/packages/workspace_full/reason"]
    E --> F{"各 job 级 if<br/>needs.select.outputs.*<br/>(fragments → compose 生成 ci.yml)"}
    F -->|rust=='true'| G["fmt / clippy / test(矩阵) / unwrap / contract"]
    F -->|rust && full_tier| H["native / doc / wasm / wasm-browser / pg-migration / coverage / image / e2e / performance"]
    F -->|rust=='true'| I["pg-integration (仅 rust，无 full_tier 门)<br/>pg-integration/job.yml:14"]
    F -->|ui||desktop| J["ui (OR 先例 job.yml:261) / desktop / desktop-package"]
    F -->|ui=='true'| K["web-v2"]
    F -->|rust||ci| L["audit (audit/job.yml:5)"]
    F -->|mobile||full_tier| M["mobile-android / mobile-ios (#633, job.yml:38/32)"]
    G --> N["gate job (if: always())<br/>audit/job.yml:140-178<br/>needs: 22 个 job (L142-163)"]
    H --> N
    I --> N
    J --> N
    K --> N
    L --> N
    M --> N
    N --> O["gate.py (audit/job.yml:172-176)<br/>NEEDS_JSON + SELECT_JSON"]
    O --> P["required-checks.json (23 项含 gate)<br/>disabled-jobs.json (当前空)"]
    O --> Q["JOB_SELECT_FLAGS: 正则扫 generated/ci.yml (gate.py:77-107)<br/>+ _FALLBACK_SELECT_FLAGS (L47) + JOB_FULL_TIER_OR (L144)"]
    O --> R{"三分类 (gate.py:192-201)"}
    R -->|result != success/skipped| S["not_green → exit 1 (L190,173-174)"]
    R -->|skipped 且 select 解释为路径跳过| T["path_skipped → 绿"]
    R -->|skipped 且在 disabled 台账| U["retired → 绿"]
    R -->|skipped 但无法解释| V["unexplained → exit 1 (L200-201,175-177)"]
    N --> W["check_gaps.py (audit/job.yml:175-176, 非阻断 daily)"]
```

### 2.2 关键事实

- **单一聚合 context**：分支保护只要求 `gate`（2026-12-19 只读复核：`contexts=["gate"]`、`strict=true`、`enforce_admins=false`、`required_linear_history=true`）。`gate` job `if: always()`（`audit/job.yml:165`），因此上游失败/取消时 gate 仍运行并由 `gate.py` fail-closed 判红。
- **select 是唯一分类器**：`select_targets.py` 正向把变更路径映射到 6 个 target（`TARGETS`，`select_targets.py:22`）+ tier/platforms；各 job 的 `if` 只消费其 output；`gate.py` 反向从生成的 `ci.yml` 正则提取每个 job 引用的 flag（`gate.py:88`），用于判断「skip 是否可被 select 解释」。
- **compose 单一事实源**：`ci/jobs/workflows/ci.workflow.yml`（`on`/`env`/`concurrency`/fragments 列表）+ `ci/jobs/*/job.yml` 经 `ci/jobs/compose.py` 渲染到 `ci/jobs/generated/ci.yml`，再同步 `.github/workflows/ci.yml`，并写 `SHA256SUMS`；`audit` job 内 `compose.py --check --check-live`（`audit/job.yml:59-60`）防漂移。
- **mobile-ios 非阻断**：不在 `required-checks.json` 的 `required` 列表，也不在 `gate` 的 `needs`（`audit/job.yml:142-163` 无 mobile-ios）；其 job 名自带 `non-blocking`（`ci/jobs/mobile-ios/job.yml:30`）。mobile-android 则在 required 与 gate.needs 中（硬门禁）。

---

## 3. 逻辑 Bug / 风险清单（P0–P3，每条带证据 + 修法 + 状态）

> 严重度口径：P0=门禁绕过/错误绿；P1=显著墙钟或必现失败；P2=正确性边角/可维护性/中等优化；P3=死代码/文档漂移/低收益。**未发现 P0。**

### P1

#### P1-1 mobile 两 job 无门控恒跑（pre-#633）——**已由 #633 修复（`ce84299`）**

- 证据：pre-#633 `mobile-android` 无 job 级 `if`（`docs/ci-triggers.md:133` 旧表明确记载「无 job 级 if，fail-closed 硬门禁」）；run `50361273305` 555s、`50359119244` 604s、`50359031514` 578s；纯 CI 改动 run `50361273305` 墙钟 12.4min、`50359119244` 16.6min。
- 修复（已合入）：`ci/jobs/mobile-android/job.yml:38`、`ci/jobs/mobile-ios/job.yml:32` 加 `if: needs.select.outputs.mobile == 'true' || needs.select.outputs.full_tier == 'true'`；`gate.py:113-175` 增 OR 形态识别；`paths.json:48-52` 补 `apps/mobile-android/**`、`apps/mobile-ios/**`；`audit/job.yml:65-66` 接入 `scripts/check-native-shell.py`。
- 端到端验证：run `50365395382`（#633 自身 CI-only PR）mobile 两 job `skipped`、gate `success`。
- 残留注意：#633 合入后 `docs/ci-triggers.md:133-134` 的 §2 表格仍描述「mobile-android 无 if / mobile-ios 无 if」，**文档已漂移**（见 P3-6）。

#### P1-2 `mobile-apk.yml` push main 必失败（Gradle/SDK 未随 #602 升级）——**已由 #633 修复（`ce84299`）**

- 证据：run `50363827882`（main push，mobile-apk，conclusion=failure，`gh api` 复核）；pre-#633 `.github/workflows/mobile-apk.yml` 仍 `gradle-8.11.1`（旧 L84-87）、`platforms;android-35`/`build-tools;35.0.0`（旧 L67-68）、apksigner `build-tools/35.0.0`（旧 L140）；失败日志 `Minimum supported Gradle version is 9.6.0. Current version is 8.11.1`。根因：#602 升 AGP 9.5.3（需 Gradle ≥9.6.0）/compileSdk 37.1/wrapper 9.9.4，但手写 workflow 未同步。
- 修复（已合入）：#633 改为 `./gradlew`（`working-directory: apps/mobile-android`）、`platforms;android-37.1` + `build-tools;36.0.0` + `ndk;27.2.12479018`、apksigner 36.0.0。
- 本审计约束：**不在本线 PR 重复改 `mobile-apk.yml`**（已合入，属 #633 域）。

### P2

#### P2-1 `gate.py` OR 形态识别为字符串启发式，存在未来表达式误分类边角（#633 修复后的残留）

- 现状（post-#633）：`_full_tier_ored_expr()`（`gate.py:113-118`）判定条件为 `"full_tier" in expr and "||" in expr and "&&" not in expr`；`job_full_tier_or_flags()`（`gate.py:120-142`）扫 `generated/ci.yml` 的 job `if`，解析失败兜底 `{"mobile-android","mobile-ios"}`；`select_skips_job()` 在 `gate.py:158` 分两支：`full_tier in flags and domain not in JOB_FULL_TIER_OR` 走旧 AND 门，否则（`gate.py:171-175`）走 OR 组（所有标志任一 true 即应运行，全部非 true 才合法跳过）。
- 已覆盖的正确情形：
  - 既有深作业 `(a||b) && full_tier` 含 `&&` → 进 AND 支（`gate.py:158-170`），`full_tier=="false"` 单独解释跳过（L159-160），`full_tier=true` 但域标志全 false 时仍判跳过（L161-168），与 `(a||b)&&full_tier` 真值表一致。
  - mobile 两 job `mobile||full_tier`（无 `&&`）→ 进 OR 支（L171-181），`mobile=true` 或 `full_tier=true` 都判「本应运行」，被 skip 即 unexplained。
  - 纯 `full_tier` 单标志 job：AND 支内 `domain_flags` 为空时 `return select.get("full_tier") != "true"`（`gate.py:164-168`），语义正确（当前无存活此类 job，属防御分支）。
- **残留边角（P2，当前无活例）**：若未来出现**顶层 OR 但嵌套含 AND** 的表达式，例如 `full_tier == 'true' || (a == 'true' && b == 'true')`，因含 `&&` 会被 `_full_tier_ored_expr` 判为 False → 误入 AND 支；当 `full_tier=true` 而 `a/b=false` 时，AND 支会误判「合法跳过」，与顶层 OR 真值相反（可能把本应运行的 job 解释成 path-skip，**方向是放松解释**，需警惕）。反向误判（把 AND 当 OR）当前不可能：所有 AND 深作业都含 `&&`。
- 修法（不属低风险，需配测试）：把 `if` 表达式解析为 AST（或在 fragment 用结构化字段声明 `tier_shape: and|or`），`gate.py` 基于 AST/声明判定，而非子串启发式；并在 `ci/jobs/tests/test_ci.py` 增加 `full_tier || (a && b)` 用例固化。当前 mobile 两 job 形态简单，**不阻塞**，列为可维护性改进。

#### P2-2 quick 档 `pg-integration` 6.7min，且与 `pg-migration` 重复回放同一套迁移

- 证据：run `50359031514` pg-integration **400s**；`ci/jobs/pg-integration/job.yml:14` 的 `if` 仅 `rust=='true'`（**无 `full_tier` 门**，注释 L4-6 说明是有意让 quick 也跑真实 PG）；其步骤 `scripts/pg_apply_migrations.sh`（`pg-integration/job.yml:51-55`，`APPLY_ASSERTS=1` 回放 M010–M024 + 全部断言）与 `pg-migration`（`ci/jobs/build/job.yml:319-404`，同样逐文件首跑+重跑+断言）重复应用迁移；两者各起一个 `postgres:19.0` service（`pg-integration/job.yml:19-33`、`build/job.yml:289-302`），无法跨 job 共享 service。
- 定性：**不是 bug**（真实 PG 仓储测试是 quick 车道的有意覆盖，`pg-integration/job.yml:4-9` 明确「0 个测试执行即失败」）。但在 #633 后非 mobile 小改动墙钟≈8min 的背景下，它是 test-ubuntu 之外的第二长腿。
- 优化方向（**不得跳迁移/不得减断言**）：先在 runner 上度量 `pg_apply_migrations.sh`（DDL+断言）与 `pg_platform_tests.sh`（仓储测试）各自耗时；若迁移回放占比高，评估「迁移幂等回放 + 全量断言」保留在 full-only 的 `pg-migration`，quick 的 `pg-integration` 只对 changed crates 跑平台仓储测试（迁移由 full 车道兜底），或对迁移脚本做增量/缓存（PG service 内数据卷不跨 job，缓存需另设计，风险高）。**需先度量再拍板**，见 §6 优化项 3。

#### P2-3 `audit` 单 job 混合 Python 快守卫与 cargo 重审计，ci-only PR 也装 Rust 工具链

- 证据：`ci/jobs/audit/job.yml:5` `if: rust=='true' || ci=='true'`；job 内 `rustup toolchain install`（L19-23）、`cargo deny check`（L35-36）、`cargo metadata` 根（L37-38）与 `ui/src-tauri`（L45-47）、`cargo audit` 根（L48-49）与 `ui/src-tauri`（L50-52）；run `50361273305` audit 53s（该 PR 仅改 dependabot.yml+docs，`ci=true`）。
- 问题：ci-only 改动（如 #633 自身）不需要 cargo deny/audit/metadata，却为它们装 rustup + 拉依赖；根与 Tauri 两套 `cargo metadata/audit` 是不同 workspace（合理），但可按域拆分。
- 修法：拆为 `audit-python`（`rust||ci` 都跑：compose 校验、ci 单测、scripts 单测、check_pins、integration-requests、quality-gate 等纯 Python）与 `audit-rust`（仅 `rust`：deny/audit/metadata）；同步 `gate.needs`（`audit/job.yml:142-163`）、`required-checks.json`、compose 产物与 `SHA256SUMS`，跑 `python3 ci/jobs/compose.py --check --check-live` 与 `python3 -m unittest discover -s ci/jobs/tests`。风险低（纯 job 拆分，不放松任何检查），但属 CI 改动，按批次政策走 PR。

#### P2-4 `mobile-android` 无 Gradle 依赖缓存，9–10min 作业冷启动

- 证据：全仓 grep 无 `gradle/actions`/`setup-gradle`/Gradle `actions/cache`；`ci/jobs/README.md:231` 明确「No Gradle cache is configured yet」；mobile-android job 时长 run `50361273305` 555s、`50359031514` 578s、`50359119244` 604s、`50364285184` 592s、`50364787928` 620s；job 内 `./gradlew testDebugUnitTest`/`assembleDebug`（生成 ci.yml 约 L797/L800）每次冷解析依赖。
- 修法（低风险、仅缓存）：在 `ci/jobs/mobile-android/job.yml` 加 `gradle/actions/setup-gradle@v4`（官方，见 §7）或 `actions/cache` 缓存 `~/.gradle/caches` + `~/.gradle/wrapper`，key 含 `apps/mobile-android/**/gradle.lockfile`/`build.gradle*`/`gradle-wrapper.properties` 哈希与 OS；**不改测试/断言/门禁**。注意 mobile-android 同时有 cargo-ndk 三 ABI 交叉编译（已有 `Swatinem/rust-cache`，生成 ci.yml L771），Gradle 缓存与 cargo 缓存互不冲突。
- 风险：缓存键过宽导致旧依赖污染（用 lockfile/构建文件哈希 + `restore-keys` 前缀）；缓存体积受 10GB 配额约束（`ci/jobs/README.md:190` 记录过缓存挤占教训）。回滚：删除该 step 即恢复现状。**本轮按批次政策 deferred，不自行开 PR。**

#### P2-5 `strict=true` 下 main 前进后 PR rebase 全量重跑，无 tree-hash 复用 / 无 merge queue

- 证据：main 保护 `strict=true`（2026-12-19 复核）；`ci.workflow.yml:9-12` 的 `on:` 仅 `pull_request/workflow_dispatch/workflow_call`，**无 `merge_group`**；GitHub Actions 不按 tree hash 复用历史 run 结果，rebase 后新 SHA 触发完整 ci。#606 等 PR 曾因 main 前进出现 `BEHIND` 需 rebase 重跑（android 线实测）。
- 定性：**不是门禁缺陷**（strict 是有意的合并前最新性要求，`docs/ci-triggers.md:237`）。问题在墙钟与 runner 消耗。
- 优化方向（中风险、需 admin + workflow scope，非低风险 PR）：评估 **merge queue（`merge_group`）**——PR 入队后在合并提交上跑一次，配合 `strict` 可减少「rebase 后跑一次 + 合并后再跑」的重复；需在 `ci.workflow.yml` 加 `merge_group:` 触发、分支保护改 merge queue、并验证 `gate` context 在 merge_group run 上的聚合（gate.py 不区分事件，理论可复用，但需实测 `github.event_name=merge_group` 下 select 的 base/head 取值，`select_targets.py` 的 `tier_for` 目前无 `merge_group` 分支，会落到默认 full 三平台，需显式设计）。官方文档见 §7。
- 缓解（不改门禁）：依赖缓存（P2-4、§6 优化 4）让 rebase 重跑更快；批次合并（2026-12-19 政策）减少 main 前进频率与 PR 数量。

#### P2-6 `gate` 的 `needs` 列表与 `required-checks.json` 手工同步，缺自动 parity 测试

- 证据：`gate` job 的 `needs` 手写 22 项（`ci/jobs/audit/job.yml:142-163`）；`required-checks.json` 的 `required` 23 项（含 `gate` 自身）；`gate.py:189` 运行时用 `missing = [name for name in required if name != "gate" and name not in needs]` 兜底（缺了会红），但这是**运行时**检查，不是提交期测试。`ci/jobs/tests/test_ci.py:698-700` 的 `GateTest.needs()` 直接从 required JSON 构造合成 needs，**没有**解析 compose 后 `ci.yml` 里 `gate` job 的 `needs:` 并与 required 比对。
- 风险：未来新增 required job 时若漏加 `gate.needs`，要到 CI 运行时才由 `missing` 报错（且 gate 自身可能因 needs 缺失而拿不到该 job 结果）；反之 gate.needs 多列非 required job 不会被发现。
- 修法（低风险测试增强，属 `ci/jobs/tests` 改动 → PR）：在 `test_ci.py` 增加用例，解析 `ci/jobs/generated/ci.yml` 的 `jobs.gate.needs`，断言 `required - {gate} ⊆ gate.needs` 且 `gate.needs ⊆ 已 compose 的 job 名`；与现有 `test_live_workflow_ifs_only_reference_existing_select_outputs`（`test_ci.py:629`）同层。

### P3

#### P3-1 `tier_for("push")` 分支在 ci.yml 不可达（死代码/测试与 live 漂移）

- 证据：`select_targets.py:38-63` 含 `push → quick + ubuntu` 分支；`ci/jobs/workflows/ci.workflow.yml:9-12` 的 `on:` 无 `push`（仅 PR/dispatch/call）；`test_ci.py:95` `test_main_push_is_quick_but_release_is_full` 覆盖该分支。`docs/ci-triggers.md:291-347`（§4）已记录「push:main 触发补丁待 workflow scope」，当前 ci.yml 不监听 push。
- 影响：低（workflow_call 事件名是 `workflow_call` 而非 `push`，不会误入）；属一致性问题。
- 建议：保留代码（补丁落地时即用），但在 `tier_for` docstring 标注「ci.yml 当前无 push 触发，分支为预留」；或在 push 补丁合入时同步。**不建议删代码**（§4 补丁已存档）。

#### P3-2 多个 job `fetch-depth: 0`，部分仅需 base...head diff

- 证据：select（`build/job.yml:23`）、audit（`audit/job.yml:10`）、coverage（`audit/job.yml:76`）、unwrap（`audit/job.yml:120`）、mobile-android（生成 ci.yml 约 L576）均 `fetch-depth: 0`。select 需 `base...head` 历史；audit 额外 `git fetch origin main:main`（`audit/job.yml:11-15`）；coverage/unwrap 用 `CI_BASE_SHA/CI_HEAD_SHA` 做增量扫描（`audit/job.yml:96-97,128-129`）。
- 建议：对仅需固定 base/head 的 job 评估 `fetch-depth: 1` + 显式 `fetch` base（GitHub checkout 支持 `fetch-depth: 0` 之外的浅克隆），但需逐个验证 `git diff base...head`/`merge-base` 在浅克隆下可用（`lib/gitdiff.py:134-135` 用 `merge-base`，浅克隆可能缺历史）。收益小（checkout 通常 10–30s），风险中（浅克隆导致 diff 失败会 fail-safe 升 full，不致错误绿）。低优先。

#### P3-3 多 job 重复 `rustup toolchain install`/checkout/cargo fetch（不建议合并 job）

- 证据：fmt（`build/job.yml:46-50`）、clippy（L62-66）、test（L112-116）、native（L153-157）、doc（L171-175）、wasm（L188-192）、wasm-browser（L222-226）、pg-migration（L413-417）、pg-integration（`pg-integration/job.yml:56-60`）、audit（`audit/job.yml:19-23`）、coverage（`audit/job.yml:77-81`）、mobile-android 等各自装工具链；checkout 也各自独立。
- 定性：GitHub-hosted runner 每个 job 是独立 VM，**无法跨 job 共享 `target/` 或工具链**；合并 job 会牺牲并行度（`build/job.yml:67-69` 注释明确「冷跑多花的几分钟被并行吸收」）。真正的重复编译由 `Swatinem/rust-cache` 按 job 键缓解（test/native/pg-migration/pg-integration/coverage/mobile-android 等 9 处，生成 ci.yml L112/144/322/426/547/771/830/896/969）。
- 建议：**不合并 Rust 重 job**；可优化的是缓存键复用（见 §6 优化 4）与 audit 拆分（P2-3）。

#### P3-4 `pull_request` 未显式声明 `types`

- 证据：`ci.workflow.yml:9` 为 `pull_request:`（生成 ci.yml L5 `pull_request: null`），使用默认 `opened/synchronize/reopened`。
- 影响：draft PR 在 `opened` 时即跑（#602 等 draft 也跑 CI，符合预期）；draft 转 ready（`ready_for_review`）不额外触发，除非有新 push。若希望「转 ready 必跑一次」可显式加 `types: [opened, synchronize, reopened, ready_for_review]`；收益低，且会增加一次 run，**不建议为省时间而加**。

#### P3-5 concurrency 已有效，`queue` 新语义仅需评估、非缺陷

- 证据：`ci.workflow.yml:17-19`（生成 `.github/workflows/ci.yml:17-19`）`group: ci-${{ github.workflow }}-${{ github.ref }}` + `cancel-in-progress: true`；取消实证 run `50363767781`/`50363147855`（up-ci-if）、`50360904496`（up-dependabot）、`50360033161`（up-web2）、`50359130052`（dependabot 分支）。PR 事件 `github.ref=refs/pull/<n>/merge` 对同一 PR 稳定，连续 push 正确取消旧 run。
- 建议：当前「最新 push 取消旧 run」对 PR/main 都合理，**不建议改 `queue`**（queue 会保留旧 run 排队，可能浪费 runner）。仅在未来出现「希望旧 run 跑完而非取消」的明确诉求时评估 GitHub concurrency `queue` 语义（§7）。

#### P3-6 `docs/ci-triggers.md` §2 表格在 #633 后漂移

- 证据：`docs/ci-triggers.md:133-134` 仍写 mobile-android「无 job 级 if」、mobile-ios「无 job 级 if」；#633 已加 `if`（`mobile-android/job.yml:38`、`mobile-ios/job.yml:32`）。同文件 §1.1 L92-94 与 §2.7 L250-251 也把 `mobile-android` 列为「仍运行」，#633 后 quick/CI-only 下它会 skip。
- 建议：在后续纯文档提交中更新 §2 表与 §1.1/§2.7 的 mobile 行（标注「#633 起 `mobile||full_tier` 门控」），并补 run `50365395382` 实证。本报告为保持「单次新增纯文档」未顺手改既有文件，留待编排决定是否并入批次/直推。

#### P3-7 退役空 fragment `ci/jobs/mobile/job.yml` 仍被 compose

- 证据：`ci/jobs/mobile/job.yml` 内容为 `jobs: {}`（P2-8 退役 Flutter，注释说明旧 `if:false` 与台账已删）；`ci.workflow.yml` fragments 仍含 `mobile`（`ci.workflow.yml:31-43` 列表）。compose 对空 jobs 渲染无作业，无害。
- 建议：低优先清理（从 fragments 移除 `mobile` 并重新生成 + SHA256SUMS），属 CI 改动走 PR；不影响门禁。

---

## 4. 现状数据流与选路语义复核（任务点名项）

### 4.1 `gate.py job_select_flags()` 正则提取的误判/漏判

- 提取逻辑：`gate.py:77-107` 用正则 `needs\.select\.outputs\.(\w+)`（L88）扫 `generated/ci.yml` 每个 job 的 `if`，仅收集含 select 引用的字符串表达式；YAML 解析失败/无 flag 时回退 `_FALLBACK_SELECT_FLAGS`（L47-72）。
- 误判面：正则只提取 **flag 名集合**，不解析 AND/OR 结构；结构语义由 `select_skips_job()` 二次实现（§3 P2-1）。因此「提取」本身不会因 `&&`/`||` 漏 flag（`\w+` 覆盖所有 output 名），但**结构判定**依赖 `select_skips_job` 与 `JOB_FULL_TIER_OR`，残留边角见 P2-1。
- 兜底漂移：`_FALLBACK_SELECT_FLAGS` 是静态表，#633 已补 `mobile-android/mobile-ios`（`gate.py:47` 附近）；`test_ci.py` 的 `GateMappingParityTest`（`docs/ci-triggers.md:62` 提及）做提取/兜底对账。残留风险：新增 job 若只改 fragment 而漏改兜底表，仅在 generated 解析失败时才会用到兜底（正常路径以 generated 为准），故漂移影响有限；建议兜底表由测试从 fragment 自动生成（见 §6 优化 8）。
- `if: false`/退役台账：`load_disabled()`（`gate.py:34-45`）读 `ci/jobs/policy/disabled-jobs.json`（当前 `disabled: []`）；`check_pins` 强制 `if:false` 作业必须登记（`disabled-jobs.json` note）。当前无存活 `if:false` 作业（旧 Flutter 已删，`ci/jobs/mobile/job.yml` 为 `jobs:{}`），机制休眠但健全。
- `select_skips_job` 对 `cancelled`/缺失：**不处理 cancelled**——`select_skips_job` 仅在 `result=="skipped"` 时被调用（`gate.py` main 内 skip 三分类）；`cancelled/abandoned/timed_out/failure` 直接进 `not_green`（`gate.py:190`，`GREEN_RESULTS` 仅 success/skipped）判红。缺失的 required job 由 `missing`（`gate.py:189`）判红。语义 fail-closed，正确。

### 4.2 `select_targets.py` 选路复核

- **`apply_tier()` 的 `full` 无条件升级**：`result["full"]` 为真时 `tier=full` + `FULL_PLATFORMS`（三平台），与行数无关（`select_targets.py:198-201`）。`full` 来源包括 full-matrix trigger 命中（L116-117）与 unclassified path（L126-129，fail-safe 全 target 置真）。合理：未知/全局依赖变更必须全量。
- **PR 默认 coarse full**：`tier_for("pull_request")` 默认 `("full", PR_PLATFORMS=[ubuntu,windows])`（`select_targets.py:31,60`），仅在 `is_small_change` 成立时收窄 quick+ubuntu（L202-204）。这是有意的 fail-safe（`docs/ci-triggers.md:35-42`）。
- **`tier_for(event)` push→quick**：见 P3-1（ci.yml 无 push 触发，预留死分支）；dispatch/call/未知→full 三平台（L63）。
- **`is_small_change()`（<5000 行）与 `full_matrix_triggers` 是否打架**：**不打架**。`is_small_change` 在 `changed_lines>=5000`（L173）或 `result.full`/`workspace_full`（L175）任一成立时返回 False；命中 full trigger 会先把 `result.full=True`（L116-117），故即使只改 1 行也不会走 quick（`test_ci.py:107` `test_full_trigger_upgrades_pr_to_full_tier_even_for_one_line` 固化）。阈值严格 `<5000`（`SMALL_CHANGE_MAX_LINES=5000`，L27；`test_ci.py:146`）。
- **`diff_numstat()` 二进制/失败→None 的 fail-safe**：`ci/jobs/lib/gitdiff.py:138-164`，git 异常（L147-148）、行数不足 3 列（L154-155）、`-` 二进制（L157-159）、非整数（L162-163）均返回 `None`；`select_targets.py:264` 仅在真实 base/head 时调用，`apply_tier(changed_lines=None)` 时 `is_small_change` 不成立 → PR 回落 coarse full（`docs/ci-triggers.md:77-82`）。正确。
- **unmatched path 的 fail-safe**：`classify` 对未被任何 target/ignore 识别的路径设 `full_reason` 并把 6 个 target 全置真（`select_targets.py:126-129`），即「未知路径→全量」，不会漏跑。
- **`trigger_overrides`（根 manifest 可被 override 为 False）**：`classify` 仅当 override 值**显式 `is False`** 才抑制 full trigger（`select_targets.py:116`）；`full_trigger_overrides()`（`ci/jobs/build/workspace_impact.py`）对 `Cargo.toml/Cargo.lock` 做本地成员/path 包增量判定（`only_workspace_members_changed`、`only_local_lock_packages_changed`），文件缺失/不可读/无 base-head 返回 `{}`（fail-safe 保持 full）；`local_workspace` 需 overrides 非空 + workspace 触碰 + 所有 workspace 文件 override=False（`select_targets.py:133-137`），`workspace_full = full_reason is not None or (workspace_touched and not local_workspace)`（L138）。仅「纯本地 workspace 成员/path 包增量」可走 quick，真实 registry 依赖图变化仍 full（`test_ci.py:438,464`）。逻辑稳健。

### 4.3 concurrency 与取消（任务点名 B3）

- 配置：`ci.workflow.yml:17-19`（生成 `.github/workflows/ci.yml:17-19`）per-ref group + `cancel-in-progress: true`。
- 实效：**已实证有效**（§1.2 cancelled run 列表）。PR 事件 `github.ref=refs/pull/<n>/merge` 同 PR 稳定，连续 push 取消旧 run；main push 时 `mobile-apk` 独立 group（`mobile-apk.yml:19`）也取消旧 run。
- 注意点：group 用 `github.workflow`（workflow **名称** `ci`）而非文件名，改名会换 group（无功能问题）；`cancel-in-progress:true` 取消整个 run（含 gate），被取消 run 的 gate 结果为 cancelled，不会污染新 run（新 run 独立）。**无 bug**，`queue` 语义评估见 P3-5。

### 4.4 gate `always()` + skipped 计数 / strict 重跑（任务点名 B4）

- **cancelled 是否污染 gate 结论**：不污染为绿。gate `if: always()`（`audit/job.yml:165`）保证运行；`gate.py:190` 把 cancelled/abandoned 判 `not_green` → exit 1。被 concurrency 取消的旧 run 其 gate 也被取消（run 级取消），不存在「旧 gate 误绿」。`skipped` 只有在 `select_skips_job` 解释为路径跳过或台账退役时才绿（`gate.py:192-201`）。
- **strict=true 导致 rebase 后重复跑巨量 job**：属实但属门禁设计（`strict` 要求分支最新），**不建议放松**。缓解路径：①缓存（P2-4/优化 4）让重跑更快；②merge queue（P2-5）在合并提交上跑一次；③批次合并（2026-12-19 政策）减少 main 前进与 PR 数量；④`workflow_dispatch` 手动 full gate 用于合并后复验（`docs/ci-triggers.md:371-377`）。**不得**通过关 strict、跳测试或 `continue-on-error` 规避。

---

## 5. 重复步骤 / 缓存 / 关键路径汇总（任务点名 C）

### 5.1 重复 setup（跨 job 独立 VM，无法共享，靠缓存与并行）

- Rust 工具链：fmt/clippy/test/native/doc/wasm/wasm-browser/pg-migration/pg-integration/audit/coverage/mobile-android 各自 `rustup toolchain install`（见 P3-3 行号）。
- checkout：多数 job 独立 checkout；select/audit/coverage/unwrap/mobile-android 用 `fetch-depth:0`（P3-2）。
- `cargo fetch`/编译：由 `Swatinem/rust-cache` 按 job 键缓存（9 处，见 P3-3）；README 记录键策略为 OS+toolchain、**故意不含 manifest 哈希**（`ci/jobs/README.md:182-188`），并记录 10GB 配额与「稳定键 + restore-keys」教训（L190-205）。
- Node：`setup-node` 共 5 处，其中 3 处 `cache: npm`（生成 ci.yml L359/L888/L960），另 2 处（L748/L820）未见 cache（优化 7）。
- mobile-android：cargo-ndk 三 ABI 交叉编译 `.so`（`mobile-android/job.yml:118` 附近）每次重编 Rust FFI，已有 rust-cache（生成 ci.yml L771）；**Gradle 依赖无缓存**（P2-4）。
- Python 静态守卫：`ci/jobs/tests`、`scripts/tests`、`check-native-shell.py`、`check_pins.py`、`compose.py --check` 等在 audit job 内串行（`audit/job.yml:53-66`），单次执行秒级，非瓶颈；但 audit 整体 53s 且混入 cargo（P2-3）。

### 5.2 关键路径（#633 合入后，非 mobile 小改动）

- 用户侧预估 #633 合入后非 mobile 小改动墙钟≈8min，**`test (ubuntu)` 443s（run `50359031514`）成新瓶颈**；其后为 pg-integration 400s（quick 仍跑，P2-2）、clippy 208s（quick 仅 changed packages，`build/job.yml:75-91`）。
- full tier（依赖/契约/全局变更，如 #641 run `50364787928`）关键路径为 native(macos) 644s、mobile-android 620s、pg-integration 487s、pg-migration 446s、native(ubuntu) 422s、desktop 395s 的并行最长腿；mobile 门控只影响非 mobile PR，full tier 仍会跑 mobile（`full_tier=true` 打开 OR 门，符合预期）。

### 5.3 触发面

- `pull_request` 默认 types（P3-4）；无 `paths-ignore`（**不建议盲目加**：`gate` 是 required context，若 workflow 因 paths-ignore 整体跳过，`gate` 不产生 success，required check 会卡住；需配套「始终运行的轻量 gate workflow」或 merge queue 设计，属中风险，见优化 6）。
- `fetch-depth` 见 P3-2；`concurrency` 见 §4.3/P3-5。

---

## 6. 优化项（按 ROI 排序：收益 / 方案 / 风险 / 回滚 / 官方依据）

> 原则：**步骤更少、等待更短、代码更少，但不砍门禁、不跳测试、不加 continue-on-error**。标注「低风险可直接 PR」者本轮按批次政策 deferred（§8），报告先落地。

### 优化 1（ROI 最高，**已合入 #633**）：mobile 两 job 路径门控

- 收益：非 mobile PR 关键路径 −9~12min（run 555–604s + 105–135s）；实证 run `50365395382` skip + gate 绿。
- 方案/证据/回滚：见 P1-1；回滚 = revert `ce84299`（恢复无 if 恒跑），但不建议。
- 依据：GitHub Actions `if` 条件与 `needs`（§7 链接）。

### 优化 2（低风险，候选 PR，deferred）：mobile-android Gradle 缓存

- 现状/证据：P2-4（无 Gradle cache，README L231；job 555–644s）。
- 方案：`gradle/actions/setup-gradle@v4`（官方，§7）配置 `cache-read-only`/默认缓存，key 含 `apps/mobile-android/**` 构建文件与 wrapper 哈希；或 `actions/cache` 缓存 `~/.gradle/caches`、`~/.gradle/wrapper`。**仅缓存，不改 `testDebugUnitTest`/`assembleDebug` 断言**。
- 量化收益：估算 −1~3min/次（冷依赖下载+配置），**需在首个 PR run 用 `gh run view` 回填实测**。
- 风险：缓存键过宽污染、10GB 配额（README L190）；缓解：lockfile/构建文件哈希 + `restore-keys` 前缀 + 只读恢复。
- 回滚：删除新增 step/缓存块，恢复无缓存现状（纯 workflow/fragment 改动，revert 即恢复）。
- 依据：gradle/actions setup-gradle（§7，HTTP 200）、actions/cache（§7）。

### 优化 3（中风险，需先度量）：quick 档 pg-integration 分层/去重

- 现状/证据：P2-2（400s；与 pg-migration 重复回放 M010–M024）。
- 方案（不跳迁移、不减断言）：①先度量 `pg_apply_migrations.sh` vs `pg_platform_tests.sh` 耗时；②若迁移回放占比高，quick 的 pg-integration 聚焦 changed-crate 平台仓储测试，全量迁移幂等+断言由 full-only `pg-migration` 承担；③或评估 PG service 数据卷/迁移缓存（跨 job 不共享 service，需谨慎）。
- 收益：quick 关键路径 −2~4min（估算，度量后修正）。
- 风险：迁移是全局契约，quick 少跑迁移可能漏回归；缓解：full tier/`workflow_dispatch` 仍全量，且 pg-integration 保留真实 PG 与「0 测试即失败」断言（`pg-integration/job.yml:65-66`）。
- 回滚：恢复 `pg-integration/job.yml` 原步骤与 `if`（revert）。
- 依据：GitHub Actions services（§7 workflow-syntax）。

### 优化 4（中风险，先看缓存命中）：`test (ubuntu)` 443s 瓶颈

- 现状/证据：run `50359031514` 443s；quick 按 PACKAGES 顺序 `--manifest-path` 循环（`build/job.yml:124-140`）；rust-cache key `ubuntu-test-1.97.1`、`add-rust-environment-hash-key:false`（L117-120）。
- 方案：①先在 run 日志确认 rust-cache 命中/未命中（README L190-205 记录过稳定 key 与配额教训）；②若编译为主，评估 changed-package 测试按 crate 组分片矩阵（`fail-fast:false` 已有，L98）并行，分片需保证包集合完整（用 `select_targets` 的 PACKAGES 分组，不丢包）；③评估 test/native/pg 共享 `restore-keys` 前缀提升跨 job 缓存复用（注意 README L182-205 的 key 稳定性与 10GB 配额，避免缓存抖动）。
- 收益：关键路径 −1~3min（估算）；不跳任何测试。
- 风险：分片漏测/重复、缓存键抖动；缓解：分片集合由单测断言覆盖（`ci/jobs/tests`），缓存改动先 `--check` + 单测。
- 回滚：恢复单 job 顺序循环与原 cache key（revert）。
- 依据：Swatinem/rust-cache（§7，HTTP 200）、GitHub Actions matrix（§7）。

### 优化 5（低风险，候选 PR，deferred）：audit 拆分 Python 快守卫 / cargo 重审计

- 现状/证据：P2-3（audit 53s，ci-only 也装 rustup+cargo）。
- 方案：拆 `audit-python`（`rust||ci`）与 `audit-rust`（仅 `rust`），同步 `gate.needs`（`audit/job.yml:142-163`）、`required-checks.json`、compose 重生成 + `SHA256SUMS`、`python3 -m unittest discover -s ci/jobs/tests`。
- 收益：ci-only PR audit −20~40s（估算），cargo 重审计与 Python 守卫并行。
- 风险：gate 聚合漏接新 job（由 P2-6 parity 测试兜底）；回滚 = 合并回单 audit job（revert）。
- 依据：compose 机制（`ci/jobs/compose.py`）、gate 聚合（`gate.py`）。

### 优化 6（中风险/流程，需 admin + workflow scope）：merge queue 缓解 strict rebase 重跑

- 现状/证据：P2-5（strict=true、无 merge_group）。
- 方案：评估 `merge_group` 触发 + 分支保护 merge queue；`select_targets.tier_for` 增加 `merge_group` 事件设计（当前落默认 full 三平台，需显式定义 quick/full 策略）；验证 gate 在 merge_group run 聚合。
- 收益：减少 main 前进后 PR rebase 全量重跑与合并后重复验证（墙钟/runner 消耗）。
- 风险：merge queue 改变合并流程、需 admin 配置与 workflow scope；`merge_group` run 的 select base/head 语义需实测。**非低风险，不进本轮 PR。**
- 回滚：移除 `merge_group` 触发与 queue 配置，恢复普通 PR 合并。
- 依据：GitHub Managing a merge queue（§7，HTTP 200）。

### 优化 7（低风险，候选 PR，deferred）：补齐 setup-node npm cache 一致性

- 现状：`setup-node` 5 处，L359/L888/L960 有 `cache: npm`，L748/L820 无（生成 ci.yml 行号）。
- 方案：为 L748/L820 两处补 `cache: npm`（确认对应 `package-lock.json` 路径与 `cache-dependency-path`）；不改构建命令。
- 收益：web/desktop job npm install 提速（估算秒级~十几秒）。
- 风险：lockfile 路径不匹配导致 cache 警告；回滚删 `cache` 字段。
- 依据：actions/setup-node caching（§7，HTTP 200）。

### 优化 8（可维护性，低风险测试 PR，deferred）：gate↔required parity 测试 + OR 启发式 AST 化 + 兜底表自动生成

- 现状/证据：P2-6（gate.needs 手工同步无提交期测试）、P2-1（OR 字符串启发式）、§4.1（兜底表漂移）。
- 方案：①解析 generated `ci.yml` 的 `jobs.gate.needs` 与 `required-checks.json` 做包含断言；②`_full_tier_ored_expr` 改 AST/结构化声明并补 `full_tier || (a&&b)` 用例；③`_FALLBACK_SELECT_FLAGS` 由 fragment/generated 派生或加 parity 测试（现有 `GateMappingParityTest` 扩展）。
- 收益：防门禁聚合漂移与未来表达式误分类；不直接减墙钟，但降低 gate 误红/误绿风险。
- 风险：gate 是门禁核心，改动须全量 `ci/jobs/tests` 绿；回滚 revert。
- 依据：`ci/jobs/tests/test_ci.py`、`ci/jobs/build/gate.py`。

### 优化 9（低优先清理）：fetch-depth 收窄、退役空 fragment、pull_request types、concurrency queue 评估

- 见 P3-2/P3-7/P3-4/P3-5。均为低收益或需谨慎评估，**不建议为本轮主目标**；其中 fetch-depth 与空 fragment 清理可并入后续批次 PR，concurrency 不建议改 queue。

### 优化 10（代码量收窄，设计建议，非本轮）：select 分类器单一事实源

- 现状：路径→targets 的正向分类在 `select_targets.classify`（`select_targets.py:97-156`）；workflow `if`→flag 的反向提取在 `gate.job_select_flags`（`gate.py:77-107`）+ 静态兜底（L47）+ OR 集合（L120）。三处对「job 消费哪些 flag / 是否 OR 形态」各持一份事实。
- 建议：以 `paths.json` + `select_targets` 输出为**正向源**，gate 不再正则反解 workflow `if`（或由 compose 在生成时把每个 job 的 select 依赖/形态写入 generated 元数据，gate 只读元数据）；`_FALLBACK_SELECT_FLAGS`/`JOB_FULL_TIER_OR` 由 compose 产物派生。可消除正则漂移与兜底漂移，但**触及门禁核心**，需完整单测与灰度，列为后续重构，不在本轮低风险 PR 范围。
- 风险：gate 判定错误会影响 required context；必须 `ci/jobs/tests` 全绿 + 真实 PR run 验证。

### §6 落地状态回填（2026-12-19 批次 PR）

| 优化项 | 状态 | 落地摘要 |
| --- | --- | --- |
| 优化 1 mobile 路径门控 | 已合入 #633（前序） | 不变 |
| 优化 2 Gradle 缓存 | **本批已落地** | `mobile-android` 接入 `gradle/actions/setup-gradle@v4`（SHA pin 入 `action-pins.json`），仅缓存不改断言 |
| 优化 3 pg 迁移去重/度量 | **本批已落地** | 度量结论：quick `pg-integration` 迁移+断言仅 ~2s，瓶颈是 `pg_platform_tests.sh` 串行（48s warm / 273s 冷），约束内不可再压；改为 `pg-migration` full 档内联 DDL+断言归并调用 `scripts/pg_apply_migrations.sh`（`APPLY_ASSERTS=1`），单一事实源并补齐 M026–M028 与对应断言 |
| 优化 4 test 分片 | **本批已落地** | `test` matrix 加 `shard: [0,1]`；quick 档按 `shard_packages.py` 轮转分片并行，full 档仅 shard 0 跑 workspace 全量、shard 1 显式 no-op；分片并集/交集由单测保证 |
| 优化 5 audit 拆分 | **本批已落地** | 拆为 `audit-python`（`rust\|\|ci`）与 `audit-rust`（`rust`），同步 gate.needs、required-checks.json、`_FALLBACK_SELECT_FLAGS`、compose 生成物与测试 |
| 优化 6 merge queue | **仅设计评估（未启用）** | 新增 `docs/ops/merge-queue-evaluation-2026-12-19.md`；本轮不做任何分支保护写操作、不启用队列 |
| 优化 7 npm cache | **本批已核查并标为有意例外** | 两 mobile job 无 package.json/lockfile、不跑 npm ci，盲加 `cache: npm` 会告警/失败；注释+README+测试锁定为有意例外 |
| 优化 8 gate parity/AST | **本批已落地** | gate↔required 包含断言、gate.needs 可达 required、required job 无 continue-on-error；`gate.py` 手写 `if:` 词法+递归下降 AST，解析失败且 observed skip 时 fail-closed |
| 优化 9 清理 | **本批已落地** | `contract`/`release` 去 `fetch-depth: 0`（其余 job 需历史保留）；删除空 `ci/jobs/mobile/job.yml` 并摘除 fragment；`mobile-apk.yml` push 加 paths 过滤；`pull_request.types` 显式化；concurrency 未改 queue |
| 优化 10 分类器单一事实源 | 仍为后续设计建议（非本轮） | 不变 |
| #639 A1–A4 | **本批已落地** | `schedule` 每日 18:17 UTC 巡检；`paths.json` 清理（security/tests-security/schema-proposals/ui/src-tauri 进 full trigger，archive 移除）；反向依赖闭包（失败 fail-safe 升级 full）；`changed_files` 去掉 `--diff-filter=ACMR` |

---

## 7. 官方文档依据（2026-12-19 用 curl -L 核验 HTTP 200）

- GitHub Actions workflow 语法（`concurrency`、`if`、`needs`、`services`、`matrix`、`pull_request.types`）：<https://docs.github.com/en/actions/reference/workflow-syntax-for-github-actions#concurrency>（200）
- GitHub merge queue（`merge_group`）：<https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue>（200）
- 触发 workflow（`paths-ignore`/`branches`/事件）：<https://docs.github.com/en/actions/writing-workflows/choosing-when-your-workflow-runs/triggering-a-workflow>（200）
- Swatinem/rust-cache（key/restore-keys/环境哈希）：<https://github.com/Swatinem/rust-cache>（200）
- gradle/actions setup-gradle（Gradle 依赖缓存）：<https://github.com/gradle/actions/blob/main/docs/setup-gradle.md>（200）
- actions/setup-node（`cache: npm`）：<https://github.com/actions/setup-node>（200）
- 备注：`actions/cache` 官方文档 <https://github.com/actions/cache>（缓存动作通用机制，未在本轮单独 curl，引用时可复核）；GitHub Actions `concurrency` 的 `queue` 新语义以 workflow-syntax 页 concurrency 小节为准（P3-5）。

---

## 8. 可选低风险 CI PR（D 阶段）处置：本轮 deferred

- 任务原允许「另可选做低风险 CI 优化 PR（一主题一 PR、正常 gate、改 `.github/**` 用新 token、compose 重生成 + SHA256SUMS + `ci/jobs/tests`）」。
- 依据 2026-12-19「大批量、少次数」批次政策（`docs/pr-batching-policy.md`，main `a81b3c5`）：**各线在 up-* worktree 本地 commit 累计，不 push、不开 PR，由编排统一收口**。故本轮**不创建**任何 CI PR；候选主题按 ROI 为：优化 2（mobile Gradle 缓存）、优化 5（audit 拆分）、优化 7（npm cache 补齐）、优化 8（gate parity 测试）。
- 若后续收口开 PR，必须：①从最新 `origin/main` 切干净分支；②`python3 ci/jobs/compose.py --output-dir ci/jobs/generated` 重生成并同步 `.github/workflows/ci.yml` 与 `SHA256SUMS`；③`python3 ci/jobs/compose.py --check --check-live`；④`python3 -m unittest discover -s ci/jobs/tests`；⑤PR 正文附 §7 官方 docs 链接；⑥**不 merge**，不碰 #631/#633/#640/#641/#597 分支与 worktree。

---

## 9. 交付与回滚点

- 本报告为**纯文档新增**：`docs/ops/ci-optimization-design-2026-12-19.md`（仅 `docs/**`，无脚本/配置/CI/契约改动）。
- 工作分支：`up-ci-opt`（worktree `/home/user/Doubao/chats/38455306599034882/wt/up-ci-opt-upgrade-2026-12-19`），基线 `a81b3c5`（= 最新 `origin/main`，已 ff）。
- 提交策略（按最新批次广播）：**本地 commit 累计，未 push**。按 `docs/direct-docs-merge.md` 规则④，纯文档本可 `git push origin HEAD:main` 直推（不开 PR/不走 CI）；但 2026-12-19 最新广播要求「本线不 push、由编排统一收口」，故**暂存本地**，请编排裁定：(a) 按规则④直推 main；或 (b) 并入批次分支统一 push。
- 回滚点：本报告为新增文件，未改任何既有文件；若需撤销，删除该文件与本地 commit 即可，对 CI/门禁零影响。

---

## 10. 阻塞 / 未完成 / 待拍板

1. **未做可选 PR（D 阶段）**：按批次政策 deferred（§8），非阻塞。
2. **未做真实 runner 缓存命中率/耗时度量**：云主机禁构建，优化 2/3/4 的收益为估算，需在首个相关 PR run 用 `gh run view <id>` 回填实测；报告已标注。
3. **merge queue（优化 6）**：需 admin 配置 + workflow scope + `tier_for("merge_group")` 设计，属中风险流程改造，待 owner 拍板。
4. **`docs/ci-triggers.md` 漂移（P3-6）**：#633 后 §2 表/§1.1/§2.7 的 mobile 描述需更新；本报告未顺手改既有文件，待编排决定直推或并入批次。
5. **#640/#641 仍 OPEN 且基于 pre-#633 workflow**：其 run 时长仅作 full tier 分布参考；依赖 PR rebase 到含 #633 的 main 后，mobile 门控行为以新 run 为准（本审计未触碰其分支/worktree）。
6. **审计范围限制**：未逐行读 `ci/jobs/*/job.yml` 的全部步骤（desktop/e2e/performance/release/contract/desktop-release 等以 grep + 关键 job 精读为主），这些 job 的内部重复步骤未做逐项耗时归因；如需可在后续批次补充。

---

## 附录 A：复核命令（只读，可复现）

```bash
# 基线 run 各 job 时长（秒）
for rid in 50361273305 50359031514 50359119244 50365395382 50363827882 50364285184 50364787928; do
  echo "== $rid =="
  gh api "repos/bear20252026/wxlike/actions/runs/$rid" --jq '"\(.name) \(.head_branch) \(.conclusion)"'
  gh api "repos/bear20252026/wxlike/actions/runs/$rid/jobs?per_page=100" \
    --jq '.jobs[]|select(.started_at!=null and .completed_at!=null)|"\((.completed_at|fromdateiso8601)-(.started_at|fromdateiso8601))s\t\(.conclusion // .status)\t\(.name)"' \
    | sort -rn | head -14
done

# main 保护（只读）
gh api repos/bear20252026/wxlike/branches/main/protection \
  --jq '{strict:.required_status_checks.strict,contexts:.required_status_checks.contexts,enforce_admins:.enforce_admins.enabled,linear:.required_linear_history.enabled}'

# concurrency 取消实证
gh api "repos/bear20252026/wxlike/actions/runs?per_page=100" \
  --jq '.workflow_runs[]|select(.conclusion=="cancelled")|"\(.id) \(.head_branch) \(.created_at) \(.name)"' | head

# 静态自检（纯 Python，允许）
python3 ci/jobs/compose.py --check --check-live
python3 -m unittest discover -s ci/jobs/tests
```

> 注：`compose.py --check`/`unittest` 为纯静态校验，本审计在云主机未执行（仅只读审计）；收口开 PR 前应在 worktree 实际运行并贴结果。
