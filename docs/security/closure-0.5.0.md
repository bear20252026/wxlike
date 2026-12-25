# 安全漏洞闭合报告 · 0.5.0（A 套 Dependabot 13 条 / B 套代码级 13 条 / OSV 9 条）

> **历史证据口径（2026-12-25）**：本文引用的旧 Phase 1 架构审计 `docs/architecture/00`–`11` 已从现行文档树移除；当前架构实况与计划见 [`../architecture/current-state.md`](../architecture/current-state.md) 与 [`../architecture/roadmap.md`](../architecture/roadmap.md)。

> **基线**：`main @ 9a84abf60c7743cd176922c08d0ae8519bf380bb`（PR #492 合并提交；本表状态覆盖 #480–#492）。
> **#492 定点更新（2026-12-12）**：S-04 已由 #492 事务化收口并闭合（迁移 v16 `generic_idempotency_state_lease`），B 套计数更新为 **12 闭合 / 0 部分 / 1 外部阻塞（C-11）**；下文 §7 保留 #491 在 `d797718` 的原始修订记录作为历史，其"部分修复"表述以本文件 §0/§2/§6 的最新状态为准。
> **版本**：`0.5.0`（`ui/src-tauri/tauri.conf.json:4`，PR #489 `904cdab` bump）。
> **撰写日期**：2026-12-12（UTC+8）。**工作树**：`/home/user/Doubao/chats/38455306599034882/wt/closure`，分支 `p2/closure`，从 `origin/main`（`d797718`）切出，撰写前干净。
> **口径底稿**：`docs/security/findings-13.md`（469 行，基线 `b0d1985`）。本报告**沿用其编号、三套口径与"不可相加"声明**，只把状态从 2026-12-11 早些时候的"修复中/待修"更新为 `d797718` 上的**最终闭合态**；`findings-13.md` §1/§2/§3/§6 中未被 #488 回写的旧状态文字（修复中/待修/PR 另出）**以本报告为准**。
> **纪律**：只写文档，不改任何源码 / `ci/jobs/**` / `.github/workflows/**`；首轮仅本地 commit，本轮（2026-12-12 复核回改）按授权以 `--force-with-lease` 推送 `p2/closure` 更新 PR #491，**仍不 merge、不动 main**；所有结论均在 `d797718` 工作树用 `grep -n` / `sed -n` / `gh api` 逐条实测，行号基于 `d797718`。**不伪造成功；不使用 admin bypass**（#484–#490 均经 `gate` 全绿后 squash 进 main，`gh pr view` 实测 state=MERGED）。

---

## 0. 一句话总结（三套口径，不可相加）

**A 套 Dependabot 13 条：13 条已闭合 / 0 部分 / 0 阻塞**（`gh api .../dependabot/alerts?state=open` 返回 `0`，#67–#79 全部 `state=fixed`，随 PR #485 `890548b` 合并后于 2026-12-11T10:59:05/06Z 关闭）。
**B 套代码级 13 条：12 条完全闭合（含 S-04，#492 事务化收口 + 迁移 v16）/ 1 条外部阻塞（C-11）**。Q-23 的**原始缺陷**（Android 生产态写明文 `secrets.tsv`）已由 PR #490 闭合：Android 壳强制走 `open_with_secrets` 内存后端 + AndroidKeyStore 注入 + JVM 回归；会话恢复/token 持久化尚未实现、iOS Keychain 未接、AndroidKeyStore 真机未验证，属**另一性质的功能缺口/未验证项**（见 §2.2），不计入本套闭合度，也不据此把 Q-23 判为"部分修复"。
**OSV 9 条：0 条闭合 / 0 条部分 / 9 条未闭合（上游 `unmaintained`、无 CVE、无 fixed 版本，属依赖卫生外部债，不是本仓代码漏洞，不计入 B 套完成度）**。

> **三套数字不可相加为"35 条漏洞"**：A 套是 GitHub 安全页面的 npm 依赖告警（`apps/admin/package-lock.json`），B 套是 Phase 1 人工代码审计的源码/配置/CI 缺陷（`Q-*`/`S-*`/`C-11`），OSV 9 条是 Rust 锁定依赖的维护状态公告；来源、对象、修复路径均不同（详见 `findings-13.md` §0.1、§4.1）。`Q-20`（本仓 Tauri IPC 任意路径读，P0）与 Dependabot `#79`（react-router npm 公告，high）是完全无关的两件事。

| 集合 | 口径 | 已闭合 | 部分修复 | 外部阻塞 / 未闭合 | 合计 |
|---|---|---:|---:|---:|---:|
| A 套 | Dependabot npm 告警（GitHub 安全页面） | 13 | 0 | 0 | 13 |
| B 套 | 代码级审计（Q/S/C，IR 口径） | 12 | 0 | 1（C-11） | 13 |
| OSV | Rust 锁定依赖 `unmaintained` 公告 | 0 | 0 | 9（上游无 fixed） | 9 |

---

## 1. A 套 · Dependabot 13 条闭合表（npm / GitHub 安全页面口径）

**修复 PR：#485 `890548b`**（`build(deps): 修掉 apps/admin 13 条 Dependabot 漏洞（vite 8 / react-router 7 / 移除脆弱 esbuild）`，2026-12-11T10:58:56Z MERGED，是 `d797718` 祖先）。
**根因修法**：`apps/admin` 跨大版本升级——`vite` → `8.4.2`、`@vitejs/plugin-react` → `6.3.1`、`react-router-dom` → `7.18.7`（`react-router` 传递依赖同为 `7.18.7`）；`esbuild` 旧脆弱版本随 vite 8 依赖树自然移除（lock 中已无 `node_modules/esbuild` 实体条目）。
**复核命令与结果（`d797718` 实测）**：

```bash
gh api "repos/bear20252026/wxlike/dependabot/alerts?state=open&per_page=100" -q 'length'
# => 0
gh api "repos/bear20252026/wxlike/dependabot/alerts?state=closed&per_page=100" \
  -q '[.[] | select(.number>=67 and .number<=79) | {number,state,fixed_at}]'
# => #67/#68/#69/#70 fixed_at=2026-12-11T10:59:05Z；#71–#79 fixed_at=2026-12-11T10:59:06Z
grep -n '"react-router-dom"\|"vite"' apps/admin/package-lock.json | head
# => :13 "react-router-dom": "^7.18.7"；:20 "vite": "^8.4.2"
grep -n '"version": "7.18.7"' apps/admin/package-lock.json   # :855 react-router 7.18.7
grep -n '"node_modules/vite"' -A2 apps/admin/package-lock.json  # :956-957 version 8.4.2
grep -c 'node_modules/esbuild' apps/admin/package-lock.json      # => 0（esbuild 实体条目已消失）
```

| 告警 | 严重度 | 包 | 公告修复版本 | 修复 PR | 状态 | 当前 main 证据 |
|---|---|---|---|---|---|---|
| #67 | medium | `esbuild` | 0.25.0 | #485 | **已关闭·fixed** | lock 无 `node_modules/esbuild` 条目（`grep -c` = 0）；告警 fixed 10:59:05Z |
| #68 | medium | `vite` | 6.4.2 | #485 | **已关闭·fixed** | `apps/admin/package-lock.json:20`（`^8.4.2`）、`:957`（8.4.2） |
| #69 | medium | `vite` | 6.4.3 | #485 | **已关闭·fixed** | 同上 |
| #70 | medium | `vite` | 6.4.3 | #485 | **已关闭·fixed** | 同上 |
| #71 | medium | `react-router` | 7.18.0 | #485 | **已关闭·fixed** | `apps/admin/package-lock.json:855`（react-router 7.18.7） |
| #72 | medium | `react-router` | 7.18.0 | #485 | **已关闭·fixed** | 同上 |
| #73 | medium | `vite` | 6.4.4 | #485 | **已关闭·fixed** | vite 8.4.2 |
| #74 | **high** | `vite` | 6.4.4 | #485 | **已关闭·fixed** | vite 8.4.2 |
| #75 | medium | `vite` | 6.4.4 | #485 | **已关闭·fixed** | vite 8.4.2 |
| #76 | medium | `vite` | 6.4.4 | #485 | **已关闭·fixed** | vite 8.4.2 |
| #77 | low | `vite` | 6.4.4 | #485 | **已关闭·fixed** | vite 8.4.2 |
| #78 | medium | `react-router` | 7.18.3 | #485 | **已关闭·fixed** | react-router 7.18.7 |
| #79 | **high** | `react-router` | 7.18.3 | #485 | **已关闭·fixed** | react-router 7.18.7 |

> 注：告警 API 中包名为 `react-router`（`apps/admin/package.json` 直接依赖 `react-router-dom ^7.18.7`，lock 中 `react-router` 为其传递依赖）；严重度沿用 `findings-13.md` §3.1（2 high / 10 moderate / 1 low）。A 套以"依赖升级合并 + GitHub 告警关闭"为完成标准，二者均已满足。

---

## 2. B 套 · 代码级 13 条闭合表（审计 IR 口径）

> 状态档位：**已闭合**（源码修复 + 回归测试合入 `main`）／**部分修复**（主路径或结构层已修，但 `findings-13.md` 列明的修复子项未完成，如实标注）／**外部阻塞**（被权限/凭据卡住，补丁交付未应用）。
> 下表"证据位置"均为 `d797718` 实测 `file:line`；测试名可直接 `grep -n "fn <名>"` 定位。

| 编号 / IR / 级别 | 状态 | 修复 PR | 根因修法 | 回归测试名 | 当前 main 证据位置（file:line / 命令） |
|---|---|---|---|---|---|
| **Q-20** / IR-002 / **P0** | **已闭合** | #487 `9dd7630` | 自定义 `#[tauri::command]` 不受 capabilities ACL 约束；改为 `platform.file.open` 先 `canonicalize` + 允许根（app data/cache/temp）/系统对话框授权，签发不透明句柄；`read_chunk` 只认 `handle`，每次读取前重新 canonicalize/授权，旧 `path` 入参显式 `VALIDATION`；IO 错误映射语义码（NotFound/Permission/Io），禁 `NotImpl` | `ui/src-tauri/tests/bridge_file_handle_auth.rs`：`arbitrary_absolute_path_is_denied`(:82)、`dotdot_escape_is_denied`(:94)、`symlink_escape_is_denied`(:118)、`forged_handle_is_rejected`(:136)、`legacy_path_parameter_is_rejected_with_validation`(:148)、`open_missing_file_returns_not_found`(:161)、`open_read_close_roundtrip_inside_allowed_root`(:175)、`file_handle_actions_are_advertised_in_catalog`(:261)；前端 `apps/desktop-web/src/win/service/file-chunk.test.ts` 5 例（:36/:63/:70/:95/:106） | `ui/src-tauri/src/core_bridge/platform.inc:281`（read_chunk 臂）、`:283-296`（拒旧 path）、`:307`（调 handle 版）、`:939-956`（open）、`:960-975`（read_chunk）；`ui/src-tauri/src/app_state/file_handles.rs:71`（句柄表）、`:155-160`（canonicalize）、`:228`（resolve_for_read）；`ui/src-tauri/capabilities/default.json:6-10`（仍不授 fs/shell/http/opener） |
| **Q-21** / IR-072 / P2（任务书曾标 P1，审计定级 P2，沿用 `findings-13.md` §7） | **已闭合** | #486 `c823375` | `win_control` 第二命令面绕过锁策略；改为 `win.rs` 薄壳委托 `win::gate::dispatch`，锁真值复用 `CoreState::is_locked`（与 `core_dispatch` 同一份），`win/lock_policy.rs` fail-closed 白名单（仅 `state/show/resize/center`），统一 `CoreReply` 的 `FORBIDDEN` 信封 | `ui/src-tauri/src/win/gate.rs` 内联单测：`locked_close_gate_returns_stable_forbidden_envelope`(:193)、`locked_show_resize_center_pass_gate_and_inner`(:210)、`locked_state_is_readable_and_unlocked_gate_passes`(:246)、`locked_unknown_action_fails_closed`(:260)、`unlocked_state_and_resize_succeed_through_inner`(:268)、`locked_state_inner_returns_snapshot_when_gate_allows`(:292)；`ui/src-tauri/src/win/lock_policy.rs::lock_denies_allowlist_is_fail_closed`(:35) | `ui/src-tauri/src/win.rs:137-146`（薄壳）；`ui/src-tauri/src/win/gate.rs:39-42`（`win_control_gate`）；`ui/src-tauri/src/win/lock_policy.rs:26-28`（`lock_denies`） |
| **Q-22** / IR-073 / P2（同上，任务书曾标 P1） | **已闭合（主缺陷）** | #486 `c823375` | `withGlobalTauri:true` 暴露全局 Tauri + CSP 缺 `script-src/object-src/base-uri/frame-ancestors`；改为 `withGlobalTauri:false`，CSP 补四项显式指令（`style-src 'unsafe-inline'` 保留，属可接受残留） | `apps/desktop-web/src/host-config.test.ts::Q-22：withGlobalTauri 关闭，CSP 显式含 script-src/object-src/base-uri/frame-ancestors`(:67) | `ui/src-tauri/tauri.conf.json:9`（`false`）、`:11`（CSP 含四项）；`ui/src-tauri/tauri.conf.new-ui.json:10`、`ui/src-tauri/tauri.macos.conf.json:10` 同步关闭。**残留观察**：`ci/jobs/desktop/tauri.release.override.json:6` 仍 `createUpdaterArtifacts: true`，而 `ui/src-tauri/Cargo.toml` 无 `tauri-plugin-updater`（updater 工件与插件/签名矛盾未在 #486 处理，属发布卫生项，不影响 CSP/全局 Tauri 主缺陷闭合） |
| **Q-23** / IR-028 / **P1** | **已闭合** | #490 `07cbdb2` | 原始缺陷为 Android 生产态写明文 `secrets.tsv`；Android 壳 `CoreGateway.open` 强制走 `SecretsInjection.openWithInjectedSecrets` → `CoreHandle.openWithSecrets`（内存 `MemSecrets`，不落盘），`AndroidKeyStoreCacheKeyProvider` 用 AndroidKeyStore 内不可导出 AES-256/GCM 主密钥包裹 32B cache-key，壳侧删除无注入的 `CoreHandle.open(` 重载（"只打警告不算修复"）。会话恢复/token 持久化、iOS Keychain、真机验证属另一性质的功能缺口/未验证项，见 §2.2，不计入本套闭合度 | `apps/mobile-android/app/src/test/java/com/wxlike/mobile/core/SecretsInjectionTest.kt` 8 例：`productionShell_neverCallsPlaintextOpen_andWiresKeystoreProvider`(:135，静态断言 CoreGateway 含 `openWithSecrets`、不含 `CoreHandle.open(`，且 AppContainer 接 Keystore provider)、`openWithInjectedSecrets_passesConfigAndSecrets_andReturnsOpenerResult`(:58)、`openWithInjectedSecrets_generatesOnceAndReusesOnSecondCall`(:80)、`openWithInjectedSecrets_rejectsWrongLengthWithoutCallingOpener`(:108)、`injectedHex_isLowercase64Chars`(:125) 等 | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/AndroidKeyStoreCacheKeyProvider.kt:37`（类）、`:56`（`KeyStore.getInstance(ANDROID_KEYSTORE)`，常量值 `"AndroidKeyStore"`）；`.../core/SecretsInjection.kt:14`（object）、`:53`（`openWithInjectedSecrets`）；`.../core/CoreGateway.kt:212`（`open`）、`:223`（`CoreHandle.openWithSecrets`）；`.../di/AppContainer.kt:76`（注入 provider）；静态回归 `SecretsInjectionTest.kt:135-153` |
| **Q-24** / IR-074 / P2（原审计标"未验证全覆盖"） | **已闭合** | #488 `d797718` | media mount 鉴权覆盖不全；新增组合根**默认拒绝闸门** `media_session_gate` + `MEDIA_MOUNT_ROUTES` 登记表（`d797718` 实测 **33 条** `method/path/auth` 条目，含 1 条等价能力下载路由），运行时判定与静态双向覆盖测试共用同一张表；未登记/方法不匹配即拒绝 | `server/src/media_mount.rs` 内联：`verifier_follows_the_platform_session_table`(:455)、`mounted_router_gates_anonymous_and_serves_the_session_owner`(:479)、`equivalent_capability_is_only_the_download_url`(:554)、`registry_covers_every_media_crate_registration_point`(:602)（静态反向扫描）、`every_mount_route_rejects_anonymous_unless_equivalent_capability`(:662)（运行时逐条负向探测）；`server/tests/media_mount.rs::anonymous_media_requests_are_rejected`(:88)、`authenticated_request_reaches_the_media_handler`(:112)、`upload_and_signed_download_round_trip_through_the_mount`(:144) | `server/src/media_mount/gate.rs:49`（33 条表）、`:226`（`route_for` 未登记返回 None）、`:241`（`media_session_gate`）；`server/src/media_mount.rs:155`（`.layer(... media_session_gate)` 挂载） |
| **Q-25** / IR-002 / **P0/P1**（桌面读面 P0；服务端附件面 P1 风险低） | **已闭合** | #487 `9dd7630`（桌面读面，同 Q-20）；服务端 owner/形状校验为既有正面实现 | 桌面侧与 Q-20 同根因，随句柄令牌统一治理；服务端 `upload_id` 经 `ensure_token` 字符集/长度校验，非法值落 `invalid` 文件名不拼接路径，owner 查库（`media_upload_owner`） | 桌面复用 `bridge_file_handle_auth.rs` 8 例（同 Q-20）；服务端 `crates/features/media/src/store.rs::path_building_rejects_non_content_ids`(:237)；`server/tests/media_mount.rs::upload_and_signed_download_round_trip_through_the_mount`(:144)、`anonymous_media_requests_are_rejected`(:88) | 桌面：`ui/src-tauri/src/core_bridge/platform.inc:960-975`（同 Q-20）。服务端：`server/src/media_mount.rs:214`（upload_part）、`:337`（complete）、`:389`（`media_upload_owner`）；`crates/features/media/src/store.rs:103-113`（`ensure_token`）、`:185-188`（`upload_path` 非法→`invalid`）。**说明**：服务端附件面原审计即评 P1 风险低（owner 正面），本轮未新增专门的 upload_id 穿越 HTTP 负向测试，路径消毒由 store 层单测覆盖 |
| **Q-26** / IR-100 / P3 | **已闭合** | #490 `07cbdb2` | `app.state::<CoreState>()` 状态缺失即 panic；新增 `BridgeStateExt::bridge_state`（内部 `try_state`，缺失返回 `BridgeError::NotReady` → 线协议 `NOT_READY`，不做惰性 manage 兜底）；11 个生产读点全部收口，`CoreState/CallEngine/AppState` 的 manage 集中到组合根 | `ui/src-tauri/src/core_bridge/tests.inc`：`bridge_state_missing_returns_not_ready_instead_of_panic`(:1109)、`bridge_state_managed_returns_state`(:1135)、`core_subscribe_not_ready_envelope_shape`(:1144)、`emit_core_missing_core_does_not_panic`(:1164)、`platform_secret_get_missing_core_returns_not_ready`(:1172)、`all_app_state_access_sites_go_through_bridge_state`(:1181) | `ui/src-tauri/src/core_bridge/support_state.inc:95`（`bridge_state`）、`:105-106`（`try_state`/`NotReady`）；`grep -rn 'app.state::<CoreState>' ui/src-tauri/src/` 结果为 **0**（全部收口） |
| **Q-27** / IR-090 / P3 | **已闭合** | #488 `d797718`（server 半）+ #490 `07cbdb2`（桌面半） | 日志裸打 user_id/device_id 与 secrets 错误链；server 统一 `redact::redact_value`，桌面新增 `core_bridge/redact.inc` 同规则 `redact_log_value`/`redact_log_text`（手机前3后4、邮箱、长 token/session 前4后2、短 opaque id 透传），keyring 四处失败日志接入且绝不记 secret value | server：`server/src/redact.rs:128 phone_is_masked_keep_prefix_and_suffix`、`:134 email_is_masked`、`:140 long_token_and_session_are_masked`、`:151 short_opaque_ids_pass_through`；桌面：`ui/src-tauri/src/core_bridge/redact.inc:153 phone_keeps_prefix3_suffix4`、`:162 email_keeps_first_char_of_local_and_domain`、`:172 long_token_and_session_masked_prefix4_suffix2`、`:188 short_opaque_ids_pass_through`、`:197 realistic_keyring_and_acl_error_lines_have_no_raw_pii` | server：`server/src/routes/dev.rs:66`（`redact_value(&user_id)`）、`server/src/stack/hub.rs:81`（user）、`:89-90`（user/device）；桌面：`ui/src-tauri/src/core_bridge/platform.inc:426-429`、`:473-476`、`:504-507`（keyring 读/写/删）、`:642-643`（Windows ACL）；`ui/src-tauri/src/core_bridge/redact.inc:18`、`:40` |
| **S-01** / IR-071 / P2 | **已闭合** | #488 `d797718` | 匿名可枚举 `GET /api/profile/{id}`；handler 仅声明 `OptionalAuthed`，权限判定收敛到域层 `Platform::profile_view` 单一判定点，匿名在**查库前**统一 401（existing/nonexistent/伪造 token 响应逐字一致），已登录按 自己/好友/同群/其他登录用户 投影（他人仅 `{user_id,name,avatar}`，`signature` 仅本人） | `crates/platform/tests/profile_visibility.rs::profile_write_then_read`(:74)、`anonymous_profile_enumeration_is_uniform`(:151)、`public_profile_unknown_id_is_404`(:173)；`tests/security/tests/profile_contract.rs::anonymous_profile_is_uniformly_rejected_and_others_see_minimal_fields`(:12)；域单测 `crates/platform/src/domain/profile_visibility.rs:208 field_matrix_matches_the_rule_table`、`:239 anonymous_access_is_always_authentication_required`、`:252 authenticated_access_roles_are_decided_by_relationship`、`:277 self_projection_includes_signature_others_do_not`；`tests/security/tests/sweep.rs:49 unauth_sweep_rejects_every_private_route` | `crates/platform/src/users.rs:28`（路由）、`:290-298`（handler）；`crates/platform/src/domain/profile_visibility.rs:116`（`decide_profile_access`）、`:184`（`profile_view`）；`security/threat-model/authz-matrix.json:2071-2082`（契约 + 测试标识） |
| **S-04** / IR-019（合并 S-17）/ **P1** | **已闭合** | #484 `eaf20dc`（结构层修复）+ #492 `9a84abf`（事务化收口，迁移 v16） | **#484 结构层**：建群幂等键加 actor 前缀 `group.create:{actor}:{k}`；通用 `idempotency` 表由裸 `key` 主键改为 `(user_id,key)` 复合主键 + `request_hash`（迁移 v15）；同键异参按 `request_hash` 冲突拒绝；`remember` 用 `ON CONFLICT DO NOTHING`。**#492 事务化收口（迁移 v16）**：建群改为单事务 `idem_claim`（占位/租约/`request_hash` 异参 409）→ 写群+成员 → `idem_complete`，与 S-05/S-06 同款；`Replay` 返回 200、`InFlight` 返回 409+`retry_after_ms`、`Conflict` 返回 409；共享状态机收敛到 `domain/idem.rs`，`repo/wallet_idem.rs` 原地泛化为两表共享 SQL（无第二套）；通用 `idempotency` 表补 TTL（`generic_idempotency_state_lease`，迁移 v16），TTL 过期可重新占位。未用 allowlist、未降 slack、未加 `#[allow]`/`#[ignore]`。 | `crates/platform/tests/groups_idem.rs` 5 例：`cross_user_same_key_creates_two_distinct_groups`、`concurrent_same_key_creates_exactly_one_group`、`crash_after_claim_rolls_back_and_retry_creates_once`、`param_drift_returns_409_and_creates_nothing`、`ttl_expired_record_is_gc_and_key_reclaimable`；另保留 `crates/platform/tests/groups/cache_idempotency_paging.rs` 同用户重放 2 例（`:40`、`:80`） | **#492 事务化收口（迁移 v16）**：`crates/platform/src/domain/idem.rs`（共享状态机 `idem_claim`/`idem_complete`，`Replay` 200 / `InFlight` 409+`retry_after_ms` / `Conflict` 409）、`crates/platform/src/domain/groups_create.rs`（建群单事务 claim→写群+成员→complete）、`crates/platform/src/domain/repo/wallet_idem.rs`（原地泛化为两表共享 SQL，无第二套）、`crates/platform/src/storage/migrate.rs`（迁移 **v16** `generic_idempotency_state_lease`，通用表 TTL）、`schema/proposals/G05/0003_content_pg_compat.sql`（v16 兼容 SQL）。**#484 结构层**：`crates/platform/src/groups.rs`（actor 前缀 + hash + replay/remember）、`crates/platform/src/domain/groups.rs`、`crates/platform/src/domain/repo/groups.rs`、`crates/platform/src/db/schema.rs`（v15 `(user_id,key)` 复合主键 + `request_hash`）。回归测试 `crates/platform/tests/groups_idem.rs` 5 例（见左）。未用 allowlist、未降 slack、未加 `#[allow]`/`#[ignore]` |
| **S-05** / IR-001（与 S-06 合并）/ **P0** | **已闭合** | #484 `eaf20dc` | 钱包幂等行原在业务事务后落库（崩溃窗口可重复扣款）；`idem_claim` 进入业务 `with_tx`：事务内 `INSERT ... ON CONFLICT` 占位 + 租约 + `request_hash` 异参冲突 + 同参回放，扣款/插红包/流水与占位同事务；迁移 v14 `wallet_idem_state_lease` | `crates/platform/tests/wallet/idem_tx.rs`：`concurrent_same_key_transfer_debits_once`(:18)、`crash_after_debit_rolls_back_and_retry_debits_once`(:93)、`concurrent_same_key_redpacket_freezes_once`(:162)、`crash_after_redpacket_debit_rolls_back_and_retry_freezes_once`(:245)、`same_key_different_hash_conflicts_without_moving_money`(:326)、`redpacket_param_drift_over_http_returns_409`(:361) | `crates/platform/src/domain/wallet_idem.rs:54`（`idem_claim`）、`:88`（`idem_guard`）；`crates/platform/src/domain/wallet.rs:192-194`（转账 `with_tx`+guard）、`:208`（扣款同事务）；`crates/platform/src/domain/repo/wallet_idem.rs:25`（`idem_claim_insert`）、`:107`（`idem_gc`）；`crates/platform/src/storage/migrate.rs:101-103`（v14） |
| **S-06** / IR-001（与 S-05 合并）/ **P0** | **已闭合** | #484 `eaf20dc` | 红包并发双请求无事务内互斥（可双发/双扣）；与 S-05 同一事务内 claim/占位，红包发放与扣款同事务，并发同键只有一个进入业务，其余回放/InFlight 重试 | 同 S-05 `idem_tx.rs` 红包两例：`concurrent_same_key_redpacket_freezes_once`(:162)、`crash_after_redpacket_debit_rolls_back_and_retry_freezes_once`(:245)；HTTP 异参 `redpacket_param_drift_over_http_returns_409`(:361) | `crates/platform/src/domain/wallet.rs:327-336`（红包 `with_tx`+`idem_guard`+`:336` 扣款）；`crates/platform/src/wallet.rs:143`（`create_redpacket_idem` 接线）；其余同 S-05 |
| **C-11** / IR-038 / **P1**（安全假门禁） | **外部阻塞（补丁交付，未应用；不得写成已修复）** | 补丁入库于 #489 `904cdab`（**仅文档/补丁，未改 live workflow**） | Trivy 假门禁 `exit-code:'0'` + `--fail-on none`；补丁 `docs/patches/C-11-trivy-real-gate/fix.patch` 改三处为 `exit-code:'1'` + `--fail-on critical-high`（`ci/jobs/server/job.yml`、`ci/jobs/generated/ci.yml`、`.github/workflows/ci.yml` + `SHA256SUMS`）。**未应用原因**：推 `.github/workflows/**` 被 GitHub 拒绝（OAuth App 无 `workflow` scope：`refusing to allow an OAuth App to create or update workflow ... without 'workflow' scope`）；本轮 `git apply --check docs/patches/C-11-trivy-real-gate/fix.patch` 通过（补丁可干净应用），但未 apply、未 push | 待应用后补：`ci/jobs/tests/test_ci.py` 断言 generated/live 的 Trivy `exit-code` 非 0、`--fail-on` 为真实阈值、`OPS-IMAGE-SCAN-GATE` 台账字段完整；含 CRITICAL 的镜像 fixture 应变红。**当前无已合入回归测试**（补丁未应用） | **live 仍为假门禁**：`.github/workflows/ci.yml:671`（`exit-code: '0'`）、`:674`（`--fail-on none`）；`ci/jobs/generated/ci.yml` 同步；阻塞台账 `docs/architecture/11-external-blockers.md:12`（B1 OPEN）、`:26`（B1 详述）；补丁说明 `docs/patches/C-11-trivy-real-gate/README.md`。**上线前置**：应用前先跑一次 image job 建 baseline/豁免台账，禁止用放宽 severity / `ignore-unfixed` / 改回 `none` 变绿 |

### 2.1 B 套逐条实测证据与测试名（复核索引）

- **Q-20**：`platform.inc:281/283-296/307/960-975` + `file_handles.rs:71/155-160/228`；测试 `bridge_file_handle_auth.rs` 8 个 `fn`（:82/:94/:118/:136/:148/:161/:175/:261）。
- **Q-21**：`win.rs:137-146` → `win/gate.rs:39-42` + `win/lock_policy.rs:26-28`；测试 `gate.rs` 6 个内联 `fn`（:193/:210/:246/:260/:268/:292）+ `lock_policy.rs:35`。
- **Q-22**：`tauri.conf.json:9,11`（另两份 conf :10）；测试 `host-config.test.ts:67`；残留 `tauri.release.override.json:6`。
- **Q-23（已闭合）**：`AndroidKeyStoreCacheKeyProvider.kt:37,56` + `SecretsInjection.kt:14,53` + `CoreGateway.kt:212,223`（强制注入、无 `CoreHandle.open(`）+ `AppContainer.kt:76`；测试 `SecretsInjectionTest.kt` 8 例（含 `:135` 静态断言）。会话恢复/token 持久化等功能缺口见 §2.2，不计入闭合度。
- **Q-24**：`media_mount/gate.rs:49,226,241` + `media_mount.rs:155`；测试 `media_mount.rs:455/479/554/602/662` + `server/tests/media_mount.rs:88/112/144`。
- **Q-25**：桌面同 Q-20；服务端 `media_mount.rs:214/337/389` + `store.rs:103-113,185-188`；测试 `store.rs:237` + `media_mount.rs:144/88`。
- **Q-26**：`support_state.inc:95,105-106`；测试 `tests.inc:1109/1135/1144/1164/1172/1181`；`app.state::<CoreState>` 残留 grep = 0。
- **Q-27**：`server/src/redact.rs:21` + `dev.rs:66` + `hub.rs:81,89-90`；桌面 `redact.inc:18,40` + `platform.inc:426-429,473-476,504-507,642-643`；测试 `redact.rs:128/134/140/151`、`redact.inc:153/162/172/188/197`。
- **S-01**：`users.rs:28,290-298` + `profile_visibility.rs:116,184`；测试 `profile_visibility.rs:74/151/173`、`profile_contract.rs:12`、域单测 `profile_visibility.rs:208/239/252/277`、`sweep.rs:49`。
- **S-04（已闭合，#492 `9a84abf`）**：#492 事务化收口 `domain/idem.rs`（共享状态机）+ `domain/groups_create.rs`（单事务 claim→写群+成员→complete）+ `repo/wallet_idem.rs`（两表共享 SQL）+ `storage/migrate.rs` v16 `generic_idempotency_state_lease`（通用表 TTL）+ `schema/proposals/G05/0003_content_pg_compat.sql`；测试 `crates/platform/tests/groups_idem.rs` 5 例（跨用户同键 / 24 并发恰好 1 群 / 崩溃回滚重试只建一次 / 参数漂移 409 / TTL 过期可重新占位）。#484 结构层见 `groups.rs`、`domain/groups.rs`、`repo/groups.rs`、`db/schema.rs`（v15 复合主键）。
- **S-05**：`wallet_idem.rs:54,88` + `domain/wallet.rs:192-194,208` + `repo/wallet_idem.rs:25,107` + `migrate.rs:101-103`；测试 `idem_tx.rs:18,93,326`。
- **S-06**：`domain/wallet.rs:327-336` + `wallet.rs:143`；测试 `idem_tx.rs:162,245,361`。
- **C-11（阻塞）**：live `.github/workflows/ci.yml:671,674` 仍假门禁；补丁 `docs/patches/C-11-trivy-real-gate/fix.patch`（`git apply --check` 通过）；阻塞台账 `11-external-blockers.md:12,26`。

### 2.2 Q-23 之外的已知功能缺口（不计入本套闭合度）

Q-23 的**原始缺陷**是"Android 生产态写明文 `secrets.tsv`"，已由 #490 闭合（见 §2 Q-23 行）。以下是**另一性质**的功能缺口/未验证项，**不是**明文泄露面的未闭合，故不计入 B 套 13 条的闭合度：

1. **会话恢复 / token 持久化：NOT_IMPLEMENTED（功能缺口，非明文落盘）**。Android 壳 `CoreGateway.open`（`CoreGateway.kt:212`）只注入 cache-key、**不携带 token**（`CoreGateway.kt:30-31` 类注释"CoreHandle 不携带 token"；`:203-204` companion 注释"只有 base_url 与 data_dir 两个字段被读取，账号/device_id/token/timeout 写了也被忽略"）；`apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/ActionIds.kt:57-59` 明确：`open(config)` 目前只读 base_url/data_dir，**没有 set_token、也无会话恢复**，"登录后 token 写入与重启恢复"未实现（NativeCore 已有 `set_token` 但未导出到 Kotlin）。
2. **当前 token 仅在内存，无落盘路径**：`crates/client/src/lib.rs:192` `store_token` 只写 `live_token` 槽与 `self.token` 字段；`crates/client-native/src/core.rs:183` `set_token` → `crates/client-native/src/transport.rs:48`，同为纯内存。`crates/client-native/src/store.rs` 持久层仅 `outbox`(:33)/`events`(:44)/`meta`(:53)/`cache`(:58) 四表：`meta` 的既有写入点是 event cursor（`cursor_key` :143、`put_cursor` :326、`cursor` :352、`INSERT INTO meta` :342）；`cache` 表由 `put_cache`(:384) 写入，敏感项走 `cache_cipher` AEAD（`crates/client-native/src/secrets.rs:4-6` 头部："密钥只进这里……token、缓存加密密钥都走 [`Secrets`]，不写进 SQLite 的明文列"；`:8-10` 敏感缓存落盘前走 AEAD 加密）。
3. **约束（给下一阶段）**：**因为当前没有任何 token 持久化路径，所以当前不存在"明文 token 落盘"面；一旦实现会话恢复/token 持久化，必须走 Android Keystore / iOS Keychain 并带加密落盘（敏感缓存 AEAD 或等价方案），不得把 token 明文写入 SQLite/SharedPreferences。**
4. **另两项局限**：iOS Keychain 壳侧未接（`contracts/mobile/ffi-binding.md` §7 已知缺口 `:387`"iOS Keychain 壳侧仍未落地"）；AndroidKeyStore 真机/androidTest 验证为 NOT_IMPLEMENTED（Linux 云主机无模拟器/设备，#490 提交说明），需真机复验首次生成落盘、二次读取一致、篡改密文被拒、Keystore 失效行为。

---

## 3. OSV 9 条状态表（Rust 锁定依赖 · 第三套口径 · 不可相加）

**复跑命令（`d797718` 实测，2026-12-12）**：将 `osv_scan.py` 的 `ROOT` 改指本工作树后运行，结果 `deps_scanned = 1325`、`raw_hits = 9`，9 个 RUSTSEC ID 与 `findings-13.md` §4.2 完全一致；`grep` 两个 `Cargo.lock` 确认 9 个包版本在 `d797718` **均未升级**。9 条全部为 `unmaintained`/`no longer maintained` 公告，affected 区间 `introduced: 0.0.0-0`、**无 `fixed` 事件（无修复版本）**，无 CVE、未证明可利用链；**不能靠 `cargo update` 消除**，需替换依赖或在 `ci/jobs/policy/known-gaps.json` 登记带 owner/过期时间的风险接受台账。

| # | 包 @ 版本 | OSV / RUSTSEC | 性质 | 状态 | 当前 main 证据（`d797718`） |
|---|---|---|---|---|---|
| 1 | `paste` 1.0.15 | RUSTSEC-2024-0436 | 仓库归档/停止维护（建议 `pastey`） | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock`（根 `Cargo.lock` 同版本） |
| 2 | `fxhash` 0.2.1 | RUSTSEC-2025-0057 | 不再维护（建议 `rustc-hash`） | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock`（根 `Cargo.lock` 同版本） |
| 3 | `bincode` 1.3.3 | RUSTSEC-2025-0141 | 团队永久停止开发，1.3.3 为完整版本 | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock`（根 `Cargo.lock` 同版本）；自有 `wxlike-core/net/wire` 直接依赖，替换需评估序列化兼容 |
| 4 | `audiopus_sys` 0.2.2 | RUSTSEC-2026-0150 | unmaintained | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock` |
| 5 | `zvariant` 5.15.1 | RUSTSEC-2026-0370 | unmaintained | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock`（`zbus 5.19.0` 传递） |
| 6 | `zbus_names` 4.3.5 | RUSTSEC-2026-0371 | unmaintained | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock` |
| 7 | `zvariant_derive` 5.15.1 | RUSTSEC-2026-0372 | unmaintained | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock` |
| 8 | `basic-toml` 0.1.10 | RUSTSEC-2026-0374 | unmaintained | **未闭合·上游无 fixed** | 根 `Cargo.lock`（`askama_derive` 传递） |
| 9 | `chrono` 0.4.45 | RUSTSEC-2026-0543 | unmaintained（建议 `jiff`/`time`） | **未闭合·上游无 fixed** | `ui/src-tauri/Cargo.lock`（根 `Cargo.lock` 同版本） |

> 扫描口径与 `findings-13.md` §4.2/§5.3 一致：解析根 `Cargo.lock` 与 `ui/src-tauri/Cargo.lock`（跳过无 `source` 的本地 path crate）+ `apps/desktop-web/package-lock.json`，按 `(ecosystem,name,version)` 去重后 POST `api.osv.dev/v1/querybatch`；**`apps/admin/package-lock.json` 不在 OSV 输入清单内**（A 套 13 条 npm 告警走 GitHub Dependabot 口径，二者不重叠）。本机无 `cargo-audit`/`trivy`/`osv-scanner`，9 条仅由 OSV HTTP API 得到，未用官方扫描器交叉验证（同 `findings-13.md` §4.5）。

---

## 4. 口径一致性与偏差说明（与 `findings-13.md` 对齐）

1. **编号一致**：A 套沿用 Dependabot 告警号 #67–#79；B 套沿用 `Q-20…Q-27`（8 条）+ `S-01/S-04/S-05/S-06`（4 条）+ `C-11`（1 条）= 13 条，IR 映射（IR-002/072/073/028/074/100/090/071/019/001/038）不变；OSV 9 条沿用 RUSTSEC ID。
2. **口径一致**：三套来源（GitHub 安全页面 / 人工审计 IR / OSV API）、对象（npm lock / 源码配置 CI / Rust 锁定依赖）、修复路径（依赖升级 / 改本仓代码+测试 / 替换或台账）均沿用 `findings-13.md` §0.1、§4.1；**三套不可相加、不互相替代**，本报告不产生"35 条"合并计数。
3. **状态更新而非重写口径**：`findings-13.md` 写于 `b0d1985`（2026-12-11 早些时候），其"修复中/待修/PR 另出"状态已被 `d797718` 最终态取代；本报告只更新状态、证据行号（随修复漂移，已全部重新 `grep -n`）与 PR/测试名，不改变编号与定级。Q-21/Q-22 审计定级仍为 **P2**（任务书口头标 P1，沿用 `findings-13.md` §7 待主控确认项，未擅自改级）。
4. **数量以实测为准，不硬凑**：
   - A 套 open 告警实测 **0**，#67–#79 共 13 条全部 fixed（与底稿一致）。
   - Q-24 `MEDIA_MOUNT_ROUTES` 在 `d797718` 实测 **33 条**（`method/path/auth` 各 33；`grep "MountRouteSpec {"` 为 34 是因含结构体定义行 `server/src/media_mount/gate.rs:219`），与 `findings-13.md` §1 所记 33 一致；任务提示中"33/33"与代码相符。
   - OSV 复跑 **1325 扫描 / 9 命中**，与底稿一致；9 个包版本在 `d797718` 未变。
   - B 套仍为 13 条（无新增/缺失）；其中 S-04 已由 #492 **闭合**（迁移 v16）、C-11 为**外部阻塞**；Q-23 原始缺陷（生产明文 `secrets.tsv`）已闭合，会话恢复/token 持久化属功能缺口（§2.2），不计入本套闭合度。未把任何未完成项写成已修复。
5. **不伪造成功 / 无 admin bypass**：#484–#490 均经 `gate` 全绿后 squash 合入 main（`gh pr view` 实测 state=MERGED、merge commit 见 §1/§2）；本报告不声称任何未合入、未应用、未真机验证的事项已完成。
6. **签名/公证**：桌面安装包当前**无代码签名证书、无公证**，`ui/src-tauri/tauri.conf.json:14-15` 明确标注 `WxLike internal build (unsigned)` / `internal test build, unsigned`；本报告如实标 **unsigned**，不虚构签名/公证状态。

## 5. 复现命令汇总（`d797718`）

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/closure
git rev-parse HEAD                                   # d797718dd4130768201d19c3b44359b5cbd9fa99
gh api "repos/bear20252026/wxlike/dependabot/alerts?state=open&per_page=100" -q 'length'  # 0
for pr in 484 485 486 487 488 489 490; do gh pr view $pr --json number,state,mergeCommit -q '"\(.number) \(.state) \(.mergeCommit.oid[0:7])"'; done
# B 套证据行：按 §2.1 各条 file:line 用 grep -n / sed -n 复核；测试名用 grep -rn "fn <测试名>" 定位
# OSV：将 /home/user/.doubao/agent_mode/workspace/osv_scan.py 的 ROOT 改为本工作树后运行，期望 1325 / 9
```

## 6. 未决项与下一步（不放假按钮）

- **S-04（已闭合，#492 `9a84abf`，迁移 v16）**：建群幂等已收敛为单事务 `idem_claim`→写群+成员→`idem_complete`，通用 `idempotency` 表补 TTL（`generic_idempotency_state_lease`），`crates/platform/tests/groups_idem.rs` 5 个回归用例全绿；本条从"未决项"移除，仅保留历史记录。
- **C-11（外部阻塞，P1）**：由具备 `workflow` scope 的账号/机器人执行 `git apply docs/patches/C-11-trivy-real-gate/fix.patch` → `python3 ci/jobs/compose.py --check-live` → 开 PR；应用前先跑 image job 建 CRITICAL/HIGH baseline 与豁免台账，禁止放水变绿。
- **Q-23 功能缺口（不计入 B 套闭合度，见 §2.2）**：会话恢复/token 持久化尚未实现（`ActionIds.kt:57-59`）；一旦实现必须走 Keystore/Keychain 加密落盘；iOS Keychain 壳侧落地；AndroidKeyStore 真机/androidTest 验证（当前 NOT_IMPLEMENTED）。
- **Q-22 残留**：决定 `createUpdaterArtifacts` 是接 `tauri-plugin-updater` + 签名/哈希一致，还是从 release override 移除，消除"有 updater 工件却无插件/签名"的假象。
- **OSV 9 条（依赖卫生）**：按 `findings-13.md` §4.4 评估替换（`paste→pastey`、`fxhash→rustc-hash`、`chrono→jiff/time`、`basic-toml→toml`、`zvariant/zbus` 系随 `tauri-plugin-notification` 升级、`bincode` 序列化兼容评估）或在 `known-gaps.json` 登记带 owner/过期时间的风险接受台账。
- **签名/公证**：取得代码签名证书与公证凭据前，桌面产物持续标 `unsigned`；不得在文档中宣称已签名/已公证。

---

## 7. 修订记录（2026-12-12 复核回改，PR #491）

| 位置 | 改前（错误 / 不严谨） | 改后（`d797718` 实测证据） |
|---|---|---|
| §0 总结 + 计数表 | B 套 10 闭合 / 2 部分（Q-23、S-04）/ 1 阻塞 | B 套 **11 闭合 / 1 部分（S-04）/ 1 阻塞（C-11）**；Q-23 原始缺陷已闭合 |
| §2 Q-23 行 | 标"部分修复"，残留含 `crates/ffi/src/client/mod.rs:1182,1184`、`crates/ffi/src/cache.rs:213-222` 的"client.db token 明文"推断 | 标**已闭合**；证据仅保留 `AndroidKeyStoreCacheKeyProvider.kt:37,56`、`SecretsInjection.kt:14,53`、`CoreGateway.kt:212,223`、`AppContainer.kt:76`、`SecretsInjectionTest.kt` 8 例（含 `:135` 静态断言）；删除无法支撑 Android 生产链路的 client.db / ffi cache 推断 |
| §2.1 Q-23 索引 | 标"部分"并引用 `cache.rs:213-222` | 改为"已闭合"，功能缺口指向新增 §2.2 |
| 新增 §2.2 | （无） | 会话恢复/token 持久化 NOT_IMPLEMENTED（`ActionIds.kt:57-59`）、token 纯内存（`crates/client/src/lib.rs:192`、`crates/client-native/src/core.rs:183`、`crates/client-native/src/transport.rs:48`）、持久层无 token 明文列（`crates/client-native/src/store.rs:33,44,53,58,143,326,342,352,384`、`crates/client-native/src/secrets.rs:1-13`）、iOS/真机局限与"实现恢复必须加密落盘"约束 |
| §4 偏差说明 | Q-23 计为部分；`gate.rs:219` basename 歧义 | 改为 S-04 部分 / C-11 阻塞；`gate.rs:219` 限定为 `server/src/media_mount/gate.rs:219` |
| §6 未决项 | Q-23 列 client.db 加密迁移等 | 改为"Q-23 功能缺口（不计入闭合度）"，指向 §2.2 |
| S-04 自查（#491 历史记录，基线 `d797718`） | — | 【以下为 #491 在 `d797718` 的当时自查；#492 合并后 groups 已接入事务内 `idem_claim`、通用表已有 TTL，最新状态见本表末行】逐条 `grep -n` 复核通过：groups 路径无 `idem_claim`（`grep -rn idem_claim crates/platform/src/domain/groups.rs crates/platform/src/groups.rs` = NONE）；通用 `idempotency` 表无 TTL DELETE（`grep -rnE "DELETE[[:space:]]+FROM[[:space:]]+idempotency([[:space:]]|$)" crates/platform/src/` = NONE；`crates/platform/src/domain/repo/wallet_idem.rs:107` 的 DELETE 仅作用于 `wallet_idem` 表）；测试 `cache_idempotency_paging.rs:40,80` 仅同用户重放；所引行号均命中 |
| §0/§2/§2.1/§4/§6（#492 定点更新，基线 `9a84abf`） | S-04 标"部分修复"、B 套 11 闭合 / 1 部分 / 1 阻塞、文件头基线 `d797718` | S-04 改**已闭合**（#484 结构修复 + #492 事务化收口，迁移 v16）；B 套计数更新为 **12 闭合 / 0 部分 / 1 阻塞（C-11）**；文件头基线更新为 `9a84abf60c7743cd176922c08d0ae8519bf380bb` 并注明"本表状态覆盖 #480–#492"；§6 S-04 未决项改为已闭合 |
