# 11 · 外部阻塞清单

> 只列**我们做了也白做**的项——必须有外部输入（凭据、授权、环境、他人决策）才能推进。内部待开发项不在此列，见 `10-migration-roadmap.md` S8。
> 状态：`OPEN` 未解除 ｜ `RESOLVED` 已解除（本轮复核） ｜ `WORKAROUND` 有临时替代

---

## 0. 总览

| # | 阻塞 | 阻塞的 PR / 能力 | 状态 | 需要谁 | 临时方案 |
|---|---|---|---|---|---|
| B1 | gh token 无 `workflow` scope | S7 全部（gate.needs / 触发模型 / 签名接入） | OPEN | 用户提供带 scope 的 token，或手动推 workflow | 改 `ci/jobs/**` + `generated/`，把 `.github/workflows/*.yml` diff 作为 patch 交付 |
| B2 | Windows 代码签名证书（Authenticode） | S7 签名、安装包"无警告安装" | OPEN | 用户/组织证书 | 产物显式命名 `-unsigned` + 证据文件标注 |
| B3 | Apple Developer ID + 公证凭据（`notarytool`） | S7 macOS 签名/公证、Gatekeeper 首启 | OPEN | 用户 Apple 账号 | 同上，`-unsigned` 显式化 |
| B4 | Windows 真机（BEAR）安装/卸载授权 | 0.4.3 的 NSIS 安装→卸载闭环未验证 | OPEN | 用户明确授权 | 无（不能假装验证过） |
| B5 | macOS TCC 屏幕录制授权 | "修复后窗口"像素证据（0.4.2/0.4.3 都缺） | OPEN | 用户在系统设置授权 | 用窗口尺寸/日志做间接证据，并标注"无像素证据" |
| B6 | `mini.install` 缺包体分发与 sha256 校验层 | S8 mini 小程序安装 | OPEN | 产品/服务端决策（分发源、签名模型） | 保持 `Unavailable` + 真实原因 |
| B7 | `app.update` 无 updater 插件与发布源 | S8 应用内更新 | OPEN | 发布源决策（Releases / 自建 CDN） | 同上 |
| B8 | 托管 runner 容量取消 | 每次 full gate / installer 的可靠性 | OPEN | GitHub 配额或自建 runner | 取消分类 + 自动单次重试 + 证据记录 |
| B9 | 本机缺 clippy / libwebkit2gtk / 7z / bsdtar / pwsh / codesign / hdiutil | 本地无法复现 CI 校验、无法解包 dmg/NSIS | OPEN | 环境安装（需网络/权限） | 一律以 CI run id 为证据 |
| B10 | 旧结论"服务端无 official/publisher 路由" | 曾阻塞公众号域 | **RESOLVED** | — | 已复核：`crates/features/content/src/http.rs:93-104` 存在 |
| B11 | 分支保护 `strict:true` | 每个 PR 必须 rebase 到最新 main | 常态约束 | — | 排队合并、小步 PR |

---

## B1 · gh token 缺 `workflow` scope

**阻塞什么**：所有 `.github/workflows/**` 的修改。`ci.yml` 由 `ci/jobs/compose.py` 从片段生成后同步到 `.github/workflows/ci.yml`（`compose.py:82` 的 `--check-live` 会校验两者一致），所以"只改片段不改 workflow"会让 CI 的 drift 检查红。

**证据**：`docs/patches/ci-push-main-trigger.patch`、`docs/patches/ci-pr-tier-proper.patch` 两个补丁存在但未合入；`05 C-03` 指出前者与现行 `test_ci.py:353` 冲突，后者已无法 apply。

**需要**：① 用户给一个带 `workflow` scope 的 token；或 ② 用户自己在网页/GitHub Desktop 推 workflow 文件；或 ③ 接受"patch 交付 + 用户手动应用"的流程。

**临时方案（推荐）**：Phase 2 的 S7 先把片段与 `generated/` 改好、CI 测试跑绿，把 `.github/workflows/*.yml` 的 diff 单独出一个 patch，用户在本地 `git apply` 后推送。**不要**为了绕开而把 workflow 逻辑塞进 `scripts/`——那会制造新的双真值。

**解除后动作**：一次性把 S7 的 5 个 PR 合并，并跑 main full gate 留证。

---

## B2 / B3 · 代码签名与公证

**阻塞什么**：安装包"无警告安装"、macOS 首次启动不被 Gatekeeper 拦。`05 C-05/C-06` 核实：`win-sign.ps1`、`mac-sign-notarize.sh` 都存在，但**零 workflow 引用**，release 主链只做 minisign updater 签名。

**风险（比"没签名"更糟）**：现在的行为是"无证书时静默产出未签名包并标成功"——这属于假成功。目标架构要求：**文件名与证据文件都显式 `-unsigned`**，`spctl -a -vv` / `signtool verify` 的输出进证据。

**需要**：Windows Authenticode 证书（含时间戳服务）、Apple Developer ID Application 证书 + `notarytool` 凭据（Apple ID + app-specific password 或 API key）。

**临时方案**：`WXLIKE_SIGN=0` 时产物改名 `WxLike_<ver>_x64-setup-unsigned.exe`，`SHA256SUMS` 旁写 `SIGNING.txt: unsigned (no cert)`。**禁止**把未签名当签名成功。

---

## B4 · Windows 真机安装/卸载闭环

**阻塞什么**：0.4.3 交付的 `WxLike_0.4.3_x64-setup.exe` / `.msi` 从未在真机安装过（用户明确要求"能连上也不要擅自装系统软件，先问我"）。BEAR 现在在线，但**未授权安装软件**。

**需要**：用户一句授权（"可以在 BEAR 上装/卸 WxLike 0.4.3"），并允许产生系统级变更（注册表、开始菜单、卸载项）。

**验收（授权后）**：安装 → 启动 → 登录窗尺寸 440×620 → 登录 → 主窗 1180×760 → 关闭 → 卸载 → 残留检查（`%APPDATA%`、注册表、开始菜单）。每步截图 + 日志。

**不做会怎样**：Phase 2 的 S7 无法声称"安装包可用"，只能声称"构建成功、哈希一致"。

---

## B5 · macOS TCC 屏幕录制授权

**阻塞什么**：macOS 上"修复后窗口"的像素级证据。`screencapture` 报 `could not create image from window`（TCC 未授权）。

**需要**：用户在"系统设置 → 隐私与安全性 → 屏幕录制"里给终端/豆包授权；且 Mac 上 shell 每条命令需人工确认。

**临时方案**：用 `window-size` 日志 + `win_size` 单测 + 窗口状态 dump 作为间接证据，并在交付文档里**明确写"无像素证据"**（0.4.3 报告已经这么做了，保持这个诚实标准）。

---

## B6 · `mini.install` 缺包体分发与 sha256 校验层

**阻塞什么**：小程序安装能力。现状：桥无 action、服务端 `POST /api/mini-installs` 返 501、无包体分发与校验层（`03 §7`）。

**需要**：产品决策——包体从哪来（对象存储/CDN）、签名模型（谁签、怎么验）、版本与回滚策略。

**临时方案**：`capabilities.json` 标 `unavailable` + reason `MINI_DISTRIBUTION_NOT_CONFIGURED`；UI 显示禁用态与原因，**不放假按钮**。

---

## B7 · `app.update` 无 updater 插件与发布源

**阻塞什么**：应用内更新。现状 `app.update.check` 恒 `NOT_IMPLEMENTED`，无 `tauri-plugin-updater`，无发布源（`02`）。

**需要**：发布源决策——用 GitHub Releases 的 `latest.json`（需签名公钥进客户端）还是自建。这同时决定 B2/B3 的产物放置方式。

**临时方案**：同上，`unavailable` + reason `NO_UPDATE_FEED`；设置页给"检查更新"置灰并说明"当前版本不支持应用内更新"。

---

## B8 · 托管 runner 容量取消

**阻塞什么**：full gate / installer 的**可靠性**（不是能力）。0.4.3 期间出现 3 次：main full gate `48591986318` attempt1 `native (macos)` 取消 → gate 红 → attempt2 绿；`macos-installer 48591994808` 连续 2 次取消后 attempt3 绿。

**诚实边界**：API 不暴露取消 actor，"GitHub 容量"是团队归因；可证的是 **`cancelled` 被 gate 当失败 → 人工 rerun** 这一架构后果（`05 C-04`）。另外 `48533244623` 经 API 复核 attempt1 实为 **success**，此前"被取消"的说法不成立——已在本轮纠正。

**需要**：GitHub 配额提升或自建 runner（macOS runner 尤其贵）。

**临时方案**：S7 里把取消分成 `capacity_cancelled` / `real_failure` 两类，前者自动重试一次并报警，后者红。matrix 瘦身（full tier 33 实例 → 关键子集 + nightly 全量）。

---

## B9 · 本地工具链缺口

| 缺什么 | 影响 | 替代 |
|---|---|---|
| `clippy` 组件 | 本地跑不了 clippy 门禁 | 以 CI `clippy` job 为准 |
| `libwebkit2gtk-4.1-dev` | `cargo test` 的 bin 目标链接失败（`--lib` 正常） | 只跑 `--lib` + CI |
| `7z` / `bsdtar` / `msiextract` / `pwsh` | 打不开 dmg / NSIS 安装包做内容核对 | 依赖 CI artifact + 平台真机 |
| `codesign` / `hdiutil` | 无法验证签名/dmg 结构 | macOS 真机（需授权） |

**需要**：安装权限或网络；非阻塞代码改造，但会拉长每个 PR 的验证时间。

---

## B10 · 已解除：服务端 official/publisher 路由

**原结论**（已作废）："`server/src/**` 无 official/publisher 路由，公众号域被阻塞"。

**复核结果**：路由在 `crates/features/content/src/http.rs:93-104`（`official.publisher.create/list/get/follow/unfollow`），旧结论只搜了 `server/src/**` 所以漏了。

**影响**：公众号域从"外部阻塞"降级为"桌面/Android 未接线"的内部工作，进 S8 之前的普通 PR 即可推进。

---

## 附：与本清单无关的常见误判

| 常被当成外部阻塞 | 实际性质 |
|---|---|
| 群改名 `PUT /api/groups/{id}` 缺失 | **内部待开发**（服务端加路由 + 桥 action + UI），不是外部依赖 |
| 群二维码接口缺失 | 同上 |
| Android 无 CI | 内部工程债 + B1（改 workflow 需要 scope）双重因素 |
| `docs/patches/*.patch` 未合入 | B1 的直接后果 |
| 质量闸门卡文件行数 | 内部规则问题，改规则不需要外部输入 |
