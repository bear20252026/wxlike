# M-32：发布评审新鲜度必须是阻断项

审计基线：`60895e18`（`AUDIT-60895e18.md:640-644`）

## 问题

`sourceaudit release check` 的 `_check_freshness()` 只发 warning。结果是：

- 证据包里的 `release.commit` 无法在本仓库历史里解析，仍然 `PASS`；
- 评审日期超过 30 天，仍然 `PASS`；
- 发布门禁报告 13 pass / 2 warnings / 0 fail，`verdict=PASS`。

这等于允许一份“不知道评审的是哪版代码、也不知道多久以前评的”证据包放行。
发布评审的价值是绑定被评审的提交，不是收集一份永远正确的文档。

## 修复

`tools/source-audit/sourceaudit/release.py` 的 freshness 检查全部改为 `Severity.HIGH` 阻断：

| 代码 | 条件 |
|---|---|
| `REL-NO-COMMIT` | 证据包没有 `release.commit` |
| `REL-COMMIT-UNKNOWN` | `release.commit` 不在当前仓库 `git rev-list --all` 里 |
| `REL-STALE-COMMIT` | 该提交落后当前 HEAD 超过 `MAX_COMMIT_DISTANCE = 50` |
| `REL-REVIEW-DATE` | `reviewed_at` 不是 ISO 日期 |
| `REL-STALE-DATE` | 评审日期距今天超过 `MAX_REVIEW_AGE_DAYS = 30` |

`REL-FRESHNESS-NO-GIT` 仍为 warning：脱离 git 的工作副本无法计算提交距离。
真实发布从 CI 的 git checkout 执行，不能把本地无 `.git` 当作放行路径；该分支
只服务于离线/夹具检查，且不会伪造 commit 或日期。

“评审通过”不再能覆盖“评审对象已过期”：freshness 失败后，即使所有 required
项都是 pass，`verdict` 仍是 `BLOCK`，进程退出码为 3。

## 测试

`tools/source-audit/tests/test_release.py` 新增/改写 5 个用例：

- `test_stale_commit_distance_blocks`
- `test_old_review_date_blocks`
- `test_missing_commit_blocks`
- `test_unknown_commit_blocks`
- `test_stale_freshness_blocks`

运行：

```bash
cd /home/user/wxlike
PYTHONPATH=tools/source-audit python3 -m unittest tools.source-audit.tests.test_release
# 26 tests OK
```

## 当前实际结论

修复前：`release check --root . --json` → `rc=0`、`ok=true`、`verdict=PASS`，
`REL-COMMIT-UNKNOWN` 只是 warning。

修复后：同一命令 → `rc=3`、`ok=false`、`verdict=BLOCK`，
`counts.fail=1`、`pass=13`、`warn=1`。

原因是当前证据包 `security/release-reviews/evidence/latest.json` 仍指向
`19af8937052b04e5c59e0f525a83e72b50faa7cc`，该提交在当前仓库历史中无法解析；
评审日期为 `2026-11-05`。这不是工具误报，而是证据包本身已经不能证明当前
`main` 被评审过。

因此本批**不伪造新的 commit/日期**。正确的后续动作是：在当前 `main` 上重新
执行发布评审，生成新的证据包（包含新 commit、新的 `reviewed_at`、各门禁结论），
再由 `release check` 判定。`release-review` 的红色状态在新证据产生前应保持。

## 验收

- `release check` 对缺 commit、未知 commit、落后超过 50 个提交、无日期、
  超过 30 天的证据包均返回 `verdict=BLOCK` 且 `rc=3`。
- 新鲜度失败不会被其它 pass 项抵消。
- 现有 26 个 release 用例全绿。
- 当前真实证据包被明确判为 `BLOCK`，而不是继续 `PASS`。
