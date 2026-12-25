# 两份「13 条」：Dependabot 13 条告警 + 代码级 13 条漏洞（复核版）

> **历史证据口径（2026-12-25）**：本文引用的旧 Phase 1 架构审计 `docs/architecture/00`–`11` 已从现行文档树移除，相关编号仅作历史追溯；当前架构实况与计划见 [`../architecture/current-state.md`](../architecture/current-state.md) 与 [`../architecture/roadmap.md`](../architecture/roadmap.md)。

> 本文件同时承载两个**恰好都是 13 条**、但口径完全不同的集合：**A. Dependabot 13 条 npm 依赖告警**（GitHub 安全页面口径，见 §3）与 **B. 代码级 13 条漏洞**（Phase 1 人工审计，`Q-*`/`S-*`/`C-11`，见 §1/§2）。二者不可相加、不可互相替代；另有的 **OSV 9 条**（§4）是第三套依赖卫生口径。详见 §0.1。

> **基线**：`main @ b0d1985`（PR #481，Android v2 全量平移入库）；本文件在分支 `p2/findings` 上撰写，工作树干净。
> **复核日期**：2026-12-11。所有 `file:line` 均在该工作树用 `grep -n` / `Read` 逐条实测，行号基于 `b0d1985`。
> **代码级编号口径（B 套）**：`Q-20…Q-27`（8 条）+ `S-01 / S-04 / S-05 / S-06`（4 条）+ `C-11`（1 条）= **代码级 13 条**。这是 Phase 1 人工代码审计的**源码/配置/CI 缺陷集合**，不是扫描器输出；与 Dependabot 13 条（A 套，§3）、OSV 9 条（§4）口径不同，**三套不可相加、也不互相替代**。
> **IR 对齐**：编号沿用 `docs/architecture/06-qa-security-debt.md`（Q/S/C 原始编号）与 `docs/architecture/07-issue-register.md`（IR 统一登记号），不另造编号。映射见 §1 总览表。
> **纪律**：本文件只写文档，不改任何源码；不 push。

---

## 0. 口径与阅读须知（两份「13 条」 + 状态诚实声明）

### 0.1 两份「13 条」：数字相同，口径完全不同（先读）

本文件同时涉及两个**恰好都是 13 条**的集合，**不得合并计数、不得互相替代**：

| 集合 | 口径 / 来源 | 对象 | 修复路径 | 章节 |
|---|---|---|---|---|
| **A. Dependabot 13 条告警** | GitHub 安全页面：`gh api repos/bear20252026/wxlike/dependabot/alerts?state=open`（2026-12-11 实测 **2 high / 10 moderate / 1 low**） | 全部为 **npm** 依赖，且**全部落在 `apps/admin/package-lock.json`**（react-router 4 条、vite 8 条、esbuild 1 条） | 依赖升级（vite→7、react-router-dom→7.18.3、esbuild→0.25+ 方向；**PR 另出**） | **§3** |
| **B. 代码级 13 条漏洞** | Phase 1 人工代码审计：`Q-20…Q-27` + `S-01/S-04/S-05/S-06` + `C-11`，对齐 IR 登记 | 本仓**源码/配置/CI** 中的越权、幂等、日志、门禁问题 | 改本仓代码/配置/测试（PR-3/4/5 等） | **§1、§2** |

- **两套都要闭合**：A 套靠依赖升级、合并到默认分支后由 GitHub 重算告警状态；B 套靠源码修复 + 回归测试。两者数字同为 13 是**巧合**，不代表同一批问题。
- **`Q-20` 与 Dependabot `#79` 是完全无关的两件事**：`Q-20` 是本仓 Tauri IPC `platform.file.read_chunk` 任意路径读（源码缺陷，审计 P0）；`#79` 是 `apps/admin` 的 `react-router` npm 公告（依赖卫生，high）。不得因编号/数字相近而混为一谈。
- 另有 **OSV 9 条**（§4）是第三套口径：Rust 锁定依赖的 `unmaintained` 公告（无 CVE、无 fixed 版本），与 A/B 两套均不可相加。
- **方法论（强制）**：漏洞数字必须绑定口径与来源（**GitHub 安全页面 / OSV API / 审计 IR**），不同口径不可相加；本文件中裸写"13 条"时默认指 **B 套代码级 13 条**，A 套一律显式标注"Dependabot 13 条"。

### 0.2 状态诚实声明（B 套代码级 13 条）

1. **"修复中"不等于"已修复"**。本分支 HEAD `b0d1985` 工作树干净，下文代码级 13 条证据行**全部仍在**（已逐条复核）。"修复中·PR-x"指 Phase 2 已在本地工作树/计划中的修复方向；截至 2026-12-11，`gh pr list --head <branch>` 对 PR-3/4/5 对应分支（`p2/wallet-idem`、`p2/file-handle`、`p2/sec-desktop`）**均无对应 GitHub PR**，修复**未合入 main、本分支不含修复**。PR 编号（PR-3/4/5）是 Phase 2 序列/工作树代号，合入后必须回写本表状态与 commit。
2. **状态三档**（与 `docs/architecture/11-external-blockers.md` 口径一致）：
   - `修复中·PR-x`：本地有对应 WIP 工作树/分支，方向已确定，尚未合入；
   - `待修·已排期`：审计确认存在、已进 Phase 2 排期，但当前无 WIP/未开工；
   - `外部阻塞·需 workflow scope`：修复被外部权限/凭据卡住（C-11 对应 `11-external-blockers.md` B1）。
3. **不得把未修写成已修**。任何一条在合入并补回归测试前，状态都不得标"已修复"。A 套 Dependabot 告警同理：**合并到默认分支前一律写 `修复中·依赖升级（PR 另出）`，不得写"已关闭"**（GitHub 仅在合并后重算）。
4. **严重度以已合并审计文档为准**：`06` §4/§5 与 `07` 主表的定级是 `b0d1985` 文档口径。任务书口头将 Q-21/Q-22 标为 P1，但合并文档（`06:188-189`、`07` IR-072/IR-073）定级为 **P2**；本清单保留审计定级并在 §7 偏差清单中显式标注，待主控确认是否改级。

---

> **方法论**：下表是 **B 套代码级 13 条**（审计 IR 口径）；A 套 Dependabot 13 条见 §3，OSV 9 条见 §4。三套数字绑定各自来源，不可相加。

## 1. 总览表（代码级 13 条 · B 套）

| # | 编号 | IR | 审计定级 | 标题 | 关键证据（`b0d1985` 实测） | 当前状态 |
|---|---|---|---|---|---|---|
| 1 | **Q-20** | IR-002（合并 R-04/Q-25/F-11） | **P0** | 自定义 IPC `platform.file.read_chunk` 接受任意绝对路径裸读 | `ui/src-tauri/capabilities/default.json:6-10`；`ui/src-tauri/src/core_bridge/platform.inc:865-890`（裸 `File::open` 在 `:871`） | **修复中·PR-4** |
| 2 | **Q-21** | IR-072（R-05） | P2（任务书标 P1，待确认） | `win_control` 第二命令面绕过锁策略/统一信封 | `ui/src-tauri/src/win.rs:127-188`；`contracts/lock-policy.json:12-15` | **修复中·PR-5** |
| 3 | **Q-22** | IR-073（R-20） | P2（任务书标 P1，待确认） | CSP 缺项 + `withGlobalTauri:true` 暴露全局 Tauri | `ui/src-tauri/tauri.conf.json:10,33`；`ci/jobs/desktop/tauri.release.override.json:5` | **修复中·PR-5** |
| 4 | **Q-23** | IR-028（A-12） | **P1** | Android/Rust token 明文落 `secrets.tsv` / client.db meta | `crates/ffi/src/core_handle.rs:598-614,616`；`crates/ffi/src/client/mod.rs:1178-1184` | **待修·已排期** |
| 5 | **Q-24** | IR-074（S-11/S-29，**未验证**） | P2 | 服务端 mount 鉴权覆盖不全（共享 `authed_json` 仅 3 mount） | `server/src/mount_common.rs:13-21,36-56`；`server/src/media_mount.rs:67-78,381-389` | **已修复·PR #488**：media mount 组合根默认拒绝闸门 `media_session_gate` + 33 条 `MEDIA_MOUNT_ROUTES` 登记表（运行时判定与覆盖测试共用），静态双向扫描 + 运行时 oneshot 负向探测锁定 100% 覆盖 |
| 6 | **Q-25** | IR-002（同 Q-20 根因） | **P0/P1** | 附件路径：服务端 owner 校验正面，桌面读文件无沙箱（同 Q-20） | `server/src/media_mount.rs:204-261,329-377`；`ui/src-tauri/src/core_bridge/platform.inc:865-890` | **修复中·PR-4** |
| 7 | **Q-26** | IR-100 | P3 | `app.state::<CoreState>()` 状态缺失即 panic（当前 `lib.rs:82` 无条件 manage，实际不可触发） | `ui/src-tauri/src/lib.rs:82`；`ui/src-tauri/src/core_bridge/platform.inc:385,433,451,707,782,801` | **待修·已排期** |
| 8 | **Q-27** | IR-090（S-22） | P3 | 日志打印 user_id/device_id 与 secrets 错误链 | `server/src/routes/dev.rs:65`；`server/src/stack/hub.rs:81-83`；`ui/src-tauri/src/core_bridge/platform.inc:399,439,463,596` | **已修复·PR #488（server 半）**：统一 `server/src/redact.rs::redact_value` 替换 dev.rs/hub.rs 裸打印；桌面桥 `platform.inc` 归另一 PR，本 PR 未动 |
| 9 | **S-01** | IR-071 | P2 | 匿名可枚举 `GET /api/profile/{id}` | `crates/platform/src/users.rs:29`；`crates/platform/src/users.rs:285-298` | **已修复·PR #488**：`OptionalAuthed` + 域层 `Platform::profile_view` 强制会话与字段投影；authz-matrix/sweep/source-audit 契约已同步 |
| 10 | **S-04** | IR-019（S-17） | **P1** | 建群幂等裸 key 无 user 维度，跨用户碰撞/重放 | `crates/platform/src/db/schema.rs:13-17`；`crates/platform/src/domain/groups.rs:76-94,123-157`；`crates/platform/src/groups.rs:60-105` | **待修·已排期** |
| 11 | **S-05** | IR-001（与 S-06 合并） | **P0** | 钱包幂等行在业务事务后落库，崩溃窗口可重复扣款 | `crates/platform/src/domain/wallet.rs:243-248,267-289`；`crates/platform/src/wallet.rs:137-161`；注释自认 `:218-222` | **修复中·PR-3** |
| 12 | **S-06** | IR-001（与 S-05 合并） | **P0** | 红包并发双请求无事务内互斥，可双发/双扣 | `crates/platform/src/wallet.rs:137-161`；`crates/platform/src/domain/wallet.rs:267-289` | **修复中·PR-3** |
| 13 | **C-11** | IR-038 | **P1** | Trivy 假门禁：`exit-code:'0'` + `--fail-on none` | `ci/jobs/generated/ci.yml:607,671,674`；源片段 `ci/jobs/server/job.yml:67,70` | **外部阻塞·需 workflow scope** |

> 合计 **代码级 13 条（B 套）**：P0 级 4 条（Q-20、Q-25 桌面读面、S-05、S-06；Q-25 服务端附件面为 P1 风险低），P1 级 4 条（Q-23、S-04、C-11，及任务书口径下的 Q-21/Q-22 待确认），P2 级 4 条（Q-21、Q-22、Q-24、S-01），P3 级 2 条（Q-26、Q-27）。定级以 `06`/`07` 为准，计数仅作速览。**此 13 条与 §3 Dependabot 13 条（A 套）数字相同但无关。**

---

## 2. 代码级 13 条逐条清单（B 套）

> 每条以字段表给出：来源 / 证据（实测 file:line）/ 影响 / 修复方案 / 回归测试 / 当前状态。回归测试标注的是**建议落点**（现有测试文件已在 `b0d1985` 存在；标注"新增"者当前不存在）。

### 2.1 Q-20 · 自定义 IPC 任意路径读（P0）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-20** / IR-002（合并 R-04、Q-25、F-11）/ **P0** |
| 来源 | `docs/architecture/06-qa-security-debt.md:187`（Q 表）、`:218`（§5.1）；`docs/architecture/07-issue-register.md:103`（IR-002）；`docs/architecture/00-summary.md:102`（两个 P0 之一） |
| 证据（`b0d1985` 实测） | `ui/src-tauri/capabilities/default.json:6-10`：permissions 仅 `core:default`、`core:event:default`、`notification:default`，**不授 fs/shell/http/opener**；但 Tauri v2 自定义 `#[tauri::command]` **不受 capabilities ACL 约束**。`ui/src-tauri/src/core_bridge/platform.inc:865-890`：`fn platform_file_read_chunk(path,offset,length)`，`:871` 直接 `std::fs::File::open(path)`，无路径规范化、无允许根目录、无句柄令牌；`:872/:878/:883` 把 IO 错误映射成 `BridgeError::NotImpl`。dispatch 臂在 `platform.inc:277-290`（`:278` 直接 `required_str(&req.params,"path")`）。锁态仅由 `contracts/lock-policy.json:45-58` 拒绝 `platform.file.read_chunk`，**解锁态无任何路径沙箱**。 |
| 影响 | 解锁态 webview 一旦被 XSS 或恶意页面注入，即可分块（`PLATFORM_BLOB_MAX`，约 8MB/块）读取本机当前用户可读的任意文件，如 `~/.ssh/id_rsa`、凭据、配置；capabilities 层无法覆盖该自定义命令，必须在 Rust 侧自证安全。 |
| 修复方案 | ① `platform.file.pick`/系统对话框签发**句柄令牌**，`read_chunk(handle,offset,len)` 只认句柄、不再接受裸路径；② 若保留路径入参，必须规范化 + 允许根目录白名单 + 拒绝 `..`/绝对路径越界/符号链接；③ 统一 IPC 中间件做鉴权/校验/错误信封，IO 错误不得映射为 `NotImpl`；④ 覆盖 `platform.file.save` 等其余文件命令，避免只堵 `read_chunk`。 |
| 回归测试 | 扩充现有 `ui/src-tauri/tests/bridge_files_auth.rs`：绝对路径、`../` 穿越、符号链接、未授权根目录、伪造/过期句柄一律拒绝；`platform.file.pick` 签发的合法句柄分块成功且 offset/len 越界返回 `Validation`；断言错误码不是 `NotImpl`。PR-4 WIP 另新增 `ui/src-tauri/tests/bridge_file_handle_auth.rs`（**未合入**，合入后作为主回归）。 |
| 当前状态 | **修复中·PR-4（文件句柄令牌）**。本地工作树 `wt/file-handle`（分支 `p2/file-handle` @`9fe3a6d`）有**未提交**改动：新增 `ui/src-tauri/src/app_state/file_handles.rs`、`ui/src-tauri/tests/bridge_file_handle_auth.rs`、`apps/desktop-web/src/win/service/file-chunk.ts` 与 `file-chunk.test.ts`，并改 `platform.inc`、`app-service.ts`、`core-contract.ts` 等。截至 2026-12-11 `gh pr list --head p2/file-handle` 为空，**未开 PR、未合入 `b0d1985`**。 |

### 2.2 Q-21 · `win_control` 绕过锁策略（P2，任务书标 P1 待确认）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-21** / IR-072（R-05）/ 审计 **P2**（任务书口头标 P1，见 §7） |
| 来源 | `06:188`（Q 表）、`:219`（§5.1）；`07:173`（IR-072） |
| 证据（实测） | `ui/src-tauri/src/win.rs:127-188`：`#[tauri::command] pub fn win_control(...)`，match `action` 直接 `window.set_always_on_top/minimize/maximize/close/fullscreen/resize/show/restore/center`，**无锁检查、无 catalog 校验、无统一错误信封**（错误 `map_err(|e| e.to_string())`）；命令注册在 `ui/src-tauri/src/lib.rs:175`。`contracts/lock-policy.json:12-15` 的 allow 仅覆盖 core action `platform.window.minimize/toggle_maximize/close/fullscreen`；core_dispatch 的锁三态执行在 `ui/src-tauri/src/core_bridge/dispatch.inc:21-34`，`win_control` 不经此路径。 |
| 影响 | 应用锁屏态前端仍可 invoke `win_control show/restore/resize/pin/minimize/maximize/close/fullscreen`，绕过锁策略；与 `platform.window.*` 形成两套命令面与两套错误形状，存在漂移与越权窗口操作风险。 |
| 修复方案 | `win_control` 内部转调 dispatch 同款锁/校验/错误映射，或直接并入 `platform.window.*` 并删除第二命令面；锁策略扩展覆盖该命令；删除重复实现（对应 `09` MERGE 决策）。 |
| 回归测试 | 扩充现有 `ui/src-tauri/tests/lock_gate.rs` 与 `ui/src-tauri/tests/ui_commands.rs`：锁定态 invoke 各 `win_control` action 必须被拒并返回统一错误信封（`FORBIDDEN`/`UNAUTH`），解锁态正常；断言不存在绕过 dispatch 的第二窗口命令面。 |
| 当前状态 | **修复中·PR-5（桌面安全）**。本地工作树 `wt/sec-desktop`（分支 `p2/sec-desktop` @`a7e30fa`）有**未提交**改动，含 `ui/src-tauri/src/win.rs`、`tauri.conf.json`、`apps/desktop-web/src/host-config.test.ts`、`scripts/check-tauri-host.mjs` 等。`gh pr list --head p2/sec-desktop` 为空，**未合入**；该工作树基于 `a7e30fa`，落后 `b0d1985`（含 Android v2 合并），合入前需 rebase。 |

### 2.3 Q-22 · CSP 加固不全 + `withGlobalTauri`（P2，任务书标 P1 待确认）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-22** / IR-073（R-20）/ 审计 **P2**（任务书口头标 P1，见 §7） |
| 来源 | `06:189`（Q 表）、`:225`（§5.2）、`:228`（updater 矛盾）；`07:174`（IR-073） |
| 证据（实测） | `ui/src-tauri/tauri.conf.json:10`：`"withGlobalTauri": true`（向任意页面脚本暴露 `__TAURI__`）；`:33` CSP 为 `default-src 'self'; img-src 'self' data: blob:; media-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`，**缺显式 `script-src`（回退 default-src）、`object-src 'none'`、`base-uri 'self'`、`frame-ancestors 'none'`**，且 `style-src 'unsafe-inline'`。`ci/jobs/desktop/tauri.release.override.json:5`：`"createUpdaterArtifacts": true`，但 `Cargo.toml` 无 `tauri-plugin-updater`、`app.update.check` 恒 `NOT_IMPLEMENTED`（`06:228`），产出无法使用的 updater 工件。 |
| 影响 | 内联样式与全局 Tauri 暴露扩大 XSS 攻击面；缺 object/base/frame 防护；updater 工件与签名/插件支撑矛盾，给人"已具备更新校验"的假象。 |
| 修复方案 | 补 `script-src 'self'`、`object-src 'none'`、`base-uri 'self'`、`frame-ancestors 'none'`，评估收敛 `style-src 'unsafe-inline'`；评估关闭 `withGlobalTauri`；updater 要么接插件 + 签名/哈希一致，要么移除 `createUpdaterArtifacts`。 |
| 回归测试 | 扩充现有 `apps/desktop-web/src/host-config.test.ts`（`06:226` 已具备静态交集断言）：新增 CSP 四项缺项与 `withGlobalTauri` 关闭断言；Rust 侧加 `tauri.conf.json` 解析/断言测试；补运行时 CSP 违规上报断言（`06:408` 指出当前缺失）。 |
| 当前状态 | **修复中·PR-5（桌面安全）**，与 Q-21 同批（`wt/sec-desktop` WIP 改 `tauri.conf.json` 与 `host-config.test.ts`）；未开 PR、未合入 `b0d1985`。 |

### 2.4 Q-23 · Android/Rust token 明文落盘（P1）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-23** / IR-028（A-12）/ **P1** |
| 来源 | `06:190`（Q 表）、`:230-237`（§5.3）；`07:129`（IR-028） |
| 证据（实测） | `crates/ffi/src/core_handle.rs:598-614`：`CoreHandle::open` 走 `data_dir/secrets.tsv` **明文文件后端**，`:598-601` 源码自警"仅适合开发/调试；生产壳应改用 `open_with_secrets`"，`:606-614` 为 `fn open`，`:608-611` 打开时向 stderr 打明文警告；`:616` 为 `open_with_secrets`（内存后端，不落 `secrets.tsv`）文档注释。`crates/ffi/src/client/mod.rs:1178-1184`：登录/兑换成功后 `self.set_token(...)`（`:1178`）、`cache.set_meta("token", &access_token)`（`:1182`）、`cache.set_meta("refresh_token", ...)`（`:1183-1184`）落独立 SQLite `client.db` meta。Android 侧无 `androidx.security:security-crypto`（`06:233`，WIP `app/build.gradle.kts:112-138`）；`AndroidManifest.xml:23` `android:allowBackup="false"` 仅部分缓解。 |
| 影响 | root/备份/调试场景下核心密钥与 access/refresh token 可被读取；Android 无 Keystore 封装，明文 `secrets.tsv` 在 Android 运行时是否被选中属 `[未验证]`（`06:236`）。 |
| 修复方案 | 生产路径强制 `open_with_secrets` 内存后端 + Android Keystore / iOS Keychain 封装；`secrets.tsv` 仅用于测试/降级并显式标注；迁移旧明文并删除；token/refresh 在 client.db 加密存储；`allowBackup=false` 不替代加密。 |
| 回归测试 | FFI 层：明文后端在生产构建被拒或显式告警、`open_with_secrets` 不落盘；client meta token 加密与旧明文迁移测试。Android 侧 Keystore 封装单测（当前 main Android 测试为 0，需先补测试基建）；`AndroidManifest.xml` allowBackup 配置断言。 |
| 当前状态 | **待修·已排期**（IR-028，跨域安全加固，不在 PR-3/4/5 范围内；`b0d1985` 默认后端仍为明文）。 |

### 2.5 Q-24 · 服务端 mount 鉴权覆盖不全（P2，原审计标"未验证全覆盖"）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-24** / IR-074（S-11、S-29）/ **P2**（IR-074 状态为"未验证"，不得当确定越权结论） |
| 来源 | `06:191`（Q 表）、`:252`（§5.5）；`07:175`（IR-074）；`03-server-api.md` 鉴权专节 |
| 证据（实测） | `server/src/mount_common.rs:13-21`：`actor_of` 只从 Bearer + sessions 表取 actor（`lookup_token`），不信请求体；`:36-56`：`authed_json` 公共前置（失败 401/400），文件头注释 `:1-5` 说明**仅 commerce/discovery/ai 三个 mount 共享**。正面样例：`server/src/media_mount.rs:67-78`（`may_read_conversation/may_read_group/visible_groups`）、`:381-389`（`media_upload_owner` owner 查询）。calls/content/favorites/search/withdrawal/identity 等 mount 的鉴权未逐 handler 核对（`06:252` `[未验证]`）。 |
| 影响 | 若某 mount 从 body/query/path 自报 `user_id` 即越权；本轮未发现确定越权，但"全覆盖"未验证，需先核实再定级。 |
| 修复方案 | 所有 mount 统一走 `actor_of`/`authed_json`；加"handler 内禁止从 body/query/path 取 user_id"静态扫描进 CI；逐 handler 补资源守卫（`require_member`/`require_group_role`/`require_owner`，见 `03:772`）；补越权负向测试。 |
| 回归测试 | 扩充现有 `server/tests/media_mount.rs`，并为 calls/content/favorites/search/withdrawal/identity 各补越权负向测试：body/query/path 自报 user_id 被忽略、仅 session actor 生效、非成员/非 owner 返回 403；CI 静态扫描。 |
| 当前状态 | **待修·已排期**（IR-074）。本地分支 `p2/sec-server`（`wt/sec-server` @`b0d1985`）当前**无改动**，尚未开工；须先完成逐 handler 全覆盖核实，再决定是否升级为确定条目。 |

### 2.6 Q-25 · 附件路径：服务端正面、桌面读文件无沙箱（P0/P1）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-25** / IR-002（与 Q-20 同根因）/ **P0/P1**（桌面本地读面 P0；服务端附件面 P1 风险低） |
| 来源 | `06:192`（Q 表）、`:253`（§5.5）；`07:103`（IR-002） |
| 证据（实测） | 服务端：`server/src/media_mount.rs:204-261`（`upload_part`，`:211` `actor_of`、`:228` 单 chunk 限长、`:242` `spawn_blocking`）；`:329-377`（`complete_parts`，`:335` `actor_of`、`:343` `media.upload_complete(&actor,&id,...)`、`:360-362` `MediaError::Forbidden`→403）；`:381-389` `media_upload_owner` 查 owner。桌面：`ui/src-tauri/src/core_bridge/platform.inc:865-890` 裸路径（同 Q-20）。底层 `crates/features/media/src/uploads.rs` 落盘路径消毒在 `06:253` 标 `[未验证]`。 |
| 影响 | 服务端 upload_id 作为 Path 参数交 media 服务、mount 层鉴权 + owner + 大小/越界校验，附件越权风险低；桌面侧本地文件读取为 P0（见 Q-20）。 |
| 修复方案 | 服务端补 upload_id/对象键含 `../`、绝对路径、超长、空字节的拒绝测试，并在底层 media crate 做 `canonicalize` + 根目录约束；桌面按 Q-20 句柄沙箱统一治理。 |
| 回归测试 | 扩充 `server/tests/media_mount.rs`：路径穿越/空字节/超长 upload_id、非 owner 访问与上传、分片越界/超限/摘要冲突分别返回 400/403/404/409；桌面侧复用 Q-20 的 `bridge_files_auth.rs`/`bridge_file_handle_auth.rs` 回归。 |
| 当前状态 | **修复中·PR-4**（桌面读面与 Q-20 同根因，随文件句柄令牌修复）；服务端路径穿越测试补强随 PR-4 或后续服务端 PR，本分支不含。 |

### 2.7 Q-26 · `app.state` 缺失 panic 面（P3）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-26** / IR-100 / **P3** |
| 来源 | `06:193`（Q 表）、`:244`（§5.4）；`07:201`（IR-100） |
| 证据（实测） | `ui/src-tauri/src/lib.rs:82`：`.manage(core_bridge::CoreState::new())` 无条件注册，故当前状态必然存在；`ui/src-tauri/src/core_bridge/platform.inc:385,433,451,707,782,801` 共 6 处 `let core = app.state::<CoreState>();`，Tauri v2 在状态缺失时会 panic。生产代码 `.unwrap()/.expect()/panic!` 实测为 0（`06:242` 正面）。 |
| 影响 | 未来早期启动路径或状态未 `manage` 时，单个命令 panic 可能中断进程；**当前 `b0d1985` 因 `lib.rs:82` 无条件 manage 而不可触发**，属防御性残留，不得写成线上崩溃。 |
| 修复方案 | `app.state` 改 `try_state` 并返回 `BridgeError`；dispatch 统一 `catch_unwind` → `INTERNAL` 错误信封；panic 计数与日志；panic 面静态扫描进 CI。 |
| 回归测试 | 新增 IPC panic 负向测试（落点 `ui/src-tauri/tests/bridge_call_auth.rs` 或 `core_bridge_e2e.rs`）：状态缺失/异常参数路径返回错误信封而非 panic；`try_state` 改造后断言无 panic 逃逸。 |
| 当前状态 | **待修·已排期**（IR-100，P3）。 |

### 2.8 Q-27 · 日志 PII / 凭据错误链（P3）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **Q-27** / IR-090（S-22）/ **P3** |
| 来源 | `06:194`（Q 表）、`:249-250`（§5.5）；`07:191`（IR-090） |
| 证据（实测） | `server/src/routes/dev.rs:65`：`tracing::info!(user = %user_id, "issued TURN rest credentials");`（任务书给定 `:66` 偏移 1，见 §7）；`server/src/stack/hub.rs:81-83`：Device 分支 `tracing::info!(%user_id, %device_id, dropped, ...)`，日志语句实在 `:83`；`ui/src-tauri/src/core_bridge/platform.inc:399,439,463,596`：secrets keyring 降级 `eprintln!` 带 `{e}` 错误链（`:399` 读取失败、`:439` 写入失败、`:463` 删除失败、`:596` Windows ACL 收紧失败），可能含底层路径。未发现 token/phone/body 明文落日志（`06:250` 正面）。 |
| 影响 | user_id/device_id 等标识符与 secrets 错误细节进入结构化日志/崩溃上报，聚合侧存在隐私与信息泄露风险；密钥值本身未发现落日志。 |
| 修复方案 | 日志字段分级与 PII redact（user_id 哈希/脱敏、device_id 分级）；secrets 错误不回传底层绝对路径；统一 redact 中间件 + 日志字段白名单静态扫描。 |
| 回归测试 | 日志 redact 单测：user/device 标识符脱敏、secrets 错误不含绝对路径与密钥值；`tracing::info!` 字段白名单扫描；断言日志中无 token/phone/请求体明文。 |
| 当前状态 | **已修复·PR #488**（IR-090，P3，server 半）：新增 `server/src/redact.rs` 单一脱敏实现 `redact_value`（手机号/邮箱/长 token·session 掩码，短 opaque id 透传），替换 `server/src/routes/dev.rs`（TURN/faucet）与 `server/src/stack/hub.rs`（User/Device）裸打印；`ui/src-tauri/src/core_bridge/platform.inc` 桌面桥归另一 PR，本 PR 未改动。 |

### 2.9 S-01 · 匿名可枚举 profile（P2）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **S-01** / IR-071 / **P2** |
| 来源 | `03-server-api.md:400`（S-01）、`:467,:477`；`07:172`（IR-071）；`08-target-architecture.md:283` |
| 证据（实测） | `crates/platform/src/users.rs:29`：`.route("/api/profile/{user_id}", get(public_profile))`，路由无 `Authed` 提取器；`crates/platform/src/users.rs:285-298`：`async fn public_profile(State(platform), Path(user_id))` 仅校验 id 格式后返回 `PublicProfile { user_id, name, avatar }`（`:293-297`），无登录态/字段白名单/限流。 |
| 影响 | 任意匿名者可遍历 user_id 枚举用户 name/avatar（当前仅公开字段，风险有限，P2）；缺速率限制与枚举防护。 |
| 修复方案 | 强制登录（加 `Authed`）或匿名仅返回公开字段白名单；加速率限制与枚举防护；返回字段最小化。 |
| 回归测试 | `crates/platform/tests/api.rs::anonymous_profile_enumeration_is_uniform`（existing/missing/伪造 token 三者 401 且 body 逐字相等、code=unauthorized）、`profile_write_then_read`（自己含 signature / 他人最小集 / 匿名 401）、`public_profile_unknown_id_is_404`；`tests/security/tests/sweep.rs::anonymous_profile_is_uniformly_rejected_and_others_see_minimal_fields`（security workspace 端到端）；域单测 `domain/profile_visibility.rs` 4 项。 |
| 当前状态 | **已修复·PR #488**（IR-071）：权限判定收敛到 `crates/platform/src/domain/profile_visibility.rs` 单一实现点，handler 仅声明 `OptionalAuthed` 并调 `Platform::profile_view`；匿名在查库前统一 401，已登录按 自己/好友/同群/其他登录用户 投影（他人仅 `{user_id,name,avatar}`，`signature` 仅本人）。契约派生产物已同步：`security/threat-model/authz-matrix.json`（`auth=optional` + 测试标识）、`tools/source-audit/sourceaudit/authz.py`（识别 OptionalAuthed 第三语义并强制函数体走权限层，否则 `AUTHZ-OPTIONAL-NO-PERMISSION`）。历史发布清单（`docs/win-*.md`、`docs/release-0.4.2.md` 等）中 `PublicProfile` 的"公开 200/404"为 0.4.2 时点记录，未大面积改写，留待后续文档轮次统一。 |

### 2.10 S-04 · 建群幂等裸 key 跨用户碰撞（P1）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **S-04** / IR-019（合并 S-17）/ **P1** |
| 来源 | `03-server-api.md:403`（S-04）、`:528`；`07:120`（IR-019）；`08:287`；`09:66` |
| 证据（实测） | `crates/platform/src/db/schema.rs:13-17`：`CREATE TABLE idempotency (key TEXT PRIMARY KEY, response TEXT NOT NULL, created_at INTEGER NOT NULL)`——裸 `key` 主键、无 user 维度、无 TTL（`:18` 起为下一表 `conv_owner`）。`crates/platform/src/domain/groups.rs:76-86` `replay_idempotent(key)` 与 `:88-94` `remember_idempotent(key,response)` 直接使用调用方 key；`:123-157` `create_group` 不做 key 前缀。handler `crates/platform/src/groups.rs:60-105`：`:67` 取 `Idempotency-Key` 头，`:72` replay、`:102` remember 均原样透传；`authed.user_id` 仅用于 owner（`:80`），**未进入幂等键**。 |
| 影响 | 跨用户同 key 碰撞：用户 B 复用 A 的 `Idempotency-Key` 会重放 A 的 `{group_id,members}`，造成信息泄漏与错误幂等命中；幂等表无 TTL 无限增长（S-17）。 |
| 修复方案 | 幂等表改复合主键 `(user_id,key)` + `request_hash` + TTL 清理 + 事务内占位；建群 key 加 `group.create:{user_id}:` 前缀；同键异参返回 409，同参返回首次已存 response。 |
| 回归测试 | 在 `crates/platform/tests/` 新增建群幂等测试：跨用户同 key 不碰撞、同参重放返回首次结果、同键异参 409、TTL 清理；与 S-05/S-06 共用幂等测试基建。 |
| 当前状态 | **待修·已排期**（IR-019）。**注意**：PR-3 本地工作树 `wt/wallet-idem` 同时修改了 `crates/platform/src/domain/groups.rs`、`crates/platform/src/groups.rs`、`crates/platform/src/db/schema.rs`，可能涉及同一幂等表改造；但截至 2026-12-11 无 PR、未合入，**不得据此宣称 S-04 已修**。PR-3 合入时须按上述证据逐条核对（复合主键 / user 前缀 / TTL / 异参 409）是否真正满足。 |

### 2.11 S-05 · 钱包幂等事后落库、崩溃可重复扣款（P0）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **S-05** / IR-001（与 S-06 合并）/ **P0** |
| 来源 | `03-server-api.md:404`（S-05）、`:517,:530`；`07:102`（IR-001）；`00-summary.md:101`；`08:287,415` |
| 证据（实测） | `crates/platform/src/domain/wallet.rs:243-248`：`wallet_idem_store` 是**独立 `with_tx`**（`idem_gc` + `idem_insert`），在业务事务之外事后落库；`:267-289`：`create_redpacket` 扣款 + 插红包 + 流水是**另一个 `with_tx`**（`:272` `debit_if_sufficient`、`:275` `insert_redpacket`、`:278` `log_ledger`）；`:218-222` 注释自认"写账与记幂等不在一个事务里，进程恰好死在两者之间，重试会真的再转一次"。HTTP handler `crates/platform/src/wallet.rs:137-153` 先跑业务 offload，`:160` 才 `store_idem(...).await`。 |
| 影响 | 进程在"扣款成功 → 写幂等"之间崩溃，重试会重复扣款/重复发红包；并发同键双请求可同时 miss 并双写（资金损失，P0）。 |
| 修复方案 | 幂等行与业务写并入同一 `with_tx`，事务内 `INSERT ... ON CONFLICT (user_id,key) DO NOTHING` 占位抢锁；`request_hash` 比对、`in_progress` 租约、TTL；同键异参 409；并发以唯一键/行锁串行化（`08 §6.2`）。 |
| 回归测试 | 扩充现有 `crates/platform/tests/wallet/`（`idempotency.rs`、`transfer.rs`、`redpacket.rs`）；PR-3 WIP 新增 `crates/platform/tests/wallet/idem_tx.rs`（**未合入**）：并发同键 N=100 仅一次扣款/发红包且响应一致、在业务提交与幂等落库之间注入崩溃不双写、同键异参 409、`(user_id,key)` 唯一约束生效。 |
| 当前状态 | **修复中·PR-3（钱包幂等）**。本地工作树 `wt/wallet-idem`（分支 `p2/wallet-idem` @`9fe3a6d`）有**未提交**改动：`crates/platform/src/domain/wallet.rs`、`crates/platform/src/wallet.rs`、`db/schema.rs`、`domain/repo/wallet.rs`、`storage/migrate.rs`、`tests/wallet/main.rs`，新增 `tests/wallet/idem_tx.rs` 等。`gh pr list --head p2/wallet-idem` 为空，**未开 PR、未合入 `b0d1985`**。 |

### 2.12 S-06 · 红包并发双请求无事务内互斥（P0）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **S-06** / IR-001（与 S-05 合并）/ **P0** |
| 来源 | `03-server-api.md:405`（S-06）；`07:102`（IR-001）；`09:67` |
| 证据（实测） | `crates/platform/src/wallet.rs:137-161`：红包 HTTP handler 先 `replay_or_proceed` 前置查（`:139`），业务 `p.create_redpacket(...)`（`:144`），最后 `store_idem`（`:160`）；幂等表不参与扣款事务，无事务内占位/互斥。`crates/platform/src/domain/wallet.rs:267-289` 为红包扣款事务（同 S-05）。 |
| 影响 | 并发同键双请求无服务端互斥，可双发红包/双扣款（资金损失，P0）；与 S-05 同根因（幂等事后落库 + 无事务内占位）。 |
| 修复方案 | 同 S-05：`(user_id,key)` 唯一索引 + 事务内先 `INSERT ... ON CONFLICT` 占位，并发同键只有一个进入业务，其余等待/读首次结果；红包发放与扣款同事务。 |
| 回归测试 | 同 S-05 并发 100 次回归；额外覆盖红包领取/发放幂等、同键异参 409、并发响应一致性（含 seq/红包 id）。 |
| 当前状态 | **修复中·PR-3（钱包幂等）**，与 S-05 同一 WIP 工作树；未开 PR、未合入。 |

### 2.13 C-11 · Trivy 假门禁（P1，外部阻塞）

| 字段 | 内容 |
|---|---|
| 编号 / IR / 级别 | **C-11** / IR-038 / **P1**（安全假门禁） |
| 来源 | `05-ci-release-quality.md:27,:148,:231`；`07:139`（IR-038）；`05:542`；`adr/ADR-008:20` |
| 证据（实测） | `ci/jobs/generated/ci.yml:607`：image job 的 `if:` 条件（`full_tier`）；`:671`：Trivy 步骤 `exit-code: '0'`；`:674`：`run: python ci/jobs/server/summarize_image_scan.py trivy-server-image.json --fail-on none`。源片段 `ci/jobs/server/job.yml:67`（`exit-code: "0"`）、`:70`（`--fail-on none`）；豁免台账 `ci/jobs/policy/known-gaps.json:86` `OPS-IMAGE-SCAN-GATE`；live workflow `.github/workflows/ci.yml` 由 `ci/jobs/compose.py` 从片段生成并做 drift 校验（`11-external-blockers.md` B1）。 |
| 影响 | 镜像扫描只报告不失败，CRITICAL/HIGH 漏洞可进入发布；image job 在 `gate.needs` 中且 required，gate 绿不代表镜像无高危漏洞，给人"已扫描"的假象（假成功④）。 |
| 修复方案 | `exit-code: '1'` 并让 summarize 按 CRITICAL/HIGH 阈值失败（先在 `known-gaps.json` 建 baseline 与豁免台账，豁免需 owner/过期时间）；或显式把 image 移出 gate 并在文档标注"仅证据、不阻断"，消除"在 gate 里却不判定"的误导；扫描结果归档到 release 证据。 |
| 回归测试 | 扩充现有 `ci/jobs/tests/test_ci.py`：断言 generated 与 live workflow 的 Trivy `exit-code` 非 0、summarize `--fail-on` 为真实阈值而非 `none`、`OPS-IMAGE-SCAN-GATE` 台账字段完整；用含 CRITICAL 的镜像 fixture 验证 gate 变红、豁免镜像按台账放行。 |
| 当前状态 | **外部阻塞·需 workflow scope**（对应 `11-external-blockers.md` B1）。修复需改 `.github/workflows/**`（live `ci.yml`），当前 gh token 无 `workflow` scope；可先改 `ci/jobs/**` 片段与 `ci/jobs/generated/` 并跑 `ci/jobs/tests`，`.github/workflows/ci.yml` 的 diff 以 patch 交付用户手动 `git apply` 后推送；**不 push**。 |

---

## 3. Dependabot 13 条告警（A 套 · GitHub 安全页面口径）

> **来源与复现**：GitHub 仓库安全页面 / Dependabot API。2026-12-11 实测 `gh api repos/bear20252026/wxlike/dependabot/alerts?state=open&per_page=100` 返回 **13 条 open**（**2 high / 10 moderate / 1 low**），**全部为 npm 生态、全部归属 `apps/admin/package-lock.json`**。这是用户所说"13 条漏洞全修"最可能的直接所指（默认分支安全页恰好 13 条）；它与 §2 代码级 13 条（B 套）是巧合同数，**不是同一批问题**。

### 3.1 告警明细表（13 条，按告警号排序）

| 告警 | 严重度 | 包 | 受影响版本范围 | 公告修复版本（first_patched） | 归属文件 | GHSA |
|---|---|---|---|---|---|---|
| #67 | medium | `esbuild` | `<= 0.24.2` | `0.25.0` | `apps/admin/package-lock.json` | GHSA-67mh-4wv8-2f99 |
| #68 | medium | `vite` | `<= 6.4.1` | `6.4.2` | `apps/admin/package-lock.json` | GHSA-4w7w-66w2-5vf9 |
| #69 | medium | `vite` | `<= 6.4.2` | `6.4.3` | `apps/admin/package-lock.json` | GHSA-fx2h-pf6j-xcff |
| #70 | medium | `vite` | `<= 6.4.2` | `6.4.3` | `apps/admin/package-lock.json` | GHSA-v6wh-96g9-6wx3 |
| #71 | medium | `react-router` | `>= 6.4.0, < 7.18.0` | `7.18.0` | `apps/admin/package-lock.json` | GHSA-337j-9hxr-rhxg |
| #72 | medium | `react-router` | `>= 6.0.0, < 7.18.0` | `7.18.0` | `apps/admin/package-lock.json` | GHSA-wrjc-x8rr-h8h6 |
| #73 | medium | `vite` | `<= 6.4.3` | `6.4.4` | `apps/admin/package-lock.json` | GHSA-698v-4r3x-3vcv |
| #74 | **high** | `vite` | `<= 6.4.3` | `6.4.4` | `apps/admin/package-lock.json` | GHSA-587h-7wmj-h5pm |
| #75 | medium | `vite` | `<= 6.4.3` | `6.4.4` | `apps/admin/package-lock.json` | GHSA-r825-w8mm-5pxw |
| #76 | medium | `vite` | `<= 6.4.3` | `6.4.4` | `apps/admin/package-lock.json` | GHSA-rq7h-c2jc-7f22 |
| #77 | low | `vite` | `<= 6.4.3` | `6.4.4` | `apps/admin/package-lock.json` | GHSA-9jrq-w75r-8gcw |
| #78 | medium | `react-router` | `>= 6.4.0, < 7.18.3` | `7.18.3` | `apps/admin/package-lock.json` | GHSA-7m2v-44vx-v55w |
| #79 | **high** | `react-router` | `>= 6.0.0, < 7.18.3` | `7.18.3` | `apps/admin/package-lock.json` | GHSA-x8j4-g9rr-8j87 |

> 注：API 中包名为 `react-router`（`apps/admin/package.json` 直接依赖 `react-router-dom ^6.26.2`，lock 中 `react-router` 与 `react-router-dom` 均为 6.30.6，前者是后者的依赖）；`first_patched_version` 是该公告的最低修复版本，实际升级 PR 可能直接跨大版本（见 §3.3）。告警页：`https://github.com/bear20252026/wxlike/security/dependabot/<告警号>`。

### 3.2 为什么 OSV 那 9 条没扫到这 13 条（扫描输入范围差异，非漏报）

- §4 的 OSV 脚本（`osv_scan.py`）npm 输入**只包含 `apps/desktop-web/package-lock.json`（388 个 packages）与根 `package-lock.json`（`b0d1985` 下不存在）**；**`apps/admin/package-lock.json` 不在扫描目标清单内**（脚本第 41 行 `for rel in ["apps/desktop-web/package-lock.json", "package-lock.json"]`，第 42 行 `parse_npm`；`apps/admin/package-lock.json` 虽存在于工作树但未被列入）。
- 因此 `apps/admin` 的 13 条 npm 告警从未进入 OSV 批量查询；§4 的 9 条命中**全部是 crates.io（Rust）**，与这 13 条 npm 告警无交集。这是**扫描输入范围缺口**，不是 OSV 查询失败，也不代表 `apps/admin` 无漏洞。
- 补充：OSV 脚本本身具备 npm 解析能力（`parse_npm`），只是未把 `apps/admin` 纳入；后续若要统一扫描，应把 `apps/admin/package-lock.json`（以及其他存在的 lockfile）加入目标列表后重跑，并与 GitHub Dependabot 结果对账。
- 两套依赖扫描口径不同：Dependabot 是 GitHub 对默认分支 lockfile 的告警（含 GHSA、修复版本、严重度）；OSV 脚本是对锁定依赖批量查 OSV API（本次仅 Rust `unmaintained` 公告）。二者结果不可直接相加。

### 3.3 修复状态：`修复中·依赖升级（PR 另出）`，不得写"已关闭"

- **当前状态：`修复中·依赖升级（PR 另出）`**。截至 2026-12-11，`gh pr list --repo bear20252026/wxlike --state all` 可见两个 OPEN 的 dependabot 升级 PR 涉及 `apps/admin`：**#475**（分支 `dependabot/npm_and_yarn/apps/admin/npm_and_yarn-920cf31cdd`，npm_and_yarn group 2 updates）与 **#476**（分支 `dependabot/npm_and_yarn/apps/admin/multi-706bed34dc`，bump esbuild and vite）；二者**均未合并**。
- GitHub 仅在升级 PR **合并到默认分支 `main` 后**重新计算并关闭对应告警；合并前安全页面与 API 仍返回 open，**本文件不得标注"已修复/已关闭"**。
- 升级方向（任务口径；具体解析版本与 `npm audit` 实测结论由依赖升级另一条线产出，本文件不代笔）：`vite → 7`、`react-router-dom → 7.18.3`（公告最低修复为 7.18.0 / 7.18.3）、`esbuild → 0.25+`。其中 vite 5→7、react-router-dom 6→7 为跨大版本升级，需在 `apps/admin` 跑构建/回归并以 `npm audit` 复核。
- 合并后回填：PR 号、merge commit、`gh api .../dependabot/alerts?state=open` 复扫结果（归零或剩余告警号 + 豁免台账），并把本表状态改为"已关闭·<merge commit>"。

### 3.4 与代码级 13 条（B 套）的关系

- 无代码同源关系：例如 **`Q-20`（本仓 Tauri IPC 任意路径读，审计 P0）与 Dependabot `#79`（`apps/admin` 的 react-router high 公告）是完全无关的两件事**，仅数字同为 13。
- 闭合标准不同：A 套以"依赖升级合并 + Dependabot 告警关闭"为完成；B 套以"源码修复 + 回归测试 + 合入 main"为完成（见 §2、§6）。两套都要闭合，不得因数字相同而合并计数或互相替代。

---

## 4. 与 OSV 9 条依赖漏洞的口径差异（第三套口径 · 不可相加）

### 4.1 三类清单的本质区别

| 维度 | 代码级 13 条（B 套，本文件 §1/§2） | OSV 9 条依赖命中（§4.2） |
|---|---|---|
| 来源 | Phase 1 人工代码审计（Q/S/C 编号 + IR 登记） | OSV API 对锁定依赖的批量查询（`osv_scan.py`） |
| 对象 | 本仓**源码/配置/CI** 中的缺陷（IPC、鉴权、幂等、日志、门禁） | 第三方 Rust crate 的**维护状态/公告**（Cargo.lock 条目） |
| 证据形态 | `file:line` 源码证据 + 影响链 + 修复/回归方案 | 包名/版本 + RUSTSEC ID + OSV 公告 |
| 可利用性 | 多数有明确代码路径与影响（P0/P1） | 全部为 `unmaintained` 类，**无 CVE、无 fixed 版本**，未证明可利用链 |
| 修复方式 | 改本仓代码/配置/测试（PR-3/4/5 等） | 升级/替换依赖（多数无上游修复版本，需换库或接受风险+台账） |
| 计数关系 | **13（代码级）** | **9（Rust 依赖卫生）** |

> A 套 Dependabot 13 条（§3）是第三套口径（npm / GitHub 安全页面），不在本表两列内；**三套数字不可相加**。

**结论：代码级 13 条（B）、Dependabot 13 条（A）、OSV 9 条是三个不同口径的集合，不能相加为"35 条漏洞"，也不能互相替代。** 修依赖不解决 Q-20 任意路径读；修代码也不消除 `unmaintained` 依赖的卫生债；OSV 9 条与 Dependabot 13 条分属 Rust/npm 两个生态、扫描输入不同。若未来重新扫描得到多于/少于 13 条代码级问题，**以实际扫描/复核结果为准**并更新本文件，不得为凑数硬凑。

### 4.2 OSV 扫描结果（1325 个锁定依赖，命中 9 条）

- 扫描口径：解析根 `Cargo.lock` 与 `ui/src-tauri/Cargo.lock`（跳过无 `source` 的本地 path crate）+ `apps/desktop-web/package-lock.json`（388 个 packages）与根 `package-lock.json`（`b0d1985` 下不存在，解析为空），按 `(ecosystem,name,version)` 去重，POST `https://api.osv.dev/v1/querybatch`（900/批）。**注意：`apps/admin/package-lock.json` 不在输入清单内**（见 §3.2），故 A 套 13 条 npm 告警不在本结果中。
- 结果：**`deps_scanned = 1325`，`raw_hits = 9`**；9 条**全部是 crates.io（Rust）的 `unmaintained`/`no longer maintained` 公告，affected 区间均为 `introduced: 0.0.0-0` 且无 `fixed` 事件（无修复版本）**。

| # | 包 | 版本 | OSV/RUSTSEC ID | 性质（OSV summary 实测） | 去重后归属 lock |
|---|---|---|---|---|---|
| 1 | `paste` | 1.0.15 | RUSTSEC-2024-0436 | paste 已停止维护/仓库归档（建议 `pastey`） | `ui/src-tauri/Cargo.lock` |
| 2 | `fxhash` | 0.2.1 | RUSTSEC-2025-0057 | fxhash 不再维护（建议 `rustc-hash`） | `ui/src-tauri/Cargo.lock` |
| 3 | `bincode` | 1.3.3 | RUSTSEC-2025-0141 | bincode 团队永久停止开发，1.3.3 视为完整版本 | `ui/src-tauri/Cargo.lock` |
| 4 | `audiopus_sys` | 0.2.2 | RUSTSEC-2026-0150 | audiopus_sys is unmaintained | `ui/src-tauri/Cargo.lock` |
| 5 | `zvariant` | 5.15.1 | RUSTSEC-2026-0370 | zvariant is unmaintained | `ui/src-tauri/Cargo.lock` |
| 6 | `zbus_names` | 4.3.5 | RUSTSEC-2026-0371 | zbus_names is unmaintained | `ui/src-tauri/Cargo.lock` |
| 7 | `zvariant_derive` | 5.15.1 | RUSTSEC-2026-0372 | zvariant_derive is unmaintained | `ui/src-tauri/Cargo.lock` |
| 8 | `basic-toml` | 0.1.10 | RUSTSEC-2026-0374 | basic-toml is unmaintained | 根 `Cargo.lock` |
| 9 | `chrono` | 0.4.45 | RUSTSEC-2026-0543 | chrono is unmaintained（建议 `jiff`/`time`） | `ui/src-tauri/Cargo.lock` |

**分布与去重说明**：脚本按 `(eco,name,ver)` 去重、后解析的 lock 覆盖 `file` 字段，故记录为 **ui lock 8 条 + 根 lock 1 条（basic-toml）**。物理上 `paste/fxhash/bincode/audiopus_sys/chrono` 在两个 `Cargo.lock` 中都有同版本条目（已 `grep` 核实），`zvariant/zbus_names/zvariant_derive` 仅 ui lock，`basic-toml` 仅根 lock。

### 4.3 反向依赖（从两个 Cargo.lock 实算，跨 target 合并）

> 本机**无 `cargo` 二进制**（`which cargo` 为空，见 `11-external-blockers.md` B9），以下为直接解析 lock 依赖边得到的**全 target 反向边**；未做 `cargo tree --target` 过滤。

- `fxhash 0.2.1` ← `sctp-proto 0.3.0` ← `str0m 0.9.0`（`str0m → sctp-proto` 已核，任务书链成立）。
- `zvariant 5.15.1` / `zbus_names 4.3.5` / `zvariant_derive 5.15.1` ← `zbus 5.19.0`（`zbus → zvariant/zbus_names`、`zvariant_derive → zvariant` 已核）；`zbus 5.19.0` ← `tauri-plugin-notification 2.8.1`（lock 依赖串为 `"zbus 5.19.0"`，带版本后缀，已核）。
- `bincode 1.3.3` ← 自有 crate **`wxlike-core`、`wxlike-net`、`wxlike-wire`、`wxlike-client-web`、`wxlike-dpage`**（lock 实算 5 个；任务书 shorthand "wxlike-core/message/net/rtc" 与实际 crate 名不完全一致，以 lock 为准）。
- `paste 1.0.15` ← `boa_string`、`nokhwa`；`chrono 0.4.45` ← `rmcp`、`schemars`、`serde_with`；`basic-toml 0.1.10` ← `askama_derive`；`audiopus_sys 0.2.2` ← `opus`。
- 任务书称 `paste/chrono/basic-toml/audiopus_sys` 在 x86_64-linux target 下 `cargo tree` 打不出来（属其他 target 的锁条目）；本轮因无 cargo **未复跑 target 过滤**，仅提供 lock 全量反向边，该 target 归属结论待有 cargo 环境时复核。

### 4.4 处置建议（依赖卫生，非代码级 13 条）

- 9 条均无 fixed 版本，**不能靠 `cargo update` 升级消除**；应按反向依赖评估替换（如 `paste→pastey`、`fxhash→rustc-hash`、`chrono→jiff/time`、`basic-toml` 换 `toml`、`zvariant/zbus` 系随 `tauri-plugin-notification` 升级）或在 `ci/jobs/policy/known-gaps.json` 登记**带 owner/过期时间的风险接受台账**。
- `bincode` 为自有 `wxlike-core/net/wire` 直接依赖，替换需评估序列化兼容（旧数据/跨端），优先级高于纯传递依赖。
- 依赖扫描应与代码级安全审计**分章、分口径**跟踪；OSV 命中数不参与"代码级 13 条"的完成度统计，也不替代 Dependabot 13 条（§3）的升级闭合。

### 4.5 未交叉验证声明

本机**无 `cargo-audit`、`trivy`、`osv-scanner`**（`which` 均为空），因此 9 条结果**仅由 OSV HTTP API（`api.osv.dev`）批量查询得到，未用官方扫描器交叉验证**；公告 summary/affected 区间已抽样经 `api.osv.dev/v1/vulns/<ID>` 复核（9 条均无 `fixed` 事件）。CI 中的 Trivy 镜像扫描是另一套口径（见 C-11），与本依赖锁文件扫描不共用结果。

---

## 5. 扫描口径与可复现命令

### 5.1 基线与工作树

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/findings
git rev-parse HEAD          # 期望 b0d1985（main @ PR #481）
git branch --show-current  # p2/findings
git status --short          # 撰写前干净；提交后仅本文件与 06 文档索引行
```

### 5.2 代码级 13 条证据行号复核（`grep -n` / `sed -n`）

```bash
# Q-20
sed -n '6,10p'  ui/src-tauri/capabilities/default.json
sed -n '865,890p' ui/src-tauri/src/core_bridge/platform.inc   # 裸 File::open 在 871
# Q-21
sed -n '127,188p' ui/src-tauri/src/win.rs
sed -n '12,15p'  contracts/lock-policy.json
# Q-22
sed -n '10p;33p' ui/src-tauri/tauri.conf.json
sed -n '5p' ci/jobs/desktop/tauri.release.override.json
# Q-23
sed -n '598,616p' crates/ffi/src/core_handle.rs
sed -n '1178,1184p' crates/ffi/src/client/mod.rs
# Q-24
sed -n '13,21p;36,56p' server/src/mount_common.rs
sed -n '67,78p;381,389p' server/src/media_mount.rs
# Q-25
sed -n '204,261p;329,377p' server/src/media_mount.rs
# Q-26
sed -n '82p' ui/src-tauri/src/lib.rs
grep -n 'app.state::<CoreState>' ui/src-tauri/src/core_bridge/platform.inc
# Q-27
sed -n '65p' server/src/routes/dev.rs
sed -n '81,83p' server/src/stack/hub.rs
grep -n 'eprintln!' ui/src-tauri/src/core_bridge/platform.inc   # 399/439/463/596
# S-01
sed -n '29p' crates/platform/src/users.rs
sed -n '285,298p' crates/platform/src/users.rs
# S-04
sed -n '13,17p' crates/platform/src/db/schema.rs
sed -n '76,94p;123,157p' crates/platform/src/domain/groups.rs
sed -n '60,105p' crates/platform/src/groups.rs
# S-05 / S-06
sed -n '243,248p;267,289p' crates/platform/src/domain/wallet.rs
sed -n '218,222p' crates/platform/src/domain/wallet.rs
sed -n '137,161p' crates/platform/src/wallet.rs
# C-11
sed -n '607p;671p;674p' ci/jobs/generated/ci.yml
sed -n '67p;70p' ci/jobs/server/job.yml
```

### 5.3 OSV 依赖扫描复现（Rust + desktop-web npm；不含 apps/admin）

原始扫描脚本与结果（agent 工作区，仓库外）：

- 脚本：`/home/user/.doubao/agent_mode/workspace/osv_scan.py`（`ROOT` 硬编码为 `.../wt/p2`；解析 2 个 Cargo.lock + npm 输入 `apps/desktop-web/package-lock.json`、根 `package-lock.json`（后者在 `b0d1985` 缺失），去重后批量查 OSV；**npm 输入不含 `apps/admin/package-lock.json`**）。
- 原始结果：`/home/user/.doubao/agent_mode/workspace/osv_result.json`（`deps_scanned=1325, raw_hits=9`）。

对本工作树（`wt/findings` @ `b0d1985`）复跑（只读，不写仓库）：

```bash
sed 's#/wt/p2#/wt/findings#' /home/user/.doubao/agent_mode/workspace/osv_scan.py \
  > /tmp/osv_scan_findings.py
python3 /tmp/osv_scan_findings.py > /tmp/osv_findings_rerun.json
python3 -c "import json;d=json.load(open('/tmp/osv_findings_rerun.json'));print(d['deps_scanned'],d['raw_hits'])"
# 期望输出：1325 9
```

> 说明：原始扫描在 `wt/p2`（@`9fe3a6d`）执行；已 `diff -q` 确认其两个 `Cargo.lock` 与 `wt/findings`（@`b0d1985`）**逐字节一致**，且 2026-12-11 对 `wt/findings` 复跑得到相同的 1325/9 与相同 9 个 ID。

### 5.4 官方工具交叉验证（本机缺失，待补）

```bash
which cargo-audit trivy osv-scanner   # 本机均为空 → 未交叉验证
# 有工具链时建议：
#   cargo audit --file ui/src-tauri/Cargo.lock   # 及根 Cargo.lock
#   osv-scanner scan --lockfile ui/src-tauri/Cargo.lock
#   trivy fs --scanners vuln ui/src-tauri/Cargo.lock
```

---

## 6. 状态台账（跟进用）

### 6.1 A 套 · Dependabot 13 条（npm / GitHub 安全页面口径）

| 状态 | 条目 | 依据 / 下一步 |
|---|---|---|
| 修复中·依赖升级（PR 另出） | Dependabot **#67–#79 共 13 条**（react-router 4 / vite 8 / esbuild 1，全部在 `apps/admin/package-lock.json`） | 在途 OPEN PR **#475**、**#476**（均未合并）；升级方向 vite→7、react-router-dom→7.18.3、esbuild→0.25+。**合并到 main 前 GitHub 仍报 open，不得写"已关闭/已修复"**；合并后用 `gh api repos/bear20252026/wxlike/dependabot/alerts?state=open` 复扫并回填 merge commit。明细见 §3。 |

### 6.2 B 套 · 代码级 13 条（审计 IR 口径）

| 状态 | 条目 | 依据 / 下一步 |
|---|---|---|
| 修复中·PR-3 | S-05、S-06 | 本地 `wt/wallet-idem`（`p2/wallet-idem`）未提交 WIP，新增 `tests/wallet/idem_tx.rs`；开 PR 后回填 PR 号与 commit，合入前不得标已修 |
| 修复中·PR-4 | Q-20、Q-25 | 本地 `wt/file-handle`（`p2/file-handle`）未提交 WIP，新增 `app_state/file_handles.rs`、`bridge_file_handle_auth.rs`；同上 |
| 修复中·PR-5 | Q-21、Q-22 | 本地 `wt/sec-desktop`（`p2/sec-desktop` @`a7e30fa`）未提交 WIP；合入前 rebase 到 `b0d1985` |
| 待修·已排期 | Q-23、Q-24、Q-26、Q-27、S-01、S-04 | 按 `10-migration-roadmap.md` RC-6/RC-5 排期；Q-24 先完成全覆盖核实，S-04 注意 PR-3 WIP 是否顺带覆盖 |
| 外部阻塞·需 workflow scope | C-11 | `11-external-blockers.md` B1；先改 `ci/jobs/**` + `generated/` 并跑 `ci/jobs/tests`，live workflow diff 走 patch 交付 |

> 状态更新规则：B 套 PR 合入 main 并补齐对应回归测试后，把本表与 §2 各条状态改为"已修复·<merge commit>"，并附 CI run id；A 套在升级 PR 合并、Dependabot 复扫关闭后改为"已关闭·<merge commit>"。**禁止在合入前预支"已修/已关闭"**。

---

## 7. 复核偏差清单（与任务给定行号/口径不一致处）

以下为 2026-12-11 在 `b0d1985` 实测与任务书给定值的差异，**以实测为准**：

| 条目 | 任务书给定 | 实测（`b0d1985`） | 说明 |
|---|---|---|---|
| Q-27 `routes/dev.rs` | `:66` | 日志语句在 **`:65`**（`:66` 是返回元组起始 `(`） | `06:194` 与 `06:249` 也写 `:66`，属同一旧偏移；本文件按实测写 `:65`。 |
| Q-24 `mount_common.rs` | `:40-57` | 文件共 **56 行**；`authed_json` 函数体 **`:41-56`**（文档注释 `:36-40`） | 给定尾行 `57` 不存在；区间整体覆盖该函数，仅尾行越界 1 行。 |
| Q-25 `media_mount.rs` | `:204-262`、`:329-378` | 函数体分别为 **`:204-261`**、**`:329-377`** | 尾行 `262/378` 为空行，区间宽 1 行，不影响定位。 |
| Q-27 `stack/hub.rs` | `:82-83` | Device 分支日志在 **`:83`**（`:82` 为 `disconnect_device` 调用）；`06` 写 `:81-83`（含 match 臂 `:81`） | 三者指向同一处，`82-83` 区间成立，日志行精确为 `:83`。 |
| Q-23 `core_handle.rs` | `:598-609,616` | 自警注释 `:598-601`、`fn open` `:606-614`、`eprintln!` `:608-611`；`:616` 为 `open_with_secrets` 文档注释 | `598-609` 未覆盖 `eprintln!` 收尾 `:610-611` 与 `fn open` 尾部；建议引用 `598-614,616`。`:616` 精确。 |
| Q-26 `lib.rs` | 仅给文件名（无行号） | `.manage(CoreState::new())` 在 **`lib.rs:82`**；`app.state` 六处 `platform.inc:385,433,451,707,782,801` | 与 `06:193,:244` 一致，已补全。 |
| S-04 `domain/groups.rs` | 仅给文件名（无行号） | `replay_idempotent :76-86`、`remember_idempotent :88-94`、`create_group :123-157`；handler `crates/platform/src/groups.rs:60-105` | 已补全实测行号；handler 原样透传 key 在 `groups.rs:67,72,102`。 |
| S-04 `db/schema.rs` | `:13-18` | `idempotency` 建表为 **`:13-17`**（`key TEXT PRIMARY KEY` 在 `:14`）；`:18` 起为 `conv_owner` 表 | 区间尾行含下一表首行，不影响定位。 |
| Q-21 / Q-22 严重度 | 任务书标 **P1** | 合并审计 `06:188-189` 与 `07` IR-072/IR-073 定级为 **P2** | 本文件保留审计定级并在 §1/§2 标注"任务书标 P1 待确认"，请主控确认是否改级；未擅自改级。 |
| 反向依赖 bincode | 任务书 shorthand "wxlike-core/message/net/rtc" | lock 实算为 `wxlike-core / wxlike-net / wxlike-wire / wxlike-client-web / wxlike-dpage` | 实际 crate 名与 shorthand 不完全一致，以 lock 解析为准。 |
| 反向依赖 tauri-plugin-notification→zbus | 任务书链 `zvariant/zbus_names←zbus←tauri-plugin-notification` | 已核实：`tauri-plugin-notification 2.8.1` 依赖串 `"zbus 5.19.0"`，`zbus 5.19.0` 依赖 `zvariant/zbus_names` | 链成立；注意 lock 依赖串可能带版本后缀，精确字符串匹配会漏。 |
| **两份"13 条"口径更正（第二轮）** | 第一轮按任务书把"13 条"理解为代码级 `Q/S/C` 集合 | 第二轮 `gh api .../dependabot/alerts?state=open` 实测默认分支恰有 **13 条 open 告警（2 high/10 moderate/1 low，全在 `apps/admin/package-lock.json`，npm）**；判定用户"13 条漏洞全修"更可能指 A 套 Dependabot，代码级 13 条为巧合 | 已在 §0.1、§3 明确区分 A/B 两套，**不合并计数**；`Q-20` 与 `#79` 无关。代码级 13 条证据与状态维持第一轮复核结果。 |
| **OSV 的 npm 扫描范围（第一轮表述过宽）** | 第一轮 §3 曾笼统暗示 OSV 脚本"只扫两个 Cargo.lock、未扫 npm" | 实测脚本第 41-42 行 npm 输入为 `apps/desktop-web/package-lock.json`（388 packages）+ 根 `package-lock.json`（`b0d1985` 缺失）；**`apps/admin/package-lock.json` 不在清单内**；9 条命中全部为 crates.io | 已在 §3.2、§4.2、§5.3 修正为"apps/admin 未纳入扫描输入"，属输入范围缺口而非脚本无 npm 能力；勿误读为漏扫或 OSV 失败。 |

**未发现偏差的条目**（给定行号精确命中）：Q-20（`default.json:6-10`、`platform.inc:865-890`）、Q-21（`win.rs:127-188`、`lock-policy.json:12-15`）、Q-22（`tauri.conf.json:10,33`、`tauri.release.override.json:5`）、Q-23（`client/mod.rs:1178-1184`）、Q-24（`media_mount.rs:67-76,381-389`）、Q-27（`platform.inc:399,439,463,596`）、S-01（`users.rs:29,285-298`）、S-05/S-06（`domain/wallet.rs:243-248,267-289`、`wallet.rs:137-161`）、C-11（`ci.yml:607,671,674`）。

---

## 8. 参考文档（仓库内）

- `docs/architecture/06-qa-security-debt.md`：Q-01…Q-34 横切审计（Q-20…Q-27 见 §4 表与 §5 安全专节）。
- `docs/architecture/07-issue-register.md`：IR-001/002/019/028/038/071/072/073/074/090/100 统一登记与 165→IR 映射。
- `docs/architecture/03-server-api.md`：S-01/S-04/S-05/S-06 服务端审计与幂等/IDOR 专节。
- `docs/architecture/05-ci-release-quality.md`：C-11 假门禁与 CI 矩阵。
- `docs/architecture/11-external-blockers.md`：B1（workflow scope）等外部阻塞。
- `docs/architecture/00-summary.md`：Phase 1 总报告与两个 P0（IR-001/IR-002）。
- `docs/architecture/08-target-architecture.md`：目标架构（事务内幂等、句柄令牌、鉴权中间件、日志 redact）。
