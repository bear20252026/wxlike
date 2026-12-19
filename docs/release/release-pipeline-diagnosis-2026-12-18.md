# 发布链路诊断手册（release.yml run=0 / 环境 / secrets / provenance / advisories）

- 仓库：`bear20252026/wxlike`，基准 `origin/main` = `230a187`
- 诊断日期：2026-12-18（`gh` 只读查询 + 本地只读复现；**未执行任何写操作、未改仓库设置、未改门禁基线**）
- 结论速览：任务书猜测的若干 workflow 代码缺陷（release job 缺 `id-token`、缺 `attest-build-provenance`、environment 名不一致）在 `230a187` **不成立**；真实阻塞集中在 ① admin 侧环境与签名 secrets 未配置，② 跨域 `tools/source-audit` + `third_party/reviews` 清单漂移。本线（audit-gov）域内**没有需要为改而改的 workflow 代码**，故本次不提交 `ci(release)` 改动；跨域项明确标注"需域主执行"。

> **状态更新（2026-12-19）**：
> - **R2 已处理**：`production-release` 环境已由 admin 创建，部署分支策略设为仅允许 `main`（`deployment_branch_policy.custom_branch_policies=true`，policy: `main`/branch）。
> - **R3 已处理（2026-12-19）**：使用 `tauri-cli 2.13.1` 的 `tauri signer generate` 生成桌面 updater 签名密钥对，三个 secrets 已写入 `production-release` 环境（environment 级）：`TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` / `TAURI_UPDATER_PUBKEY`（`gh secret list --env production-release` 已确认）。私钥与口令已有离线/云端备份（由 owner 保管），未写入仓库。密钥值本身不在本文件记录。
> - R1 首次 `workflow_dispatch` dry-run（`publish=false`）现在可以执行（由 admin 发起）。

---

## 0. 摘要表

| 编号 | 现象（实测） | 根因 | 处置 | 授权方 |
| --- | --- | --- | --- | --- |
| R1 | `gh run list --workflow=release.yml` 返回 **0 条** | `release.yml` 只有 `workflow_dispatch` 触发，从未被手动派发；不是代码缺陷 | 由 admin/maintainer 手动 `gh workflow run release.yml --ref main`（先 `publish=false` dry-run） | repo admin / 有 workflow 写权限者 |
| R2 | `GET /environments/production-release` → **404**；`GET /environments` 仅 `copilot` | 环境从未被引用运行，未自动创建；首次引用运行时 GitHub 会自动建空环境（无保护规则/secrets） | admin 显式创建环境并配 required reviewers / 部署分支；或接受首次运行自动建空环境后再补配置 | repo admin |
| R3 | `gh secret list` 仅 4 个 `ANDROID_*`，**无任何 `TAURI_*`** | Tauri 签名密钥从未配置；`desktop-release` job 的 "require the updater signing key" 步骤会 fail-fast | admin 写入 `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` / `TAURI_UPDATER_PUBKEY`（repo 级或 `production-release` 环境级） | repo admin / secrets 管理员 |
| R4 | 本地 `python -m sourceaudit provenance check --root .` **RC=3，fail=9 CRITICAL**（7 SHA 不匹配 + 2 登记文件缺失） | `third_party/reviews/registry.json` 与当前 vendored 片段漂移（sha256 过期 / 片段已删但登记仍在）。**不是** GitHub artifact attestation 缺失 | 刷新/重 vendor `third_party/reviews/registry.json`（跨域，`third_party/**` 不属 audit-gov） | core/rust/audit-core 域主 + CI |
| R5 | `advisories check --offline` **RC=4**；schedule 的 `security (online advisories)` 也 RC=4（run 50164529324，job 154696069618） | sourceaudit 锁清单覆盖校验失败：登记锁 `apps/mobile/pubspec.lock` 缺失（`advisories.py:136` 硬编码旧路径），未登记产品锁 `archive/flutter-mobile/pubspec.lock` | 修 `tools/source-audit/sourceaudit/{advisories,inventory}.py` 的移动锁路径/登记（跨域 `tools/**`）；**不得**用 `continue-on-error` 弱化门禁 | audit-core / 工具域主 |
| R6 | "cargo audit 离线 RC=4" 表述 | **RC=4 不是 `cargo audit` 的退出码**；cargo audit 退出码为 0 无公告 / 1 有漏洞 / 2 错误。本仓 RC=4 来自自研 sourceaudit | 见 R5；cargo audit 在线跑（`audit.yml`/`ci.yml`），离线需预取 advisory-db（见 §6） | 工具/CI 域主 |
| R7 | release workflow 代码复核 | `release` job **已有** `id-token: write`+`attestations: write` 与 `actions/attest-build-provenance`（仅 `publish=true`）；两个 job 的 `environment` 名均为 `production-release`（一致） | 无需为"缺权限/缺步骤/环境名不一致"改代码；桌面安装包产物的 attestation 缺口为建议项（§7） | 发版域主评估 |

---

## 1. R1：`release.yml` 历史 run=0

### 证据

```bash
gh run list --workflow=release.yml --limit 20
# （空输出，0 条）
gh run list --workflow=release.yml --json databaseId --jq 'length'   # => 0
```

`.github/workflows/release.yml` 的 `on:` 只有 `workflow_dispatch`（带 `version`、`publish` 两个输入，`publish` 默认 `false`），没有 `push`/`schedule`/`release` 触发。因此在无人手动派发时不会产生 run。

### 根因

触发方式为"手动发版"，且尚未执行过首次派发；**不是 workflow 语法错误或被禁用**（`gh workflow list` 中 `release` 为 active）。

### 修复步骤（需授权，本线不代执行）

1. 先以 dry-run（`publish=false`，只构建/签名/校验，不发 GitHub Release、不推镜像）跑通：

   ```bash
   gh workflow run release.yml --ref main \
     -f version=0.6.0 -f publish=false
   gh run list --workflow=release.yml --limit 5
   ```

2. dry-run 全绿且签名/产物校验通过后，再 `publish=true` 正式发版。
3. 是否增加 `push: tags: ['v*']` 自动触发属于**发版流程决策**，需 owner 拍板；本线不擅自加触发器（避免改变发版行为）。

### 授权

repo admin / 有 `workflow` 写权限的 maintainer。

---

## 2. R2：`production-release` environment 404

### 证据

```bash
gh api repos/bear20252026/wxlike/environments --jq '.environments[].name'
# => copilot
gh api -i repos/bear20252026/wxlike/environments/production-release
# HTTP/2.0 404 Not Found
```

`release.yml` 中 `desktop-release`（约 line 42）与 `release`（约 line 158）两个 job 都写了 `environment: production-release`，名称**一致**，不存在"环境名不一致"问题。

### 根因

该环境从未被一次成功/触发的 release run 引用，故未创建。GitHub 官方文档明确：**"Running a workflow that references an environment that does not exist will create an environment with the referenced name … the newly created environment will not have any protection rules or secrets configured."**（首次运行会自动建空环境，但无保护规则、无 secrets；只有 admin 能配置环境。）

### 修复步骤（admin）

1. （推荐）显式创建并配置：Settings → Environments → New environment → `production-release`；按需设置 Required reviewers、Deployment branches（如仅 `main`/`v*` tag）、Wait timer。
2. 在该环境下添加环境级 secrets（见 R3）；环境 secrets 仅在保护规则通过后对 job 可见。
3. 或接受首次 `workflow_dispatch` 自动创建空环境，随后立即补保护规则与 secrets（注意：自动创建的环境默认无审批，首次运行即可能访问不到 secret 而在签名步骤失败——属预期 fail-fast）。

### 授权

repo admin（环境与环境保护规则仅 admin 可配置）。

依据：**Managing environments for deployment** — <https://docs.github.com/en/actions/deployment/targeting-different-environments/using-environments-for-deployment>（访问日期 2026-12-18）。

---

## 3. R3：缺 `TAURI_*` 签名 secrets

### 证据

```bash
gh secret list
# ANDROID_KEYSTORE_BASE64  2026-12-15
# ANDROID_KEY_ALIAS        2026-12-15
# ANDROID_KEY_PASSWORD     2026-12-15
# ANDROID_STORE_PASSWORD   2026-12-15
```

仅有 4 个 Android 签名 secret；**没有** `TAURI_SIGNING_PRIVATE_KEY`、`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`、`TAURI_UPDATER_PUBKEY`。

`release.yml` 的 `desktop-release` job 第一步 "require the updater signing key" 会检查这三个变量，任一为空即 `::error::… is not configured in production-release` 并 `exit 1`（fail-fast，避免产出未签名安装包）。

### 修复步骤（admin / secrets 管理员）

```bash
# 仓库级（对所有环境可见），或用 -e production-release 设为环境级：
gh secret set TAURI_SIGNING_PRIVATE_KEY        < /path/to/tauri-signing-key.key
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD
gh secret set TAURI_UPDATER_PUBKEY             < /path/to/tauri-updater-pubkey.txt
# 环境级示例：gh secret set TAURI_SIGNING_PRIVATE_KEY -e production-release
```

- 私钥/密码属于敏感凭据，通过安全渠道分发，不要写入仓库或文档。
- 若 `production-release` 配了 Required reviewers，环境 secret 要等审批通过后才对 job 可见（见 R2 依据）。
- 配置后先用 `publish=false` dry-run 验证三平台签名与 updater 公钥校验。

### 授权

repo admin / 有 secrets 写权限者；密钥本身由发版负责人提供。

依据：**Using secrets in GitHub Actions** — <https://docs.github.com/en/actions/security-for-github-actions/security-guides/using-secrets-in-github-actions>（访问日期 2026-12-18）。

---

## 4. R4：provenance 9 条 CRITICAL 的真实成因（不是 attest 权限问题）

### 4.1 复现与证据

```bash
export PYTHONPATH=tools/source-audit
python3 -m sourceaudit provenance check --root . ; echo RC=$?
# BLOCK: fail=9 warn=0 exempt=4 pass=65   RC=3
```

9 条全部是**自研 sourceaudit 的来源登记漂移**（`third_party/reviews/registry.json`），与 GitHub Artifact Attestations 无关：

- `PROV-SHA-MISMATCH`（7 条，登记 sha256 与当前文件不符）：
  - `crates/search/src/unified.rs`
  - `crates/features/relations/src/port.rs`
  - `crates/features/relations/src/friend.rs`
  - `crates/features/relations/src/group/mod.rs`
  - `crates/features/relations/src/lib.rs`
  - `crates/features/identity/src/session/mod.rs`
  - `crates/features/identity/src/lib.rs`
- `PROV-MISSING`（2 条，登记的 vendored 片段在工作树缺失）：
  - `crates/features/identity/src/refresh.rs`
  - `crates/features/identity/src/login_challenge.rs`

CI 侧对应：`security.yml` 的 `static` job 步骤 `provenance`（`python -m sourceaudit provenance check --root .`）在 schedule run `50164529324`（2026-12-17）失败；该步骤在 SBOM/advisories 之前，故 static job 提前 fail-fast。

### 4.2 纠正任务书前提：release job 并不缺 attest 权限/步骤

任务书举例"provenance 缺 `id-token: write`、缺 `attest-build-provenance` 步骤"。实测 `release.yml` 的 `release` job（约 line 159-163）已声明：

```yaml
permissions:
  contents: write
  packages: write
  id-token: write
  attestations: write
```

且在 `publish=true` 时执行 `actions/attest-build-provenance@96b4a1ef…`（subject 为容器镜像 `subject-name` + `subject-digest`）。因此**容器镜像 provenance 的权限与步骤在 230a187 已具备**，无需补。

GitHub 官方对二进制/镜像 attestation 的权限与步骤要求（`id-token: write` + `attestations: write`，`actions/attest-build-provenance`）见：

- **Using artifact attestations to establish provenance for builds** — <https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations/using-artifact-attestations-to-establish-provenance-for-builds>（访问日期 2026-12-18；文档示例当前为 `@v3`，本仓按 SHA 钉版，属更严格的不可变 pin）。

### 4.3 修复步骤（跨域，需域主执行）

`third_party/reviews/registry.json` 与 `tools/source-audit/**` **不在 audit-gov 域内**（本线仅可改 `docs/**`、`.github/**`、`scripts/**`、`ci/**`、`design/ui-v2/**`、`packages/mini-sdk/**`）。需 core/rust/audit-core 域主：

1. 对 7 个 SHA-MISMATCH 文件重新计算 sha256 并更新 `third_party/reviews/registry.json`（或确认上游版本后重新 vendor）。
2. 对 2 个 MISSING 条目：若片段已删除则从 registry 移除；若应保留则恢复文件。
3. 本地复跑 `python -m sourceaudit provenance check --root .` 至 `RC=0`，并让 `security (source + policy)` job 转绿。
4. 不得通过删除检查步骤或 `continue-on-error` 掩盖漂移（硬约束：不弱化门禁）。

### 授权

`third_party/**` 与 `tools/source-audit/**` 的代码 owner（core/rust/audit-core 线）+ 安全评审。

---

## 5. R5：advisories `--offline` RC=4 与 schedule online RC=4（同一根因）

### 5.1 证据

```bash
python3 -m sourceaudit advisories check --root . --offline ; echo RC=$?
# 登记锁缺失：apps/mobile/pubspec.lock (surface=mobile)
# 发现未登记的产品锁：archive/flutter-mobile/pubspec.lock
# RC=4
```

schedule run `50164529324` 的 `security (online advisories)` job（id `154696069618`）在步骤 `online advisory review`（`python -m sourceaudit advisories check --root . --timeout 20`）同样 **exit code 4**。online/offline 都先做锁清单覆盖校验，故网络不是 RC=4 的原因。

### 5.2 根因

- `tools/source-audit/sourceaudit/advisories.py:136` 硬编码 `root / "apps/mobile/pubspec.lock"`；`tools/source-audit/sourceaudit/inventory.py` 的 `validate_lock_coverage` 据此校验。
- 实测 `apps/mobile/` 已整体 `git mv` 到 `archive/flutter-mobile/`（见 `ci/jobs/mobile-release/job.yml` 顶部注释与 `archive/flutter-mobile/pubspec.lock`），但 sourceaudit 的移动锁清单未同步：一边仍登记已不存在的 `apps/mobile/pubspec.lock`，一边未登记实际存在的 `archive/flutter-mobile/pubspec.lock`。
- RC=4 是该自研工具"扫描面不完整/清单漂移"的退出码，**不是** cargo audit 的退出码（见 R6）。

### 5.3 修复步骤（跨域，需域主执行）

`tools/source-audit/**` 不属 audit-gov 域，需 audit-core/工具域主：

1. 把移动 Flutter 锁路径从 `apps/mobile/pubspec.lock` 更新为 `archive/flutter-mobile/pubspec.lock`（或按 `ci/jobs/policy/mobile-support.json` 的退役状态决定是否将该锁标记为 retired/豁免）。
2. 同步 `inventory.py` 的登记/未登记判定，使 `--offline` 与 `--timeout 20` online 均 `RC=0`（或在确有网络/DB 问题时返回区分明确的退出码）。
3. 补一条回归测试覆盖"移动树迁移到 archive 后锁清单一致"，防止再次漂移。
4. **不要**在 `.github/workflows/security.yml` 给该步骤加 `continue-on-error: true` 或删除步骤——那会把 fail-closed 安全门变成假绿（硬约束）。

### 授权

`tools/source-audit/**` owner（audit-core 线）；CI workflow 虽在 audit-gov 域，但本次无需改 workflow 代码（见 R7）。

---

## 6. R6：cargo audit 网络 / advisory-db 与"离线 RC=4"澄清

- 本仓 `cargo audit` 由 `.github/workflows/audit.yml`（手动 `workflow_dispatch`/`workflow_call`）与 `ci.yml` 的 audit 步骤执行，runner 在线时 `cargo audit` 会自动拉取 RustSec advisory-db。`audit.yml` 依次审计根 `Cargo.lock`、`ui/src-tauri/Cargo.lock`、`tests/security/Cargo.lock`。
- `cargo audit` 自身退出码：`0` 无公告、`1` 发现漏洞、`2` 工具/数据库错误（如无法获取 advisory-db）。**RC=4 不属于 cargo audit**；本仓 RC=4 来自 R5 的 sourceaudit。
- 若未来需要在离线 runner 跑 cargo audit，正确做法是预取数据库并显式指定：

  ```bash
  cargo audit fetch --db /path/to/advisory-db      # 在线机器预取
  cargo audit --db /path/to/advisory-db             # 离线机器使用本地库
  ```

  （`cargo audit` 为 RustSec 外部工具，其参数以 <https://rustsec.org/projects/cargo-audit> 与 `cargo audit --help` 为准；docs.github.com 无对应页面。）当前 GitHub runner 在线，无需为此改 workflow。

---

## 7. R7：release workflow 代码复核结论（为什么本次没有 `ci(release)` 改动）

逐项核对 `.github/workflows/release.yml`（230a187）：

1. **`id-token: write` / `attestations: write`**：`release` job 已具备（约 line 159-163）。✅ 无需补。
2. **`attest-build-provenance` 步骤**：`release` job 在 `publish=true` 时已执行（约 line 241-247），对容器镜像生成 provenance。✅ 无需补。
3. **environment 名一致性**：`desktop-release` 与 `release` 均为 `production-release`。✅ 无不一致。
4. **`desktop-release` 矩阵 job 的 attestation 缺口（建议项，非本次改动）**：该 job 仅 `permissions: contents: read`，构建并上传 Windows/macOS/Linux 桌面安装包（`.exe/.msi/.dmg/.AppImage/.deb`），但**没有**对这些桌面产物生成 artifact attestation；现有 attest 只覆盖 `release` job 的容器镜像。若要给桌面安装包补 provenance，需在矩阵 job 增加 `id-token: write`+`attestations: write` 并在每个 OS 产物后加 `actions/attest-build-provenance`（`subject-path` 指向具体安装包），属于需要在三平台真实构建验证的发版改动；本线在 4 vCPU/7GB 环境不跑重构建、且不代发版，故**只登记建议，不提交未验证的 workflow 改动**。
5. **触发方式**：仅 `workflow_dispatch`（R1），是否加 tag/push 触发由 owner 决定。

结论：任务书举例的 workflow 代码缺陷在本基准不成立；真实修复在 admin 设置（R2/R3）与跨域工具/清单（R4/R5）。为遵守"不做无证据改动、不弱化门禁"，本次不修改 `release.yml`/`security.yml`/`audit.yml`。

---

## 8. 授权矩阵（谁来执行）

| 动作 | 域 | 授权方 | 本线是否执行 |
| --- | --- | --- | --- |
| 创建/配置 `production-release` 环境与保护规则 | 仓库设置 | repo admin | 否（只读诊断） |
| 写入 `TAURI_*` secrets | 仓库 secrets | admin / secrets 管理员 | 否 |
| 手动派发 release dry-run / 正式发版 | Actions | admin / maintainer | 否（不代发版） |
| 刷新 `third_party/reviews/registry.json`（R4） | `third_party/**` | core/rust/audit-core 域主 | 否（跨域） |
| 修 `tools/source-audit` 移动锁清单（R5） | `tools/**` | audit-core / 工具域主 | 否（跨域） |
| 桌面安装包 attestation（R7 建议） | `.github/workflows/release.yml` + 发版验证 | 发版域主 | 否（需三平台构建验证） |
| 本手册与 dry-run 脚本 | `docs/**`、`scripts/**` | audit-gov | 是（仅文档/脚本，不写仓库设置） |

## 9. 依据链接（docs.github.com，访问日期 2026-12-18）

1. **Managing environments for deployment** — <https://docs.github.com/en/actions/deployment/targeting-different-environments/using-environments-for-deployment>
2. **Using secrets in GitHub Actions** — <https://docs.github.com/en/actions/security-for-github-actions/security-guides/using-secrets-in-github-actions>
3. **Using artifact attestations to establish provenance for builds** — <https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations/using-artifact-attestations-to-establish-provenance-for-builds>
4. **Using artifact attestations to establish provenance for builds（权限要求 `id-token`/`attestations`）** — 同上。
5. **Workflow syntax for GitHub Actions（`permissions`/`environment`/`on`）** — <https://docs.github.com/en/actions/reference/workflow-syntax-for-github-actions>
6. 外部工具（非 docs.github.com）：cargo-audit — <https://rustsec.org/projects/cargo-audit>
