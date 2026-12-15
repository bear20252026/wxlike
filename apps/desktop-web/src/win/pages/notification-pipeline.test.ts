/**
 * 缺口8：入站消息通知管线单测。
 * 覆盖纯决策（入站/前台聚焦/免打扰/去重）与控制器（系统通道成功、失败不伪造、
 * 同会话合并、历史不补弹、outgoing 不弹）。不依赖 React / 真实桥。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  IncomingMessageNotifier,
  decideIncomingNotification,
  previewText,
  type NotifyConversationStore,
  type NotifyMessageStore,
  type NotifyMessageLike,
  type NotifyConvLike,
} from "./notification-pipeline";

class FakeStore<T> {
  private listeners = new Set<() => void>();
  constructor(private snap: T) {}
  subscribe = (cb: () => void): (() => void) => {
    this.listeners.add(cb);
    return () => {
      this.listeners.delete(cb);
    };
  };
  snapshot = (): T => this.snap;
  set(snap: T): void {
    this.snap = snap;
    this.listeners.forEach((l) => l());
  }
}

function msg(partial: Partial<NotifyMessageLike> & { msg_id: string }): NotifyMessageLike {
  return {
    conv_id: "g1",
    direction: "in",
    sender: { name: "张三" },
    body: { kind: "text", text: "在吗" },
    created_at_ms: "1700000000000",
    ...partial,
  };
}

function makeHarness(opts: {
  messages?: Record<string, NotifyMessageLike[]>;
  convs?: NotifyConvLike[];
  activeConvId?: string | null;
  focused?: boolean;
  now?: number;
  notifySystem?: ReturnType<typeof vi.fn>;
} = {}) {
  const messageStore: NotifyMessageStore & {
    set: (s: { byConv: Record<string, NotifyMessageLike[]>; activeConvId: string | null }) => void;
  } = new FakeStore({
    byConv: opts.messages ?? {},
    activeConvId: opts.activeConvId ?? null,
  });
  const conversationStore: NotifyConversationStore & {
    set: (s: { items: NotifyConvLike[] }) => void;
  } = new FakeStore({ items: opts.convs ?? [] });

  const notifySystem =
    opts.notifySystem ?? vi.fn(async () => ({ shown: true }));
  const onCard = vi.fn();
  let currentNow = opts.now ?? 1_000;
  const notifier = new IncomingMessageNotifier({
    messageStore,
    conversationStore,
    notifySystem: notifySystem as (title: string, body: string) => Promise<{ shown: boolean }>,
    isFocused: () => opts.focused ?? false,
    now: () => currentNow,
    onCard,
    dedupMs: 3000,
  });
  return {
    notifier,
    messageStore,
    conversationStore,
    notifySystem,
    onCard,
    setNow: (n: number) => {
      currentNow = n;
    },
  };
}

describe("decideIncomingNotification 纯决策", () => {
  const base = {
    msgId: "m1",
    convId: "g1",
    direction: "in",
    activeConvId: null,
    focused: false,
    muted: false,
    now: 1000,
    lastNotifyAt: 0,
    dedupMs: 3000,
  };

  it("入站且非聚焦/非免打扰/窗口外 → ok", () => {
    expect(decideIncomingNotification(base)).toEqual({ notify: true, reason: "ok" });
  });
  it("outgoing 不通知", () => {
    expect(decideIncomingNotification({ ...base, direction: "out" })).toEqual({
      notify: false,
      reason: "outgoing",
    });
  });
  it("前台聚焦且正在看该会话 → active-focused 不重复弹", () => {
    expect(decideIncomingNotification({ ...base, focused: true, activeConvId: "g1" })).toEqual({
      notify: false,
      reason: "active-focused",
    });
  });
  it("前台聚焦但在别的会话 → 仍通知", () => {
    expect(decideIncomingNotification({ ...base, focused: true, activeConvId: "g2" })).toEqual({
      notify: true,
      reason: "ok",
    });
  });
  it("免打扰会话 → muted", () => {
    expect(decideIncomingNotification({ ...base, muted: true })).toEqual({
      notify: false,
      reason: "muted",
    });
  });
  it("同会话短窗内重复 → deduped；超过窗口 → ok", () => {
    expect(decideIncomingNotification({ ...base, lastNotifyAt: 200, now: 1000 })).toEqual({
      notify: false,
      reason: "deduped",
    });
    expect(decideIncomingNotification({ ...base, lastNotifyAt: 0, now: 3001 })).toEqual({
      notify: true,
      reason: "ok",
    });
  });
});

describe("previewText", () => {
  it("优先正文文本，无文本按类型给中性占位", () => {
    expect(previewText(msg({ msg_id: "m1", body: { kind: "text", text: "  你好 " } }))).toBe("你好");
    expect(previewText(msg({ msg_id: "m2", body: { kind: "image" } }))).toBe("[图片]");
    expect(previewText(msg({ msg_id: "m3", body: { kind: "file", name: "a.pdf" } }))).toBe("[文件] a.pdf");
  });
});

describe("IncomingMessageNotifier 控制器", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("新入站消息调系统桥并产出 systemDelivered=true 的卡片", async () => {
    const h = makeHarness({ convs: [{ conv_id: "g1", title: "产品群" }] });
    h.notifier.start();
    h.messageStore.set({ byConv: { g1: [msg({ msg_id: "m1" })] }, activeConvId: null });

    await vi.waitFor(() => expect(h.onCard).toHaveBeenCalledTimes(1));
    expect(h.notifySystem).toHaveBeenCalledWith("张三", "在吗");
    const card = h.onCard.mock.calls[0][0];
    expect(card.convId).toBe("g1");
    expect(card.title).toBe("张三");
    expect(card.systemDelivered).toBe(true);
  });

  it("系统桥失败时卡片 systemDelivered=false 且带错误，不伪造送达", async () => {
    const failing = vi.fn(async () => {
      throw new Error("platform_plugin_err: 通知权限被拒");
    });
    const h = makeHarness({ notifySystem: failing });
    h.notifier.start();
    h.messageStore.set({ byConv: { g1: [msg({ msg_id: "m1" })] }, activeConvId: null });

    await vi.waitFor(() => expect(h.onCard).toHaveBeenCalledTimes(1));
    const card = h.onCard.mock.calls[0][0];
    expect(card.systemDelivered).toBe(false);
    expect(card.systemError).toContain("platform_plugin_err");
  });

  it("同一会话短时间多条消息合并为一次系统通知", async () => {
    const h = makeHarness({ now: 1000 });
    h.notifier.start();
    h.messageStore.set({
      byConv: {
        g1: [msg({ msg_id: "m1", body: { kind: "text", text: "第一条" } }), msg({ msg_id: "m2", body: { kind: "text", text: "第二条" } })],
      },
      activeConvId: null,
    });

    await vi.waitFor(() => expect(h.notifySystem).toHaveBeenCalledTimes(1));
    expect(h.onCard).toHaveBeenCalledTimes(1);
    expect(h.notifySystem).toHaveBeenCalledWith("张三", "第一条");
  });

  it("免打扰会话不触发系统通知", () => {
    const h = makeHarness({ convs: [{ conv_id: "g1", muted: true }] });
    h.notifier.start();
    h.messageStore.set({ byConv: { g1: [msg({ msg_id: "m1" })] }, activeConvId: null });
    expect(h.notifySystem).not.toHaveBeenCalled();
    expect(h.onCard).not.toHaveBeenCalled();
  });

  it("前台聚焦当前会话不弹；切到别的会话后新消息仍弹", async () => {
    const h = makeHarness({ focused: true, activeConvId: "g1" });
    h.notifier.start();
    h.messageStore.set({ byConv: { g1: [msg({ msg_id: "m1" })] }, activeConvId: "g1" });
    expect(h.notifySystem).not.toHaveBeenCalled();

    h.messageStore.set({ byConv: { g2: [msg({ msg_id: "m2", conv_id: "g2" })] }, activeConvId: "g1" });
    await vi.waitFor(() => expect(h.notifySystem).toHaveBeenCalledTimes(1));
  });

  it("start 前已存在的历史消息标记已见，不补弹；之后新消息才弹", async () => {
    const h = makeHarness({ messages: { g1: [msg({ msg_id: "old" })] } });
    h.notifier.start();
    expect(h.notifySystem).not.toHaveBeenCalled();

    h.messageStore.set({
      byConv: { g1: [msg({ msg_id: "old" }), msg({ msg_id: "new" })] },
      activeConvId: null,
    });
    await vi.waitFor(() => expect(h.notifySystem).toHaveBeenCalledTimes(1));
  });

  it("outgoing 消息不触发通知", () => {
    const h = makeHarness();
    h.notifier.start();
    h.messageStore.set({
      byConv: { g1: [msg({ msg_id: "m1", direction: "out" })] },
      activeConvId: null,
    });
    expect(h.notifySystem).not.toHaveBeenCalled();
    expect(h.onCard).not.toHaveBeenCalled();
  });

  it("stop 后不再响应 store 变化", () => {
    const h = makeHarness();
    h.notifier.start();
    h.notifier.stop();
    h.messageStore.set({ byConv: { g1: [msg({ msg_id: "m1" })] }, activeConvId: null });
    expect(h.notifySystem).not.toHaveBeenCalled();
  });
});
