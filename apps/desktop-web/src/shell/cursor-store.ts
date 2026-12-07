/**
 * 事件续传游标（lastCursor）的 sessionStorage 持久化。
 *
 * 为什么用 sessionStorage 而不是 localStorage：游标只在本次桌面会话的事件流里有效，
 * 服务器切换 / 退出登录 / 账号切换都会让旧游标失效；sessionStorage 随标签页会话结束
 * 自动清除，且按「服务器 + 账号」隔离键，绝不跨服务器/跨账号复用。
 *
 * 键形状：`wxlike-core-cursor:<serverBaseUrl>::<accountId>`。
 * 内存态由 AppStore 持有（每次收到 envelope.cursor 同步更新），这里只负责持久层。
 */
import type { EventCursor } from "./core-contract";

const CURSOR_PREFIX = "wxlike-core-cursor:";

export interface CursorScope {
  serverBaseUrl: string | null;
  accountId: string | null;
}

function sanitizePart(value: string | null): string {
  if (!value) return "default";
  // 只保留 URL/账号里安全的字符，避免键里出现分隔符/空白；截断防超长。
  const cleaned = value.replace(/[^a-zA-Z0-9._:/-]/g, "_").slice(0, 120);
  return cleaned || "default";
}

export function cursorStorageKey(scope: CursorScope): string {
  return `${CURSOR_PREFIX}${sanitizePart(scope.serverBaseUrl)}::${sanitizePart(scope.accountId)}`;
}

function storage(): Storage | null {
  try {
    return typeof globalThis.sessionStorage !== "undefined" ? globalThis.sessionStorage : null;
  } catch {
    // 隐私模式 / 存储被禁：退回纯内存，不影响本次订阅。
    return null;
  }
}

/** 读取指定服务器+账号的游标；损坏/缺失返回 null（不伪造位点）。 */
export function loadStoredCursor(scope: CursorScope): EventCursor | null {
  const store = storage();
  if (!store) return null;
  try {
    const raw = store.getItem(cursorStorageKey(scope));
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<EventCursor> | null;
    if (
      parsed &&
      typeof parsed.stream_id === "string" &&
      typeof parsed.cursor === "string" &&
      parsed.stream_id.length > 0 &&
      parsed.cursor.length > 0
    ) {
      return { stream_id: parsed.stream_id, cursor: parsed.cursor };
    }
    return null;
  } catch {
    return null;
  }
}

/** 持久化游标；存储不可用/配额满时静默降级为内存态（调用方仍持有内存游标）。 */
export function saveStoredCursor(scope: CursorScope, cursor: EventCursor): void {
  const store = storage();
  if (!store) return;
  try {
    store.setItem(cursorStorageKey(scope), JSON.stringify(cursor));
  } catch {
    /* 配额/隐私模式：忽略，内存游标仍可用于本次重连。 */
  }
}

/**
 * 清除游标。
 * - 传 scope：只清该服务器+账号的键；
 * - 不传：扫掉本前缀全部键——会话边界（退出/切号/切服务器/锁定）时调用，
 *   确保任何旧服务器/旧账号的游标都不会被下一次订阅复用。
 */
export function clearStoredCursor(scope?: CursorScope): void {
  const store = storage();
  if (!store) return;
  try {
    if (scope) {
      store.removeItem(cursorStorageKey(scope));
      return;
    }
    const keys: string[] = [];
    for (let i = 0; i < store.length; i += 1) {
      const key = store.key(i);
      if (key && key.startsWith(CURSOR_PREFIX)) keys.push(key);
    }
    for (const key of keys) store.removeItem(key);
  } catch {
    /* 存储不可用时无需处理。 */
  }
}
