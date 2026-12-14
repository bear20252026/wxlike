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

/** 按 msg_id/client_msg_id 合并消息，去重并保持时间顺序（新消息追加到末尾）。 */
export function mergeMessages(existing: ChatMessage[], incoming: ChatMessage[]): ChatMessage[] {
  const map = new Map<string, ChatMessage>();
  for (const m of existing) {
    const key = m.msg_id || m.client_msg_id || "";
    if (key) map.set(key, m);
  }
  for (const m of incoming) {
    const key = m.msg_id || m.client_msg_id || "";
    if (!key) continue;
    const prev = map.get(key);
    map.set(key, prev ? { ...prev, ...m } : m);
  }
  return Array.from(map.values());
}
