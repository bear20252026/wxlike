/**
 * 入站消息 → 桌面通知管线（缺口8）。
 *
 * 设计要点（与项目“真实链路”口径一致）：
 *  - 数据源是 service 已有的事件流投影（svc.message / svc.conversation 域快照），
 *    消息由 core 事件 message.created 经 service.startEvents 写入，本模块不另起轮询。
 *  - 纯决策函数 decideIncomingNotification 负责：仅入站、前台聚焦当前会话不重复弹、
 *    免打扰会话不弹、同一会话短时间窗口去重（多条消息合并为一条通知）。
 *  - 系统通知走 platform.notification.show（真实桥）；桥失败时卡片如实标记
 *    systemDelivered=false，绝不伪造“系统通知已送达”。应用内卡片由真实消息驱动，
 *    点击跳转到对应会话。
 *  - 本文件不依赖 React，便于 vitest 直接对控制器做失败路径/去重用例。
 */

import { sanitizeEmojiTokens } from "./chat/emoji-token";

export const NOTIFY_DEDUP_MS = 3000;

export interface NotifyMessageLike {
  msg_id: string;
  conv_id: string;
  direction: string;
  sender?: { name?: string } | null;
  body?: { kind?: string; text?: string; name?: string } | null;
  created_at_ms?: string | number;
}

export interface NotifyConvLike {
  conv_id: string;
  title?: string;
  muted?: boolean;
}

export interface NotifyMessageStore {
  subscribe(cb: () => void): () => void;
  snapshot(): { byConv: Record<string, NotifyMessageLike[]>; activeConvId?: string | null };
}

export interface NotifyConversationStore {
  subscribe(cb: () => void): () => void;
  snapshot(): { items: NotifyConvLike[] };
}

export interface NotifyCard {
  key: string;
  convId: string;
  title: string;
  body: string;
  /** 系统通知桥是否确认 shown=true；false 时 UI 必须如实提示“仅应用内提醒”。 */
  systemDelivered: boolean;
  systemError?: string;
}

export interface IncomingNotifyInput {
  msgId: string;
  convId: string;
  direction: string;
  activeConvId: string | null;
  focused: boolean;
  muted: boolean;
  now: number;
  lastNotifyAt: number;
  dedupMs: number;
}

export type NotifyDecisionReason =
  | "ok"
  | "outgoing"
  | "no-conv"
  | "active-focused"
  | "muted"
  | "deduped";

export interface NotifyDecision {
  notify: boolean;
  reason: NotifyDecisionReason;
}

/** 纯决策：一条消息是否应触发通知（不触碰桥/状态）。 */
export function decideIncomingNotification(input: IncomingNotifyInput): NotifyDecision {
  if (input.direction !== "in") return { notify: false, reason: "outgoing" };
  if (!input.convId) return { notify: false, reason: "no-conv" };
  // 窗口聚焦且用户正停留在该会话：不重复弹系统通知。
  if (input.focused && input.activeConvId === input.convId) {
    return { notify: false, reason: "active-focused" };
  }
  // 免打扰会话不弹。
  if (input.muted) return { notify: false, reason: "muted" };
  // 同一会话短时间内的多条入站消息合并为一条。
  // 注意：lastNotifyAt<=0 是“从未通知”的哨兵，不能当成近期时间戳；否则确定性小时钟
  // （如测试 now=1000、lastNotifyAt=0）会把首条消息误判为 deduped，导致通知根本不发。
  if (input.lastNotifyAt > 0 && input.now - input.lastNotifyAt < input.dedupMs) {
    return { notify: false, reason: "deduped" };
  }
  return { notify: true, reason: "ok" };
}

/** 从消息体提取通知预览文本；无文本时按类型给中性占位，不编造内容。 */
export function previewText(m: NotifyMessageLike): string {
  const text = m.body?.text?.trim();
  // 通知文案是纯文本：[emoji:0xx] 统一降级为 [表情]，避免 token 泄漏到系统通知。
  if (text) return sanitizeEmojiTokens(text);
  switch (m.body?.kind) {
    case "image":
      return "[图片]";
    case "file":
      return `[文件]${m.body?.name ? ` ${m.body.name}` : ""}`;
    case "voice":
      return "[语音消息]";
    case "video":
      return "[视频消息]";
    case "sticker":
      return "[表情]";
    default:
      return "[新消息]";
  }
}

export interface NotifierDeps {
  messageStore: NotifyMessageStore;
  conversationStore: NotifyConversationStore;
  /** 真实系统通知通道（platform.notification.show）；失败必须 reject。 */
  notifySystem: (title: string, body: string) => Promise<{ shown: boolean }>;
  isFocused: () => boolean;
  now?: () => number;
  onCard: (card: NotifyCard) => void;
  dedupMs?: number;
}

/**
 * 订阅消息/会话域快照，扫描新入站消息并产出通知卡片。
 * start() 时把已有消息标记为已见（历史消息不补弹），之后只处理增量。
 */
export class IncomingMessageNotifier {
  private readonly deps: NotifierDeps;
  private readonly seen = new Set<string>();
  private readonly lastNotifyAt: Record<string, number> = {};
  private unsubs: Array<() => void> = [];
  private started = false;

  constructor(deps: NotifierDeps) {
    this.deps = deps;
  }

  start(): void {
    if (this.started) return;
    this.started = true;
    this.seedSeen();
    this.unsubs.push(this.deps.messageStore.subscribe(() => this.scan()));
    this.unsubs.push(this.deps.conversationStore.subscribe(() => this.scan()));
    this.scan();
  }

  stop(): void {
    this.unsubs.forEach((u) => u());
    this.unsubs = [];
    this.started = false;
  }

  private seedSeen(): void {
    const snap = this.deps.messageStore.snapshot();
    Object.values(snap.byConv).forEach((list) => {
      list.forEach((m) => {
        if (m.msg_id) this.seen.add(m.msg_id);
      });
    });
  }

  private scan(): void {
    const msgSnap = this.deps.messageStore.snapshot();
    const convSnap = this.deps.conversationStore.snapshot();
    const mutedMap = new Map<string, boolean>();
    convSnap.items.forEach((c) => mutedMap.set(c.conv_id, Boolean(c.muted)));
    const focused = this.deps.isFocused();
    const now = this.deps.now ? this.deps.now() : Date.now();
    const dedupMs = this.deps.dedupMs ?? NOTIFY_DEDUP_MS;
    const activeConvId = msgSnap.activeConvId ?? null;

    Object.values(msgSnap.byConv).forEach((list) => {
      list.forEach((m) => {
        if (!m.msg_id || this.seen.has(m.msg_id)) return;
        this.seen.add(m.msg_id);
        const decision = decideIncomingNotification({
          msgId: m.msg_id,
          convId: m.conv_id,
          direction: m.direction,
          activeConvId,
          focused,
          muted: mutedMap.get(m.conv_id) ?? false,
          now,
          lastNotifyAt: this.lastNotifyAt[m.conv_id] ?? 0,
          dedupMs,
        });
        if (!decision.notify) return;
        // 同步占位去重窗口，避免同一轮扫描内同会话多条消息重复触发。
        this.lastNotifyAt[m.conv_id] = now;
        void this.emit(m);
      });
    });
  }

  private async emit(m: NotifyMessageLike): Promise<void> {
    const conv = this.deps.conversationStore
      .snapshot()
      .items.find((c) => c.conv_id === m.conv_id);
    const title = m.sender?.name?.trim() || conv?.title?.trim() || "新消息";
    const body = previewText(m);
    let systemDelivered = false;
    let systemError: string | undefined;
    try {
      const res = await this.deps.notifySystem(title, body);
      systemDelivered = Boolean(res?.shown);
      if (!systemDelivered) systemError = "系统通知桥未确认 shown=true";
    } catch (e) {
      systemError = e instanceof Error ? e.message : String(e);
    }
    this.deps.onCard({
      key: m.msg_id,
      convId: m.conv_id,
      title,
      body,
      systemDelivered,
      systemError,
    });
  }
}
