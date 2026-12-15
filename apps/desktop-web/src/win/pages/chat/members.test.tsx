/**
 * MembersPanel 真实态“添加成员”测试（r42/a1 补）。
 *
 * 历史问题：成员面板“+”曾 toast“桥无 relations.group.member.add”，但桥已注册
 * 该 action（dispatch.inc 289）。本文件锁定：
 *  - 点击“添加成员”展开内联输入（与 group-settings 同一套口径）；
 *  - 提交走 relations.group.member.add，参数 {group_id, user_ids:string[]}；
 *  - 成功后提示“已添加 N 名成员”并重新拉取 relations.group.members 刷新列表；
 *  - 失败原样展示服务端/VALIDATION 原因，不显示成功；
 *  - 空用户 ID 回车给校验提示且不发请求；
 *  - 演示态保留本地 toast 基线，不调用桥。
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
import { createFakeCore, ok, fail, domainError, type FakeCore } from "../../service/test-utils";
import { __setDemoModeForTest } from "../../demo";
import { ToastProvider } from "../../ui";
import { MembersPanel } from "./members";

const mockWinClient: { current: CoreClient | null } = { current: null };

vi.mock("../../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../service")>();
  return {
    ...actual,
    getWinCoreClient: () => mockWinClient.current ?? actual.getWinCoreClient(),
    // 页面统一经 getWinBridgeApi() 取桥能力；测试把它接到同一个 fake core，保持调用断言不变。
    getWinBridgeApi: () =>
      actual.createWinBridgeApi(mockWinClient.current ?? actual.getWinCoreClient()),
  };
});

// 成员面板自行从 hash 路由读 convId；测试固定为 g1，避免引入 router Provider。
vi.mock("./use-chat-route", () => ({
  useChatConvId: () => "g1",
}));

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

function renderPanel(service: DesktopAppService, ui: ReactNode) {
  return render(
    <DesktopAppServiceProvider service={service}>
      <ToastProvider>{ui}</ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

function groupMembersReply() {
  return ok({
    group_id: "g1",
    name: "真实群名",
    my_role: "owner",
    members: [{ user_id: "u-1", name: "张三", role: "member" }],
  });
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

describe("MembersPanel 真实态添加成员", () => {
  it("展开输入→提交 member.add(user_ids[])→成功提示并刷新成员列表", async () => {
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") {
        return ok({ items: [{ conv_id: "g1", kind: "group", title: "真实群名" }] });
      }
      if (req.action_id === "relations.group.members") return groupMembersReply();
      if (req.action_id === "relations.group.member.add") return ok({ group_id: "g1", added: 1 });
      return ok({});
    });
    await service.conversation.list();

    renderPanel(service, <MembersPanel onClose={() => {}} />);

    // 初始成员列表已渲染，且旧的“桥无 member.add”假文案彻底消失。
    expect(await screen.findByText("张三")).toBeInTheDocument();
    expect(screen.queryByText(/桥无 member\.add|暂未实现（桥无/)).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "添加成员" }));
    const input = await screen.findByRole("textbox", { name: "添加成员用户 ID" });
    fireEvent.change(input, { target: { value: "u-1001" } });
    fireEvent.click(screen.getByRole("button", { name: "确认添加成员" }));

    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "relations.group.member.add");
      expect(call).toBeTruthy();
      expect(call?.params).toMatchObject({ group_id: "g1", user_ids: ["u-1001"] });
    });

    expect(await screen.findByText(/已添加 1 名成员/)).toBeInTheDocument();

    // 成功后重新拉取成员列表：初始 1 次 + 添加成功后刷新 1 次。
    await waitFor(() => {
      expect(fake.calls.filter((c) => c.action_id === "relations.group.members").length).toBeGreaterThanOrEqual(2);
    });
  });

  it("member.add 失败时展示服务端/VALIDATION 真实原因，不显示成功", async () => {
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") {
        return ok({ items: [{ conv_id: "g1", kind: "group", title: "真实群名" }] });
      }
      if (req.action_id === "relations.group.members") return groupMembersReply();
      if (req.action_id === "relations.group.member.add") {
        return fail(domainError("VALIDATION", "user_ids 每个元素都必须是字符串"));
      }
      return ok({});
    });
    await service.conversation.list();

    renderPanel(service, <MembersPanel onClose={() => {}} />);
    expect(await screen.findByText("张三")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "添加成员" }));
    const input = await screen.findByRole("textbox", { name: "添加成员用户 ID" });
    fireEvent.change(input, { target: { value: "  " } });
    // 空白输入时提交按钮禁用；这里直接走回车，覆盖 trim 校验分支。
    fireEvent.keyDown(input, { key: "Enter" });
    expect(await screen.findByText(/请输入要添加的用户 ID/)).toBeInTheDocument();
    expect(fake.calls.filter((c) => c.action_id === "relations.group.member.add").length).toBe(0);

    // 填入合法值后服务端拒绝，错误原样上屏。
    fireEvent.change(input, { target: { value: "u-1001" } });
    fireEvent.click(screen.getByRole("button", { name: "确认添加成员" }));
    expect(
      await screen.findByText(/添加成员失败：.*user_ids 每个元素都必须是字符串/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/已添加/)).toBeNull();
  });
});

describe("MembersPanel 真实态移除成员", () => {
  it("群主点移除→二次确认→relations.group.member.remove，成功后刷新列表", async () => {
    let removed = false;
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") {
        return ok({ items: [{ conv_id: "g1", kind: "group", title: "真实群名" }] });
      }
      if (req.action_id === "relations.group.members") {
        return ok({
          group_id: "g1",
          name: "真实群名",
          my_role: "owner",
          members: removed
            ? []
            : [{ user_id: "u-1", name: "张三", role: "member" }],
        });
      }
      if (req.action_id === "relations.group.member.remove") {
        removed = true;
        return ok({ group_id: "g1", removed: "u-1" });
      }
      return ok({});
    });
    await service.conversation.list();

    renderPanel(service, <MembersPanel onClose={() => {}} />);
    expect(await screen.findByText("张三")).toBeInTheDocument();

    // 群主可见移除入口；点击后先出二次确认，不直接发请求。
    const removeBtn = await screen.findByRole("button", { name: "移除成员 张三" });
    fireEvent.click(removeBtn);
    const confirmBtn = await screen.findByRole("button", { name: "确认移除成员" });
    expect(fake.calls.filter((c) => c.action_id === "relations.group.member.remove").length).toBe(0);

    fireEvent.click(confirmBtn);
    await waitFor(() => {
      const call = fake.calls.find((c) => c.action_id === "relations.group.member.remove");
      expect(call).toBeTruthy();
      expect(call?.params).toMatchObject({ group_id: "g1", user_id: "u-1" });
    });
    // 成功后重新拉取成员列表（removed=true → 空列表）。
    await waitFor(() => {
      expect(fake.calls.filter((c) => c.action_id === "relations.group.members").length).toBeGreaterThanOrEqual(2);
    });
  });

  it("member.remove 失败时回滚乐观移除并展示真实错误，不显示成功", async () => {
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") {
        return ok({ items: [{ conv_id: "g1", kind: "group", title: "真实群名" }] });
      }
      if (req.action_id === "relations.group.members") return groupMembersReply();
      if (req.action_id === "relations.group.member.remove") {
        return fail(domainError("FORBIDDEN", "仅群主或管理员可移除成员"));
      }
      return ok({});
    });
    await service.conversation.list();

    renderPanel(service, <MembersPanel onClose={() => {}} />);
    expect(await screen.findByText("张三")).toBeInTheDocument();

    fireEvent.click(await screen.findByRole("button", { name: "移除成员 张三" }));
    fireEvent.click(await screen.findByRole("button", { name: "确认移除成员" }));

    expect(await screen.findByText(/移除成员失败：.*仅群主或管理员可移除成员/)).toBeInTheDocument();
    // 失败回滚：成员行仍在（乐观摘除被还原）。
    expect(screen.getByText("张三")).toBeInTheDocument();
    expect(screen.queryByText(/已移除|移除成功/)).toBeNull();
    expect(fake.calls.filter((c) => c.action_id === "relations.group.member.remove").length).toBe(1);
  });

  it("普通成员（my_role=member）不渲染移除入口", async () => {
    const { service } = makeService((req) => {
      if (req.action_id === "messaging.conversations.list") {
        return ok({ items: [{ conv_id: "g1", kind: "group", title: "真实群名" }] });
      }
      if (req.action_id === "relations.group.members") {
        return ok({
          group_id: "g1",
          name: "真实群名",
          my_role: "member",
          members: [{ user_id: "u-1", name: "张三", role: "member" }],
        });
      }
      return ok({});
    });
    await service.conversation.list();

    renderPanel(service, <MembersPanel onClose={() => {}} />);
    expect(await screen.findByText("张三")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /移除成员/ })).toBeNull();
  });
});

describe("MembersPanel 演示态基线", () => {
  it("演示态“添加”只弹本地 toast，不调用 relations.group.member.add", async () => {
    __setDemoModeForTest(true);
    const { fake, service } = makeService(() => ok({}));

    renderPanel(service, <MembersPanel onClose={() => {}} />);

    fireEvent.click(await screen.findByRole("button", { name: "添加" }));
    expect(await screen.findByText("添加成员（演示态）")).toBeInTheDocument();
    expect(fake.calls.filter((c) => c.action_id === "relations.group.member.add").length).toBe(0);
  });
});
