# ADR-008 · CI 分层与触发模型（含 workflow scope 的现实处置）

- **状态**：Accepted（Phase 1 设计，未实施）
- **日期**：2026-12-11
- **相关**：`05`、`10 S7`、`11 B1/B8`、`06 RC-8`

> **2026-12-14 修订（分支 `ci/security-daily-schedule`，PR 目标 `build/prefill-server`）**：下文「workflow 触发……没有 schedule」是 2026-12-11 基线实测。`security.yml` 现已新增每日 `schedule: - cron: "0 18 * * *"`（UTC 18:00 = 北京时间次日 02:00，避开发版窗口）；`online` 作业在 `workflow_dispatch` 与 `schedule` 下执行，`release-review` 仍仅在显式 `workflow_dispatch && inputs.release_review == true` 时运行，`workflow_dispatch`/`workflow_call` 两处 `release_review` 均显式默认 `false`。`ci.yml`/`audit.yml`/`release.yml` 仍无 schedule，本 ADR 第 1 条触发模型对它们依然成立。注意 GitHub 只从默认分支注册 schedule：`security.yml` 合入 `build/prefill-server` 后，还需随集成分支进入默认分支 `main` 才会真正触发。

## 背景（本轮实测，非转述）

主控复核 `ci/jobs/generated/ci.yml`：

- `gate.needs` 共 **23** 项；工作流共 **27** 个 job；**`mobile-android`、`mobile-ios`、`ingest-image` 存在但不在 `gate.needs`** → 它们失败 gate 也不会红（Android 端实际上**零门禁**）。
- workflow 触发只有 `pull_request` / `workflow_dispatch` / `workflow_call`——**没有 push、没有 tag、没有 schedule**。所谓"main full gate"实际是手动 dispatch。
- `android`/`ios`/`flutter` 三个 job 是 `if: false` 且已在 `disabled-jobs.json` 退役台账里（这是设计正确的部分）。

域审计补充（`05`）：

- PR run `48586128415` 的 19 skipped 全部可解释（3 退役 + 16 路径选路），但**连 `audit` 都跳过**，218 个 CI-of-CI 测试、版本测试、quality-gate 都没跑（`C-10`）。
- `win-sign.ps1` / `mac-sign-notarize.sh` 零 workflow 引用；无证书时**静默产出未签名包并标成功**（`C-05/C-06`）。
- 版本六源只有 5 个有检查，漏 `ui/src-tauri/Cargo.toml:3`、`Cargo.lock:9121`（`C-09`）。
- 镜像扫描 `exit-code: '0'` + `--fail-on none`（`C-11`）= 假门禁。
- 容量取消：`48591986318` attempt1 `native(macos)` 取消 → gate 红 → attempt2 绿；`macos-installer 48591994808` 连续 2 次取消后 attempt3 绿。**但 `48533244623` attempt1 经 API 复核实为 success**，此前"被取消"的说法不成立（本轮纠正）。

## 决策

1. **gate 必须覆盖"能发布的东西"**：客户端构建（Android `assembleDebug` + 单测 + lint）进 gate；`ingest-image` 要么进 gate 要么删除。
2. **触发模型**：main push 跑 full tier；tag 跑 release；nightly 跑 heavy（性能/矩阵全量）。PR tier 只跑受影响域 + 必检集，但**不允许把 `audit`/`ci` 自测跳掉**（它们是防假门禁的元测试）。
3. **取消分类**：`capacity_cancelled` 与 `real_failure` 分开；前者自动重试一次并告警，后者红。禁止把"人工 rerun"当规程。
4. **签名显式化**：无证书 → 产物名 `-unsigned` + `SIGNING.txt` 标注 + 证据文件写明；有证书 → `signtool verify` / `spctl -a -vv` 输出进证据。
5. **版本单一源**：`version.json` → 生成六处；CI 校验生成物未被手改。
6. **workflow scope 的现实处置**：`.github/workflows/*.yml` 由 `compose.py` 从 `ci/jobs/**` 生成，推送需要 `workflow` scope（当前 token 没有）。因此：
   - 改动先落 `ci/jobs/**` 片段 + `generated/`，本地 `compose.py --check-live` 通过（片段与生成物一致）；
   - `.github/workflows/*.yml` 的 diff 作为 patch 交付用户手动推送；
   - **不允许**为了绕开而把 workflow 逻辑搬进 `scripts/`（会制造新双真值）。

## 后果

**正面**：一次全绿的真实含义可被写清（覆盖什么、跳过什么、为什么）；Android 不再零门禁；签名不再假成功。

**负面/成本**：gate 变重（客户端构建 10+ 分钟），PR 反馈变慢 → 用路径选路缓解，但元测试不得跳。

**风险**：加进 gate 的 job 越多，runner 容量取消的概率越高（B8）。所以"进 gate"与"matrix 瘦身"必须同一个 PR 做，不能只加不减。

## 验收

1. `docs/architecture/ci-coverage.md` 自动生成：job × 触发 × 是否进 gate × skip 理由。
2. 故意让 Android 单测失败 → gate 红（现状：不会红）。
3. 无证书构建 → 产物名与证据都含 `unsigned`。
4. 取消被正确分类（有测试或至少有人工核对记录）。
