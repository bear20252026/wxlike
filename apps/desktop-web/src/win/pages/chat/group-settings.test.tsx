/**
 * GroupSettingsModal 双模式测试（r2/web 去演示态泄漏）。
 *
 * 真实态验收：
 *  - 置顶 / 免打扰走 service 真实 action（messaging.conversation.pin/mute），
 *    开关状态来自 useConversation() 快照，点击后乐观更新；
 *  - 群改名服务端无路由：群名输入框禁用、不发带 name 的 settings.set；
 *  - 群公告 / 添加成员走 relations.group.announcement.set / member.add；
 *  - 群成员按钮回调到聊天页真实成员面板；
 *  - 桥没有的写操作（外观/字体/语言/翻译/自动翻译/只读文件/搜索历史）一律 disabled，
 *    并可见“当前版本未接入”，不允许纯本地开关假装生效。
 * 演示态验收：保留原本地开关 + demo toast 基线，不渲染真实态控件。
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
} from "../../service";
import { createFakeCore, ok, type FakeCore } from "../../service/test-utils";
import { __setDemoModeForTest } from "../../demo";
import { ToastProvider } from "../../ui";
import { GroupSettingsModal } from "./group-settings";

const mockWinClient: { current: CoreClient | null } = { current: null };

vi.mock("../../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../service")>();
  return {
    ...actual,
    getWinCoreClient: () => mockWinClient.current ?? actual.getWinCoreClient(),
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

function renderModal(service: DesktopAppService, ui: ReactNode) {
  return render(
    <DesktopAppServiceProvider service={service}>
      <ToastProvider>{ui}</ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

function serverConv(overrides: Record<string, unknown>) {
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

function defaultRoute(req: RouteReq) {
  if (req.action_id === "messaging.conversations.list") return ok({ items: [] });
  // 真实 Rust handler（messaging.inc act_messaging_conversation_pin）成功后返回
  // 带 pinned/muted 布尔的完整 conv；fake 必须模拟该响应，service 才不会把标志归一化回 false。
  if (req.action_id === "messaging.conversation.pin") {
    const p = (req.params ?? {}) as { conv_id?: string; value?: boolean };
    return ok({
      conv_id: p.conv_id ?? "g1",
      kind: "group",
      title: "真实群名",
      pinned: Boolean(p.value),
      muted: false,
    });
  }
  if (req.action_id === "messaging.conversation.mute") {
    const p = (req.params ?? {}) as { conv_id?: string; value?: boolean };
    return ok({
      conv_id: p.conv_id ?? "g1",
      kind: "group",
      title: "真实群名",
      pinned: false,
      muted: Boolean(p.value),
    });
  }
  if (req.action_id === "relations.group.settings.set") {
    const p = (req.params ?? {}) as { group_id?: string; name?: string };
    return ok({ group_id: p.group_id ?? "", name: p.name ?? "" });
  }
  return ok({});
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

describe("GroupSettingsModal 真实态接真", () => {
  it("置顶开关调 messaging.conversation.pin 并按快照回显选中", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "真实群名", pinned: false });
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="g1" />);

    const pin = await screen.findByRole("switch", { name: "置顶聊天" });
    expect(pin).toHaveAttribute("aria-checked", "false");
    fireEvent.click(pin);

    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "messaging.conversation.pin");
      expect(call).toBeTruthy();
      expect(call?.params).toMatchObject({ conv_id: "g1", value: true });
    });
    expect(pin).toHaveAttribute("aria-checked", "true");
  });

  it("免打扰开关调 messaging.conversation.mute", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "真实群名", muted: false });
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="g1" />);

    const mute = await screen.findByRole("switch", { name: "消息免打扰" });
    expect(mute).toHaveAttribute("aria-checked", "false");
    fireEvent.click(mute);

    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "messaging.conversation.mute");
      expect(call).toBeTruthy();
      expect(call?.params).toMatchObject({ conv_id: "g1", value: true });
    });
    expect(mute).toHaveAttribute("aria-checked", "true");
  });

  it("群名称输入框禁用并说明服务端无改名路由，不发带 name 的 settings.set", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "真实群名" });
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="g1" />);

    const nameInput = await screen.findByRole("textbox", { name: "群聊名称" });
    expect(nameInput).toBeDisabled();
    expect(nameInput).toHaveValue("真实群名");
    // 改名保存按钮已移除（公告/备注按钮使用独立名称，不会误匹配“保存”）。
    expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
    expect(await screen.findByText(/服务端未提供群改名接口/)).toBeInTheDocument();

    await waitFor(() => {
      const write = fake.calls.find(
        (c) =>
          c.action_id === "relations.group.settings.set" &&
          (c.params as { name?: string } | undefined)?.name !== undefined,
      );
      expect(write).toBeUndefined();
    });
  });

  it("群公告保存调 relations.group.announcement.set", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "真实群名" });
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="g1" />);

    const ann = await screen.findByRole("textbox", { name: "群公告" });
    fireEvent.change(ann, { target: { value: "本周六团建" } });
    fireEvent.click(screen.getByRole("button", { name: "保存公告" }));

    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "relations.group.announcement.set");
      expect(call).toBeTruthy();
      expect(call?.params).toMatchObject({ group_id: "g1", text: "本周六团建" });
    });
  });

  it("添加成员调 relations.group.member.add（user_ids 数组）", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "真实群名" });
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="g1" />);

    const input = await screen.findByRole("textbox", { name: "添加成员用户 ID" });
    fireEvent.change(input, { target: { value: "u-1001" } });
    fireEvent.click(screen.getByRole("button", { name: "添加" }));

    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "relations.group.member.add");
      expect(call).toBeTruthy();
      expect(call?.params).toMatchObject({ group_id: "g1", user_ids: ["u-1001"] });
    });
  });

  it("群成员按钮回调到聊天页成员面板；未传回调时禁用", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "真实群名" });
    const { service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();
    const onOpenMembers = vi.fn();

    const { unmount } = renderModal(
      service,
      <GroupSettingsModal open onClose={() => {}} chatId="g1" onOpenMembers={onOpenMembers} />,
    );
    const membersBtn = await screen.findByRole("button", { name: "查看群成员" });
    expect(membersBtn).toBeEnabled();
    fireEvent.click(membersBtn);
    expect(onOpenMembers).toHaveBeenCalledTimes(1);
    unmount();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="g1" />);
    expect(await screen.findByRole("button", { name: "查看群成员" })).toBeDisabled();
  });

  it("单聊不渲染群名称/群成员，仅保留置顶/免打扰", async () => {
    const conv = serverConv({ conv_id: "d1", kind: "direct", title: "服务端单聊名" });
    const { service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="d1" />);

    expect(await screen.findByRole("switch", { name: "置顶聊天" })).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "群聊名称" })).toBeNull();
    expect(screen.queryByRole("button", { name: "查看群成员" })).toBeNull();
  });
});

describe("GroupSettingsModal 真实态未接入写操作禁用", () => {
  it("外观/字体/语言/翻译/自动翻译/只读文件/搜索历史均禁用并显示未接入文案", async () => {
    const conv = serverConv({ conv_id: "g1", kind: "group", title: "真实群名" });
    const { service } = makeService((req) =>
      req.action_id === "messaging.conversations.list" ? ok({ items: [conv] }) : defaultRoute(req),
    );
    await service.conversation.list();

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="g1" />);

    expect(await screen.findByText(/当前版本未接入/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "外观，当前版本未接入" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "语言，当前版本未接入" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "翻译语言，当前版本未接入" })).toBeDisabled();
    expect(screen.getByRole("switch", { name: "自动翻译聊天消息" })).toBeDisabled();
    expect(screen.getByRole("switch", { name: "只读打开聊天文件" })).toBeDisabled();
    expect(screen.getByRole("switch", { name: "显示网络搜索历史" })).toBeDisabled();
    expect(screen.getByRole("slider", { name: "字体大小" })).toBeDisabled();
  });
});

describe("GroupSettingsModal 演示态基线不变", () => {
  it("外观按钮可点并弹演示态 toast，不渲染真实态置顶开关与未接入文案", async () => {
    __setDemoModeForTest(true);
    const { service } = makeService(() => ok({}));

    renderModal(service, <GroupSettingsModal open onClose={() => {}} chatId="c7" />);

    const appearance = await screen.findByRole("button", { name: "浅色模式" });
    expect(appearance).toBeEnabled();
    fireEvent.click(appearance);
    expect(await screen.findByText("外观切换（演示态）")).toBeInTheDocument();

    expect(screen.queryByRole("switch", { name: "置顶聊天" })).toBeNull();
    expect(screen.queryByText(/当前版本未接入/)).toBeNull();
  });
});
