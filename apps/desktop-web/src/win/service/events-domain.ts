/**
 * events 域：核心事件订阅、游标补发/gap 重拉、不可用保守全量重拉、事件路由。
 * 畸形单条事件不得中断事件流；未知事件类型前向兼容地忽略。
 */
import { ACTIONS, type EventEnvelope } from "../../shell/core-contract";
import type { ServiceContext } from "./context";
import { ResumeCoordinator, type ResumeGapContext } from "@service/cursor";
import { emitCallSignal } from "./call-events";
import { asNumber, asRecord, asString, mergeMessages, normalizeConversation, normalizeMessage, normalizePreferences } from "./normalize";

export interface EventsDomainDeps {
  applyAuthProjection: (raw: unknown) => void;
  listConversations: () => Promise<unknown>;
  listContacts: () => Promise<unknown>;
  listIncomingRequests: () => Promise<unknown>;
  getPreferences: () => Promise<unknown>;
  pageActiveMessages: (convId: string) => Promise<unknown>;
}

export interface EventsDomain {
  start(scope?: { serverBaseUrl?: string | null; accountId?: string | null }): void;
  stop(): void;
  resetForBoundary(): void;
  refetch(actionIds: string[]): Promise<void>;
}

export function createEventsDomain(ctx: ServiceContext, deps: EventsDomainDeps): EventsDomain {
  let coordinator: ResumeCoordinator | null = null;

  function applyMessageCreated(payload: unknown): void {
    const msg = normalizeMessage(payload);
    if (msg.conv_id) {
      // 走 mergeMessages 按 msg_id/client_msg_id 去重：乐观发送后收到的服务端回显
      // 不得再 append 成第二条（issue #637 P1-5 状态漂移）。
      ctx.messageStore.set((p) => ({
        ...p,
        byConv: {
          ...p.byConv,
          [msg.conv_id]: mergeMessages(p.byConv[msg.conv_id] ?? [], [msg]),
        },
      }));
    }
  }

  function applyConversationUpsert(payload: unknown): void {
    const conv = normalizeConversation(payload);
    if (!conv.conv_id) return;
    ctx.conversationStore.set((p) => ({
      ...p,
      items: p.items.some((c) => c.conv_id === conv.conv_id)
        ? p.items.map((c) => (c.conv_id === conv.conv_id ? { ...c, ...conv } : c))
        : [conv, ...p.items],
    }));
  }

  function applyQrState(payload: unknown): void {
    const r = asRecord(payload);
    const challengeId = asString(r.challenge_id, asString(r.ticket_id));
    if (!challengeId) return;
    ctx.authStore.set((p) => ({
      ...p,
      qr: { challenge_id: challengeId, state: asString(r.state, p.qr?.state ?? "WAITING"), raw: payload },
    }));
  }

  /** 事件路由：只更新本服务拥有的五域投影；畸形事件不炸订阅。 */
  function handleEvent(event: EventEnvelope): void {
    try {
      const payload = asRecord(event.payload);
      switch (event.event_type) {
        case "message.created":
          applyMessageCreated(event.payload);
          break;
        case "conversation.upsert":
          applyConversationUpsert(event.payload);
          break;
        case "call.signal":
          emitCallSignal({
            convId: asString(payload.conv_id),
            sender: asString(payload.sender),
            kind: asString(payload.kind, "call.signal"),
            call: payload.call,
          });
          break;
        case "unread.updated":
          ctx.conversationStore.set((p) => ({ ...p, unreadTotal: asNumber(payload.total) }));
          break;
        case "session.state":
          deps.applyAuthProjection(event.payload);
          break;
        case "qr.state":
          applyQrState(event.payload);
          break;
        case "preferences.updated":
          ctx.settingsStore.set((p) => ({ ...p, preferences: normalizePreferences(event.payload) }));
          break;
        default:
          // 未登记事件类型：忽略但不报错（前向兼容桥新增事件）。
          break;
      }
    } catch (err) {
      // 单条畸形事件不得中断事件流（保留事件循环存活），但不许空体吞错：
      // 留一条带事件类型与根因的可观测告警（Task1 #497 对 app-service 事件分发 catch 的修复，
      // 随巨石拆分迁入 events 域 handleEvent）；真实问题由测试与 E2E 覆盖。
      console.warn(`[events-domain] 处理 core 事件失败，跳过该条（${event.event_type}）：`, err);
    }
  }

  function start(scope?: { serverBaseUrl?: string | null; accountId?: string | null }): void {
    if (coordinator) return;
    const accountId = scope?.accountId ?? ctx.authStore.getSnapshot().account?.user_id ?? null;
    coordinator = new ResumeCoordinator(
      ctx.client,
      { serverBaseUrl: scope?.serverBaseUrl ?? null, accountId },
      {
        onEvent: (event) => handleEvent(event),
        onResume: (ack) => {
          ctx.resumeStore.set((p) => ({
            ...p,
            status: "subscribed",
            cursor: ack.cursor,
            head: ack.head,
            reason: null,
            refetch: [],
          }));
        },
        onGap: (gap: ResumeGapContext) => {
          ctx.resumeStore.set((p) => ({
            ...p,
            status: "gap",
            cursor: gap.ack.cursor,
            head: gap.ack.head,
            reason: gap.reason,
            refetch: [...gap.refetch],
          }));
          void refetch(gap.refetch);
        },
        onUnavailable: (result) => {
          ctx.resumeStore.set((p) => ({ ...p, status: "unavailable", reason: result.code }));
          // 续订未知：保守全量重拉工作区四格，不伪造 gap:false。
          void refetch([
            ACTIONS.conversationsList,
            ACTIONS.relationsList,
            ACTIONS.requestsIncoming,
            ACTIONS.preferencesGet,
          ]);
        },
      },
    );
    coordinator.start();
  }

  function stop(): void {
    coordinator?.stop();
    coordinator = null;
    ctx.resumeStore.set((p) => ({ ...p, status: "idle" }));
  }

  function resetForBoundary(): void {
    coordinator?.resetForBoundary();
  }

  /** gap 时按桥给的 refetch action 清单重拉对应投影；未知 action 只记录不臆造参数。 */
  async function refetch(actionIds: string[]): Promise<void> {
    const tasks: Array<Promise<unknown>> = [];
    for (const id of actionIds) {
      const task = refetchOne(id);
      if (task) {
        // 单个投影重拉失败不得中断其余重拉，但必须留可观测告警，不许空体吞错（#637 P1-5）。
        tasks.push(
          task.catch((err) => {
            console.warn(`[events-domain] 重拉投影失败（${id}）：`, err);
          }),
        );
      }
    }
    await Promise.allSettled(tasks);
  }

  function refetchOne(id: string): Promise<unknown> | null {
    switch (id) {
      case ACTIONS.conversationsList:
        return deps.listConversations();
      case ACTIONS.relationsList:
        return deps.listContacts();
      case ACTIONS.requestsIncoming:
        return deps.listIncomingRequests();
      case ACTIONS.preferencesGet:
        return deps.getPreferences();
      case ACTIONS.messagesPage: {
        const active = ctx.messageStore.getSnapshot().activeConvId;
        return active ? deps.pageActiveMessages(active) : null;
      }
      default:
        // 其它域（钱包/通话/视频等）由对应页面自行订阅，service 不臆造参数。
        return null;
    }
  }

  return { start, stop, resetForBoundary, refetch };
}
