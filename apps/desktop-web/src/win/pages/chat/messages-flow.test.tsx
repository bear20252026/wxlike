/**
 * chat/ 消息流关键纪律单测（用 win/service/test-utils 的 fake core）：
 *  ① 发送成功 PENDING→SENT
 *  ② 发送失败回滚为 FAILED 且不追加重复消息
 *  ③ retrySend 复用同一幂等键且不重复 append
 *  ④ 分页失败显示错误不静默
 *  ⑤ 撤回 CONFLICT 报错且不改本地态
 *  ⑥ 演示态发送给明确提示且不调 action
 *
 * 只经 win/service barrel 与 chat/ 组件；不依赖真实 Tauri/DOM 布局。
 */
import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import type { ReactNode } from "react";
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
  type DesktopAppService,
} from "../../service";
import { createFakeCore, ok, fail, domainError, type FakeCore } from "../../service/test-utils";
import { __setDemoModeForTest } from "../../demo";
import { ToastProvider } from "../../ui";
import { MessageList } from "./messages";
import { Composer } from "./composer";

const CONV = "c1";

type RouteReq = { action_id: string; params?: unknown };

function clientMsgId(req: RouteReq): string | undefined {
  return (req.params as { client_msg_id?: string } | undefined)?.client_msg_id;
}

function makeService(route?: Parameters<typeof createFakeCore>[0]): {
  fake: FakeCore;
  service: DesktopAppService;
} {
  const fake = createFakeCore(route);
  const client = createCoreClient({ core: fake.handle });
  const service = createAppService({
    client,
    now: () => 1_700_000_000_000,
    uuid: () => "fixed-uuid-1",
  });
  return { fake, service };
}

function renderChat(service: DesktopAppService, ui: ReactNode) {
  return render(
    <DesktopAppServiceProvider service={service}>
      <ToastProvider>{ui}</ToastProvider>
    </DesktopAppServiceProvider>,
  );
}

/** 默认路由：分页空、已读成功，其余 ok。 */
function defaultRoute(req: RouteReq) {
  if (req.action_id === "messaging.messages.page") {
    return ok({ items: [], next_cursor: null, has_more: false });
  }
  if (req.action_id === "messaging.read") return ok({});
  return ok({});
}

/** 构造一条已发送的自己消息（messages.page 投影形状，参考测试⑤）。 */
function seedOutMsg(msgId: string, text: string) {
  return {
    msg_id: msgId,
    conv_id: CONV,
    sender: { user_id: "me", name: "我" },
    direction: "out" as const,
    body: { kind: "text" as const, text },
    state: "SENT" as const,
    created_at_ms: "1700000000000",
  };
}

beforeEach(() => {
  window.location.hash = `#/chats/${CONV}`;
  __setDemoModeForTest(false);
});

afterEach(() => {
  __setDemoModeForTest(null);
  vi.restoreAllMocks();
});

describe("chat 消息流（真实态）", () => {
  it("① 发送成功：乐观 PENDING 后落 SENT", async () => {
    const { service } = makeService((req) =>
      req.action_id === "messaging.send"
        ? ok({ msg_id: "srv-1", client_msg_id: clientMsgId(req), state: "SERVER_ACCEPTED" })
        : defaultRoute(req),
    );
    renderChat(service, <Composer onSend={() => undefined} />);

    fireEvent.change(screen.getByLabelText("输入消息"), { target: { value: "你好" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    await waitFor(() => {
      const msgs = service.snapshot().message.byConv[CONV];
      expect(msgs).toHaveLength(1);
      expect(msgs[0].state).toBe("SENT");
      expect(msgs[0].body.text).toBe("你好");
    });
  });

  it("② 发送失败：落 FAILED 且不追加重复消息（无假成功）", async () => {
    const { service } = makeService((req) =>
      req.action_id === "messaging.send"
        ? fail(domainError("OFFLINE", "网络断开", { retryable: true }))
        : defaultRoute(req),
    );
    renderChat(
      service,
      <>
        <MessageList isGroup={false} />
        <Composer onSend={() => undefined} />
      </>,
    );

    fireEvent.change(screen.getByLabelText("输入消息"), { target: { value: "失败消息" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    await waitFor(() => {
      const msgs = service.snapshot().message.byConv[CONV];
      expect(msgs).toHaveLength(1); // 没有重复 append
      expect(msgs[0].state).toBe("FAILED");
      expect(msgs[0].error).toBeTruthy();
    });
    // 红色重试入口可见
    expect(await screen.findByRole("button", { name: "重试发送" })).toBeTruthy();
    // 失败后不得出现“已发送”类成功提示
    expect(screen.queryByText(/已发送/)).toBeNull();
  });

  it("③ retrySend 复用同一幂等键且不重复 append", async () => {
    let sendShouldFail = true;
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.send") {
        if (sendShouldFail) {
          return fail(domainError("OFFLINE", "网络断开", { retryable: true }));
        }
        return ok({ msg_id: "srv-2", client_msg_id: clientMsgId(req), state: "SERVER_ACCEPTED" });
      }
      return defaultRoute(req);
    });
    renderChat(
      service,
      <>
        <MessageList isGroup={false} />
        <Composer onSend={() => undefined} />
      </>,
    );

    fireEvent.change(screen.getByLabelText("输入消息"), { target: { value: "重试这条" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    await waitFor(() => {
      expect(service.snapshot().message.byConv[CONV][0].state).toBe("FAILED");
    });

    const firstSend = fake.calls.filter((c) => c.action_id === "messaging.send")[0];
    expect(firstSend).toBeDefined();
    expect(firstSend.idempotency_key).toBe(`14:messaging.send:2:${CONV}:12:fixed-uuid-1`);

    // 服务端恢复，点气泡重试
    sendShouldFail = false;
    fireEvent.click(await screen.findByRole("button", { name: "重试发送" }));

    await waitFor(() => {
      const msgs = service.snapshot().message.byConv[CONV];
      expect(msgs).toHaveLength(1); // 重试不重复 append
      expect(msgs[0].state).toBe("SENT");
    });

    const sendCalls = fake.calls.filter((c) => c.action_id === "messaging.send");
    expect(sendCalls).toHaveLength(2); // 初次 + 重试
    expect(sendCalls[1].idempotency_key).toBe(firstSend.idempotency_key); // 复用原键
    expect((sendCalls[1].params as { client_msg_id?: string }).client_msg_id).toBe("fixed-uuid-1");
  });

  it("④ 分页失败：行内错误 + 重试，不静默", async () => {
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.messages.page"
        ? fail(domainError("OFFLINE", "历史加载超时", { retryable: true }))
        : defaultRoute(req),
    );
    renderChat(service, <MessageList isGroup={false} />);

    expect(await screen.findByText(/消息加载失败/)).toBeTruthy();
    const retryBtn = screen.getByRole("button", { name: "重试" });
    expect(retryBtn).toBeTruthy();

    // 恢复分页路由后重试成功
    fake.setRoute((req) =>
      req.action_id === "messaging.messages.page"
        ? ok({
            items: [
              {
                msg_id: "m-in-1",
                conv_id: CONV,
                sender: { user_id: "u1", name: "对方" },
                direction: "in",
                body: { kind: "text", text: "历史消息" },
                state: "SENT",
                created_at_ms: "1700000000000",
              },
            ],
            next_cursor: null,
            has_more: false,
          })
        : defaultRoute(req),
    );
    fireEvent.click(retryBtn);

    await waitFor(() => expect(screen.getByText("历史消息")).toBeTruthy());
    expect(service.snapshot().message.byConv[CONV]).toHaveLength(1);
  });

  it("⑤ 撤回 CONFLICT：如实报错且本地消息态不变（不伪造成 RECALLED）", async () => {
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.messages.page") {
        return ok({
          items: [
            {
              msg_id: "m-out-1",
              conv_id: CONV,
              sender: { user_id: "me", name: "我" },
              direction: "out",
              body: { kind: "text", text: "待撤回" },
              state: "SENT",
              created_at_ms: "1700000000000",
            },
          ],
          next_cursor: null,
          has_more: false,
        });
      }
      if (req.action_id === "messaging.recall") {
        return fail(domainError("CONFLICT", "消息已超过可撤回时间"));
      }
      return defaultRoute(req);
    });
    renderChat(service, <MessageList isGroup={false} />);

    expect(await screen.findByText("待撤回")).toBeTruthy();
    const recallBtn = await screen.findByRole("button", { name: "撤回消息" });
    fireEvent.click(recallBtn);

    await waitFor(() => expect(screen.findByText(/撤回失败/)).toBeTruthy());
    expect(fake.calls.some((c) => c.action_id === "messaging.recall")).toBe(true);

    // 失败后快照仍是 SENT，没有被本地改成 RECALLED
    const msg = service.snapshot().message.byConv[CONV][0];
    expect(msg.state).toBe("SENT");
    expect(msg.msg_id).toBe("m-out-1");
  });

  it("⑦ 发送成功后真正调用 messaging.draft.clear（不再只 setText 清空输入框）", async () => {
    const { fake, service } = makeService((req) =>
      req.action_id === "messaging.send"
        ? ok({ msg_id: "srv-1", client_msg_id: clientMsgId(req), state: "SERVER_ACCEPTED" })
        : defaultRoute(req),
    );
    renderChat(service, <Composer onSend={() => undefined} />);

    fireEvent.change(screen.getByLabelText("输入消息"), { target: { value: "草稿发送" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    await waitFor(() =>
      expect(service.snapshot().message.byConv[CONV][0].state).toBe("SENT"),
    );
    const clearCalls = fake.calls.filter((c) => c.action_id === "messaging.draft.clear");
    expect(clearCalls).toHaveLength(1);
    expect(clearCalls[0].params).toMatchObject({ conv_id: CONV });
  });

  it("⑧ 消息“转发”：选择目标会话后调 messaging.forward，参数含来源/消息/目标", async () => {
    const targets = [
      { conv_id: "c-target-1", kind: "direct", title: "目标会话甲", unread: 0, pinned: false, muted: false, last_preview: "", last_at_ms: "", draft: "" },
      { conv_id: "c-target-2", kind: "group", title: "目标群乙", unread: 0, pinned: false, muted: false, last_preview: "", last_at_ms: "", draft: "" },
    ];
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.messages.page") {
        return ok({ items: [seedOutMsg("m-1", "待转发文本")], next_cursor: null, has_more: false });
      }
      if (req.action_id === "messaging.conversations.list") return ok({ items: targets });
      if (req.action_id === "messaging.forward") return ok({ created: 2 });
      return defaultRoute(req);
    });
    renderChat(service, <MessageList isGroup={false} />);

    expect(await screen.findByText("待转发文本")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "转发消息" }));

    const target1 = await screen.findByTestId("wx-forward-target-c-target-1");
    fireEvent.click(target1);
    fireEvent.click(screen.getByTestId("wx-forward-target-c-target-2"));
    fireEvent.click(screen.getByRole("button", { name: /转发（2）/ }));

    await waitFor(() => {
      const calls = fake.calls.filter((c) => c.action_id === "messaging.forward");
      expect(calls).toHaveLength(1);
      expect(calls[0].params).toMatchObject({
        from_conv_id: CONV,
        msg_ids: ["m-1"],
        target_conv_ids: ["c-target-1", "c-target-2"],
      });
    });
    expect(await screen.findByText(/已转发到 2 个会话/)).toBeTruthy();
  });

  it("⑨ 转发失败：toast 真实错误，弹窗与已选目标保留，可再次重试成功", async () => {
    const targets = [
      { conv_id: "c-target-1", kind: "direct", title: "目标会话甲", unread: 0, pinned: false, muted: false, last_preview: "", last_at_ms: "", draft: "" },
    ];
    let forwardFailOnce = true;
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.messages.page") {
        return ok({ items: [seedOutMsg("m-1", "待转发文本")], next_cursor: null, has_more: false });
      }
      if (req.action_id === "messaging.conversations.list") return ok({ items: targets });
      if (req.action_id === "messaging.forward") {
        if (forwardFailOnce) {
          forwardFailOnce = false;
          return fail(domainError("VALIDATION", "转发参数不合法"));
        }
        return ok({ created: 1 });
      }
      return defaultRoute(req);
    });
    renderChat(service, <MessageList isGroup={false} />);

    expect(await screen.findByText("待转发文本")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "转发消息" }));
    fireEvent.click(await screen.findByTestId("wx-forward-target-c-target-1"));
    fireEvent.click(screen.getByRole("button", { name: /转发（1）/ }));

    expect(await screen.findByText(/转发失败/)).toBeTruthy();
    // 失败不关闭弹窗、不清选择，用户可直接重试。
    expect(screen.getByTestId("wx-forward-target-c-target-1")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /转发（1）/ }));
    await waitFor(() =>
      expect(fake.calls.filter((c) => c.action_id === "messaging.forward")).toHaveLength(2),
    );
    expect(await screen.findByText(/已转发到 1 个会话/)).toBeTruthy();
  });

  it("⑩ Windows/Web 气泡右键菜单“转发”打开会话选择器", async () => {
    const { service } = makeService((req) => {
      if (req.action_id === "messaging.messages.page") {
        return ok({ items: [seedOutMsg("m-1", "右键转发文本")], next_cursor: null, has_more: false });
      }
      return defaultRoute(req);
    });
    renderChat(service, <MessageList isGroup={false} />);

    expect(await screen.findByText("右键转发文本")).toBeTruthy();
    const bubble = document.querySelector(".wx-msg__bubble") as HTMLElement;
    fireEvent.contextMenu(bubble);

    await waitFor(() => expect(document.querySelector(".wx-menu__item")).toBeTruthy());
    fireEvent.click(document.querySelector(".wx-menu__item") as HTMLElement);
    // Modal 未声明 role=dialog，按标题文本断言选择器已打开。
    expect(await screen.findByText("转发到会话")).toBeTruthy();
  });

  it("⑪ LOCAL_QUEUED（PENDING+服务端 msg_id）显示“重发”，调 messaging.retry 且不新增 send", async () => {
    const { fake, service } = makeService((req) => {
      if (req.action_id === "messaging.send") {
        return ok({ msg_id: "srv-q-1", client_msg_id: clientMsgId(req), state: "LOCAL_QUEUED" });
      }
      if (req.action_id === "messaging.retry") return ok({ msg_id: "srv-q-1", state: "LOCAL_QUEUED" });
      return defaultRoute(req);
    });
    renderChat(service, (
      <>
        <MessageList isGroup={false} />
        <Composer onSend={() => undefined} />
      </>
    ));

    fireEvent.change(screen.getByLabelText("输入消息"), { target: { value: "排队消息" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    await waitFor(() =>
      expect(service.snapshot().message.byConv[CONV][0].state).toBe("PENDING"),
    );
    const retryBtn = await screen.findByRole("button", { name: "重发消息" });
    fireEvent.click(retryBtn);

    await waitFor(() =>
      expect(
        fake.calls.some((c) => c.action_id === "messaging.retry" && (c.params as { msg_id?: string }).msg_id === "srv-q-1"),
      ).toBe(true),
    );
    const retryCall = fake.calls.find((c) => c.action_id === "messaging.retry");
    expect(retryCall?.params).toMatchObject({ msg_id: "srv-q-1" });
    // 重发走 messaging.retry（服务端 outbox 重新入队），不得再发一次 messaging.send。
    expect(fake.calls.filter((c) => c.action_id === "messaging.send")).toHaveLength(1);
  });

  it("⑫ 服务端排队消息重发失败：toast 真实错误并恢复按钮", async () => {
    const { service } = makeService((req) => {
      if (req.action_id === "messaging.send") {
        return ok({ msg_id: "srv-q-2", client_msg_id: clientMsgId(req), state: "LOCAL_QUEUED" });
      }
      if (req.action_id === "messaging.retry") return fail(domainError("OFFLINE", "网络断开"));
      return defaultRoute(req);
    });
    renderChat(service, (
      <>
        <MessageList isGroup={false} />
        <Composer onSend={() => undefined} />
      </>
    ));

    fireEvent.change(screen.getByLabelText("输入消息"), { target: { value: "排队消息" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));
    const retryBtn = await screen.findByRole("button", { name: "重发消息" });
    fireEvent.click(retryBtn);

    expect(await screen.findByText(/重发失败/)).toBeTruthy();
    expect(await screen.findByRole("button", { name: "重发消息" })).toBeInTheDocument();
  });
});

describe("chat 消息流（演示态）", () => {
  it("⑥ 演示态发送：明确提示且不调用任何写 action", async () => {
    __setDemoModeForTest(true);
    const { fake, service } = makeService(() => ok({}));
    const onSend = vi.fn();
    renderChat(service, <Composer onSend={onSend} />);

    fireEvent.change(screen.getByLabelText("输入消息"), { target: { value: "演示消息" } });
    fireEvent.click(screen.getByRole("button", { name: "发送" }));

    expect(await screen.findByText("演示态不可发送")).toBeTruthy();
    expect(onSend).not.toHaveBeenCalled();
    expect(fake.calls.filter((c) => c.action_id === "messaging.send")).toHaveLength(0);
  });
});
