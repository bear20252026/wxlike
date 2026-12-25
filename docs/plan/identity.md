# G02 身份 / 关系 / 安全域桌面端落地计划与实现说明

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围：G02-01 ~ G02-07、G02-09（PARTIAL 卡）的**后端 crate + 桌面桥碎片**。
> 不含桌面 UI（`apps/desktop-web/**`、`ui/src-tauri/src/**` 除本碎片外），属其他代理。
> 所有权：仅写 `crates/features/identity/**`、`crates/features/relations/**`、
> `crates/features/security/**`、`crates/core/src/e2ee/**`（本轮未改）、
> `integration-requests/G02/**`、`docs/plan/identity.md`，以及**新建**
> `ui/src-tauri/src/core_bridge/domains/identity.inc`。
> 未改 `dispatch.inc`、`support_state.inc`、`apps/desktop-web/**`、根 `Cargo.toml`、
> `server/src/lib.rs`、`crates/api/**`、`server/src/*_mount.rs`、`contracts/lock-policy*`、
> `scripts/**`、其他组 crate。未 commit / 未 push / 未 reset，未覆盖他人未提交改动。

## 0. 本轮结论（先看）

- 三个 feature crate（`wxlike-identity` / `wxlike-relations` / `wxlike-security`）与
  `wxlike-core` 在 HEAD 工作树上**基线 `cargo check` 即 exit 0**；G02 域侧状态机、
  持久化与单测已由前序工作落地（identity 100、relations 50、security 25 个 `#[test]`，
  本轮按约定**未跑 `cargo test`**）。
- 本轮净新增/修改：
  1. `crates/features/identity/src/sms_channel.rs`（**新**）：短信发送端口 +
     `UnconfiguredSmsSender` fail-closed 缺省适配器 + 投递失败作废挑战；
  2. `crates/features/identity/src/login_challenge.rs`：新增 `burn_with`（发送失败作废）；
  3. `crates/features/identity/src/lib.rs`：登记 `pub mod sms_channel;`；
  4. `ui/src-tauri/src/core_bridge/domains/identity.inc`（**新**）：32 个
     `identity.*` / `device.*` / `security.*` 桥处理器 + `g02_identity_router`；
  5. `docs/plan/identity.md`（本文件，**新**）；
  6. `integration-requests/G02/G02-bridge-fragment.yaml`（**新**）：桥碎片注册请求。
- `relations` / `security` / `core/e2ee` 本轮**审计后未改代码**：要求的状态机、
  持久化、adapter 口径均已存在且编译通过（见第 1、2 节）。
- 桥碎片**尚未被 `core_bridge.rs` include、尚未进 `dispatch` 路由/`IMPLEMENTED_ACTIONS`**，
  按第七节注册协议由 R1 串行登记；已用最小桩工程 `cargo check` 验证类型（第 5 节）。

## 1. 每张 G02 卡现在实现了什么

### G02-01 账号会话与设备生命周期（identity）
- `crates/features/identity/src/session/mod.rs`：会话签发 `open_default`、鉴权
  `authenticate_with`（access token + audience user/admin 分离）、`logout_all_with`
  批量失效、serial 轮转（条件 UPDATE 防并发重号）、刷新链联动。
- `src/refresh.rs`：refresh token 签发/轮换/重放检测（并发输家按重放处理并吊销家族）、
  `revoked_at` 落库；`src/step_up.rs`：敏感动作 step-up 通行证（`device.revoke`、
  `account.export`、`account.delete`）单次消费、5 分钟有效。
- `src/device.rs`：设备注册 `register_with`（`MAX_DEVICES_PER_USER = 32` 上限、
  get→admit 竞态用唯一约束裁决）、信任、撤销、列表；设备与账号绑定，并发登录受
  设备上限 + 刷新重放吊销 + 会话撤销约束；`platform` 已挂
  `GET/POST /api/devices`、`POST /api/devices/{device_id}/revoke`、
  `POST /api/sessions/{sid}/revoke`、`POST /api/sessions/revoke-others`。
- 持久化：`identity_session` / `identity_refresh_token` / `identity_device` /
  `identity_step_up` 等表，经 `sqlport::{SqlExec,SqliteExec}` 端口访问，SQLite 适配层
  与可注入内存/PG 端口核心分离；写命令幂等。
- 桥碎片：`identity.login`、`identity.logout`、`identity.refresh`、
  `identity.session.list`、`identity.session.revoke`、`identity.device.list`、
  `identity.device.revoke`，以及 `device.list` / `device.revoke` 别名。

### G02-02 好友、新朋友、群与隐私规则（relations）
- `crates/features/relations/src/friend.rs`：好友申请状态机
  `send → accept/reject/cancel`（`Status` 封闭枚举，坏值不折默认）、`block/unblock`、
  `remove`、`incoming/outgoing`；关系级别 `RelationLevel` 与访问控制 `Acs`
  （`policy/set_policy`、`may_add`、`may_see`、`acs_toward/want_of/grant/rejoin`），
  **加我/看我/发消息**在读写两端都有判定：写侧 `may_add`/`may_see`/`RelationsPort::MessageGate`
  （`port.rs`），读侧 `friend_ids`/`incoming`/`policy` 与 security 域纯函数联动。
- `src/group/`：`profile.rs`（`create`/`add_members`/`common_groups`）、
  `members.rs`（`kick`/`leave`/`dissolve`）、角色更新（owner/admin/member，
  `port.rs` 的 `is_joiner/is_reader/is_writer/is_approver/is_sharer`）、群可见性；
  `src/governance.rs`：管理员群治理 `govern` + `group_view_with` 元数据视图（G02-09 协作面）。
- `src/prefs.rs`：好友隐私偏好（谁能加我/看我/发消息）持久化；`src/port.rs` 定义
  `RelationsPort` 与 `MessageGate`，供消息域在发消息前做闸门，不复制关系模型。
- 服务端已挂 `/api/friends/*`、`/api/groups/*`（含 requests、block、prefs、members、
  role、visibility、dissolve、join-requests 等）。
- 说明：relations 桌面桥沿用既有根 `core_bridge/relations.inc`（旧 D6 臂）；本轮碎片
  按任务边界只覆盖 `identity.*`/`device.*`/`security.*`，**未重复定义 relations.* 臂**，
  避免与旧桥 catalog 漂移。G02-02 若需新契约 action，由 R1 在 relations 路由登记。

### G02-03 多设备 E2EE 与密钥分发（security + core/e2ee）
- `crates/features/security/src/device_keys.rs`：设备身份密钥 + 一次性预密钥包
  `PreKeyBundle`，`publish` / `claim` / `claim_user` / `rotate` / `verify` /
  `is_verified` / `revoke` / `list`，SQL 持久化；轮换走新包先验再替换，禁止静默替换
  身份密钥（防服务端伪装可信设备）。
- `crates/core/src/e2ee/`：`envelope.rs` 的 `EncryptedEnvelope`（多设备信封路由元数据
  校验 + `Crypto::seal_envelope/open_envelope`）、`dm.rs`（单聊 `Crypto`）、
  `group.rs`（群加密）、`device.rs`（口令派生设备密钥）、`at_rest.rs`（OS 密钥库
  AEAD 包裹）、`bundle.rs`/`snapshot.rs`/`persist.rs`；算法统一 vodozemac +
  XChaCha20Poly1305 + Argon2id，security crate 不引入第二套密码学。
- 服务端已挂 `POST/GET /api/keys`、`GET /api/keys/{user_id}`；
  `POST /api/keys/rotate` **域函数已实现但 HTTP 路由未注册**（见第 4 节 G00）。
- **诚实边界**：服务端 `publish/claim` 是真实的密钥包分发接口；但"对端设备间加密信封
  的实时投递/成员认证通道"属 G03/G10 消息与密钥协商面，本轮不伪造加密成功。桌面桥
  `security.keys.*` 仅代理服务端；`security.privacy.evaluate` 在无服务端评估端点、且桥
  HTTP-only 未链接 features crate 时返回 `NOT_IMPLEMENTED`（第 2 节）。

### G02-04 本地 SecretStore 与口令快照（security）
- `crates/features/security/src/secrets.rs`：`WXSV1` 本地密钥库，随机主密钥 K 只在内存
  （`Zeroizing`），三条独立包裹路径：口令（`wxlike_core::e2ee::seal_secret_blob`，
  Argon2id 头+盐）、一次性恢复码（HKDF-SHA256→XChaCha20Poly1305）、OS 密钥库
  （`seal_at_rest`）；`unlock/lock/seal/open/rotate/recover/bind_os_key`，
  `save_atomic`（先 `.tmp` 再 rename）、`migrate_legacy`（先建库→写载荷→回读校验→
  原子落盘→最后删裸密钥 `secret-device.key`）；`SecretStorePort` trait 抽象。
- 明文主密钥/载荷**不落盘**，落盘的只有 AEAD 密文与包裹头；错误口令与文件损坏区分
  （`CryptoError::WrongPassphrase` vs `Corrupted`）。
- 桌面桥旧臂 `security.lock/unlock` 已在 `dispatch.inc` session_router 登记（本轮不重复）；
  密钥库的桌面 keyring/AEAD 宿主接线属 R1/桌面壳，桥侧不直接调 Rust crate。

### G02-05 设置、账户数据生命周期与通知偏好（identity + security）
- `identity/src/preferences.rs`：
  - 服务端偏好 `ServerPrefs` 字段级补丁 `patch_with`（封闭白名单 `SERVER_KEYS` 10 键、
    值长度/控制字符校验），每键更新产生新 `seq`（探针行 + 显式写 seq，避免并发抢
    `MAX(seq)+1`），`since_with` 增量同步、`head_seq_with` 游标；
  - 本地偏好 `LocalPrefs`（主题/字号/密度/语言/last_tab）**不写库不上云**；
  - 导出/注销后台作业状态机 `queued/running/done/failed/cancelled`（`JobStatus` 封闭枚举，
    坏状态= `Corrupt` 而非折默认），`request_export_with`/`claim_with`/`finish_with`/
    `fail_with`/`cancel_with`/`list_with`；导出链接 `export_link_with`（10 分钟、单次、
    属主校验）+ `redeem_link_with`（条件 UPDATE 标记已用）；
  - 注销 `request_delete_with`：**先 `logout_all_with` 撤全部会话 + `revoke_all_with`
    撤 step-up，再入队 delete 作业**；`cancel_with` 明确拒绝取消注销
    （"deletion cannot be cancelled"，凭证撤销无回滚路径）。
- `security/src/privacy.rs`：通知纯函数 `notification`（`general.dnd=on` 硬关不投递；
  免打扰时段投递但不响；`notify.preview` 单独开关；@我/来电不受普通群通知开关影响），
  以及资料可见性/陌生人消息/已读回执判定（拉黑优先、陌生人有限资料）。
- **关于"注销冷静期"的口径（重要）**：契约 `identity.account.delete` 与 G02-05 集成
  请求明确采用"**凭证立即撤销 + `users.deleted_at` 软删 + 分域异步清理（PURGE_DOMAINS）**"，
  注销**不可取消**（测试 `cancel_refuses_a_delete_because_revocation_is_irreversible` 锁定）。
  因此本轮**不新增**可撤销的冷静期状态机（那会与既有安全决策和 100 个 identity 测试冲突）。
  数据保留窗口由 `users.deleted_at` 软删 + G00/platform worker 分域 purge 承担；若产品
  后续要求"可恢复冷静期"，需先改 `contracts/domains/identity` 与 G00 worker，再在
  `preferences.rs` 增 `cooling` 状态（本轮列为待决策缺口，见第 6 节）。
- 服务端已挂 `/api/preferences`、`/api/preferences/sync`、`/api/account/export*`、
  `/api/account/jobs*`、`/api/account/delete`、`/api/account/step-up`。

### G02-06 手机号验证码、登录方式与协议同意（identity）
- `identity/src/login_challenge.rs`：真实挑战/校验状态机——`issue_with`（E.164 规范化、
  手机号+IP 双桶限速、HMAC-SHA256(pepper) 绑定 phone+purpose+device_id 哈希落库、
  随机码无万能分支、TTL/重发间隔/尝试次数）、`verify_with`（先限速预算再比对、失败计数、
  成功条件 UPDATE 消费、同号同用途其它挑战 `retire_siblings` 一并作废）、`resend_with`
  （重发不重置重试预算）。
- **本轮新增 `identity/src/sms_channel.rs`**：
  - `SmsSender` trait（`send_code(phone_e164, code, purpose)`）+ `SmsSendError`
    （`NotConfigured`/`Provider`/`RateLimited`，稳定 `code()`）；
  - `UnconfiguredSmsSender` 缺省适配器**恒失败**，明确"未接入短信通道：当前构建未配置
    SMS 供应商凭据"，不返回/不打印/不写日志验证码；
  - `issue_and_deliver_with`：生成挑战→投递；**投递失败调用 `login_challenge::burn_with`
    作废该挑战**（新增 pub fn，条件 UPDATE 置 `consumed_at`，幂等），返回
    `SmsIssueError::Delivery`（只含 challenge_id 与来源错误，**不含明文码**）；
  - 3 个单测：缺省 fail-closed 且挑战被作废、假 sender 成功后码可校验、供应商失败作废。
- `identity/src/consent.rs`：协议同意版本化留痕 `record_with`（幂等）、`latest_with`、
  `has_accepted_with`、`version_at_least`（版本升级保留历史并作为门槛）；勾选协议不是
  认证，`consent` 独立于 session，验证成功后由服务端落回执。
- 登录方式清单：桥碎片 `identity.login.methods` → `GET /api/login/methods`；
  服务端路由与"按用户已绑定方式"读取待 G00/platform 挂载（见第 4 节）。
- 现状：`crates/platform/src/auth.rs` 仅密码/TOTP，**未发现 SMS sender 实现**；
  `/api/login/challenge|verify|methods|resend` 路由未注册（G02-06 卡因此不标 ACCEPTED，
  需真实短信供应商 sandbox 证据）。

### G02-07 桌面扫码登录、手机授权与设备信任（identity）
- `identity/src/qr_login.rs`：二维码挑战状态机 `create_with` / `scan_with` /
  `approve_with` / `reject_with` / `bind_with`（授权后绑定桌面设备信任，verifier 长度
  43–128、device_id/platform/label/ip_hint）/ `poll_with` / `exchange_with`（verifier
  换会话）/ `refresh_with`；过期、幂等、扫码/授权/拒绝/绑定各态条件更新，未授权不等于会话。
- 服务端 `crates/platform/src/qr_login.rs` 已挂 `/api/qr/tickets`（create）、
  `/api/qr/tickets/{id}`（GET 状态）、`/scan`、`/approve`、`/reject`、`/exchange`；
  **`/bind`、`/refresh` 未注册**，且路径前缀是 `/api/qr/tickets` 而非契约 yaml 的
  `/api/qr/login`（漂移见第 4 节）。
- 桥碎片：`identity.qr_login.scan/approve/reject/bind/poll/exchange/refresh`；
  `identity.qr_login.create/cancel/switch_account` 已被旧 `dispatch.inc` qr_router 占用，
  本碎片**不重复定义**（R1 可选择把旧臂改指向 `act_g02_*`）。

### G02-09 账户治理与管理端点（identity + relations，与 G14 协作）
- `identity/src/governance/user.rs`：封禁/冻结/解冻 `suspend/unsuspend`（条件更新、
  并发结算返回是否真改到）、审计视图 `view.rs`、`device.rs` 撤设备；
  `relations/src/governance.rs`：群治理 `govern`（禁言/踢人/解散等 `GroupAction`）+
  `group_view_with` 元数据视图。
- 服务端已挂 `/api/admin/identity/users/{id}`、`.../suspend`、`.../unsuspend`、
  `/api/admin/identity/devices/{id}/revoke`、`/api/admin/identity/groups/{id}/govern`
  （`crates/platform/src/identity_admin.rs`、`governance.rs`、`groups_admin.rs`）。
- **边界**：治理模型归 G02 域 crate，管理端 HTTP 由 G00/platform 挂载、G14 经
  `HttpPort` 消费，**不复制 G14 模型**；桌面 core_dispatch 命名空间只有
  `identity.*`/`device.*`/`security.*`，故桥碎片**不新增 `admin.*` 桌面动作**。

## 2. 明确的 adapter / NOT_IMPLEMENTED / 未做

| 能力 | 位置 | 状态 |
| --- | --- | --- |
| 短信供应商发送 | `identity::sms_channel::UnconfiguredSmsSender` | 端口+fail-closed 缺省适配器已写；真实供应商由 G00/platform 注入，未接入时 `not_implemented`，不回显假码 |
| 短信投递失败作废挑战 | `identity::login_challenge::burn_with` + `issue_and_deliver_with` | 已实现（条件 UPDATE 置 consumed_at，幂等） |
| 桌面隐私策略本地评估 | 桥 `security.privacy.evaluate` | `BridgeError::NotImpl`（桥 HTTP-only 未链接 features crate，服务端无 /api/privacy/evaluate）；规则在 `wxlike-security::privacy` |
| 多设备密钥包分发 | `security::device_keys` + 桥 `security.keys.*` | 服务端 publish/claim/rotate/list 域逻辑真实；`/api/keys/rotate` HTTP 待 G00 注册；对端信封实时投递属 G03/G10 |
| 本地 SecretStore | `security::secrets::SecretStore` | WXSV1 口令/恢复码/OS 包裹 + 原子落盘 + 旧裸密钥迁移已实现；桌面 keyring/AEAD 宿主接线属 R1/壳 |
| 扫码 bind/refresh HTTP | `identity::qr_login` 域函数 | 域状态机已实现；platform 路由 `/api/qr/tickets/{id}/bind|refresh` 待 G00 |
| 注销可恢复冷静期 | `identity::preferences` | **产品口径为不可撤销 + 软删 + 异步 purge**，未做可取消 cooling 状态；若改产品决策需先改契约/G00 |
| 桥碎片注册 | `ui/src-tauri/src/core_bridge/domains/identity.inc` | 文件已建并通过桩编译，**尚未 include/路由/IMPLEMENTED**（R1） |
| 桌面 UI 挂载 | `apps/desktop-web/**` | 属其他代理，本轮未碰 |

## 3. 桥碎片 `domains/identity.inc` 说明

- 签名与 `dispatch.inc` 现有 `act_*` 完全一致：
  `fn act_g02_xxx<R: tauri::Runtime>(app, state, core, req) -> Result<Value, BridgeError>`。
- 已登录动作走 `authed_json`（会话闸门 + Bearer + `Idempotency-Key`）；登录前公开动作走
  新增的 `g02_public_json`（复用 `support_http::call_platform` + `status_error`，不过
  `require_session`），用于 login/refresh/challenge/verify/qr 公开族/login.methods。
- 路径 id 经 `param_path_id` 校验；可选布尔/整数经 `g02_opt_bool/g02_opt_i64`；query 值
  经 `g02_encode` 百分号编码（verifier 含 `+ / =` 不裸拼）。
- 总路由 `g02_identity_router` 覆盖 32 个 action_id；未登记 id 回 `NotImpl` 并提示 R1 注册。
- **不重复定义**旧 dispatch 已占臂：`identity.session.projection/login/register/logout/restore`、
  `identity.qr_login.create/cancel/switch_account`、`security.lock/unlock`。

### 3.1 32 个 action_id 与 params/data 形状（供 R1 登记 IMPLEMENTED）

| action_id | 方法/路径（契约目标） | 必填 params | 成功 data（服务端） |
| --- | --- | --- | --- |
| `identity.login` | POST `/api/login` | device_id, platform | 会话令牌/设备/用户投影 |
| `identity.logout` | POST `/api/sessions/{sid}/revoke` | sid | `{revoked:true}` |
| `identity.refresh` | POST `/api/sessions/refresh` | refresh_token | 新 access/refresh |
| `identity.session.list` | GET `/api/sessions` | —（include_expired?） | `{sessions:[...]}` |
| `identity.session.revoke` | POST `/api/sessions/{sid}/revoke` | sid, step_up_purpose | `{revoked:true}` |
| `identity.device.list` | GET `/api/devices` | —（include_revoked?） | `{devices:[...]}` |
| `identity.device.revoke` | POST `/api/devices/{device_id}/revoke` | device_id, step_up_purpose | `{revoked:true}` |
| `identity.login.challenge` | POST `/api/login/challenge` | phone, purpose | `{challenge_id,expires_at,resend_after}`（**不含 code**） |
| `identity.login.verify` | POST `/api/login/verify` | challenge_id, code | 会话令牌 + consent 回执 |
| `identity.login.methods` | GET `/api/login/methods` | — | `{methods:[...]}` |
| `identity.qr_login.scan` | POST `/api/qr/login/scan` | secret | 挑战状态 |
| `identity.qr_login.approve` | POST `/api/qr/login/{challenge_id}/approve` | challenge_id | 授权状态 |
| `identity.qr_login.reject` | POST `/api/qr/login/{challenge_id}/reject` | challenge_id | 拒绝状态 |
| `identity.qr_login.bind` | POST `/api/qr/login/{challenge_id}/bind` | challenge_id, verifier, device_id, platform | 设备信任绑定结果 |
| `identity.qr_login.poll` | GET `/api/qr/login/{challenge_id}?verifier=` | challenge_id, verifier | 扫码/授权/过期状态 |
| `identity.qr_login.exchange` | POST `/api/qr/login/{challenge_id}/exchange` | challenge_id, verifier | 会话令牌 |
| `identity.qr_login.refresh` | POST `/api/qr/login/{challenge_id}/refresh` | challenge_id, verifier | 新挑战/verifier |
| `identity.preferences.patch` | PATCH `/api/preferences` | values(object) | 合并后偏好 + seq |
| `identity.export.request` | POST `/api/account/export` | step_up_purpose | 作业 `{id,status}` |
| `identity.export.status` | GET `/api/account/export/{job_id}` | job_id | 作业状态/产物 |
| `identity.account.jobs` | GET `/api/account/jobs` | — | `{jobs:[...]}` |
| `identity.account.job.cancel` | POST `/api/account/jobs/{job_id}/cancel` | job_id | 取消后作业 |
| `identity.account.delete` | POST `/api/account/delete` | step_up_purpose | 注销作业 `{id,status}` |
| `security.keys.publish` | POST `/api/keys` | device_id, bundle(object) | 发布结果/epoch |
| `security.keys.claim` | GET `/api/keys/{user_id}?device_id=` | user_id, device_id | 预密钥包列表 |
| `security.keys.rotate` | POST `/api/keys/rotate` | device_id, bundle, reason | 新 epoch |
| `security.keys.list` | GET `/api/keys` | — | 本设备密钥列表 |
| `security.device.verify` | POST `/api/devices/{peer_device}/verify` | peer_user, peer_device, safety_number | 验证结果 |
| `security.privacy.evaluate` | （本地 NOT_IMPLEMENTED） | viewer, prefs | 当前不返回（待通道） |
| `device.list` | GET `/api/devices`（别名） | — | 同 identity.device.list |
| `device.revoke` | POST `/api/devices/{device_id}/revoke`（别名） | device_id, step_up_purpose | 同 identity.device.revoke |
| `device.verify` | POST `/api/devices/{peer_device}/verify`（别名） | peer_user, peer_device, safety_number | 同 security.device.verify |

> 注：`identity.qr_login.create` 已由旧 qr_router 提供（POST `/api/qr/tickets`），
> R1 若统一到本碎片，可把旧臂目标改为 `act_g02_identity_qr_*` 中对应 create 处理器
> （本轮未新增 create 处理器，避免重复臂）。

## 4. 待注册清单（交给 R1 / W1 / G00）

### 4.1 R1：dispatch 路由臂 + IMPLEMENTED_ACTIONS（`dispatch.inc`/`support_state.inc` 由 R1 改）
1. `ui/src-tauri/src/core_bridge.rs` 在 `dispatch.inc` 与 support 辅助之后
   `include!("core_bridge/domains/identity.inc");`（与 calls/commerce/mini 碎片并列）。
2. `route_for` 增加前缀：
   - `("device", _) => g02_identity_router::<R>,`（当前无 `device` 头）；
   - `identity` 头当前整体指向 `session_router`（含旧 session.* 与 security.lock/unlock）。
     建议 R1 加一个 `identity_router` 分发：旧 id（session.projection/login/register/
     logout/restore、qr_login.create/cancel/switch_account）→ 现有 `session_router`/
     `qr_router`；本表新 id → `g02_identity_router`。
   - `security` 头当前指向 `session_router`（lock/unlock）；建议分流：
     `security.lock/unlock` 保留旧臂，`security.keys.*`/`security.device.verify`/
     `security.privacy.evaluate` → `g02_identity_router`。
3. 把第 3.1 节 32 个 action_id 登记进 `IMPLEMENTED_ACTIONS` 与 `tests/catalog_drift.rs`
   覆盖目录，补 params/data 形状（catalog_drift 校验"每条臂可达且在册"）。
4. 锁策略：`identity.login`、`identity.refresh`、`identity.login.challenge/verify/methods`、
   `identity.qr_login.scan/poll/exchange/refresh` 为登录前公开动作；其余
   identity.*/device.*/security.* 为敏感写，默认 `LockPolicy::Locked`。具体放行由
   lock-policy 所有者（非 G02）在 `contracts/lock-policy*` 调整，G02 不改该文件。
5. 桥碎片当前**未被编译进 wxlike-ui**；R1 include 后需在 `ui/src-tauri` 再跑一次
   `cargo check -p wxlike-ui`（本轮仅用 /tmp 桩验证碎片自身类型，见第 5 节）。

### 4.2 W1：shell ACTIONS 登记与桌面 UI（其他代理）
- `shell/core-contract.ts` 需把第 3.1 节 action_id 加入 `ACTIONS` 及 params/data 类型；
- 桌面登录/扫码/设备管理/密钥与隐私/账户生命周期页面由 UI 代理挂载，经 `useCoreAction()`
  调用，不直接 fetch/raw IPC；`security.privacy.evaluate` 在通道就绪前 UI 应展示桥返回原因。

### 4.3 G00：服务端路由挂载 / 对齐 / 供应商
桥碎片代理的契约目标路由与 `crates/platform` 现状（本轮只读盘点）：

| 契约目标 | platform 现状 | G00 动作 |
| --- | --- | --- |
| `POST /api/login` | 已挂（`users.rs`，密码/TOTP） | 保持；接入短信登录后扩展 |
| `POST /api/sessions/refresh`、`/api/sessions/{sid}/revoke`、`GET /api/sessions`、`/api/sessions/step-up`、`/api/sessions/revoke-others` | 已挂（`sessions.rs`） | 保持 |
| `GET/POST /api/devices`、`POST /api/devices/{device_id}/revoke` | 已挂（`devices.rs`） | 保持 |
| `POST /api/keys`、`GET /api/keys`、`GET /api/keys/{user_id}` | 已挂（`keys.rs`） | 保持 |
| `POST /api/keys/rotate` | **域函数 `device_keys::rotate` 已实现，路由未注册** | 在 `keys.rs` 注册并接 step-up/鉴权 |
| `POST /api/devices/{peer_device}/verify` | 实际为 `POST /api/secret/{peer}/verify`（`secret.rs`） | 统一路径或在桥改指真实路径；对齐请求体 |
| `GET/PATCH /api/preferences`、`/api/preferences/sync` | 已挂（`account.rs`） | 保持 |
| `/api/account/export*`、`/api/account/jobs*`、`/api/account/delete`、`/api/account/step-up` | 已挂（`account.rs`，含 download/link/cancel） | 保持；起 worker 推进作业（G02-05 root_registration） |
| `POST /api/login/challenge`、`/api/login/verify`、`/api/login/resend`、`GET /api/login/methods` | **未注册**（`auth.rs` 仅密码） | 接 `wxlike-identity::login_challenge` + `sms_channel`；注入真实 `SmsSender`；`/methods` 读已绑定方式 |
| `POST /api/qr/login/*`（scan/approve/reject/bind/poll/exchange/refresh） | 前缀为 `/api/qr/tickets/*`，已挂 create/GET/scan/approve/reject/exchange；**bind/refresh 未注册** | 统一 `/api/qr/login` 或桥改指 `/api/qr/tickets`；补 bind/refresh |
| `POST /api/privacy/evaluate` | 无 | 挂载并接 `wxlike-security::privacy`，或由 R1 接本地规则通道 |
| `/api/admin/identity/*`（suspend/unsuspend/devices revoke/groups govern/users 视图） | 已挂（`identity_admin.rs`/`governance.rs`/`groups_admin.rs`） | 与 G14 HttpPort 联调；users 表迁移编号按 G02-09 yaml 由 G00 串行合入 |
| 短信供应商 | 无 `SmsSender` 实现 | 注入真实适配器（凭据/日志脱敏评审），缺省保持 `UnconfiguredSmsSender` fail-closed |
| 多设备 E2EE 信封实时投递 | `EncryptedEnvelope` 算法就绪 | G03/G10 密钥分发/消息通道；未就绪前不宣称端到端加密已开启 |

### 4.4 workspace member
- `wxlike-identity` / `wxlike-relations` / `wxlike-security` / `wxlike-core` 均已在根
  `Cargo.toml` workspace 登记，`cargo check -p` 可用（本轮已验证）。无需新增 member。

## 5. 自检真实结果（仅 `cargo check`，未跑 `cargo test` / 未跑全仓 `--all-targets`）

- 基线（改动前）：`cargo check -p wxlike-identity -p wxlike-relations -p wxlike-security -p wxlike-core`
  → **exit 0**（仅根 workspace 既有 `x25519-dalek` unused 警告，非本轮引入）。
- 新增 `sms_channel.rs` 并登记模块后：`cargo check -p wxlike-identity` → **exit 0**
  （首次有 1 个 `unused import: Result` 警告，已移除；复跑干净，仅剩根 workspace 警告）。
- 桥碎片 `domains/identity.inc`：在 `/tmp/g02stub` 最小桩工程（模拟
  `AppState/CoreState/CoreRequest/BridgeError/authed_json/call_platform/status_error/
  param_*/missing_param` 与 `tauri::Runtime/AppHandle`、serde_json）`cargo check --offline`
  → **exit 0**（仅桩内 dead-code 警告，因 main 未调用路由器）。R1 正式 include 后需在
  `wxlike-ui` crate 再编一次。
- 未执行 `cargo test`（按任务约定）；`sms_channel.rs` 内写了 3 个 `#[cfg(test)]` 单测，
  待统一测试窗口运行。

## 6. 还剩的具体代码 / 集成缺口

1. **R1**：include 碎片、`route_for`/session_router/security 分流、IMPLEMENTED_ACTIONS +
   catalog_drift、锁策略放行；include 后 `cargo check -p wxlike-ui`。
2. **G00/platform**：注册 `/api/login/challenge|verify|methods|resend` 并注入真实
   `SmsSender`（替换 `UnconfiguredSmsSender`）；注册 `/api/keys/rotate`；对齐
   `/api/devices/{id}/verify` 与 `/api/secret/{peer}/verify`；补齐 qr `bind/refresh` 并统一
   `/api/qr/login` vs `/api/qr/tickets` 前缀；挂载 `/api/privacy/evaluate`；起 account 作业
   worker；users 表 `deleted_at` 迁移编号与 G02-09 admin 路由联调 G14。
3. **G03/G10**：多设备 E2EE 信封的实时密钥分发/成员认证通道，替换"仅服务端密钥包"的
   现状；未就绪前 UI 不得展示"端到端加密已开启"。
4. **R1/桌面壳**：SecretStore 的桌面 keyring/AEAD 宿主接线（与 `wxlike-security::secrets`
   的 WXSV1 口径一致，明文不落盘）；`security.lock/unlock` 旧臂与新 keys 臂的路由合并。
5. **产品决策**：注销是否需要"可恢复冷静期"。当前为不可撤销 + 软删 + 异步 purge（契约/
   测试锁定）；若要冷静期，需先改 identity 契约与 G00 worker，再在 `preferences.rs` 增加
   `cooling` 状态与取消/到期推进，不能在桥侧伪造。
6. **W1/UI 代理**：shell ACTIONS 登记与登录/扫码/设备/密钥/隐私/账户页面挂载（本轮未碰）。
7. 本轮按要求未跑 `cargo test`；identity/relations/security 既有 175 个 `#[test]` 与新增
   3 个短信单测待统一测试窗口运行确认。

---

## 7. 第二轮冻结契约（2026-12-06，手机端 / 桌面桥下一轮对齐的唯一来源）

> 本节冻结 server 身份面**本轮真实落地**的 POST 契约。与前文（第 1、4 节）的历史盘点
> 冲突时，**以本节为准**：本轮已在 `server/src/identity_mount.rs` 注册
> `POST /api/qr/login/{challenge_id}/exchange` 与 `POST /api/auth/refresh`，并把
> `POST /api/login/verify`（含 `/api/v1/identity/login/verify` 双注册）改为平台
> session pair 签发。`apps/**`、`crates/ffi/**`、`ui/**` 本轮未改。
>
> 通用约定：
> * 基址与既有 server 一致；请求/响应均为 `application/json`；时间字段一律 **epoch 毫秒**。
> * 错误响应统一形状 `{"error":"<稳定分类码>"}`，不回显内部细节；HTTP 状态码见各表。
> * **QR 路由鉴权逐条**（详见下方「QR 登录路由鉴权总表」）：建票 `/api/qr/login`、
>   `scan`、`bind`、`refresh`、`poll`、`exchange` 为公开面，但分别凭一次性 `secret`
>   （scan/bind）或 PKCE `verifier`（refresh/poll/exchange）证明持有票据；
>   `/api/qr/login/{id}/approve` 与 `/reject` **必须带手机账号 Bearer**（未登录 401
>   `UNAUTHORIZED`）。auth refresh、login challenge/verify/resend 亦公开；其余 identity
>   端点仍需平台 Bearer。
> * 成功体里的 `access_token` 是平台 `sessions` 表 bearer（与 `/api/login` 同一鉴权中间件）；
>   `refresh_token` 是 `identity_refresh` 链令牌，**与 access 不同值**，库内只存 SHA-256 摘要。

**QR 登录路由鉴权总表（第四轮修正，代码与本表一致）**

| 方法 + 路径 | 鉴权 | 能力凭据 | 说明 |
| --- | --- | --- | --- |
| `POST /api/qr/login` | 公开 | 无（共享库限流） | 建票，返回 `qr_id` + 一次性 `secret`。 |
| `POST /api/qr/login/{id}/bind`（含短路径 `POST /api/qr/login/bind`，`challenge_id` 在 body） | **公开** | 一次性 `secret` + PKCE `verifier` | 发起端桌面未登录；secret 必须匹配、未过期、未消费；同 verifier 重复 bind 幂等，异 verifier 409。 |
| `POST /api/qr/login/scan` | 公开 | 一次性 `secret` | 手机扫码预览（`pending → scanned`）。 |
| `POST /api/qr/login/{id}/approve` | **需 Bearer（手机登录账号）** | 会话 + `scanned_by` 匹配 | 已登录手机明确批准；未带/无效 Bearer → 401 `UNAUTHORIZED`。 |
| `POST /api/qr/login/{id}/reject` | **需 Bearer（手机登录账号）** | 同上 | 已登录手机拒绝；未登录 → 401 `UNAUTHORIZED`。 |
| `GET /api/qr/login/{id}?verifier=` | 公开 | PKCE `verifier` | 桌面轮询状态。 |
| `POST /api/qr/login/{id}/refresh` | 公开 | PKCE `verifier` | 换发新票（旧票作废）。 |
| `POST /api/qr/login/{id}/exchange` | 公开 | PKCE `verifier` | 一次性兑换平台 session pair。 |

> 公开 ≠ 无凭据：`bind`/`scan` 凭建票返回的一次性 `secret`（库内只存 SHA-256 摘要），
> `poll`/`refresh`/`exchange` 凭桌面本地生成、仅存 `sha256(verifier)` 的 PKCE 秘密；
> 拍到二维码的第三方拿不到 verifier。`approve`/`reject` 是**已登录手机**的确认动作，
> 必须 Bearer，不能像发起端那样公开。

### 7.1 `POST /api/qr/login/{challenge_id}/exchange`（公开，桌面端一次性兑换）

桌面端在二维码流程完成手机批准（`/api/qr/login/{id}/approve`）后，凭 PKCE verifier 兑换
平台会话。**绝不能把 identity 域的 `SessionGrant` 直接当平台 token 返回**；本端点先原子
消费 `identity_qr` 票据，再经平台门面 `AccountSessions::issue_session_pair` 签发真实平台
session pair。

**请求体**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `verifier` | string | 是 | 桌面在 `/api/qr/login/{id}/bind` 时生成的 PKCE verifier（43–128 字符，`[A-Za-z0-9\-._~]`）；服务端以 `sha256(verifier)` 与 `identity_qr.pkce_hash` 定长比对。 |
| `device_id` | string | 否 | 桌面设备标识（8–64 字符 `[A-Za-z0-9\-_]`）；缺省回退 bind 时落库的 `identity_qr.device_id`。用于登记 `identity_device` 与平台会话设备明细。 |
| `platform` | string | 否 | 封闭集合 `ios`/`android`/`desktop`/`web`；非法值忽略并回退 bind 时的平台。 |
| `user_agent` | string | 否 | 客户端 UA / 设备名（也接受别名 `device_name`）；合法时写入 `identity_device.label`，并作为平台 `sessions.device_name`。 |

> 设备字段全部可选；**缺失不编造**：`identity_device` 仅在有合法 `device_id` 时登记，
> 平台 `sessions` 行的设备字段在缺失时由门面如实写 `"unknown"`。

**成功响应 `200 OK`**

```json
{
  "access_token": "<平台 bearer，sessions 表>",
  "refresh_token": "<独立刷新令牌，identity_refresh 链>",
  "expires_at": 1733400000000,
  "audience": "user",
  "user_id": "<批准这次登录的手机账号 scanned_by>",
  "sid": "<平台会话 sid，刷新链按此归组>"
}
```

`expires_at` 为 access token 到期 epoch 毫秒，TTL 取 server 平台配置 `session_ttl_ms`
（默认 30 天）；refresh token 自身寿命沿用 `identity_refresh` 链（首枚签发时的
`expires_at`，默认 30 天，轮换不延长链的原始到期点）。

**错误码与状态码（全部）**

| HTTP | `error` | 触发条件 |
| --- | --- | --- |
| 400 | `BAD_INPUT` | 请求体不是合法 JSON；缺少/为空 `verifier`；或 `device_id` 不符合 identity_device 规则（8–64 字符 `[A-Za-z0-9\-_]`）。 |
| 401 | `QR_VERIFIER_INVALID` | verifier 形状非法，或与 `pkce_hash` 不匹配（含未绑定 PKCE 的票据）。 |
| 404 | `QR_NOT_FOUND` | `challenge_id` 在 `identity_qr` 不存在。 |
| 409 | `QR_ALREADY_CONSUMED` | 票据已被兑换（`consumed_at IS NOT NULL` 或 `state='consumed'`）；并发重复兑换的输家也归此码。 |
| 409 | `QR_NOT_CONFIRMED` | 票据存在但尚未被手机明确批准：`pending` / `scanned` / `rejected`，或批准行缺少 `scanned_by`。 |
| 409 | `QR_DEVICE_CONFLICT` | 兑换携带/绑定的 `device_id` 已被**其它账号**登记（`identity_device` 归属不可变）；不抢归属，需换设备标识或先在原账号撤销。 |
| 410 | `QR_EXPIRED` | 票据 `expires_at <= now`（活动态票会被惰性置为 `expired`）。 |
| 500 | `SESSION_ISSUANCE_FAILED` | 票据已消费但平台会话签发失败（库/治理闸门/账号状态异常）；**票据不退回**，需重新走扫码。 |
| 500 | `INTERNAL` | 存储/数据完整性错误（如行结构损坏）。 |

**一次性与并发语义（落 SQL，不靠内存）**

1. 先按 `id` 读行并分类：不存在 → 404；已消费 → 409；过期 → 410；非 `approved` → 409；
   verifier 不符 → 401。
2. 原子抢占（数据库条件更新）：

   ```sql
   UPDATE identity_qr
      SET state = 'consumed', consumed_at = :now
    WHERE id = :id
      AND state = 'approved'
      AND consumed_at IS NULL;
   ```

   影响行数必须为 1；为 0 时重查该行并按「已消费 / 过期 / 未批准」分类返回，两台桌面
   并发兑换只有一个赢家。
3. 抢占成功后解析设备（请求体覆盖优先，缺失回退 bind 绑定），在同一阻塞闭包内复用
   `qr_login::adopt_device_with` 登记 `identity_device`（无设备行则以批准者名义注册；
   已属于他人 → `QR_DEVICE_CONFLICT`）。
4. 消费与设备登记落库后才调用平台门面 `issue_session_pair_with_device` 签发 session pair
   （设备明细写平台 `sessions` 行）；签发失败不回滚消费与设备登记。

### 7.2 `POST /api/auth/refresh`（公开，刷新令牌旋转）

用 refresh token 换一对新的 access + refresh。旧 refresh **立即失效**，新 refresh 与旧值
不同；该端点同时替换 verify 里「refresh_token 复用同一 access token」的临时做法。

**请求体**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `refresh_token` | string | 是 | 登录/兑换时下发的 refresh token 明文（库内只存摘要）。 |

**成功响应 `200 OK`**

```json
{
  "access_token": "<新平台 bearer>",
  "refresh_token": "<新刷新令牌，旧令牌已失效>",
  "expires_at": 1733400000000,
  "audience": "user",
  "user_id": "<链上用户>",
  "sid": "<沿用链上 sid，同一台设备>"
}
```

**错误码与状态码（全部）**

| HTTP | `error` | 触发条件 |
| --- | --- | --- |
| 400 | `BAD_INPUT` | 请求体不是合法 JSON。 |
| 401 | `REFRESH_INVALID` | 缺少/为空 `refresh_token`；令牌不存在、已过期、已消费（`used_at`）、已撤销（`revoked_at`）、重放检测命中、链上会话已删除/临时认证，或 **audience 非 `user`**（见 7.4）。 |
| 500 | `REFRESH_FAILED` | 旋转过程中存储/内部错误（非凭据问题）。 |

**一次性消费与并发语义（落 SQL）**

* 旋转在 `identity_refresh` 上做条件更新抢占旧令牌：

  ```sql
  UPDATE identity_refresh SET used_at = :now
   WHERE token_hash = :old_hash AND used_at IS NULL;
  ```

  影响行数为 1 才继续插入下一代 `generation+1` 的新行；为 0 说明并发请求已抢先使用，
  本次按重放处理并在事务内 `revoke_sid` 作废整条链（含合法客户端手里的新令牌），
  调用方统一收到 401 `REFRESH_INVALID`。
* 过期 / 已撤销 / 会话消失 / 临时认证同样在事务内作废该 sid 链后返回 401。
* 旋转成功后平台侧签发新的 access 会话（沿用链上 `sid`，并删除同 sid 的其它旧会话行），
  再返回新 pair；旧 refresh 即使被重放也无法再次换发。
* 平台 crate 既有的 `POST /api/sessions/refresh`（`crates/platform/src/sessions.rs`）
  保留不变，二者共用同一 `Platform::rotate_refresh` 链；`/api/auth/refresh` 是 server
  挂载给手机端/桌面桥的稳定别名，响应体按本节形状组装。

### 7.3 `POST /api/login/verify` 与 `POST /api/v1/identity/login/verify`（公开，短信验证码校验）

路径双注册、同一 handler；请求体不变：`{ "challenge_id": "...", "code": "..." }`。
校验通过后改为经平台门面签发 session pair（不再复用同一 token）。

**成功响应 `200 OK`**

```json
{
  "sid": "<平台会话 sid>",
  "access_token": "<平台 bearer>",
  "refresh_token": "<独立刷新令牌，与 access 不同值>",
  "expires_at": 1733400000000,
  "audience": "user",
  "user_id": "<手机号 E.164>",
  "token": "<= access_token，兼容桌面桥旧字段>",
  "expires_in": 2592000
}
```

* `access_token` 与 `refresh_token` 由两条独立随机链生成，服务端在返回前校验二者不同值，
  相同则 500 `SESSION_ISSUANCE_FAILED`（绝不把同一字符串当两枚令牌下发）。
* 错误码沿用既有身份域映射：400 `BAD_INPUT`、401 `LOGIN_CHALLENGE_INVALID`、
  429 `RATE_LIMITED`、501 `SMS_CHANNEL_NOT_CONFIGURED`（默认构建未接短信供应商，
  挑战/校验/重发均 fail-closed，不回显验证码）、500 `SESSION_ISSUANCE_FAILED`。

### 7.4 audience 隔离（`user` vs `admin` 不互通）

* 平台会话面（`sessions` 表 + Bearer 鉴权 + `/api/auth/refresh`）本轮只服务 `user`
  audience；`identity_refresh.audience` 列在签发/旋转时透传并校验。
* `/api/auth/refresh` 旋转前先按 `token_hash` 读链行 audience：**非 `user` 一律 401
  `REFRESH_INVALID`**，admin 刷新链不能在本端点被旋转成 user 平台会话；响应体 `audience`
  回显实际链受众。
* admin 面在本仓库是另一套：`x-admin-token` 静态管理令牌（`PlatformOptions.admin_token`）
  与 identity admin operator 令牌（`session::authenticate(.., Audience::Admin)`，
  `identity_session` 平面），二者与 user 平台会话互不通用。
* 平台门面已做出 **admin audience 签发 + 作用域旋转能力**（见 7.5）：
  `issue_admin_session_pair` 让 access 写 `sessions.audience='admin'`、refresh 写
  `identity_refresh.audience='admin'`；`rotate_session_refresh_scoped(token, "admin")`
  可旋转 admin 链并保持同一 audience/sid。但 **`/api/auth/refresh` 仍只接受 user 链**
  （旧 `rotate_session_refresh` user-only 行为不变）；**adminx HTTP 侧本轮不接线**
  （另一代理负责）：adminx 登录用 `issue_admin_session_pair`，其
  `POST /api/admin/auth/refresh` **将改用 `rotate_session_refresh_scoped(.., "admin")`**
  （本轮只把能力做出来，不新增 admin HTTP 端点）。

### 7.5 平台门面精确签名（`wxlike-platform`，`crates/platform/src/facade/identity.rs`）

```rust
/// 平台会话凭据对（facade 公开类型，serde 序列化）
pub struct SessionPair {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,   // access token 到期 epoch 毫秒
    pub audience: String,  // "user" | "admin"
    pub user_id: String,
    pub sid: String,
}

/// 签发时附带的设备明细（可选）；字段缺失门面如实落 "unknown"，不编造。
pub struct SessionDevice {
    pub device_id: Option<String>,
    pub device_name: Option<String>, // 设备名 / UA / 平台展示名
    pub ip: Option<String>,
}

/// 挂在既有 `AccountSessions` trait 上（`impl AccountSessions for Platform`）
fn issue_session_pair(
    &self,
    user_id: &str,
    audience: &str,
    ttl_ms: u64,
) -> Result<SessionPair>;   // 默认实现 = issue_session_pair_with_device(.., None)

fn issue_session_pair_with_device(
    &self,
    user_id: &str,
    audience: &str,          // "user" | "admin"
    ttl_ms: u64,
    device: Option<&SessionDevice>,
) -> Result<SessionPair>;

/// 显式 admin audience 签发（默认实现 = issue_session_pair_with_device(.., "admin", ..)）。
/// adminx 下一轮需改用本方法；/api/auth/refresh 不旋转 admin 链。
fn issue_admin_session_pair(
    &self,
    user_id: &str,
    ttl_ms: u64,
    device: Option<&SessionDevice>,
) -> Result<SessionPair>;

fn rotate_session_refresh(&self, refresh_token: &str) -> Result<SessionPair>;

/// 作用域旋转（adminx 用）：expected_audience 必须与链行真实 audience 一致，
/// 一致才原子一次性消费；新 pair 保持同一 audience 与同一 sid。
fn rotate_session_refresh_scoped(
    &self,
    refresh_token: &str,
    expected_audience: &str,   // "user" | "admin"
) -> Result<SessionPair>;
```

* `issue_session_pair("user", ttl)`：复用 `Platform::create_session_for_device_audience`
  （含注销/封禁治理闸门，audience 透传写 `sessions.audience`）→ `session_sid` →
  `Platform::issue_refresh_audience`（同一 sid 归组，写 `identity_refresh.audience`），
  返回独立 access/refresh。
* `issue_session_pair_with_device`：额外把 `device_id/device_name/ip` 写平台 `sessions` 行；
  `None` 或空字段归一化为 `"unknown"`。
* `issue_admin_session_pair`：admin 面能力，access/refresh 均标 `admin`；当前**无 HTTP 端点**
  暴露（adminx 由另一代理接线）。
* `rotate_session_refresh`：先做 audience 读校验（仅 user），再复用 `Platform::rotate_refresh`
  （identity 刷新链条件更新 + 重放吊销 + 新 access 会话 + sid 对齐），错误统一为
  `PlatformError::Unauthorized`（server 映射 401 `REFRESH_INVALID`）。
* `rotate_session_refresh_scoped(token, expected)`（第 5 轮新增，adminx 待用）：
  1. 先只读 `identity_refresh` 链行 audience（`refresh::find_with`）：令牌不存在 →
     `PlatformError::Unauthorized`（不消费）；与 `expected_audience` 不一致 →
     `PlatformError::Unauthorized`（**不消费**：user 链不能换 admin、admin 链不能换 user）；
     `expected_audience` 非法 → `PlatformError::BadInput`。
  2. 一致后走 `Platform::rotate_refresh_audience`：复用 identity 旋转链
     （`UPDATE identity_refresh SET used_at=:now WHERE token_hash=:h AND used_at IS NULL`
     条件抢占，影响行数为 1 才插入 `generation+1` 后继，audience/sid 原样复制）；
     新 access 经 `create_session_for_device_audience(.., rotated.audience)` 签发，
     **admin 链出新 admin access、同一 sid**，随后 `update_sid` 与
     `delete_by_sid_except_token` 清掉同 sid 的旧 access 会话。
  3. **重放语义**：旧 refresh 第二次使用或并发抢用失败（条件更新输家）→
     `PlatformError::RefreshReplayed { sid }`（**不是**泛化 `Unauthorized`）；
     同一事务内 `refresh::revoke_sid_with` 置 `identity_refresh.revoked_at`，并由
     `BackendSessionsRepo::revoke_by_sid(user_id, sid)` 执行
     `DELETE FROM sessions WHERE user_id=:uid AND sid=:sid`，refresh 链与 access 会话
     原子整链吊销；admin/user 链 sid 不同，各自吊销、互不牵连。并发两次旋转同一 token
     只有一个成功（`used_at IS NULL` 条件更新保证，不靠进程内状态）。
  4. 旧 `rotate_session_refresh`（user-only）与 `/api/auth/refresh` 行为不变；
     adminx 的 `POST /api/admin/auth/refresh` 应改用本方法并传 `"admin"`。
* 未新增第二套 token 表：refresh 仍落 `identity_refresh`，access 仍落平台 `sessions`；
  audience 参数化只新增 `*_audience` 变体与薄包装，既有 `create_session_for_device` /
  `issue_refresh` 签名与 user 默认行为不变。

### 7.6 本轮明确未做 / 缺口（不假成功）

1. **adminx HTTP 接线未做（签发 + 作用域旋转能力均已就绪）**：`issue_admin_session_pair`
   与 `rotate_session_refresh_scoped(token, "admin")` 已在平台门面实现（见 7.5），但本轮
   不碰 `crates/admin/**`，没有任何 admin HTTP 端点；adminx 代理下一轮需在
   `POST /api/admin/auth/refresh` 改用 `rotate_session_refresh_scoped(.., "admin")`，
   并自行决定 admin 撤销端点。`/api/auth/refresh` 与旧 `rotate_session_refresh` 仍只服务 user。
2. **短信重发冷却仍是单进程内存表**：`resend_cooldown` 为 `Arc<Mutex<HashMap>>`，
   多实例部署时需 G00 落到共享存储；本轮只把 QR 建票限流改为共享库计数（见 7.7）。
3. **两条 QR 流未合并**：PKCE 流（`/api/qr/login/*`）与平台 secret 流
   （`/api/qr/tickets/*`）共用 `identity_qr` 表但凭据模型不同，本轮明确共存（见 7.7），
   不伪造统一凭据；手机端/桌面桥本轮对齐 PKCE 流。
4. **短信供应商仍未接入**：`/api/login/challenge|verify|resend` 在默认构建保持
   501 `SMS_CHANNEL_NOT_CONFIGURED`（fail-closed），verify 端点代码路径已就绪但默认不可达。
5. **本轮新增一张计数表迁移**：`identity_qr_create_counter`（DDL 见 7.7）由
   `wxlike_identity::migrate` 幂等建表，随 `identity_mount::assemble` 启动执行；其余
   `identity_refresh`、平台 `sessions`、`identity_qr`、`identity_device` 字段均已存在，无其它迁移。

### 7.7 建票入口 `POST /api/qr/login` 与两条 QR 流共存（第二轮追加）

**PKCE 流完整链路（手机端 / 桌面桥本轮对齐）**

1. `POST /api/qr/login` 建票（公开，见下）→ 得到 `qr_id` + 一次性扫码 `secret`。
2. 桌面端本地生成 PKCE `verifier`（43–128 字符），调**公开**
   `POST /api/qr/login/{qr_id}/bind`，提交建票返回的 `secret` + `verifier` +
   `device_id/platform/label`（发起端未登录，靠 secret+verifier 证明持有票据）。
3. 手机扫码：`POST /api/qr/login/scan`（secret 即能力凭据，公开）→ `scanned`；
   已登录手机带 Bearer 调 `POST /api/qr/login/{qr_id}/approve` → `approved`
   （`/reject` 同理，均需 Bearer；未登录 401 `UNAUTHORIZED`，非扫码账号 403 `FORBIDDEN`）。
4. 桌面轮询 `GET /api/qr/login/{qr_id}`（带 `verifier`）直到 `approved`。
5. `POST /api/qr/login/{qr_id}/exchange`（带 `verifier`，可选设备字段）一次性兑换平台 pair。

**`POST /api/qr/login` 请求体（可空）**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `device_id` | string | 否 | 桌面设备标识；用于限流键（优先于 IP，归一化为 `device:<id>`）。建票阶段不写设备行，设备在 bind/exchange 落库。 |
| `platform` | string | 否 | `ios`/`android`/`desktop`/`web`（仅作限流键辅助，建票不校验落库）。 |
| `label` | string | 否 | 设备名（可选，建票不写库）。 |

**成功响应 `200 OK`**

```json
{
  "qr_id": "<identity_qr.id>",
  "secret": "<一次性扫码 secret，仅本次返回；库内只存 sha256>",
  "expires_at": 1733400000000,
  "poll_interval_ms": 2000,
  "verifier_required": true,
  "bind_endpoint": "/api/qr/login/<qr_id>/bind"
}
```

* TTL 默认 **120000ms（120s）**，可用环境变量 `WXLIKE_QR_TTL_MS` 覆盖（正数生效，非法/缺省回退 120s）。
* `verifier_required: true` 表示桌面端必须自行生成 PKCE verifier 并在 bind 提交；服务端不在建票时
  代生成 verifier（避免与桌面端本地持有 PKCE 秘密的模型冲突）。

**错误码与状态码**

| HTTP | `error` | 触发条件 |
| --- | --- | --- |
| 400 | `BAD_INPUT` | 请求体非空但不是合法 JSON。 |
| 429 | `QR_RATE_LIMITED` | 同一限流键在当前 60s 对齐桶内计数 `> 10`。响应体含 `retry_after_ms`（距桶过期毫秒）、`limit`、`window_ms`。 |
| 503 | `RATE_LIMIT_UNAVAILABLE` | 共享计数表写/读失败（数据库不可用、存储/锁错误）。**fail-closed**：计数不可用时拒绝建票，不回退进程内内存表、不静默放行。 |
| 500 | `INTERNAL` | 计数通过后建票落库失败（`identity_qr` 写入错误）。 |

**`POST /api/qr/login/{qr_id}/bind`（公开，发起端绑定 PKCE 与设备）**

请求体：

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `secret` | string | 是 | 建票响应里的一次性扫码 secret；服务端与 `identity_qr.secret_hash` 定长比对。 |
| `verifier` | string | 是 | 桌面生成的 PKCE verifier（43–128 字符，`[A-Za-z0-9\-._~]`）；服务端只存 `sha256(verifier)`。 |
| `device_id` | string | 是 | 桌面设备标识（8–64 字符 `[A-Za-z0-9\-_]`）。 |
| `platform` | string | 是 | 封闭集合 `ios`/`android`/`desktop`/`web`。 |
| `label` | string | 否 | 设备名（≤64 字符，经长度/控制符校验）。 |
| `ip_hint` | string | 否 | 发起端 IP 提示（仅落库线索，不参与鉴权）。 |

成功 `200 OK`：

```json
{ "bound": true, "already_bound": false }
```

* 首次绑定 `already_bound=false`；同一 `secret`+`verifier` 重复 bind 幂等返回
  `already_bound=true`（不重复写、不报错）。
* 同一票已被**不同 verifier** 绑定 → 409 `QR_BIND_CONFLICT`，不覆盖既有 `pkce_hash`。

错误码：

| HTTP | `error` | 触发条件 |
| --- | --- | --- |
| 400 | `BAD_INPUT` | 非合法 JSON；缺少/为空 `secret`/`verifier`/`device_id`/`platform`；或 `platform`/`label` 形状非法。 |
| 401 | `QR_SECRET_INVALID` | `secret` 与票据摘要不匹配。 |
| 401 | `QR_VERIFIER_INVALID` | `verifier` 形状非法，或与已绑定 `pkce_hash` 不匹配。 |
| 404 | `QR_NOT_FOUND` | `qr_id` 不存在。 |
| 409 | `QR_ALREADY_CONSUMED` | 票据已被兑换（`consumed_at` 非空或 `state='consumed'`）。 |
| 409 | `QR_BIND_CONFLICT` | 票据已被不同 verifier 绑定，或当前状态不可首次绑定（非 `pending`）。 |
| 410 | `QR_EXPIRED` | 票据 `expires_at <= now`（活动态票惰性置 `expired`）。 |
| 500 | `INTERNAL` | 存储/数据完整性错误。 |

> `approve`/`reject` **不在公开面**：它们是已登录手机的确认动作，走平台 Bearer
> （`actor_of`），未带/无效 Bearer 统一 401 `UNAUTHORIZED`；`scanned_by` 必须与
> Bearer 账号一致，否则 403 `FORBIDDEN`（域内 `decide_with`）。

**共享存储限流（第三轮改为多实例安全，替换旧进程内滑动窗口）**

限流计数落在平台同一个 SQLite 库的 `identity_qr_create_counter` 表，由
`wxlike_identity::migrate` 幂等建表（`identity_mount::assemble` 启动时执行）：

```sql
CREATE TABLE IF NOT EXISTS identity_qr_create_counter (
    key          TEXT NOT NULL,
    bucket_start INTEGER NOT NULL,
    count        INTEGER NOT NULL DEFAULT 0,
    expires_at   INTEGER NOT NULL,
    PRIMARY KEY (key, bucket_start)
);
CREATE INDEX IF NOT EXISTS idx_identity_qr_counter_expiry
    ON identity_qr_create_counter(expires_at);
```

* **键归一化**：请求体 `device_id` 非空 → `device:<device_id>`；否则 `ip:<客户端 IP>`
  （`ConnectInfo<SocketAddr>` 取 `peer.ip()`）。前缀区分维度，避免 device_id 与 IP 字面值撞桶。
* **固定窗口对齐**：`bucket_start = now - now.rem_euclid(60000)`，`expires_at = bucket_start + 60000`；
  窗口边界计数清零重开（非滑动窗口）。
* **原子计数（单语句 UPSERT + RETURNING，跨进程由 SQLite 写锁串行化，不靠进程内状态）**：

```sql
INSERT INTO identity_qr_create_counter(key, bucket_start, count, expires_at)
VALUES(?1, ?2, 1, ?3)
ON CONFLICT(key, bucket_start) DO UPDATE
  SET count = count + 1, expires_at = excluded.expires_at
RETURNING count;
```

  返回 `count > 10` 即 429；两个 server 进程同库并发建票时，第 11 次必被拒（计数在数据库层递增，
  定向测试 `concurrent_eleventh_rejected_at_database` 用两个连接模拟双进程验证）。
* **429 响应体（HTTP 429）**：

```json
{ "error": "QR_RATE_LIMITED", "retry_after_ms": 42000, "limit": 10, "window_ms": 60000 }
```

  `retry_after_ms = expires_at - now`（下限 0），客户端应按此退避到当前桶结束。
* **清理策略（两条路径，均限量）**：
  1. 建票路径在同一阻塞连接段顺带执行 `DELETE ... WHERE (key,bucket_start) IN
     (SELECT key,bucket_start FROM identity_qr_create_counter WHERE expires_at <= now LIMIT 100)`；
  2. 后台 worker `spawn_qr_counter_sweeper` 每 **45s** 一轮，同样限量删过期桶（≤100 行）；
     多实例各自运行也安全（DELETE 按 `expires_at` 条件幂等，不依赖单进程）。
* **失败封闭**：计数 UPSERT/SELECT 任一失败 → 503 `RATE_LIMIT_UNAVAILABLE`，本次不建票；
  不允许内存表兜底。计数通过后 `identity_qr` 建票失败仍走 500 `INTERNAL`。

**两条 QR 流差异（共用 `identity_qr` 表与一次性消费语义，不合并凭据）**

| 维度 | PKCE 流（`/api/qr/login/*`，server `identity_mount.rs`） | secret 流（`/api/qr/tickets/*`，platform `qr_login.rs`） |
| --- | --- | --- |
| 建票 | `POST /api/qr/login`（公开，共享库固定窗口 10/60s，见上） | 平台已认证创建者 `POST /api/qr/tickets`（`qr_ticket_creator` 侧表记录 creator/verifier） |
| 桌面凭据 | 建票返回一次性 `secret`（手机 scan 用）；桌面生成 PKCE `verifier`，公开 bind 同时出示 `secret`+`verifier`（只存 `sha256(verifier)`）；poll/refresh/exchange 出示 verifier | 建票返回一次性 `secret`，scan/exchange 出示 secret（`identity_qr.secret_hash`） |
| 手机扫码 | `scan` 用 secret；批准走 `approve`（scanned_by 为手机账号） | 平台域 scan/approve/exchange，同一 `identity_qr` 行状态机 |
| 兑换签发 | server 原子消费后经 `AccountSessions::issue_session_pair_with_device` 发**平台 session pair**（access+refresh） | 平台域 `consume` 后走平台会话签发（既有 `/api/qr/tickets/{id}/exchange`） |
| 适用端 | 桌面桥 / 手机端扫码登录（本轮契约冻结对象） | 平台既有 Web/桌面扫码面（G00 域，另一代理维护） |
| 设备登记 | exchange 时 `adopt_device_with` 落 `identity_device` + 平台 `sessions` 设备明细 | 平台域既有设备处理 |

> 两条流都对 `identity_qr` 做条件 UPDATE 一次性消费（`consumed_at IS NULL` / `state='approved'`），
> 但**凭据模型不同（PKCE verifier vs 一次性 secret），不互相接受**；不要为了"统一"伪造凭据或
> 让一个端点同时接受两种秘密。

### 7.8 自检真实结果

**第五轮（2026-12-07，云主机 Linux，admin audience 作用域刷新旋转）**

* `cargo check -p wxlike-platform` → **exit 0**
* `cargo check -p wxlike-identity` → **exit 0**
* `cargo check -p wxlike-server` → **exit 0**
* `cargo test -p wxlike-platform -j 1 --test g02_sessions` → **exit 0**（**14 passed**，
  含新增 4 个：`admin_refresh_rotation_keeps_audience_and_sid`、
  `replay_revokes_whole_sid_chain_and_admin_user_are_isolated`、
  `audience_mismatch_does_not_consume_and_user_cannot_become_admin`、
  `concurrent_rotations_of_one_refresh_only_one_succeeds`）。
* `cargo test -p wxlike-platform -j 1 --lib error` → **exit 0**（9 passed，含新变体
  `RefreshReplayed` 的状态码/领域码映射回归）。
* 改动文件：`crates/platform/src/error.rs`（新增 `PlatformError::RefreshReplayed{sid}`
  及 status/DomainError/单测全匹配）、`crates/platform/src/domain/sessions.rs`
  （新增 `rotate_refresh_audience`，旧 `rotate_refresh` 不动）、
  `crates/platform/src/facade/identity.rs`（trait + `impl` 新增
  `rotate_session_refresh_scoped`，旧 `rotate_session_refresh` 不动）、
  `crates/platform/tests/g02_sessions.rs`（4 个定向测试）、本文档。
* 本轮未改 `crates/features/identity/**`（复用既有 `refresh::rotate_outcome_with` 链）、
  `server/**`、`crates/admin/**`、`apps/**`、`crates/ffi/**`、`ui/**`；
  `/api/auth/refresh` 与旧 user-only 旋转行为不变，adminx HTTP 接线仍由另一代理负责。

**第四轮（2026-12-07，云主机 Linux，bind 鉴权口径修正，选 A）**

* `cargo check -p wxlike-server` → **exit 0**
* `cargo check -p wxlike-identity` → **exit 0**
* `cargo test -p wxlike-identity -j 1 qr` → **exit 0**（lib 15 个，含新增
  `public_bind_requires_secret_and_is_idempotent`、`public_bind_rejects_expired_and_consumed`；
  `qr_challenge_consent` 集成 3+4 个等全过）。
* server 侧无 QR bind 集成测试（`server/tests/` 无 identity/qr 用例）；handler 签名改动由
  `cargo check -p wxlike-server` 与测试目标编译覆盖。
* 本轮未改 `crates/platform/**`、`apps/**`、`crates/ffi/**`、`ui/**`、`crates/admin/**`；
  旧 `qr_login::bind_with` 签名保留（ffi 与既有集成测试仍调用），HTTP 公开面改走新增的
  `bind_with_secret_with`。

**第三轮（2026-12-07，云主机 Linux，QR 建票限流多实例化）**

* `cargo check -p wxlike-server` → **exit 0**
* `cargo check -p wxlike-identity` → **exit 0**
* `cargo check -p wxlike-platform` → **exit 0**
* `cargo test -p wxlike-identity -j 1 qr` → **exit 0**（lib 13 个，含新增 `qr_rate` 5 个；`qr_challenge_consent` 集成 4 个等全过）
* `cargo test -p wxlike-identity -j 1 qr_rate` → **exit 0**（5 个：第 11 次拒绝+retry_after、窗口重置、限量清理、键归一化、双连接模拟双进程并发第 11 次在 DB 层被拒）
* 本轮新增 `identity_qr_create_counter` 建表迁移（`wxlike_identity::migrate` 幂等）；未跑全仓测试。

**第二轮（2026-12-06，QR exchange / refresh / 建票入口 / 设备明细 / admin 能力）**

* `cargo check -p wxlike-server` → **exit 0**
* `cargo check -p wxlike-identity` → **exit 0**
* `cargo check -p wxlike-platform` → **exit 0**
* `cargo test -p wxlike-identity -j 1 qr` → **exit 0**（qr_login 单测 + `qr_challenge_consent` 集成测试全过）
* `cargo test -p wxlike-platform -j 1 --test g02_sessions` → **exit 0**（10 个测试全过：轮换作废旧 access、重放吊销整条链、未知/空 refresh 拒绝、撤销会话连带刷新链、设备撤销等）
* 第一轮结果（仍有效）：`cargo test -p wxlike-identity -j 1 refresh` → exit 0（13 个 lib 单测及相关集成）。
* 第二轮当时无新增数据库迁移（第三轮已新增 `identity_qr_create_counter` 计数表）。
