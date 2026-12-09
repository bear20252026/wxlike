# WxLike 桌面端发布签名 / 公证 runbook

> 适用分支：`r2/signing`（基线 `f79cbe5`）。本文只描述**当前真实状态**与落地步骤；
> 截至本文撰写时，**仓库里没有任何 Apple / Windows 代码签名证书，也没有公证凭据**。
>
> **结论先行：当前 macOS 产物是 ad-hoc 签名、未公证；Windows 产物完全未签名。
> 两者都不是“已签名 / 已公证”的可分发产物，属发布阻塞（release blocker）。**
> 本文提供的脚本与补丁是“拿到证书后可直接落地”的钩子，不代表证书已就绪。

---

## 1. 现状（证据链）

### 1.1 macOS：ad-hoc 签名 + 未公证

`.github/workflows/macos-installer.yml`（`f79cbe5`）当前流程：

| 位置 | 事实 |
|---|---|
| `.github/workflows/macos-installer.yml:133-141` | 步骤 `Ad-hoc sign .app (NO Developer ID, NO notarization)`，第 139 行执行 `codesign --force --deep --sign - "$APP"`（`-` 即 ad-hoc，无证书身份）。 |
| `.github/workflows/macos-installer.yml:143-169` | 重建 dmg 后，第 167 行 `codesign --force --sign - "$DMG"` 对 dmg 做 ad-hoc 外签名。 |
| `.github/workflows/macos-installer.yml:171-204` | 生成 bundle 内 `SIGNING.txt`；第 198-203 行**硬编码** “This build is AD-HOC signed (Signature=adhoc) … NOT signed with a Developer ID and NOT notarized”。 |
| `.github/workflows/macos-installer.yml:205-214` | 生成 `LIPO.txt`（universal 双架构证据）。 |
| `.github/workflows/macos-installer.yml:216-236` | 打包 `.app.tar.gz` 并生成 `SHA256SUMS`（第 230 行 `shasum -a 256`）。 |
| `.github/workflows/macos-installer.yml:238-242` | 跑 `scripts/mac-verify.sh` 做只读健康检查；该脚本第 100-110 行**硬断言 `Signature=adhoc`**（真签后需用 `deliverable-0.4.1/docs/patches/macos-signing.patch` 放宽，否则健康检查会误红）。 |

bundle 内 `SIGNING.txt` 的真实样例（CI run 2026-12-08T10:46:19Z，0.3.0 universal 产物，
留存于仓库外 `macos-ci-artifact/SIGNING.txt`）关键行：

```text
CodeDirectory v=20400 size=43467 flags=0x2(adhoc) hashes=1352+3 location=embedded
...
Signature=adhoc
Info.plist entries=16
TeamIdentifier=not set
...
===== codesign -dv --verbose=4 (DMG) =====
...
CodeDirectory v=20100 size=295 flags=0x2(adhoc) ...
Signature=adhoc
TeamIdentifier=not set
...
IMPORTANT: This build is AD-HOC signed (Signature=adhoc).
It is NOT signed with a Developer ID and NOT notarized by Apple.
```

`flags=0x2(adhoc)`、`Signature=adhoc`、`TeamIdentifier=not set` 三者共同证明：
**没有 Developer ID 证书、没有 Team、没有公证票据**。

### 1.2 Windows：完全未签名

`.github/workflows/windows-installer.yml`（`f79cbe5`）全文**没有任何 `signtool` 调用**
（`grep -n signtool` 无命中）：

| 位置 | 事实 |
|---|---|
| `.github/workflows/windows-installer.yml:66-68` | `Tauri build (nsis + msi)` 产出 NSIS `.exe` 与 WiX `.msi`。 |
| `.github/workflows/windows-installer.yml:70-82` | `SHA-256` 步骤只算哈希并写 `SHA256SUMS.txt`（第 81 行），不签名。 |
| `.github/workflows/windows-installer.yml:84-92` | 解析 artifact 名 `wxlike-windows-<version>-<shortsha>`。 |
| `.github/workflows/windows-installer.yml:94-101` | 上传 `ui/src-tauri/target/release/bundle/**`，无签名步骤。 |

`ui/src-tauri/tauri.conf.json` 的 `bundle.publisher` / `copyright` 也明确写着
`WxLike internal build (unsigned)`。真机证据 `deliverable-0.4.0/evidence/WINDOWS-SMOKE.txt`
记录：未签名 MSI 在非管理员会话 `msiexec /i /qn` 返回 **1603**（HKLM 写入被拒，环境限制非包缺陷），
NSIS `setup.exe /S` 为 per-user 安装、无需 UAC。

### 1.3 本轮新增的钩子（仓库内，已提交到 `r2/signing`）

- `scripts/mac-sign-notarize.sh`：macOS 签名 + 公证 + 装订 + spctl 校验，**fail-closed**。
- `scripts/win-sign.ps1`：Windows `signtool` 签名 + `verify /pa /v`，**fail-closed**。

> 这两个脚本是“钩子”，不是证书本身；没有 secret 时它们会非 0 退出（或显式 `--allow-adhoc` /
> `-AllowUnsigned` 才跳过），**不会把“没证书”写成“已签名”**。

---

## 2. 需要的 secrets 清单与用途

在 GitHub 仓库 **Settings → Secrets and variables → Actions → New repository secret** 注入
（或用 `gh secret set`）。所有 secret 均为敏感凭据，**不要写进仓库、不要贴进工单/日志**。

| Secret 名 | 用途 | 影响平台 | 缺失时的后果 |
|---|---|---|---|
| `APPLE_CERTIFICATE_P12_BASE64` | Developer ID Application 证书 + 私钥导出的 `.p12` 的 base64（CI 解码后导入临时钥匙串）。 | macOS | CI 无法导入签名身份；`mac-sign-notarize.sh` 在无 `APPLE_SIGNING_IDENTITY` 时 fail-closed 退出 3（除非显式 `--allow-adhoc`）。 |
| `APPLE_CERTIFICATE_PASSWORD` | 导出 `.p12` 时设置的密码。 | macOS | 无法解码 P12，签名步骤失败（退出 4）。 |
| `APPLE_SIGNING_IDENTITY` | 证书完整名称，如 `Developer ID Application: WxLike Ltd (ABCDE12345)`（`security find-identity -v -p codesigning` 可查）。 | macOS | 脚本 fail-closed 退出 3，**不会静默降级 ad-hoc**。 |
| `APPLE_ID` | Apple ID 账号（公证凭据方案 a）。 | macOS 公证 | 无法用 Apple ID + 专用密码走 `notarytool`；可用 API Key 方案替代（见下）。 |
| `APPLE_APP_SPECIFIC_PASSWORD` | Apple ID 的 App 专用密码（appleid.apple.com 生成，非登录密码）。 | macOS 公证 | 同上，`notarytool submit` 无法鉴权。 |
| `APPLE_TEAM_ID` | Apple Developer Team ID（10 位，开发者后台 Membership 页）。 | macOS 公证 | 同上；也用于核对签名身份后缀。 |
| `WINDOWS_CERT_PFX_BASE64` | Windows 代码签名证书（Authenticode）+ 私钥导出的 `.pfx` 的 base64。 | Windows | `win-sign.ps1` fail-closed 退出 3（除非显式 `-AllowUnsigned`）；产物无签名，SmartScreen 拦截。 |
| `WINDOWS_CERT_PASSWORD` | 导出 `.pfx` 时设置的密码。 | Windows | 无法解码 PFX，签名失败（退出 4）。 |
| `WINDOWS_TIMESTAMP_URL` | RFC3161 时间戳服务器 URL（如 `http://timestamp.digicert.com`、`http://timestamp.sectigo.com`）。**可选但强烈建议**。 | Windows | 签名不带时间戳；证书过期/吊销后，旧签名的可信度会受影响（`signtool` 仍可签，但无时间戳）。 |

**macOS 公证的替代方案（推荐 CI 使用 API Key，而非 Apple ID 专用密码）**：

| Secret 名 | 用途 |
|---|---|
| `APPLE_NOTARYTOOL_KEY` | App Store Connect API Key 的 `.p8` 私钥内容（`-----BEGIN PRIVATE KEY-----...`）。 |
| `APPLE_NOTARYTOOL_KEY_ID` | API Key ID（如 `ABC123DEF4`）。 |
| `APPLE_NOTARYTOOL_ISSUER` | API Key Issuer ID（UUID）。 |

`mac-sign-notarize.sh` 检测到这三个变量齐备时优先使用 API Key 方案；否则回退到
`APPLE_ID` + `APPLE_APP_SPECIFIC_PASSWORD` + `APPLE_TEAM_ID` 方案。两组都缺且提供了 `--dmg` 时，
脚本 fail-closed 退出 3。

> Windows 侧另支持 `WINDOWS_CERT_PFX_PATH`（本机 PFX 文件路径）作为 `WINDOWS_CERT_PFX_BASE64`
> 的本地开发替代；CI 推荐 base64 方案。

---

## 3. 落地步骤

### 3.1 导出证书

**macOS（Developer ID Application）**

1. 用 Apple Developer 账号在 developer.apple.com 创建 **Developer ID Application** 证书
   （用于分发 .app/.dmg；不要用 “Mac App Store” 证书）。
2. 在 Mac 的“钥匙串访问”中找到该证书，右键 → **导出**，格式选 `.p12`，设置导出密码。
3. 生成 base64（在 macOS/Linux 上）：
   ```bash
   base64 -i DeveloperIDApplication.p12 | tr -d '\n' > APPLE_CERTIFICATE_P12_BASE64.txt
   ```
4. 记录签名身份与 Team ID：
   ```bash
   security find-identity -v -p codesigning          # 找 "Developer ID Application: ... (TEAMID)"
   security find-certificate -c "Developer ID Application" -p | openssl x509 -noout -subject
   ```
5. （可选，推荐）在 App Store Connect → 用户和访问 → 集成 → App Store Connect API 生成
   **Developer 角色** API Key，下载 `.p8`，记录 Key ID 与 Issuer ID。

**Windows（Authenticode 代码签名证书）**

1. 向 CA（如 DigiCert / Sectigo / GlobalSign）申请 **代码签名证书**（EV 证书可减少 SmartScreen 声誉等待，
   但 EV 通常需硬件令牌/USB，CI 自动化需确认 CA 支持 PFX 导出）。
2. 在 Windows 证书管理器（`certmgr.msc`）→ 个人 → 证书中找到代码签名证书，
   右键 → 所有任务 → 导出 → **PFX（含私钥）**，设置密码。
3. 生成 base64（Windows PowerShell）：
   ```powershell
   [Convert]::ToBase64String([IO.File]::ReadAllBytes('C:\certs\wxlike-code-sign.pfx'))
   ```
   或 Linux：`base64 -w0 wxlike-code-sign.pfx > WINDOWS_CERT_PFX_BASE64.txt`。
4. 准备时间戳 URL（见上表 `WINDOWS_TIMESTAMP_URL`）。

### 3.2 注入 GitHub Secrets

```bash
# macOS（值从文件读入，避免命令行回显）
gh secret set APPLE_CERTIFICATE_P12_BASE64 --repo bear20252026/wxlike < APPLE_CERTIFICATE_P12_BASE64.txt
gh secret set APPLE_CERTIFICATE_PASSWORD  --repo bear20252026/wxlike
gh secret set APPLE_SIGNING_IDENTITY      --repo bear20252026/wxlike
gh secret set APPLE_ID                    --repo bear20252026/wxlike
gh secret set APPLE_APP_SPECIFIC_PASSWORD --repo bear20252026/wxlike
gh secret set APPLE_TEAM_ID               --repo bear20252026/wxlike
# 可选 API Key 方案
gh secret set APPLE_NOTARYTOOL_KEY        --repo bear20252026/wxlike < AuthKey_XXXX.p8
gh secret set APPLE_NOTARYTOOL_KEY_ID     --repo bear20252026/wxlike
gh secret set APPLE_NOTARYTOOL_ISSUER    --repo bear20252026/wxlike

# Windows
gh secret set WINDOWS_CERT_PFX_BASE64     --repo bear20252026/wxlike < WINDOWS_CERT_PFX_BASE64.txt
gh secret set WINDOWS_CERT_PASSWORD       --repo bear20252026/wxlike
gh secret set WINDOWS_TIMESTAMP_URL       --repo bear20252026/wxlike
```

### 3.3 workflow 里插哪两步

> **纪律：本轮不从本机改 `.github/workflows/**`（OAuth token 缺 `workflow` scope，remote 拒绝）。
> 下列 macOS 改动已做成仓库外补丁；Windows 签名步骤给出可直接粘贴的 YAML 片段，
> 与 `windows-smoke-install.patch` 一起在有 workflow scope 的凭据下落地。**

**macOS —— 应用 `deliverable-0.4.1/docs/patches/macos-signing.patch`**

补丁把 `.github/workflows/macos-installer.yml` 的 ad-hoc 步骤替换为脚本两阶段调用，
并把 `SIGNING.txt` 改为真实状态派生；同时放宽 `scripts/mac-verify.sh` 的签名断言。
应用命令、预期行为与推送要求见 `deliverable-0.4.1/docs/patches/README.md`：

```bash
git apply --check -p1 deliverable-0.4.1/docs/patches/macos-signing.patch
git apply -p1 deliverable-0.4.1/docs/patches/macos-signing.patch
```

应用后 workflow 的关键调用为：

```yaml
# 阶段 1：先签 .app（dmg 重建必须基于已签名的 .app）
- name: Sign .app via scripts/mac-sign-notarize.sh (fail-closed; no silent ad-hoc)
  shell: bash
  run: bash scripts/mac-sign-notarize.sh --app "${{ steps.locate.outputs.app }}"

# 阶段 2：重建 dmg 后签 dmg + 公证 + 装订 + spctl
- name: sign + notarize rebuilt .dmg via mac-sign-notarize.sh
  shell: bash
  run: bash scripts/mac-sign-notarize.sh --app "${{ steps.locate.outputs.app }}" --dmg "${{ steps.locate.outputs.dmg }}"
```

**Windows —— 在 `windows-installer.yml` 的 SHA-256 步骤之后、Upload 步骤之前插入签名步骤**

在 `.github/workflows/windows-installer.yml:82`（SHA-256 步骤结束）与
`.github/workflows/windows-installer.yml:94`（Upload installers）之间插入：

```yaml
      - name: Sign installers with scripts/win-sign.ps1 (fail-closed)
        shell: pwsh
        env:
          WINDOWS_CERT_PFX_BASE64: ${{ secrets.WINDOWS_CERT_PFX_BASE64 }}
          WINDOWS_CERT_PASSWORD: ${{ secrets.WINDOWS_CERT_PASSWORD }}
          WINDOWS_TIMESTAMP_URL: ${{ secrets.WINDOWS_TIMESTAMP_URL }}
        run: |
          $bundle = "ui/src-tauri/target/release/bundle"
          $installers = Get-ChildItem $bundle -Recurse -File -Include *.exe,*.msi
          if (-not $installers) { Write-Host "::error::no installer to sign"; exit 1 }
          foreach ($f in $installers) {
            & pwsh -File scripts/win-sign.ps1 -Path $f.FullName
            if ($LASTEXITCODE -ne 0) { Write-Host "::error::sign failed: $($f.FullName)"; exit $LASTEXITCODE }
          }
```

> 该步骤在无 secret 时会让 workflow 变红（fail-closed）；若要先跑通未签名内部包，
> 可在**显式知情**下加 `-AllowUnsigned`，但产物仍属发布阻塞，不得用于对外分发。
> Windows 安装/卸载闭环的 CI 补丁见 `deliverable-0.4.1/docs/patches/windows-smoke-install.patch`。

### 3.4 脚本本地自检（Linux 评审，无需证书）

```bash
# macOS 脚本：语法 + 帮助 + dry-run（只打印命令，不执行、不声称成功）
bash -n scripts/mac-sign-notarize.sh
bash scripts/mac-sign-notarize.sh --help
bash scripts/mac-sign-notarize.sh --app /tmp/x.app --dmg /tmp/x.dmg --dry-run
# 无凭据真实运行应 fail-closed 退出 3（不会静默 ad-hoc）：
mkdir -p /tmp/x.app && touch /tmp/x.dmg
bash scripts/mac-sign-notarize.sh --app /tmp/x.app --dmg /tmp/x.dmg; echo "exit=$?"   # 期望 3
rm -rf /tmp/x.app /tmp/x.dmg

# Windows 脚本：本机无 pwsh，已用 Python 做括号平衡/参数/secret 名/退出码静态校验；
# 有 pwsh 的机器上可跑：
pwsh -File scripts/win-sign.ps1 -Path installer.exe -DryRun
```

---

## 4. 真机验证命令（拿到证书并在 macOS / Windows 上执行）

### 4.1 macOS

```bash
# 1) 签名完整性（严格校验）
codesign --verify --deep --strict --verbose=2 /Applications/WxLike.app

# 2) Gatekeeper 评估（已公证 + 装订后应 accepted；未公证/ad-hoc 会 rejected）
spctl -a -vvv -t install /Applications/WxLike.app
# 也可对 dmg：spctl -a -vvv -t install /path/to/WxLike.dmg

# 3) 公证票据装订校验
xcrun stapler validate /path/to/WxLike.dmg

# 4) 查看签名身份与 Team
codesign -dv --verbose=4 /Applications/WxLike.app
```

**没有证书 / 未公证时，这些命令应看到（如实记录，不要伪造通过）：**

- `codesign -dv --verbose=4 WxLike.app`：`Signature=adhoc`、`TeamIdentifier=not set`、
  `flags=0x2(adhoc)`（与第 1.1 节样例一致）。
- `codesign --verify --deep --strict`：ad-hoc 下可能因资源密封告警返回非零；
  硬事实以 `Signature=adhoc` 为准。
- `spctl -a -vvv -t install WxLike.app`：**`rejected`**，典型输出
  `WxLike.app: rejected` / `source=no usable signature`（或 `source=Unnotarized Developer ID`）。
- `xcrun stapler validate WxLike.dmg`：**失败**，`The validate action failed` /
  `no ticket found`（未公证则无票据）。

### 4.2 Windows

```powershell
# 签名后校验（/pa 用默认 Authenticode 策略，/v 详细输出）
signtool verify /pa /v "C:\path\to\WxLike_0.4.1_x64-setup.exe"
```

**没有证书时应看到：**

- `signtool verify /pa /v <installer>`：`SignTool Error: No signature found`
  （或 `No signature was found`），退出码非 0。
- 文件属性 → 数字签名页：无签名条目。
- 首次运行出现 SmartScreen 拦截（见第 5 节）。

---

## 5. 不签名 / 不公证的实际后果（必须知情）

### macOS

1. **Gatekeeper 隔离属性**：从网络下载的 `.app`/`.dmg` 带 `com.apple.quarantine` 扩展属性，
   首次打开被拦截：“WxLike cannot be opened because the developer cannot be verified”
   或“已损坏，无法打开”（未公证时 macOS 13+ 更严格）。
2. **用户放行路径**：右键 `WxLike.app` → **打开**；或
   **系统设置 → 隐私与安全性 → 仍要打开**；测试机可 `xattr -dr com.apple.quarantine /Applications/WxLike.app`
   （仅测试，不能替代签名公证）。
3. **未公证**：即使 ad-hoc/自签能在本机绕过，也无法通过 Apple 公证校验，
   不能用于对外分发；`spctl` 持续 `rejected`。
4. 企业环境若有 MDM / Gatekeeper 策略，未签名应用可能被直接禁止运行。

### Windows

1. **SmartScreen 警告**：首次运行弹出“Windows 已保护你的电脑”，需
   **更多信息 → 仍要运行**；未签名包没有发布者声誉，警告更显著。
2. **企业策略**：AppLocker / WDAC / 杀软可能直接拦截未签名 EXE/MSI，属策略而非包损坏。
3. **无时间戳**：证书过期后，旧签名可能无法证明签名时间，用户侧校验更易失败。
4. MSI per-machine 安装还需管理员/UAC；非提权会话 `msiexec /i /qn` 返回 1603
   （见 `deliverable-0.4.0/evidence/WINDOWS-SMOKE.txt` 与 `windows-smoke-install.patch` 的
   `msi-smoke-blocked` job）。

---

## 6. 发布阻塞声明

**当前 `r2/signing` 分支与 `f79cbe5` 基线产出的 macOS 包是 ad-hoc 签名、未公证，
Windows 包完全未签名；二者均不是已签名、已公证的可发布产物，属发布阻塞。**

解锁所需输入汇总见 [`release-evidence.md`](./release-evidence.md) 的“缺口与解锁输入”表，
CI 补丁的应用与预期行为见仓库外 `deliverable-0.4.1/docs/patches/README.md`。
