# 钱包 / 转账 / 红包：Windows 侧对齐 + 测试 + 收口报告

- 仓库：`/home/user/Doubao/chats/38455306599034882/wt/prefill`（分支 `build/prefill-server`，**无 git 写操作**）
- 本轮范围：`apps/desktop-web/src/win/**`、`server/tests/commerce_actions.rs`（**只追加**）、本报告。
- 红线遵守：**未编辑 `crates/ffi/**`、未跑 bindgen/regenerate、未手改 generated、未碰生产代码、无 git 写操作**；不伪造构建/测试结果。
- 结论一句话：**Windows 侧代码与桌面测试已就绪（tsc exit 0、vitest 8 文件 48/48 通过）；server 4 个新用例已追加但被并行代理的未跟踪文件编译错误阻塞，未能执行（如实标 BLOCKED）；付款码/收款码/银行卡/手机号转账因后端无能力而诚实置灰并写清契约。**

---

## 0. TL;DR 状态

| 项 | 状态 | 证据 |
| --- | --- | --- |
| Windows commerce typed 客户端（10 方法，金额字符串最小单位，无浮点） | ✅ 完成 | `src/win/service/commerce.ts`，`commerce.test.ts` 15 用例 |
| 转账四阶段页（收款人→金额→说明≤60→确认→结果） | ✅ 完成 | `pages/money/TransferFlowPage.tsx`，3 组件测试 |
| 红包发送/领取 + 我的封面 | ✅ 完成 | `RedPacketFlowPage.tsx`、`RedPacketCoversPage.tsx`，4+3 测试 |
| 聊天资金卡（transfer/redpacket） | ✅ 组件完成，**待挂载** | `pages/chat/money-card.tsx`，3 测试；`messages.tsx` 被并行代理占用，未改 |
| 服务页 / 钱包页 / 账单页 / 收支统计页 | ✅ 完成（诚实置灰 + 真实聚合） | `ServicePage.tsx`、`WalletPage.tsx`、`BillPage.tsx`、`BillStatsPage.tsx`、`bill-stats.ts` |
| 付款码 / 收款码 / 转账方式 | ✅ 壳与缺失层完成，**功能 BLOCKED** | `PayCodePage.tsx`、`ReceiveCodePage.tsx`、`TransferMethodPage.tsx`，6 测试 |
| `tsc --noEmit` | ✅ exit 0 | 见 §5.1 |
| `vitest --pool=vmThreads`（新增 money/bill/commerce） | ✅ 8 文件 **48/48** | 见 §5.2 |
| `cargo test -p wxlike-server --test commerce_actions` | ⛔ **BLOCKED（非本代理文件）** | `server/src/history/conv_search.rs:135` E0308，见 §5.3 |
| FFI 28 单测 | ⏸ 上一轮已过；本轮按约束**未重跑**（禁碰 ffi/bindgen） | 见 §5.4 |
| Android 同源对齐（服务/账单/统计/付款码等） | 🟡 PARTIAL | 见 §1.3、§11 |
| 真机 / 整包编译 / 统一 regenerate+verify | ⛔ BLOCKED（无 SDK，父 agent 统一收口） | 见 §11 |

---

## 1. 截图 → 实现对照（6+2 主截图 + 后续设计基准批次）

> 视觉原则：与 Android 同源令牌（`money-theme.ts` 对齐 `WxColor/WxType`：`#07C160` 绿、`#FA5151` 红、`#EEEEEE` 底、`#191919/#7D7D7D/#B2B2B2` 文字、圆角 card12/button6/sheet16、字号 17/15/13/12/34），不引入第二套设计语言；图标统一**细线描边、无实心填充、无渐变底板**。

### 1.1 主任务 6 张（转账/红包/封面）

| # | 参考截图（本地附件） | 设计意图 | Android 实现（既有，本轮未改） | Windows 实现（本轮） | 数据来源 / 真实性 |
| --- | --- | --- | --- | --- | --- |
| 1 | `attachment_1797083497_0`（转账空页：返回/转账给妈妈/¥金额卡/添加说明/绿色转账键） | 收款人 + 金额 + 说明 + 主按钮 | `ui/v2/pages/money/TransferFlowPage.kt` `TransferFlowPage(nav, initialPayeeId)`（:64） | `pages/money/TransferFlowPage.tsx`（pick/entry/confirm/result 四阶段） | 收款人来自会话/`transfer.prepare`；金额字符串最小单位 |
| 2 | `attachment_1797083497_1`（转账页 + 数字键盘，绿键跨右侧） | 自定义键盘、金额输入 | `MoneyUi.kt` `MoneyKeypad`（:116）+ `TransferFlowPage.kt` | `TransferFlowPage.tsx` 内置键盘 + `money-theme.ts` `keypad/key` | 输入仅字符约束 `sanitizeAmountInput`，**不做浮点运算** |
| 3 | `attachment_1797083497_2`（转账说明底部弹层 ≤60 字） | 底部 sheet、字数上限 | `TransferFlowPage.kt` 说明 sheet | `TransferFlowPage.tsx` 说明 sheet（≤60 字，计数） | 说明随 `transfer.prepare/create` 上送 |
| 4 | `attachment_1797083497_3`（发红包：金额/祝福语/封面/塞钱进红包/底部 24h 退款提示） | 红包发送表单 + 退款提示 | `RedPacketFlowPage.kt` `RedPacketFlowPage(nav, convId)`（:62） | `RedPacketFlowPage.tsx` `SendMode` | 总额/个数/祝福/封面走 `redpacket.create`；24h 退款为文案提示 |
| 5 | `attachment_1797083497_4`（我的红包封面：制作/领封面/默认/已失效灰显） | 封面列表、默认、领取空态、失效灰显 | `RedPacketCoverPage.kt` `RedPacketCoverPage(nav)`（:71） | `RedPacketCoversPage.tsx` | 封面白名单后端仅 `default`（`config.rs`）；未知非空 cover_id 后端 400 |
| 6 | `attachment_1797083497_5`（相册选择 action sheet：从相册中选择/取消） | 相册 action sheet | `RedPacketCoverPage.kt` | `RedPacketCoversPage.tsx`（`URL.createObjectURL` 本地预览） | **仅本地预览**；明确「暂不支持跨端保存」，无上传 action |

### 1.2 聊天 2 张（资金卡挂载上下文）

| # | 参考截图 | 设计意图 | Android | Windows |
| --- | --- | --- | --- | --- |
| 7 | `attachment_1797084116_0`（聊天页上下文：链接卡 + 底部输入栏 +） | 历史消息中出现转账/红包卡片 | `MoneyCards.kt` `MoneyChatCard(kind, text, repository)`（:51），挂于 `ui/chat/ChatScreen.kt` | `pages/chat/money-card.tsx` `MoneyChatCard` / `MoneyChatCardFallback`（待挂载，见 §10） |
| 8 | `attachment_1797084285_0`（聊天输入栏特写） | 输入栏旁的资金入口上下文 | 同上 | 组件只负责卡片渲染，不占输入栏 |

资金卡状态覆盖：转账 **待收款/已收款/已拒绝/已过期**；红包 **待领/已领完（depleted）**。领取金额只取 `redpacket.claim` 返回的 `amount.minor`，不本地推算。

### 1.3 后续并入的设计基准批次

| 批次 | 截图 | 设计意图 | Windows 实现 | Android 现状 |
| --- | --- | --- | --- | --- |
| 服务/钱包/账单 | `attachment_1797088373_0` 服务页 | 绿顶卡（收付款/钱包）+ 白卡 4 列细线图标分组 | `ServicePage.tsx` | 🟡 `WalletPage.kt` 已存在（:54）；**ServicePage 未新增** |
| 服务/钱包/账单 | `attachment_1797088373_1` 钱包页 | 白底分组列表、灰带分隔、24dp 细线图标 + 右侧值/chevron | `WalletPage.tsx` | `WalletPage.kt`（既有，本轮未改） |
| 服务/钱包/账单 | `attachment_1797088373_2` 账单页 | 浅灰胶囊筛选/查找、月份汇总、40–44dp 圆形图标行、支出黑/收入橙、内缩分隔线 | `BillPage.tsx` | ❌ 未新增 |
| 收支统计 | `attachment_1797088439_0` 月账单 | 绿头月/年切换、期间、支出/收入/其他分段、共 N 笔合计、近 6 月柱图、当月构成 | `BillStatsPage.tsx` + `bill-stats.ts` | ❌ 未新增 |
| 收支统计 | `attachment_1797088439_1` 年账单 | 年账单支出构成：细线图标 + 分类名 + 占比条 + 金额 + chevron | `BillStatsPage.tsx` | ❌ 未新增 |
| 付款码/收款码/转账方式 | `attachment_1797089335_0` 二维码收款 | 品牌黄底白卡、真实脱敏姓名/头像/可扫码、收款设置/保存/更多、经营码/官方码牌 | `ReceiveCodePage.tsx`（**无 ticket，显式占位 + 置灰**） | ❌ 未新增 |
| 付款码/收款码/转账方式 | `attachment_1797089335_1` 转账方式 | 白底绿色细线图标，银行卡/手机号两入口 + 底部手机号收款设置 | `TransferMethodPage.tsx`（**缺失能力层**） | ❌ 未新增 |
| 付款码/收款码/转账方式 | `attachment_1797089335_2` 付款码（实拍旋转图） | 绿卡白码区、条码+二维码、优先付款方式（零钱）、刷新/更多 | `PayCodePage.tsx`（**无 token，显式占位 + 禁用刷新**） | ❌ 未新增 |

> 末尾另收到两批共 **21 张**参考图（`attachment_1797089869_0..9` 10 张、`attachment_1797090306_0..10` 11 张），**未附文字指令**，本轮未读取/未据此实现；待父 agent 明确页面与约束后并入（见 §13）。

---

## 2. 本轮代码产物清单（均在 worktree 内）

### 2.1 新增 Windows 文件（`apps/desktop-web/src/win/`）

- `service/commerce.ts`：冻结协议 `CoreClient.call` 之上的 typed `CommerceClient`（10 方法）+ 纯函数（`asMoney / yuanToMinor / minorToYuan / isPositiveMinor / formatMoney / newCommerceIdempotencyKey / peerUserIdFromConv / transferStatusText / redpacketStatusText / commerceErrorText`）。**金额全程字符串最小单位，不引入浮点。**
- `service/bill-stats.ts`：`parseEpochMs / classifyDirection（按 ledger 带符号 amount）/ classifyCategory（memo 启发式，未知归 other）/ toBillRow / aggregateRows（BigInt）/ ratioBp / barWidthPct / lastNMonths / fetchAllStatement（游标分页 + scope 标注）`。
- `pages/money/money-theme.ts`：与 Android 同源颜色/字号/圆角/样式 + `sanitizeAmountInput`。
- `pages/money/TransferFlowPage.tsx`、`RedPacketFlowPage.tsx`、`RedPacketCoversPage.tsx`、`WalletPage.tsx`、`ServicePage.tsx`、`BillPage.tsx`、`BillStatsPage.tsx`、`PayCodePage.tsx`、`ReceiveCodePage.tsx`、`TransferMethodPage.tsx`。
- `pages/chat/money-card.tsx`：聊天资金卡组件（**未挂载**）。
- 测试：`service/commerce.test.ts`（15）、`service/bill-stats.test.ts`（10）、`pages/money/transfer-flow.test.tsx`（3）、`redpacket-flow.test.tsx`（4）、`covers.test.tsx`（3）、`service-wallet-bill.test.tsx`（4）、`paycode-receive-transfer-method.test.tsx`（6）、`pages/chat/money-card.test.tsx`（3）。

### 2.2 修改文件

- `src/win/service/index.ts`：纯追加 commerce barrel 导出（未改既有导出）。
- `server/tests/commerce_actions.rs`：**仅在文件末尾 `_unused_ports_marker` 前追加 4 个 `#[tokio::test]`**（见 §5.3），未改任何既有用例。

### 2.3 明确未触碰

- `crates/ffi/**`（含 `types.rs/client/commerce.rs`）、generated 绑定、`scripts/regenerate.sh`、`verify-bindings.mjs`：**未编辑、未运行**。
- `src/lib/core-transport.ts`、`src/shell/core-contract.ts`、`src/lib/domain-registry.ts`（守卫文件）：未改。
- `src/win/service/app-service.ts`（并行代理 19:01 改过）：未改。
- `src/win/pages/chat/messages.tsx`（git 状态 `M`，聊天代理占用）：未改，仅在报告写挂载点。
- `server/src/history/conv_search.rs`（并行代理未跟踪文件）：未改。

---

## 3. FFI 对照表（Android Kotlin ↔ Rust FFI ↔ Windows CommerceClient）

Rust FFI 资金域 9 个 Record（`crates/ffi/src/types.rs`）：`FfiWalletBalance / FfiStatementEntry / FfiStatementPage / FfiTransferDraft / FfiTransfer / FfiRedPacket / FfiRedPacketClaim / FfiRedPacketClaimView / FfiRedPacketDetail`。

| # | Rust FFI 方法（`crates/ffi/src/client/commerce.rs`） | 后端 action（`commerce/src/http.rs` dispatch） | Windows `CommerceClient`（`service/commerce.ts`） | 语义 |
| --- | --- | --- | --- | --- |
| 1 | `wallet_balance()` (:45) | `balance.get` | `walletBalance(currency)` (:425) | 余额（total/available/locked，money 对象） |
| 2 | `wallet_statement(before, limit)` (:62) | `statement.page` | `walletStatement(before, limit, currency)` (:435) | 流水游标分页 |
| 3 | `transfer_prepare(...)` (:102) | `transfer.prepare` | `transferPrepare(payeeId, amountMinor, memo)` (:446) | 生成 draft + confirmation_token |
| 4 | `transfer_create(...)` (:138) | `transfer.create` | `transferCreate(draft, confirmationToken, idempotencyKey)` (:455) | 原样回传 draft/token/幂等键 |
| 5 | `transfer_accept(id)` (:170) | `transfer.accept` | `transferAccept(transferId)` (:476) | 收款人收款 |
| 6 | `transfer_reject(id)` (:175) | `transfer.reject` | `transferReject(transferId)` (:483) | 收款人拒绝 |
| 7 | `transfer_get(id)` (:180) | `transfer.get` | `transferGet(transferId)` (:490) | 查询转账状态 |
| 8 | `red_packet_create(...)` (:201) | `redpacket.create` | `redPacketCreate(...)` (:497) | 发红包（扁平返回） |
| 9 | `red_packet_get(id)` (:229) | `redpacket.get` | `redPacketGet(packetId)` (:521) | 红包详情 + claims |
| 10 | `red_packet_claim(id)` (:241) | `redpacket.claim` | `redPacketClaim(packetId)` (:528) | 领取（金额只取返回） |

> 命名差异说明：Windows 壳冻结协议出口是 `src/win/service/core-client.ts` 的 `CoreClient.call<T>(actionId, params, opts?)`（**实际路径在 `src/win/service/` 下，非任务字面的 `src/win/core-client.ts`**）。本轮**不改冻结接口**，而是在其上新建 `commerce.ts` 包装 typed 客户端；actionId 采用后端 `http.rs` 真实分发的 commerce 标签（`balance.get` 等），与 Android FFI 一一对应。生产宿主需把这些 action 路由到 `/api/v1/commerce/actions/{action}`（见 §11 BLOCKED-桥接）。

---

## 4. 错误码映射（以 `crates/features/commerce/src/http.rs` 与 `error.rs` 为准）

错误体仅 `{"error":"LABEL"}`，HTTP 状态映射：

| 后端 LABEL | HTTP | Windows `commerceErrorText` 归一方向 | 典型场景 |
| --- | --- | --- | --- |
| `BAD_INPUT` / `AMOUNT_TOO_LARGE` | 400 | 参数/金额不合法 | 金额对象形态错误、超上限 |
| `UNAUTHORIZED` / `INVALID_SIGNATURE` | 401 | 未登录/签名失效 | 会话过期 |
| `FORBIDDEN` | 403 | 无权操作该资金 | 非收款人 accept/reject、非群成员领红包 |
| `NOT_FOUND` | 404 | 不存在 | 转账/红包 id 错误 |
| `CONFLICT` / `IDEMPOTENCY_CONFLICT` / `REPLAY` / `INSUFFICIENT_FUNDS` | 409 | 冲突/幂等重放/余额不足 | 同键重放、余额不足、**红包领完 `depleted`（"red packet is empty"）** |
| `EXPIRED` | 410 | 已过期 | 转账/红包过期、付款码过期（未来） |
| `PROVIDER_TIMEOUT` | 504 | 支付供应商超时 | 外部支付通道 |
| `PROVIDER_UNAVAILABLE` / `PROVIDER_REJECTED` / `MEMBERSHIP_UNAVAILABLE` / `PROVIDER_NOT_CONFIGURED` | 502 | 通道不可用/未配置 | 沙箱外供应商缺失 |
| `INTERNAL` | 500 | 服务内部错误 | 兜底 |

关键语义：
- 金额请求必须是对象形态 `{"minor":"3000","currency":"CNY"}`；裸字符串按「元」解析会差 100 倍。
- `statement.page` 请求 `cursor` 为 JSON number、`limit`；响应 `next_cursor` 为 string|null。
- `transfer.prepare` 返回 `{draft:{...confirmation_token}}`；`create/accept/reject/get` 返回 `{transfer:{...}}`。
- `redpacket.create/get` 为**扁平结构**（顶层即 packet 字段，无 `packet` 嵌套）；`claim` 返回 `{packet_id, amount:{minor,currency}, claimed_at}`。
- 红包领完状态字符串是 **`depleted`**（`redpackets.rs` 领完抛 `CommerceError::Conflict("red packet is empty")` → 409），不是 `claimed`；过期为 410。
- 封面沙箱白名单仅 `["default"]`（`config.rs`）；空 `cover_id` 允许，未知非空值 400。

---

## 5. 真实测试输出

### 5.1 desktop `tsc --noEmit`

命令（`apps/desktop-web`）：`npx tsc --noEmit`

```
TSC_FINAL_EXIT=0
```

过程中曾报 3 个错误并已修复：`RedPacketFlowPage` 的 `SendMode` 未接收受控 `coverId`、`setCoverId` 未使用、`bill-stats.ts` 未使用变量 `capped`；修复后两次复跑均 exit 0（最终一次 `TSC_FINAL_EXIT=0`，无输出）。

### 5.2 desktop `vitest --pool=vmThreads`（新增 money/bill/commerce）

终跑命令（8 个文件，`--pool=vmThreads`；本机 forks/threads 会 60s 握手超时，故固定 vmThreads）：

```
npx vitest run --pool=vmThreads \
  src/win/service/commerce.test.ts \
  src/win/service/bill-stats.test.ts \
  src/win/pages/money/transfer-flow.test.tsx \
  src/win/pages/money/redpacket-flow.test.tsx \
  src/win/pages/money/covers.test.tsx \
  src/win/pages/money/service-wallet-bill.test.tsx \
  src/win/pages/money/paycode-receive-transfer-method.test.tsx \
  src/win/pages/chat/money-card.test.tsx
```

**终跑真实输出（2026-12-12 23:51，日志 `agents/s_000BkaEGUZx/vitest-money-final.log`）：**

```
 ✓ src/win/pages/money/covers.test.tsx (3 tests) 543ms
 ✓ src/win/pages/money/paycode-receive-transfer-method.test.tsx (6 tests) 426ms
 ✓ src/win/pages/money/service-wallet-bill.test.tsx (4 tests) 513ms
 ✓ src/win/pages/money/transfer-flow.test.tsx (3 tests) 265ms
 ✓ src/win/pages/money/redpacket-flow.test.tsx (4 tests) 110ms
 ✓ src/win/pages/chat/money-card.test.tsx (3 tests) 60ms
 ✓ src/win/service/commerce.test.ts (15 tests) 20ms
 ✓ src/win/service/bill-stats.test.ts (10 tests) 15ms

 Test Files  8 passed (8)
      Tests  48 passed (48)
   Duration  213.35s
```

修复过程（如实记录，非一次通过）：首次 8 文件跑为 **47 passed / 1 failed**，唯一失败是 `redpacket-flow.test.tsx > 发送 > create 成功后展示服务端返回总额`——受控 `coverId` 缺省时向 `redPacketCreate` 传了 `undefined`，而测试期望默认封面空串 `""`。修复为调用处 `coverId ?? ""`（`RedPacketFlowPage.tsx`），单独复跑该文件 **4/4 通过**，随后全量终跑 48/48。

覆盖要点：
- commerce 纯函数 6 + 客户端契约 7 + 错误归一 2（共 15）；
- bill-stats 方向/分类/BigInt 聚合/除零/柱缩放/期间过滤/分页范围（10）；
- 转账：prepare 驱动确认页、create 重试复用同一 idem key、余额不足禁用并显真实余额、自转拦截（3）；
- 红包：发送成功总额、缺 conversationId 禁用、领取金额只来自 claim、领完禁用（4）；
- 封面：默认/空态/失效灰显/相册本地预览（3）；
- 服务/钱包/统计：真实余额、无后端置灰不造假收益率、统计聚合与空态（4）；
- 付款码/收款码/转账方式：无假码（无 canvas/img）、余额真实、脱敏、缺失层（6）；
- 聊天资金卡：待收款/已收款/已拒绝/已过期/红包待领/已领完（3）。

### 5.3 server `cargo test -p wxlike-server --test commerce_actions` —— ⛔ BLOCKED（非本代理文件）

命令（独立 target，避免与其它代理抢锁）：

```
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/home/user/.cargo-targets/prefill-wallet
export TMPDIR=/home/user/.tmp-cargo
export OPENSSL_NO_VENDOR=1
cargo test -p wxlike-server --test commerce_actions
```

**两次运行（task-44 全量编译、task-55 暖缓存重试）均在编译 `wxlike-server` lib 时失败，真实输出：**

```
error[E0308]: mismatched types
   --> server/src/history/conv_search.rs:135:33
    |
135 |                     sent_at_ms: row.envelope.sent_at_ms,
    |                                 ^^^^^^^^^^^^^^^^^^^^^^^ expected `i64`, found `u64`

For more information about this error, try `rustc --explain E0308`.
error: could not compile `wxlike-server` (lib) due to 1 previous error
warning: build failed, waiting for other jobs to finish...
```

判定：
- 出错文件 `server/src/history/conv_search.rs` 在 `git status` 中为 **未跟踪（`??`）**，属于**另一个代理的历史搜索功能 WIP**（同目录还有未跟踪的 `server/tests/conv_search_api.rs`）；本代理只追加了 `server/tests/commerce_actions.rs`，**未编辑 `server/src/**`**。
- 集成测试 `--test commerce_actions` 依赖 `wxlike-server` lib，lib 编译失败导致测试二进制无法构建，因此**我追加的 4 个用例本轮未能执行，不能声称通过**。
- 我**没有越权修改**该文件。建议其 owner 修复（二选一）：`sent_at_ms: row.envelope.sent_at_ms as i64`，或将 `ConvSearchItem.sent_at_ms` 字段改为 `u64`（并核对下游序列化/排序口径）。修复后用同一命令重跑即可。
- 备注：后台命令经 `| tee` 管道，任务退出码为 tee 的 0，**不代表 cargo 成功**；以日志中的 `error: could not compile` 为准。

已追加的 4 个用例（`server/tests/commerce_actions.rs`，行号为当前磁盘位置，仅追加、未改既有）：

1. `transfer_create_same_idempotency_key_replays_and_freezes_once`（:1288）：同 `idempotency_key` 两次 create 返回同一 `transfer_id`，`locked` 恒为 3000、`available` 恒为 97000（只冻结一次，幂等回放）。
2. `transfer_create_insufficient_funds_does_not_freeze`（:1349）：余额不足返回 409 `INSUFFICIENT_FUNDS`，`total/locked` 不增加。
3. `transfer_accept_by_non_payee_403_and_keeps_pending`（:1388）：非收款人 accept 返回 403，收款人 `transfer.get` 仍为 `pending`。
4. `redpacket_claim_after_depleted_by_second_member_returns_409`（:1442）：`count=1`，A 领走后合法成员 B 再领返回 409 `CONFLICT`，`redpacket.get` 状态 `depleted`、`claims` 长度 1。

> 这些用例按既有 `commerce_actions.rs` 的 testkit/辅助函数风格编写，静态上与既有覆盖一致；**执行结果待 §12 第 1 项解除阻塞后补贴**。

### 5.4 FFI 28 单测（上一轮可信状态，本轮未重跑）

父 agent 已确认 Rust 侧 28 个 FFI 单测通过。本轮按明确约束**未触碰 `crates/ffi`、未跑 bindgen/regenerate**，故不重复执行、不伪造新输出；待父 agent 在 translation/voice 两代理 FFI 编辑结束后统一 `regenerate.sh debug` + `verify-bindings.mjs --check-exports` + `:app:compileDebugKotlin` 收口。

---

## 6. 微信式行为核对（逐条结论）

1. **转账确认页的收款人/金额是否来自 `transfer.prepare` 返回值？**
   ✅ 是。`TransferFlowPage` 确认阶段只渲染 `prepare` 返回的 `draft.payee_id / draft.amount / draft.memo / confirmation_token`，本地输入仅用于发起 prepare，不直接作为确认页金额；组件测试「prepare 驱动确认页」断言确认页展示服务端 draft。Android 侧同构（`TransferFlowPage.kt`）。

2. **重复点击"转账"是否复用同一 `idempotency_key` 而不是新键？**
   ✅ 是。`TransferFlowPage` 在首次提交时生成一次 `createKey`（`newCommerceIdempotencyKey`），重试/重复点击复用同一键；组件测试「create 重试复用同一 idem key」断言 `transferCreate` 两次入参键相同。后端 `transfers.rs` 对同 key + 同摘要走 `store::replay` 幂等回放、不二次冻结。

3. **红包金额是否只来自 `redpacket.claim` 返回？**
   ✅ 是。领取态 `ClaimMode` 不提供金额输入，只渲染 `redPacketClaim` 返回的 `amount.minor`；组件测试「领取金额只来自 claim 返回」覆盖。发送态总额来自 `redpacket.create` 返回，不前端累加。

4. **余额不足时按钮是否真的禁用且给出真实余额？**
   ✅ 是（前端体验层 + 后端权威兜底）。`TransferFlowPage` 用 `walletBalance.available`（真实接口）与输入金额比较，超额时主按钮 `disabled` 并展示真实可用余额（测试断言显 `¥1.00` 场景）；即使绕过前端，后端 `transfer.create` 仍以 409 `INSUFFICIENT_FUNDS` 拒绝且不冻结（§5.3 用例 2）。

5. **封面白名单只有 `default` 时，"制作我的封面"是否只本地预览并明确"暂不支持跨端保存"？**
   ✅ 是。`RedPacketCoversPage` 相册选择后用 `URL.createObjectURL` 做本地预览，不发起上传；保存/跨端按钮禁用并标注「暂不支持跨端保存」；后端 `config.rs` 白名单仅 `["default"]`，未知 cover_id 会被 400 拒绝。组件测试覆盖默认/空态/失效灰显/本地预览。

---

## 7. 服务 / 钱包 / 账单 视觉基准对照（设计意图 → 实现做法 → 数据是否真实来源）

| 基准设计意图（截图） | 本轮实现做法（Windows） | 数据真实性 |
| --- | --- | --- |
| **服务页**：顶部绿色大卡（收付款/钱包），下方白卡分组（金融理财/生活服务/交通出行/购物消费），细线彩色图标 24–28dp、标签居中、4 列网格、轻圆角留白（`attachment_1797088373_0`） | `ServicePage.tsx`：绿色顶卡；「钱包」走真实 `walletBalance`，「收付款」因无 paycode 能力置灰；四组白卡 4 列 `lucide-react` 细线图标（`strokeWidth≈1.7`，无实心/渐变底板）；无后端入口点击弹「未接入」notice，**不点亮假跳转** | 钱包余额**真实接口**；失败显「余额不可用」，**绝不照图填 ¥29.72**。金融/生活/交通/购物二级入口大多无后端，统一诚实置灰 + 「未接入」（PARTIAL：入口骨架在，二级能力缺） |
| **钱包页**：白底分组列表、组间灰带；每行 24dp 细线彩图标 + 标题 + 右侧数值/chevron；零钱/零钱通/银行卡/亲属卡一组，支付分/支付设置/身份信息/客服中心一组（`attachment_1797088373_1`） | `WalletPage.tsx`：白底分组 + 灰带分隔；「零钱」右侧真实 `available`（`walletBalance`），点击进账单；转账/红包为已接入入口；零钱通/银行卡/亲属卡/支付分/支付设置/身份信息/客服中心全部 `disabled` 并标「未接入」 | 零钱**真实**；**零钱通收益率 1.01% 无接口，坚决不展示百分比**；银行卡/亲属卡等无能力不造假数值。测试断言不出现 `1.01%` 且零钱通禁用 |
| **账单页**：顶部浅灰胶囊筛选/查找交易；月份标题 + 收支汇总；行左 40–44dp 圆形彩色图标，中标题/时间，右金额（支出黑/收入橙）；分隔线内缩（`attachment_1797088373_2`） | `BillPage.tsx`：浅灰胶囊「筛选交易（全部/支出/收入/其他）」+ 查找输入 + 收支统计入口；按月分组，月汇总由真实行 `aggregateRows` 聚合；行左 42dp 浅底圆形细线图标（`categoryIcon`），支出 `-¥` 黑、收入 `+¥` 橙；分隔线 `marginLeft` 内缩；顶部 scope banner 标注拉取页数/条数/是否全量 | 流水来自 `statement.page` 游标分页；**月汇总由真实流水 BigInt 聚合，非写死**；方向按 ledger 带符号 `amount` 判定（正收入/负支出）；无 `type/category` 字段，分类为 memo 启发式、未知归「其他」（PARTIAL，见 §8、§11） |

> Android 侧：`WalletPage.kt` 已存在（`:54`），但服务页四列网格、账单页、收支统计页本轮未在 Android 新增（无 SDK 无法编译验证，避免向父 agent 的统一编译引入未验证 Kotlin）；Windows 已按同源令牌实现，Android 对齐列为下一步（§12）。

---

## 8. 收支统计：设计意图 → 实现做法 → 数据来源与聚合口径 → 边界

### 8.1 设计意图（`attachment_1797088439_0` 月账单 / `_1` 年账单）

- 顶部绿色头图：月账单/年账单切换（下划线）、期间选择（年月/年份）、支出/收入/其他分段；下方「共 N 笔，合计 ¥X」。
- 白色内容区：月账单「每月支出对比」近 6 个月柱状图（当前月深绿、其它浅绿，柱顶金额、柱底月份）+ 当月支出构成；年账单「支出构成」分类行（细线图标 + 分类名 + 横向占比条 + 金额 + chevron）。

### 8.2 实现做法（`BillStatsPage.tsx` + `service/bill-stats.ts`）

- 月/年切换、支出/收入/其他分段、期间 `<select>` 全部基于已拉取真实行 `useMemo` 重算；期间选项动态来自数据中的 `monthKey/yearKey`，默认选最新期间，**不写死「2026年10月 / 901.41 / 14笔」**。
- 「共 N 笔、合计 ¥X」取 `aggregateRows(rows,{period,direction})` 的 `count` 与对应方向 `*Minor`。
- 月柱图：`lastNMonths(monthly,6)` 取近 6 个真实月份；柱高由 `barWidthPct(value,max)` 按真实最大值缩放，当前期间深绿 `#07C160`、其余 `rgba(7,193,96,.28)`；柱顶金额、柱底月份。
- 分类构成：`categories` 行 = 细线图标 + 分类名 + 占比条（`ratioBp/100%` 宽度）+ 金额；年账单同组件按年过滤。

### 8.3 数据来源与聚合口径

- 来源：`statement.page` 游标分页（`fetchAllStatement(client,{maxPages:20,pageLimit:100})`），**客户端聚合**（后端当前只有明细、无聚合 action）。
- 金额：全程 `BigInt` 整数分累加（`aggregateRows`），仅展示时 `minorToYuan` 格式化，**禁止浮点累加**。
- 方向：按 ledger 分录 `amount.minor` 符号（`crates/ledger/src/model.rs:442` 注释：正数贷记=收入，负数借记=支出）；`other` 用于零金额/无法判定。
- 分类：服务端 statement **无 type/category 字段**，按 memo 关键词启发式（微信红包/转账/消费支出/退款/收入），**未命中归「其他」，不猜**。
- 占比：`ratioBp = 分类金额 * 10000 / 同方向合计`（基点整数）；合计为 0 时不做除零，分类区显示「该期间暂无数据」。
- 柱图：按真实 `maxExpenseMinor/maxIncomeMinor` 缩放；全 0 不画假高度（最小 2–4px 占位仅为可见性，柱顶不显示金额）。

### 8.4 边界（0 值 / 除零 / 单页上限 / 时区）

- **0 值**：无数据显示 `stats-empty` 空态，不放假柱、假占比；某方向合计 0 时该方向分类为空。
- **除零**：`ratioBp` 与柱缩放均先判 `total>0n / max>0n`，否则返回 0，不产生 `Infinity/NaN`。
- **单页/分页上限**：`FetchScope{pages,fetched,complete,capped,maxPages,pageLimit}` 显式标注；达到 `maxPages` 时 banner 明示「仅为最近一批流水，不代表全量」，**不拿一页冒充全月/全年**。
- **时区口径（当前客户端）**：`parseEpochMs` 用 `Date` 本地时区（运行环境 Asia/Shanghai）取 `YYYY-MM`；**诚实标注：客户端本地时区聚合在跨时区/服务端统一口径前可能与账单自然月存在边界偏差**。建议服务端聚合接口统一 Asia/Shanghai 自然月/年（契约见 §12 第 6 项）。
- **切换即重查/重算**：月/年、方向、期间切换均在已拉取行上重算；若未来改为服务端聚合，切换必须重新请求真实接口，禁止本地 mock 补。

---

## 9. 收款码 / 付款码 / 转账方式：能力现状 → 实现范围 → 安全处理 → BLOCKED 契约

### 9.1 后端能力审计（已读磁盘，非臆测）

审计 `crates/features/commerce/src/http.rs` 全量 action 分发表（:20–69）、`payments/mod.rs`、`payments/intents.rs`、`cards.rs`、`settlement/*`、`server/src/commerce_mount.rs`：

- **存在但不能冒充的能力**：
  - `payment.create` → 返回 `{intent, ticket}`，是**带金额 + 收款方**的订单支付 intent（`payments/intents.rs` 的 HMAC 一次性票据，`pay_with_ticket` 核销），语义是「指定这笔订单」，**不是**商户扫码的无金额动态付款码。
  - `payment.qr.pay` / `payment.refresh`：凭 ticket 支付/刷新订单 intent，非付款码 token。
  - `entitlement.barcode`（`http.rs:62/703`）：会员卡/权益条码 `{format,value}`，不是钱包付款码。
  - `card.bind/list/unbind`（`cards.rs`）：只保存供应商令牌与掩码卡（明确不落 PAN/CVV），服务充值/提现，**不构成向他人银行卡转账通道**。
- **确认缺失**：无 `paycode.issue` / `paycode.refresh`；无 `qrcode.personal` / `collection.code`；无手机号→用户解析与手机号收款设置；无银行卡转账 action。

### 9.2 本轮实现范围（能做真的先做真）

- **付款码 `PayCodePage.tsx`**：绿色头图 + 白色码区布局；无真实 token 时码区显示「未接入支付码服务」虚线占位（`data-testid=paycode-placeholder`），**不画任何静态条码/二维码（测试断言 `document.querySelectorAll('canvas,img').length===0`）**；「优先付款方式 · 零钱」余额来自真实 `walletBalance`；「刷新付款码」「更改」在服务接入前 `disabled` 并带 title 说明；失败显真实错误。
- **二维码收款 `ReceiveCodePage.tsx`**：品牌黄底白卡；姓名经 `maskDisplayName` 脱敏（保留首/末字，如 `Bear博 → Be**博`，纯函数有单测），头像仅在宿主注入真实 URL 时渲染 `<img>`，缺失显示空态占位（**不照图填 Bear(**博)**）；码区无 ticket 时显式占位，**不画假码**（码中央头像/绿勾必须叠在真实可扫码上，当前无码故不渲染装饰）；收款设置/保存收款码/更多设置全部禁用；经营收款码、官方收款码牌、收款小账本诚实置灰。
- **转账方式 `TransferMethodPage.tsx`**：白底绿色细线图标两入口（向银行卡/向手机号）+ 底部手机号收款设置；点击只弹出「缺失能力层」sheet，说明缺什么 + 所需契约（§9.4），**不进入任何造假成功表单**；测试断言无「转账成功」。

### 9.3 安全处理

- 付款码/收款码 token **只允许内存短暂持有**：不写日志、不写 `localStorage`/sessionStorage、不做明文持久化；本轮前端根本不签发/不缓存 token（无该 action）。
- 截图/日志按现有安全策略脱敏；报告不回显任何密钥/token。
- 头像/姓名来自真实账户注入，缺失即空态，不使用示例个人信息。
- 未来 token 过期/刷新后旧码必须由服务端拒绝（410/401/409），前端不自行延长有效期。

### 9.4 BLOCKED 契约（需服务端补齐，前端再接真）

- **`paycode.issue`**：入参 `{currency?, amount_minor?（线下付款码通常无金额，商户扫码后下单）, payment_method:"balance"|card_id, idempotency_key}`；出参 `{paycode_id, barcode_value, qr_value, expires_at, ttl_seconds, refresh_token?}`；语义：动态码短 TTL（建议 60s 级）、一次性/可刷新、刷新即作废旧码、设备/频率/限额风控；token 不落日志与明文持久化。
- **`paycode.refresh`**：入参 `{paycode_id, refresh_token}`；出参同 issue 新码；过期/篡改/重放分别 410/401/409。
- **`qrcode.personal`**：入参 `{currency?, display_name?}`；出参 `{code_id, qr_value, expires_at?, avatar_url?, status}`；码内容为服务端签名 ticket（含用户 id），可刷新/可过期；头像与绿色勾由客户端叠加在真实码图上；「保存到相册」需真实码图生成 + 系统相册权限（当前 BLOCKED）。
- **银行卡转账**：`bank.transfer.prepare/create`（收款方姓名/卡号掩码或卡 token、金额 minor 字符串、币种、幂等键；出参 transfer_id/状态/预计到账；风控限额与错误码映射）。
- **手机号转账/收款设置**：`contact.resolveByPhone`（phone → user_id/脱敏昵称/头像，含隐私同意）+ `transfer.prepare` 支持 phone 收款方；`phone.receive.set/get`（验证码校验、开关、脱敏手机号、撤回）。

> 功能验收口径（与父 agent 一致）：不是看页面像不像，而是二维码/条码内容是否来自服务端签发 ticket、刷新是否真换码、过期是否拒绝、失败是否有真实错误——当前四项均因后端缺失而 **BLOCKED**，前端只交付诚实壳与交互骨架。

---

## 10. Windows 待挂载项（精确文件 / 行，供后续接线）

1. **Shell 路由**：`apps/desktop-web/src/win/main.tsx` 内容 switch 在 **153–166 行**（`top === "chats"|"contacts"|"favorites"|"discover"|"settings"`，默认落到 `<ChatContent/>`）。需新增 `top === "money"` 分支（或按 `route.params.get("page")` 分发到 `TransferFlowPage / RedPacketFlowPage / RedPacketCoversPage / WalletPage / ServicePage / BillPage / BillStatsPage / PayCodePage / ReceiveCodePage / TransferMethodPage`），并在文件头 import；`src/win/router.ts` 同步 hash 路由。**本轮未改 main.tsx（避免与壳路由并行改动冲突）。**
2. **聊天资金卡挂载点（被并行代理占用，未改）**：`apps/desktop-web/src/win/pages/chat/messages.tsx` 气泡正文分支在 **494–502 行**（`m.body.kind === "image"|"voice"|"file"` 三元，否则文本）。待 chat 代理定稿后，在最前加：
   ```tsx
   {(m.body.kind === "transfer" || m.body.kind === "redpacket") && (
     <MoneyChatCard kind={m.body.kind} text={m.body.text ?? ""} repository={...} />
   )}
   ```
   组件已在 `pages/chat/money-card.tsx` 就绪（含 `MoneyChatCardFallback`）。`messages.tsx` 当前 git 状态为 `M`（chat 代理修改中），故本轮只交付组件 + 本挂载说明。
3. **入口接线**：`ServicePage`（钱包/站内转账/红包/收付款）、`WalletPage`（零钱→`BillPage`、转账/红包）、`BillPage`（右上→`BillStatsPage`）的 `onOpen*` 回调需由 main/router 注入；`ReceiveCodePage` 的 `account` 需宿主从 `identity.session.projection` 或 `relations.profile` 注入真实姓名/头像。
4. **commerce action 桥接（BLOCKED，守卫文件勿手改）**：`src/lib/core-transport.ts` 的 `WALLET_ROUTES`（约 300–379 行）当前把粗粒度 `wallet.balance.get / wallet.ledger.page / wallet.transfer / wallet.redpacket.*` 桥到 `/api/wallet/*` 并做投影（`balance{balance_minor}→{balance}`、`claim{amount_minor}→{amount}`）；而新 `CommerceClient` 调用的是 commerce 标签（`balance.get / statement.page / transfer.* / redpacket.*`）。需由桥接 owner 在 `core-transport.ts` + `core-contract.ts` ACTIONS + `domain-registry.ts`（wallet featureDir=commerce，约 :147）一致注册并通过 `scripts/check-core-transport.mjs` 守卫；**本轮按约束未改这三个守卫文件**。
5. **资金卡消息落库**：聊天 `kind=transfer|redpacket` 消息体与卡片字段（transfer_id/packet_id/状态/金额）需服务端消息类型与历史接口支持（见 §11）。

---

## 11. BLOCKED 清单（本轮不伪造完成）

1. **外部支付通道**：充值/提现/收付款/银行卡转账/手机号转账——无供应商/通道/手机号解析（§9.4）。
2. **自定义红包封面上传与跨端保存**：后端封面白名单仅 `default`，无上传/对象存储/跨端同步 action；前端仅本地预览。
3. **付款码 / 个人收款码 ticket**：`paycode.issue/refresh`、`qrcode.personal` 缺失（§9.4）；当前为显式占位，无静态假码。
4. **真机与整包编译**：本机无 Android SDK/NDK/JDK、无 Xcode，Kotlin/Swift/Tauri 无法本地整包编译；Android 侧待父 agent 统一 `regenerate.sh debug` + `verify-bindings.mjs --check-exports` + `:app:compileDebugKotlin`。
5. **服务端转账/红包卡片消息落库**：聊天资金卡需要后端消息 `kind` 与卡片载荷；当前组件由消息 body 字段驱动，缺真实历史消息源。
6. **账单服务端聚合接口与交易类型字段**：statement 无 `type/category`，当前客户端分页聚合 + memo 启发式分类（PARTIAL）；需服务端聚合契约（§12 第 6 项）。
7. **server 4 个新测试未执行**：被并行代理未跟踪文件 `server/src/history/conv_search.rs:135` E0308 阻塞（§5.3），需 owner 修复后重跑。
8. **桌面 commerce.* 桥接注册**：`core-transport` 守卫三件套待 owner 统一注册（§10.4）。
9. **Android 同源对齐 PARTIAL**：`WalletPage.kt` 已存在；`ServicePage / BillPage / BillStatsPage / PayCodePage / ReceiveCodePage / TransferMethodPage` 及聊天卡挂载未在 Android 新增，待统一编译窗口补齐并验证。

---

## 12. 下一步清单（按优先级）

1. **解除 server 测试阻塞**：`history` 代理修复 `conv_search.rs:135`（`as i64` 或字段改 `u64`）→ 用 §5.3 的独立 `CARGO_TARGET_DIR=/home/user/.cargo-targets/prefill-wallet` + `OPENSSL_NO_VENDOR=1` 重跑 `cargo test -p wxlike-server --test commerce_actions`，把真实通过输出补进 §5.3（4 个新用例 + 既有全部）。
2. **父 agent 统一 FFI 收口**：translation/voice 代理 FFI 编辑结束后跑 `regenerate.sh debug` + `verify-bindings.mjs --check-exports` + `:app:compileDebugKotlin`；本代理不碰 `crates/ffi`。
3. **Windows 挂载**：main.tsx 加 `money` 路由分支；chat 代理定稿 `messages.tsx` 后在 494–502 行挂 `MoneyChatCard`；接通 Service/Wallet/Bill 入口与 `ReceiveCodePage` 账户注入。
4. **commerce 桥接**：桥接 owner 在 `core-transport.ts/core-contract.ts/domain-registry.ts` 注册 `commerce.*` action 并过 `check-core-transport.mjs`，随后对运行中的 server 做端到端冒烟（余额/流水/转账/红包）。
5. **聊天资金卡消息**：服务端定义 `transfer|redpacket` 消息 kind 与卡片载荷（transfer_id/packet_id/status/amount_minor），历史接口下发；Windows/Android 卡片接真实数据。
6. **账单服务端聚合契约（建议）**：`bill.stats`（或 `statement.aggregate`）入参 `{from_ms,to_ms,direction?,group_by?:month|year,currency}`，出参 `{currency,from_ms,to_ms,total_minor,count,groups:[{period,expense_minor,income_minor,count}],categories:[{category,minor,ratio_bp}],scope:{complete,pages,fetched,max_pages,timezone:"Asia/Shanghai"}}`；服务端按 ledger 带符号金额 + 新增 `type/category` 字段分类，未知归 `other`；统一 Asia/Shanghai 自然月/年与分页上限。
7. **付款码/收款码/转账方式**：按 §9.4 契约补 `paycode.* / qrcode.personal / bank.transfer.* / contact.resolveByPhone / phone.receive.*`，前端把占位替换为真实 ticket 渲染与刷新/过期错误态。
8. **Android 同源补齐**：移植 Service/Bill/BillStats/PayCode/Receive/TransferMethod 六页与资金卡挂载，复用 `MoneyUi` 令牌，在统一编译窗口验证。
9. **处理末尾 21 张新参考图**：父 agent 明确 `attachment_1797089869_*`（10 张）与 `attachment_1797090306_*`（11 张）对应的页面/约束后，按本报告同一套「设计意图→实现→数据真实性→边界」格式并入。

---

## 13. 本轮未并入的图片批次（如实说明）

- `attachment_1797089869_0..9`（10 张，2026-12-12 晚收到）与 `attachment_1797090306_0..10`（11 张，同晚收到）**仅含图片附件、无文字指令**；为避免臆造范围，本轮未读取、未据此新增页面。已在 §1.3/§12.9 登记，待明确任务后并入。

---

## 14. 合规声明

- 未执行任何 `git add/commit/push` 等写操作（仅 `git status/rev-parse` 只读）。
- 未编辑 `crates/ffi/**`、未运行 bindgen/regenerate、未手改 generated 绑定。
- 未编辑并行代理占用的 `app-service.ts`、`messages.tsx`、`server/src/history/conv_search.rs` 等文件；对被阻塞项只报告、不越权修复。
- 所有测试输出均为本轮真实命令结果；cargo 失败与 vitest 修复过程如实记录，未把失败/未执行伪装成通过。
- 金额全程字符串最小单位 / BigInt 整数分，前端不做浮点累加；无数据即空态或显式缺失层，未照参考图填示例余额/收益率/假交易/假码。
