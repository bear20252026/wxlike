# 05 · CI / 发布 / 质量体系只读架构审计

- 审计对象：`bear20252026/wxlike`，只读审计树 `/home/user/Doubao/chats/38455306599034882/wt/audit-044`
- 基线：`origin/main = 9fe3a6d`（0.4.3，PR #479）；审计分支 `audit/base`，工作树干净
- 审计日期：2026-12-11（UTC+8）
- 审计方式：只读读取 `.github/workflows/**`、`ci/**`、`scripts/**`、`docs/patches/**`、`docs/ci-triggers.md`；`gh api` 只读拉取 run/job 元数据；本地以 `PYTHONDONTWRITEBYTECODE=1` 复跑 `ci/jobs/tests`（不写源码、不 commit/push、不 dispatch/rerun）
- 分支保护实测（`gh api repos/bear20252026/wxlike/branches/main/protection`，2026-12-11）：`enforce_admins.enabled=true`、`required_status_checks.strict=true`、`contexts=["gate"]`、`checks=["gate"]`。**main 分支唯一必检上下文是 `gate`**，其余 job 是否进 gate 完全由 `gate` job 内逻辑决定。
- 标注约定：**[仍存在]** = 基线 `9fe3a6d` 上可复现；**[已修复/已具备]** = 已有机制覆盖（仍可能有边界缺口，文中说明）；**[未验证]** = 只读权限/本机缺工具无法证实，明确写出原因。

> 一句话结论：**`gate` 是一个设计得相当严谨的"聚合器"（skip 必须可解释、cancelled 算失败、退役台账 fail-closed），但它的覆盖面由 `gate.needs` 静态集合决定，存在 3 个不在集合内的 job、1 个 `exit-code: 0` 的漏洞扫描、1 条只在手动链存在的签名/哈希链；发布侧 Windows/macOS 的 OS 级签名与公证在 release 主链上缺失，版本一致性漏检两个 Cargo 源，且"runner 容量取消 → gate 红 → 人工 rerun"已被真实 run 数据证明是常态而非偶发。**

---

## 0. 核心问题直答（先给结论）

### 0.1 一次全绿到底证明了什么？

`gate` 绿（`ci/jobs/build/gate.py:31` 把 `success`/`skipped` 都视为绿；`:148-188` 做三项校验）只证明：

1. `gate.needs`（`.github/workflows/ci.yml:565-588`）列出的 **23 个 job 实例**结果 ∈ {success, skipped}；
2. 每个 `skipped` 都能被 **C0 路径选路**（`gate.py:112 select_skips_job`）或 **退役台账**（`ci/jobs/policy/disabled-jobs.json`，`gate.py:155`）解释，否则 `unexplained skip` 判红（`gate.py:160,174-176`）；
3. `required-checks.json` 的 24 个必检名（23 个 needs + `gate` 自身）都在 workflow 中存在且被 gate 依赖（`gate.py:148`、`ci/jobs/audit/check_pins.py:160-165`）。

**它不证明以下事项（本次审计逐一核实）：**

- `ingest-image`、`mobile-android`、`mobile-ios` 三个 job **不在 `gate.needs`**（`ci.yml:565-588` 对比全部 27 个 job），它们失败不会让 gate 变红（见 C-01）。
- `image` job 的 Trivy 扫描 `exit-code: '0'`（`.github/workflows/ci.yml:671`，源片段 `ci/jobs/server/job.yml:67`）且汇总 `--fail-on none`（`ci.yml:674`，`ci/jobs/server/job.yml:70`），**高危漏洞不阻断**（C-11）。
- `security.yml`（静态/鉴权/模糊回归）与 `audit.yml`（cargo audit）**不在 PR 触发**（`security.yml:3-10`、`audit.yml:13-15`），ci.yml 的 gate 不依赖它们；它们只在 release 时被 `release.yml:288-298` 以 `workflow_call` 拉起（C-12）。
- Windows/macOS 安装包的 **OS 级代码签名、公证、原始安装包哈希**在 release 主链上没有闭环（C-05/C-06/C-08）。
- 六个版本源中的 **`ui/src-tauri/Cargo.toml` 与 `ui/src-tauri/Cargo.lock` 未被版本一致性测试覆盖**（C-09）。
- `push: main` 后 **ci.yml 不触发**（`ci.yml:4-7` 无 `push`），合并后 main 树没有自动 CI 复验；唯一的 push 触发是 `mobile-apk.yml:7-11`（C-02）。
- **tag 不触发任何 workflow**：release 是 `workflow_dispatch` 手动发版，tag 由 release job 在最后一步 `gh release create v$VERSION --target $GITHUB_SHA` 创建（`release.yml:430`），方向是"发版 → 建 tag"，不是"tag → 发版"（C-02/§5）。
- runner 容量导致的 `cancelled` 被 gate 当失败（`gate.py:31,149`），绿只代表"这次 attempt 没被取消"，不代表流水线容量健康（C-04）。

### 0.2 19 skipped 是什么（PR run `48586128415`，pull_request，`r43/win@2bb28c5`）

该 run 实测 **10 个 non-skip success + 19 个 skipped**（`gh api .../runs/48586128415/jobs`，2026-12-10）。19 个 skip 全部可解释，**没有发现"错误条件永久跳过"的假门禁**（退役 3 个 + 路径选路 16 个）：

| 分类 | 数量 | job | 依据 |
|---|---|---|---|
| 设计：退役台账永久跳过（`if: false`） | 3 | `flutter`(`ci.yml:239`)、`android`(`:711`)、`ios`(`:782`) | `disabled-jobs.json`；`gate.py:155` |
| 设计：UI-only PR 路径选路跳过（`rust/ci/contract=false`） | 16 | `fmt`(`:54`)、`clippy`(`:72`)、`test`(`:96`)、`native`(`:128`)、`doc`(`:152`)、`wasm`(`:168`)、`wasm-browser`(`:192`)、`contract`(`:421`)、`audit`(`:442`)、`coverage`(`:510`)、`unwrap`(`:547`)、`image`(`:607`)、`ingest-image`(`:690`)、`pg-migration`(`:270`)、`e2e`(`:1100`)、`performance`(`:1135`) | 各 job `if` 域标志；`gate.py:112` |

> 注意：该 PR 改的是 `apps/desktop-web/**` 与 `ui/src-tauri/src/win*.rs`（`r43/win` 窗口尺寸），`select` 输出 `ui=true`、`desktop=true`、`rust=false`、`ci=false`，因此 `audit` 也被跳过——**218 个 CI-of-CI 测试、`compose --check --check-live`、`check_pins`、`quality-gate --diff` 在这个 PR 上全部没跑**（C-10）。这是"PR 快车道"的有意取舍（`ci/jobs/README.md:101-106`），但意味着 CI 控制面自身的回归只在改 `ci/**`/`.github/**`/Rust 时才被验证。

### 0.3 tier 设计是否成立：PR 上不跑、合并后才炸的 job

- **PR tier（粗粒度 full）**：`select_targets.tier_for("pull_request")` 固定返回 `full` + `[ubuntu, windows]`（`ci/jobs/build/select_targets.py:54-55,27`）；`full_tier=true` 复用基线 workflow 的 `full_tier AND` 门（`docs/ci-triggers.md:30-41`）。`test`/`native` 动态矩阵收窄到 2 腿，但 **`desktop-package` 是静态三腿（含 macOS），PR 也跑**（`ci.yml:1009-1018`；`select_targets.py:24-26` 注释；`docs/ci-triggers.md:155-172` 明确记录"一条被系统取消的 macOS 腿会让 gate 变红、阻塞 PR"）。
- **main 上没有自动 tier**：`ci.yml` 无 `push` 触发（`ci.yml:4-7`），`select_targets.py:56-57` 的 `push → quick` 分支当前**不可达**（死代码，C-02/C-17）。观察到的 main full gate（`48591986318`、`48533244623`）都是 `workflow_dispatch` 手动触发（`gh api` 实测 `event=workflow_dispatch`）。
- **"PR 不跑、合并后才炸"的真实风险点**：
  1. `desktop-package (macos-aarch64)` 在 PR 上**会跑**（静态三腿），所以 macOS 打包编译问题理论上 PR 可见；但 PR 上它是被 runner 容量取消的高发腿（见 C-04，`docs/ci-triggers.md:155-172` 自认）。
  2. `security.yml`/`audit.yml` 不在 PR 阶段跑（无 `pull_request`/`push` 触发）——安全公告/鉴权回归的"合并后才炸"窗口存在，但 release 有 `security-gate`/`audit-gate` 阻断（`release.yml:288-298,310`）。**2026-12-14 更新（`ci/security-daily-schedule`）**：`security.yml` 新增每日 `schedule`（`0 18 * * *` UTC = 北京次日 02:00，避开发版窗口），`online` 公告扫描与 regression 长 fuzz 在定时路径执行；`audit.yml` 仍仅 release/手动。注意 GitHub 只从默认分支注册 schedule，security.yml 合入 `build/prefill-server` 后还需随集成分支进入 `main` 才会真正触发。
  3. `push: main` 自动复验缺失，合并后 main 树若与 PR merge SHA 有差异（如合并冲突解决、squash 重写），没有自动 CI 兜底；当前靠手动 `workflow_dispatch`（`48591986318` 即 0.4.3 发版前手动 full gate）。

---

## 1. 现状架构图（mermaid）

> 下图按 **`9fe3a6d` 实际触发器**绘制（非任务假设的理想形态）。虚线 = 当前不存在/未合入的路径；`tag` 方向与直觉相反（release 手动触发后创建 tag）。

```mermaid
flowchart TD
    subgraph PR["pull_request → .github/workflows/ci.yml (ci.yml:4-5)"]
        direction TB
        P_SEL["select (C0 路径分类)<br/>ci.yml:21-49"]
        P_TIER["PR 粗粒度 full_tier=true<br/>platforms=ubuntu+windows<br/>select_targets.py:54-55"]
        P_SEL --> P_TIER
        P_TIER --> P_DOM["域标志 AND full_tier 门<br/>fmt/clippy/test/native/doc/wasm/<br/>wasm-browser/contract/ui/web-v2/<br/>audit/coverage/unwrap/desktop/<br/>desktop-package/image/e2e/pg/perf<br/>ci.yml:50-1155"]
        P_TIER --> P_MOB["mobile-android / mobile-ios<br/>无 if，每 PR 跑，非 gate 依赖<br/>ci.yml:831-891"]
        P_DOM --> P_GATE["gate (if: always())<br/>needs=23 jobs, ci.yml:563-602<br/>gate.py 聚合: success/skipped 绿<br/>unexplained-skip / cancelled / failure 红"]
        P_MOB -.->|"不在 gate.needs (C-01)"| P_GATE
        P_GATE --> P_PROT["分支保护 contexts=[gate]<br/>enforce_admins+strict (实测)"]
    end

    subgraph MAIN["main 分支"]
        direction TB
        M_PUSH["push: main → ci.yml ?<br/>❌ 无 push 触发器 (ci.yml:4-7)"]
        M_PUSH -.->|"补丁未合入 + 测试禁止 push<br/>docs/patches/ci-push-main-trigger.patch<br/>test_ci.py:349-354 (C-02/C-03)"| M_PUSH
        M_DISP["workflow_dispatch on main<br/>手动 full gate (实测 48591986318)"]
        M_DISP --> M_GATE["同一 gate job / 同一 gate.py"]
        M_PUSHAPK["push: main → mobile-apk.yml:7-11<br/>仅 debug APK，非 gate"]
    end

    subgraph REL["release 手动发版 → release.yml (release.yml:3)"]
        direction TB
        R_DISP["workflow_dispatch<br/>inputs: version, publish"]
        R_DISP --> R_CI["ci-gate: uses ci.yml<br/>release.yml:269-273 (workflow_call)"]
        R_DISP --> R_QG["quality-gate<br/>scripts/quality-gate.py 全量<br/>release.yml:275-287"]
        R_DISP --> R_SEC["security-gate: security.yml<br/>release.yml:288-292"]
        R_DISP --> R_AUD["audit-gate: audit.yml<br/>release.yml:294-298"]
        R_DISP --> R_DSK["desktop-release 矩阵 3 腿<br/>linux/windows/macos-aarch64<br/>release.yml:178-264<br/>env=production-release"]
        R_CI --> R_REL["release job (if always + 全 success)<br/>release.yml:300-312"]
        R_QG --> R_REL
        R_SEC --> R_REL
        R_AUD --> R_REL
        R_DSK --> R_REL
        R_REL --> R_VERIFY["下载 desktop 产物:<br/>sha256 重算 + minisign 验签 + 合并清单<br/>release.yml:350-357"]
        R_VERIFY --> R_MANIFEST["release-manifest.json<br/>make_release_manifest.py<br/>release.yml:418-423"]
        R_MANIFEST --> R_TAG["gh release create v$VER --target $SHA<br/>release.yml:430 (发版→建 tag)"]
    end

    subgraph STANDALONE["独立手动 installer workflow（不被 release.yml 消费）"]
        W_IN["windows-installer.yml:5-6<br/>nsis+msi 未签名 + SHA256SUMS 不校验<br/>windows-installer.yml:66-81"]
        W_MAC["macos-installer.yml:11-12<br/>universal + ad-hoc 签名 + mac-verify<br/>macos-installer.yml:113,133-141,238-242"]
    end

    subgraph TAG["tag 触发"]
        T_NONE["❌ 全仓无 tags: 触发器<br/>tag 由 release job 创建 (release.yml:430)"]
    end
```

### 1.1 各 job 触发条件与 skip 条件（速查）

- **ci.yml 触发**：`pull_request`、`workflow_dispatch`、`workflow_call`（`ci.yml:4-7`）；无 `push`、无 `schedule`、无 `tags`。
- **release.yml 触发**：仅 `workflow_dispatch`（`release.yml:3`，输入 `version`/`publish`）；无 tag 触发。
- **security.yml**：`workflow_call` + `workflow_dispatch`（`security.yml:3-10`，`release_review` 输入）；`online`/`release-review` 仅 dispatch（`security.yml:107,158`）。
- **audit.yml**：`workflow_call` + `workflow_dispatch`（`audit.yml:13-15`）。
- **windows-installer.yml / macos-installer.yml**：仅 `workflow_dispatch`（`windows-installer.yml:5-6`；`macos-installer.yml:11-12`）。
- **mobile-apk.yml**：`workflow_dispatch` + `push: branches: [main]`（`mobile-apk.yml:7-11`），是全仓唯一 push 触发。
- **skip 总原则**：ci.yml 内 job 用 `needs.select.outputs.*` 域标志 + `full_tier` AND 门（见 §2 矩阵）；`gate` 用 `if: always()`（`ci.yml:589`）保证上游 cancelled/failure 时仍执行并由 `gate.py` 判红。

---

## 2. gate 覆盖矩阵（核心表，宁全勿漏）

> 列含义：**PR** = pull_request 事件；**main-dispatch** = 在 main 上 workflow_dispatch（实测 main full gate 的真实触发方式）；**tag** = tag 事件（全仓无，标 —）；**schedule** = 定时（本表 ci.yml 无，标 —；`security.yml` 另有每日 schedule，见 §3.3）；**进 gate** = 是否在 `gate.needs`（`ci.yml:565-588`）且在 `required-checks.json`；**判定** = 真门禁 / 条件真门禁 / 盲区或假门禁。
> 证据行号均为 `.github/workflows/ci.yml`（生成产物，与 `ci/jobs/generated/ci.yml` 字节一致，`diff -q` 实测 IDENTICAL）；源片段在 `ci/jobs/<fragment>/job.yml`。

| Job | ci.yml 行 | PR | main-dispatch | tag | schedule | 进 gate | skip 条件（`if` / 机制） | 判定 | 证据 |
|---|---|---|---|---|---|---|---|---|---|
| select | 21-49 | ✓ | ✓ | — | — | 是（needs 首项） | 永不 skip；`fetch-depth:0`，base 缺失强制 full | 真门禁（C0 分类器） | ci.yml:21-49；select_targets.py:195-224 |
| fmt | 50-66 | 条件 | ✓ | — | — | 是 | `rust=='true'`（:54）；UI-only PR skip | 条件真门禁 | ci.yml:54 |
| clippy | 68-90 | 条件 | ✓ | — | — | 是 | `rust=='true'`（:72）；quick 层按包 `--manifest-path` | 条件真门禁 | ci.yml:72,91 |
| test | 92-122 | 条件 | ✓ | — | — | 是 | `rust=='true'`（:96）；矩阵 `fromJSON(platforms)`，PR 2 腿/full 3 腿 | 条件真门禁 | ci.yml:96；select_targets.py:27-28,54-58 |
| native | 124-146 | 条件 | ✓ | — | — | 是 | `rust=='true' && full_tier=='true'`（:128） | 条件真门禁（PR 粗粒度 full 下 rust PR 会跑 2 腿） | ci.yml:128 |
| doc | 148-162 | 条件 | ✓ | — | — | 是 | `rust && full_tier`（:152） | 条件真门禁 | ci.yml:152 |
| wasm | 164-186 | 条件 | ✓ | — | — | 是 | `rust && full_tier`（:168） | 条件真门禁（C6，消费方 G01-03 未闭环，README:19） | ci.yml:168；ci/jobs/README.md:19 |
| wasm-browser | 188-221 | 条件 | ✓ | — | — | 是 | `rust && full_tier`（:192） | 条件真门禁 | ci.yml:192 |
| ui | 223-233 | 条件 | ✓ | — | — | 是 | `ui=='true' || desktop=='true'`（:227） | 条件真门禁（旧 UI 退役守卫） | ci.yml:227 |
| flutter | 235-264 | ✗ | ✗ | — | — | 是（台账退役） | **`if: false` 永久跳过**（:239），登记于 disabled-jobs.json | 设计退役（非假门禁，gate.py:155 放行） | ci.yml:239；disabled-jobs.json |
| pg-migration | 266-376 | 条件 | ✓ | — | — | 是 | `rust && full_tier`（:270） | 条件真门禁（真实 postgres:19 服务容器） | ci.yml:270 |
| web-v2 | 378-415 | 条件 | ✓ | — | — | 是 | `ui=='true'`（:382） | 条件真门禁 | ci.yml:382 |
| contract | 417-436 | 条件 | ✓ | — | — | 是 | `contract=='true' || rust=='true'`（:421） | 条件真门禁 | ci.yml:421；ci/jobs/contract/job.yml:5 |
| audit | 438-505 | 条件 | ✓ | — | — | 是 | `rust=='true' || ci=='true'`（:442）；**纯 ui PR skip** | 条件真门禁，但 UI-only PR 跳过 CI 控制面（C-10） | ci.yml:442,471,501-505 |
| coverage | 506-541 | 条件 | ✓ | — | — | 是 | `(rust||contract) && full_tier`（:510） | 条件真门禁（增量覆盖率） | ci.yml:510 |
| unwrap | 543-561 | 条件 | ✓ | — | — | 是 | `rust=='true' || contract=='true'`（:547） | 条件真门禁 | ci.yml:547 |
| gate | 563-602 | ✓ | ✓ | — | — | 自身（required 含 gate） | `if: always()`（:589）；gate.py 退出码决定 | 真门禁（唯一分支保护上下文） | ci.yml:563-602；gate.py:143-188 |
| image | 603-685 | 条件 | ✓ | — | — | 是 | `(rust||ci) && full_tier`（:607） | **假门禁倾向**：Trivy `exit-code:'0'`（:671）+ `--fail-on none`（:674），扫描不阻断（C-11） | ci.yml:607,671,674；known-gaps.json OPS-IMAGE-SCAN-GATE |
| ingest-image | 686-705 | 条件 | ✓ | — | — | **否** | `(rust||ci) && full_tier`（:690）；**不在 gate.needs** | **盲区**：失败不红（C-01） | ci.yml:690；ci.yml:565-588 |
| android | 707-776 | ✗ | ✗ | — | — | 是（台账退役） | **`if: false`**（:711），disabled-jobs.json | 设计退役 | ci.yml:711 |
| ios | 778-829 | ✗ | ✗ | — | — | 是（台账退役） | **`if: false`**（:782），disabled-jobs.json | 设计退役 | ci.yml:782 |
| mobile-android | 831-883 | ✓（无 if） | ✓ | — | — | **否** | 无 job 级 `if`（:831-835）；步骤内自检；**不在 gate.needs** | **盲区/非门禁**：job 名标注 non-blocking，失败不红（C-01/C-19） | ci.yml:831-883；ci.yml:565-588 |
| mobile-ios | 885-940 | ✓（无 if） | ✓ | — | — | **否** | 无 job 级 `if`（:885-891）；**不在 gate.needs** | **盲区/非门禁**（C-01/C-19） | ci.yml:885-940 |
| desktop | 942-998 | 条件 | ✓ | — | — | 是 | `(desktop||ui) && full_tier`（:946） | 条件真门禁（Tauri 命令测试 + updater 负例 :997） | ci.yml:946,997 |
| desktop-package | 1000-1094 | 条件（静态 3 腿含 macos） | ✓ | — | — | 是 | `(desktop||ui) && full_tier`（:1005）；矩阵静态 include linux/windows/macos-aarch64（:1009-1018），不受 platforms 收窄 | 条件真门禁；PR 也跑 macOS 腿，容量取消高发（C-04） | ci.yml:1005,1009-1018；select_targets.py:24-26 |
| e2e | 1096-1129 | 条件 | ✓ | — | — | 是 | `(rust||ci) && full_tier`（:1100） | 条件真门禁（真实 server 进程 + 重启/故障套件） | ci.yml:1100；tests/e2e/ci.sh:70-94 |
| performance | 1131-1155 | 条件 | ✓ | — | — | 是 | `(rust||ci) && full_tier`（:1135） | 条件真门禁（真实 server + 预算） | ci.yml:1135；tests/perf/run.py:1-7 |

**矩阵外的独立 workflow（不进 ci.yml gate，release 时另作 release 门禁）：**

| Workflow / job | 触发 | 进 ci gate | 进 release gate | skip / 条件 | 判定 | 证据 |
|---|---|---|---|---|---|---|
| security.yml · classify/static/regression/gate | workflow_call + dispatch | 否 | 是（`security-gate`，release.yml:288-292,310） | static/regression `docs_only!='true'`（security.yml:57,79）；gate `if: always()` 且非 docs-only 时要求两者 success（:126-154） | release 真门禁；PR 不跑（C-12） | security.yml:3-10,57,79,126-154 |
| security.yml · online | dispatch only | 否 | 否 | `github.event_name=='workflow_dispatch'`（:107） | 手动在线公告 | security.yml:105-116 |
| security.yml · release-review | dispatch + input | 否 | 否（手动） | `workflow_dispatch && inputs.release_review`（:158） | 手动发布证据评审 | security.yml:156-175 |
| audit.yml · cargo-audit | workflow_call + dispatch | 否 | 是（`audit-gate`，release.yml:294-298,310） | 无 job 级 if；3 个 lockfile 全审（:37-41） | release 真门禁；PR 不跑 | audit.yml:13-15,24-41 |
| release.yml · android-release / ios-release | 仅 workflow_dispatch | — | 否（release job needs 不含） | **`if: false`**（release.yml:28,110）退役台账；environment mobile-release（:30,112） | 设计退役死路径残留（C-20） | release.yml:26-30,108-112 |
| release.yml · desktop-release | 仅 workflow_dispatch | — | 是（release.yml:310） | 矩阵 3 腿（:182-192）；env production-release（:194）；签名 key 缺失 fail-closed（:202-207） | release 真门禁（minisign updater 签名） | release.yml:178-264 |
| release.yml · release | 仅 workflow_dispatch | — | 自身 | `if: always() && ci/quality/security/audit/desktop 全 success`（:310） | 发布总闸 | release.yml:300-312 |
| windows-installer.yml · build | 仅 dispatch | 否 | 否（release 不消费） | 无 if；timeout 60min（:21） | 内部手动诊断链（C-16） | windows-installer.yml:5-6,21,66-81 |
| macos-installer.yml · build | 仅 dispatch | 否 | 否（release 不消费） | 无 if；timeout 120min（:30）；ad-hoc 签名 | 内部手动诊断链（C-16） | macos-installer.yml:11-12,30,133-141 |
| mobile-apk.yml · build | dispatch + **push main** | 否 | 否 | 无 if；timeout 60min（:30） | 唯一 push 触发；非门禁 | mobile-apk.yml:7-11,30 |

### 2.1 gate 集合一致性（脚本实测，2026-12-11）

- ci.yml 共 **27 个 job**；`gate.needs` = **23**；`required-checks.json` = **24**（23 + `gate`）。
- `jobs NOT in gate.needs` = `{gate, ingest-image, mobile-android, mobile-ios}`；`required NOT in gate.needs` = `{gate}`（gate 不能 need 自己，`gate.py:148` 显式排除）；`gate.needs NOT required` = 空；`required missing from workflow` = 空。
- 结论：**gate 与 required 台账自洽**（`check_pins.py:160-165` 静态强制），但 `ingest-image/mobile-android/mobile-ios` 是"workflow 里存在、gate 完全看不见"的三个 job（C-01）。

---

## 3. skip 清单（所有会 skipped 的 job 与原因分类）

### 3.1 PR run `48586128415`（pull_request，`r43/win@2bb28c5`）实测 19 skipped

| 分类 | job | 直接原因 | 性质 |
|---|---|---|---|
| 永久跳过（退役台账） | flutter, android, ios | `if: false`（ci.yml:239/711/782）+ disabled-jobs.json | **设计**（显式退役，gate.py:155 放行，非假门禁） |
| 路径选路（域标志 false） | fmt, clippy, test, native, doc, wasm, wasm-browser, contract, audit, coverage, unwrap, image, ingest-image, pg-migration, e2e, performance | UI-only PR：`rust=false/ci=false/contract=false`，各 job `if` 域 AND 门关闭；`gate.py:112 select_skips_job` 镜像判定 | **设计**（C0 快车道；但 audit 被跳过连带 CI 控制面测试不跑，见 C-10） |

> 该 run 10 个 success：`select`、`ui`、`web-v2`、`desktop`、`desktop-package (linux/macos-aarch64/windows)`、`mobile-android`、`mobile-ios`、`gate`（`gh api .../runs/48586128415/jobs`）。注意 `mobile-android/mobile-ios` 无 `if` 每 PR 都跑且 success，但它们不在 gate.needs（C-01/C-19）。

### 3.2 main full gate `48591986318`（workflow_dispatch，`main@9fe3a6d`）attempt2 实测 3 skipped

- 仅 `android`、`ios`、`flutter` 三个退役 job skipped（`if: false`）；其余 30 个 job 全 success（含 `native`/`test` 三腿、`desktop-package` 三腿、`image`、`ingest-image`、`e2e`、`performance`、`pg-migration`、`audit`、`gate`）。
- attempt1 并非 skip：`native (macos-latest)` 为 **cancelled**（见 §8/C-04），`gate` 为 **failure**。

### 3.3 其它 workflow 的条件/永久 skip

| Workflow | job | skip 条件 | 分类 |
|---|---|---|---|
| release.yml | android-release, ios-release | `if: false`（release.yml:28,110） | 设计退役（台账登记；但 release job 仍保留 mobile 证据步骤，C-20） |
| security.yml | online | `if: github.event_name == 'workflow_dispatch' || github.event_name == 'schedule'`（security.yml:123）；`workflow_call`（release 无参调用）不跑 | 设计（手动 + 每日定时在线扫描；release 调用保持网络无关） |
| security.yml | release-review | 仅 `workflow_dispatch && inputs.release_review == true`（security.yml:188）；schedule/workflow_call 下 `&&` 短路不求值 inputs，两处输入默认 `false` | 设计（显式手动发布评审，定时不触发阻塞复核） |
| security.yml | static, regression | `classify.docs_only=='true'`（:57,79） | 设计（文档-only 跳过重安全作业；gate 对 docs-only 直接放行 :140-143） |
| ci.yml | 全部域 job | 域标志 false 或 `full_tier=false` | 设计（路径/tier 选路） |
| ci.yml | （无） | 未发现"条件写成恒真导致永久 skip"的 job；`if: false` 仅 3 个且全部在退役台账 | **无永久假门禁 skip**（这是本域相对早期版本的改进，[已修复]） |

### 3.4 环境性 skip（本机无法复现，仅 CI 可验）

- 任务提示的本机缺 `clippy` 组件、`7z/bsdtar/msiextract/pwsh/codesign/hdiutil`、`libwebkit2gtk-4.1-dev`：这些是**审计机环境缺口**，不是仓库 skip 逻辑；CI 的 `desktop-package`/`macos-installer`/`windows-installer` 在对应 runner 上执行。本机 `python3 -m unittest discover -s ci/jobs/tests` 在**未把 `~/.cargo/bin` 加入 PATH** 时会有 1 个失败 `test_guard_passes_on_real_repo`（`AssertionError: 2 != 0 : ... 'cargo'`）；加入 PATH 后 **218 tests OK, skipped=2**（2026-12-11 实测，51.8s）。该失败为环境性（C-18）。

---

## 4. 问题登记表

> 严重度：P0=数据/安全/崩溃；P1=功能不可用或架构级根因；P2=体验与维护性；P3=整洁度。补丁债列：是 = 依赖未合入补丁/本地打补丁才能让 CI 行为正确。

| ID | 现象 | 根因 | 影响 | 严重度 | 证据（文件:行 / run id） | 补丁债 | 根治方式 |
|---|---|---|---|---|---|---|---|
| C-01 | `ingest-image`、`mobile-android`、`mobile-ios` 不在 `gate.needs`，失败不红 | gate 聚合集合是静态 `needs` 列表（ci.yml:565-588），required-checks.json 也未收录这 3 个 | 三个 job 静默失败/红叉不阻断合并；`gate` 绿不代表它们通过 | P1 | ci.yml:565-588,690,831,885；gate.py:148-149；required-checks.json | 否 | 明确取舍：若要门禁则加入 gate.needs + required-checks.json 并补 gate.py 映射；若确为非门禁则在 job 名/文档显式标注"不进 gate"并移除误导性 success 期望 |
| C-02 | `push: main` 不触发 ci.yml；`select_targets.push→quick` 分支不可达；docs 仍描述 push quick 层 | ci.yml `on:` 只有 PR/dispatch/call（ci.yml:4-7），顶部注释声明"合并后不重复跑"（ci.yml:2-3）；push 触发补丁因无 workflow scope 未合入 | 合并后 main 无自动 CI 复验；文档/控制面/实际触发器三者漂移；唯一 push 触发是 mobile-apk | P2 | ci.yml:2-7；select_targets.py:56-57；mobile-apk.yml:7-11；docs/ci-triggers.md:207-261；test_ci.py:349-354 | 是（ci-push-main-trigger.patch 未合入） | 二选一：(a) 接受"PR 验证同一棵树、合并后不重跑"，删除 select_targets push 死分支与 docs 中 push 层描述；(b) 拿到 workflow scope 后按 docs/ci-triggers.md:255-261 同步 base 源+重新生成+改 test_ci.py 再合入补丁 |
| C-03 | 两个未合入补丁构成补丁债：`ci-pr-tier-proper.patch` 已无法干净应用；`ci-push-main-trigger.patch` 可应用但与现行测试冲突 | pr-tier 补丁基于旧 blob（`git apply --check` 失败，基线已漂移到 9fe3a6d）；push 补丁会被 `test_main_merge_does_not_rerun_pr_validation` 判红（test_ci.py:353 断言无 push） | 靠本地补丁让 CI 行为正确的预期落空；补丁长期挂在 docs/patches 造成"以为有方案"的错觉 | P2 | docs/patches/ci-pr-tier-proper.patch（`git apply --check` 失败）；docs/patches/ci-push-main-trigger.patch（可应用）；test_ci.py:349-354；docs/ci-triggers.md:174-205,255-261 | 是 | pr-tier 补丁 rebase 到当前 compose 链或标记废弃删除；push 补丁与 test_ci.py 同步修改后走正常 PR 合入；补丁债清零前在 docs 标注"未合入/已过期" |
| C-04 | runner 容量取消被 gate 当失败，每次发布需手动 rerun；macOS 腿/安装器反复 cancelled | gate.py 把 `cancelled/abandoned` 归入 not_green（gate.py:31,149,171-172），fail-closed 正确但无"基础设施取消"自动重试；macos runner 容量/排队紧张，matrix 规模大、PR 也跑静态 macos 腿 | 发布可靠性差：0.4.3 发版前 main gate attempt1 因 native(macos) cancelled 红、attempt2 手动绿；macos-installer 连续 2 次 cancelled 后第 3 次才绿；人工值守 | P1 | run 48591986318 attempt1（native macos cancelled 16:23:03→16:38:05，job 149314268592 `runner_id=0,steps=[]`；gate failure 16:45:12）；attempt2 success；run 48591994808 attempt1/2 cancelled（各约 15min，runner_id=0）attempt3 success；docs/ci-triggers.md:155-172 | 否（架构级） | 见 §8：区分"测试失败"与"基础设施取消"、取消自动重试/rerun-failed、macOS 专用 runner 或容量预留、matrix 拆分与 fail-fast 策略、排队可观测与告警 |
| C-05 | Windows 发布链无 OS 代码签名：`scripts/win-sign.ps1` 零 workflow 引用；release 主链只做 minisign updater 签名 | release.yml desktop-release windows 腿用 tauri.release.override.json（仅 `createUpdaterArtifacts`，无 `bundle.windows` 证书配置）；构建步 release.yml:244-249 不调 signtool；release job 只验 minisign（:350-357）；windows-installer.yml:66-68 直接产出未签名 NSIS/MSI | 对外发布的 .exe/.msi 无 Authenticode，SmartScreen 告警/可被篡改；"构建成功"不等于"签名发布" | P1（若对外分发则 P0 安全交付风险） | scripts/win-sign.ps1（fail-closed exit 3，零引用）；release.yml:244-253,350-357；windows-installer.yml:66-81；ci/jobs/desktop/tauri.release.override.json | 否 | release.yml windows 腿接入 win-sign.ps1（证书 secret + 时间戳 + signtool verify），release job 增加 Authenticode 校验；无证书时显式 `--allow-unsigned` 并在 manifest 标 `unsigned=true` 且发布门禁阻断（不得静默成功） |
| C-06 | macOS 发布链无 Developer ID 签名/公证：`scripts/mac-sign-notarize.sh` 零引用；release macos 腿未签名 | release.yml macos 腿走同一 override（无 `bundle.macOS.signingIdentity`）；macos-installer.yml 仅 ad-hoc（:133-141）且 `codesign --verify ... || true`（:141）非门禁，:199 明示未公证；mac-verify.sh 只断言 ad-hoc（:105-110） | 发布 .dmg/.app 无 Developer ID、无 notarization，Gatekeeper 拦截；ad-hoc 产物可能被误当发布候选 | P1（对外分发则 P0） | scripts/mac-sign-notarize.sh（零引用）；release.yml:191-192,244-249；macos-installer.yml:133-141,199；scripts/mac-verify.sh:105-110 | 否 | release macos 腿接入 mac-sign-notarize.sh（Developer ID + notarytool + staple + spctl），release job 增加 `spctl`/公证票据校验；手动 macos-installer 链明确标注"内部 ad-hoc，禁止发布"并与 release 产物目录隔离 |
| C-07 | release 主链无 universal lipo 双架构断言 | lipo 证据仅在手动 macos-installer.yml:205-214 记录到 LIPO.txt（`lipo -info/-archs` 无断言）；真正断言在 scripts/mac-verify.sh:91-95，但只被 macos-installer.yml:242 调用；release.yml desktop-release macos 腿不跑 mac-verify | universal 包可能缺 x86_64/arm64 之一而 release 仍成功 | P2 | macos-installer.yml:205-214,238-242；scripts/mac-verify.sh:91-95；release.yml:191-192,244-249 | 否 | release macos 腿构建后强制执行 mac-verify.sh（含 lipo 双架构断言）并把 LIPO.txt 纳入 release-evidence |
| C-08 | 原始安装包哈希闭环不完整：仅 updater 归档被 sha256+minisign 校验 | release.yml:350-357 对 manifest 内 updater 归档（.nsis.zip/.app.tar.gz）重算 sha256 并验 .sig；上传的原始 .exe/.msi/.dmg（release.yml:430）无下载后哈希校验；windows/macos 手动 workflow 生成 SHA256SUMS（windows-installer.yml:73-81；macos-installer.yml:230）但无任何消费/校验步 | 原始安装包在构建→上传→GitHub Release 之间被替换/损坏无法被 CI 发现；SHA256SUMS 是"自证"而非"闭环" | P2 | release.yml:350-357,430；windows-installer.yml:73-81；macos-installer.yml:216-232；ci/jobs/desktop/make_update_manifest.py:46 | 否 | release job 对所有上传资产（含原始安装包）生成并校验 SHA256SUMS，或在上传后下载回算；SHA256SUMS 纳入 release-manifest 签名 |
| C-09 | 版本一致性漏检两个 Cargo 源；bump 靠手改 6 文件 | test_release_version.py:40-53 只比对 5 个值（tauri.conf、tauri.macos.conf、desktop-web/package.json、package-lock 根、packages[""]），未含 ui/src-tauri/Cargo.toml:3 与 ui/src-tauri/Cargo.lock:9121；无 bump 脚本（全仓 find 无 bump-version 工具）；9fe3a6d 手动改 6 文件 | Cargo 壳版本与前端/配置漂移时 CI 不红；发版输入版本与 tauri.conf 不一致要到 release.yml:355 合并清单才失败（构建后） | P2 | ci/jobs/tests/test_release_version.py:40-53；ui/src-tauri/Cargo.toml:3；ui/src-tauri/Cargo.lock:9120-9121；9fe3a6d stat（6 版本文件同提交手改）；release.yml:355 | 否 | 扩展 test_release_version.py 覆盖 Cargo.toml/Cargo.lock（或引入单一真值 + 代码生成）；提供 `scripts/bump-version.sh` 原子改 6 源并跑一致性测试；release 输入版本在构建前与 tauri.conf 比对 |
| C-10 | 纯 ui/desktop-web PR 跳过 audit job，CI 控制面测试/质量门/compose 校验不跑 | audit 条件 `rust=='true' || ci=='true'`（ci.yml:442）；paths.json 中 `ui/**` 不命中 rust/ci；run 48586128415 实测 audit skipped | 改 `.github/workflows` 之外的 UI 代码时，218 个 CI-of-CI 测试、compose --check-live、check_pins、quality-gate --diff 全部不执行；版本一致性测试（位于 audit）恰好在版本 bump PR（改 ui/src-tauri/tauri.conf.json）被跳过，与 C-09 叠加 | P1 | ci.yml:442,471,501-505；run 48586128415 jobs（audit skipped）；ci/jobs/policy/paths.json | 否 | 把 audit（或其轻量子集：版本一致性 + compose + pins + quality-gate）改为 `ui||desktop||rust||ci` 都跑，或把版本/质量门拆到独立轻量 job 不受 rust/ci 门控 |
| C-11 | image 漏洞扫描是假门禁：Trivy 不失败、汇总 `--fail-on none` | ci.yml:671 `exit-code: '0'`；ci.yml:674 `--fail-on none`；known-gaps.json OPS-IMAGE-SCAN-GATE 自认 baseline 未读、fail-on none；image 在 gate.needs（ci.yml:583）且 required | gate 绿不代表镜像无 CRITICAL/HIGH 漏洞；扫描产物仅上传证据 | P1（安全假门禁） | ci.yml:607,671,674；ci/jobs/server/job.yml:67,70；ci/jobs/policy/known-gaps.json（OPS-IMAGE-SCAN-GATE） | 否 | 设 `exit-code: '1'` 并让 summarize 按 CRITICAL/HIGH 阈值失败（先建 baseline 豁免存量）；或显式把 image 移出 gate 并在文档标注"仅证据、不阻断"，消除"在 gate 里却不判定"的误导 |
| C-12 | security.yml 不在 PR 触发，且 workflow 注释仍称"every PR / block the merge" | security.yml:3-10 仅 workflow_call/dispatch；security.yml:118-125 注释残留"two jobs that run on every PR""so it can block the merge"；ci.yml gate 不依赖 security | PR 阶段无鉴权/模糊/来源审计回归；注释误导维护者以为 PR 有安全闸；release 才有 security-gate（release.yml:288-292） | P2（时机取舍本身已在 README:101-106 记录，问题在注释漂移） | security.yml:3-10,118-125；ci/jobs/README.md:101-106；release.yml:288-292,310 | 否 | 更新 security.yml:118-125 注释为"release/manual only"；若要 PR 安全快车道，把 static（纯 Python，10min 内）接入 ci.yml 或独立 PR 检查 |
| C-13 | 可靠性：ci.yml 全部 job 无 timeout-minutes（默认 360min）；full tier 33 实例；cache 无 manifest hash；并发组 cancel 语义混用 | grep 全仓 timeout-minutes 无 ci.yml 命中；48591986318 attempt1 jobs=33；rust-cache key 无 hash（ci/jobs/README.md:114-138 解释为 10GB 配额取舍）；ci 并发 cancel-in-progress:true（ci.yml:17-19）会取消被取代 run，与"容量取消"在日志上难以区分 | 挂死 job 占用 runner 长达 6h；matrix 规模逼近 macos/windows 容量上限；cache 配额紧张导致驱逐；取消原因（人工/并发/容量）不可从 actions API 区分 | P2 | ci.yml:17-19（无 timeout）；run 48591986318（33 jobs）；ci/jobs/README.md:108-167；release.yml:22-24（release 已 cancel:false） | 否 | 见 §8：为各 job 设合理 timeout、matrix 分片/按需、cache key 策略文档化、并发组按事件区分、取消原因审计日志 |
| C-14 | 发布证据 run 追溯不完整：manifest 只记 release 自身 run id，不关联验证该 commit 的 ci-gate run | make_release_manifest.py:220-223 默认 `ci_run_id=GITHUB_RUN_ID`（release run）；release.yml:423 未显式传 ci-gate run id；release.yml:269-273 调用 ci.yml 但未把其 run id 写入 manifest；`security/release-reviews/evidence/*.json` 为人工提交的评审证据 | 从 release-manifest 无法自动回溯"哪个 PR/main gate run 验证了该 commit"；证据链靠人工整理 | P2 | ci/jobs/release/make_release_manifest.py:220-223,242-245,329；release.yml:269-273,418-423；security/release-reviews/evidence/ | 否 | release job 捕获 ci-gate/security-gate/audit-gate 的 run id（`needs.*.outputs` 或 API 查询）写入 manifest；把人工评审证据与 CI run id 做 schema 绑定并校验 |
| C-15 | quality-gate `--diff --slack 5` 容差与"拆文件不改结构"博弈面 | ci.yml:471 调用 `--diff --slack 5`；slack 把单文件净增容差 50→55（quality-gate.py:86,367,384）；800/1200 硬线不豁免（:82-83,318-319）；`count_len_gt60` 基线 0（docs/bench/quality-baseline.json）但 slack 对标量净增生效；dup_windows 跨文件重复窗口指标存在（:65,94-101）但同样受 slack 放宽；`--diff` 跳过日期里程碑（:14-16,158） | 拆文件可降低单文件行数/每文件 impl 数，但 `count_len_gt60`/`cognitive_total` 按函数聚合不受拆文件影响（:62-68），故"纯拆文件"无法消函数级指标；真正风险是 slack 允许 +5 退化与 allowlist 机制 | P3 | ci.yml:471；scripts/quality-gate.py:62-86,318-319,367,384,555-565；docs/bench/quality-baseline.json | 否 | 对 `count_len_gt60`/`cognitive_total`/`dup_windows` 等结构指标在 `--diff` 下采用"零净增"而非 slack 放宽（slack 仅给文件行数）；新增重复代码检测结果在 PR 摘要中强制展示 |
| C-16 | 独立 windows/macos installer workflow 与 release 主链脱节，两套构建/哈希/签名逻辑重复 | windows-installer.yml、macos-installer.yml 仅 dispatch（:5-6/:11-12），release.yml 用自己的 desktop-release 矩阵（:178-264），不消费前者产物；macos-installer 产出 ad-hoc 包且文件名含 universal | 维护两套 Tauri 构建参数与 SHA256SUMS 逻辑；手动 workflow 产物可能被误当发布候选；签名/哈希修复需改两处 | P2 | windows-installer.yml:5-6,66-81；macos-installer.yml:11-12,113,133-232；release.yml:178-264 | 否 | 统一为 release 链的一个矩阵 + 可选手动重跑入口；或在独立 workflow 顶部与 artifact 名显式标注 `internal-unsigned` 并禁止上传 Release |
| C-17 | 不可达触发分支残留：select_targets push quick、security.yml schedule fuzz 分支 | ci.yml 无 push/schedule；security.yml:83 `github.event_name=='schedule'` 分支原无 schedule 触发器；audit.yml:7 注释确认 schedule 已关 | 死代码/死分支误导读者以为存在定时/push 层 | P3 | select_targets.py:56-57；security.yml:83；audit.yml:7 | 否 | **2026-12-14 已部分收敛（`ci/security-daily-schedule`）**：security.yml 已启用每日 `schedule`（`0 18 * * *`），`:95` schedule fuzz 分支转为可达（定时跑 200000 次）；select_targets.py push quick 分支仍不可达（ci.yml 无 push），保留待 C-02 决策 |
| C-18 | 本机复跑 CI-of-CI 测试依赖 cargo 在 PATH，缺工具链时 1 个失败 | `test_dep_graph_guard.RealRepoWiringTest.test_guard_passes_on_real_repo` 子进程调 cargo；审计机非登录 shell 无 cargo | 本地只读审计/新贡献者复跑时出现环境性红，易误判为代码回归 | P3 | 本地实测：无 PATH 时 1 failure（`'cargo'` not found）；`PATH=$HOME/.cargo/bin` 后 218 OK skipped=2 | 否 | 测试在 cargo 缺失时 skip 并给出安装提示，或文档写明 `export PATH="$HOME/.cargo/bin:$PATH"` |
| C-19 | mobile-android/mobile-ios 每 PR 跑但非门禁，消耗 runner 容量 | 两 job 无 `if`（ci.yml:831-891），不在 gate.needs；mobile-support.json `supported=false` | 每个 PR 占用 ubuntu runner（实测 48586128415 各约 1.5-2.5min），在容量紧张时加剧排队（与 C-04 相关） | P3 | ci.yml:831-891；mobile-support.json；run 48586128415 jobs | 否 | 改为 `if: mobile=='true'` 或仅 dispatch/手动，或显式保留为"非阻断冒烟"并在 README 说明容量成本 |
| C-20 | release.yml 保留已退役 android/ios 死路径 | android-release/ios-release `if:false`（release.yml:28,110）但 release job 仍有 mobile 证据步骤（:359-365）与 manifest 可选 mobile 证据（:423）；required-checks environments 仍声明 mobile-release（required-checks.json） | 死代码与环境配置残留，维护者误判 mobile 仍在发布链 | P3 | release.yml:28,110,359-365,423；required-checks.json environments；mobile-support.json | 否 | 确认 mobile 永久退役后删除 release.yml mobile 步骤/环境声明与 manifest 分支，或在台账标注"保留证据 schema" |

### 4.1 已修复 / 已具备的机制（避免重复登记）

- **[已修复] skip 恒绿漏洞**：`gate.py` 对 unexplained skip 判红（`gate.py:160,174-176`），并有 `test_ci.py` GateTest 系列（test_ci.py:455-617）覆盖路径跳过/退役跳过/未解释跳过/abandoned 矩阵腿。
- **[已修复] 退役 job 静态+运行时双台账**：`if: false` 必须登记 disabled-jobs.json（`check_pins.py:135-145`），运行时 gate.py:155 复核。
- **[已具备] updater 产物签名+哈希闭环**：release job 下载后重算 sha256、minisign 验签、合并三平台清单并校验版本（release.yml:350-357）；desktop job 有签名负例自测（ci.yml:997 `check_updater.py --self-test`）。
- **[已具备] 版本五源一致性测试**：test_release_version.py:40-53（但漏 Cargo 两源，见 C-09）。
- **[已具备] 手动 macOS 链健康门**：mac-verify.sh 断言 lipo 双架构（:91-95）与 ad-hoc 签名（:105-110），由 macos-installer.yml:242 调用（但不在 release 主链，见 C-06/C-07）。
- **[已具备] release 并发不被取消**：release.yml:22-24 `cancel-in-progress: false`，避免发布 run 被新 dispatch 取消。
- **[已具备] 218 测试基线**：本地带 cargo PATH 复跑 `Ran 218 tests ... OK (skipped=2)`（2026-12-11），与任务基线一致。

---

## 5. installer / 签名链专节

### 5.1 Windows 链（现状：构建未签名，签名脚本孤儿）

1. **手动内部链** `.github/workflows/windows-installer.yml`（仅 `workflow_dispatch`，:5-6）：
   - `tauri build --ci --bundles nsis,msi`（:66-68），**无证书、无 signtool**；
   - 用 `Get-FileHash` 生成 `SHA256SUMS.txt`（:73-81），但**没有任何步骤回读/校验该文件**，也无签名；
   - 产物 `bundle/**` 上传 artifact（:99 一带），retention 30 天。
2. **release 主链** `release.yml` desktop-release windows 腿（matrix `platform: windows, bundles: nsis,msi`，:188-189）：
   - 构建步使用 `ci/jobs/desktop/tauri.release.override.json`（仅 `createUpdaterArtifacts: true`、macOS 最低版本、linux deb depends），**没有 `bundle.windows.certificateThumbprint`/signtool 配置**；
   - 注入的 `TAURI_SIGNING_PRIVATE_KEY`/`PASSWORD`/`PUBKEY`（release.yml:202-204，缺失即 fail-closed :205-207；构建步注入 :247-248）是 **Tauri updater 的 minisign 私钥**，不是 Authenticode 代码签名证书；
   - 生成 updater manifest 并 `--require-signature`（:251-253）；单腿验签在 Windows 上显式 defer 到 release job（:255-259 注释 "minisign is unavailable on Windows"）；
   - release job 在 Linux 上对 updater 归档做 minisign 验签（:350-357），**不验证 .exe/.msi 的 Authenticode**。
3. **准备好但未接线的签名脚本** `scripts/win-sign.ps1`：
   - 支持 `--CertPath/--CertPassword/--TimestampUrl`，无证书时默认 **exit 3 失败**（fail-closed），`-AllowUnsigned` 才放行；签名后 `signtool verify /pa`；
   - **全仓 grep 零 workflow 引用**（仅脚本自身定义）。
4. **无证书降级路径**：当前实际降级 = **静默产出未签名 NSIS/MSI 并标"构建成功"**（windows-installer.yml:66-68 无签名步骤即成功；release 链 minisign 签名成功即认为 desktop 产物就绪）。这不是显式的 `-AllowUnsigned` 降级，而是"没有 OS 签名环节"的隐性降级（C-05）。

### 5.2 macOS 链（现状：手动链 ad-hoc，release 链无 Developer ID/公证）

1. **手动内部链** `.github/workflows/macos-installer.yml`（仅 dispatch，:11-12，timeout 120min :30）：
   - `--target universal-apple-darwin`（:113）构建 x86_64+arm64；
   - **ad-hoc 签名** `codesign --force --deep --sign - "$APP"`（:139），验证步 `codesign --verify ... || true`（:141）**仅信息性、不阻断**；
   - 重建 DMG 并 ad-hoc 签名（:143-169）；
   - 证据 `SIGNING.txt`/`LIPO.txt`（:171-214），其中 :199 明示 "NOT signed with a Developer ID and NOT notarized by Apple"；`lipo -info/-archs` 仅记录（:205-214）无断言；
   - 打包 `.app.tar.gz` 并 `shasum -a 256` 生成 `SHA256SUMS`（:216-232），无校验；
   - **健康门** `scripts/mac-verify.sh`（:238-242）：断言 lipo 双架构（mac-verify.sh:91-95）、ad-hoc 签名（:105-110）、`hdiutil verify`、前端资源内嵌；`mac-config-check.sh` 为**非致命**只读检查（macos-installer.yml:244-246；脚本头注释明示 exit 0）。
2. **release 主链** `release.yml` macos-aarch64 腿（:191-192 `bundles: app,dmg`）：
   - 同一 `tauri.release.override.json`，**无 `bundle.macOS.signingIdentity`/`notarization` 配置**；Tauri 在无签名身份时产出未签名 .app/.dmg；
   - 同样只做 minisign updater 签名（:251-253,350-357）；**不跑 mac-verify、不做 lipo 断言、不做公证**（C-06/C-07）。
3. **准备好但未接线的签名脚本** `scripts/mac-sign-notarize.sh`：
   - 完整链：导入 Developer ID 证书 → `codesign --options runtime` → `notarytool submit --wait` → `stapler staple` → `spctl --assess`；缺证书/密钥时 fail-closed（非零退出）；
   - **全仓 grep 零 workflow 引用**。
4. **无证书降级路径**：手动链显式 ad-hoc（内部测试，workflow 头注释 :3 声明"未公证"）；release 链则是**无 OS 签名的隐性降级**，且 release job 的 `--require-clean`（release.yml:423，仅 PUBLISH=true）只检查 minisign `signature` 字段（make_release_manifest.py:281），不检查 Developer ID/公证。

### 5.3 产物哈希闭环

| 产物类别 | 生成处 | CI 内校验处 | 闭环状态 |
|---|---|---|---|
| updater 归档（.nsis.zip/.app.tar.gz 等）+ `.sig` | release.yml:251-253（make_update_manifest.py） | release.yml:350-357 下载后重算 sha256 + minisign 验签 + 三平台清单合并 + 版本比对 | **闭环 [已具备]**（仅 updater 归档） |
| 原始 Windows .exe/.msi | windows-installer.yml:73-81（SHA256SUMS.txt）；release.yml:430 上传 | 无回读校验 | **未闭环**（C-08） |
| 原始 macOS .dmg/.app | macos-installer.yml:230（SHA256SUMS）；release.yml:430 上传 | 无回读校验 | **未闭环**（C-08） |
| Linux .deb/.AppImage | release.yml desktop-release linux 腿 | 随 updater manifest 哈希（归档）；原始包无独立校验 | 部分闭环 |
| release-manifest.json | release.yml:418-423（make_release_manifest.py） | `--require-clean` 仅 PUBLISH 时（:423）；dry-run 可产出带 blocker 的 manifest 且 exit 0（make_release_manifest.py:368） | 发布时闭环，dry-run 不阻断（设计） |

### 5.4 universal lipo 校验

- 手动链：`macos-installer.yml:205-214` 记录 `lipo -info`/`-archs`（**无断言**）；真正断言在 `scripts/mac-verify.sh:91-95`（`lipo -archs` 必须同时含 `x86_64` 与 `arm64`，否则 exit 1），由 macos-installer.yml:242 调用——**[已具备] 但仅手动链**。
- release 链：`release.yml` desktop-release macos 腿**不调用 mac-verify.sh**，无 lipo 断言（C-07）。
- 注意：release 矩阵 macos 腿平台键为 `macos-aarch64`（release.yml:191），构建目标是 `aarch64-apple-darwin`（非 universal）；universal 构建只存在于手动 macos-installer.yml:113。**release 主链当前不产出 universal 二进制**，与"universal lipo 校验"的发布预期存在链路错位（C-16）。

---

## 6. 版本一致性专节

### 6.1 六源当前值（基线 9fe3a6d，均为 0.4.3）

| # | 源 | 位置 | 当前值 | CI 一致性检查 |
|---|---|---|---|---|
| 1 | Windows/Linux 壳配置 | `ui/src-tauri/tauri.conf.json:4` | 0.4.3 | 是（test_release_version.py:42） |
| 2 | macOS 壳配置 | `ui/src-tauri/tauri.macos.conf.json:4` | 0.4.3 | 是（:43） |
| 3 | 前端包 | `apps/desktop-web/package.json:3` | 0.4.3 | 是（:44） |
| 4a | 前端 lock 根版本 | `apps/desktop-web/package-lock.json:3` | 0.4.3 | 是（:45） |
| 4b | 前端 lock `packages[""]` | `apps/desktop-web/package-lock.json:9` | 0.4.3 | 是（:46） |
| 5 | Rust 壳 Cargo.toml | `ui/src-tauri/Cargo.toml:3`（`name="wxlike-ui"` 在 :2） | 0.4.3 | **否（C-09）** |
| 6 | Rust 壳 Cargo.lock | `ui/src-tauri/Cargo.lock:9120-9121`（`name="wxlike-ui"`） | 0.4.3 | **否（C-09）** |

> 说明：根 `Cargo.lock`（workspace）中**没有** `wxlike-ui` 包（`grep -c` = 0）；桌面壳是独立 workspace `ui/src-tauri/Cargo.lock`。任务提示的"Cargo.lock 的 wxlike-ui"即指 `ui/src-tauri/Cargo.lock:9120`。

### 6.2 CI 检查与 bump 流程

- **一致性测试**：`ci/jobs/tests/test_release_version.py:40-53`（`test_all_version_sources_agree`）比对上述 1-4b 共 5 个值；`:55-57` 校验 semver 格式；`:59-67` 校验两个 installer workflow 的 artifact 名从 `artifact_meta` 步骤派生（禁止写死版本）；`:69-78` 扫描 `.github/` 内残留 `0.3.0` 硬编码。
- **执行位置**：该测试随 `python -m unittest discover -s ci/jobs/tests` 在 **audit job** 运行（ci.yml:504-505），而 audit 仅在 `rust||ci` 时触发（ci.yml:442）——**版本 bump PR 改 `ui/src-tauri/tauri.conf.json` 时 `rust=false/ci=false`，audit 被跳过，版本测试不跑**（C-10 叠加 C-09）。
- **release 侧兜底**：release 输入 `version` 与 desktop manifest 版本在 release job 合并时比对（release.yml:355，`data.get("version") != sys.argv[1]` 即失败）；desktop-release 构建步从 tauri.conf.json 读版本（release.yml:253）。但这是**构建后**校验，且不覆盖 Cargo 源。
- **bump 流程**：**无脚本**（全仓 `find -iname "*bump*"` 无版本 bump 工具；`scripts/` 下无 bump-version）。0.4.3 bump 提交 `9fe3a6d` 手动同时改了 6 个文件：`apps/desktop-web/package-lock.json`、`apps/desktop-web/package.json`、`ui/src-tauri/Cargo.lock`、`ui/src-tauri/Cargo.toml`、`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/tauri.macos.conf.json`（`git show --stat 9fe3a6d` 实测）。
- **release_meta.py**：`ci/jobs/release/release_meta.py` 仅校验输入 semver（`resolve_version`），支持 `refs/tags/v*` 解析（:58-60）但当前 release.yml 无 tag 触发，该分支不可达；`publication_mode` 的 `event_name=='push'` 分支（:63-64）同样因无 push 触发而不可达（C-17）。

---

## 7. 测试分层现状表

| 层 | 位置 | 覆盖内容 | 是否只测 mock | 缺口 |
|---|---|---|---|---|
| Rust 单元/工作区测试 | `cargo test --locked`（test job，ci.yml:92-123，按变更包 `--manifest-path`）；`ui/src-tauri` 壳测试（desktop job，ci.yml:942-998） | 域逻辑、Tauri 命令、catalog 漂移、secret 转发等 | 否（真实 crate 单测；部分用内存 SQLite/mock 端口） | quick 层按包测试，根 Cargo.toml/lock 变更才全量（select_targets.py:132-145）；本机缺 clippy/webkit 无法复现 |
| CI-of-CI 控制面单测 | `ci/jobs/tests/`（18 个文件、**218 个 test 方法**，test_ci.py 100 个） | gate 聚合、select 分类、compose 生成、pin 策略、release 证据/manifest、版本、退役台账、guard 脚本 | 否：GateTest 用子进程跑真实 `gate.py`（test_ci.py:450-453）；多数为 stdlib 真实脚本断言 | 仅 audit job 跑（ci.yml:504-505），UI-only PR 跳过（C-10）；1 个用例依赖 cargo PATH（C-18） |
| 契约测试 | contract job（ci.yml:417-436）；`ci/jobs/contract/check_contracts.py`、`check_wire_variants.py`、`check_gaps.py`、`tools/codegen/generate.py --check` | JSON 契约解析、entry/action ID 唯一、seed↔registry 映射、bincode 变体顺序、代码生成过期检查 | 否（静态契约 + 生成物一致性） | 仅 `contract||rust` 触发（ci.yml:421）；UI-only PR 跳过 |
| 服务端 E2E | e2e job（ci.yml:1096-1129）；`tests/e2e/ci.sh` + `tests/e2e/run.py` + `tests/fault/run.py` | 真实 `wxlike-server` 进程（临时 SQLite、HTTP/QUIC、`WXLIKE_MQ=memory`）：happy/错误/超时/同库重启恢复、privileges/migration 故障套件；产出 e2e-evidence | **否**（真实进程 + 真实 HTTP，harness Client；MQ 为内存实现、DB 为 SQLite，非生产拓扑） | 内存 MQ + SQLite 与生产 PG/外部 MQ 有差距；PG 仓库测试在 pg-migration job 的 `#[ignore]` 用例（README:27） |
| 性能/容量 | performance job（ci.yml:1131-1155）；`tests/perf/run.py` + `ci/jobs/performance/budgets.json` | 真实 server、16 并发/400 请求，p95 预算（health 300ms、send 1500ms、history 800ms、错误率 0、≥20 rps） | 否（真实进程，debug build + SQLite + 共享 ubuntu runner） | 预算基于共享 runner/debug，容量波动可能误报；无趋势历史存储（evidence artifact 14 天） |
| 迁移测试 | pg-migration job（ci.yml:266-376） | postgres:19 服务容器，M010-M024 DDL 两次幂等、110 表普查、空库全量导入、SQLite→COPY→摘要→续跑、pg_restore 演练、`#[ignore]` PG repo 测试 | 否（真实 PG 容器） | 只证 DDL/导入/恢复在稳定 PG 成立，不代表 51 个旧 SQLite repo 已切 PG（README:27 自认） |
| 容器镜像/冒烟 | image job（ci.yml）；`containers/server/verify-image.sh`、`smoke.sh`（#683 起 admin 嵌入 server 镜像，独立 adminx 镜像/`containers/admin/` 冒烟已删除）；ingest-image job | 非 root/只读/secret 检查、起真实 server 登录→发消息→重启恢复、SBOM、Trivy | 否（真实 docker build/run） | Trivy `exit-code:0` + `--fail-on none` 不阻断（C-11）；ingest-image 不进 gate（C-01） |
| 安全回归 | security.yml regression（:88-115）；`tests/security/Cargo.toml`（abuse/authorization/fuzz/sandbox/sweep/web） | 鉴权矩阵、滥用、解码、fuzz（默认 2000 次；schedule 事件 200000 次，2026-12-14 起随每日 schedule 可达）、沙箱、web 安全 | 否（真实 Rust 测试 + fuzz） | **PR 不跑**（无 pull_request 触发，C-12）；release/manual + 每日 schedule 触发（C-17 已由 `ci/security-daily-schedule` 收敛） |
| 依赖公告 | audit.yml cargo-audit（:24-41，3 个 lockfile）；ci.yml audit job 内 cargo deny/audit（ci.yml:488-493） | RustSec 公告、cargo deny advisories/bans/sources（许可证闸已删除，audit.yml:10） | 否 | audit.yml 仅 release/manual；ci audit job 仅 rust/ci（C-10） |
| 桌面打包/更新签名 | desktop job（ci.yml:942-998）；desktop-package job（:1000-1094）；`check_updater.py --self-test`（:997） | Tauri 命令测试、三平台打包、updater 签名负例、per-platform manifest + 哈希 | 部分（打包在 runner 真实执行；签名负例用 minisign 真实验签） | OS 级签名/公证缺失（C-05/C-06）；release 主链与手动 installer 链重复（C-16） |
| 前端单测 | web-v2 job（ci.yml:378-415）；`apps/desktop-web/src/**/*.test.{ts,tsx}`（27 个测试文件，12 个含 `vi.mock/jest.mock/mock(`） | React/Vite 组件、窗口尺寸、mini-sdk 契约对等 | **部分 mock**：约 12/27 测试文件含 mock 调用（grep 实测）；Tauri `invoke` 等边界通常 mock，未逐断言核实 mock 覆盖率 | 前端测试在 PR 仅 ui 变更时跑（web-v2 条件 ui，ci.yml:382）；无浏览器 E2E（wasm-browser 仅覆盖 client-web wasm） |
| 移动端 | mobile-android/mobile-ios job（ci.yml:831-940，非门禁）；android/ios/flutter 退役（if:false） | 原生 Kotlin/Swift shell 自检（步骤内）；Flutter 构建/APK 证据已退役 | 部分（shell 冒烟，非完整设备测试） | mobile-support.json `supported=false`；无真机证据（known-gaps MOBILE-DEVICE-EVIDENCE open）；不进 gate（C-01） |
| 发布证据契约 | `ci/jobs/contract/check_release_evidence.py`、`check_delivery_checksums.py`；`ci/jobs/release/check_release_evidence.py`；test_release_evidence.py（3 测试） | 证据不得引用设计原型、checksum 按 committed blob 校验、manifest 完整性 | 否（静态/契约） | 人工评审证据 `security/release-reviews/evidence/*.json` 与 CI manifest 未自动绑定（C-14） |

**"只测 mock"专项结论**：服务端 E2E/性能/迁移/镜像/安全回归均启动真实进程或容器（非 mock）；CI-of-CI 测试通过子进程跑真实脚本；主要 mock 集中在前端组件测试（约 12/27 文件含 mock）与移动端 shell 冒烟。未发现"整条流水线只测 mock 却宣称覆盖"的情况，但前端 mock 比例与 Tauri 桥接的真实集成测试缺口**[未逐一核实]**（本次只读审计未展开 `apps/desktop-web` 测试断言）。

---

## 8. 可靠性专节（runner 容量 / matrix / cache / 超时 / 并发）

### 8.1 已观测的容量取消事实（gh api 只读，2026-12-11）

| run | 事件/分支 | 结果 | 取消/重试证据 |
|---|---|---|---|
| 48586128415 | pull_request `r43/win@2bb28c5` | success attempt1 | 10 success / 19 skipped，无取消（26min） |
| 48591986318 | workflow_dispatch `main@9fe3a6d` | **attempt1 红 → attempt2 绿** | attempt1 `native (macos-latest)` **cancelled** 16:23:03→16:38:05（job 149314268592：`runner_id=0, runner_name="", steps=[]`，即**从未分配 runner**）；`gate` failure 16:45:12→16:45:19；attempt2 30 success/3 skipped（16:22:52→17:18:06，56min） |
| 48591994808 | workflow_dispatch `main@9fe3a6d` | **attempt3 绿** | attempt1 cancelled 16:22:56→16:37:58、attempt2 cancelled 16:42:21→16:57:23（均约 15min、`runner_id=0`）；attempt3 success 17:10:39→17:28:56 |
| 48592004389 | workflow_dispatch `main@9fe3a6d` | success attempt1 | windows-installer 6.5min |
| 48533244623 | workflow_dispatch `main@5721162` | success attempt1 | **API 实测 attempt1 全 job success**（native macos 11:13:59→11:25:57，gate 11:42:54）；与任务提示"attempt1 被容量取消"**不符**，如实记录：该 run id 未见取消 |

> 归因边界：actions API 不暴露取消 actor/原因（`runner_id=0/steps=[]` 证明 job 未被调度执行，但无法区分 GitHub 容量排队取消、人工取消或并发组取消；审计日志需 admin 权限，本次 token 未验证）。**可证的是架构后果**：`gate.py:31,149` 把 `cancelled` 当失败 → gate 红 → 必须人工 rerun；macOS 腿/安装器在 0.4.3 发布窗口连续触发该路径。`docs/ci-triggers.md:155-172` 已自认 PR 静态 macos 腿"易被 runner 争用取消"。

### 8.2 matrix 规模

- ci.yml full tier（dispatch/main）：`test` 3 腿 + `native` 3 腿（`fromJSON(platforms)`，ci.yml:96,128）+ `desktop-package` 静态 3 腿（:1009-1018）= 9 个矩阵实例，加 18 个单例 ≈ **33 个 job 实例**（与 48591986318 attempt1 `jobs=33` 一致）。
- PR 粗粒度：test/native 收窄 2 腿，但 desktop-package 仍静态 3 腿（含 macos），PR 实例数 ≈ 27 + 额外矩阵腿。
- release.yml desktop-release 3 腿（:182-192），与 ci.yml desktop-package 重复构建同一套三平台打包（C-16）。
- 高成本腿集中在 macos/windows（native、test、desktop-package、macos-installer），正是容量紧张与取消高发区。

### 8.3 cache 现状（ci/jobs/README.md:108-167 有完整取舍记录）

- Rust cache 按用途分 key（clippy/test/native/doc/wasm/coverage/desktop/android/ios/e2e/performance），**key 不含 `hashFiles('Cargo.lock')`** 且关闭 rust-cache 自身环境哈希（README:114-120），为规避 10GB 仓库 cache 配额（实测 13.2GB 残留导致驱逐）；代价是依赖变更不换 key、每次重建增量。
- 7 个 job 刻意不缓存 target（perf/e2e/wasm/clippy/doc/flutter/security-regression，README:149-160）；desktop 曾移除缓存后回退（163s→440s，README:157-160）。
- 镜像层 cache 用 `mode=min`（ci.yml:627-628,647-648,703-704）；Node cache 用 `apps/desktop-web/package-lock.json`（README:164）；Flutter SDK 不缓存（README:139-148）。
- 风险：cache 配额与 macos/windows runner 容量是两个独立瓶颈；cache 驱逐会拉长关键路径（test windows ~20min，README:155）。

### 8.4 超时

- **ci.yml 全部 job 无 `timeout-minutes`**（全仓 grep 无 ci.yml 命中），使用 GitHub 默认 **360 分钟**；挂死/排队异常会长期占用 runner 与并发槽。
- release.yml 仅 quality-gate 设 10min（:278）；`release`、`desktop-release`、`ci-gate`、`security-gate`、`audit-gate` 无超时。
- 独立 workflow：windows-installer 60min（:21）、macos-installer 120min（:30）、mobile-apk 60min（:30）；security 各 job 5/10/45/15/5/10min（security.yml:28,59,81,109,131,161）；audit.yml 无超时。

### 8.5 并发组

- ci.yml：`ci-${{workflow}}-${{ref}}` + `cancel-in-progress: true`（:17-19）——同一 PR 连续 push 取消旧 run（合理），但 workflow_dispatch on main 与 PR ref 不同组，不会互斥；被取消原因在 UI 上与容量取消混淆。
- release.yml：`release-${{ref}}` + **`cancel-in-progress: false`**（:22-24）——发布不被新 dispatch 取消（[已具备]）。
- windows/macos-installer、security、audit、mobile-apk 均 `cancel-in-progress: true`（windows-installer.yml:11-13；macos-installer.yml:17-19；security.yml:15-17；audit.yml:20-22；mobile-apk.yml:16-18）。
- 风险：macos-installer 两次 attempt 各约 15min 被取消，若由并发组 cancel 导致，则 `cancel-in-progress:true` 与"手动 rerun"叠加会反复取消；需在日志/审计日志区分取消来源（C-04/C-13）。

### 8.6 "被取消当失败 → 手动 rerun"的架构级替代方案

**原则**：`cancelled`（基础设施/容量/并发）与 `failure`（测试/构建失败）必须在 gate 语义与恢复流程上分离；fail-closed 不能放松（取消仍应阻断合并），但恢复应自动化、可观测、不依赖人工值守。

1. **取消原因分类与自动重试**：
   - gate.py 维持 `cancelled/abandoned → 红`（正确性），但在 gate 报告中区分 `failure` 与 `cancelled`（读取 `needs.*.result` 与 job 结论），对 `cancelled` 给出"基础设施取消，可安全重试"的明确信号。
   - 对**基础设施类取消**（runner 未分配/容量/超时前取消，如 `runner_id=0`）配置自动重试：GitHub Actions 无原生"取消自动 rerun"，可用一个轻量 `workflow_run`/`workflow_dispatch` 守卫或第三方 retry action（仅在结论为 cancelled 且非并发取代时触发 `rerun-failed-jobs`），重试次数上限（如 2 次）+ 退避，避免无限重试。
   - 对**并发取代取消**（`cancel-in-progress:true` 导致的 superseded run）不应触发重试（新 run 已在跑）；通过 concurrency group 与 run 来源标记区分。
2. **容量与 matrix 瘦身**：
   - PR tier 去掉静态 macos `desktop-package` 腿（落地未合入的 `ci-pr-tier-proper.patch`，C-03），PR 仅 linux+windows 打包，macOS 打包放到 main-dispatch/nightly/release（`docs/ci-triggers.md:155-172,174-205`）。
   - matrix 启用 `fail-fast: false` 并按 OS 分片，使单腿容量取消不致整体 attempt 作废；gate 仍聚合所有腿结果。
   - 评估 macOS/windows 专用 runner 或容量预留（self-hosted / larger runner），把发布关键路径（desktop-release、macos-installer）与 PR 快车道隔离。
3. **超时与排队治理**：
   - 为 ci.yml 每个 job 设与实测耗时匹配的 `timeout-minutes`（如 test/native/desktop-package 60-90min，轻量 job 15-30min），避免 360min 默认占用。
   - 增加 queued/runner 等待时长指标与告警（`jobs` API 的 `started_at-created_at`），容量逼近阈值时提前告警而非发布时才发现。
4. **发布可靠性**：
   - release.yml 已 `cancel-in-progress:false`（[已具备]）；进一步把 desktop-release 三腿与 release job 做成"失败腿自动重跑、成功腿复用 artifact"，避免一条 macos 腿取消导致整轮发布重来（artifact 已上传的腿可跳过）。
   - 发布前自动跑 main full gate（ci-gate 已在 release.yml:269-273 调用），但应把 ci-gate run id 写入 release-manifest（C-14），形成"验证 run → 发布 run → 产物 sha256 → 签名"的自动证据链。
5. **流程替代**：把"手动 rerun"从规程降级为兜底——自动重试 + 容量告警 + 发布腿复用；人工只处理自动重试耗尽后的真实失败。

---

## 9. 本域目标架构提案

### 9.1 gate 分层重设计

1. **必检集（PR 快车道，硬门禁）**：`select`、`fmt`、`clippy`（变更包）、`test`（变更包，linux+windows）、`contract`、`ui`、`web-v2`、`desktop`（Tauri 命令测试）、`gate`。这些 job 结果必须 success；skip 仅允许路径选路/退役台账（沿用 gate.py 现有机制）。
2. **条件门禁（按域/按事件）**：
   - `native`/`doc`/`wasm`/`wasm-browser`/`coverage`/`unwrap`/`pg-migration`/`e2e`/`performance`/`image`/`desktop-package`：rust/desktop/ui 域命中且 full_tier 时运行；PR 粗粒度下 desktop-package 仅 linux+windows（macOS 移到 nightly/main-dispatch）。
   - `audit`（CI-of-CI 测试、compose、pins、quality-gate、版本一致性）改为 **rust||ci||ui||desktop** 都跑轻量子集，避免 UI PR 跳过控制面（C-10）。
3. **nightly/full 分离**：
   - **nightly（schedule，需重新启用触发器并显式登记）**：三平台全量 test/native/desktop-package、e2e、performance、pg-migration、image（含 Trivy 阻断阈值）、security regression/fuzz、cargo audit；结果发 issue/摘要，不阻塞 PR。
   - **release/full（workflow_call + dispatch）**：release.yml 现有 ci-gate/security-gate/audit-gate/desktop-release 全量，且 release job 强制签名/哈希/证据闭环。
   - **PR 快车道**：只跑必检集 + 命中域的条件门禁，macOS 打包与长耗时 E2E/性能不进 PR 关键路径。
4. **gate 可见性补全**：`ingest-image`/`mobile-android`/`mobile-ios` 要么进 gate.needs（若要阻断），要么在 job 名与 README 显式标注"非门禁冒烟"并从 gate 报告中排除误导（C-01）。

### 9.2 产物与证据自动化

- 发布链统一为一条 matrix（linux/windows/macos），替代 release.yml 与独立 installer workflow 的重复构建（C-16）；独立 workflow 仅保留为手动重跑入口并标注 internal。
- 所有上传资产（含原始 .exe/.msi/.dmg/.deb/.AppImage）生成 SHA256SUMS，release job 上传后回算校验并把摘要写入 release-manifest（C-08）。
- release-manifest 自动绑定：ci-gate/security-gate/audit-gate/desktop-release 的 run id、commit、artifact sha256、minisign 签名、OS 签名/公证票据、SBOM、gaps 结论（C-14）；`--require-clean` 对 PUBLISH 强制，dry-run 明确标记 `dry_run=true`。
- 人工评审证据（security/release-reviews/evidence）通过 schema 字段与 release run id/manifest sha256 绑定，避免手工整理。

### 9.3 版本单一真值

- 选定一个真值源（建议 `ui/src-tauri/tauri.conf.json` 或 `apps/desktop-web/package.json`），其余 5 源由 `scripts/bump-version.sh` 原子生成/校验；扩展 test_release_version.py 覆盖 Cargo.toml 与 ui/src-tauri/Cargo.lock（C-09）。
- release 输入版本在构建前与真值源比对（而非构建后 release.yml:355）；tag 由版本号自动创建并与 manifest 互锁。

### 9.4 测试金字塔

- **底层（快、多）**：Rust 变更包单测、CI-of-CI Python 测试、前端组件测试（减少无断言 mock）、契约/代码生成检查。
- **中层（PR/nightly）**：native 三平台编译、desktop Tauri 命令测试、web-v2 build/test、pg-migration、镜像构建与冒烟。
- **顶层（release/nightly）**：真实 server E2E + 故障/重启、性能预算、安全回归/fuzz、cargo audit、Trivy 阻断、三平台安装包签名/公证/哈希、升级负例。
- 明确"只测 mock"边界：前端 Tauri 桥接增加少量真实集成测试；移动端在 supported=false 期间不占 PR 容量（C-19）。

### 9.5 签名与降级策略

- **Windows**：release 主链接入 `scripts/win-sign.ps1`（证书 secret + 时间戳 + signtool verify）；无证书时**显式** `--allow-unsigned` 且 manifest 标 `unsigned=true`、release 门禁阻断对外发布（C-05）。
- **macOS**：release 主链接入 `scripts/mac-sign-notarize.sh`（Developer ID + notarytool + staple + spctl），并强制 mac-verify.sh（lipo 双架构 + 签名 + hdiutil）；手动 ad-hoc 链隔离为 internal 诊断（C-06/C-07）。
- **升级签名**：保留现有 minisign updater 闭环（release.yml:350-357），OS 签名与 updater 签名分别记录、分别校验。
- **降级原则**：任何"无签名/无公证/无哈希"的产物必须在 manifest 与 Release 页面显式标注，且不得进入 `--require-clean` 的正式发布。

### 9.6 yaml 结构草案（文字描述，不写文件）

```yaml
# .github/workflows/ci.yml（目标形态，仅结构草案；需 workflow scope 才能落盘）
on:
  pull_request: {}
  workflow_dispatch: {}
  workflow_call: {}
  schedule:
    - cron: "0 18 * * *"        # nightly 全量（需显式启用并登记）
  # push: main 是否启用取决于 C-02 决策；若启用须同步 test_ci.py:349-354

concurrency:
  group: ci-${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: true       # PR 取代取消保留；nightly/release 用独立 group

jobs:
  select: { ... 输出 tier/platforms/域标志/nightly 标志 ... }
  # 必检集（PR 快车道）
  fmt:      { if: rust, timeout-minutes: 15 }
  clippy:   { if: rust, timeout-minutes: 30 }
  test:     { if: rust, matrix: fromJSON(platforms), timeout-minutes: 60 }
  contract: { if: contract || rust, timeout-minutes: 15 }
  ui:       { if: ui || desktop, timeout-minutes: 15 }
  web-v2:   { if: ui, timeout-minutes: 30 }
  desktop:  { if: (desktop||ui) && full_tier, timeout-minutes: 45 }
  audit-lite: { if: rust || ci || ui || desktop,   # 修复 C-10
                steps: [版本一致性, compose --check-live, check_pins, quality-gate --diff] }
  # 条件门禁（full_tier 或 nightly）
  native:          { if: rust && full_tier, timeout-minutes: 60 }
  doc/wasm/...:     { if: rust && full_tier, timeout-minutes: 30 }
  desktop-package:  { if: (desktop||ui) && full_tier,
                      matrix: PR=[linux,windows] / nightly+release=[linux,windows,macos] }
  e2e/performance/pg-migration/image: { if: (rust||ci) && full_tier, timeout-minutes: 60 }
  # 非门禁冒烟（显式标注，不进 gate.needs）
  mobile-android/mobile-ios: { if: mobile && full_tier,  # 修复 C-19
                               name: "... (non-blocking smoke)" }
  gate:
    if: always()
    needs: [必检集 + 条件门禁中本次应运行者]   # 与 required-checks.json 同步
    steps: [gate.py, 区分 failure/cancelled 报告, 基础设施取消自动重试触发]

# .github/workflows/release.yml（目标形态）
on:
  workflow_dispatch: { inputs: { version, publish, force_rerun_failed } }
concurrency: { group: release-${{ github.ref }}, cancel-in-progress: false }
jobs:
  ci-gate:        { uses: ./.github/workflows/ci.yml, secrets: inherit }
  security-gate:  { uses: ./.github/workflows/security.yml }
  audit-gate:     { uses: ./.github/workflows/audit.yml }
  desktop-release:
    matrix: { platform: [linux, windows, macos-aarch64] }
    environment: production-release
    steps:
      - build (tauri.release.override.json)
      - windows: win-sign.ps1（证书 secret，fail-closed）
      - macos:  mac-sign-notarize.sh + mac-verify.sh（lipo/公证）
      - updater manifest + minisign --require-signature
  release:
    needs: [ci-gate, security-gate, audit-gate, desktop-release]
    if: always() && 全部 success
    steps:
      - 下载全部 desktop 产物（含原始安装包）
      - 回算全部资产 SHA256SUMS + minisign 验签 + OS 签名/公证校验
      - 捕获 ci/security/audit/desktop run id 写入 release-manifest
      - make_release_manifest.py --published --require-clean（PUBLISH）
      - gh release create v$VERSION --target $GITHUB_SHA
```

> 落地约束（跨域）：`.github/workflows/**` 推送需要 `workflow` scope（当前 token 无，docs/ci-triggers.md:215-223 实测被拒）；ci.yml/release.yml 是 compose 生成产物，改 workflow 必须同步 `ci/jobs/workflows/*.workflow.yml` 源 + `ci/jobs/*/job.yml` 片段 + `python3 ci/jobs/compose.py --output-dir ci/jobs/generated` + 同步 `.github/workflows/`，并通过 `compose.py --check --check-live`（ci.yml:501-502）。

---

## 10. 跨域接口事实（影响工程侧 PR 改代码/配置的点）

> 以下均需在**工程侧 PR** 中修改代码/配置才能闭环；本审计只读，未做任何改动。

1. **workflow scope 与生成链**：任何 `.github/workflows/**` 改动当前无法用现有 token 推送（docs/ci-triggers.md:215-223）；且 ci.yml/release.yml 由 `ci/jobs/compose.py` 从 `ci/jobs/workflows/*.workflow.yml` + `ci/jobs/*/job.yml` 生成，必须改源并重新生成，否则 `compose --check --check-live` 红（ci.yml:502-503；ci/jobs/README.md:195-231）。
2. **push main 决策联动测试**：若启用 `push: main`（合入 ci-push-main-trigger.patch），必须同步修改 `ci/jobs/tests/test_ci.py:349-354`（当前断言 `push` 不存在）、`ci/jobs/workflows/ci.workflow.yml` 源 `on:`、重新生成，并更新 docs/ci-triggers.md 第 1/4 节（C-02/C-03）。
3. **gate 集合变更**：把 `ingest-image`/`mobile-android`/`mobile-ios` 纳入 gate 需同时改 `.github/workflows/ci.yml:565-588`（gate.needs）、`ci/jobs/policy/required-checks.json`、`ci/jobs/build/gate.py` 映射与 `test_ci.py` GateTest；反之若确认非门禁，需在 job 名/README 显式标注（C-01）。
4. **audit 触发条件**：修复 UI PR 跳过控制面（C-10）需改 `ci/jobs/workflows/ci.workflow.yml` 或 audit 片段的 `if`（ci.yml:442 对应 `ci/jobs/audit/job.yml`），并补 select_targets 输出与 gate.py 镜像判定、test_ci.py 用例。
5. **版本一致性**：扩展 `ci/jobs/tests/test_release_version.py:40-53` 覆盖 `ui/src-tauri/Cargo.toml` 与 `ui/src-tauri/Cargo.lock`；新增 `scripts/bump-version.sh`（或等价单一真值生成器）并在 release.yml 构建前加版本比对（C-09）。
6. **Windows/macOS 签名接线**：在 `release.yml` desktop-release 矩阵（源 `ci/jobs/desktop-release/job.yml`）接入 `scripts/win-sign.ps1`、`scripts/mac-sign-notarize.sh`、`scripts/mac-verify.sh`；在 `production-release` 环境配置证书/公证 secret（本次 `gh api actions/secrets`  repo 级列表为空、environment secrets 无权限验证，**[未验证]** 是否已有 `WINDOWS_CERT_*`/`APPLE_*`/`TAURI_SIGNING_*`）；release job 增加 Authenticode/notarization 校验（C-05/C-06/C-07）。
7. **原始安装包哈希**：release job（源 `ci/jobs/release/job.yml`，release.yml:350-357 一带）增加对 `.exe/.msi/.dmg/.deb/.AppImage` 的回算校验；windows/macos 手动 workflow 的 SHA256SUMS 增加消费步骤或明确标注仅诊断（C-08/C-16）。
8. **image 扫描门禁**：改 `ci/jobs/server/job.yml:67,70`（live ci.yml:671,674）的 `exit-code`/`--fail-on`，并先在 `ci/jobs/policy/known-gaps.json` OPS-IMAGE-SCAN-GATE 登记 baseline 与豁免（C-11）。
9. **可靠性配置**：为 ci.yml 各 job 补 `timeout-minutes`（改片段）、调整 matrix 与并发组、引入取消自动重试（新增 workflow/脚本，需 workflow scope）；macOS 容量方案需 runner/基础设施侧配合（C-04/C-13）。
10. **证据链自动化**：release job 捕获上游 gate run id 并扩展 `ci/jobs/release/make_release_manifest.py` schema（:220-223,329）；`security/release-reviews/evidence` 评审证据与 manifest 绑定（C-14）。
11. **quality-gate 规则**：`--diff --slack 5`（ci.yml:471）的 slack 作用域若要收窄到文件行数，需改 `scripts/quality-gate.py` 标量 ratchet 逻辑（:62-77,306-384,555-565）并补测试；新增重复代码检测已存在（dup_windows，:65），需在 PR 摘要展示（C-15）。
12. **死代码/注释清理**：删除或标注 select_targets.py:56-57 push 分支、security.yml:83 schedule 分支、release.yml mobile 退役路径（:28,110,359-365,423）、更新 security.yml:118-125 注释（C-12/C-17/C-20）。**2026-12-14 进展（`ci/security-daily-schedule`）**：security.yml 已启用每日 schedule，原 :83 schedule fuzz 分支转为可达；security.yml gate 注释（原 :118-125）已按新触发模型重写；select_targets push 分支与 release mobile 退役路径仍待处理。

---

## 附：证据索引与未验证项

### A. 只读 run 证据（`gh api repos/bear20252026/wxlike/actions/runs/<id>`，2026-12-11）

| run id | 事件/分支 | 结论 | 用途 |
|---|---|---|---|
| 48586128415 | pull_request `r43/win@2bb28c5` | success attempt1（10 success/19 skipped） | PR tier 与 19 skip 分类 |
| 48591986318 | workflow_dispatch `main@9fe3a6d` | attempt1 failure（native macos cancelled）→ attempt2 success（30/3） | 容量取消→手动 rerun |
| 48592004389 | workflow_dispatch `main@9fe3a6d` | success attempt1 | windows-installer 手动链 |
| 48591994808 | workflow_dispatch `main@9fe3a6d` | attempt1/2 cancelled → attempt3 success | macOS 安装器容量取消 |
| 48533244623 | workflow_dispatch `main@5721162` | success attempt1（API 实测无取消） | 与任务提示不符，如实记录 |

### B. 本地只读复跑

- `PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s ci/jobs/tests`：无 cargo PATH 时 218 tests / 1 failure（环境性）；`PATH=$HOME/.cargo/bin` 后 **Ran 218 tests ... OK (skipped=2)**。
- `git apply --check`：`ci-push-main-trigger.patch` 可干净应用（未合入）；`ci-pr-tier-proper.patch` 应用失败（基线漂移、已过期）。
- `diff -q .github/workflows/ci.yml ci/jobs/generated/ci.yml` = IDENTICAL；release.yml 同样 IDENTICAL（compose 链一致）。

### C. 未验证项（明确原因）

- **签名 secret 与 environment secrets**：`gh api actions/secrets` repo 级返回空；`production-release`/`mobile-release` 环境 secret 需 admin 权限，token 未验证；因此"release 时签名 key 是否配置"[未验证]，但代码路径显示 OS 签名脚本未接线（C-05/C-06）。
- **取消的精确 actor/原因**：actions API 不返回取消者与容量原因；`runner_id=0/steps=[]` 仅证明未调度，容量 vs 人工 vs 并发取消需 audit log（admin）。
- **前端测试 mock 覆盖率**：仅统计 12/27 测试文件含 mock 调用，未逐断言核实 mock 比例与真实桥接集成缺口。
- **release.yml 0.4.3 实际发布 run**：任务给定 run id 均为 ci 与独立 installer workflow；未提供 0.4.3 的 release.yml run id，故 release 主链签名/哈希/证据的实际运行结果[未验证]（代码静态审计 + 手动链 run 佐证）。
- **`security/release-reviews/evidence/latest.json` 与 CI manifest 的自动绑定**：未发现自动绑定代码，判定为人工整理（C-14），但未逐文件比对内容。

> 本审计全程只读：未修改任何 workflow/yaml/脚本/配置，未 commit/push，未 dispatch/rerun 任何 CI；仅执行 `gh api` GET 与本地只读测试/`git apply --check`（不写盘）。
