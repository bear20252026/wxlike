# 账号同步 + 扫码登录统一 + 通用扫码 —— 阶段一服务端契约报告

- 分支 / worktree：`build/prefill-server` @ `/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 阶段：**阶段一（仅服务端契约 + 状态机 + 同步游标语义 + 测试）**；阶段二（桌面/Android/FFI/两端同步引擎）未开始，仅做只读调研。
- 执行时间：2026-12-12（Asia/Shanghai）。
- 独占改动文件（零文件冲突，未改任何禁改文件）：
  - `server/src/identity_mount.rs`
  - `server/src/discovery_mount.rs`
  - `crates/features/identity/src/qr_login.rs`
  - `crates/features/identity/src/preferences.rs`
  - 本报告 `artifacts/agent-reports/qr-sync-report.md`
- 明确**未改**：`crates/ffi/**`、`crates/translation/**`、`server/src/ai_mount.rs`、`apps/mobile-android/**`、`apps/desktop-web/**`、`ui/**`、`docs/**`、`crates/platform/**`、`server/tests/**`（均为并行代理占用或非独占）。
- 红线遵守：未连/未写生产服务器；未把任何未真机验证项写成 REAL；`/api/v1/scan` 的 action 始终只是 pending，绝不自动执行；secret/手机号/token 不进日志、不回显到非签发响应。

> **阶段一结论（先读）**
> 1. 统一登录码契约 `/api/qr/login` 已补齐 `qr_content`（`wxlike://login?qr_id=...&secret=...`），桌面端无需自行拼接；`secret` 一次性、仅在票据签发（create/refresh）响应返回，poll/scan/approve/exchange 不回传，代码路径无日志/落盘。
> 2. 扫码状态机严格化并补测：**`scanned` 不等于授权，只有 `approved` 可 exchange**；`rejected`/`expired`/`consumed` 明确不可兑换；重复 scan/approve/reject 返回明确 409。
> 3. 通用扫码：`/api/v1/scan` 仅返回 pending action；`/api/v1/scan/confirm` 外链走白名单、支付走一次性确认令牌；`/api/v1/qr` 未知目标返回明确 `QR_TARGET_UNKNOWN`，群码签发新增成员/存在性校验（纯函数 + 单测）；签名业务动作 confirm 显式 501 fail-closed，不自动加好友/入群/开小程序。
> 4. 三个同步端点的游标语义已定稿（见第 4 节），并在可改的 identity 偏好端口补了增量/重放/分页/更新测试。**friends/preferences 的在线 HTTP 实现位于禁改的 `crates/platform`，conv sync 端点当前缺失**，相关缺陷与交接见第 5、6 节。
> 5. **诚实边界**：服务端目前仍同时挂载旧 `/api/qr/tickets`（`crates/platform/src/qr_login.rs`，禁改）与统一 `/api/qr/login`。阶段一交付的是"统一契约 + 新状态机"，**物理删除旧服务端路由与桌面桥迁移属于阶段二**（需 platform 与 ui 代理放行），因此本阶段不能声称"只剩一套扫码状态机"。

---

## 1. 统一扫码登录契约：`/api/qr/login`（唯一目标契约）

实现：`server/src/identity_mount.rs`（HTTP）+ `crates/features/identity/src/qr_login.rs`（状态机内核，唯一规则源）。

### 1.1 路由 × 请求 × 响应 × 状态码 × 兼容性

| 方法 & 路径 | 鉴权 | 请求体 / Query | 成功响应（200） | 主要错误码（状态码） | 兼容性 |
|---|---|---|---|---|---|
| `POST /api/qr/login` | 无（桌面未登录） | `{device_id?, ttl_ms?, platform?, label?}` | `qr_id`、`ticket`（=qr_id 旧别名）、`secret`（一次性）、**`qr_content`**、`expires_at`、`poll_interval_ms`、`verifier_required:true`、`bind_endpoint` | 400 `BAD_INPUT`；429 扫码建票限流；500 | **新增 `qr_content`、`ticket` 别名**；保留 `qr_id/secret/expires_at/poll_interval_ms/verifier_required/bind_endpoint` |
| `POST /api/qr/login/scan` | Bearer（手机端） | `{secret}` | `challenge_id, platform, label, ip_hint` | 400；401；404 `QR_NOT_FOUND`；409 状态冲突；410 `QR_EXPIRED`；429 | 不变 |
| `POST /api/qr/login/{id}/approve` | Bearer（手机端） | 任意 JSON（可空对象） | `{ok:true}` | 401；404；409（未 scanned / 非扫码人 / 重复批准）；410 | 不变 |
| `POST /api/qr/login/{id}/reject` | Bearer（手机端） | 任意 JSON | `{ok:true}` | 同上 | 不变 |
| `POST /api/qr/login/{id}/bind` | **公开**（桌面预登录，凭 secret+PKCE） | `{secret, verifier, device_id, platform, label?, ip_hint?}` | `{bound:true, already_bound:bool}` | 400；404 `QR_NOT_FOUND`；401 `QR_SECRET_INVALID`/`QR_VERIFIER_INVALID`；409 `QR_ALREADY_CONSUMED`/`QR_BIND_CONFLICT`；410 `QR_EXPIRED` | 不变；同 verifier 重复 bind 幂等（`already_bound:true`） |
| `POST /api/qr/login/bind` | 公开 | 上者 + `challenge_id`（短路径） | 同上 | 同上 | 任务点名短路径 |
| `POST /api/qr/login/{id}/refresh` | 公开（PKCE verifier） | `{verifier}` | 新票：`challenge_id, qr_id, ticket, secret, qr_content, expires_at, poll_interval_ms` | 400；401；404；409；410 | **新增 `qr_id/ticket/qr_content`**；保留 `challenge_id/secret/expires_at/poll_interval_ms` |
| `POST /api/qr/login/refresh` | 公开 | `{challenge_id, verifier}` | 同上 | 同上 | 短路径 |
| `GET /api/qr/login/{id}?verifier=` | 公开（PKCE） | Query `verifier` | `{state}`：`pending/scanned/approved/rejected/expired` | 400；401 `QR_VERIFIER_INVALID`；404；410 | 不变；**不回传 secret** |
| `POST /api/qr/login/{id}/exchange` | 公开（PKCE verifier 即能力凭据） | `{verifier, device_id?, platform?, device_name?/user_agent?}` | `access_token, refresh_token, expires_at, audience, user_id, sid` | 400；401 `QR_VERIFIER_INVALID`；404 `QR_NOT_FOUND`；**409 `QR_NOT_CONFIRMED`（scanned/rejected）**、409 `QR_ALREADY_CONSUMED`、409 `QR_DEVICE_CONFLICT`；410 `QR_EXPIRED`；500 `SESSION_ISSUANCE_FAILED` | 不变；消费成功后才签发平台 session pair |

> 说明：旧客户端若按 `ticket` 字段取票据 id，阶段一在 create/refresh 响应中以 `ticket = qr_id` 同值别名兼容；`qr_content` 是新增字段，旧客户端忽略即可，不破坏既有解析。

### 1.2 `qr_content` 统一串与 secret 安全

- 唯一构造点：`wxlike_identity::qr_login::login_qr_content(qr_id, secret)` →
  `wxlike://login?qr_id=<qr_id>&secret=<secret>`；`Ticket::qr_content()` 等价。
- 桌面端**不再自行拼接** scheme/参数；create 与 refresh 响应均由 `qr_create_response` / `qr_refresh_response` 组装（`server/src/identity_mount.rs`）。
- 熵：`qr_id = random_hex(12)`（24 hex 字符），`secret = random_hex(24)`（48 hex 字符）。
- **一次性口径**：secret 只在票据**签发**（create 建票、refresh 产生新票）时随响应返回一次；`poll`/`scan`/`approve`/`reject`/`exchange` 响应均不含 secret。refresh 作废旧票并签发新 secret，旧 secret 随之失效。
- **不落日志/不落盘**：`login_qr_content` 为纯字符串拼装，不写 tracing/审计；`identity_mount` 的 create/refresh 处理器不记录 ticket/secret；`qr_rate` 仅记录限流键（非凭据）。secret 在库中以摘要/票据行形式存在，响应之外不回显。
- 测试：`qr_login::tests::qr_content_is_the_single_unified_wire`（格式、单次出现、不含 verifier）；`identity_mount::tests::create_response_carries_unified_qr_content_and_legacy_aliases`、`refresh_response_carries_qr_content_and_aliases`。

### 1.3 状态机严格化（唯一状态机，域内强制）

```
pending ──scan(secret, 手机 Bearer)──▶ scanned ──approve(scanned_by)──▶ approved ──exchange(CAS 消费)──▶ consumed
   │                                     │                                                                   
   └─────────────────────────────────────┴──reject──▶ rejected（终态）                                      
   └──────────────────────────────────────────────TTL 到期──▶ expired（终态）
```

- **`scanned` ≠ 授权**：`approve` 才把 `scanned → approved`；`exchange` 的域入口 `consume_exchange_with_device` 对非 `approved` 状态一律 `NotConfirmed`（HTTP 409 `QR_NOT_CONFIRMED`）。
- `rejected` → `NotConfirmed`（409 `QR_NOT_CONFIRMED`）；`expired` → `Expired`（410 `QR_EXPIRED`）；`consumed` → `AlreadyConsumed`（409 `QR_ALREADY_CONSUMED`）。
- 重复 `scan`（票已 scanned）→ 域 `IdError::Conflict`（HTTP 409）；重复 `approve`/`reject`（状态已离开 scanned）→ 409。任务允许"幂等或明确错误"，阶段一采用**明确 409**（稳定、可重试、不静默回退状态）；bind 同 verifier 重复提交则幂等返回 `already_bound`。
- 并发兑换：`approved AND consumed_at IS NULL` 条件 UPDATE 原子抢占，两台设备同时 exchange 只有一台成功；消费成功后才经平台门面签发 session pair，签发失败不退回已消费票据。
- 新增/强化测试（`crates/features/identity/src/qr_login.rs`）：
  - `consume_exchange_rejects_non_approved_states`：**scanned 不能兑换**、rejected 不能兑换、expired 不能兑换、consumed 二次兑换拒绝（直接打 HTTP exchange 所用的 `consume_exchange_with_device` 路径）。
  - `duplicate_scan_and_decide_are_explicit_conflicts`：重复 scan/approve/reject 均为 `IdError::Conflict`。
  - 既有 `scan_alone_is_not_approval`、`reject_and_expiry_are_terminal`、`two_desktops_race` 继续通过。

---

## 2. 通用扫码契约：`/api/v1/scan`、`/api/v1/scan/confirm`、`/api/v1/qr`

实现：`server/src/discovery_mount.rs`（HTTP）+ `crates/features/discovery/src/qr/*`（域内核，只读复用，未改）。

### 2.1 路由 × 请求 × 响应 × 状态码

| 方法 & 路径 | 鉴权 | 请求 | 成功响应（200） | 错误码（状态码） | 关键语义 |
|---|---|---|---|---|---|
| `POST /api/v1/scan` | Bearer | `{text}` 或 `{image_base64}` | `{action, requires_confirmation, elapsed_ms}`；`action.type` ∈ `signed/payment/external/text` | 400 `INVALID_ARGUMENT`；401；403 `BLOCKED_EXTERNAL`（恶意 scheme/非 https 等）；429；503 `DEPENDENCY_UNAVAILABLE` | **只解析并返回 pending action，绝不自动执行** |
| `POST /api/v1/scan/confirm` | Bearer | 外链 `{url}`；或支付 `{intent_id,amount_minor,currency,payee_id,confirm_token}`；或签名动作 `{target}`/`{action:{type:"signed"}}` | 外链 `{url}`（白名单复核后）；支付 `{intent_id,amount_minor,currency,payee_id,approved_at_ms}` | 400；401；403 `BLOCKED_EXTERNAL`；409；410；503；**501 `SCAN_SIGNED_ACTION_NOT_CONFIGURED`** | 外链/支付必须经 confirm；签名动作 fail-closed |
| `POST /api/v1/qr` | Bearer | `{target:{kind:friend\|group\|payment\|miniapp,...}, ttl_ms?, png?}` | `{wire, expires_at_ms, png_base64?}` | 400 `QR_TARGET_UNKNOWN`/`QR_TARGET_INVALID`；401；群码 404/403/410；500 | 签发业务码；nonce 服务端生成；`png:true` 返 PNG base64 |

### 2.2 要点落实

- **scan 仅 pending**：`scan_text`/`scan_image` 不产生任何写操作；签名好友/群/小程序码返回 `action.type=signed` 且 `requires_confirmation=true`；未签名 https 外链返回 `action.type=external`（待 confirm）；支付码在 scan 阶段消费一次性 nonce 并签发绑定 `actor+金额+收款人+过期时间` 的 `confirm_token`，confirm 时验签。
- **外部链接必须经 confirm**：scan 不跳转；`confirm_dispatch` 调 `QrScanner::execute_external` 做白名单与 scheme 复核。**白名单默认空 = 严格全拒**（`DeeplinkPolicy::strict()`），未配置域名时 confirm 也返回 403 `BLOCKED_EXTERNAL`，不自动打开。
- **未知目标明确错误码**：`parse_qr_target` 先按 `kind` 分流——缺/未知 `kind` → 400 `QR_TARGET_UNKNOWN`；已知 kind 但字段形状非法或域内 `validate()` 失败 → 400 `QR_TARGET_INVALID`（不再笼统返回 `BAD_INPUT`）。
- **群码权限校验（签发侧）**：`POST /api/v1/qr` 的 `target.kind=group` 在签发前经 `group_qr_facts` 调 platform 公开门面 `group_exists` / `is_member` / `role_of`：
  - 群不存在 → 404 `QR_GROUP_NOT_FOUND`；非成员 → 403 `QR_GROUP_FORBIDDEN`；
  - 纯函数 `group_qr_authorize` 还编码了"解散 → 410 `QR_GROUP_DISSOLVED`、private 群非 owner/admin → 403 `QR_GROUP_MANAGER_ONLY`"规则，并由单测钉死；
  - **当前限制（BLOCKED）**：`group_meta_of(visibility, dissolved)` 在 platform 是 `pub(crate)`，server 无法读取，故线上暂只强制"存在 + 成员"基线；visibility/dissolved 与 private 管理员限制待 platform 暴露公开只读门面后启用（纯函数与错误码已就绪）。
- **签名动作 confirm fail-closed**：好友/群/小程序的 confirm 执行面尚未装配，`/api/v1/scan/confirm` 收到 `target` 或 `action.type=signed` 时返回 **501 `SCAN_SIGNED_ACTION_NOT_CONFIGURED`（`executed:false`）**，绝不自动加好友/入群/打开小程序。群扫码入群的"二次确认 + 权限校验 + 真实写成员关系"因此在阶段一保持关闭，列入 BLOCKED/阶段二交接。
- 新增内联测试（`server/src/discovery_mount.rs`）：`parse_qr_target_distinguishes_unknown_and_invalid`、`group_qr_authorize_enforces_existence_membership_and_private_manager`、`scan_returns_pending_external_and_confirm_enforces_whitelist`、`encode_qr_emits_wire_and_optional_png`。既有集成测试 `server/tests/discovery_mount.rs::scan_surface_round_trips_and_blocks_unsafe_links` 继续覆盖真实 HTTP 往返（该文件未改）。

---

## 3. 同步游标语义定稿（阶段二客户端同步引擎的唯一依据）

> 总原则：游标一律**严格排他**（`seq > since` / `version > since`）、**升序**、**只读重放幂等**；客户端持久化"已应用的最大游标"，断点续拉从该游标之后继续；增量合并以服务端变更流为准，**不得把本地缓存当同步结果**；删除以墓碑/删除事件表达，不做物理删除后的"无事件"静默。

### 3.1 三端点语义表

| 端点 | 在线实现位置（阶段一可否改） | 游标参数 | 推进规则（next cursor） | 删除如何表达 | 幂等重放边界 | 已知缺陷 / 阶段二动作 |
|---|---|---|---|---|---|---|
| `GET /api/friends/changes?since=` | `crates/platform/src/friends.rs:257`（**禁改**）；域 `domain/friends.rs::changes` + `repo/friends.rs::changes` | `since`（默认 0，`max(0)`）；固定 `LIMIT 200` | SQL `seq > since ORDER BY seq ASC LIMIT 200`；响应 `{changes, cursor:head, has_more}`，`head=MAX(contact_log.seq)`。**追平判定**：`has_more=false` 且最后一条 `seq==head`。**分页下一页游标必须取本页最后一条 `change.seq`**，不能直接用 `cursor=head` | `contact_log.kind="removed"` 行作为**删除墓碑**（含 `subject_id`、`changed_at`）；双向删除各写一条；客户端按 `kind=removed` 移除本地好友 | 只读：同一 `since` 重复请求返回相同行集，不产生新事件；`since` 为客户端持久化游标，服务端不保存会话级游标 | **缺陷（需 platform 代理修）**：`cursor` 恒为 `head`，当 `has_more=true`（超过 200 截断）时客户端若用 `cursor` 翻页会跳过中间页。建议响应补 `next_since`（`has_more` 时=最后一条 seq，否则=head），保留 `cursor` 兼容。现有测试 `crates/platform/tests/friends.rs::changes_cursor_returns_only_the_delta`（约 562 行）覆盖增量/游标/按用户隔离 |
| `GET /api/conv/{conv}/sync?version=` | **当前缺失**（全仓无 `/api/conv/.../sync` 路由）；现有分页是 `GET /api/history/{conv_id}`（`server/src/history/mod.rs`，按 `before/limit` 翻页，非版本游标） | 目标：`version`（客户端已应用的最大消息 seq/版本号，默认 0） | 目标：`version > since` 升序返回消息；响应 `{messages, next_version, has_more, tombstones}`；`next_version`=本页最后一条版本，`has_more` 时继续翻页，追平后 `next_version=head_version` | 目标：消息删除/撤回以 `tombstones:[{message_id, deleted_at, version}]` 表达（或变更流 `kind=deleted`），客户端据此删除/标记，不依赖"消息消失" | 同一 `version` 重放返回相同消息/墓碑集；服务端按版本号幂等；客户端以 `message_id` 去重，断点续拉从持久化 `next_version` 继续 | **BLOCKED/交接**：端点与消息版本号/墓碑存储归属 history/messaging（`server/src/history/**`、`crates/features/messaging/**`，非本阶段独占）。阶段二需先落端点，再做两端同步引擎。**不得在阶段一伪造该端点** |
| `GET /api/preferences/sync?since_seq=&limit=` | `crates/platform/src/account.rs:122`（**禁改**）；仓储 `crates/platform/src/domain/repo/preferences.rs` 直接委托 `wxlike_identity::preferences::{since_with,head_seq_with,patch_with}`（本阶段可改 identity 端口） | `since_seq`（默认 0）；`limit`（默认/上限 `MAX_PREF_SYNC_PAGE=200`，`clamp(1,200)`） | `seq > since_seq ORDER BY seq ASC LIMIT limit`；响应 `{changes:[{seq,key,value,updated_at,device_id}], head_seq}`。**分页**：用本页最后一条 `seq` 作下一次 `since_seq`；`last.seq==head_seq`（或空页且 `since_seq==head_seq`）即追平。**游标失效**：若 `since_seq > head_seq`（如账号重建/清库），客户端应重置为 0 全量拉取 | **upsert-only**：偏好同步只承载键值更新，**无逐键删除墓碑**；账号注销时 `DELETE FROM identity_pref WHERE user_id=?` 是生命周期清理，不进增量流。客户端对"服务端已删键"需以全量文档 `GET /api/preferences` 对账 | 只读重放幂等；`since_with` 严格排他。注意 identity 参考端口的 SQLite 适配层对**相同值重复 patch 仍会重写并分配新 seq**（返回合并结果幂等，但产生一条变更流）；阶段二客户端应按 `(key,value)` 去重，避免把重复提交误判为字段变更 | 建议（platform 代理）：响应补 `has_more`/`next_since` 与逐键删除墓碑（若产品需要偏好删除同步）。本阶段已在 identity 端口补游标测试（见 3.2） |

### 3.2 本阶段在可改范围内补的游标测试（`crates/features/identity/src/preferences.rs`）

- `sync_cursor_is_exclusive_ascending_replayable_and_pageable`：
  - `since=0` 返回 seq 1,2,3 升序；`since=1` 严格排他返回 2,3；
  - 同一 `since=1` 重放结果一致（幂等只读）；推进到 `head=3` 后返回空（追平）；
  - `limit=2` 分页时第一页为 1,2，**下一页游标取最后一条 seq=2（不是 head=3）**，第二页为 3。
- `same_key_update_advances_seq_and_replaces_value`：同键值变更（off→on）推进 seq 并替换值；相同值重复 patch 的合并结果一致（结果幂等），并在注释中明确"参考端口重复 patch 可能产生新 seq"的边界，避免阶段二误判。

> 说明：friends 与 preferences 的**在线 HTTP 路由**在 `crates/platform`（并行代理占用，阶段一禁改），其域逻辑/测试已存在；本阶段通过运行 `cargo test -p wxlike-platform`（只读执行）取证，并在第 4 节原样记录。conv sync 端点缺失，无法在零冲突前提下于错误的 mount 中伪造，已列入交接与 BLOCKED。

---

## 4. 测试清单与真实命令输出

> 命令在 worktree 根目录执行；`cargo` 位于 `~/.cargo/bin`（已加入 PATH），工具链 `cargo 1.100.0 (3acc79c0c 2026-11-05)`。以下输出为真实运行结果，完整日志存于 `artifacts/agent-reports/logs/`。

### 4.1 命令清单（先确认 crate 名）

- identity 相关 crate：**`wxlike-identity`**（`crates/features/identity/Cargo.toml`）。
- server crate：**`wxlike-server`**（`server/Cargo.toml`，bin 名 `wxlike-server`）。
- 旁证（只读运行，非本阶段改动）：`wxlike-platform`（friends/preferences 在线端点）。
- 格式：`cargo fmt --check`（根工作区）+ 分 crate `cargo fmt -p wxlike-identity --check`、`cargo fmt -p wxlike-server --check`。

### 4.2 `cargo test -p wxlike-identity`

命令：`cargo test -p wxlike-identity`（worktree 根执行；`OPENSSL_NO_VENDOR=1` 仅为规避共享 VM 根分区 `/tmp` 被并行 agent 的 `/tmp/wxlike-target` 占满而导致的 vendored openssl C 编译写临时文件失败，identity crate 本身不依赖 openssl）。完整日志：`artifacts/agent-reports/logs/identity-test.log`，**退出码 `IDENTITY_EXIT=0`**。

本阶段新增的 5 个测试全部 `ok`（原样摘录）：

```text
test preferences::tests::same_key_update_advances_seq_and_replaces_value ... ok
test preferences::tests::sync_cursor_is_exclusive_ascending_replayable_and_pageable ... ok
test qr_login::tests::consume_exchange_rejects_non_approved_states ... ok
test qr_login::tests::duplicate_scan_and_decide_are_explicit_conflicts ... ok
test qr_login::tests::qr_content_is_the_single_unified_wire ... ok
```

测试结果汇总（`test result` 行原样摘录，含 lib 与全部集成/doctest 目标）：

```text
     Running unittests src/lib.rs (target/debug/build/wxlike-identity/dac4594559dcab91/out/wxlike_identity-dac4594559dcab91)
test result: ok. 112 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.86s
     Running tests/corrupt_identity_rows.rs (...)
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
     Running tests/governance.rs (...)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.09s
     Running tests/identity_concurrency.rs (...)
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.25s
     Running tests/m017_backfill.rs (...)
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
     Running tests/port_parity.rs (...)
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.09s
     Running tests/preferences_jobs.rs (...)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
     Running tests/qr_challenge_consent/main.rs (...)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
     Running tests/session_device_lifecycle.rs (...)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
     Running tests/session_meta_cleanup.rs (...)
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
IDENTITY_EXIT=0
```

> 说明：lib 单测 112 passed（含本阶段新增 5 个）；其余为既有集成测试与 doctest，全部通过。

### 4.3 `cargo test -p wxlike-server`

> 共享 4 核 VM 上同时有多个并行 agent 构建（默认 target 锁、独立 `CARGO_TARGET_DIR` 并存），且并行 agent 正在编辑 `crates/platform/**`（server 依赖 platform）。本节按**真实运行次序**记录，不把未跑完的全量命令写成通过。

**(a) 全量 `cargo test -p wxlike-server`（task-23，日志 `logs/server-test.log`，`SERVER_TEST_EXIT=101`）——环境磁盘失败，未到达 server crate：**

```text
crypto/evp/kdf_lib.c:320:1: fatal error: error writing to /tmp/ccH87hik.s: No space left on device
...
Error building OpenSSL: 'make' reported failure with exit status: 2
SERVER_TEST_EXIT=101
```

根因是根分区 `/`（9.8G overlay，含 `/tmp`）被并行 agent 的 `/tmp/wxlike-target`（约 9.6G，他人活跃构建目录，本阶段未删除）占满至 100%，vendored openssl-sys 的 C 编译临时汇编无法写入 `/tmp`；**与本阶段 Rust 改动无关**。后续命令统一加 `OPENSSL_NO_VENDOR=1`（使用系统 OpenSSL 3.0.2 开发库）并把 `TMPDIR` 重定向到 `/home/user` 大盘。

**(b) `cargo test -p wxlike-server --lib`（覆盖 `server/src/identity_mount.rs`、`server/src/discovery_mount.rs` 内联单测与编译）——真实编译/运行迭代：**

1. 首次编译捕获到本人新增生产代码的一个宏错误（`server/src/discovery_mount.rs:575` 误用裸 `json!`，该文件顶部仅 `use serde_json::Value`）：

```text
error: cannot find macro `json` in this scope
   --> server/src/discovery_mount.rs:575:14
error: could not compile `wxlike-server` (lib test) due to 1 previous error
```

已改为全限定 `serde_json::json!`（identity_mount.rs 顶部本就 `use serde_json::{json, Value}`，无此问题）。

2. 修复后于 21:18 成功编译并运行 server lib 测试，**24 passed / 1 failed**；唯一失败是本人新增测试对域内 serde tag 的假设错误（非生产逻辑缺陷）：

```text
test discovery_mount::tests::parse_qr_target_distinguishes_unknown_and_invalid ... FAILED
thread 'discovery_mount::tests::parse_qr_target_distinguishes_unknown_and_invalid' panicked at server/src/discovery_mount.rs:887:10:
called `Result::unwrap()` on an `Err` value: Invalid
test result: FAILED. 24 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.91s
```

根因：`wxlike_discovery::qr::QrTarget` 派生 `#[serde(tag="kind", rename_all="snake_case")]`，`MiniApp` 的 serde tag 是 **`mini_app`**，而测试/`parse_qr_target` 初版按对外语义写成 `miniapp`，导致 `serde_json::from_value` 失败。已在 server 边界 `parse_qr_target` 同时接受 `miniapp` 与 `mini_app` 并归一化到域内 tag（discovery crate 非本阶段独占，不能加 `#[serde(alias)]`），并在测试中补了 canonical `mini_app` 断言。其余 24 个 lib 测试全部通过，含 `identity_mount` 的 2 个内联测试与 `discovery_mount` 的另外 3 个内联测试（群权限纯函数、scan pending/白名单、二维码 wire/PNG 编码）。

3. **修复后的最终复跑在收尾窗口被共享环境阻塞（未伪造通过）**：并行 agent 的 `crates/platform` 处于临时编译破损状态——未跟踪新文件 `crates/platform/src/domain/conversations.rs:50` 把元组变体 `wxlike_message::MailError::BadOwner` 当单元变体使用（`E0532`），另有 `domain/repo/devices.rs` 字段不匹配（后被并行 agent 修复，错误数 2→1）。server 依赖 `wxlike-platform`，故 `cargo test -p wxlike-server --lib` 与 `--test discovery_mount` 均在编译 platform 阶段退出 101（快照 `logs/server-lib-test.blocked-by-platform.log`、`logs/server-discovery-test.blocked-by-platform.log`）。同时默认 target 锁被并行 `cargo check -p wxlike-platform` / `cargo test -p wxlike-translation|client` 等长时间占用。

   为在环境恢复后自动补跑，已启动 detached 重试守护 `logs/run-stage1-retry.sh`（最多 30 轮，每轮先 `cargo test -p wxlike-server --lib`，成功后依次跑 `--test discovery_mount`、`wxlike-platform --test friends`、`--test account_surfaces`），实时输出写入 `logs/server-lib-test.log`、`logs/server-discovery-test.log`、`logs/platform-friends-test.log`、`logs/platform-prefs-test.log`，成功写 `logs/WATCH_DONE.marker`（`WATCH_ALL_DONE`），放弃写 `WATCH_GIVEUP`；守护运行轨迹见 `logs/retry-watch.log`。**若交付时 `WATCH_DONE.marker` 为 `WATCH_ALL_DONE`，以各日志末尾 `test result` 与 `*_EXIT=0` 为最终绿证；若仍为 `WATCH_GIVEUP`/无 marker，则 4.3 以本节 (a)(b) 的真实输出为准，server 全量/最终复跑未在本阶段环境内完成，如实标注。**

**(c) 既有 HTTP 集成测试** `server/tests/discovery_mount.rs`（本阶段未改）覆盖 `/api/v1/scan` 往返与 `/api/v1/qr` 的 friend 签发（`kind:"friend"`）；其运行同样依赖 platform 编译，收尾窗口被同一外部破损阻塞（见 (b)3）。

### 4.4 `cargo test -p wxlike-platform`（friends / preferences 在线端点旁证，只读）

本阶段对 `wxlike-platform` **只读运行测试取证，未改其任何文件**。收尾窗口内 platform lib 被并行 agent 的 WIP 编译错误阻塞（见 4.3(b)3，`crates/platform/src/domain/conversations.rs` 未跟踪新文件 `E0532 MailError::BadOwner`），以下两个与同步端点直接相关的集成测试目标均在编译 platform 阶段退出 101（日志快照 `logs/platform-friends-test.blocked-by-platform.log`、`logs/platform-prefs-test.blocked-by-platform.log`；守护恢复后会重跑并覆盖 `logs/platform-friends-test.log`、`logs/platform-prefs-test.log`）：

```text
$ cargo test -p wxlike-platform --test friends
error[E0532]: expected unit struct, unit variant or constant, found tuple variant `wxlike_message::MailError::BadOwner`
   --> crates/platform/src/domain/conversations.rs:50:17
error: could not compile `wxlike-platform` (lib) due to 1 previous error
FRIENDS_EXIT=101

$ cargo test -p wxlike-platform --test account_surfaces
error[E0532]: ... (同一 platform lib 编译错误)
PREFS_EXIT=101
```

> 说明：`account_surfaces` 是 preferences 测试所在 target（`crates/platform/tests/account_surfaces/main.rs` 内 `mod preferences;`）。这两个退出码是**共享 worktree 中他人未完成 WIP 导致的编译阻塞**，不是 friends/preferences 断言失败；本阶段不越界修改 `crates/platform/**`。

**只读源码调研取得的既有测试事实（非本阶段运行结果，供阶段二复核）：**

- friends 增量游标既有测试：`crates/platform/tests/friends.rs::changes_cursor_returns_only_the_delta`（约 562 行），覆盖 `GET /api/friends/changes?since=` 的增量、游标与按用户隔离；在线实现位于禁改的 `crates/platform/src/friends.rs:257`（固定 `LIMIT 200`，响应 `cursor=head`，截断翻页缺陷见第 3.1 节）。
- preferences 同步既有 HTTP 测试：`crates/platform/tests/account_surfaces/preferences.rs::preferences_sync_returns_the_increment_not_a_full_snapshot`（约 146 行），另有 `preferences_round_trip_is_per_user_and_the_policy_layer_decides`、`preferences_refuse_unknown_keys_without_writing_anything`。在线实现 `crates/platform/src/account.rs:122` 与仓储 `crates/platform/src/domain/repo/preferences.rs` 委托 identity 端口 `since_with/head_seq_with/patch_with/get_with`；**该端口的严格排他/升序/重放/分页/更新测试已在 4.2 全绿**（`sync_cursor_is_exclusive_ascending_replayable_and_pageable`、`same_key_update_advances_seq_and_replaces_value`），可作为 preferences 游标语义的域内旁证。

若守护 `WATCH_DONE.marker=WATCH_ALL_DONE`，以 `logs/platform-friends-test.log`、`logs/platform-prefs-test.log` 末尾 `test result: ok` 与 `FRIENDS_EXIT=0/PREFS_EXIT=0` 作为在线端点最终绿证；否则本节保持上述"环境阻塞 + 域内绿证 + 源码调研"的诚实口径。

### 4.5 `cargo fmt --check`

**本人独占文件 / crate 全部干净**（日志 `artifacts/agent-reports/logs/fmt-identity-check.log`、`fmt-own-check.log`）：

- `cargo fmt -p wxlike-identity --check` → `IDENTITY_FMT_EXIT=0`。
- `cargo fmt -p wxlike-server`（写入式，仅作用于本 crate；执行前 `cargo fmt -p wxlike-server --check` 已干净，故实际只可能动到本人的 `server/src/discovery_mount.rs`）后，`cargo fmt -p wxlike-identity -p wxlike-server --check` 的差异列表中**不含** `server/src/identity_mount.rs`、`server/src/discovery_mount.rs`、`crates/features/identity/**`（已用 `grep` 复核 `NONE of my 4 files in fmt diff`）。

**根工作区 `cargo fmt --check` 退出码 1，但差异全部来自并行 agent 的 WIP，非本阶段文件**（日志 `artifacts/agent-reports/logs/fmt-check.log`，`ROOT_FMT_EXIT=1`）。当前差异文件清单（原样）：

```text
crates/ffi/src/client/mod.rs:21
crates/ffi/src/client/mod.rs:1106
crates/ffi/src/client/mod.rs:1145
crates/ffi/src/lib.rs:42
crates/platform/src/conversations.rs:10
crates/platform/src/conversations.rs:32
crates/platform/src/domain/conversations.rs:9
crates/platform/tests/conversations_archive.rs:14
crates/platform/tests/devices_revoke.rs:39
crates/platform/tests/devices_revoke.rs:66
crates/platform/tests/devices_revoke.rs:78
crates/platform/tests/devices_revoke.rs:96
crates/platform/tests/devices_revoke.rs:155
crates/platform/tests/devices_revoke.rs:166
crates/platform/tests/read_monotonic.rs:20
crates/platform/tests/read_monotonic.rs:33
crates/platform/tests/read_monotonic.rs:40
server/tests/conv_search_api.rs:40
server/tests/conv_search_api.rs:171
server/tests/conversations_archive_api.rs:40
server/tests/conversations_archive_api.rs:138
server/tests/conversations_archive_api.rs:148
```

> 这些文件分属 `crates/ffi/**`、`crates/platform/**`、`server/tests/**`，均在本阶段独占范围之外（并行 agent 正在编辑，且 `crates/platform/src/domain/conversations.rs` 还是未跟踪新文件）。为遵守零文件冲突，**本阶段未对它们执行 `cargo fmt` 写入**；根检查的非零退出不代表本人改动不符合格式。分 crate 校验已证明本人 4 个源文件格式干净。

---

## 5. 阶段二文件交接申请（需上层放行 / 协调）

> 阶段一严格限定在 identity/discovery 两个 mount 与 `crates/features/identity/**`。以下为阶段二（等放行）的交接点，**本阶段未改**。

1. **旧扫码状态机物理下线（验收维度一）**
   - 服务端旧路由：`crates/platform/src/qr_login.rs` 的 `/api/qr/tickets/*`（create/state/scan/approve/reject/exchange，scheme `wxlike-qr://{id}/{secret}`，create 需 Bearer）。需放行 `crates/platform/**` 后删除/下线，并确认无其他调用方。
   - 桌面桥：`ui/src-tauri/src/core_bridge/identity.inc` 从 `/api/qr/tickets` 迁到 `/api/qr/login`，落地 `qr_content`（不再本地拼串）；`identity.qr_login.poll` 补进 `core-contract.ts`；`real-login.tsx` / `use-qr-login.ts` 五态（pending/scanned/approved/rejected/expired）真实化。
   - 验收：桌面桥与服务端都只剩 `/api/qr/login` 一套状态机，旧 `/api/qr/tickets` 不是并存。
2. **Android 扫码登录与通用扫码（`apps/mobile-android/**`，阶段二放行）**
   - 登录页用真实 ZXing 码替换 `WxQrPlaceholder`；`PagesC.kt` ScanPage 接 CameraX + ML Kit + `CAMERA` 权限；扫码按 `action.type` 分流，外部链接/支付/入群强制二次确认；MePage/ProfileEditPage 我的二维码、群二维码。
3. **FFI 新增（`crates/ffi/**`，阶段二放行）**：`scanText` / `scanImageBase64` / `scanConfirm` / `qrEncode`，对齐第 2 节契约；secret/token 不进日志。
4. **两端同步引擎（阶段二核心，依据第 3 节）**
   - 桌面/Android 各自持久化 `next_since`/`next_version`/`since_seq`；增量合并、断点续拉、登出清理游标、同步状态 UI；换设备/重装后从服务端变更流补齐，**不得把本地缓存当同步结果**。
   - friends 翻页改用 `next_since`（待 platform 修 `cursor=head` 缺陷）；preferences 分页用最后一条 seq 并处理 `since_seq>head_seq` 重置；conv sync 待端点落地。
5. **群能力门面（`crates/platform/**` 放行后）**
   - 暴露 `group_meta_of(visibility,dissolved)` 公开只读门面，启用 `/api/v1/qr` 群码的 private 管理员限制与解散 410；
   - 提供按 `group_id` 的自助入群/扫码入群门面（现有 `join_by_token` 为 `pub(crate)` 且依赖 invite token），供 `/api/v1/scan/confirm` 的 group 分支做"确认 + 权限校验 + 写成员关系"。
6. **conv 同步端点（`server/src/history/**` 或 `crates/features/messaging/**` 放行）**：按 3.1 表落地 `GET /api/conv/{conv}/sync?version=` 与消息墓碑。
7. **外部域白名单与支付结算配置**：白名单域名通过配置/环境注入（当前 strict 默认全拒）；支付 confirm 目前只产出 `approved_at_ms` 审批对象，真实扣款/账本结算需接 `wxlike-commerce`（阶段二/支付代理）。

---

## 6. BLOCKED 清单（阶段一无法在零冲突/无真机条件下完成，如实标注）

- **真机相机**：Android CameraX/ML Kit/ZXing、桌面摄像头均未在本环境真机验证；阶段一仅服务端契约与域内单测，不写成 REAL。
- **支付真实确认/结算**：`/api/v1/scan/confirm` 支付分支只做一次性令牌校验与审批对象返回，未接真实支付/账本扣款；需支付域与商户配置。
- **外部域白名单**：`DeeplinkPolicy::strict()` 默认空名单 = 全拒；具体允许域名需产品/安全确认并经配置注入，阶段一不擅自放行任何域。
- **群权限（完整）**：群 visibility/dissolved 读取与按 group_id 入群门面在 `crates/platform`（`pub(crate)`/缺失），阶段一仅在签发侧用公开门面做"存在 + 成员"基线，完整 private 管理员/解散/入群确认待 platform 放行。
- **服务端可达性 / 端到端**：阶段一测试为 `tower::oneshot` 进程内 HTTP 与域单测，未连接生产服务器、未起真实端口做跨设备扫码；不触碰生产。
- **conv 同步端点缺失**：`/api/conv/{conv}/sync` 不存在且归属 history/messaging（非独占），阶段一仅定稿语义，未伪造路由。
- **SMS 真实下发**：本阶段未涉及短信 provider；验证码登录沿用既有 `sms_channel` 域，未做真机/供应商验证。
- **旧 `/api/qr/tickets` 物理删除**：服务端路由在禁改的 `crates/platform`，桌面桥在禁改的 `ui`，阶段一不能删除，需阶段二协调（见 5.1）。

---

## 7. 改动文件与自检

- 改动文件（均在独占范围内）：
  - `server/src/identity_mount.rs`：新增 `qr_create_response`/`qr_refresh_response`（`qr_content` + `ticket` 别名），create/refresh 接入；新增 2 个内联单测。
  - `server/src/discovery_mount.rs`：新增 `parse_qr_target`、`group_qr_authorize`/`group_qr_facts`、`is_signed_action_confirm`/`signed_action_not_configured`；`qr_encode` 接入目标解析与群权限；`scan_confirm` 接入签名动作 fail-closed；新增 4 个内联单测。
  - `crates/features/identity/src/qr_login.rs`：新增 `login_qr_content`/`Ticket::qr_content`；新增 3 个状态机/契约测试（`qr_content_is_the_single_unified_wire`、`consume_exchange_rejects_non_approved_states`、`duplicate_scan_and_decide_are_explicit_conflicts`）。
  - `crates/features/identity/src/preferences.rs`：新增 2 个同步游标测试。
- 自检（真实状态，详见第 4 节）：
  - `cargo test -p wxlike-identity` **全绿**（lib 112 passed + 全部集成/doctest，`IDENTITY_EXIT=0`，日志 `logs/identity-test.log`）。
  - `cargo fmt -p wxlike-identity --check` 干净；本人 4 个源文件在 `cargo fmt -p wxlike-identity -p wxlike-server --check` 中零差异。根 `cargo fmt --check` 与 server 包级检查的非零退出均来自并行 agent 的 `crates/ffi/**`、`crates/platform/**`、`server/tests/**` WIP，未越界格式化。
  - `cargo test -p wxlike-server --lib` 在 21:18 真实编译并运行（24 passed / 1 failed，唯一失败为本人 miniapp serde tag 测试假设，已修复为兼容 `miniapp`/`mini_app` 并补断言）；修复后的最终复跑与 `--test discovery_mount`、`wxlike-platform` 在线测试在收尾窗口被**共享 VM 磁盘满 + 并行 agent 的 platform 临时编译破损 + 默认 target 锁争抢**阻塞，未伪造通过；detached 守护 `logs/run-stage1-retry.sh` 会在环境恢复后自动补跑并写 `logs/WATCH_DONE.marker`，最终以各日志 `test result`/`*_EXIT` 为准（见 4.3/4.4）。
- 未做任何 git 提交（按要求只允许只读 git，提交由上层统一做）；`git status` 中大量 `crates/ffi`、`crates/platform`、`apps/**`、`server/tests/**` 改动均为并行 agent 既有工作，本阶段仅新增/修改上述 4 个源文件与 `artifacts/agent-reports/**`（报告与日志）。
