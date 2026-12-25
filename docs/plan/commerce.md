# G06 商业域（ledger + commerce + 桌面钱包/红包 UI）实现计划与交付清单

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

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

## 8. #684 Stage 3B-1「三账本彻底合一」执行记录（2026-12-22）

目标：删除 `crates/platform` 旧 `/api/wallet` + `reconcile` 栈并统一到 `wxlike-ledger`/`wxlike-commerce`；dev faucet 指向 commerce；合并重复 sweeper/reconciler 循环；迁移 `/api/wallet` 客户端调用方；处理 `commerce.db` 侧车。全量改动跨 server/platform/ui/src-tauri/desktop-web/测试/契约/文档且无编译器验证，按 `SMALL_CHANGE_MAX_LINES=5000` 拆为可独立合入的 stacked 子片。

### 8.1 已落地：3B-1a 进程级循环合一（rebase 后 commit `475eb1d7`）

- `server/src/stack/mod.rs::spawn_background_workers` 不再启动旧 platform `spawn_redpacket_sweeper`（60s）与 `spawn_reconciler`（300s）；资金域后台循环唯一由 `server/src/commerce_mount.rs::spawn_commerce_workers` 拥有（payment/transfer/redpacket/withdrawal 的 expire + reconcile.daily，env `WXLIKE_COMMERCE_RECONCILE_WORKER=0` 可关）。
- 旧 platform 两个 spawn 函数暂留为 `pub` 死代码（`crates/platform/src/lib.rs:115`、`crates/platform/src/domain/reconcile.rs:210`），随 3B-1b 物理删除；当前无任何 server/测试调用它们（仅 `crates/platform/tests/schema_snapshot.txt` 保留 `reconcile_runs` 表快照，属 3B-1b 删表范围）。

### 8.2 子片边界与状态（3B-1b 服务端 + platform 已完成，见 §8.4/§8.6；3B-1c/3B-1d 未完成）

- **3B-1b 服务端 + platform 物理删除与 faucet 切换**：
  - 删 9 个生产文件共 2710 行：`crates/platform/src/domain/{reconcile,wallet,wallet_idem,wallet_pg_sweep}.rs`、`domain/repo/{reconcile,wallet,wallet_idem}.rs`、`reconcile.rs`、`wallet.rs`；删 `crates/platform/tests/wallet/` 6 个测试共 1836 行。
  - 清引用闭包：`lib.rs`（`mod reconcile/wallet`、`spawn_reconciler`/`RedpacketRow`/`wallet_kind`/`WalletIdemOutcome`/`REDPACKET_TTL_MS` 导出、`wallet::routes()`/`reconcile::routes()` merge）、`domain/mod.rs`、`domain/repo/mod.rs`、`risk_mw.rs`（`/api/wallet/transfer|redpacket` → `Action::Send` 规则及单测）、`facade/commerce.rs`（`WalletLedger` trait + `impl Platform`）、`db/schema.rs`、`storage/*`、`error.rs`、`idem.rs` 等。
  - ~~dev faucet 切 commerce~~ **已在 3B-1b-1（commit `707f6f99`）完成**：`faucet_fund` 走 `Commerce::sandbox_credit`，`Platform::user_exists` 门闸保未知用户 422，ops_gating 补真实入账断言。详见 §8.4。
  - 同步迁 server 测试：`server/tests/policy_integration.rs`（`WalletLedger::fund` 播种）、`commerce_mount.rs`/`commerce_actions.rs`（已用 `Commerce::wallet_balance` 取证，核对不回归）、`tests/security/tests/authorization.rs`（`:33` 路由清单、`:372-397` `wallet_balance_ignores_injected_user_id`）、`tests/e2e/run.py`（wallet/faucet/transfer/balance/ledger 套件）、`security/threat-model/authz-matrix.json`（六条 `/api/wallet` 路由 + 测试名）。
- **3B-1c 客户端 + 桥 + 契约迁移**：
  - `ui/src-tauri/src/app_state/wallet.rs`、`ui/src-tauri/src/core_bridge/wallet.rs`、`core_bridge/storage/part1.rs`、`core_bridge/support/params.rs`、`core_bridge/support/state.rs`；`apps/desktop-web/src/lib/http.ts`、`apps/desktop-web/src/lib/transport/routes-wallet.ts`（`WALLET_ROUTES` 表）。
  - 契约硬守卫 `scripts/check-core-transport.mjs` 的 `wallet` 域（约 :257-264、:501-510）须与 `shell/core-contract.ts`、`ui/src-tauri/src/core_bridge.rs` 同步改到 commerce action，否则门禁红。
  - 客户端测试：`ui/src-tauri/tests/bridge_wallet_auth.rs`（约 805 行，打 `/api/wallet/*`）、`ui/src-tauri/tests/ui_commands.rs`（`platform.fund`/`wallet_balance`）、`catalog_drift.rs` 注释；`apps/desktop-web/src/win/pages/money/WalletPage.tsx` 与 `service-wallet-bill.test.tsx`。
  - **嵌入式 admin crate 旧路由客户端（3B-1b-2 新定位，同属 3B-1c）**：`crates/admin/src/rbac.rs` 的 `wallet.reconcile` Op 与单测、`crates/admin/src/web.rs` 对账按钮、`crates/admin/src/read/{model,mod}.rs` 直读 `reconcile_runs` 的仪表盘、`crates/admin/src/upstream.rs` 测试路径样例，以及 `crates/admin/tests/d1_read_only.rs`、`d3_rbac_mfa/{platform_ops,rbac_matrix,auth_self_service}.rs` 的 `/api/op/wallet.reconcile` 调用；迁 `commerce.reconcile.run` 或随 #683 adminx 退场删除。详见 §8.6 残余清单。
- **3B-1d `commerce.db` → PG（诚实延后，不伪造 PG 完成）**：`crates/features/commerce` 与 `crates/ledger` 仍直接依赖 `rusqlite`（`commerce/Cargo.toml:13`、`ledger/Cargo.toml:9`）；commerce 全部资金写在单个 SQLite `IMMEDIATE` 事务内（`accounts.rs::sandbox_credit` 等），ledger 同时存在 sqlite store 与 PG repo（`repo/pg/`）处于迁移中途，`server/src/commerce_mount.rs:94` 打开 `commerce.db` 侧车、`server/src/withdrawal_mount.rs:31` 只读投影。单片内无编译器验证无法安全把侧车迁入唯一 PG `migrations/`，**登记为 3B-4 前独立分片**（commerce/ledger sqlite store → PG repo 收口、存量数据迁移、withdrawal 只读投影改 PG、`commerce.db` 下线）。3B-1 的完成标准是旧 platform wallet/reconcile 物理消失且所有调用方走 commerce/ledger 唯一账本，**不**要求本片完成 commerce.db 的 PG 化。

### 8.3 旧 platform 测试 → commerce 覆盖映射（删除时逐用例核对，不得只删不迁）

- `crates/platform/tests/wallet/idempotency.rs`、`idem_tx.rs`（转账/红包幂等与占位事务）→ `crates/features/commerce/tests/g06_04_transfers_redpackets.rs`、`g06_03_settlement.rs`；缺口在 3B-1b 于 commerce 侧补测。
- `ledger_auth.rs`（账本越权/鉴权）→ `g06_01_accounts.rs`、`g06_02_payments.rs` 与 `tests/security` 授权矩阵。
- `redpacket.rs`、`transfer.rs` → `g06_04_transfers_redpackets.rs`（含 claim/expire）。
- `main.rs` 为测试入口与 `WalletLedger` 导入，随目录整体删除；删除前确认无其它 crate 引用 `wxlike_platform::WalletLedger`（server `dev.rs`/`policy_integration.rs`、ui `ui_commands.rs`/`bridge_wallet_auth.rs` 已在 8.2 列出）。

### 8.4 3B-1b-1 已落地：faucet 切 commerce（commit `707f6f99`）

- `server/src/routes/dev.rs`：`/api/dev/fund` 由旧 `Platform::fund`（`WalletLedger`）改为 `Commerce::sandbox_credit(Money::from_minor(amount, Currency::CNY), business_key)`，真实落入 wxlike-ledger 复式分录；`business_key` 每次唯一，避免同键重放被幂等吞成同一笔。
- `build_app`/`dev_routes` 增 `Arc<wxlike_commerce::Commerce>` 参数并由 `stack/mod.rs` 组合根注入；admin-token 门控、`WXLIKE_DEV_FAUCET=1` 开发开关、单次上限、204 空响应均不变。
- `Platform::user_exists`（`crates/platform/src/domain/users/core.rs`，只读 `users` 表）作为入账前门闸：commerce 会为任意合法 owner 自动建钱包，未知 `user_id` 保持 422，未放宽 `ops_gating` 断言；`server/tests/ops_gating.rs` 新增 `commerce.wallet_balance(&faucet_id, CNY).total_minor == 5` 真实入账证据。

### 8.5 物理删除前必须先解的引用闭包（3B-1b-2，需编译器验证）

本轮侦察确认「盲删 9 文件」会断编译/运行时；以下为蓝图未列明的隐藏耦合，须在同一可编译切片处理：

1. **账户注销资金闸（最硬阻塞）**：`crates/platform/src/domain/repo/account.rs` 的 `lock_wallet_balance`（:71 查 `wallets`）、`lock_unsettled_escrow`（:96 查 `redpackets`，:114 调 `super::wallet::unsettled_escrow`）、`purge_rows`（:420 `DELETE FROM wallets`、:464 清 redpackets memo）被 `domain/account.rs::run_delete_job`（:493-503）调用，并有单测（`repo/account.rs:541-637`、`:1018-1034`）。删 `domain/repo/wallet.rs` 会断 `unsettled_escrow` 编译；删表会让注销闸运行时失效。**正解**：在 platform 定义同步资金闸 trait（platform 不能依赖 commerce，守 `wallet_layering_guard`），由 server 组合根用 `Arc<Commerce>` 实现并注入 account job；或把该闸随 §二 identity PG 化迁走。不得保留查旧空表的假闸。
2. **`repo/wallet_idem.rs` 非钱包专属**：119 行是 `wallet_idem` 与通用 `idempotency` 两表共用的幂等 SQL，被 `domain/idem.rs`（groups/account 通用状态机）`use super::repo::wallet_idem::*` 依赖；**不能删**，可改名 `repo/idem.rs` 并同步 `domain/repo/mod.rs` 与 `domain/idem.rs`。
3. **groups 复用钱包纯函数**：`crates/platform/src/groups.rs:79,135` 调 `crate::domain::wallet::request_hash`；删 `domain/wallet.rs` 前须把 `request_hash`（及仍被引用的 `idem_key`/`wallet_message`/`ensure_conv_postable`）迁到 `domain/idem.rs` 或中性 hash 工具。
4. **`WalletLedger` 剩余消费方**（删 trait 前全部迁移）：`server/tests/policy_integration.rs:8`、`crates/platform/tests/p4_ops.rs:17`、`crates/platform/tests/account_surfaces/main.rs:40`、`ui/src-tauri/tests/ui_commands.rs:9`、`ui/src-tauri/tests/bridge_wallet_auth.rs:25`（ui 为独立 cargo crate，须同片迁移否则其测试编译断）。
5. **HTTP 路由删除联动**：删 `src/wallet.rs`/`src/reconcile.rs` 与 lib.rs merge 后，`tests/security/tests/authorization.rs`（路由清单 + `wallet_balance_ignores_injected_user_id`）、`security/threat-model/authz-matrix.json`（六条 `/api/wallet` 行）、`tests/e2e/run.py`（wallet/faucet/transfer/balance/ledger 套件）必须同片迁到 `/api/v1/commerce/actions/*`，否则 sourceaudit authz 三方核对与 e2e 红；禁止只删测试/加 ignore。
6. **可独立先删的自包含块**：reconcile 栈（`src/reconcile.rs` + `domain/reconcile.rs` + `domain/repo/reconcile.rs`，仅彼此与 lib.rs 导出引用）无账户耦合，可先于 wallet 域删除；wallet 域（`domain/wallet.rs`、`domain/wallet_idem.rs`、`domain/wallet_pg_sweep.rs`、`domain/repo/wallet.rs`、`src/wallet.rs`、`facade/commerce.rs`）受 1/3/4 阻塞，须整体在 3B-1b-2 处理。

### 8.6 3B-1b-2 已落地：platform wallet/reconcile 物理删除（commit `a3844e2e`）

**物理删除（15 文件 / 4546 行，与蓝图 2710+1836 一致）**

- 生产 9 文件 2710 行：`crates/platform/src/{wallet.rs,reconcile.rs}`、`domain/{wallet.rs,reconcile.rs,wallet_pg_sweep.rs,wallet_idem.rs}`、`domain/repo/{wallet.rs,reconcile.rs}`、`facade/commerce.rs`。
- 测试 6 文件 1836 行：`crates/platform/tests/wallet/{main,transfer,redpacket,ledger_auth,idempotency,idem_tx}.rs`。
- 接线清零：`lib.rs`（mod/导出/路由 merge/旧 spawn/`fault_after_debit` 字段）、`domain/mod.rs`、`domain/repo/mod.rs`、`facade/mod.rs`、`db/schema.rs`（wallets/ledger/redpackets/reconcile_runs DDL）、`risk_mw.rs`（两条钱包风控规则 + 映射表两行）、`storage.rs`（PG 快照关键对象/列断言改指存活的 `identity_job`）。

**账户注销资金闸（§8.5-1 闭环，fail-closed）**

- 新增 `crates/platform/src/domain/account_funds.rs`：同步 trait `AccountFundsGate { available_minor, locked_minor }`；`Platform` 默认不注入，`run_delete_job` 缺闸时返回 `Blocked("account funds gate not configured; deletion refused")`，闸查询错误经 `?` 传播、绝不映射成 0。
- `server/src/account_funds_gate.rs`：`CommerceFundsGate(Arc<Commerce>)` 调 `wallet_balance(CNY)` 取 `available_minor`/`locked_minor`；`server/src/stack/mod.rs::assemble_apps` 在 commerce 装配后 `platform.set_account_funds_gate(...)` 真实注入。
- 原断言语义保留：available≠0 → `wallet not empty`；locked≠0 → `redpacket escrow not settled`。`account_surfaces/delete.rs` 用可内部突变的 `FakeFundsGate`（`Mutex<i64>`）保留「首次非零 → job failed/error 含 wallet、moments 与 pref 回滚保留；结清后 `schedule_deletion` 重试 → `run_account_jobs Ok(1)`、moments 清零、共 2 条 delete job」。
- 跨存储原子性：commerce 侧车与 platform 注销事务不共享行锁，3B-1d PG 化前为保守「非零即拒」，强一致冻结（先冻结 commerce 账户再清 platform 行）随 PG 化补齐；trait 文档已注明。

**hash 与共享 SQL（§8.5-2/3）**

- `request_hash` 从已删 `domain/wallet.rs` 迁入 `domain/idem.rs`（`pub(crate)`，sha256 + NUL 分隔 + hex，语义不变），`groups.rs` 两处改引用。
- `domain/repo/wallet_idem.rs` **保留**（wallet_idem 与通用 idempotency 共用 SQL，被 `domain/idem.rs` 依赖），仅更新模块文档头；历史 `wallet_idem_state_lease` 迁移保留在 `storage/migrate/core.rs`（避免破坏 migrator，属 §四 SQLite 终删范围）。

**测试 / 契约 / 调用方迁移（不得只删不迁）**

- `server/tests/policy_integration.rs`：去 `WalletLedger` 播种，静音红包帧改合成 Custom 帧（投递前按发送者裁决）。
- `crates/platform/tests/p4_ops.rs`：删 5 个旧 reconcile/admin 测试（覆盖归 commerce `g06_03`/`g06_04` 与 server commerce audience 测试），去 `WalletLedger`。
- `crates/platform/tests/account_surfaces/{main,export,delete}.rs`：去 `WalletLedger`；export 删旧 ledger 域种子与断言、改断言 platform 导出不再含 `ledger` 键（资金流水归 commerce 测试）；delete 改 FakeFundsGate（见上）。
- `crates/admin/tests/common/mod.rs`：去 `WalletLedger` 与 fund/transfer 种子。
- `tests/security/tests/authorization.rs`：删 `/api/wallet/balance` 匿名 401 条目与 `wallet_balance_ignores_injected_user_id`；IDOR 自域语义由 `server/tests/commerce_actions.rs::balance_and_statement_are_self_scoped_reads` 打真实 Stack 承接（actor 只来自会话令牌）。
- `security/threat-model/authz-matrix.json`：删 6 条 `/api/wallet/*` + 3 条 `/api/admin/reconcile`；sourceaudit authz 三方核对 192=192 PASS。
- `tests/e2e/run.py`：smoke wallet 套件改 `commerce.balance.get`/`statement.page`（faucet 后断言 available minor=1000、流水非空）；reconcile 改 `commerce.reconcile.run`（admin audience，断言 `checked`/`exceptions` 形状）；unauthorized 改 commerce balance 匿名 401；restart 持久化探针改 commerce balance 并去掉旧 reconcile 重启调用。`tests/perf/run.py` 删 `/api/admin/reconcile` 性能探针。
- `crates/platform/tests/schema_snapshot.txt`：删 ledger/reconcile_runs/redpackets/wallets 共 32 列快照（保留 wallet_idem）；`scripts/platform_surface_audit.py` 删 `wallet.rs` 白名单映射。

**门禁（本机禁 cargo build/check/test/clippy/tsc/npm；均为允许的静态门禁）**

- `cargo fmt --all --check` PASS；`cargo metadata --locked --offline`（root、`ui/src-tauri`、`tests/security`）PASS；`git diff --check` PASS。
- 14 项仓库守卫全 PASS：check-contract-authority、check-core-transport、guard_scope、adr28_async_db、dep_graph、wallet_layering、platform_surface_audit、check-ffi-surface、check-lock-policy、check-native-shell、check-tauri-host、quality-gate `--diff --slack 5`、count_unwraps。
- sourceaudit 四查：provenance PASS（4 exempt）、sbom PASS（1456 组件）、advisories PASS（8 条既有 low warn，非本次引入）、authz PASS（matrix 192 / source 192 / test_fns 1860）。

**未决残余（诚实边界，不伪造完成）**

- **3B-1c 客户端 + 嵌入式 admin 调用方迁移（紧随其后，同一分支累积）**：
  - `ui/src-tauri/src/{app_state/wallet.rs,core_bridge/wallet.rs,core_bridge/storage/part1.rs,core_bridge/support/{params,state}.rs}` 与测试 `ui_commands.rs`/`bridge_wallet_auth.rs`/`catalog_drift.rs` 仍引用旧 `/api/wallet` 与 `wxlike_platform::WalletLedger`；本提交后 ui crate 编译面暂红（本机禁编译，交 PR CI），需迁到 `/api/v1/commerce/actions/*` 或最少保留真实 commerce 桥。
  - `apps/desktop-web`（`src/lib/http.ts`、`src/lib/transport/routes-wallet.ts`、`src/win/pages/money/WalletPage.tsx`、`service-wallet-bill.test.tsx`、`src/win/service/commerce.ts`）按契约守卫对齐。
  - **嵌入式 admin crate 旧调用方**（本轮新定位，同为旧路由客户端）：`crates/admin/src/rbac.rs`（`wallet.reconcile` Op + 2 条单测断言）、`crates/admin/src/web.rs`（对账按钮/JS 面板）、`crates/admin/src/read/{model,mod}.rs`（直读已删 `reconcile_runs` 表的 `last_reconcile_run` 仪表盘）、`crates/admin/src/upstream.rs` 测试 3 处路径样例、`crates/admin/tests/d1_read_only.rs` 与 `d3_rbac_mfa/{platform_ops,rbac_matrix,auth_self_service}.rs`（`/api/op/wallet.reconcile` 与 wallet 统计断言）；迁到 `commerce.reconcile.run` 动作或随 #683 adminx 退场删除。
  - 文档 `docs/adminx.md`、`docs/p4-report.md`、`README.md` 仍提旧 reconcile_runs/`/api/admin/reconcile`，随 3B-1c 同步。
- **3B-1d `commerce.db` → 唯一 PG**：commerce/ledger 仍强依赖 rusqlite 侧车，单片无法安全迁 PG，登记为 3B-4 前独立分片（见 §8.2），不伪造 PG 完成。
- 本轮所有 Rust 改动仅经 rg 闭包与源码阅读核实，**无编译器/测试运行验证**；类型/借用/可见性/测试失败以 PR CI 为准。
