/**
 * 核心响应的严格读数与账本/红包投影（B3 从 core-transport.ts 拆出，issue #527）。
 * 缺字段就抛、不兜默认值；LEDGER_KINDS 必须与 crates/platform/src/domain/wallet.rs 同源。
 */
import { ApiError, type Json } from "../http";

// ---------------------------------------------------------------------------
// 投影用到的严格读数（缺字段就抛，不兜默认值）
// ---------------------------------------------------------------------------

export function asRecord(value: unknown, field: string): Json {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new ApiError(502, `核心响应里 ${field} 不是对象（不猜形状）`, field, "server");
  }
  return value as Json;
}

export function needNumber(value: unknown, key: string): number {
  const row = asRecord(value, key);
  const raw = row[key];
  if (typeof raw !== "number" || !Number.isSafeInteger(raw)) {
    throw new ApiError(502, `核心响应缺 ${key}（整数分），界面不编造金额`, key, "server");
  }
  return raw;
}

export function optionalNumberOrNull(value: unknown, key: string): number | null {
  const raw = asRecord(value, key)[key];
  if (raw === null || raw === undefined) return null;
  if (typeof raw !== "number" || !Number.isSafeInteger(raw)) {
    throw new ApiError(502, `核心响应的 ${key} 不是整数游标，界面不编造分页位置`, key, "server");
  }
  return raw;
}

export function needString(value: unknown, key: string): string {
  const raw = asRecord(value, key)[key];
  if (typeof raw !== "string") {
    throw new ApiError(502, `核心响应缺 ${key}，界面不编造标识`, key, "server");
  }
  return raw;
}

export function needBoolean(value: unknown, key: string): boolean {
  const raw = asRecord(value, key)[key];
  if (typeof raw !== "boolean") {
    throw new ApiError(502, `核心响应缺 ${key}，界面不猜分页状态`, key, "server");
  }
  return raw;
}

export function needOptStringOrNull(value: unknown, key: string): string | null {
  const raw = asRecord(value, key)[key];
  if (raw === null || raw === undefined) return null;
  if (typeof raw !== "string") {
    throw new ApiError(502, `核心响应的 ${key} 不是字符串`, key, "server");
  }
  return raw;
}

export function needArray(value: unknown, key: string): unknown[] {
  const raw = asRecord(value, key)[key];
  if (!Array.isArray(raw)) {
    throw new ApiError(502, `核心响应缺 ${key} 数组`, key, "server");
  }
  return raw;
}

export function needIsoMs(value: unknown, key: string): number {
  const text = needString(value, key);
  const ms = Date.parse(text);
  if (Number.isNaN(ms)) {
    throw new ApiError(502, `核心响应的 ${key} 不是可解析的时间（${text}）`, key, "server");
  }
  return ms;
}

/**
 * kind → 记账方向。**这份名单必须与 `crates/platform/src/domain/wallet.rs` 的
 * `mod kind` 一致**（`core-transport.test.ts` 直接读那个 Rust 源文件比对，防止两边各写一套）。
 * 桥刻意不给金额补符号（方向是服务端口径），界面要显示 `+/-` 就只能按 kind 判，
 * 判不出来就报错 —— 认不出的 kind 兜成"收入"是把账做错。
 */
const LEDGER_CREDIT = new Set(["transfer_in", "redpacket_in", "redpacket_refund", "fund_in"]);
const LEDGER_DEBIT = new Set(["transfer_out", "redpacket_out"]);

export const LEDGER_KINDS = [...LEDGER_CREDIT, ...LEDGER_DEBIT].sort();

export function ledgerRow(row: unknown): Json {
  const source = asRecord(row, "entry");
  const kind = needString(source, "kind");
  const amount = needNumber(source, "amount_minor");
  const signed = LEDGER_CREDIT.has(kind) ? amount : LEDGER_DEBIT.has(kind) ? -amount : null;
  if (signed === null) {
    throw new ApiError(502, `账本出现未知 kind="${kind}"：方向由服务端决定，界面不猜`, "wallet.ledger", "blocked");
  }
  return {
    id: needNumber(source, "entry_id"),
    kind,
    amount: signed,
    counterparty: needString(source, "counterparty"),
    ref_id: needString(source, "ref_id"),
    memo: needString(source, "memo"),
    created_at: needIsoMs(source, "created_at_ms"),
  };
}

export function redpacketRecord(data: unknown): Json {
  const row = asRecord(data, "redpacket");
  const record: Json = {
    redpacket_id: needString(row, "redpacket_id"),
    total_minor: needNumber(row, "total_minor"),
    count: needNumber(row, "count"),
    remaining: needNumber(row, "remaining"),
    memo: needOptStringOrNull(row, "memo"),
    expires_at: needIsoMs(row, "expire_at_ms"),
    status: needString(row, "status"),
  };
  // claimed_by_me 需要"当前身份"，桥没给身份口径，界面就不自己判（不编造）。
  return record;
}
