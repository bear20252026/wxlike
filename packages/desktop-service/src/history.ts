/**
 * 本地历史 / 会话内搜索 / 保留策略客户端（desktop-web）。
 *
 * - `search` 走服务端 `GET /api/conv/{conv}/search`（会话成员校验 + keyset 分页），
 *   由桌面桥 `messaging.history.search` 以 conv_id 路由，绝不退化成全局跨会话搜索；
 * - `page` / `jump` 读本机 SQLite 增量历史（离线可用，source=local）；
 * - `retention.get/set` 管理本机保留策略（默认 180 天 / 10000 条）。
 */
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";

export interface HistoryHit {
  convId: string;
  seq: number;
  msgId: string;
  sender: string;
  snippet: string;
  sentAtMs: number;
}

export interface HistorySearchPage {
  convId: string;
  query: string;
  items: HistoryHit[];
  nextBeforeSeq: number | null;
  hasMore: boolean;
}

export interface LocalHistoryMessage {
  convId: string;
  seq: number;
  msgId: string;
  sender: string;
  body: Record<string, unknown>;
  sentAtMs: number;
}

export interface LocalHistoryPage {
  items: LocalHistoryMessage[];
  nextBeforeSeq: number | null;
  hasMore: boolean;
  source: string;
}

export interface HistoryJumpWindow extends LocalHistoryPage {
  targetSeq: number;
  targetIndex: number | null;
}

export interface RetentionPolicy {
  convId: string;
  retentionDays: number;
  maxMessages: number;
  source: string;
}

export interface HistoryClient {
  search(convId: string, query: string, opts?: { limit?: number; beforeSeq?: number }): Promise<HistorySearchPage>;
  page(convId: string, beforeSeq?: number, limit?: number): Promise<LocalHistoryPage>;
  jump(convId: string, seq: number, before?: number, after?: number): Promise<HistoryJumpWindow>;
  retentionGet(convId: string): Promise<RetentionPolicy>;
  retentionSet(convId: string, patch: { retentionDays?: number; maxMessages?: number }): Promise<RetentionPolicy>;
}

function asRecord(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
}
function str(v: unknown): string {
  return typeof v === "string" ? v : "";
}
function num(v: unknown): number {
  return typeof v === "number" && Number.isFinite(v) ? v : 0;
}
function nullableNum(v: unknown): number | null {
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}

function parseHit(raw: unknown): HistoryHit {
  const r = asRecord(raw);
  return {
    convId: str(r.conv_id),
    seq: num(r.seq),
    msgId: str(r.msg_id),
    sender: str(r.sender),
    snippet: str(r.snippet),
    sentAtMs: num(r.sent_at_ms),
  };
}

function parseLocal(raw: unknown): LocalHistoryMessage {
  const r = asRecord(raw);
  return {
    convId: str(r.conv_id),
    seq: num(r.seq),
    msgId: str(r.msg_id),
    sender: str(r.sender),
    body: asRecord(r.body),
    sentAtMs: num(r.sent_at_ms),
  };
}

function parsePolicy(raw: unknown, convId: string): RetentionPolicy {
  const r = asRecord(raw);
  return {
    convId: str(r.conv_id) || convId,
    retentionDays: num(r.retention_days),
    maxMessages: num(r.max_messages),
    source: str(r.source) || "default",
  };
}

export function createHistoryClient(client: CoreClient): HistoryClient {
  return {
    async search(convId, query, opts) {
      const params: Record<string, unknown> = { conv_id: convId, query };
      if (opts?.limit) params.limit = opts.limit;
      if (opts?.beforeSeq) params.before_seq = opts.beforeSeq;
      const r = asRecord(await client.call<unknown>("messaging.history.search", params));
      const items = Array.isArray(r.items) ? r.items.map(parseHit) : [];
      return {
        convId: str(r.conv_id) || convId,
        query: str(r.query) || query,
        items,
        nextBeforeSeq: nullableNum(r.next_before_seq),
        hasMore: r.has_more === true,
      };
    },
    async page(convId, beforeSeq = 0, limit = 50) {
      const r = asRecord(
        await client.call<unknown>("messaging.history.page", {
          conv_id: convId,
          before_seq: beforeSeq,
          limit,
        }),
      );
      const items = Array.isArray(r.items) ? r.items.map(parseLocal) : [];
      return {
        items,
        nextBeforeSeq: nullableNum(r.next_before_seq),
        hasMore: r.has_more === true,
        source: str(r.source) || "local",
      };
    },
    async jump(convId, seq, before = 20, after = 20) {
      const r = asRecord(
        await client.call<unknown>("messaging.history.jump", {
          conv_id: convId,
          seq,
          before,
          after,
        }),
      );
      const items = Array.isArray(r.items) ? r.items.map(parseLocal) : [];
      return {
        items,
        nextBeforeSeq: null,
        hasMore: false,
        source: str(r.source) || "local",
        targetSeq: num(r.target_seq),
        targetIndex: nullableNum(r.target_index),
      };
    },
    async retentionGet(convId) {
      const r = asRecord(
        await client.call<unknown>("messaging.history.retention.get", { conv_id: convId }),
      );
      return parsePolicy(r, convId);
    },
    async retentionSet(convId, patch) {
      const params: Record<string, unknown> = { conv_id: convId };
      if (patch.retentionDays != null) params.retention_days = patch.retentionDays;
      if (patch.maxMessages != null) params.max_messages = patch.maxMessages;
      const r = asRecord(
        await client.call<unknown>(
          "messaging.history.retention.set",
          params,
          {
            idempotencyKey: `messaging.history.retention.set:${convId}:${JSON.stringify(params)}`,
          },
        ),
      );
      return parsePolicy(r, convId);
    },
  };
}
