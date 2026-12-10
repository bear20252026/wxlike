/**
 * B 路会话列表单测（win/shell/conversation-list.test.tsx）
 * ① 演示态用 fixture 且不调 action
 * ② 真实态空列表渲染空态
 * ③ setPinned 失败回滚并暴露错误码
 * ④ 搜索防抖只发一次
 * ⑤ wx:focus-search 聚焦输入框
 */
import type { ReactNode } from "react";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import {
  createAppService,
  createCoreClient,
  DesktopAppServiceProvider,
  type DesktopAppService,
} from "../service";
import { createFakeCore, domainError, fail, ok } from "../service/test-utils";
import type { ActionRequest, ActionResponse } from "../../shell/core-contract";
import { ToastProvider } from "../ui";
import { __setDemoModeForTest } from "../demo";
import { ChatRows, ChatsListHead } from "../shell";

type Route = (request: ActionRequest) => ActionResponse<unknown> | Promise<ActionResponse<unknown>>;

function makeSvc(route?: Route) {
  const fake = createFakeCore(route);
  const client = createCoreClient({ core: fake.handle });
  const svc = createAppService({ client });
  return { fake, svc };
}

function renderWithService(svc: DesktopAppService, ui: ReactNode) {
  return render(
    <DesktopAppServiceProvider service={svc}>
      <ToastProvider>{ui}</ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

const listItem = {
  conv_id: "c1",
  kind: "direct",
  title: "测试会话",
  unread: 0,
  pinned: false,
  muted: false,
  last_preview: "",
  last_at_ms: "",
  draft: "",
};

describe("win/shell 会话列表", () => {
  beforeEach(() => {
    __setDemoModeForTest(false);
  });

  it("① 演示态用 data.ts fixture 渲染且不调用任何真实 action", () => {
    __setDemoModeForTest(true);
    const { fake, svc } = makeSvc();
    renderWithService(svc, <ChatRows />);

    expect(screen.getByText("ClawBot AI")).toBeInTheDocument();
    expect(screen.getByText("文件传输助手")).toBeInTheDocument();
    expect(screen.getByText("正在从手机导入最近的聊天记录")).toBeInTheDocument();
    expect(fake.calls).toHaveLength(0);
  });

  it("② 真实态空列表渲染空态（没有会话）", async () => {
    const { svc } = makeSvc(() => ok({ items: [] }));
    renderWithService(svc, <ChatRows />);

    expect(await screen.findByTestId("wx-conv-empty")).toBeInTheDocument();
    expect(screen.getByText("没有会话")).toBeInTheDocument();
  });

  it("③ setPinned 失败时 service 回滚并向用户暴露真实错误码", async () => {
    const route: Route = (req) => {
      if (req.action_id === "messaging.conversations.list") {
        return ok({ items: [listItem] });
      }
      if (req.action_id === "messaging.conversation.pin") {
        return fail(domainError("CONFLICT", "状态冲突"));
      }
      return ok({});
    };
    const { svc } = makeSvc(route);
    const user = userEvent.setup();
    renderWithService(svc, <ChatRows />);

    await screen.findByText("测试会话");
    await user.click(screen.getByLabelText("会话操作"));
    await user.click(await screen.findByText("置顶会话"));

    // service 乐观更新后失败回滚：pinned 回到 false。
    await waitFor(() => expect(svc.conversation.snapshot().items[0]?.pinned).toBe(false));
    // UI 必须 toast 真实 ServiceError.code，不许静默。
    expect(await screen.findByText(/置顶操作失败（CONFLICT）/)).toBeInTheDocument();
  });

  it("④ 搜索输入 250ms 防抖，连续输入只发一次 list", async () => {
    const { fake, svc } = makeSvc(() => ok({ items: [] }));
    const user = userEvent.setup();
    renderWithService(svc, <ChatsListHead />);

    const input = screen.getByPlaceholderText("搜索");
    await user.type(input, "ab");

    await waitFor(() =>
      expect(
        fake.calls.filter((c) => c.action_id === "messaging.conversations.list"),
      ).toHaveLength(1),
    );
    const listCalls = fake.calls.filter((c) => c.action_id === "messaging.conversations.list");
    expect(listCalls[0].params).toMatchObject({ query: "ab" });
  });

  it("⑤ wx:focus-search 事件聚焦搜索输入框", () => {
    const { svc } = makeSvc();
    renderWithService(svc, <ChatsListHead />);

    const input = screen.getByPlaceholderText("搜索") as HTMLInputElement;
    expect(document.activeElement).not.toBe(input);

    window.dispatchEvent(new CustomEvent("wx:focus-search"));
    expect(document.activeElement).toBe(input);
  });

  it("⑥ 过滤控件：点未读/群聊先 setFilter 再带 filter 调 messaging.conversations.list", async () => {
    const { fake, svc } = makeSvc(() => ok({ items: [listItem] }));
    const user = userEvent.setup();
    renderWithService(svc, (
      <>
        <ChatsListHead />
        <ChatRows />
      </>
    ));

    await screen.findByText("测试会话");

    const unread = screen.getByTestId("wx-conv-filter-unread");
    await user.click(unread);
    await waitFor(() => expect(svc.conversation.snapshot().filter).toBe("unread"));
    expect(unread).toHaveAttribute("aria-pressed", "true");
    const unreadCalls = fake.calls.filter(
      (c) => c.action_id === "messaging.conversations.list" && (c.params as { filter?: string }).filter === "unread",
    );
    expect(unreadCalls).toHaveLength(1);
    expect(unreadCalls[0].params).toMatchObject({ filter: "unread" });

    const groups = screen.getByTestId("wx-conv-filter-groups");
    await user.click(groups);
    await waitFor(() => expect(svc.conversation.snapshot().filter).toBe("groups"));
    expect(groups).toHaveAttribute("aria-pressed", "true");
    expect(
      fake.calls.some(
        (c) => c.action_id === "messaging.conversations.list" && (c.params as { filter?: string }).filter === "groups",
      ),
    ).toBe(true);
  });

  it("⑦ 过滤请求失败：列表错误态展示真实错误码，不伪装成空列表", async () => {
    const route: Route = (req) => {
      if (req.action_id === "messaging.conversations.list") {
        if ((req.params as { filter?: string }).filter === "unread") {
          return fail(domainError("OFFLINE", "网络断开"));
        }
        return ok({ items: [listItem] });
      }
      return ok({});
    };
    const { svc } = makeSvc(route);
    const user = userEvent.setup();
    renderWithService(svc, (
      <>
        <ChatsListHead />
        <ChatRows />
      </>
    ));

    await screen.findByText("测试会话");
    await user.click(screen.getByTestId("wx-conv-filter-unread"));

    expect(await screen.findByTestId("wx-conv-error")).toBeInTheDocument();
    expect(screen.getByTestId("wx-conv-error-code")).toHaveTextContent("OFFLINE");
  });
});
