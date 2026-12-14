/**
 * contact 域：联系人列表、好友请求、发送/接受/拒绝、拉黑、星标、资料、备注、共同群。
 * 星标/备注先乐观改快照，失败精确回滚；写操作带确定性幂等键。
 */
import { ACTIONS } from "../../shell/core-contract";
import type { ServiceContext } from "./context";
import { ServiceError, stableIdempotencyKey } from "./errors";
import {
  asString,
  normalizeCommonGroup,
  normalizeContact,
  normalizeContactProfile,
  normalizeFriendRequest,
} from "./normalize";
import type { Contact, ContactActions, ContactProfile, ContactState, CommonGroup, FriendRequest } from "./domain-types";
import type { DomainStore } from "./domain-store";

export interface ContactDomain {
  store: DomainStore<ContactState>;
  actions: ContactActions;
}

export function createContactDomain(ctx: ServiceContext): ContactDomain {
  const store = ctx.contactStore;

  function toServiceError(error: unknown, actionId: string): ServiceError {
    if (error instanceof ServiceError) return error;
    return new ServiceError({ code: "UNKNOWN", message: String(error), actionId, requestId: "local" });
  }

  async function list(query?: string, star?: boolean, tag?: string): Promise<Contact[]> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await ctx.client.call<{ items?: unknown[]; tags?: unknown[] }>(ACTIONS.relationsList, {
        query: query ?? "",
        star: star ?? false,
        tag: tag ?? "",
      });
      if (ctx.isStale(gen)) return [];
      const items = (Array.isArray(data.items) ? data.items : []).map(normalizeContact);
      const tags = Array.isArray(data.tags) ? data.tags.map((t) => asString(t)).filter(Boolean) : [];
      store.set((p) => ({ ...p, items, tags, loading: false, loaded: true, error: null }));
      return items;
    } catch (error) {
      if (ctx.isStale(gen)) return [];
      const se = toServiceError(error, ACTIONS.relationsList);
      store.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async function incomingRequests(): Promise<FriendRequest[]> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await ctx.client.call<unknown>(ACTIONS.requestsIncoming, {});
      if (ctx.isStale(gen)) return [];
      const rows = Array.isArray(data) ? data : [];
      const requests = rows.map(normalizeFriendRequest);
      store.set((p) => ({ ...p, requests, loading: false, loaded: true, error: null }));
      return requests;
    } catch (error) {
      if (ctx.isStale(gen)) return [];
      const se = toServiceError(error, ACTIONS.requestsIncoming);
      store.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async function sendRequest(userId: string, message: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.requestSend, userId);
    await ctx.client.call<unknown>(ACTIONS.requestSend, { user_id: userId, message }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return;
  }

  async function acceptRequest(requestId: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.requestAccept, requestId);
    await ctx.client.call<unknown>(ACTIONS.requestAccept, { request_id: requestId }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return;
    store.set((p) => ({ ...p, requests: p.requests.filter((r) => r.request_id !== requestId) }));
  }

  async function declineRequest(requestId: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.requestDecline, requestId);
    await ctx.client.call<unknown>(ACTIONS.requestDecline, { request_id: requestId }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return;
    store.set((p) => ({ ...p, requests: p.requests.filter((r) => r.request_id !== requestId) }));
  }

  async function block(userId: string): Promise<void> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.relationBlock, userId);
    // `blocked: true` 是必须的：桥对缺失该字段按 false 处理，会走 DELETE（取消拉黑），语义相反。
    await ctx.client.call<unknown>(
      ACTIONS.relationBlock,
      { user_id: userId, blocked: true },
      { idempotencyKey: key },
    );
    if (ctx.isStale(gen)) return;
    store.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.user_id === userId ? { ...c, blocked: true } : c)),
    }));
  }

  /** 星标/取消星标（relations.star.set）；先乐观改快照，失败精确回滚到旧 star。 */
  async function setStar(userId: string, star: boolean): Promise<Contact> {
    const gen = ctx.generation;
    const prev = store.getSnapshot().items.find((c) => c.user_id === userId);
    store.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.user_id === userId ? { ...c, star } : c)),
    }));
    const key = stableIdempotencyKey(ACTIONS.relationStar, userId, star);
    try {
      const data = await ctx.client.call<unknown>(
        ACTIONS.relationStar,
        { user_id: userId, star },
        { idempotencyKey: key },
      );
      if (ctx.isStale(gen)) {
        return prev ?? { user_id: userId, name: userId, tags: [], star, online: false, blocked: false };
      }
      const updated = normalizeContact(data);
      store.set((p) => ({
        ...p,
        items: p.items.some((c) => c.user_id === userId)
          ? p.items.map((c) => (c.user_id === userId ? { ...c, ...updated } : c))
          : [...p.items, updated],
      }));
      return updated;
    } catch (error) {
      if (ctx.isStale(gen)) throw error;
      store.set((p) => ({
        ...p,
        items: p.items.map((c) => (c.user_id === userId ? { ...c, star: prev?.star ?? !star } : c)),
      }));
      throw error;
    }
  }

  /** 联系人资料（relations.profile）：昵称/头像/签名/备注；签名服务端未下发时为空串。 */
  async function getProfile(userId: string): Promise<ContactProfile> {
    const gen = ctx.generation;
    const data = await ctx.client.call<unknown>(ACTIONS.relationProfile, { user_id: userId });
    if (ctx.isStale(gen)) {
      return { user_id: userId, name: userId, avatar: "", signature: "", note: "", common_groups: [] };
    }
    return normalizeContactProfile(data, userId);
  }

  /** 备注编辑（relations.note.set → PUT /api/friends/{id}/remark）；乐观同步列表名，失败回滚。 */
  async function setNote(userId: string, note: string): Promise<void> {
    const gen = ctx.generation;
    const prev = store.getSnapshot().items.find((c) => c.user_id === userId);
    const optimisticName = note.trim() || userId;
    store.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.user_id === userId ? { ...c, name: optimisticName } : c)),
    }));
    const key = stableIdempotencyKey(ACTIONS.relationNote, userId);
    try {
      await ctx.client.call<unknown>(
        ACTIONS.relationNote,
        { user_id: userId, note },
        { idempotencyKey: key },
      );
      if (ctx.isStale(gen)) return;
    } catch (error) {
      if (ctx.isStale(gen)) throw error;
      store.set((p) => ({
        ...p,
        items: p.items.map((c) => (c.user_id === userId ? { ...c, name: prev?.name ?? userId } : c)),
      }));
      throw error;
    }
  }

  /** 共同群（relations.common_groups）：桥遍历我的群并核对成员，返回 [{group_id,name}]。 */
  async function commonGroups(userId: string): Promise<CommonGroup[]> {
    const gen = ctx.generation;
    const data = await ctx.client.call<unknown>(ACTIONS.commonGroups, { user_id: userId });
    if (ctx.isStale(gen)) return [];
    return Array.isArray(data) ? data.map(normalizeCommonGroup).filter((g) => g.group_id) : [];
  }

  const actions: ContactActions = {
    list,
    incomingRequests,
    sendRequest,
    acceptRequest,
    declineRequest,
    block,
    setStar,
    getProfile,
    setNote,
    commonGroups,
  };

  return { store, actions };
}
