/**
 * win 桌面壳的事件游标 / 断线补发协调器（不另造传输）。
 *
 * 复用既有事实源：
 * - 传输面：`CoreClient.subscribe` → `CoreHandle.subscribe`（内部就是 `core_subscribe(cursor)`
 *   + `core://event` 监听），本文件不直接 invoke；
 * - 持久层：`shell/cursor-store.ts` 的 `loadStoredCursor/saveStoredCursor/clearStoredCursor`
 *   （sessionStorage，按 server+account 隔离），语义与老 UI 完全一致：`cursor`/`head`/
 *   `replayed_from`/`replayed_to` 都来自桥回执，绝不臆造位点。
 *
 * 三条硬规则（单测覆盖，见 cursor-resume.test.ts）：
 * 1. 同一 `event_id` 只处理一次（断线补发与实时推送可能重叠），重复事件直接丢弃；
 * 2. `core_subscribe` 回执 `gap=true`（补不出）时，把 `refetch` 清单交给上层重拉对应投影，
 *    **不静默丢事件**；即使 gap，也把桥确认的 `cursor` 落盘作为下一次订阅位点；
 * 3. 回执 `unavailable`（NOT_IMPLEMENTED / 坏回执 / invoke 失败）时按"续订未知"处理，
 *    回调上层做一次全量刷新，绝不伪造 `gap:false`。
 */
import type {
  EventCursor,
  EventEnvelope,
  ResumeAck,
  ResumeResult,
  ResumeUnavailable,
} from "../../../apps/desktop-web/src/shell/core-contract";
import {
  clearStoredCursor,
  loadStoredCursor,
  saveStoredCursor,
  type CursorScope,
} from "../../../apps/desktop-web/src/shell/cursor-store";
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";

/** gap 上下文：桥给的 reason + 要求重拉的 action 清单 + 原始回执（供日志/测试断言）。 */
export interface ResumeGapContext {
  reason: string | null;
  refetch: string[];
  ack: ResumeAck;
}

export interface ResumeHandlers {
  /** 去重通过后的实时/补发事件。 */
  onEvent?: (event: EventEnvelope) => void;
  /** 正常续订（无 gap）。 */
  onResume?: (ack: ResumeAck) => void;
  /** 缺口：上层必须按 refetch 重拉投影，不能只靠补发事件。 */
  onGap?: (ctx: ResumeGapContext) => void;
  /** 续订未知（桥不可用/坏回执）：上层走保守全量刷新。 */
  onUnavailable?: (result: ResumeUnavailable) => void;
}

export interface ResumeCoordinatorSnapshot {
  started: boolean;
  cursor: EventCursor | null;
  head: number | null;
  replayedFrom: number | null;
  replayedTo: number | null;
  gap: boolean;
  reason: string | null;
  refetch: string[];
  seenEventCount: number;
  lastEventId: string | null;
}

/** 去重集合上限：超过后淘汰最旧的 event_id，避免长会话内存无限增长。 */
const MAX_SEEN_EVENT_IDS = 2000;

export class ResumeCoordinator {
  private unsubscribe: (() => void) | null = null;
  private started = false;
  private cursor: EventCursor | null = null;
  private head: number | null = null;
  private replayedFrom: number | null = null;
  private replayedTo: number | null = null;
  private gap = false;
  private reason: string | null = null;
  private refetch: string[] = [];
  private readonly seenEventIds = new Set<string>();
  private lastEventId: string | null = null;

  constructor(
    private readonly client: CoreClient,
    private readonly scope: CursorScope,
    private readonly handlers: ResumeHandlers = {},
  ) {}

  /** 启动订阅：先读本地游标，再 core_subscribe；重复 start 幂等（不叠加监听）。 */
  start(): void {
    if (this.started) return;
    this.started = true;
    this.cursor = loadStoredCursor(this.scope);
    this.unsubscribe = this.client.subscribe(this.cursor, this.handleEvent, {
      onResume: this.handleResume,
    });
  }

  /** 停止订阅（组件卸载 / 会话边界）。 */
  stop(): void {
    this.started = false;
    this.unsubscribe?.();
    this.unsubscribe = null;
  }

  /**
   * 会话边界（登出/切号/切服务器）：清空内存位点、去重台账与持久游标，
   * 旧代次的补发/事件不得进入新会话。订阅本身保留（由 AppService 决定 stop/start）。
   */
  resetForBoundary(): void {
    this.cursor = null;
    this.head = null;
    this.replayedFrom = null;
    this.replayedTo = null;
    this.gap = false;
    this.reason = null;
    this.refetch = [];
    this.seenEventIds.clear();
    this.lastEventId = null;
    clearStoredCursor(this.scope);
  }

  snapshot(): ResumeCoordinatorSnapshot {
    return {
      started: this.started,
      cursor: this.cursor,
      head: this.head,
      replayedFrom: this.replayedFrom,
      replayedTo: this.replayedTo,
      gap: this.gap,
      reason: this.reason,
      refetch: [...this.refetch],
      seenEventCount: this.seenEventIds.size,
      lastEventId: this.lastEventId,
    };
  }

  /** 事件入口：先去重，再更新游标水位，最后上交业务层。 */
  private handleEvent = (event: EventEnvelope): void => {
    const eventId = typeof event.event_id === "string" ? event.event_id : "";
    if (eventId) {
      if (this.seenEventIds.has(eventId)) return; // 补发与实时重叠：丢弃重复。
      this.seenEventIds.add(eventId);
      if (this.seenEventIds.size > MAX_SEEN_EVENT_IDS) {
        const oldest = this.seenEventIds.values().next().value;
        if (oldest !== undefined) this.seenEventIds.delete(oldest);
      }
      this.lastEventId = eventId;
    }
    // 桥每条事件携带续传游标对象 {stream_id,cursor}；缺失时保留旧位点，不臆造。
    if (event.cursor && typeof event.cursor.cursor === "string") {
      this.cursor = { stream_id: event.cursor.stream_id, cursor: event.cursor.cursor };
      saveStoredCursor(this.scope, this.cursor);
    }
    this.handlers.onEvent?.(event);
  };

  /** core_subscribe 回执：区分正常 / gap / 未知。 */
  private handleResume = (result: ResumeResult): void => {
    if ("unavailable" in result) {
      // 续订未知：不伪造 gap:false，交上层保守全量刷新。
      this.gap = true;
      this.reason = result.code;
      this.refetch = [];
      this.handlers.onUnavailable?.(result);
      return;
    }
    const ack: ResumeAck = result;
    // 无论 gap 与否，桥确认的 cursor 都是下一次订阅的正确位点，先落盘。
    this.cursor = ack.cursor;
    this.head = ack.head;
    this.replayedFrom = ack.replayed_from;
    this.replayedTo = ack.replayed_to;
    saveStoredCursor(this.scope, ack.cursor);

    if (ack.gap) {
      this.gap = true;
      this.reason = ack.reason;
      this.refetch = [...ack.refetch];
      this.handlers.onGap?.({ reason: ack.reason, refetch: [...ack.refetch], ack });
      return;
    }
    this.gap = false;
    this.reason = null;
    this.refetch = [];
    this.handlers.onResume?.(ack);
  };
}
