/**
 * G03 桌面聊天三块（本地历史 / 会话管理 / 秘密聊天）的 action id 与类型。
 *
 * 注册协议（desktop-bridge-contract.md 第七节）：这些 id **不**写进 shell 的
 * `ACTIONS`（shell/core-contract.ts 由 W1 独占），由本 feature 自己持有；
 * R1 在 `ui/src-tauri/src/core_bridge/domains/chat.inc` 注册处理器与路由臂，
 * W1 把 id 登记进 shell ACTIONS 映射。在那之前，fixture/旧桥会回 NOT_IMPLEMENTED，
 * UI 必须如实显示"尚未接入"，不得伪造成功。
 */

export const CHAT_ACTIONS = {
  // 本地历史
  historyPage: "messaging.history.page",
  historySearch: "messaging.history.search",
  historyJump: "messaging.history.jump",
  historyRetentionGet: "messaging.history.retention.get",
  historyRetentionSet: "messaging.history.retention.set",
  historyPurge: "messaging.history.purge",
  historyClear: "messaging.history.clear",
  historyStats: "messaging.history.stats",
  // 会话管理
  sessionList: "messaging.session.list",
  sessionPin: "messaging.session.pin",
  sessionMute: "messaging.session.mute",
  sessionArchive: "messaging.session.archive",
  sessionMarkUnread: "messaging.session.mark_unread",
  sessionMarkRead: "messaging.session.mark_read",
  sessionDeleteLocal: "messaging.session.delete_local",
  sessionRestore: "messaging.session.restore",
  sessionDeleteEverywhere: "messaging.session.delete_everywhere",
  sessionBatch: "messaging.session.batch",
  sessionRecoverWindow: "messaging.session.recover_window",
  // 秘密聊天
  secretAgree: "secret.session.agree",
  secretEnable: "secret.session.enable",
  secretStatus: "secret.session.status",
  secretDisable: "secret.session.disable",
  secretExitClear: "secret.session.exit_clear",
  secretMessageBurn: "secret.message.burn",
  secretMessageTick: "secret.message.tick",
  secretPolicyGet: "secret.policy.get",
} as const;

/** 本地历史消息行（与桥 chat.inc / wxlike-message LocalHistoryRow 对齐的前端投影）。 */
export interface HistoryMessage {
  msg_id: string;
  conv_id: string;
  seq: number;
  sender: string;
  kind: string;
  text: string;
  media_id?: string;
  quote_of?: string;
  sent_at_ms: number;
  source?: string;
}

export interface HistoryPageData {
  items: HistoryMessage[];
  next_before_seq: number | null;
  has_more: boolean;
  source: "local" | string;
}

export interface HistorySearchHit {
  msg_id: string;
  conv_id: string;
  seq: number;
  sender: string;
  kind: string;
  snippet: string;
  sent_at_ms: number;
}

export interface HistorySearchData {
  items: HistorySearchHit[];
  next_after_id?: number | null;
  has_more?: boolean;
}

export interface HistoryJumpData {
  conv_id: string;
  target_seq: number;
  items: HistoryMessage[];
  target_index: number | null;
  source: string;
}

export interface RetentionPolicyData {
  conv_id: string;
  retention_days: number;
  max_messages: number;
  source: "default" | "global" | "conv" | string;
}

/** 会话批量操作单条命令。 */
export interface SessionBatchOp {
  action: "pin" | "mute" | "archive" | "mark_read" | "delete_local" | "restore";
  conv_id: string;
  value?: boolean;
}

export interface SessionBatchResultItem {
  conv_id: string;
  action: string;
  ok: boolean;
  error?: string;
}

export interface SessionBatchData {
  total: number;
  succeeded: number;
  failed: number;
  results: SessionBatchResultItem[];
}

export interface LocalDeleteData {
  deleted: boolean;
  idempotent?: boolean;
  conv_id: string;
  recover_until_ms: number;
  recoverable: boolean;
  window_ms: number;
}

export interface SecretPolicyData {
  screenshot_blocked: boolean;
  forward_disabled: boolean;
  copy_disabled: boolean;
  exit_clear: boolean;
  burn_after_read: boolean;
  enforcement: string;
}

export interface SecretStatusData {
  conv_id: string;
  enabled: boolean;
  agreement: "unavailable" | "negotiating" | "active" | string;
  reason: string;
  policy: SecretPolicyData;
}

export interface SecretBurnData {
  armed: boolean;
  conv_id: string;
  msg_id: string;
  burn_at_ms: number;
  ttl_ms: number;
  persisted: boolean;
}

/** 桥返回 NOT_IMPLEMENTED 时，UI 用它识别"能力未接入"并展示真实文案。 */
export function isNotImplementedError(error: { code?: string; message?: string } | null | undefined): boolean {
  return error?.code === "NOT_IMPLEMENTED";
}

/** 从错误里取可展示文案（桥 message 已含中文原因）。 */
export function errorText(error: { message?: string } | null | undefined, fallback: string): string {
  return error?.message?.trim() || fallback;
}
