# WxLike 桌面端发布证据清单与缺口（`r2/signing`）

> **历史时点报告（非现行架构/计划）**：数字与结论属于当时快照；当前架构与计划以 [architecture/current-state.md](architecture/current-state.md) / [architecture/roadmap.md](architecture/roadmap.md) 为准。

> 基线：`f79cbe5`（`main`），分支 `r2/signing` 只新增文档与签名脚本，**不依赖**
> `r2/release` / `release/0.4.1-r2` 的 0.4.1 bump 与真实化改动。
> 本文如实区分“已存在的证据”与“尚未取得的证据”；**不把未签名/未公证/未真机闭环写成已完成**。
> 签名/公证 runbook 见 [`release-signing.md`](./release-signing.md)，CI 补丁见仓库外
> `deliverable-0.4.1/docs/patches/README.md`。

---

## 1. 现有证据链（仓库内生成逻辑 + 仓库外真机留存）

| # | 证据项 | 产生位置（`f79cbe5`） | 证明什么 | 局限 |
|---|---|---|---|---|
| 1 | **artifact 名含版本 + 短 sha** | macOS：`.github/workflows/macos-installer.yml:248-267`（`wxlike-macos-${version}-${short_sha}`，上传在 260-267）；Windows：`.github/workflows/windows-installer.yml:84-101`（`wxlike-windows-${version}-${shortSha}`，上传在 94-101） | 产物可按版本与提交追溯，artifact 名与 CI run 绑定。 | 命名可追溯 ≠ 签名可信；当前产物仍未签名/未公证。 |
| 2 | **`SHA256SUMS` / `SHA256SUMS.txt`** | macOS：`macos-installer.yml:216-236`（第 230 行 `shasum -a 256` 写 `SHA256SUMS`）；Windows：`windows-installer.yml:70-82`（第 81 行 `Set-Content SHA256SUMS.txt`） | 产物字节完整性（下载后可 `sha256sum -c` 比对）。 | 哈希只证明“字节未被篡改”，**不证明发布者身份**；未签名产物的哈希不能替代 Authenticode/Developer ID 签名。 |
| 3 | **`SIGNING.txt`** | macOS：`macos-installer.yml:171-204`（bundle 内生成，硬编码 ad-hoc 结论在 198-203）；真实样例：仓库外 `macos-ci-artifact/SIGNING.txt`（CI run 2026-12-08T10:46:19Z） | 记录 `codesign -dv --verbose=4` 输出：`flags=0x2(adhoc)`、`Signature=adhoc`、`TeamIdentifier=not set`（app 与 dmg 均如此）。 | 它证明的是“**没有** Developer ID、**没有**公证”；不是签名通过证据。补丁 `macos-signing.patch` 会把它改为动态派生真实状态。 |
| 4 | **`LIPO.txt`** | macOS：`macos-installer.yml:205-214`（`lipo -info` / `-archs` / `file`）；样例 `macos-ci-artifact/LIPO.txt` | 主二进制为 universal（`x86_64 arm64`），双架构随包发布。 | 仅架构证据，与签名/公证无关。 |
| 5 | **`mac-verify.sh` 输出** | 调用点 `macos-installer.yml:238-242`；脚本 `scripts/mac-verify.sh`（检查 .app/.dmg/.tar.gz 存在、主二进制 >5MB、lipo 双架构、`Signature=adhoc`、前端资源随包、`hdiutil verify`） | macOS 产物结构与 ad-hoc 签名完整性的只读健康检查，任一 FAIL 则 job 变红。 | 脚本第 100-110 行**硬断言 adhoc**；真签后需应用 `macos-signing.patch` 放宽为“adhoc 或 Developer ID”，否则误红。它不验证公证。 |
| 6 | **真机冒烟记录（仓库外交付目录）** | macOS：`deliverable-0.4.0-macos/evidence/MACOS-SMOKE.txt`（Mac Mini，macOS 27.0.1 arm64，2026-12-08）；Windows：`deliverable-0.4.0/evidence/WINDOWS-SMOKE.txt`（Win11 26300，admin=False，PowerShell 7.6.4）；步骤手册 `deliverable-0.4.0/docs/SMOKE.md` | macOS：dmg 挂载/安装/启动/卸载/重装四步真机通过，`codesign -v` valid on disk，`spctl -a -t exec → rejected`（预期 ad-hoc）；Windows：`msiexec /a` 管理安装解包 exit=0、`wxlike-ui.exe` 启动到真实扫码登录页（含 `smoke-app.png`）。 | 均为 **0.4.0 批次、未签名**；macOS 像素截图因 TCC 被拒（见缺口 6）；Windows 完整 MSI 注册安装/卸载因非管理员 1603 未闭环（见缺口 5）。 |

> 仓库内（`r2/signing`）目前只有生成上述证据的 **workflow 逻辑与脚本**；
> 实际 CI 产物与真机日志保存在仓库外 `deliverable-0.4.0*` / `macos-ci-artifact/` 目录，
> 未纳入 git。

---

## 2. 缺口清单（缺什么、阻塞类型、解锁输入）

| # | 缺口 | 当前状态（如实） | 阻塞类型 | 解锁所需输入 | 解锁后验证 |
|---|---|---|---|---|---|
| 1 | **macOS Developer ID 签名** | 仅 ad-hoc（`codesign --sign -`），`TeamIdentifier=not set`；无证书。 | **无证书** | Apple Developer 账号下的 **Developer ID Application** 证书 + 私钥导出的 `.p12` 及密码；`APPLE_SIGNING_IDENTITY`、`APPLE_TEAM_ID`（见 `release-signing.md` 第 2 节）。 | 注入 secret → 应用 `macos-signing.patch` → `macos-latest` 跑通；真机 `codesign --verify --deep --strict` 与 `codesign -dv` 显示 Developer ID。 |
| 2 | **macOS 公证 + 票据装订** | 未公证；`spctl` rejected、无 stapler 票据。 | **无证书/无公证凭据**（依赖缺口 1） | `APPLE_ID` + `APPLE_APP_SPECIFIC_PASSWORD` + `APPLE_TEAM_ID`，或 `APPLE_NOTARYTOOL_KEY/KEY_ID/ISSUER`（App Store Connect API Key）；notarytool 提交需网络与 Apple 处理时间。 | `xcrun notarytool submit --wait` 成功、`xcrun stapler validate` 通过、`spctl -a -vvv -t install` accepted；`SIGNING.txt` 出现 Developer ID + 公证状态。 |
| 3 | **Windows Authenticode 签名** | `windows-installer.yml` 全文无 `signtool`；产物无数字签名。 | **无证书** | CA 签发的代码签名证书（PFX 含私钥）+ `WINDOWS_CERT_PASSWORD`；可选 `WINDOWS_TIMESTAMP_URL`（RFC3161）。 | 注入 secret → 在 SHA-256 步骤后插入 `scripts/win-sign.ps1` 调用（片段见 `release-signing.md` 3.3）→ `signtool verify /pa /v` 通过、文件属性出现签名。 |
| 4 | **Windows NSIS 安装/卸载 CI 闭环** | 补丁 `windows-smoke-install.patch` 已备好（`nsis-smoke-install` job：`/S` 静默装→断言目录/`wxlike-ui.exe`/卸载器/开始菜单/HKCU 注册项→启动确认存活→`Uninstall.exe /S` 卸载→断言清除），**本轮无法执行**。 | **无 workflow scope**（本机 OAuth token 缺 scope，remote 拒绝改 `.github/workflows/**`）+ 本轮无 Windows 运行环境（本机 Linux） | 有 `workflow` scope 的凭据推送补丁；标准 `windows-latest` runner（NSIS per-user，无需 UAC）。 | 推送后 `gh workflow run windows-installer.yml`，`nsis-smoke-install` job 全绿；每步退出码与 `::error::` 失败路径可复核。 |
| 5 | **Windows MSI per-machine 安装/卸载闭环** | 真机证据：非管理员会话 `msiexec /i /qn` 返回 **1603**（HKLM 写入被拒）；补丁 `msi-smoke-blocked` job 先记录阻塞再以 `continue-on-error: false` 真实尝试，1603 如实变红，**不做静默 UAC 绕过**。 | **UAC/管理员权限**（windows-latest 标准会话非提权）+ 无 workflow scope | 提权 self-hosted Windows runner（管理员会话）或人工 UAC 会话；有 workflow scope 的凭据。 | 提权 runner 上 `msiexec /i /qn` exit=0、启动存活、`msiexec /x /qn` 卸载并清除 HKLM 注册项；在此之前 job 红色是预期的诚实状态。 |
| 6 | **Tauri 真机像素截图（macOS / Windows）** | macOS 真机冒烟明确记录：`screencapture`/`CGWindowListCreateImage` 被 **TCC 屏幕录制**拒绝（`could not create image from display/window`，提权后同样失败），改用窗口几何 + WebKit 子进程 + LocalStorage 等客观证据替代；Windows 仅有 `PrintWindow` 单窗口截图 `smoke-app.png`，0.4.1 Tauri 打包产物的双平台像素级截图尚未形成（`win-shots-*` 多为 web 壳/审计截图，不能替代 Tauri 真机产物）。 | **TCC 屏幕录制权限**（macOS）+ **无 macOS/Windows 桌面运行时**（本机 Linux 无法跑 GUI）；Windows 侧还需 WebView2 运行时与真机/VM | macOS：在 Mac Mini（在线）系统设置 → 隐私与安全性 → 屏幕录制中授权截图进程；Windows：真机/VM + WebView2；两平台均需 0.4.1 安装包。 | 按 `deliverable-0.4.0/docs/SMOKE.md` 对 0.4.1 包逐屏截图（登录页/主界面/设置），回填到 `deliverable-0.4.1/evidence/` 并与窗口几何/进程证据交叉一致。 |
| 7 | **0.4.1 版本证据对齐（提示，非签名阻塞）** | `r2/signing` 基线 `f79cbe5` 的 `ui/src-tauri/tauri.conf.json` 版本为 `0.4.0`；0.4.1 bump 在 `r2/release`（`2e35568`）与 `release/0.4.1-r2` 分支。 | 分支合并顺序（非证书/环境阻塞） | `r2/release` 的 0.4.1 bump 合入集成分支后，再把 `r2/signing` 的文档/脚本与补丁 rebase/合并。 | 合并后 artifact 名、`SIGNING.txt`、`SHA256SUMS`、截图均以 0.4.1 版本号重新生成。 |

---

## 3. 阻塞类型与解锁输入汇总

1. **无证书（发布签名/公证的根本阻塞）**
   - Apple：Developer ID Application `.p12` + 密码 + 签名身份 + Team ID；公证另需 Apple ID 专用密码或 App Store Connect API Key。
   - Windows：Authenticode `.pfx` + 密码；可选 RFC3161 时间戳 URL。
   - 解锁动作：按 `release-signing.md` 第 3.1-3.2 节导出并注入 GitHub Secrets。

2. **无 `workflow` scope（CI 补丁无法推送）**
   - 本机凭据是 OAuth App token，实测 remote 拒绝更新 `.github/workflows/**`：
     `refusing to allow an OAuth App to create or update workflow ... without workflow scope`。
   - 解锁动作：用有 `workflow` scope 的凭据（有 workflow scope 的 Windows 机器当前离线）应用并推送
     `deliverable-0.4.1/docs/patches/windows-smoke-install.patch` 与 `macos-signing.patch`；
     应用命令与预期行为见 `deliverable-0.4.1/docs/patches/README.md`。
   - `push: main` 触发的同类阻塞另见仓库内 `docs/ci-triggers.md` 与
     `docs/patches/ci-push-main-trigger.patch`（r42/ci 产出，仅改 `ci.yml` 的 `on:`）。

3. **无 Windows / macOS 运行环境（本机 Linux）**
   - 本机无法执行 `codesign`、`xcrun notarytool/stapler`、`signtool`、PowerShell 与桌面 GUI；
     脚本以 `--dry-run` / `-DryRun` 在 Linux 上完成命令组装自检（`bash -n` 通过；`win-sign.ps1`
     因无 `pwsh` 仅做 Python 静态结构校验，已在 `release-signing.md` 3.4 说明）。
   - 解锁动作：在 `macos-latest` / `windows-latest`（或真机）上执行真实签名、公证与冒烟。

4. **UAC / 管理员（Windows MSI）**
   - per-machine MSI 在非提权 `windows-latest` 上必然 1603；补丁不绕过 UAC，
     改为单独 `msi-smoke-blocked` job 先记录、再以 `continue-on-error: false` 诚实变红。
   - 解锁动作：提权 self-hosted runner 或人工管理员会话。

5. **TCC 屏幕录制权限（macOS 像素截图）**
   - macOS 截图被 TCC 拒绝，属系统权限而非应用缺陷；需在 Mac Mini 上授权屏幕录制后重跑截图。
   - Windows 侧无 TCC，但需真机/VM、WebView2 与 0.4.1 安装包。

---

## 4. 本轮交付与“未执行”声明

**已完成（提交到 `r2/signing`，未 push）：**

- `docs/release-signing.md`：现状证据、9 个 secret 清单、导出/注入/插步步骤、真机验证命令、不签名后果、发布阻塞声明。
- `docs/release-evidence.md`（本文件）：证据链、缺口、阻塞类型与解锁输入。
- `scripts/mac-sign-notarize.sh`：fail-closed 签名/公证/装订/spctl 钩子，支持 `--dry-run`、`--allow-adhoc`，`bash -n` 通过，可执行位 100755。
- `scripts/win-sign.ps1`：fail-closed `signtool` 钩子，支持 `-DryRun`、`-AllowUnsigned`，静态校验通过。
- 仓库外补丁：`deliverable-0.4.1/docs/patches/windows-smoke-install.patch`、
  `macos-signing.patch`、`README.md`；均在临时 `f79cbe5` worktree 实测 `git apply` 成功。

**本轮明确未做（不得误读为已完成）：**

- 未取得任何 Apple / Windows 证书，**未执行真实签名、公证、装订**；当前产物仍为 ad-hoc / 未签名。
- 未从本机推送 `.github/workflows/**`（无 workflow scope）；补丁仅在仓库外，未应用到 `r2/signing` 仓库内 workflow。
- 未在 Windows / macOS 真机执行安装闭环或像素截图；NSIS/MSI 冒烟 job 与 macOS 签名流程待有环境与凭据后运行。
- 未 push `r2/signing` 分支（按纪律仅本地 conventional commit）。
