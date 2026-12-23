/**
 * 核心传输层共享类型（#686 从已删除的 lib/http.ts 迁入 Json/RequestOptions/Transport）。
 * 旧 fetchTransport/setTransport/request 与 routes-* 路由表已删除；这里只保留
 * 核心会话内部仍在用的最小类型形状。
 */

export type Json = Record<string, unknown>;

export interface RequestOptions {
  body?: unknown;
  /** Sent as `Idempotency-Key`; the server replays the first result on retry. */
  idempotencyKey?: string;
  /** Hard wall-clock cap; the abort reason becomes an `ApiError` with code `timeout`. */
  timeoutMs?: number;
  /** Caller-driven cancellation (user pressed cancel) — surfaces as `cancelled`. */
  signal?: AbortSignal;
  token?: string | null;
}

export interface Transport {
  (method: string, path: string, opts?: RequestOptions): Promise<unknown>;
}
