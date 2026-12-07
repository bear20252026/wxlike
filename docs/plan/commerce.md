# G06 商业域（ledger + commerce + 桌面钱包/红包 UI）实现计划与交付清单

> 范围：`crates/ledger/**`、`crates/features/commerce/**`、`apps/desktop-web/src/features/commerce/**`、
> `server/src/commerce_mount.rs`、`integration-requests/G06/**`、`docs/plan/commerce.md`，
> 以及**仅新建** `ui/src-tauri/src/core_bridge/domains/commerce.inc`。
> 不 reset、不覆盖他人改动、不 commit、不 push；不改 `dispatch.inc`、`support_state.inc`、
> `apps/desktop-web/src/shell/**`、根 `Cargo.toml`、`server/src/lib.rs`、`crates/api/**`、
> `contracts/lock-policy*`、`scripts/**`、`crates/admin/**`。
>
> 契约唯一真相：`contracts/domains/commerce/actions.yaml`（commerce/v1，44 个 action）。
> 共享注册协议：`desktop-bridge-contract.md`「七、全量交付的文件所有权与注册协议」。

## 0. 本次落地结论（先看）

- **Rust 域已在 HEAD（985d08d）成型并通过 `cargo check`**：双录不可变账本、支付意图状态机、
  绑卡、回调 HMAC 验签+防重放、充值/提现/退款、转账/红包并发、会员卡/券/票证/订单、对账，
  均为真实 SQLite 事务/约束/触发器，不是内存假装。本次会话**未改 Rust 源码**（核验通过，避免破坏绿色构建）。
- **服务端挂载已接线**：`server/src/commerce_mount.rs` 提供 `/api/v1/commerce/actions/{action}`
  会话鉴权动作面、`/api/payment/callback` 原始 body 验签回调、对账/ sweep 路由；
  `server/src/stack/mod.rs:232` 已 `commerce_mount::assemble(...)`，`:242` 已 `spawn_commerce_workers`。
- **本次新增桌面端闭环**：
  - `apps/desktop-web/src/features/commerce/actions.ts`：44 个 `commerce.*` action id、wire 类型、
    `CommerceActionError`、core dispatch 客户端与 `setCommerceDispatcher` 注入点；
  - `apps/desktop-web/src/features/commerce/g06-panels.tsx`：充值/提现/退款、转账确认收发、
    红包创建/领取/详情/过期、银行卡/卡券票证、订单详情五个面板；
  - `apps/desktop-web/src/features/commerce/WalletPage.tsx`：**增量**接入 5 个独立 G06 tab 与
    钱包首页「充值/提现」快捷入口；旧 tab 与既有 testid/流程全部保留；
  - `ui/src-tauri/src/core_bridge/domains/commerce.inc`（**新建碎片，待 R1 include/注册**）：
    `commerce_router` + `act_commerce_action`，44 臂统一 POST 动作面，供应商未配置显式
    `NOT_IMPLEMENTED「未接入支付渠道」`。
- **自检**：`cargo check -p wxlike-commerce -p wxlike-ledger` exit 0；
  `npx tsc --noEmit` exit 0；`vitest run src/features/commerce/commerce.test.tsx` 19/19 通过。

## 1. G06 卡片 → 实现映射

### G06-01 不可变账本与资金账户（`crates/ledger`）
- 双录分录：`ledger_journals`（`business_key UNIQUE` 幂等）+ `ledger_entries`
  （`UNIQUE(journal_id, seq)`，借/贷平衡），金额整数最小单位 `Money`。
- 不可变：`trg_ledger_entries_no_update/no_delete`、`trg_ledger_journals_no_update/no_delete`、
  `trg_ledger_entries_no_extra_row`、`trg_ledger_closings_*` 触发器在 SQL 层拒绝 UPDATE/DELETE；
  历史分录只追加，不提供更新/删除 API。
- 余额快照与对账：`ledger_closings` / `ledger_closing_balances` 收盘快照；
  `crates/ledger/src/store.rs` 提供余额查询、流水页、对账（借贷合计/快照比对）。
- 并发安全：写路径走 SQLite 事务（`TransactionBehavior::Immediate` 写锁）+ 唯一约束兜底重放。
- 账户：`crates/features/commerce/src/accounts.rs` 虚拟零钱账户与真实账户严格区分。

### G06-02 支付意图、绑卡与回调（`crates/features/commerce/src/payments`、`cards.rs`）
- 状态机：`Created → Pending → Succeeded/Captured → Refunded/PartiallyRefunded/Failed/Expired`，
  非法迁移返回 `IllegalTransition`；`payments/intents.rs`、`payments/capture.rs`、`payments/store.rs`。
- 绑卡/解绑：`cards.rs` 只存供应商 token 与掩码（last4/品牌/有效期），PAN/CVV 不入库；解绑幂等。
- 回调验签：`payments/webhook.rs` 对**原始 body 字节**做 HMAC-SHA256（`store::hmac_hex`），
  时间戳偏移校验（`callback_skew_ms`）、`event_id`/digest 防重放，重放只返回首次结果、不重复记账。
- 供应商端口：`ports.rs::PaymentProvider`（create_intent/pay/query/refund/payout/statement）。
  - 本地 dev 组合根默认注入 `infrastructure/sandbox.rs::SandboxProvider`（显式沙箱，仅本地/测试）；
  - **Live 真实通道本 crate 不内置网络实现**；未配置时退款等路径返回 `CommerceError::ProviderNotConfigured`，
    服务端分类为 502 `PROVIDER_NOT_CONFIGURED`，桥碎片翻译成 `NOT_IMPLEMENTED「未接入支付渠道」`，绝不回成功。

### G06-03 充值 / 提现 / 退款 / 对账（`settlement/`、`sweep.rs`、`reconciliation.rs`）
- 充值 `settlement/topup.rs`：创建支付意图 → 核验回调/主动查询 → 确认入账；跳转成功页不算到账。
- 提现 `settlement/withdrawal.rs`：先冻结（`hold_key UNIQUE`）→ 提交供应商 → 终态落账/解冻；
  processing 超时由 `sweep.rs` 重试，复用同一 payout 幂等键，不重复出款。
- 退款 `settlement/refund.rs`：累计不超过可退额、支持部分退款；走同一意图状态机与幂等键。
- 对账 `settlement/reconciliation.rs`：`reconcile.run/list/resolve`，供应商对账单与本地分录比对，
  差异挂起 `reconcile_resolve`（不自动改历史分录）。
- 三类写操作（topup/withdrawal/refund）都经 `http.rs` 同一动作分发与 `idempotency_key` 校验
  （同 key 不同参数 → `IdempotencyConflict`）。

### G06-04 转账、红包与领取并发（`transfers.rs`、`redpackets.rs`、`sweep.rs`）
- 转账：`transfer.prepare`（无副作用，生成绑定收款人/金额/币种/备注/nonce/过期的 `confirmation_token`）
  → `transfer.create`（令牌校验 + 幂等 + 冻结）→ `accept/reject/expire`；拒收/超期退回冻结资金。
- 红包：`redpacket.create` 服务端预分配份额（总额/份数/过期不可变）；
  `redpacket.claim` 在 `TransactionBehavior::Immediate` 事务内：群成员校验 → 查已有领取
  （`commerce_redpacket_claims` 上 `UNIQUE(packet_id,user_id)` 唯一索引 `idx_redpacket_share_claimer`
  防重复领取）→ 过期/已领完/余额不足分别返回 `Expired`/`Conflict`/`InsufficientFunds` 明确错误码
  → 同事务写领取记录与双录分录（`redpacket:{id}:claim:{user}` 幂等键）。
- 超时退款：`sweep.rs` 推进红包 24h 未领完退回、转账过期退回。

### G06-05 会员卡、券、票证与订单（`entitlements.rs`、`orders.rs`）
- 卡券生命周期：`entitlement.rule.publish / issue / claim / get`，状态机发放→认领→核销→撤销/过期；
  `entitlement.token` 一次性核销令牌（短时效）、`entitlement.redeem` 原子确认（同令牌只成功一次）、
  `entitlement.barcode` 票证条码只含权益 ID + 短签名（不含用户 ID/手机号/永久凭据）。
- 订单：`order.create/pay/fulfil/cancel/get/payment` 状态机；支付成功只到 `paid`，
  履约由商户/G07 服务交付协作，**不自动等于交付成功**；已支付/已交付须走退款，不能直接取消。
- 订单对账导出由 `reconcile.*` 与服务端动作面承担（`order.*` 为单订单查询/操作）。

## 2. 桌面端 UI（`apps/desktop-web/src/features/commerce/`）

| 文件 | 状态 | 内容 |
| --- | --- | --- |
| `actions.ts` | 新建 | 44 个 `COMMERCE_ACTIONS` id、wire 类型（金额 `{minor,currency}`）、`CommerceActionError`、`commerceCall`（经 `CoreHandle.dispatch`）、`setCommerceDispatcher/getCommerceDispatcher` 注入点、`yuanToDecimalMinor/minorToYuan` |
| `g06-panels.tsx` | 新建 | `SettlementPanel`（充值/提现/退款）、`TransferG06Panel`（prepare→create→accept/reject/expire）、`RedpacketG06Panel`（create/claim/detail/expire）、`EntitlementsG06Panel`（银行卡 list/bind/unbind + 卡券 get/claim/token/redeem/barcode）、`OrdersG06Panel`（create/get/pay/cancel/payment） |
| `WalletPage.tsx` | 增量修改 | 新增 5 个独立 tab（充值提现/转账(G06)/红包(G06)/卡券票证/订单）；钱包首页加「充值/提现」快捷入口；旧 5 个 tab 与全部 testid、确认协议、幂等/在途守卫保持不变 |
| `api.ts` / `model.ts` / `QrIntent.tsx` / `commerce.test.tsx` | 未改 | 旧 `WalletApi`（`/api/wallet/*` 遗留面）与 19 个既有测试保持原样 |

UI 诚实口径：
- 新面板**只**经 `commerce.*` core_dispatch 调桥，不新增 raw IPC；dispatcher 未注入或桥未注册时，
  `commerceCall` 抛 `NOT_IMPLEMENTED`，面板用 `Banner` 显示真实原因（「commerce.* 核心桥尚未注册…」）。
- 桥已注册但无真实供应商时，桥碎片把 `PROVIDER_NOT_CONFIGURED/PROVIDER_UNAVAILABLE` 翻成
  「未接入支付渠道（…）：本地开发服务端当前仅挂沙箱供应商，真实支付/提现/退款不会真实扣款或出款」。
- 所有金额走整数最小单位/十进制字符串，前端不做浮点财务运算。

## 3. 桥侧碎片（`ui/src-tauri/src/core_bridge/domains/commerce.inc`，新建）

- `commerce_router::<R>`：44 个 `commerce.*` 臂，签名与 `dispatch.inc` 的 `Route<R>` 完全一致
  （`fn(&AppHandle<R>, &AppState, &CoreState, &CoreRequest) -> Result<Value, BridgeError>`）。
- `act_commerce_action`：剥离 `commerce.` 前缀，`POST /api/v1/commerce/actions/<suffix>`，
  body 为 `params` 原样，并把信封 `idempotency_key` 合并进 body（`http::dispatch` 从 JSON body 读键），
  同时由 `call_platform` 带 `Idempotency-Key` 头。
- `commerce_call`：先 `require_session`（未登录不发请求），成功原样返回动作 JSON；
  失败先识别供应商未配置标签 → `BridgeError::NotImpl`，其余走 `status_error` 统一分类
  （401/403/404/409/429/5xx）。
- 末尾 `COMMERCE_ACTIONS` 常量列出 44 个 id，供 R1 登记 `IMPLEMENTED_ACTIONS`。
- **不重复定义**既有 `wallet.*` 处理器（`dispatch.inc::wallet_router` + `wallet.inc` 已覆盖旧钱包面）。

## 4. 明确 NOT_IMPLEMENTED / 未实现项（不伪造）

1. **真实支付渠道（G16）**：无持牌供应商 adapter 与生产密钥；dev 仅沙箱。支付/提现/退款在 Live
   未配置时稳定回 `PROVIDER_NOT_CONFIGURED` → 桥/UI 显式「未接入支付渠道」，绝不回成功。
2. **PostgreSQL 正式迁移编号（G00-04）**：SQLite schema（`crates/features/commerce/src/schema.rs`、
   `crates/ledger/src/schema.rs`）已就绪；`schema/proposals/G06/*.sql` 待 G00 分配正式迁移号，不阻塞本地 SQLite。
3. **桥碎片尚未被编译/注册**：`commerce.inc` 是 include 碎片，R1 未在 `core_bridge.rs` include、
   未在 `dispatch.inc` 加路由臂、未登记 `IMPLEMENTED_ACTIONS` 前，`commerce.*` 在桌面端收到 NOT_IMPLEMENTED。
4. **W1 shell ACTIONS 未登记**：`shell/core-contract.ts` 的 `ACTIONS` 尚未含 44 个 `commerce.*`
   （本代理禁改 `shell/**`）；`setCommerceDispatcher` 尚无组合根调用方。
5. **列表类动作契约缺失**：`transfer.list`、`entitlement.list`、`order.list` 未在
   `actions.yaml`/`http.rs` 提供，桌面端转账/卡券/订单目前只能**按 ID 查询/操作**，暂无分页列表。
6. **旧钱包面与 G06 面并存**：`WalletPage` 旧 tab 仍走 `/api/wallet/*`（`crates/platform/src/wallet.rs`，
   测试钉住），新 G06 tab 走 `commerce.*`；旧面退役/统一需 W1/G06 后续协调，本次不删旧代码。
7. **新 G06 面板未补 vitest 用例**：现有 19 个 commerce 测试全过；新面板在 dispatcher 未注入时
   默认呈现 NOT_IMPLEMENTED，尚未为其补组件测试（自检只要求 tsc，未跑全量 vitest）。

## 5. 待注册（交接给 R1 / W1 / 组合根）

### 5.1 R1（桥注册，`ui/src-tauri`）—— 本代理无权改 `dispatch.inc`/`support_state.inc`/`core_bridge.rs`
1. `ui/src-tauri/src/core_bridge.rs` 的 include 序列追加：
   `include!("core_bridge/domains/commerce.inc");`（放在 `support.inc` 之后、`dispatch.inc` 之后均可，
   因碎片只依赖 `support_http.inc` 的 `call_platform/status_error/require_session` 与 `dispatch.inc` 的 `unrouted`）。
2. `dispatch.inc::route_for` 增加前缀臂：
   ```rust
   ("commerce", _) => commerce_router::<R>,
   ```
3. `support_state.inc::IMPLEMENTED_ACTIONS` 追加碎片末尾 `COMMERCE_ACTIONS` 的 44 个 `commerce.*` id；
   否则 capabilities 不上报、前端按未实现处理。
4. 注册后跑 `tests/catalog_drift.rs`（该测试校验子路由每条臂都能从 `route_for` 走到）与
   `cargo check -p wxlike-ui`（ui crate 包名 `wxlike-ui`）。
5. 形状约定：桥 handler 签名 `Route<R>`；入参 `CoreRequest{action_id,request_id,idempotency_key,params}`；
   出参 `CoreReply::Ok{data}` / `CoreReply::Err{error:{code,message,retryable,request_id}}`；
   下游 HTTP `POST /api/v1/commerce/actions/<suffix>`，body=params（幂等键合并进 body），
   成功体即动作 JSON（服务端 `Json(value)`，无 `{ok,data}` 外层），错误体 `{"error":"<LABEL>"}`。

### 5.2 W1（桌面 shell，`apps/desktop-web/src/shell`）—— 本代理禁改 `shell/**`
1. 在 `shell/core-contract.ts` 的 `ACTIONS` 登记 44 个键值，例如
   `commerceBalanceGet: "commerce.balance.get"` …（完整清单见 `features/commerce/actions.ts` 的 `COMMERCE_ACTIONS`）。
2. 组合根（`shell/store.tsx` 的 AppProvider 拿到 `CoreHandle` 后，或 `app.tsx` 启动处）调用
   `setCommerceDispatcher(core)`（从 `features/commerce/actions.ts` 导出），把 `core.dispatch` 注入；
   未注入时新面板如实显示 NOT_IMPLEMENTED。
3. 若 W1 决定让 `commerce.*` 经 `lib/core-transport.ts` 回退到本地 HTTP，需在 `DOMAIN_REGISTRY`
   增加 `/api/v1/commerce/actions` → `commerce.*` 映射（该文件不在本代理写权限内）；推荐走 core_dispatch。

### 5.3 workspace member / 服务端挂载（无需新增，仅确认）
- `wxlike-ledger`、`wxlike-commerce` 已在根 `Cargo.toml` workspace `members`（`cargo check -p` 可用），**无需加 member**。
- 服务端挂载已完成：`server/src/stack/mod.rs:232` `commerce_mount::assemble(platform, db_path)?`、
  `:242` `commerce_mount::spawn_commerce_workers(Arc::clone(&commerce))`；`server/src/lib.rs:22` 已有
  `pub mod commerce_mount;`。**无需再改 `server/src/lib.rs`**（本代理也被禁止改它）。
- 本地 dev server 默认 `SandboxProvider`（`commerce_mount.rs::assemble` → `assemble_with_provider(..., SandboxProvider::new())`），
  仅用于本地开发/测试；生产部署须由 G16 注入 live provider 与密钥引用。

## 6. 自检（真实命令与 exit code）

- `cargo check -p wxlike-commerce -p wxlike-ledger`（在仓库根，`~/.cargo/bin` 入 PATH）：**exit 0**
  （仅 workspace 既有 `x25519-dalek` unused 依赖 warning，与本次改动无关）。
- `npx tsc --noEmit`（`apps/desktop-web`，Node 22）：**exit 0**。
- `npx vitest run src/features/commerce/commerce.test.tsx`：**19/19 passed，exit 0**（未改测试期望）。
- 未跑全仓 `cargo test` / `--all-targets`（VM 内存约束）；未跑 `cargo check -p wxlike-ui`
  （桥碎片 R1 注册前不参与编译，按任务要求只查两个 Rust 包）。

## 7. 剩余具体代码缺口（按优先级）

1. **R1 注册桥碎片**（见 5.1）：include + 路由臂 + IMPLEMENTED_ACTIONS + catalog_drift/wxlike-ui 编译。
2. **W1 登记 ACTIONS 并注入 dispatcher**（见 5.2）：否则桌面新 tab 永远停在 NOT_IMPLEMENTED 提示。
3. **G16 真实支付供应商**：live adapter（create/pay/query/refund/payout/statement）、密钥引用、
   回调密钥配置与联调取证；当前沙箱不得用于真实资金。
4. **G00-04 PG 迁移编号**：把 `schema/proposals/G06/0001_ledger_commerce.sql` 纳入正式迁移。
5. **列表动作补全**（可选但影响 UX）：`transfer.list`、`entitlement.list`、`order.list`
   需同时补 `actions.yaml`、`http.rs`、桥碎片、`actions.ts` 与面板列表渲染。
6. **新 G06 面板组件测试**：dispatcher 注入 mock 后覆盖充值/转账/红包/卡券/订单的成功与 NOT_IMPLEMENTED 分支。
7. **旧 `/api/wallet/*` 面退役**：待 W1/G06 确认新面稳定后，统一旧 WalletPage 内联面板与 `crates/platform/src/wallet.rs`。
