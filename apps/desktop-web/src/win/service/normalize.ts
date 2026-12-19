/**
 * 桥响应 → 桌面领域模型的防御性归一化（不臆造字段，缺失回落安全默认）。
 * 从旧 app-service.ts 拆出，纯函数、无副作用，便于 Node 单测。
 */
import type {
  AccountInfo,
  ChatMessage,
  CommonGroup,
  Contact,
  ContactProfile,
  Conversation,
  FriendRequest,
  MessageBody,
  Preferences,
  ServerConfig,
} from "./domain-types";

export function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
}

export function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value : fallback;
}

export function asNumber(value: unknown, fallback = 0): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

export function asBool(value: unknown, fallback = false): boolean {
  return typeof value === "boolean" ? value : fallback;
}

export function normalizeAccount(raw: unknown): AccountInfo | null {
  const r = asRecord(raw);
  const userId = asString(r.user_id);
  if (!userId) return null;
  return {
    user_id: userId,
    name: asString(r.name, userId),
    avatar: asString(r.avatar) || undefined,
    device_id: asString(r.device_id) || undefined,
    session_id: asString(r.session_id) || undefined,
  };
}

export function normalizeConversation(raw: unknown): Conversation {
  const r = asRecord(raw);
  return {
    conv_id: asString(r.conv_id),
    kind: asString(r.kind, "direct"),
    title: asString(r.title, asString(r.conv_id, "会话")),
    unread: asNumber(r.unread),
    pinned: asBool(r.pinned),
    muted: asBool(r.muted),
    last_preview: asString(r.last_preview),
    last_at_ms: asString(r.last_at_ms),
    draft: asString(r.draft),
  };
}

export function normalizeMessage(raw: unknown): ChatMessage {
  const r = asRecord(raw);
  const sender = asRecord(r.sender);
  const body = asRecord(r.body);
  return {
    msg_id: asString(r.msg_id),
    client_msg_id: asString(r.client_msg_id) || undefined,
    conv_id: asString(r.conv_id),
    seq: r.seq !== undefined ? String(r.seq) : undefined,
    sender: { user_id: asString(sender.user_id), name: asString(sender.name, asString(sender.user_id)) },
    direction: r.direction === "out" ? "out" : "in",
    body: body as MessageBody,
    state: "SENT",
    created_at_ms: asString(r.created_at_ms),
  };
}

export function normalizeContact(raw: unknown): Contact {
  const r = asRecord(raw);
  const tags = Array.isArray(r.tags) ? r.tags.map((t) => asString(t)).filter(Boolean) : [];
  return {
    user_id: asString(r.user_id),
    name: asString(r.name, asString(r.user_id)),
    tags,
    star: asBool(r.star),
    online: asBool(r.online),
    blocked: asBool(r.blocked),
  };
}

export function normalizeFriendRequest(raw: unknown): FriendRequest {
  const r = asRecord(raw);
  const from = asRecord(r.from);
  return {
    request_id: asString(r.request_id),
    from: { user_id: asString(from.user_id), name: asString(from.name, asString(from.user_id)) },
    message: asString(r.message),
    status: asString(r.status, "PENDING"),
    created_at_ms: asString(r.created_at_ms),
  };
}

export function normalizeCommonGroup(raw: unknown): CommonGroup {
  const r = asRecord(raw);
  return {
    group_id: asString(r.group_id, asString(r.groupId, asString(r.id))),
    name: asString(r.name, asString(r.group_name, "群聊")),
  };
}

export function normalizeContactProfile(raw: unknown, fallbackUserId: string): ContactProfile {
  const r = asRecord(raw);
  const groups = Array.isArray(r.common_groups)
    ? r.common_groups.map(normalizeCommonGroup).filter((g) => g.group_id)
    : [];
  return {
    user_id: asString(r.user_id, fallbackUserId),
    name: asString(r.name, fallbackUserId),
    avatar: asString(r.avatar),
    signature: asString(r.signature),
    note: asString(r.note),
    common_groups: groups,
  };
}

export function normalizePreferences(raw: unknown): Preferences {
  return asRecord(raw) as Preferences;
}

export function normalizeServerConfig(raw: unknown): ServerConfig {
  const r = asRecord(raw);
  return {
    base_url: asString(r.base_url),
    default_base_url: asString(r.default_base_url) || undefined,
    source: asString(r.source) || undefined,
    configurable: asBool(r.configurable, true),
  };
}

export function sortConversations(items: Conversation[]): Conversation[] {
  return [...items].sort(
    (a, b) => Number(b.pinned) - Number(a.pinned) || b.last_at_ms.localeCompare(a.last_at_ms),
  );
}

/** 消息的全部身份键：服务端 msg_id 与本地 client_msg_id 都可用于去重/合并。 */
function messageIdentityKeys(m: ChatMessage): string[] {
  const keys: string[] = [];
  if (m.msg_id) keys.push(`msg:${m.msg_id}`);
  if (m.client_msg_id) keys.push(`client:${m.client_msg_id}`);
  return keys;
}

/**
 * 按 msg_id / client_msg_id 合并消息，去重并保持时间顺序（新消息追加到末尾）。
 *
 * 同时索引两种身份键：本地乐观行（msg_id 为 `local-*`）与服务端回显
 * （真实 msg_id + 同一 client_msg_id）必须合并成同一条，而不是各留一份造成重复；
 * 服务端归一化缺失的 client_msg_id/idempotency_key 不得用 undefined 覆盖本地
 * 乐观行的幂等关联字段，否则分页刷新后无法再按 client_msg_id 重试（#637 P1-5）。
 */
export function mergeMessages(existing: ChatMessage[], incoming: ChatMessage[]): ChatMessage[] {
  const result: ChatMessage[] = [];
  const index = new Map<string, number>();
  const remember = (m: ChatMessage, pos: number): void => {
    for (const key of messageIdentityKeys(m)) index.set(key, pos);
  };
  for (const m of existing) {
    const pos = result.length;
    result.push(m);
    remember(m, pos);
  }
  for (const inc of incoming) {
    const hit =
      (inc.msg_id ? index.get(`msg:${inc.msg_id}`) : undefined) ??
      (inc.client_msg_id ? index.get(`client:${inc.client_msg_id}`) : undefined);
    if (hit === undefined) {
      const pos = result.length;
      result.push(inc);
      remember(inc, pos);
      continue;
    }
    const prev = result[hit];
    const merged: ChatMessage = {
      ...prev,
      ...inc,
      // 归一化会把缺失字段显式写成 undefined；这里回退保留本地已有值。
      msg_id: inc.msg_id || prev.msg_id,
      client_msg_id: inc.client_msg_id || prev.client_msg_id,
      idempotency_key: inc.idempotency_key || prev.idempotency_key,
      error: inc.error !== undefined ? inc.error : prev.error,
    };
    // 服务端回显确认发送成功（state=SENT）时，必须清除本地乐观行遗留的发送错误，
    // 否则已送达消息仍带着旧 error 显示失败/重试（issue #653 问题 8）。
    if (merged.state === "SENT") {
      merged.error = null;
    }
    result[hit] = merged;
    remember(merged, hit);
  }
  return result;
}
