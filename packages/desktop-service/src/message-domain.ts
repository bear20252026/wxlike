/**
 * message 域：分页拉取、乐观发送、失败重试（复用幂等键）、撤回、转发、已读回执。
 * 发送先追加 PENDING，服务端接受才落 SENT；失败落 FAILED 并保留重试入口，绝不冒充已发送。
 */
import { ACTIONS } from "../../../apps/desktop-web/src/shell/core-contract";
import type { ServiceContext } from "../../../apps/desktop-web/src/win/service/context";
import { ServiceError, stableIdempotencyKey } from "../../../apps/desktop-web/src/win/service/errors";
import { asBool, asNumber, mergeMessages, normalizeMessage } from "../../../apps/desktop-web/src/win/service/normalize";
import type { ChatMessage, MessageActions, MessageBody, MessageSendState, MessageState } from "../../../apps/desktop-web/src/win/service/domain-types";
import type { DomainStore } from "../../../apps/desktop-web/src/win/service/domain-store";

export interface MessageDomain {
  store: DomainStore<MessageState>;
  actions: MessageActions;
}

export function createMessageDomain(ctx: ServiceContext): MessageDomain {
  const store = ctx.messageStore;

  function toServiceError(error: unknown, actionId: string): ServiceError {
    if (error instanceof ServiceError) return error;
    return new ServiceError({ code: "UNKNOWN", message: String(error), actionId, requestId: "local" });
  }

  function select(convId: string): void {
    store.set((p) => ({ ...p, activeConvId: convId }));
  }

  async function page(convId: string, before?: string | number | null): Promise<ChatMessage[]> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, activeConvId: convId, loading: true, error: null }));
    try {
      const data = await ctx.client.call<{ items?: unknown[]; next_cursor?: unknown; has_more?: boolean }>(
        ACTIONS.messagesPage,
        { conv_id: convId, limit: 30, before: before ?? null },
      );
      if (ctx.isStale(gen)) return [];
      const items = (Array.isArray(data.items) ? data.items : []).map(normalizeMessage);
      store.set((p) => {
        const existing = p.byConv[convId] ?? [];
        const merged = mergeMessages(existing, items);
        return {
          ...p,
          activeConvId: convId,
          byConv: { ...p.byConv, [convId]: merged },
          nextCursor: { ...p.nextCursor, [convId]: data.next_cursor != null ? String(data.next_cursor) : null },
          hasMore: { ...p.hasMore, [convId]: asBool(data.has_more) },
          loading: false,
          error: null,
        };
      });
      return items;
    } catch (error) {
      if (ctx.isStale(gen)) return [];
      const se = toServiceError(error, ACTIONS.messagesPage);
      store.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  function appendMessage(message: ChatMessage): void {
    store.set((p) => ({
      ...p,
      byConv: { ...p.byConv, [message.conv_id]: [...(p.byConv[message.conv_id] ?? []), message] },
    }));
  }

  function replaceMessageByClientId(convId: string, clientMsgId: string, next: ChatMessage): void {
    // 只按本地 client_msg_id 精确替换乐观行；不能再用 `m.msg_id === next.msg_id`
    // 兜底；否则服务端历史里恰好同 msg_id 的另一条消息会被乐观发送对象过度覆盖
    // （issue #637 P1-5）。乐观行在 send/retrySend 时必带 client_msg_id。
    store.set((p) => ({
      ...p,
      byConv: {
        ...p.byConv,
        [convId]: (p.byConv[convId] ?? []).map((m) =>
          m.client_msg_id === clientMsgId ? next : m,
        ),
      },
    }));
  }

  /** 按服务端 msg_id 跨会话定位并补丁一条消息（retryServer 只有 msg_id，没有 convId）。 */
  function patchMessageByServerId(msgId: string, patch: (m: ChatMessage) => ChatMessage): void {
    store.set((p) => {
      let touched = false;
      const byConv: MessageState["byConv"] = {};
      for (const [convId, list] of Object.entries(p.byConv)) {
        let changed = false;
        const nextList = list.map((m) => {
          if (m.msg_id !== msgId) return m;
          changed = true;
          return patch(m);
        });
        if (changed) {
          touched = true;
          byConv[convId] = nextList;
        } else {
          byConv[convId] = list;
        }
      }
      return touched ? { ...p, byConv } : p;
    });
  }

  async function executeSend(
    gen: number,
    convId: string,
    base: ChatMessage,
    clientMsgId: string,
    idempotencyKey: string,
  ): Promise<ChatMessage> {
    try {
      const data = await ctx.client.call<{ msg_id?: string; client_msg_id?: string; state?: string }>(
        ACTIONS.messageSend,
        { conv_id: convId, body: base.body, client_msg_id: clientMsgId },
        { idempotencyKey },
      );
      if (ctx.isStale(gen)) return base;
      const accepted = data.state === "SERVER_ACCEPTED";
      const sent: ChatMessage = {
        ...base,
        msg_id: data.msg_id || base.msg_id,
        state: accepted ? "SENT" : "PENDING", // LOCAL_QUEUED 仍在排队，绝不冒充已发送
        error: null,
      };
      replaceMessageByClientId(convId, clientMsgId, sent);
      return sent;
    } catch (error) {
      if (ctx.isStale(gen)) return base;
      const se = toServiceError(error, ACTIONS.messageSend);
      // 失败落 FAILED 并保留 idempotency_key / client_msg_id，重试入口可用；绝不显示已发送。
      replaceMessageByClientId(convId, clientMsgId, { ...base, state: "FAILED", error: se });
      throw se;
    }
  }

  async function send(
    convId: string,
    body: MessageBody,
    opts?: { clientMsgId?: string; idempotencyKey?: string },
  ): Promise<ChatMessage> {
    const gen = ctx.generation;
    const clientMsgId = opts?.clientMsgId ?? ctx.uuid();
    // 同一逻辑消息的幂等键：action + conv + clientMsgId；重试复用，绝不每次换 key。
    const idempotencyKey = opts?.idempotencyKey ?? stableIdempotencyKey(ACTIONS.messageSend, convId, clientMsgId);
    const pending: ChatMessage = {
      msg_id: `local-${clientMsgId}`,
      client_msg_id: clientMsgId,
      conv_id: convId,
      sender: { user_id: ctx.authStore.getSnapshot().account?.user_id ?? "me", name: "我" },
      direction: "out",
      body,
      state: "PENDING",
      created_at_ms: new Date(ctx.now()).toISOString(),
      idempotency_key: idempotencyKey,
    };
    appendMessage(pending);
    return executeSend(gen, convId, pending, clientMsgId, idempotencyKey);
  }

  /** 失败消息重试：复用原 client_msg_id 与幂等键，重新走 messaging.send（服务端去重）。 */
  async function retrySend(convId: string, clientMsgId: string): Promise<ChatMessage> {
    const existing = (store.getSnapshot().byConv[convId] ?? []).find(
      (m) => m.client_msg_id === clientMsgId,
    );
    if (!existing) {
      throw new ServiceError({
        code: "VALIDATION",
        message: "找不到待重试的消息",
        actionId: ACTIONS.messageRetry,
        requestId: "local",
      });
    }
    const key = existing.idempotency_key ?? stableIdempotencyKey(ACTIONS.messageSend, convId, clientMsgId);
    const gen = ctx.generation;
    const retrying: ChatMessage = { ...existing, state: "PENDING", error: null, idempotency_key: key };
    replaceMessageByClientId(convId, clientMsgId, retrying);
    return executeSend(gen, convId, retrying, clientMsgId, key);
  }

  /**
   * 服务端 outbox 重排队（已有服务端 msg_id 的 LOCAL_QUEUED 消息）。
   * 桥返回 `{ msg_id, state: "LOCAL_QUEUED" }`：仅重新入本地 outbox，并非已送达，
   * 因此本地行回到 PENDING 并清错误，绝不在这里冒充 SENT；失败保持排队态并上抛给 UI。
   */
  async function retryServer(msgId: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.messageRetry, msgId);
    try {
      const data = await ctx.client.call<{ msg_id?: string; state?: string }>(
        ACTIONS.messageRetry,
        { msg_id: msgId },
        { idempotencyKey: key },
      );
      if (ctx.isStale(gen)) return;
      const queued = data?.state === "LOCAL_QUEUED" || data?.state === "PENDING";
      patchMessageByServerId(msgId, (m) => ({
        ...m,
        state: queued ? "PENDING" : m.state,
        error: null,
        msg_id: data?.msg_id || m.msg_id,
      }));
    } catch (error) {
      if (ctx.isStale(gen)) return;
      const se = toServiceError(error, ACTIONS.messageRetry);
      // 重发失败仍保持服务端排队态（PENDING + 服务端 msg_id），UI 继续显示
      // “重发”按钮可再试；不能落成本地 FAILED（那会切到重发 messaging.send 的错误入口）。
      patchMessageByServerId(msgId, (m) => ({ ...m, error: se }));
      throw se;
    }
  }

  async function recall(convId: string, msgId: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.messageRecall, convId, msgId);
    await ctx.client.call<unknown>(ACTIONS.messageRecall, { conv_id: convId, msg_id: msgId }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return;
    store.set((p) => ({
      ...p,
      byConv: {
        ...p.byConv,
        [convId]: (p.byConv[convId] ?? []).map((m) =>
          m.msg_id === msgId ? { ...m, state: "RECALLED" as MessageSendState } : m,
        ),
      },
    }));
  }

  async function forward(fromConvId: string, msgIds: string[], targetConvIds: string[]): Promise<number> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(
      ACTIONS.messageForward,
      fromConvId,
      msgIds.join(","),
      targetConvIds.join(","),
    );
    const data = await ctx.client.call<{ created?: number }>(
      ACTIONS.messageForward,
      { from_conv_id: fromConvId, msg_ids: msgIds, target_conv_ids: targetConvIds },
      { idempotencyKey: key },
    );
    if (ctx.isStale(gen)) return 0;
    return asNumber(data.created);
  }

  async function markRead(convId: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.messageRead, convId);
    await ctx.client.call<unknown>(ACTIONS.messageRead, { conv_id: convId }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return;
    ctx.conversationStore.set((p) => ({
      ...p,
      unreadTotal: Math.max(0, p.unreadTotal - (p.items.find((c) => c.conv_id === convId)?.unread ?? 0)),
      items: p.items.map((c) => (c.conv_id === convId ? { ...c, unread: 0 } : c)),
    }));
  }

  const actions: MessageActions = {
    page,
    select,
    send,
    retrySend,
    retryServer,
    recall,
    forward,
    markRead,
  };

  return { store, actions };
}
