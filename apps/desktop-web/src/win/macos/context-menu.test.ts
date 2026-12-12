/**
 * 缺口9：macOS 右键菜单接真单测（纯菜单构建函数，不渲染独立 React root）。
 * 锁定：
 *  - 会话行：data-conv-id 驱动，置顶/免打扰/已读走 service，删除因无桥禁用并给原因；
 *  - 联系人行：data-user-id 驱动，星标走 contact.setStar；
 *  - 收藏卡：data-fav-id 驱动，打开触发卡片 click，取消收藏派发 wx:remove-favorite；
 *  - 消息气泡：撤回仅本人未撤回消息可用并调 message.recall，转发保留 wx:forward-message，
 *    收藏走 favorite.add，引用因无桥禁用；
 *  - 缺 data-* 标识（演示 fixture）时写操作一律禁用，不再用行下标映射 fixture。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  buildChatRowMenu,
  buildContactMenu,
  buildFavMenu,
  buildMessageMenu,
  type ContextMenuService,
} from "./context-menu";

const goMock = vi.fn((..._args: unknown[]) => undefined);
const toastMock = vi.fn((..._args: unknown[]) => undefined);
const addFavoriteNoteMock = vi.fn(async (..._args: unknown[]) => undefined);

vi.mock("../router", () => ({ go: (...a: unknown[]) => goMock(...a) }));
vi.mock("./toast", () => ({ showMacToast: (...a: unknown[]) => toastMock(...a) }));
vi.mock("./host", () => ({ hostSaveFile: vi.fn(async () => null) }));
vi.mock("../pages/favorites/favorites-api", () => ({
  addFavoriteNote: (...a: unknown[]) => addFavoriteNoteMock(...a),
}));

function makeDeps(overrides: {
  convs?: Array<{ conv_id: string; title?: string; pinned?: boolean; muted?: boolean }>;
  contacts?: Array<{ user_id: string; name?: string; star?: boolean }>;
} = {}): ContextMenuService {
  return {
    conversation: {
      snapshot: vi.fn(() => ({ items: overrides.convs ?? [] })),
      select: vi.fn(),
      setPinned: vi.fn(async () => undefined),
      setMuted: vi.fn(async () => undefined),
    },
    message: {
      markRead: vi.fn(async () => undefined),
      recall: vi.fn(async () => undefined),
    },
    contact: {
      snapshot: vi.fn(() => ({ items: overrides.contacts ?? [] })),
      setStar: vi.fn(async () => undefined),
    },
  };
}

function rowWithName(tag: string, cls: string, attr: [string, string], name: string): HTMLElement {
  const el = document.createElement(tag);
  el.className = cls;
  el.setAttribute(attr[0], attr[1]);
  const nameEl = document.createElement("span");
  nameEl.className = "wx-row__name";
  nameEl.textContent = name;
  el.appendChild(nameEl);
  return el;
}

function findItem(items: ReturnType<typeof buildChatRowMenu>, label: string) {
  const item = items.find((i) => i.label === label);
  if (!item) throw new Error(`menu item not found: ${label}; got ${items.map((i) => i.label).join("|")}`);
  return item;
}

beforeEach(() => {
  vi.clearAllMocks();
});

describe("buildChatRowMenu 会话行", () => {
  it("真实会话：打开/置顶/免打扰/已读走 service，删除禁用并说明无桥", async () => {
    const deps = makeDeps({ convs: [{ conv_id: "g1", title: "产品群", pinned: true, muted: false }] });
    const row = rowWithName("div", "wx-row", ["data-conv-id", "g1"], "产品群");
    const items = buildChatRowMenu(row, deps);

    findItem(items, "打开会话").onClick?.();
    expect(deps.conversation.select).toHaveBeenCalledWith("g1");
    expect(goMock).toHaveBeenCalledWith("/chats/g1");

    // pinned=true → 文案“取消置顶”，点击 setPinned(g1,false)。
    findItem(items, "取消置顶").onClick?.();
    await vi.waitFor(() => expect(deps.conversation.setPinned).toHaveBeenCalledWith("g1", false));

    findItem(items, "消息免打扰").onClick?.();
    await vi.waitFor(() => expect(deps.conversation.setMuted).toHaveBeenCalledWith("g1", true));

    findItem(items, "标记为已读").onClick?.();
    await vi.waitFor(() => expect(deps.message.markRead).toHaveBeenCalledWith("g1"));

    const del = findItem(items, "删除会话");
    expect(del.disabled).toBe(true);
    expect(del.title).toContain("conversation.delete");
  });

  it("缺少 data-conv-id（演示行）：写操作禁用，仅保留复制名称", () => {
    const deps = makeDeps();
    const row = rowWithName("div", "wx-row", ["data-other", "x"], "演示群");
    const items = buildChatRowMenu(row, deps);
    expect(findItem(items, "打开会话").disabled).toBe(true);
    expect(findItem(items, "置顶会话").disabled).toBe(true);
    expect(findItem(items, "消息免打扰").disabled).toBe(true);
    expect(findItem(items, "标记为已读").disabled).toBe(true);
    expect(deps.conversation.setPinned).not.toHaveBeenCalled();
  });
});

describe("buildContactMenu 联系人行", () => {
  it("真实联系人：星标切换走 contact.setStar", async () => {
    const deps = makeDeps({ contacts: [{ user_id: "u1", name: "张三", star: true }] });
    const row = rowWithName("div", "wx-row contacts-person", ["data-user-id", "u1"], "张三");
    const items = buildContactMenu(row, deps);

    expect(findItem(items, "取消星标").disabled).toBe(false);
    findItem(items, "取消星标").onClick?.();
    await vi.waitFor(() => expect(deps.contact.setStar).toHaveBeenCalledWith("u1", false));

    findItem(items, "发消息").onClick?.();
    expect(goMock).toHaveBeenCalledWith("/contacts/u1");
  });

  it("缺少 data-user-id：星标禁用", () => {
    const deps = makeDeps();
    const row = rowWithName("div", "wx-row contacts-person", ["data-other", "x"], "某人");
    const items = buildContactMenu(row, deps);
    expect(findItem(items, "星标朋友").disabled).toBe(true);
  });
});

describe("buildFavMenu 收藏卡", () => {
  it("打开收藏触发卡片 click；取消收藏派发 wx:remove-favorite", () => {
    const card = document.createElement("article");
    card.className = "fav-card";
    card.setAttribute("data-fav-id", "f1");
    const title = document.createElement("div");
    title.className = "fav-card__title";
    title.textContent = "收藏标题";
    card.appendChild(title);
    const clickSpy = vi.spyOn(card, "click").mockImplementation(() => undefined);
    const dispatchSpy = vi.spyOn(window, "dispatchEvent");

    const items = buildFavMenu(card);
    findItem(items, "打开收藏").onClick?.();
    expect(clickSpy).toHaveBeenCalled();

    findItem(items, "取消收藏").onClick?.();
    const removeEvent = dispatchSpy.mock.calls.find(
      (c) => (c[0] as Event).type === "wx:remove-favorite",
    )?.[0] as CustomEvent<{ id: string }> | undefined;
    expect(removeEvent).toBeDefined();
    expect(removeEvent?.detail).toEqual({ id: "f1" });
  });

  it("缺少 data-fav-id：取消收藏禁用", () => {
    const card = document.createElement("article");
    card.className = "fav-card";
    const items = buildFavMenu(card);
    expect(findItem(items, "取消收藏").disabled).toBe(true);
  });
});

describe("buildMessageMenu 消息气泡", () => {
  function bubble(attrs: Record<string, string>, text = "你好"): HTMLElement {
    const el = document.createElement("div");
    el.className = "wx-msg__bubble";
    Object.entries(attrs).forEach(([k, v]) => el.setAttribute(k, v));
    el.textContent = text;
    return el;
  }

  it("本人已发送消息：撤回调 message.recall，转发派发事件，收藏走 favorite.add", async () => {
    const deps = makeDeps();
    const el = bubble({
      "data-msg-id": "m1",
      "data-conv-id": "g1",
      "data-direction": "out",
      "data-state": "SENT",
    });
    const dispatchSpy = vi.spyOn(window, "dispatchEvent");
    const items = buildMessageMenu(el, deps);

    expect(findItem(items, "撤回").disabled).toBe(false);
    findItem(items, "撤回").onClick?.();
    await vi.waitFor(() => expect(deps.message.recall).toHaveBeenCalledWith("g1", "m1"));

    findItem(items, "转发").onClick?.();
    const fwd = dispatchSpy.mock.calls.find((c) => (c[0] as Event).type === "wx:forward-message")?.[0] as
      | CustomEvent<{ convId: string; msgId: string }>
      | undefined;
    expect(fwd?.detail).toEqual({ convId: "g1", msgId: "m1" });

    findItem(items, "收藏").onClick?.();
    await vi.waitFor(() => expect(addFavoriteNoteMock).toHaveBeenCalled());

    // 引用无桥：始终禁用并给原因。
    expect(findItem(items, "引用").disabled).toBe(true);
    expect(findItem(items, "引用").title).toContain("引用");
  });

  it("接收消息：撤回禁用（仅本人可撤回）", () => {
    const deps = makeDeps();
    const el = bubble({
      "data-msg-id": "m2",
      "data-conv-id": "g1",
      "data-direction": "in",
      "data-state": "SENT",
    });
    const items = buildMessageMenu(el, deps);
    expect(findItem(items, "撤回").disabled).toBe(true);
  });

  it("演示消息无 msgId：转发/收藏禁用，不派发事件", () => {
    const deps = makeDeps();
    const el = bubble({ "data-conv-id": "g1" });
    const items = buildMessageMenu(el, deps);
    expect(findItem(items, "转发").disabled).toBe(true);
    expect(findItem(items, "收藏").disabled).toBe(true);
  });
});
