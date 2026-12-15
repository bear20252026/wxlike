/**
 * conversation 域：会话列表、选中、过滤/搜索、置顶/免打扰、全部已读、草稿、确保会话。
 * 乐观更新失败必须精确回滚，绝不把"已置顶/已已读"假成功留在 UI。
 */
import { ACTIONS } from "../../shell/core-contract";
import type { ServiceContext } from "./context";
import { ServiceError, stableIdempotencyKey } from "./errors";
import { asString, normalizeConversation, sortConversations } from "./normalize";
import type { Conversation, ConversationActions, ConversationFilter, ConversationState } from "./domain-types";
import type { DomainStore } from "./domain-store";

export interface ConversationDomain {
  store: DomainStore<ConversationState>;
  actions: ConversationActions;
}

export function createConversationDomain(ctx: ServiceContext): ConversationDomain {
  const store = ctx.conversationStore;

  function toServiceError(error: unknown, actionId: string): ServiceError {
    if (error instanceof ServiceError) return error;
    return new ServiceError({ code: "UNKNOWN", message: String(error), actionId, requestId: "local" });
  }

  function patchConversation(convId: string, patch: Partial<Conversation>): void {
    store.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.conv_id === convId ? { ...c, ...patch } : c)),
    }));
  }

  function findConversation(convId: string): Conversation | undefined {
    return store.getSnapshot().items.find((c) => c.conv_id === convId);
  }

  async function list(filter?: ConversationFilter, query?: string): Promise<Conversation[]> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, loading: true, error: null, filter: filter ?? p.filter, query: query ?? p.query }));
    try {
      const data = await ctx.client.call<{ items?: unknown[]; next_cursor?: unknown; has_more?: boolean }>(
        ACTIONS.conversationsList,
        { filter: filter ?? "all", query: query ?? "", limit: 50, offset: 0 },
      );
      if (ctx.isStale(gen)) return [];
      const items = (Array.isArray(data.items) ? data.items : []).map(normalizeConversation);
      const sorted = sortConversations(items);
      store.set((p) => ({
        ...p,
        items: sorted,
        unreadTotal: sorted.reduce((sum, c) => sum + c.unread, 0),
        loading: false,
        loaded: true,
        error: null,
      }));
      return sorted;
    } catch (error) {
      if (ctx.isStale(gen)) return [];
      const se = toServiceError(error, ACTIONS.conversationsList);
      store.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  function select(id: string | null): void {
    store.set((p) => ({ ...p, selectedId: id }));
  }

  function setFilter(filter: ConversationFilter): void {
    store.set((p) => ({ ...p, filter }));
  }

  function setQuery(query: string): void {
    store.set((p) => ({ ...p, query }));
  }

  async function setPinned(convId: string, value: boolean): Promise<void> {
    const gen = ctx.generation;
    const prev = findConversation(convId);
    patchConversation(convId, { pinned: value }); // 乐观更新
    const key = stableIdempotencyKey(ACTIONS.conversationPin, convId, value);
    try {
      const data = await ctx.client.call<unknown>(
        ACTIONS.conversationPin,
        { conv_id: convId, value },
        { idempotencyKey: key },
      );
      if (ctx.isStale(gen)) return;
      patchConversation(convId, normalizeConversation(data));
    } catch (error) {
      if (ctx.isStale(gen)) return;
      patchConversation(convId, { pinned: prev?.pinned ?? !value }); // 回滚
      throw error;
    }
  }

  async function setMuted(convId: string, value: boolean): Promise<void> {
    const gen = ctx.generation;
    const prev = findConversation(convId);
    patchConversation(convId, { muted: value });
    const key = stableIdempotencyKey(ACTIONS.conversationMute, convId, value);
    try {
      const data = await ctx.client.call<unknown>(
        ACTIONS.conversationMute,
        { conv_id: convId, value },
        { idempotencyKey: key },
      );
      if (ctx.isStale(gen)) return;
      patchConversation(convId, normalizeConversation(data));
    } catch (error) {
      if (ctx.isStale(gen)) return;
      patchConversation(convId, { muted: prev?.muted ?? !value });
      throw error;
    }
  }

  async function readAll(): Promise<void> {
    const gen = ctx.generation;
    // 保存乐观更新前的完整列表，失败时逐条精确回滚（不能只还原总数）。
    const prevItems = store.getSnapshot().items;
    const prevUnread = store.getSnapshot().unreadTotal;
    store.set((p) => ({
      ...p,
      unreadTotal: 0,
      items: p.items.map((c) => ({ ...c, unread: 0 })),
    }));
    const key = stableIdempotencyKey(ACTIONS.conversationReadAll, "all");
    try {
      await ctx.client.call<unknown>(ACTIONS.conversationReadAll, {}, { idempotencyKey: key });
      if (ctx.isStale(gen)) return;
    } catch (error) {
      if (ctx.isStale(gen)) return;
      // 失败回滚到乐观前的列表与未读总数，绝不把"全部已读"假成功留在 UI。
      store.set((p) => ({ ...p, items: prevItems, unreadTotal: prevUnread }));
      throw error;
    }
  }

  async function getDraft(convId: string): Promise<string> {
    const data = await ctx.client.call<{ text?: string }>(ACTIONS.draftGet, { conv_id: convId });
    const text = asString(data.text);
    store.set((p) => ({ ...p, drafts: { ...p.drafts, [convId]: text } }));
    return text;
  }

  async function saveDraft(convId: string, text: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.draftSave, convId, text);
    await ctx.client.call<unknown>(ACTIONS.draftSave, { conv_id: convId, text }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return;
    store.set((p) => ({ ...p, drafts: { ...p.drafts, [convId]: text } }));
  }

  async function clearDraft(convId: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.draftClear, convId);
    await ctx.client.call<unknown>(ACTIONS.draftClear, { conv_id: convId }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return;
    store.set((p) => {
      const drafts = { ...p.drafts };
      delete drafts[convId];
      return { ...p, drafts };
    });
  }

  async function ensure(peerUserId: string): Promise<Conversation> {
    const data = await ctx.client.call<unknown>(ACTIONS.conversationEnsure, { user_id: peerUserId });
    const conv = normalizeConversation(data);
    store.set((p) => ({
      ...p,
      items: p.items.some((c) => c.conv_id === conv.conv_id)
        ? p.items.map((c) => (c.conv_id === conv.conv_id ? conv : c))
        : [conv, ...p.items],
    }));
    return conv;
  }

  const actions: ConversationActions = {
    list,
    select,
    setFilter,
    setQuery,
    setPinned,
    setMuted,
    readAll,
    getDraft,
    saveDraft,
    clearDraft,
    ensure,
  };

  return { store, actions };
}
