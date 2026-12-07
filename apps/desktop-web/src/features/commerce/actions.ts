/**
 * G06 商业域 action 面（commerce.*）—— 桌面端唯一 action id 出处。
 *
 * 契约：contracts/domains/commerce/actions.yaml（commerce/v1）。
 * 桥侧碎片：ui/src-tauri/src/core_bridge/domains/commerce.inc（R1 注册路由臂）。
 *
 * 注册协议（desktop-bridge-contract.md 第七节）：
 * - 本文件只在 features/commerce 内声明 action id 与类型，**不改**
 *   apps/desktop-web/src/shell/core-contract.ts 的 ACTIONS（W1 独占）；
 * - W1 需把 COMMERCE_ACTIONS 的值登记进 shell ACTIONS 映射（见 docs/plan/commerce.md）；
 * - R1 需在 dispatch.inc::route_for 加 `("commerce", _) => commerce_router`、
 *   在 support_state.inc::IMPLEMENTED_ACTIONS 追加本文件清单，并 include 桥碎片。
 *
 * 传输：UI → core_dispatch(commerce.*) → 桥碎片 POST /api/v1/commerce/actions/<action>
 * → server/src/commerce_mount.rs → wxlike_commerce::http::dispatch。
 * 桥/服务端未注册或无真实供应商时，这里抛 NOT_IMPLEMENTED / PROVIDER_* 错误，
 * 由面板如实展示原因，绝不回退成假成功。
 */

import { newRequest, type ActionResponse, type CoreHandle } from "../../shell/core-contract";

/** 冻结的 commerce.* action id（与 actions.yaml、桥碎片逐条对齐）。 */
export const COMMERCE_ACTIONS = {
  // G06-01 账本与资金账户
  balanceGet: "commerce.balance.get",
  statementPage: "commerce.statement.page",
  // G06-02 支付意图 / 绑卡 / 回调
  paymentCreate: "commerce.payment.create",
  paymentPay: "commerce.payment.pay",
  paymentGet: "commerce.payment.get",
  paymentQrPay: "commerce.payment.qr.pay",
  paymentRefresh: "commerce.payment.refresh",
  cardBind: "commerce.card.bind",
  cardList: "commerce.card.list",
  cardUnbind: "commerce.card.unbind",
  // G06-03 充值 / 提现 / 退款 / 对账
  topupCreate: "commerce.topup.create",
  topupGet: "commerce.topup.get",
  topupConfirm: "commerce.topup.confirm",
  withdrawalCreate: "commerce.withdrawal.create",
  withdrawalGet: "commerce.withdrawal.get",
  withdrawalRefresh: "commerce.withdrawal.refresh",
  refundCreate: "commerce.refund.create",
  refundRefresh: "commerce.refund.refresh",
  reconcileRun: "commerce.reconcile.run",
  reconcileList: "commerce.reconcile.list",
  reconcileResolve: "commerce.reconcile.resolve",
  // G06-04 转账 / 红包
  transferPrepare: "commerce.transfer.prepare",
  transferCreate: "commerce.transfer.create",
  transferAccept: "commerce.transfer.accept",
  transferReject: "commerce.transfer.reject",
  transferExpire: "commerce.transfer.expire",
  transferGet: "commerce.transfer.get",
  redpacketCreate: "commerce.redpacket.create",
  redpacketClaim: "commerce.redpacket.claim",
  redpacketExpire: "commerce.redpacket.expire",
  redpacketGet: "commerce.redpacket.get",
  // G06-05 会员卡 / 券 / 票证 / 订单
  entitlementRulePublish: "commerce.entitlement.rule.publish",
  entitlementIssue: "commerce.entitlement.issue",
  entitlementClaim: "commerce.entitlement.claim",
  entitlementGet: "commerce.entitlement.get",
  entitlementToken: "commerce.entitlement.token",
  entitlementRedeem: "commerce.entitlement.redeem",
  entitlementBarcode: "commerce.entitlement.barcode",
  orderCreate: "commerce.order.create",
  orderPay: "commerce.order.pay",
  orderFulfil: "commerce.order.fulfil",
  orderCancel: "commerce.order.cancel",
  orderGet: "commerce.order.get",
  orderPayment: "commerce.order.payment",
} as const;

export type CommerceActionId = (typeof COMMERCE_ACTIONS)[keyof typeof COMMERCE_ACTIONS];

// ---------------------------------------------------------------------------
// Wire 形状（服务端金额一律 {minor: string, currency}，避免 JS 2^53 丢精度）
// ---------------------------------------------------------------------------

export interface CommerceMoney {
  minor: string;
  currency: string;
}

export interface CommerceBalance {
  currency: string;
  total: CommerceMoney;
  available: CommerceMoney;
  locked: CommerceMoney;
}

export interface CommerceStatementItem {
  entry_id: string;
  journal_id: number;
  amount: CommerceMoney;
  memo: string;
  created_at: number;
}

export interface CommerceStatementPage {
  items: CommerceStatementItem[];
  next_cursor: string | null;
  has_more: boolean;
}

export type PaymentIntentStatus =
  | "created"
  | "pending"
  | "authorized"
  | "captured"
  | "succeeded"
  | "failed"
  | "refunded"
  | "partially_refunded"
  | "expired";

export interface PaymentIntentWire {
  intent_id: string;
  direction: "order" | "topup";
  actor_id: string;
  payee_id: string;
  amount: CommerceMoney;
  status: PaymentIntentStatus | string;
  provider_ref: string | null;
  refunded: CommerceMoney;
  expires_at: number;
}

export interface PaymentCreateResult {
  intent: PaymentIntentWire;
  ticket: string;
}

export interface CardWire {
  card_id: string;
  brand: string;
  last4: string;
  exp_month: number;
  exp_year: number;
  status: "active" | "unbound" | string;
}

export interface TopupWire {
  topup_id: string;
  intent_id: string;
  amount: CommerceMoney;
  status: string;
  ticket?: string;
}

export interface WithdrawalWire {
  withdrawal_id: string;
  amount: CommerceMoney;
  status: string;
  provider_ref?: string | null;
}

export interface RefundWire {
  refund_id: string;
  intent_id: string;
  amount: CommerceMoney;
  status: string;
}

export interface TransferDraftWire {
  sender_id: string;
  payee_id: string;
  amount: CommerceMoney;
  memo: string;
  nonce: string;
  expires_at: number;
  confirmation_token: string;
}

export interface TransferWire {
  transfer_id: string;
  sender_id: string;
  payee_id: string;
  amount: CommerceMoney;
  memo: string;
  status: "pending" | "accepted" | "rejected" | "expired" | string;
  expires_at: number;
}

export interface RedpacketWire {
  packet_id: string;
  total: CommerceMoney;
  count: number;
  status: "active" | "depleted" | "expired" | string;
  expires_at: number;
}

export interface RedpacketClaimWire {
  packet_id: string;
  amount: CommerceMoney;
  claimed_at: number;
}

export interface RedpacketClaimRecord {
  user_id: string;
  amount: CommerceMoney;
  claimed_at: number;
}

export interface RedpacketDetailWire extends RedpacketWire {
  claims: RedpacketClaimRecord[];
}

export type EntitlementKind = "card" | "coupon" | "ticket";

export interface EntitlementWire {
  entitlement_id: string;
  issuer_id: string;
  kind: EntitlementKind | string;
  rule_version: string;
  status: string;
  valid_from: number;
  valid_to: number;
  payload: unknown;
}

export interface EntitlementTokenWire {
  token: string;
  expires_at: number;
}

export interface EntitlementRedeemWire {
  redemption_id: string;
  entitlement_id: string;
  redeemed_at: number;
}

export interface EntitlementBarcodeWire {
  format: string;
  value: string;
}

export interface OrderWire {
  order_id: string;
  actor_id: string;
  payee_id: string;
  quote_ref: string;
  amount: CommerceMoney;
  status:
    | "created"
    | "paid"
    | "fulfilled"
    | "cancelled"
    | "refunded"
    | "failed"
    | string;
  payment_intent_id: string | null;
  provider_order_ref: string | null;
}

// ---------------------------------------------------------------------------
// 错误与分发器
// ---------------------------------------------------------------------------

/** commerce.* 调用失败：携带桥/服务端稳定错误码，UI 据此显示真实原因。 */
export class CommerceActionError extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly retryable: boolean,
    readonly requestId: string,
  ) {
    super(message);
    this.name = "CommerceActionError";
  }
}

/** 只依赖 CoreHandle.dispatch，便于测试注入与组合根装配。 */
export type CommerceDispatcher = Pick<CoreHandle, "dispatch">;

let dispatcher: CommerceDispatcher | null = null;

/**
 * 组合根（W1/shell）在 CoreHandle 就绪后注入：
 * `setCommerceDispatcher(core)`。本代理无权改 shell/store.tsx，故在此暴露注入点，
 * 并在 docs/plan/commerce.md「待注册」登记。未注入时所有 commerce.* 调用如实报
 * NOT_IMPLEMENTED（桥未注册），绝不走旧 HTTP 出口伪造数据。
 */
export function setCommerceDispatcher(d: CommerceDispatcher | null): void {
  dispatcher = d;
}

export function getCommerceDispatcher(): CommerceDispatcher | null {
  return dispatcher;
}

/** 调 core_dispatch 并把失败信封转成 CommerceActionError。 */
export async function commerceCall<T>(
  action: CommerceActionId,
  params: Record<string, unknown>,
  idempotencyKey?: string,
): Promise<T> {
  const d = dispatcher;
  if (!d) {
    throw new CommerceActionError(
      "NOT_IMPLEMENTED",
      "commerce.* 核心桥尚未注册（待 R1 注册 commerce 路由臂、W1 登记 ACTIONS 并注入 dispatcher），当前无法经 core_dispatch 调用 G06 动作面",
      false,
      "local",
    );
  }
  const response: ActionResponse<T> = await d.dispatch<T>(
    newRequest(action, params, idempotencyKey),
  );
  if (!response.ok) {
    throw new CommerceActionError(
      response.error.code,
      response.error.message,
      response.error.retryable,
      response.error.request_id,
    );
  }
  return response.data;
}

/** 把 CommerceActionError / 普通异常转成用户可见中文原因（不泄露内部细节）。 */
export function commerceErrorText(err: unknown): string {
  if (err instanceof CommerceActionError) {
    if (err.code === "NOT_IMPLEMENTED") return err.message;
    if (err.code === "DEPENDENCY_UNAVAILABLE") {
      return `支付渠道暂不可用：${err.message}（未接入真实支付供应商，不会真实扣款）`;
    }
    return `${err.code}：${err.message}`;
  }
  return err instanceof Error ? err.message : String(err);
}

/** 元（字符串/整数）→ 最小单位十进制字符串，供服务端 money 解析（拒绝浮点）。 */
export function yuanToDecimalMinor(input: string): string {
  const trimmed = input.trim();
  if (!/^\d+(\.\d{1,2})?$/.test(trimmed)) {
    throw new Error("金额格式不正确：最多两位小数、非负、无千分位");
  }
  const [whole, frac = ""] = trimmed.split(".");
  const minor = BigInt(whole) * 100n + BigInt((frac + "00").slice(0, 2));
  return minor.toString();
}

/** 最小单位字符串 → 元十进制字符串（仅用于展示/回显，不参与运算）。 */
export function minorToYuan(minor: string | number | bigint): string {
  const n = BigInt(minor);
  const neg = n < 0n;
  const abs = neg ? -n : n;
  const whole = abs / 100n;
  const frac = abs % 100n;
  return `${neg ? "-" : ""}${whole}.${String(frac).padStart(2, "0")}`;
}
