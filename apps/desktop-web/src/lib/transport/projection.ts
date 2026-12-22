/**
 * 核心响应的严格读数（B3 从 core-transport.ts 拆出，issue #527）。
 * 缺字段就抛、不兜默认值。资金域已迁 commerce.* 动作面，旧账本/红包投影
 * （ledgerRow/redpacketRecord/LEDGER_KINDS）随 /api/wallet 路由一并删除；
 * commerce 响应字段映射在 win/service/commerce.ts 内完成。
 */
import { ApiError } from "./errors";
import type { Json } from "./types";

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
