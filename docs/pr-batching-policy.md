# 批次合并政策：「大批量、少次数」（绝不让 Actions 反复跑）

> 生效：2026-12-19（用户指示，长期有效）｜取代 2026-12-18 的「小改动累计（≥100 行）」约定（旧规则的 100 行门槛不再作数）
> 目的：大量改动**累计提交、成批合并**，把「N 个 PR × 每 PR 一套 CI」压成「**1 个批次 = 1 次 push = 1 个 PR = 1 次 CI = 1 次 squash**」，不让 Actions 反复空转。

## 一、规则（长期有效）

1. **默认按「批次」而不是按「任务」开 PR**
   多条线（android / rust / web / core / gov …）的改动、多个小主题，**累计进同一个批次分支**（如 `batch/2026-12-19`）；**整批就绪才 push 一次、开 1 个 PR、跑 1 次 CI、squash 合 1 次**。不再「完成一条线就开一个 PR」。
2. **累计期间不 push**
   worktree 本地 commit 累计即可。**draft PR 的 push 同样会触发 `pull_request` 事件跑 CI**——不要提前开 draft PR 反复推；只在整批 ready 时推一次。
3. **依赖升级钉死为 1 个打包 PR**
   全部 ecosystem（cargo 根 workspace + `ui/src-tauri` + npm 三包 + gradle + action pins）合成**一个**打包 PR，一次性验证。dependabot 已设为 `open-pull-requests-limit: 0`（`.github/dependabot.yml`，不再自动开 PR，安全告警不受影响）；由人工/编排按批次收编。2026-12-19 的 #631（rust）+ #640（npm）+ #641（gradle+action pins）即按此合并为 `up-deps-all` 一个 PR，旧 3 个 PR 关闭并标注 superseded。
4. **纯文档不进批次、不触发 CI**
   按 [`direct-docs-merge.md`](direct-docs-merge.md)：`docs/**`、`**/*.md`、`design/**` 等纯文档直接 `git push origin HEAD:main`，不开 PR、不走 CI。混入任何代码/配置/脚本/测试/契约/CI 文件才走批次 PR。
5. **例外**
   紧急阻塞修复、用户点名立即合入的改动可以单独走 PR（仍须 `gate` 绿）。
   **批次过大（如 > 5000 行会进 full tier）也仍按批次**——full tier 跑一次远好过 N 个小 PR 跑 N 次。
6. **不降验证**
   批次 PR 仍须 `gate` 全绿才 squash 合并；不为了凑批硬塞无关改动（同一时间窗口内可一起验证的改动就算同批）。不跳测试、不加 `continue-on-error`、不改阈值、不放松门禁。
7. **批次节奏**
   一个批次最多攒 1 天，或攒到 3–5 个可交付改动就收口合并；别为了等而等太久。

## 二、执行方式（编排侧）

- 5 条线各自在自己的 `up-*` worktree 里**本地 commit 累计**，不 push、不开 PR。
- 批次收口时由编排（Organizer）把各线分支合进一个批次分支（`batch/<YYYY-MM-DD>` 或专门主题分支），解决冲突（CI 产物类冲突一律 `python3 ci/jobs/compose.py --output-dir ci/jobs/generated` 重新生成 + 同步 `.github/workflows/`，勿手改合成文件），在批次分支上跑纯 Python 守卫（`compose.py --check --check-live`、`check_pins.py`、`ci/jobs/tests`；云主机不编译），然后**用带 workflow scope 的 token 推一次**（改 `.github/**` 必需）→ 开 1 个 PR → 等一次 `gate` → squash 合并。
- 合完通知各线 `git fetch origin main && git rebase origin/main`，继续攒下一批。
- 同一批次 PR 一旦推送，就等这次 CI 结论；除 CI 失败需修错外**不要中途反复 push**（`concurrency.cancel-in-progress` 会取消旧 run，反复推只会浪费排队与 runner）。

## 三、GitHub 写入权限与质量关卡前移（2026-12-19 用户确认，长期有效）

1. **子代理零 GitHub 写入**：派出的所有子代理**不得直接向 GitHub 提交任何东西**——禁止 `git push`、`gh pr create/edit/comment`、`gh issue comment/close` 以及任何写 GitHub 的 API。子代理只在各自 worktree 本地 commit，回报「分支 + commit + 改动摘要 + 验证证据」。
2. **编排统一收口**：所有 GitHub 写操作（push、开 PR、评论、合并、取消 run）由编排（Organizer）一人执行；依赖打包 PR（`up-deps-all`）的整批推送同样由编排做。今后每份子代理任务书都必须写明第 1 条。
3. **质量关卡前移到 push 之前**：子代理交回本地分支后，先由编排审阅——逐条对照需求、约束违规、冲突、静态守卫；有问题**退回同一子代理在原 worktree 返工**（继续本地 commit，不 push），复核通过才合进批次分支。
4. **整批就绪才 push**：只在整批 ready、编排审阅通过后一次性 push → 开 1 个 PR → 等 CI；**不要先推上去靠 CI 找问题**，除非 CI 红了修错。

## 四、历史记录

- 2026-12-18：初版「小改动累计合并约定」（<100 行不单独开 PR）。
- 2026-12-19：用户新政策「大批量、少次数」，本文件改写为批次合并政策；同日 #633 合入后，依赖打包 #631/#640/#641 合并为一个 `up-deps-all` PR，以 1 次 full-tier CI 顶 3 次。
- 2026-12-19 补充：子代理禁止任何 GitHub 写入，质量关卡前移到 push 之前（编排审阅 → 退回返工 → 复核 → 批次一次性 push）。