# 资金（commerce 审计补齐）与通话信令（call_signaling）服务端报告

- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`，分支 `build/prefill-server`
- 执行时间：2026-12-12（UTC+8）
- 范围：**只读 git**（未 commit/add/push）；未碰生产；未碰 `crates/ffi/**`、`crates/client/**`、`apps/**`、`ui/**`、`docs/**`，以及并行代理禁区（`server/src/{identity,discovery,ai}_mount.rs`、`server/src/conversation_mount.rs`、`crates/platform/src/domain/{conversations,devices_revoke,read_monotonic,groups*}.rs`）。
- 构建环境：`CARGO_TARGET_DIR=/home/user/target-wallet-call OPENSSL_NO_VENDOR=1 TMPDIR=/home/user/tmp-wc`，`-j2`。

---

## 0. 最高优先级范围修正的执行结论

用户明确：**资金真值已在既有 `crates/features/commerce/` 模块中，禁止再建第二套钱包账本。** 本次严格执行：

1. **没有新建任何 `wallet_account` / `wallet_ledger` / `/api/wallet/*` 平行账本文件或路由**（`find` 全仓无 `*wallet_account*` / `*wallet_ledger*` 文件；新通话文件中无 `/api/wallet` 引用）。
2. 本 agent 在范围修正前对旧平台钱包做过的 additive 改动**已全部回滚到 HEAD**，`git diff --stat` 对以下文件为空：
   - `crates/platform/src/domain/wallet.rs`
   - `crates/platform/src/domain/repo/wallet.rs`
   - `crates/platform/src/db/schema.rs` 中本 agent 加的钱包列/索引 hunk（**保留**通话 `call_session` 表）
   - `crates/platform/src/storage/migrate.rs` 中本 agent 加的钱包迁移 v19（**保留**通话迁移，通话重编号为 v19）
3. 资金工作全部落在既有 commerce：单聊红包参与者校验、红包封面白名单、12 个 action 逐字契约（见第 2、3 节）。
4. 通话信令为新建部分（第 4 节），与资金完全解耦。

### 0.1 「作废-重复真值」清单（等用户决定删除，本次不删）

**A. 本 agent 曾写、已回滚干净（git diff 为空，未注册到 lib/migrate/schema）**

| 文件 | 状态 |
| --- | --- |
| `crates/platform/src/domain/wallet.rs` | 已回滚至 HEAD（本 agent 的 ledger/转账授权改动清零） |
| `crates/platform/src/domain/repo/wallet.rs` | 已回滚至 HEAD（log_ledger/ledger_of 改动清零） |
| `crates/platform/src/db/schema.rs`（钱包 hunk） | 钱包 `currency/version/ledger.txn_id/delta_cents/idx_ledger_txn` 已撤；仅保留 `call_session` 表 |
| `crates/platform/src/storage/migrate.rs`（钱包 v19） | `wallet_ledger_txn_columns` 迁移函数与条目已撤；`call_session_signaling` 现为 v19 |

**B. 先于本任务存在的基线平行钱包（WP-09，非本 agent 创建；仍在工作树，等待用户拍板整体删除）**

> 这一套是**范围修正前就已跟踪在基线里的旧平台钱包**，与 commerce 构成两套资金真值。本 agent 没有向它新增任何东西，也没有删除它（用户明确「等我决定删除」）。

- `crates/platform/src/domain/wallet.rs`（基线约 878 行）
- `crates/platform/src/domain/repo/wallet.rs`
- `crates/platform/src/wallet.rs`（`/api/wallet/*` handler）
- `crates/platform/tests/wallet/`（旧钱包测试目录）
- 平台表：`wallets`、`ledger`、`redpackets`（`crates/platform/src/db/schema.rs:267 / :271 / :282`）
- 旧路由（`crates/platform/src/wallet.rs:21-26`）：
  - `POST /api/wallet/transfer`
  - `POST /api/wallet/redpacket`
  - `GET  /api/wallet/redpacket/{id}`
  - `POST /api/wallet/redpacket/{id}/claim`
  - `GET  /api/wallet/balance`
  - `GET  /api/wallet/ledger`

**建议**：确认 `crates/features/commerce` 为唯一资金真值后，把 B 套（含表、迁移、路由、测试）整体删除；删除属高风险不可逆操作，本次按指令不动。**在用户决定前，绝不能让两套余额同时对外提供。**

---

## 1. commerce 模块现状（审计基线）

- 领域 crate：`crates/features/commerce/src/`（`accounts / transfers / redpackets / cards / store / schema / error / http / config / ports / lib / testkit` + `infrastructure/{payments,settlement,sweep}`）。
- HTTP 挂载：`server/src/commerce_mount.rs:102`，`POST /api/v1/commerce/actions/{action}`，**会话鉴权**（`actor_of` 只从 `Authorization: Bearer <token>` 经平台 sessions 解析，不信请求体自报）。
- 集成测试：`server/tests/commerce_actions.rs`（真实 axum 栈 + 裸 SQLite 取证）。
- `http.rs::dispatch` 实际暴露 **38 个 action**（payment.*/card.*/topup.*/withdrawal.*/refund.*/reconcile.*/entitlement.*/order.* 等）。**本次 P2 资金子集是 12 个**（用户口述「11 个」，逐字核对代码后实为 12：余额/流水 2 + 转账 6 + 红包 4），其余 action 不在本报告契约表内。

### 1.1 统一约定（UI 代理务必先读）

- **URL**：`POST /api/v1/commerce/actions/{action}`，`{action}` 为下表动作名（区分大小写，点号分隔）。
- **鉴权头**：`Authorization: Bearer <session_token>`。无令牌/令牌失效 → `401 {"error":"UNAUTHORIZED"}`（mount 层，先于 body 解析）。
- **请求体**：JSON 对象；空 body 按 `{}` 处理；非法 JSON → `400 {"error":"BAD_INPUT"}`。
- **成功**：HTTP 200，body 为各 action 定义的 JSON。
- **失败**：统一 `{"error":"<LABEL>"}`，状态码与标签见第 2.4 节。
- **金额契约**：响应金额一律 `{"minor":"<十进制整数字符串>","currency":"CNY"}`（minor 用字符串防 JS `2^53` 精度丢失）。请求 `amount` 接受两种形状：
  1. 小数字符串：`"amount":"30.00"`（币种取顶层 `currency`，缺省 `CNY`）；
  2. prepare 草稿对象原样回灌：`"amount":{"minor":"3000","currency":"CNY"}`（对象分支**不**再做小数解析，避免「3000」被当成 3000.00 元差百倍）。
- **幂等键**：写动作（transfer.create / redpacket.create 等）必填 `idempotency_key`；同键同摘要重放返回首次结果，同键不同摘要 → `409 IDEMPOTENCY_CONFLICT`。
- **后台面闸门**（不在 12 个资金 action 内，仅提示）：`reconcile.*`、`entitlement.rule.publish`、`entitlement.issue` 需 `x-admin-token`，否则 `403 {"error":"FORBIDDEN"}`；未配置 admin token 时整面关闭（失败关闭）。

---

## 2. 12 个资金 action 逐字契约表

> 字段名、类型、状态码均与 `crates/features/commerce/src/http.rs`、`server/src/commerce_mount.rs::classify` 逐字对齐。`i64` 时间戳为毫秒级 Unix 时间（`wxlike_core::types::now_ms()`）。

### 2.1 账户

#### `balance.get`
- **请求**：`currency`（string，可选，默认 `"CNY"`）。
- **响应 200**：
  ```json
  {"currency":"CNY",
   "total":{"minor":"0","currency":"CNY"},
   "available":{"minor":"0","currency":"CNY"},
   "locked":{"minor":"0","currency":"CNY"}}
  ```
- **语义**：余额由不可变分录 + 冻结锁额导出，**没有可直接改写的余额列**；钱包不存在时三个金额均为 0，**不隐式开户**。
- **错误**：`400 BAD_INPUT`（币种非法）、`500 INTERNAL`。

#### `statement.page`
- **请求**：`currency`（可选，默认 `CNY`）；`cursor`（number/i64，可选，上一页 `next_cursor` 原样回传）；`limit`（number/u64，可选，默认 `wxlike_limits::DEFAULT_PAGE_LIMIT`）。
- **响应 200**：
  ```json
  {"items":[
    {"entry_id":"<string>","journal_id":<i64>,
     "amount":{"minor":"100","currency":"CNY"},
     "memo":"<string>","created_at":<i64>}
  ],
   "next_cursor":"<string>|null","has_more":false}
  ```
- **语义**：按分录 ID 升序分页；钱包不存在时返回 `items:[]`、`next_cursor:null`、`has_more:false`。
- **错误**：`400 BAD_INPUT`、`500 INTERNAL`。

### 2.2 转账（状态机 `pending → accepted / rejected / expired`）

> 转账状态字符串（`transfers.rs::TransferStatus::as_str`）：`pending` / `accepted` / `rejected` / `expired`。

#### `transfer.prepare`
- **请求**：`payee_id`（string，**必填**）；`amount`（decimal 字符串或 `{minor,currency}` 对象，**必填**）；`memo`（string，可选，默认 `""`，**≤20 个可打印字符**，见第 5 节备注长度差异）；`currency`（string，可选，字符串金额时生效）。
- **响应 200**：
  ```json
  {"draft":{
    "sender_id":"<actor>","payee_id":"<payee_id>",
    "amount":{"minor":"3000","currency":"CNY"},
    "memo":"","nonce":"<hex>","expires_at":<i64>,
    "confirmation_token":"<HMAC token>"}}
  ```
- **校验**：禁止自转（`sender==payee` → `400 BAD_INPUT`，文案 `cannot transfer to yourself`）；金额上限 `max_transfer_minor = 10_000_000_000` minor（=100,000,000.00 元），超限 `400 AMOUNT_TOO_LARGE`。
- **错误**：`400 BAD_INPUT` / `400 AMOUNT_TOO_LARGE` / `500 INTERNAL`。

#### `transfer.create`
- **请求**：`draft`（object，**必填**，即 prepare 返回的草稿，含 `sender_id/payee_id/amount/memo/nonce/expires_at/confirmation_token`）；`confirmation_token`（string，**必填**，顶层，须与 draft 内一致且 HMAC 校验通过）；`idempotency_key`（string，**必填**）。
- **响应 200**：
  ```json
  {"transfer":{
    "transfer_id":"<string>","sender_id":"<string>","payee_id":"<string>",
    "amount":{"minor":"3000","currency":"CNY"},"memo":"",
    "status":"pending","expires_at":<i64>}}
  ```
- **校验/语义**：
  - `draft.sender_id != actor` → `403 FORBIDDEN`（actor 只来自令牌）。
  - 确认令牌错误/过期/nonce 重放 → `401 INVALID_SIGNATURE`（`verify_confirmation`，恒定时间比较）。
  - 余额不足（冻结失败）→ `409 INSUFFICIENT_FUNDS`。
  - 幂等键作用域 `transfer:{idempotency_key}`；同键同摘要重放首次结果，同键异摘要 → `409 IDEMPOTENCY_CONFLICT`。
  - 创建即冻结资金（钱包 → 转账 hold），状态 `pending`，TTL 24h。
- **错误**：`400 BAD_INPUT` / `400 AMOUNT_TOO_LARGE` / `401 INVALID_SIGNATURE` / `403 FORBIDDEN` / `404 NOT_FOUND` / `409 IDEMPOTENCY_CONFLICT` / `409 REPLAY` / `409 INSUFFICIENT_FUNDS` / `500 INTERNAL`。

#### `transfer.accept`
- **请求**：`transfer_id`（string，必填）。
- **响应 200**：`{"transfer":{...,"status":"accepted"}}`（字段同 create）。
- **权限/状态**：**仅收款人**（`payee_id==actor`），否则 `403 FORBIDDEN`；`pending→accepted`（冻结款划给收款人）。**幂等**：已是 `accepted` 直接返回同一笔（200，不重复入账）。`rejected/expired` 上 accept → `409 CONFLICT`（`transfer is already closed`）；已过 `expires_at` → 先自动过期再回 `410 EXPIRED`。
- **错误**：`403 FORBIDDEN` / `404 NOT_FOUND` / `409 CONFLICT` / `410 EXPIRED` / `500 INTERNAL`。

#### `transfer.reject`
- **请求**：`transfer_id`。
- **响应 200**：`{"transfer":{...,"status":"rejected"}}`。
- **权限/状态**：仅收款人；`pending→rejected`（解冻退回）。**幂等**：已是 `rejected` 返回 200；`accepted/expired` 上 reject → `409 CONFLICT`。
- **错误**：`403 FORBIDDEN` / `404 NOT_FOUND` / `409 CONFLICT` / `500 INTERNAL`。

#### `transfer.expire`
- **请求**：`transfer_id`。
- **响应 200**：`{"transfer":{...,"status":"expired"}}`。
- **权限/状态**：**付款方或收款方**均可（`sender_id==actor || payee_id==actor`），否则 `403 FORBIDDEN`；`pending→expired`（解冻退回付款方）。**幂等**：已是 `expired` 返回 200；`accepted/rejected` → `409 CONFLICT`；**未到 `expires_at`** → `409 CONFLICT`（`transfer is not expired`）。
- **错误**：`403 FORBIDDEN` / `404 NOT_FOUND` / `409 CONFLICT` / `500 INTERNAL`。

#### `transfer.get`
- **请求**：`transfer_id`。
- **响应 200**：`{"transfer":{...}}`（状态为当前值）。
- **权限**：收付双方可见，否则 `403 FORBIDDEN`；不存在 `404 NOT_FOUND`。

### 2.3 红包（状态机 `active → depleted / expired`）

> 红包状态字符串（`redpackets.rs::RedPacketStatus::as_str`）：`active` / `depleted` / `expired`。

#### `redpacket.create`
- **请求**：
  - `conversation_id`（string，**必填**，群 id 或 1v1 直聊 `d-<min>~<max>`）；
  - `amount`（decimal 字符串或 `{minor,currency}` 对象，**必填**，红包总金额）；
  - `count`（number/u32，**必填**，`1..=100`）；
  - `memo`（string，可选，默认 `""`，≤20 可打印字符）；
  - `cover_id`（string，可选，默认 `""`；**本次新增**，见第 3 节）；
  - `idempotency_key`（string，**必填**）。
- **响应 200**：
  ```json
  {"packet_id":"<string>","total":{"minor":"800","currency":"CNY"},
   "count":2,"status":"active","cover_id":"default","expires_at":<i64>}
  ```
- **校验**：`count==0 || count>100` → `400 BAD_INPUT`；`total.minor < count`（每份至少 1 minor）→ `400 BAD_INPUT`；封面非法 → `400 BAD_INPUT`（`unknown red packet cover`）；非会话成员 → `403 FORBIDDEN`（含单聊第三方，见第 3.1 节）；余额不足 → `409 INSUFFICIENT_FUNDS`；成员端口故障 → `502 MEMBERSHIP_UNAVAILABLE`。
- **语义**：创建即从发送方钱包冻结全额到红包 escrow，预拆 `count` 份；TTL 24h；幂等键作用域 `redpacket:{key}`，摘要含 `cover_id`（同键重放不重复扣款）。
- **错误**：`400 BAD_INPUT` / `400 AMOUNT_TOO_LARGE` / `403 FORBIDDEN` / `409 IDEMPOTENCY_CONFLICT` / `409 REPLAY` / `409 INSUFFICIENT_FUNDS` / `502 MEMBERSHIP_UNAVAILABLE` / `500 INTERNAL`。

#### `redpacket.claim`
- **请求**：`packet_id`（string，必填）。
- **响应 200**：
  ```json
  {"packet_id":"<string>","amount":{"minor":"400","currency":"CNY"},"claimed_at":<i64>}
  ```
- **权限/幂等**：会话成员（群成员或单聊双方）；非成员 `403 FORBIDDEN`。**同一用户重复领取幂等**：`load_claim` 命中即返回首次份额（同 `amount`/`claimed_at`），不重复入账；DB 另有 `commerce_redpacket_claims PRIMARY KEY(packet_id,user_id)` 与份额部分唯一索引兜底。
- **状态**：`expired` → `410 EXPIRED`；`depleted`/抢空 → `409 CONFLICT`（`red packet is empty`）；已过 `expires_at` 先置过期再回 `410 EXPIRED`。
- **错误**：`403 FORBIDDEN` / `404 NOT_FOUND` / `409 CONFLICT` / `410 EXPIRED` / `500 INTERNAL`。

#### `redpacket.expire`
- **请求**：`packet_id`。
- **响应 200**：`{"packet_id":"<string>","status":"expired"}`。
- **权限/状态**：**仅发送者**（`sender_id==actor`），否则 `403 FORBIDDEN`；`active→expired`（未领份额退回发送者，已领不回滚）。**幂等**：已是 `expired` 返回 200；`depleted`（已抢完）→ `409 CONFLICT`（`red packet is fully claimed`）；`active` 但未到期 → `409 CONFLICT`（`red packet is not expired`）。
- **错误**：`403 FORBIDDEN` / `404 NOT_FOUND` / `409 CONFLICT` / `500 INTERNAL`。

#### `redpacket.get`
- **请求**：`packet_id`。
- **响应 200**：
  ```json
  {"packet_id":"<string>","total":{"minor":"800","currency":"CNY"},"count":2,
   "status":"active","cover_id":"default",
   "claims":[{"user_id":"<string>","amount":{"minor":"400","currency":"CNY"},"claimed_at":<i64>}]}
  ```
- **权限**：发送者或任一已领取者可见，否则 `403 FORBIDDEN`；不存在 `404 NOT_FOUND`。

### 2.4 错误码 → HTTP 状态码总表（`commerce_mount.rs::classify`，逐字）

| CommerceError | HTTP | `error` 标签 |
| --- | --- | --- |
| `InvalidSignature` | 401 | `INVALID_SIGNATURE` |
| `BadInput` / `Money` | 400 | `BAD_INPUT` |
| `AmountTooLarge` | 400 | `AMOUNT_TOO_LARGE` |
| `IdempotencyConflict` | 409 | `IDEMPOTENCY_CONFLICT` |
| `Replay` | 409 | `REPLAY` |
| `NotFound` | 404 | `NOT_FOUND` |
| `Forbidden` / `Unauthorized` | 403 | `FORBIDDEN` |
| `Expired` | 410 | `EXPIRED` |
| `IllegalTransition` / `Conflict` | 409 | `CONFLICT` |
| `InsufficientFunds` | 409 | `INSUFFICIENT_FUNDS` |
| `ProviderTimeout` | 504 | `PROVIDER_TIMEOUT` |
| `ProviderRejected` | 502 | `PROVIDER_REJECTED` |
| `ProviderNotConfigured` | 502 | `PROVIDER_NOT_CONFIGURED` |
| `MembershipUnavailable` | 502 | `MEMBERSHIP_UNAVAILABLE` |
| `ProviderUnavailable` | 502 | `PROVIDER_UNAVAILABLE` |
| `Ledger` / `Storage` | 500 | `INTERNAL` |

mount 层额外：无令牌 `401 UNAUTHORIZED`；坏 JSON `400 BAD_INPUT`；后台面缺 `x-admin-token` `403 FORBIDDEN`；阻塞任务 panic `500 INTERNAL`。

> 注意：commerce 域内 `CommerceError::Unauthorized` 在 classify 中映射为 **403 FORBIDDEN**（不是 401）；commerce 面唯一的 401 来自 `InvalidSignature`（转账确认令牌）。会话令牌缺失的 401 发生在 mount 层。

---

## 3. commerce additive 补齐（只改 `crates/features/commerce/**` + `server/tests/commerce_actions.rs` 追加用例）

### 3.1 单聊（1v1）红包参与者校验 —— 已修复

**修复前行为（审计确认）**：生产成员端口 `PlatformMembership`（`server/src/commerce_mount.rs:367`）只查平台 `group_members` 表（`crates/platform/src/domain/groups.rs:164`）。1v1 会话 id 为 `d-<min>~<max>`，不在群成员表中，因此**单聊红包在 create/claim 两处都被 `403 FORBIDDEN` 拒绝**（`DenyAllMembership` 默认失败关闭）。

**修复后行为**（`crates/features/commerce/src/redpackets.rs`）：
- 新增纯函数 `direct_participant(conv, user) -> Option<bool>`：识别 `d-a~b`（`d-` 前缀 + 恰好一个 `~`、两段非空）；`user==a||user==b` 返回 `Some(true)`，形态合法但非双方返回 `Some(false)`；畸形/群 id（裸 hex、缺分隔符、多个 `~`）返回 `None` 回退群成员端口。
- 新增 `Commerce::is_conversation_member`：直聊形态短路（不查群表，第三方直聊直接 `false`，避免把 `d-` 误当群 id 查群表得出错误结论）；其余会话走注入的 `GroupMembership` 端口（生产=平台群成员表，测试=`StaticMembership`）。
- `create_red_packet` 与 `claim_red_packet` 两处成员校验统一改用 `is_conversation_member`。
- 与 `wxlike-types::conv::direct_conv_id`、平台 `call.rs::conv_member_allowed`、旧钱包 `redpacket_member_on` 使用同一 `d-<min>~<max>` 约定；commerce 不依赖 `wxlike-types`，故在域内私有实现同约定解析。

**测试**：
- 域内单测 `direct_conv_tests`（2 个）：双方命中、第三方拒绝、非直聊/畸形回退。
- HTTP 集成测试 `server/tests/commerce_actions.rs::redpacket_direct_conversation_allows_both_parties_and_rejects_third_party`：第三方发红包 403、alice 单聊发红包 200、第三方领取 403、bob 领取 200 且重复领取幂等同额、alice（发送方/另一方）领取剩余份额 200、`redpacket.get` 显示 2 份 claims。

> **产品差异待确认（未擅自改）**：当前按「会话双方均可领」实现，因此**发送方本人也能领**（count=2 时双方各一份），与群红包「发送者也是成员」语义一致。微信 1v1 红包通常**仅收款人可领**。若产品确认单聊仅收款人可领，需在 claim 增加 `user != sender`（单聊）规则；本次按既有群语义与「双方可领」落地并在此标注。

### 3.2 红包封面（cover）—— 最小安全实现（已实现白名单，任意 URL 拒绝）

**审计结论**：commerce 全仓原先**没有任何 cover 字段/接口**；服务端无法安全接受任意用户上传图片 URL 直接跨端展示（素材托管、审核、CDN、防盗链均缺失）。

**本次最小实现（additive）**：
- 配置：`CommerceConfig.redpacket_cover_whitelist: Vec<String>`，sandbox/live 默认 `["default"]`；`redpacket_cover_allowed(id)` 为**精确匹配**（非前缀/子串）。
- 存储：`commerce_redpackets.cover_id TEXT NOT NULL DEFAULT ''`（`schema.rs` CREATE 含列 + `ensure_column()` 对老库幂等 `ALTER TABLE ADD COLUMN`）。
- 写入：`redpacket.create` 新增可选 `cover_id`；非空时校验长度 ≤64、字符集 `[A-Za-z0-9_-]`、必须命中白名单，否则 `400 BAD_INPUT`（`unknown red packet cover`）；空串 = 默认封面。摘要（幂等 digest）纳入 `cover_id`。
- HTTP：`redpacket.create` / `redpacket.get` 响应回显 `cover_id`；**只读取 `cover_id`，不读取 `cover_url` / `image_url`**——请求里传 `cover_url` 会被忽略（测试锁定：传任意 URL 仍以 `cover_id:""` 创建成功）。
- 修复一个真实重放 bug：`load_by_key` 重放摘要原先漏算 `cover_id`，同键不同封面会误报 `IDEMPOTENCY_CONFLICT`；已补 `&raw.cover_id`。

**测试**：`server/tests/commerce_actions.rs::redpacket_cover_id_is_whitelisted_and_arbitrary_urls_are_rejected`：`default` 接受并在 create/get 回显；`https://evil.example.com/cover.png`、`custom-cover`（不在白名单）、`default.png`（含非法字符 `.`）均 400 `BAD_INPUT`；仅传 `cover_url` 被忽略且 `cover_id` 为空。

**仍 BLOCKED（不在本次后端-only 范围）**：
- 用户自定义封面图片的**上传/对象存储/内容审核/CDN 分发/缩略图**；
- 封面素材的运营后台与白名单管理接口（当前白名单仅配置文件/默认 `["default"]`）；
- 跨端封面渲染与版本兼容（旧客户端忽略未知字段的兼容策略需 UI 代理确认）。

### 3.3 备注长度差异（仅提示，未改契约）

commerce `store.rs::validate_note` 限制 **20 个可打印字符**（`note must be at most 20 printable characters`），而用户提供的微信「转账说明」截图为 **60 字**。本次后端-only 未改长度契约（放宽需同步 ledger/存储与客户端），在此明确提示 UI 代理：当前后端会对 >20 字的 `memo` 返回 `400 BAD_INPUT`。

---

## 4. 通话信令（新建：`call_session` 状态机 + `/api/call/*` + 测试）

> commerce 不含通话信令；这是本次唯一的全新模块。**只做信令状态与授权，不做媒体面**（SFU/DTLS-SRTP/TURN 媒体转发均 BLOCKED，见第 6 节）。

### 4.1 状态机（`crates/platform/src/domain/call_signaling.rs`）

```text
ringing ──accept(callee)──▶ accepted ──hangup(任一方)──▶ ended
ringing ──decline(callee)──▶ declined
ringing ──hangup(caller)──▶ canceled
ringing ──hangup(callee)──▶ declined
ringing ──cancel(纯状态机保留)──▶ canceled
ringing ──miss(纯状态机保留)──▶ missed
```

- 终态 `ended/declined/canceled/missed` 上的任何动作、以及角色错误（主叫 accept/decline、被叫 cancel）均为**非法转移**。
- 非法转移在域层返回 `PlatformError::Blocked("call_signaling:illegal_transition")` 哨兵；handler 层 `run_action` 识别该哨兵并映射为任务要求的 **HTTP 400 `ILLEGAL_CALL_TRANSITION`**（平台通用 `Blocked` 默认映射 409，这里在 handler 显式改写为 400）。
- **第三方（非 caller/callee）的读取与操作一律 404**（`NotFound`，不泄漏会话存在性），不是 403。
- 纯函数 `transition(state, action, is_caller)` 无 IO，便于单测；持久化在事务内「加载→参与者/角色校验→状态机→条件 UPDATE（`WHERE state=expected`，`changed==1`）→回读」。

### 4.2 HTTP 路由（`crates/platform/src/call_signaling.rs`，经 `Platform::router()` 由 `server/src/feature_apps.rs:83` merge 生效）

| 方法/路径 | 鉴权 | 请求 | 成功响应 | 主要错误 |
| --- | --- | --- | --- | --- |
| `POST /api/call/invite` | 会话 | `{callee_id:string, kind?:"audio"|"video"(默认 audio), conv_id?:string}` | 200 `CallSessionView`（state=`ringing`） | 422 `BAD_INPUT`（自己呼叫自己/非法 kind/畸形 id 或 conv）；404（被叫不存在）；401 |
| `POST /api/call/{id}/accept` | 会话（仅被叫） | 无 body | 200 view（`accepted`） | 400 `ILLEGAL_CALL_TRANSITION`；404 第三方/不存在；401 |
| `POST /api/call/{id}/decline` | 会话（仅被叫） | 无 body | 200 view（`declined`） | 同上 |
| `POST /api/call/{id}/hangup` | 会话（双方） | 无 body | 200 view（振铃期按角色→`canceled`/`declined`；接通后→`ended`） | 400；404；401 |
| `GET /api/call/ice` | 会话 | 无 | 200 `{"enabled":false,"reason":"turn_not_configured"}`（无 TURN 时，**精确**）；配置齐全时 `{"enabled":true,"uris":[...],"credential_endpoint":"/api/turn/credentials"}` | 401 |
| `GET /api/call/{id}` | 会话（双方） | 路径 id 以 `cs_` 开头 | 200 会话详情（见下） | 404 第三方/不存在 |

- **会话详情复用既有 `GET /api/call/{conv}`**（`crates/platform/src/call.rs::state`）：在该 handler 内对 `cs_` 前缀分派到 `call_session_get`，避免与多人房间 `{conv}` 路由重复注册导致 axum panic；非 `cs_` 前缀仍走原多人房间内存态 `CallRegistry`，**既有房间行为不变**（`call_http` 回归测试覆盖）。
- `CallSessionView` JSON 字段（snake_case，invite/action 响应与 `GET cs_` 一致）：
  ```json
  {"id":"cs_<hex>","conv_id":"d-<min>~<max>","caller_id":"<uid>","callee_id":"<uid>",
   "kind":"audio","state":"ringing","created_at":<i64>,"ended_at":<i64>}
  ```
- `conv_id` 缺省时由 `wxlike_types::conv::direct_conv_id(caller,callee)` 规范生成；显式传入则经 `validate::conv` 校验。会话 id 为 `cs_` + `random_hex(16)`，与多人房间裸 hex id 区分。
- **ICE 诚实原则**：`GET /api/call/ice` 每次请求实时读 `WXLIKE_TURN_URL` + `WXLIKE_TURN_SECRET`；任一缺失即精确返回禁用体，**绝不编造 `turn:` 地址或凭据**。短期 TURN 凭据仍由既有 `GET /api/turn/credentials`（需登录，缺 `WXLIKE_TURN_SECRET` 时 501 `TURN_NOT_CONFIGURED`）签发。

### 4.3 存储与迁移

- 表 `call_session`（`crates/platform/src/db/schema.rs:300`，CREATE IF NOT EXISTS）：
  `id TEXT PK, conv_id TEXT DEFAULT '', caller_id TEXT REFERENCES users(id), callee_id TEXT REFERENCES users(id), kind TEXT CHECK(kind IN('audio','video')) DEFAULT 'audio', state TEXT DEFAULT 'ringing', created_at INTEGER, ended_at INTEGER DEFAULT 0`；
  索引 `idx_call_session_callee(callee_id,state)`、`idx_call_session_conv(conv_id)`。
- 迁移：`crates/platform/src/storage/migrate.rs` **v19 `call_session_signaling`**（`migrate_call_session`，幂等 CREATE TABLE/INDEX）；迁移链测试断言已同步为最后版本 19（`the_chain_records_every_version_once`、`concurrent_startups_serialise_on_one_chain`、`an_old_database_is_upgraded_and_baselined` 三处计数均改为 19）。
- 仓储：`crates/platform/src/domain/repo/call_signaling.rs`（`user_exists / insert_session / get_session / advance_state`，参数全绑定）。
- 域：`crates/platform/src/domain/call_signaling.rs`（状态机 + `Platform::call_invite/call_session_get/call_accept/call_decline/call_hangup`）。
- 接线：`crates/platform/src/lib.rs` 增加 `mod call_signaling;` 与 `.merge(call_signaling::routes())`；`crates/platform/src/domain/mod.rs`、`domain/repo/mod.rs` 注册模块（`domain/mod.rs` 经 `rustfmt` 按字母序把 `call_signaling` 前移到 `call` 之后，仅模块声明位置变化）。
- 快照：`crates/platform/tests/schema_snapshot.txt` 经 `WXLIKE_UPDATE_SCHEMA=1` 重生成，新增 `call_session` 8 列；**同时**纳入了并行代理已写入 `schema.rs` 但快照此前缺失的 `group_mentions` 5 列与 `users.gender/region/phone` 3 列（非本 agent 功能，仅因快照按整库结构比对、重生成时一并落盘）。CHECK 已通过（见 7.3）。

### 4.4 测试（真实输出见第 7 节）

`crates/platform/tests/call_signaling.rs`（6 个 HTTP 集成测试，真实 axum router + `tower::oneshot`）：
1. `invite_ringing_participants_can_read_third_party_404`：invite→ringing；双方 GET 200；第三方 GET 404；未知 `cs_` id 404；第三方 accept 404。
2. `accept_hangup_happy_path_and_illegal_transition_400`：被叫 accept→accepted；重复 accept 400；主叫 accept（角色错）400；hangup→ended 且 `ended_at>0`；终态再 hangup 400；终态详情双方可读。
3. `decline_cancel_and_ringing_hangup_paths`：decline→declined 后 accept 400；主叫振铃 hangup→canceled；被叫振铃 hangup→declined。
4. `invite_rejects_self_and_unknown_callee`：自己呼自己 422；不存在被叫 404；非法 kind 422。
5. `ice_returns_honest_disabled_body_without_turn`：清掉 TURN 环境变量后精确断言 `{"enabled":false,"reason":"turn_not_configured"}`。
6. `ice_requires_authentication`：无令牌 401。

> 实现过程中抓到并修复一个真实死锁：`call_invite` 持有 `db().acquire()` 的非重入 Mutex 守卫时又调用 `call_session_get` 再次 `acquire()` 会自死锁（表现为三个 happy-path 测试挂起）；已在 insert 后 `drop(conn)` 再回读。

---

## 5. 改动文件清单（本 agent）

**commerce additive（已通过 `cargo test -p wxlike-commerce`）**
- `crates/features/commerce/src/config.rs`（`redpacket_cover_whitelist` + `redpacket_cover_allowed`）
- `crates/features/commerce/src/schema.rs`（`cover_id` 列 + `ensure_column` 幂等 ALTER）
- `crates/features/commerce/src/redpackets.rs`（`cover_id` 校验/摘要/持久化/回读；`direct_participant` + `is_conversation_member`；create/claim 接入）
- `crates/features/commerce/src/http.rs`（create/get 读回显 `cover_id`，不读 URL）
- `crates/features/commerce/tests/g06_04_transfers_redpackets.rs`、`tests/g06_07_unknown_state_and_splits.rs`（补 `cover_id` 实参 `""`）
- `server/tests/commerce_actions.rs`（追加 2 个 HTTP 集成测试，+191 行）

**通话信令（新建，已通过 `cargo test -p wxlike-platform --test call_signaling`）**
- `crates/platform/src/domain/call_signaling.rs`（新）
- `crates/platform/src/domain/repo/call_signaling.rs`（新）
- `crates/platform/src/call_signaling.rs`（新 handler + `routes()`）
- `crates/platform/tests/call_signaling.rs`（新，6 测试）
- `crates/platform/src/lib.rs`（模块 + merge）
- `crates/platform/src/call.rs`（`state` handler 的 `cs_` 分派）
- `crates/platform/src/domain/mod.rs`、`crates/platform/src/domain/repo/mod.rs`（模块注册）
- `crates/platform/src/db/schema.rs`（`call_session` 表 + 索引；本 agent 钱包 hunk 已撤；该文件另含并行代理 v18 改动，仅手动编辑本 agent hunk）
- `crates/platform/src/storage/migrate.rs`（v19 `call_session_signaling` + 三处测试计数 19；钱包 v19 已撤；含并行代理 v18，未整文件 checkout）
- `crates/platform/tests/schema_snapshot.txt`（重生成：`call_session` 8 列 + 并行 `group_mentions`/`users` 列，共 16 行新增）

**格式**
- `cargo fmt -p wxlike-commerce` 已对 commerce crate 整体格式化（仅空白/换行）；platform 侧仅对 4 个新文件与 `domain/mod.rs` 跑 `rustfmt`，未对 `wxlike-platform` 整 crate 格式化，以免波及并行代理 WIP；`call.rs/lib.rs/domain/repo/mod.rs/schema.rs/migrate.rs` 经 `rustfmt --check` 干净。

**报告与日志**
- `artifacts/agent-reports/commerce-audit-call-report.md`（本文件）
- `artifacts/agent-reports/logs/call-signaling-test.log`（通话 6 passed 原始输出）
- `artifacts/agent-reports/logs/commerce-after-fmt.log`（fmt 后 commerce 71 passed 复跑）
- `artifacts/agent-reports/logs/verify-commerce-call.log`（快照/迁移/通话回归/server 验证链；step5 被无关编译错误阻断）

---

## 6. BLOCKED / 未做（诚实声明，不伪造完成）

1. **真实资金渠道**：commerce 仅有沙箱供应商与端口抽象；真实支付/转账清算、提现、发票、充值、退款渠道凭据与联调均未接入（`ProviderNotConfigured`/`ProviderRejected` 等 502 标签已就位，但无真实通道）。
2. **媒体面**：无 SFU、无 DTLS-SRTP、无 TURN 媒体中继；`GET /api/call/ice` 在未配置时诚实返回 disabled，不提供假地址；`/api/turn/credentials` 缺 `WXLIKE_TURN_SECRET` 时 501。
3. **离线来电推送**：`ringing` 仅落库，无 APNs/FCM/厂商通道唤醒；被叫离线时不会实时响铃（需推送网关 + 长连接）。
4. **红包封面素材**：用户上传图片的托管/审核/CDN/缩略图与运营白名单管理未做（当前仅 `cover_id` 白名单）。
5. **FFI / 两端接线**：`crates/ffi/**` 与 `crates/client/**` 属新开钱包 UI 代理禁区，本 agent 未碰；通话信令的 Tauri 命令/客户端状态机接线也未做。
6. **旧平台钱包删除**：第 0.1-B 节基线 `/api/wallet/*` 与 `wallets/ledger/redpackets` 表是否整体删除，等用户决定；在决定前存在两套资金真值的历史遗留，需尽快收口。
7. **单聊红包领取人产品规则**：当前双方（含发送方）可领；微信语义通常仅收款人可领，待产品确认（第 3.1 节）。
8. **转账/红包备注长度**：后端 20 字 vs 微信 60 字，未放宽（第 3.3 节）。
9. **server 端 commerce_actions HTTP 集成测试尚未实跑**：被并行代理未跟踪 WIP `server/src/history/conv_search.rs:135` 的 `i64/u64` 编译错误挡住（详见 7.3 step5）。本 agent 未越界修改该文件；待其恢复后必须执行 `cargo test -p wxlike-server --test commerce_actions` 并把真实结果回填本报告，当前不得宣称 server 集成测试通过。

---

## 7. 验证命令与真实输出

> 所有结果均为本机真实 `cargo test` 输出；未伪造、未跳过。日志：`artifacts/agent-reports/logs/`。

### 7.1 commerce crate（已完成）

命令：
```bash
source /home/user/.cargo/env
export CARGO_TARGET_DIR=/home/user/target-wallet-call OPENSSL_NO_VENDOR=1 TMPDIR=/home/user/tmp-wc
cargo test -p wxlike-commerce
```
结果（71 passed / 0 failed）：
```
test result: ok. 12 passed; 0 failed; 0 ignored  (lib)
test result: ok.  5 passed; 0 failed  (g06_01)
test result: ok.  9 passed; 0 failed  (g06_02)
test result: ok.  7 passed; 0 failed  (g06_03)
test result: ok.  9 passed; 0 failed  (g06_04)
test result: ok.  8 passed; 0 failed  (g06_05)
test result: ok. 13 passed; 0 failed  (g06_06)
test result: ok.  8 passed; 0 failed  (g06_07)
```
仅有预存 warning `unused workspace dependency x25519-dalek`（非本 agent 引入）。

`cargo fmt -p wxlike-commerce` 后复跑（日志 `artifacts/agent-reports/logs/commerce-after-fmt.log`）：lib 12 + g06_01 5 + g06_02 9 + g06_03 7 + g06_04 9 + g06_05 8 + g06_06 13 + g06_07 8 = **71 passed / 0 failed**，doc-tests 0；fmt 仅改空白/换行，无语义变化。

### 7.2 通话信令（已完成）

命令：
```bash
cargo test -p wxlike-platform --test call_signaling
```
结果（6 passed / 0 failed）：
```
running 6 tests
test ice_requires_authentication ... ok
test ice_returns_honest_disabled_body_without_turn ... ok
test accept_hangup_happy_path_and_illegal_transition_400 ... ok
test decline_cancel_and_ringing_hangup_paths ... ok
test invite_rejects_self_and_unknown_callee ... ok
test invite_ringing_participants_can_read_third_party_404 ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; finished in 3.87s
```

### 7.3 集成/回归验证链（快照、迁移、通话回归、server commerce_actions）

命令（后台验证链，日志 `artifacts/agent-reports/logs/verify-commerce-call.log`，`-j2`，`CARGO_TARGET_DIR=/home/user/target-wallet-call`）：

```bash
# [1] 重生成 schema 快照（WXLIKE_UPDATE_SCHEMA=1）
WXLIKE_UPDATE_SCHEMA=1 cargo test -p wxlike-platform --test schema_snapshot
# [2] 快照一致性 CHECK
cargo test -p wxlike-platform --test schema_snapshot
# [3] 迁移链单测
cargo test -p wxlike-platform --lib storage::migrate
# [4] 通话 HTTP 回归（既有多人房间 + 新信令路由共存）
cargo test -p wxlike-platform --test call_http
# [5] server 端 commerce_actions HTTP 集成测试（含本 agent 新增 2 例）
cargo test -p wxlike-server --test commerce_actions
```

**[1/5] 快照 UPDATE —— 1 passed**（`schema_matches_the_committed_snapshot ... ok`，1.88s）。

**[2/5] 快照 CHECK —— 1 passed**（同名测试 `... ok`，2.00s）。重生成后 `git diff -- crates/platform/tests/schema_snapshot.txt` 恰为 **16 行新增**：本 agent 的 `call_session` 8 列；另有并行代理已写入 `schema.rs` 但快照此前缺失的 `group_mentions` 5 列与 `users.gender/region/phone` 3 列（非本 agent 功能，仅因快照按整库比对而一并纳入，见 4.3 说明）。

**[3/5] 迁移链 —— 5 passed / 0 failed**（2.87s，106 filtered）：

```
test storage::migrate::tests::a_failing_step_rolls_the_whole_chain_back ... ok
test storage::migrate::tests::a_recorded_version_is_never_applied_again ... ok
test storage::migrate::tests::the_chain_records_every_version_once ... ok
test storage::migrate::tests::concurrent_startups_serialise_on_one_chain ... ok
test storage::migrate::tests::an_old_database_is_upgraded_and_baselined ... ok
```

**[4/5] call_http 回归 —— 4 passed / 0 failed**（3.53s）：

```
test direct_conversation_call ... ok
test signaling_over_http ... ok
test lifecycle_over_http ... ok
test outsider_and_missing_room_errors ... ok
```

**[5/5] server `commerce_actions` 集成测试 —— 未运行（BLOCKED，非本 agent 改动导致）。**

`wxlike-server` lib 编译失败，唯一错误来自**并行代理未跟踪的 WIP 文件** `server/src/history/conv_search.rs:135:33`（该文件 `git ls-files` 为空，属 `??` 未跟踪；本 agent 未改任何 `server/src/**`，`server/src/commerce_mount.rs` 的 `git diff` 为空）：

```
error[E0308]: mismatched types
   --> server/src/history/conv_search.rs:135:33
    |
135 |                     sent_at_ms: row.envelope.sent_at_ms,
    |                                 ^^^^^^^^^^^^^^^^^^^^^^^ expected `i64`, found `u64`
error: could not compile `wxlike-server` (lib) due to 1 previous error
```

- 同一次构建中 `wxlike-commerce` 与 `wxlike-platform` 均已成功编译（日志可见 `Compiling wxlike-commerce` / `Compiling wxlike-platform` 后才在 `wxlike-server` 报错），证明本 agent 的两个 crate 在 server 依赖图内可编译。
- 按本次范围约束（additive 仅限 `crates/features/commerce/**` 与 `server/tests/commerce_actions.rs`），**未擅自修改并行代理的 `server/src/history/conv_search.rs`**（其 `ConvSearchItem.sent_at_ms` 声明为 `i64`，而 `row.envelope.sent_at_ms` 为 `u64`，属对方模型/字段类型未对齐的进行中改动）。
- 该文件恢复编译后，重跑以下命令即可取证本 agent 新增的 2 个 server HTTP 用例（单聊双方可领/第三方 403/幂等；封面白名单与任意 URL 拒绝）：

```bash
source /home/user/.cargo/env
export CARGO_TARGET_DIR=/home/user/target-wallet-call OPENSSL_NO_VENDOR=1 TMPDIR=/home/user/tmp-wc
cargo test -p wxlike-server --test commerce_actions -j2
```

> 诚实边界：`server/tests/commerce_actions.rs` 中新增的 2 个测试**已写好但尚未被编译/执行**（被上述无关 lib 编译错误挡住）；其断言依据既有 `start_stack`/`send`/`register`/`create_group`/`sandbox_credit` 夹具与 commerce 域已通过的 71 个单测/集成测试编写，待 server lib 恢复后必须实跑确认，不得据此声称「server 集成测试已通过」。

---

## 8. 给 UI 代理的对接要点

1. 资金只调 `POST /api/v1/commerce/actions/{action}`，**不要**调旧 `/api/wallet/*`（待删）。
2. 金额一律按字符串 minor 处理；请求可发 `"30.00"` 或 prepare 草稿对象。
3. 转账两步：`transfer.prepare` 拿 `draft` + `confirmation_token` → `transfer.create`（回灌 draft + 顶层 token + 幂等键）；收款方 `accept/reject`，任一方 `expire/get`。
4. 红包：`redpacket.create`（带 `conversation_id`、`count`、`cover_id` 白名单值，**不要传 cover_url**）→ `redpacket.claim`（幂等）→ `redpacket.get`；单聊用 `d-<min>~<max>`。
5. 通话：`POST /api/call/invite` → 被叫 `accept/decline` → 任一方 `hangup`；`GET /api/call/ice` 在无 TURN 时按 `enabled:false,reason:turn_not_configured` 处理，不要假设存在媒体地址；会话详情 `GET /api/call/cs_...`。
6. 错误体统一 `{"error":"LABEL"}`，按第 2.4 节状态码/标签分流；非法通话转移为 400 `ILLEGAL_CALL_TRANSITION`，第三方通话为 404。
