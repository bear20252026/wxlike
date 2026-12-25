# C-11：Trivy 镜像扫描是假门禁 —— 待应用的补丁

> **历史补丁说明（2026-12-25）**：文中引用的旧 `docs/architecture/11-external-blockers.md` 已从现行树移除；当前外部阻塞/计划口径见 [`../../architecture/current-state.md`](../../architecture/current-state.md) 与 [`../../architecture/roadmap.md`](../../architecture/roadmap.md)。

## 问题

`ci.yml` 的 `C9 image vulnerability scan` 步骤形同虚设，两道开关都关着：

- `aquasecurity/trivy-action` 的 `exit-code: '0'`：扫出 CRITICAL/HIGH 也不让 job 失败；
- `ci/jobs/server/summarize_image_scan.py ... --fail-on none`：汇总脚本同样不拦。

结果：镜像里出现任何已知漏洞，CI 依旧全绿。审计把它记为 C-11（IR 里属"门禁防静态不防行为"RC-8 的实例）。

## 为什么以补丁形式交付，而不是直接改仓库

改动必须同时落在三个文件上，其中一个是 GitHub 把守的 workflow 文件：

| 文件 | 角色 |
|---|---|
| `ci/jobs/server/job.yml` | 片段源（fragment），`ci/jobs/compose.py` 的唯一输入 |
| `ci/jobs/generated/ci.yml` | 片段渲染产物，与 live 逐字一致 |
| `.github/workflows/ci.yml` | 真正生效的 workflow（**GitHub 限制**） |

而 `gate` job 的 `audit` 环节跑 `python3 ci/jobs/compose.py --check-live`，要求 `.github/workflows/*.yml` 与 `ci/jobs/generated/*.yml` **逐字一致**。当前推送凭据是 OAuth App，**没有 `workflow` scope**，推送任何 `.github/workflows/**` 都会被服务端拒绝：

```
! [remote rejected] ... (refusing to allow an OAuth App to create or update workflow
  `.github/workflows/ci.yml` without `workflow` scope)
```

（本轮实测复现，非推测。）

因此只改片段会让 `--check-live` 变红，只改 workflow 又推不上去。**唯一诚实的做法是把三处改动整体作为补丁交付**，由具备 `workflow` scope 的人或机器人一次应用。

## 应用方式

在仓库根目录：

```bash
git apply --check docs/patches/C-11-trivy-real-gate/fix.patch   # 先干跑
git apply docs/patches/C-11-trivy-real-gate/fix.patch
python3 ci/jobs/compose.py --check-live                          # 必须通过
```

随后正常开 PR。`gate` 的 `audit` 步骤会验证 live 与 generated 仍然逐字一致。

## 补丁内容（4 行语义改动，3 个文件）

```diff
-        exit-code: '0'
+        exit-code: '1'
-      run: python ci/jobs/server/summarize_image_scan.py trivy-server-image.json --fail-on none
+      run: python ci/jobs/server/summarize_image_scan.py trivy-server-image.json --fail-on critical-high
```

`ci/jobs/generated/SHA256SUMS` 随渲染产物同步更新（`compose.py` 的副产物）。

## 上线前必须先做的一件事

`--fail-on critical-high` 是**真门禁**：一旦打开，镜像里现存未被接受的 CRITICAL/HIGH 会立刻让 `image` job 变红。合并前先用当前 main 跑一次 `image` job，把扫出的条目逐条判为"修"或"登记例外"（`ci/jobs/policy/known-gaps.json` 走既有机制），再打开开关。**不允许**用放宽 `severity`、加 `ignore-unfixed: true` 或改回 `--fail-on none` 来让它变绿——那正是 C-11 本身。

## 状态

- 补丁已生成并干跑校验，**未应用**（受 `workflow` scope 外部阻塞）。
- 归入外部阻塞清单：与 `docs/architecture/11-external-blockers.md` 同类，需一次性人工/机器人代为推送。
