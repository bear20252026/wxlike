/**
 * win 桌面壳「转账 / 红包 / 钱包」领域服务（Windows 对齐 Android FFI 同套方法）。
 *
 * 架构约束（见 `./core-client.ts` 文件头）：
 * - `CoreClient` 是冻结的通用协议层，只暴露 `call/subscribe/capabilities`，
 *   A–E 代理只允许消费它，**不许各写一套 invoke**。因此本文件不修改
 *   `core-client.ts` 的接口，而是在其上包一层 typed `CommerceClient`。
 * - 金额一律使用**字符串最小单位（分）** `Money.minor`，全链路不引入 number/float，
 *   避免 `0.1 + 0.2` 类精度问题；展示层用 `minorToYuan` 做纯字符串换算。
 *
 * actionId 命名：
 * - 这里使用后端 `crates/features/commerce/src/http.rs` 实际分发的 commerce action 标签
 *   （`balance.get` / `transfer.prepare` / `redpacket.claim` …），与 Android FFI
 *   方法语义一一对应（见报告 FFI 对照表）。
 * - #684 Stage 3B-1c：桌面 core_bridge 的 `commerce_router`（ui/src-tauri
 *   `core_bridge/domains/commerce.rs`）已把 `commerce.*` 动作统一透传到
 *   `POST /api/v1/commerce/actions/<action>`；旧 `wallet.*` 粗粒度桥动作
 *   （`wallet.balance.get` / `wallet.transfer` / `wallet.redpacket.*`）已删除，
 *   `wallet.transfer` 那种一次性动作本就无法承载 prepare→确认→create 两阶段。
 *   本服务经 CoreClient 直连 commerce 唯一动作面；单元测试用 `createFakeCore`
 *   注入替身，断言 actionId/params/幂等键，不依赖真实宿主。
 *
 * 错误：`CoreClient.call` 失败抛 `ServiceError`（`./errors`）。本文件只做
 * 面向用户的中文归一 `commerceErrorText`，不吞错、不伪造成功。
 */
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";
import { ServiceError } from "../../../apps/desktop-web/src/win/service/errors";

/* ------------------------------------------------------------------ */
/* 类型（与后端 http.rs JSON 形状对齐；金额字段统一字符串分）              */
/* ------------------------------------------------------------------ */

/** 后端 money 对象：`{ minor: string, currency: string }`。 */
export interface Money {
  minor: string;
  currency: string;
}

export interface WalletBalance {
  currency: string;
  total: Money;
  available: Money;
  locked: Money;
}

export interface StatementEntry {
  entryId: string;
  journalId: string;
  amount: Money;
  memo: string;
  createdAt: string;
}

export interface StatementPage {
  items: StatementEntry[];
  /** 后端 `next_cursor` 为 string|null；null 表示没有下一页。 */
  nextCursor: string | null;
  hasMore: boolean;
}

/** `transfer.prepare` 返回的草稿（create 时必须原样回传）。 */
export interface TransferDraft {
  senderId: string;
  payeeId: string;
  amount: Money;
  memo: string;
  nonce: string;
  expiresAt: string;
  confirmationToken: string;
}

export interface Transfer {
  transferId: string;
  senderId: string;
  payeeId: string;
  amount: Money;
  memo: string;
  status: string;
  expiresAt: string;
}

/** `redpacket.create` 扁平响应（顶层即 packet 字段，无 `packet` 嵌套）。 */
export interface RedPacket {
  packetId: string;
  total: Money;
  count: number;
  status: string;
  coverId: string;
  expiresAt: string;
}

export interface RedPacketClaim {
  packetId: string;
  amount: Money;
  claimedAt: string;
}

export interface RedPacketClaimView {
  userId: string;
  amount: Money;
  claimedAt: string;
}

export interface RedPacketDetail extends RedPacket {
  claims: RedPacketClaimView[];
}

/** 与 Android `WxlikeCore` 对齐的 10 个 commerce 方法。 */
export interface CommerceClient {
  walletBalance(currency?: string): Promise<WalletBalance>;
  walletStatement(before?: string | null, limit?: number, currency?: string): Promise<StatementPage>;
  transferPrepare(payeeId: string, amountMinor: string, memo?: string): Promise<TransferDraft>;
  transferCreate(
    draft: TransferDraft,
    confirmationToken: string,
    idempotencyKey: string,
  ): Promise<Transfer>;
  transferAccept(transferId: string): Promise<Transfer>;
  transferReject(transferId: string): Promise<Transfer>;
  transferGet(transferId: string): Promise<Transfer>;
  redPacketCreate(
    conversationId: string,
    amountMinor: string,
    count: number,
    blessing?: string,
    coverId?: string,
    idempotencyKey?: string,
  ): Promise<RedPacket>;
  redPacketGet(packetId: string): Promise<RedPacketDetail>;
  redPacketClaim(packetId: string): Promise<RedPacketClaim>;
}

/* ------------------------------------------------------------------ */
/* actionId 常量（后端 commerce action 标签，见 http.rs 分发）            */
/* ------------------------------------------------------------------ */

// 动作 id 必须与 contracts/actions/registry.yaml 单一源一致（ActionId 联合类型）。
// 这里只做字面量规范化（补 commerce. 域前缀），不改调用参数/返回映射等业务逻辑。
export const COMMERCE_ACTION = {
  balanceGet: "commerce.balance.get",
  statementPage: "commerce.statement.page",
  transferPrepare: "commerce.transfer.prepare",
  transferCreate: "commerce.transfer.create",
  transferAccept: "commerce.transfer.accept",
  transferReject: "commerce.transfer.reject",
  transferGet: "commerce.transfer.get",
  redpacketCreate: "commerce.redpacket.create",
  redpacketGet: "commerce.redpacket.get",
  redpacketClaim: "commerce.redpacket.claim",
} as const;

/* ------------------------------------------------------------------ */
/* 纯函数：金额字符串换算（禁止浮点）                                    */
/* ------------------------------------------------------------------ */

/** 把后端 money 对象归一为 `Money`；minor 一律字符串化，绝不 Number() 后参与运算。 */
export function asMoney(value: unknown, fallbackCurrency = "CNY"): Money {
  if (value && typeof value === "object") {
    const v = value as Record<string, unknown>;
    const minor = v.minor;
    if (typeof minor === "string" && minor.trim() !== "") {
      return { minor: minor.trim(), currency: typeof v.currency === "string" ? v.currency : fallbackCurrency };
    }
    if (typeof minor === "number" && Number.isFinite(minor)) {
      // 仅做类型归一（后端当前就是字符串），不做任何金额运算。
      return { minor: String(Math.trunc(minor)), currency: typeof v.currency === "string" ? v.currency : fallbackCurrency };
    }
  }
  return { minor: "0", currency: fallbackCurrency };
}

/**
 * 元（十进制字符串，如 "12.34"）→ 分（整数字符串 "1234"）。
 * 纯字符串切分，不经过 number/float；最多保留两位小数，超出部分按四舍五入到分。
 * 非法输入抛 Error（中文 message），由 UI 捕获提示，绝不静默产出 NaN。
 */
export function yuanToMinor(input: string): string {
  const raw = (input ?? "").trim();
  if (raw === "") throw new Error("请输入金额");
  if (!/^\d+(\.\d{1,})?$/.test(raw)) throw new Error("金额格式不正确");
  const [intPart, fracPart = ""] = raw.split(".");
  const intCents = BigInt(intPart || "0") * 100n;
  // 小数补齐/截断到 2 位；第 3 位起做四舍五入（仅在有第 3 位时）。
  const frac = fracPart;
  let rounded = 0n;
  if (frac.length >= 2) {
    const head = frac.slice(0, 2).padEnd(2, "0");
    rounded = BigInt(head);
    if (frac.length > 2 && Number(frac[2]) >= 5) rounded += 1n;
  } else if (frac.length === 1) {
    rounded = BigInt(frac) * 10n;
  }
  const total = intCents + rounded;
  if (total <= 0n) throw new Error("金额必须大于 0");
  return total.toString();
}

/** 分（整数字符串）→ 元展示字符串（如 "1234" → "12.34"），纯字符串，无浮点。 */
export function minorToYuan(minor: string): string {
  const n = BigInt((minor ?? "0").trim() || "0");
  const neg = n < 0n;
  const abs = neg ? -n : n;
  const yuan = abs / 100n;
  const cents = abs % 100n;
  const body = `${yuan.toString()}.${cents.toString().padStart(2, "0")}`;
  return neg ? `-${body}` : body;
}

/** 金额是否为正整数分。 */
export function isPositiveMinor(minor: string | null | undefined): boolean {
  if (!minor) return false;
  try {
    return BigInt(minor) > 0n;
  } catch {
    return false;
  }
}

/** 展示用 `¥12.34`。 */
export function formatMoney(money: Money | null | undefined): string {
  if (!money) return "¥0.00";
  return `¥${minorToYuan(money.minor)}`;
}

/** 生成写操作幂等键（每次"提交动作"生成一次，失败重试必须复用同一键，由调用方持有）。 */
export function newCommerceIdempotencyKey(): string {
  const c = globalThis.crypto;
  if (c && typeof c.randomUUID === "function") return c.randomUUID();
  return `commerce-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

/**
 * 从直聊会话 id `d-<排序后a>~<排序后b>` 反解对方 userId；群聊/异常返回 null。
 * 与 Android `MoneyFormat.peerUserIdFromConv` 同规则。
 */
export function peerUserIdFromConv(convId: string | null | undefined, myUserId: string): string | null {
  if (!convId || !convId.startsWith("d-")) return null;
  const body = convId.slice(2);
  const tilde = body.indexOf("~");
  if (tilde < 0) return null;
  const a = body.slice(0, tilde);
  const b = body.slice(tilde + 1);
  if (!a || !b) return null;
  if (a === myUserId) return b;
  if (b === myUserId) return a;
  return null;
}

export function transferStatusText(status: string): string {
  switch (status) {
    case "pending":
      return "待收款";
    case "accepted":
      return "已收款";
    case "rejected":
      return "已拒绝";
    case "expired":
      return "已过期";
    case "cancelled":
      return "已撤销";
    default:
      return status || "处理中";
  }
}

export function redpacketStatusText(status: string): string {
  switch (status) {
    case "pending":
    case "active":
      return "待领取";
    case "claimed":
    case "depleted":
      return "已领完";
    case "expired":
      return "已过期";
    case "refunded":
      return "已退款";
    default:
      return status || "处理中";
  }
}

/* ------------------------------------------------------------------ */
/* 错误归一（对齐 Android WxlikeException.Commerce 映射）               */
/* ------------------------------------------------------------------ */

const COMMERCE_ERROR_TEXT: Record<string, string> = {
  INSUFFICIENT_FUNDS: "余额不足，请充值后再试",
  NOT_PAYEE: "只有收款人可以操作这笔转账",
  FORBIDDEN: "无权操作该资金",
  NOT_FOUND: "资金记录不存在或已被处理",
  DUPLICATE: "请勿重复提交，该操作已处理",
  IDEMPOTENCY_CONFLICT: "同一幂等键提交了不同内容，请刷新后重试",
  CONFLICT: "操作冲突，请刷新后重试",
  INVALID_AMOUNT: "金额不合法",
  BAD_INPUT: "提交参数有误",
  AMOUNT_TOO_LARGE: "金额超出限额",
  NOT_CONFIGURED: "支付/红包服务尚未配置",
  EXPIRED: "该转账/红包已过期",
  MEMBERSHIP_UNAVAILABLE: "群成员信息暂不可用",
  UNAUTHORIZED: "登录已失效，请重新登录",
  PROVIDER_TIMEOUT: "支付渠道超时，请稍后重试",
  PROVIDER_UNAVAILABLE: "支付渠道暂不可用，请稍后重试",
  PROVIDER_REJECTED: "支付渠道拒绝了本次操作",
  RATE_LIMITED: "操作过于频繁，请稍后再试",
  COMMERCE_ERROR: "资金操作失败，请稍后重试",
};

/** 从 ServiceError / 任意异常提取面向用户的中文提示；不吞错。 */
export function commerceErrorText(err: unknown): string {
  if (err instanceof ServiceError) {
    const raw = (err.rawCode ?? "").toUpperCase();
    if (raw && COMMERCE_ERROR_TEXT[raw]) return COMMERCE_ERROR_TEXT[raw];
    // 桥可能把服务端 LABEL 放进 message（如 "INSUFFICIENT_FUNDS (409)"）。
    const m = /([A-Z_]{3,})/.exec(err.message ?? "");
    if (m && COMMERCE_ERROR_TEXT[m[1]]) return COMMERCE_ERROR_TEXT[m[1]];
    if (err.code === "NOT_IMPLEMENTED") {
      return "桌面核心桥尚未接入该资金动作（BLOCKED），请等待宿主接线";
    }
    if (err.code === "UNAUTHENTICATED") return "登录已失效，请重新登录";
    if (err.code === "FORBIDDEN") return "无权操作该资金";
    if (err.code === "NOT_FOUND") return "资金记录不存在或已被处理";
    if (err.code === "CONFLICT") return "操作冲突，请刷新后重试";
    if (err.code === "VALIDATION") return "提交参数有误";
    if (err.code === "TIMEOUT" || err.code === "OFFLINE") return "网络超时，请稍后重试";
    return err.message || "资金操作失败，请稍后重试";
  }
  if (err instanceof Error) return err.message;
  return "资金操作失败，请稍后重试";
}

/* ------------------------------------------------------------------ */
/* 客户端工厂                                                            */
/* ------------------------------------------------------------------ */

function moneyParam(minor: string, currency: string): Money {
  return { minor: String(minor), currency };
}

function asTransfer(value: unknown): Transfer {
  const v = (value ?? {}) as Record<string, unknown>;
  return {
    transferId: String(v.transfer_id ?? ""),
    senderId: String(v.sender_id ?? ""),
    payeeId: String(v.payee_id ?? ""),
    amount: asMoney(v.amount),
    memo: String(v.memo ?? ""),
    status: String(v.status ?? ""),
    expiresAt: String(v.expires_at ?? ""),
  };
}

function asDraft(value: unknown): TransferDraft {
  const v = (value ?? {}) as Record<string, unknown>;
  return {
    senderId: String(v.sender_id ?? ""),
    payeeId: String(v.payee_id ?? ""),
    amount: asMoney(v.amount),
    memo: String(v.memo ?? ""),
    nonce: String(v.nonce ?? ""),
    expiresAt: String(v.expires_at ?? ""),
    confirmationToken: String(v.confirmation_token ?? ""),
  };
}

function asRedPacket(value: unknown): RedPacket {
  const v = (value ?? {}) as Record<string, unknown>;
  return {
    packetId: String(v.packet_id ?? ""),
    total: asMoney(v.total),
    count: Number(v.count ?? 0),
    status: String(v.status ?? ""),
    coverId: String(v.cover_id ?? ""),
    expiresAt: String(v.expires_at ?? ""),
  };
}

function asRedPacketDetail(value: unknown): RedPacketDetail {
  const base = asRedPacket(value);
  const v = (value ?? {}) as Record<string, unknown>;
  const claimsRaw = Array.isArray(v.claims) ? v.claims : [];
  const claims: RedPacketClaimView[] = claimsRaw.map((c) => {
    const cv = (c ?? {}) as Record<string, unknown>;
    return {
      userId: String(cv.user_id ?? ""),
      amount: asMoney(cv.amount),
      claimedAt: String(cv.claimed_at ?? ""),
    };
  });
  return { ...base, claims };
}

function asClaim(value: unknown): RedPacketClaim {
  const v = (value ?? {}) as Record<string, unknown>;
  return {
    packetId: String(v.packet_id ?? ""),
    amount: asMoney(v.amount),
    claimedAt: String(v.claimed_at ?? ""),
  };
}

function asStatementPage(value: unknown): StatementPage {
  const v = (value ?? {}) as Record<string, unknown>;
  const itemsRaw = Array.isArray(v.items) ? v.items : [];
  const items: StatementEntry[] = itemsRaw.map((e) => {
    const ev = (e ?? {}) as Record<string, unknown>;
    return {
      entryId: String(ev.entry_id ?? ""),
      journalId: String(ev.journal_id ?? ""),
      amount: asMoney(ev.amount),
      memo: String(ev.memo ?? ""),
      createdAt: String(ev.created_at ?? ""),
    };
  });
  const next = v.next_cursor;
  return {
    items,
    nextCursor: typeof next === "string" && next !== "" ? next : null,
    hasMore: Boolean(v.has_more),
  };
}

/**
 * 在冻结的 `CoreClient` 之上构造 typed commerce 客户端。
 * 生产：`createCommerceClient(getWinCoreClient())`；测试：注入 fake core 的 client。
 */
export function createCommerceClient(core: CoreClient): CommerceClient {
  return {
    async walletBalance(currency = "CNY"): Promise<WalletBalance> {
      const data = await core.call<Record<string, unknown>>(COMMERCE_ACTION.balanceGet, { currency });
      return {
        currency: String(data.currency ?? currency),
        total: asMoney(data.total, currency),
        available: asMoney(data.available, currency),
        locked: asMoney(data.locked, currency),
      };
    },

    async walletStatement(before = null, limit = 20, currency = "CNY"): Promise<StatementPage> {
      const params: Record<string, unknown> = { limit, currency };
      // 后端 cursor 是 JSON number（i64）；TS 侧 before 为字符串游标，这里转 number 仅用于请求。
      if (before !== null && before !== undefined && before !== "") {
        const n = Number(before);
        if (Number.isFinite(n)) params.cursor = n;
      }
      const data = await core.call<Record<string, unknown>>(COMMERCE_ACTION.statementPage, params);
      return asStatementPage(data);
    },

    async transferPrepare(payeeId, amountMinor, memo = ""): Promise<TransferDraft> {
      const data = await core.call<{ draft?: unknown }>(COMMERCE_ACTION.transferPrepare, {
        payee_id: payeeId,
        amount: moneyParam(amountMinor, "CNY"),
        memo,
      });
      return asDraft(data.draft);
    },

    async transferCreate(draft, confirmationToken, idempotencyKey): Promise<Transfer> {
      const data = await core.call<{ transfer?: unknown }>(
        COMMERCE_ACTION.transferCreate,
        {
          draft: {
            sender_id: draft.senderId,
            payee_id: draft.payeeId,
            amount: moneyParam(draft.amount.minor, draft.amount.currency),
            memo: draft.memo,
            nonce: draft.nonce,
            expires_at: draft.expiresAt,
            confirmation_token: draft.confirmationToken,
          },
          confirmation_token: confirmationToken,
          idempotency_key: idempotencyKey,
        },
        { idempotencyKey },
      );
      return asTransfer(data.transfer);
    },

    async transferAccept(transferId): Promise<Transfer> {
      const data = await core.call<{ transfer?: unknown }>(COMMERCE_ACTION.transferAccept, {
        transfer_id: transferId,
      });
      return asTransfer(data.transfer);
    },

    async transferReject(transferId): Promise<Transfer> {
      const data = await core.call<{ transfer?: unknown }>(COMMERCE_ACTION.transferReject, {
        transfer_id: transferId,
      });
      return asTransfer(data.transfer);
    },

    async transferGet(transferId): Promise<Transfer> {
      const data = await core.call<{ transfer?: unknown }>(COMMERCE_ACTION.transferGet, {
        transfer_id: transferId,
      });
      return asTransfer(data.transfer);
    },

    async redPacketCreate(
      conversationId,
      amountMinor,
      count,
      blessing = "",
      coverId = "",
      idempotencyKey,
    ): Promise<RedPacket> {
      const key = idempotencyKey && idempotencyKey.trim() ? idempotencyKey : newCommerceIdempotencyKey();
      const data = await core.call<Record<string, unknown>>(
        COMMERCE_ACTION.redpacketCreate,
        {
          conversation_id: conversationId,
          amount: moneyParam(amountMinor, "CNY"),
          count,
          memo: blessing,
          cover_id: coverId,
          idempotency_key: key,
        },
        { idempotencyKey: key },
      );
      return asRedPacket(data);
    },

    async redPacketGet(packetId): Promise<RedPacketDetail> {
      const data = await core.call<Record<string, unknown>>(COMMERCE_ACTION.redpacketGet, {
        packet_id: packetId,
      });
      return asRedPacketDetail(data);
    },

    async redPacketClaim(packetId): Promise<RedPacketClaim> {
      const data = await core.call<Record<string, unknown>>(COMMERCE_ACTION.redpacketClaim, {
        packet_id: packetId,
      });
      return asClaim(data);
    },
  };
}
