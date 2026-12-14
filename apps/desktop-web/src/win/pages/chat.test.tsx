/**
 * win 新壳聊天页（ChatContent）会话驱动单测。
 *
 * 验收口径：
 *  - 真实态（非 demo）标题只能来自 useConversation() 的服务端会话对象；
 *    旧的硬编码群 ID 集合、标题查表函数与 fixture 群公告文案不得参与真实渲染；
 *  - 真实群（conv.kind === "group"）出现群入口，成员面板走 relations.group.members；
 *  - 真实单聊不出现任何群入口 / 公告条；
 *  - 演示态（isDemoMode()）仍渲染 fixture 标题、公告与群入口，视觉基线不回归。
 *
 * 测试只经 win/service barrel + ChatContent；MembersPanel 真实分支直接用
 * getWinCoreClient() 单例，这里用 vi.mock 把它接到同一个 fake core 上。
 */
import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
  type CoreClient,
  type DesktopAppService,
} from "../service";
import { createFakeCore, ok, fail, domainError, type FakeCore } from "../service/test-utils";
import { __setDemoModeForTest } from "../demo";
import { ToastProvider } from "../ui";
import { ChatContent } from "./chat";

/* MembersPanel 真实分支经 getWinCoreClient() 取 client；测试把它替换成 fake client。
 * 变量名以 mock 开头，满足 vitest hoist 对 vi.mock 工厂的引用限制。 */
const mockWinClient: { current: CoreClient | null } = { current: null };

vi.mock("../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../service")>();
  return {
    ...actual,
    getWinCoreClient: () => mockWinClient.current ?? actual.getWinCoreClient(),
    // MembersPanel 等统一经 getWinBridgeApi()；测试接到同一个 fake core。
    getWinBridgeApi: () =>
      actual.createWinBridgeApi(mockWinClient.current ?? actual.getWinCoreClient()),
  };
});

type RouteReq = { action_id: string; params?: unknown };

function makeService(route?: (req: RouteReq) => unknown): {
  fake: FakeCore;
  service: DesktopAppService;
} {
  const fake = createFakeCore((req) => (route?.(req) ?? ok({})) as never);
  const client = createCoreClient({ core: fake.handle });
  const service = createAppService({
    client,
    now: () => 1_700_000_000_000,
    uuid: () => "fixed-uuid-1",
  });
  mockWinClient.current = client;
  return { fake, service };
}

function renderChat(service: DesktopAppService, ui: ReactNode) {
  return render(
    <DesktopAppServiceProvider service={service}>
      <ToastProvider>{ui}</ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

/** 真实态默认路由：会话列表空、消息分页空、已读/草稿等其余 action 成功。 */
function defaultRoute(req: RouteReq) {
  if (req.action_id === "messaging.conversations.list") {
    return ok({ items: [] });
  }
  if (req.action_id === "messaging.messages.page") {
    return ok({ items: [], next_cursor: null, has_more: false });
  }
  return ok({});
}

function serverConv(overrides: Partial<Record<string, unknown>> & { conv_id: string; kind: string; title: string }) {
  return {
    unread: 0,
    pinned: false,
    muted: false,
    last_preview: "",
    last_at_ms: "",
    draft: "",
    ...overrides,
  };
}

beforeEach(() => {
  __setDemoModeForTest(false);
  window.location.hash = "#/chats/g1";
});

afterEach(() => {
  __setDemoModeForTest(null);
  mockWinClient.current = null;
  vi.restoreAllMocks();
});

describe("ChatContent 真实态（非 demo）", () => {
  it("群聊：标题取自服务端 conv.title，群入口出现，fixture 标题与公告不渲染", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "服务端真实群名" });
    const { service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderChat(service, <ChatContent chatId="g1" />);

    // 标题只能是服务端会话对象的 title
    expect(await screen.findByText("服务端真实群名")).toBeInTheDocument();

    // 群相关入口按 conv.kind === "group" 出现
    expect(screen.getByRole("button", { name: "聊天信息" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "语音通话" })).toBeInTheDocument();
    // 真实态群设置入口显式命名“聊天设置”（演示态才保留“更多”基线）
    expect(screen.getByRole("button", { name: "聊天设置" })).toBeInTheDocument();
    expect(document.querySelector(".wx-c2-header-qr")).toBeInTheDocument();

    // fixture 群标题 / 演示标题不得冒充真实标题
    expect(screen.queryByText("妙手（CatPaw）用户交流群11（157）")).toBeNull();
    expect(screen.queryByText("ClawBot AI")).toBeNull();
    expect(screen.queryByText("WxLike 会话")).toBeNull();

    // 真实态桥无群公告字段：公告条整体隐藏，不读 fixture 群公告常量
    expect(screen.queryByText("CatPaw 用户交流群公告")).toBeNull();
    expect(document.querySelector(".wx-c2-announce")).toBeNull();
  });

  it("单聊：标题取自 conv.title，不出现任何群入口与公告条", async () => {
    const conv = serverConv({ conv_id: "d1", kind: "direct", title: "服务端单聊名" });
    const { service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();
    window.location.hash = "#/chats/d1";

    renderChat(service, <ChatContent chatId="d1" />);

    expect(await screen.findByText("服务端单聊名")).toBeInTheDocument();

    // 单聊不得出现群入口
    expect(screen.queryByRole("button", { name: "聊天信息" })).toBeNull();
    expect(screen.queryByRole("button", { name: "语音通话" })).toBeNull();
    expect(screen.queryByRole("button", { name: "更多" })).toBeNull();
    expect(document.querySelector(".wx-c2-header-qr")).toBeNull();

    // 单聊走普通聊天设置入口
    expect(screen.getByRole("button", { name: "聊天设置" })).toBeInTheDocument();

    // 无公告条
    expect(screen.queryByText("CatPaw 用户交流群公告")).toBeNull();
    expect(document.querySelector(".wx-c2-announce")).toBeNull();
  });

  it("真实群打开成员面板：走 relations.group.members 并渲染服务端成员，不 fallback fixture", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "服务端真实群名" });
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") return ok({ items: [conv] });
      if (req.action_id === "relations.group.members") {
        return ok({
          group_id: "g1",
          name: "桥返回群名",
          my_role: "owner",
          members: [
            { user_id: "u1", name: "成员甲", role: "member" },
            { user_id: "u2", name: "群主乙", role: "owner" },
          ],
        });
      }
      return defaultRoute(req);
    });
    await service.conversation.list();

    renderChat(service, <ChatContent chatId="g1" panel="members" />);

    // 真实请求返回的成员与群名
    expect(await screen.findByText("成员甲")).toBeInTheDocument();
    expect(screen.getByText("群主乙")).toBeInTheDocument();
    expect(screen.getByText("桥返回群名")).toBeInTheDocument();

    const memberCalls = fake.calls.filter((c) => c.action_id === "relations.group.members");
    expect(memberCalls).toHaveLength(1);
    expect(memberCalls[0].params).toMatchObject({ group_id: "g1" });

    // 不得回退到演示态 fixture 成员
    expect(screen.queryByText("妙手0…")).toBeNull();
    expect(screen.queryByText("添加成员（演示态）")).toBeNull();
  });

  it("真实群成员请求失败：显示真实错误态与重试，不 fallback 到 fixture 成员", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "服务端真实群名" });
    const { service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") return ok({ items: [conv] });
      if (req.action_id === "relations.group.members") {
        return fail(domainError("FORBIDDEN", "无权限查看成员"));
      }
      return defaultRoute(req);
    });
    await service.conversation.list();

    renderChat(service, <ChatContent chatId="g1" panel="members" />);

    expect(await screen.findByText(/群成员加载失败/)).toBeInTheDocument();
    expect(screen.getByText(/无权限查看成员/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();

    // 失败时绝不渲染 fixture 成员列表
    expect(screen.queryByText("妙手0…")).toBeNull();
    expect(screen.queryByText("添加成员（演示态）")).toBeNull();
  });

  it("单聊即便手改 URL 带 panel=members，也不触发 relations.group.members", async () => {
    const conv = serverConv({ conv_id: "d1", kind: "direct", title: "服务端单聊名" });
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();
    window.location.hash = "#/chats/d1?panel=members";

    renderChat(service, <ChatContent chatId="d1" panel="members" />);

    await screen.findByText("服务端单聊名");
    expect(fake.calls.some((c) => c.action_id === "relations.group.members")).toBe(false);
    expect(screen.queryByRole("complementary", { name: "群成员" })).toBeNull();
  });
});

describe("ChatContent 演示态（isDemoMode）", () => {
  it("c7 群聊仍渲染 fixture 标题、公告条与群入口，且不发真实 action", () => {
    __setDemoModeForTest(true);
    const { fake, service } = makeService(() => ok({}));

    renderChat(service, <ChatContent chatId="c7" />);

    expect(screen.getByText("妙手（CatPaw）用户交流群11（157）")).toBeInTheDocument();
    expect(screen.getByText("CatPaw 用户交流群公告")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "聊天信息" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "语音通话" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "更多" })).toBeInTheDocument();
    expect(document.querySelector(".wx-c2-announce")).toBeInTheDocument();

    // 演示态只渲染 fixture，不调任何真实 core action
    expect(fake.calls).toHaveLength(0);
  });

  it("c1 单聊保留 ClawBot AI 标题与 AI 角标，不渲染公告条", () => {
    __setDemoModeForTest(true);
    const { service } = makeService(() => ok({}));

    renderChat(service, <ChatContent chatId="c1" />);

    expect(screen.getByText("ClawBot AI")).toBeInTheDocument();
    expect(document.querySelector(".wx-c2-header__ai")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "聊天设置" })).toBeInTheDocument();
    expect(screen.queryByText("CatPaw 用户交流群公告")).toBeNull();
    expect(document.querySelector(".wx-c2-announce")).toBeNull();
  });
});

describe("ChatContent 真实态头部按钮（r2/web 去演示态泄漏）", () => {
  beforeEach(() => {
    window.location.hash = "#/chats/g1";
    __setDemoModeForTest(false);
  });
  afterEach(() => __setDemoModeForTest(null));

  it("群头部：语音通话禁用并提示未接入；聊天设置打开真实群设置弹窗；头部无“演示态”字样", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "服务端真实群名" });
    const { service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();
    renderChat(service, <ChatContent chatId="g1" />);
    await screen.findByText("服务端真实群名");

    const voice = screen.getByRole("button", { name: "语音通话" });
    expect(voice).toBeDisabled();
    expect(voice).toHaveAttribute("title", "当前版本未接入");

    // 真实态头部不允许出现“演示态”文案
    const header = document.querySelector(".wx-header");
    expect(header?.textContent).not.toContain("演示态");

    // 聊天设置 → 真实 GroupSettingsModal（置顶开关来自 service 快照）
    fireEvent.click(screen.getByRole("button", { name: "聊天设置" }));
    expect(await screen.findByRole("switch", { name: "置顶聊天" })).toBeInTheDocument();
  });

  it("单聊头部：聊天设置可打开弹窗（置顶/免打扰），不弹演示态 toast", async () => {
    const conv = serverConv({ conv_id: "d1", kind: "direct", title: "服务端单聊名" });
    const { service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();
    window.location.hash = "#/chats/d1";
    renderChat(service, <ChatContent chatId="d1" />);
    await screen.findByText("服务端单聊名");

    fireEvent.click(screen.getByRole("button", { name: "聊天设置" }));
    expect(await screen.findByRole("switch", { name: "消息免打扰" })).toBeInTheDocument();
    // 真实设置弹窗内不得出现演示态文案
    expect(screen.queryByText(/演示态/)).toBeNull();
  });

  it("无选中会话的紧凑空态：真实态标题中性、设置按钮禁用，不泄漏 ClawBot AI", () => {
    const { service } = makeService(() => ok({}));
    renderChat(service, <ChatContent />);
    // jsdom 默认 innerWidth=1024 → medium 紧凑壳分支
    expect(screen.getByText("会话")).toBeInTheDocument();
    expect(screen.queryByText("ClawBot AI")).toBeNull();
    const gear = screen.getByRole("button", { name: "聊天设置" });
    expect(gear).toBeDisabled();
    expect(gear).toHaveAttribute("title", expect.stringContaining("当前版本未接入"));
  });
});

describe("ChatContent 草稿切会话保存/恢复最小闭环", () => {
  beforeEach(() => {
    window.location.hash = "#/chats/g1";
    __setDemoModeForTest(false);
  });
  afterEach(() => __setDemoModeForTest(null));

  it("切会话时保存旧会话草稿（messaging.draft.save）并拉取新会话草稿（messaging.draft.get）", async () => {
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") return ok({ items: [] });
      if (req.action_id === "messaging.messages.page") {
        return ok({ items: [], next_cursor: null, has_more: false });
      }
      return ok({});
    });
    const { rerender } = renderChat(service, <ChatContent chatId="g1" />);

    const textarea = await screen.findByLabelText("输入消息");
    fireEvent.change(textarea, { target: { value: "未发送的草稿" } });

    // 切到 g2：ChatContent 重渲染，草稿生命周期 hook 先清理 g1（save）再进入 g2（get）。
    // 注意 rerender 会替换整棵根树，必须重新带上 Provider/Toast 包裹。
    window.location.hash = "#/chats/g2";
    rerender(
      <DesktopAppServiceProvider service={service}>
        <ToastProvider>
          <ChatContent chatId="g2" />
        </ToastProvider>
      </DesktopAppServiceProvider>,
    );

    await waitFor(() => {
      const saveCalls = fake.calls.filter((c) => c.action_id === "messaging.draft.save");
      expect(
        saveCalls.some(
          (c) =>
            (c.params as { conv_id?: string }).conv_id === "g1" &&
            (c.params as { text?: string }).text === "未发送的草稿",
        ),
      ).toBe(true);
    });
    await waitFor(() => {
      expect(
        fake.calls.some(
          (c) => c.action_id === "messaging.draft.get" && (c.params as { conv_id?: string }).conv_id === "g2",
        ),
      ).toBe(true);
    });
  });
});

describe("ChatContent 演示态头部行为保持不变", () => {
  beforeEach(() => {
    window.location.hash = "#/chats/c7";
    __setDemoModeForTest(true);
  });
  afterEach(() => __setDemoModeForTest(null));

  it("群头部保留“更多”入口，语音通话可点并弹演示态 toast", async () => {
    const { service } = makeService(() => ok({}));
    renderChat(service, <ChatContent chatId="c7" />);
    expect(screen.getByRole("button", { name: "更多" })).toBeEnabled();
    const voice = screen.getByRole("button", { name: "语音通话" });
    expect(voice).toBeEnabled();
    fireEvent.click(voice);
    expect(await screen.findByText("语音通话（演示态）")).toBeInTheDocument();
  });
});
