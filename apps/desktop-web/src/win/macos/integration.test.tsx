import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { render, waitFor } from "@testing-library/react";
import { __setDemoModeForTest } from "../demo";
import { hostCloseWindow, hostFocusWindow, hostSetBadge, onMacMenu, onNotificationClick } from "./host";
import {
  MacIntegration,
  NEW_CHAT_ROUTE,
  demoFixtureUnread,
  extractNotificationConvId,
  macMenuExtraAction,
  macMenuRoute,
  selectDockUnread,
} from "./integration";

/**
 * integration.tsx 挂在独立 React root，测试里直接渲染导出的 <MacIntegration/>。
 * 只 mock 宿主边界（./host）、路由副作用（../router go）与服务单例（../service），
 * 被测的 payload 提取 / 菜单路由 / 角标选择 / 回调接线全部跑真实逻辑。
 */
const hoisted = vi.hoisted(() => {
  const state = { unreadTotal: 12, loaded: true, loading: false, items: [] as unknown[] };
  return {
    state,
    subscribe: vi.fn(() => () => {}),
    list: vi.fn(async () => {}),
    hostSetBadge: vi.fn(async () => undefined),
    hostFocusWindow: vi.fn(async () => undefined),
    hostCloseWindow: vi.fn(async () => undefined),
    onNotificationClick: vi.fn(),
    onMacMenu: vi.fn(),
    go: vi.fn(),
    notifyCb: null as null | ((payload: unknown) => void),
    menuCb: null as null | ((id: string) => void),
  };
});

vi.mock("../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../service")>();
  return {
    ...actual,
    getDesktopAppService: () => ({
      conversation: {
        subscribe: hoisted.subscribe,
        snapshot: () => hoisted.state,
        list: hoisted.list,
      },
    }),
  };
});

vi.mock("./host", () => ({
  hostFocusWindow: hoisted.hostFocusWindow,
  hostSetBadge: hoisted.hostSetBadge,
  hostCloseWindow: hoisted.hostCloseWindow,
  onDragDrop: vi.fn(() => () => {}),
  onMacMenu: hoisted.onMacMenu,
  onNotificationClick: hoisted.onNotificationClick,
}));

vi.mock("../router", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../router")>();
  return { ...actual, go: hoisted.go };
});

beforeEach(() => {
  __setDemoModeForTest(false);
  window.location.hash = "#/chats";
  hoisted.state.unreadTotal = 12;
  hoisted.hostSetBadge.mockClear();
  hoisted.hostFocusWindow.mockClear();
  hoisted.hostCloseWindow.mockClear();
  hoisted.go.mockClear();
  hoisted.list.mockClear();
  hoisted.onNotificationClick.mockImplementation((cb: (payload: unknown) => void) => {
    hoisted.notifyCb = cb;
    return () => {};
  });
  hoisted.onMacMenu.mockImplementation((cb: (id: string) => void) => {
    hoisted.menuCb = cb;
    return () => {};
  });
});

afterEach(() => {
  __setDemoModeForTest(null);
  hoisted.notifyCb = null;
  hoisted.menuCb = null;
});

describe("纯函数：通知 id 提取 / 菜单路由 / 角标选择", () => {
  it("extractNotificationConvId 兼容顶层与嵌套 payload，取不到返回 null", () => {
    expect(extractNotificationConvId({ conv_id: "g9" })).toBe("g9");
    expect(extractNotificationConvId({ conversation_id: "d2" })).toBe("d2");
    expect(extractNotificationConvId({ convId: "c3" })).toBe("c3");
    expect(extractNotificationConvId({ payload: { conversation_id: "p1" } })).toBe("p1");
    expect(extractNotificationConvId({ data: { conv_id: "p2" } })).toBe("p2");
    expect(extractNotificationConvId({ notification: { convId: "p3" } })).toBe("p3");
    expect(extractNotificationConvId({})).toBeNull();
    expect(extractNotificationConvId(null)).toBeNull();
    expect(extractNotificationConvId("x")).toBeNull();
    expect(extractNotificationConvId({ conv_id: "   " })).toBeNull();
  });

  it("macMenuRoute：new_chat 走真实通讯录入口，不再静默跳 /chats", () => {
    expect(macMenuRoute("new_chat")).toBe(NEW_CHAT_ROUTE);
    expect(macMenuRoute("new_chat")).toBe("/contacts");
    expect(macMenuRoute("preferences")).toBe("/settings");
    expect(macMenuRoute("find")).toBe("/chats");
    expect(macMenuRoute("unknown")).toBeNull();
  });

  it("macMenuExtraAction：find 聚焦搜索、close_window 关窗，其余无副作用", () => {
    expect(macMenuExtraAction("find")).toBe("focus-search");
    expect(macMenuExtraAction("close_window")).toBe("close-window");
    expect(macMenuExtraAction("new_chat")).toBeNull();
    expect(macMenuExtraAction("preferences")).toBeNull();
    expect(macMenuExtraAction("unknown")).toBeNull();
  });

  it("selectDockUnread：真实态取服务层 unreadTotal，演示态取 fixture 求和", () => {
    expect(selectDockUnread(false, 12)).toBe(12);
    expect(selectDockUnread(true, 12)).toBe(demoFixtureUnread());
    // CHATS 未读：c5=1、c7=3、c8=1、c12=2，合计 7
    expect(demoFixtureUnread()).toBe(7);
  });
});

describe("MacIntegration 组件接线", () => {
  it("真实态 Dock 角标上报服务层 unreadTotal", async () => {
    render(<MacIntegration />);
    await waitFor(() => expect(hostSetBadge).toHaveBeenCalledWith(12));
  });

  it("通知点击按真实 conv id 跳转；无 id 回会话列表，绝不硬编码 c1", async () => {
    render(<MacIntegration />);
    await waitFor(() => expect(onNotificationClick).toHaveBeenCalled());

    hoisted.notifyCb?.({ conv_id: "g9" });
    expect(hostFocusWindow).toHaveBeenCalled();
    expect(hoisted.go).toHaveBeenCalledWith("/chats/g9");

    hoisted.go.mockClear();
    hoisted.notifyCb?.({ payload: { conversation_id: "d2" } });
    expect(hoisted.go).toHaveBeenCalledWith("/chats/d2");

    hoisted.go.mockClear();
    hoisted.notifyCb?.({});
    expect(hoisted.go).toHaveBeenCalledWith("/chats");
    expect(hoisted.go).not.toHaveBeenCalledWith("/chats/c1");
  });

  it("new_chat 菜单跳通讯录；preferences/find 保持原路由", async () => {
    render(<MacIntegration />);
    await waitFor(() => expect(onMacMenu).toHaveBeenCalled());

    hoisted.menuCb?.("new_chat");
    expect(hoisted.go).toHaveBeenCalledWith("/contacts");

    hoisted.go.mockClear();
    hoisted.menuCb?.("preferences");
    expect(hoisted.go).toHaveBeenCalledWith("/settings");

    hoisted.go.mockClear();
    hoisted.menuCb?.("find");
    expect(hoisted.go).toHaveBeenCalledWith("/chats");
  });

  it("find 广播 wx:focus-search；close_window 走宿主关窗；new_chat 不再广播悬空 wx:new-chat", async () => {
    render(<MacIntegration />);
    await waitFor(() => expect(onMacMenu).toHaveBeenCalled());

    const focusEvents: Event[] = [];
    const onFocus = (e: Event) => focusEvents.push(e);
    const newChatEvents: Event[] = [];
    const onNewChat = (e: Event) => newChatEvents.push(e);
    window.addEventListener("wx:focus-search", onFocus);
    window.addEventListener("wx:new-chat", onNewChat);

    hoisted.menuCb?.("find");
    expect(focusEvents).toHaveLength(1);
    expect(hoisted.go).toHaveBeenCalledWith("/chats");

    hoisted.menuCb?.("close_window");
    expect(hostCloseWindow).toHaveBeenCalled();

    hoisted.menuCb?.("new_chat");
    expect(hoisted.go).toHaveBeenCalledWith("/contacts");
    // 旧 main.tsx 路径会广播无人监听的 wx:new-chat；收敛后必须为 0。
    expect(newChatEvents).toHaveLength(0);

    window.removeEventListener("wx:focus-search", onFocus);
    window.removeEventListener("wx:new-chat", onNewChat);
  });

  it("演示态角标保留 fixture 求和（7），不读真实 unreadTotal", async () => {
    __setDemoModeForTest(true);
    hoisted.state.unreadTotal = 99;
    render(<MacIntegration />);
    await waitFor(() => expect(hostSetBadge).toHaveBeenCalledWith(7));
  });
});
