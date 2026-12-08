/**
 * 通讯录真实态/演示态单测（D 路）。
 * 覆盖：
 *  ③ acceptRequest 失败 → 列表回滚（请求仍在）、toast 提示、action 带 request_id 与幂等键；
 *  ④ 未实现入口（群聊）点击给出明确提示且不调 action；
 *  ⑤ 演示态挂载/点击都不调 action，写操作提示「演示态不可保存」。
 */
import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import {
  DesktopAppServiceProvider,
  createAppService,
  createCoreClient,
  type DesktopAppService,
} from "../../service";
import { createFakeCore, ok, fail, domainError, type FakeCore } from "../../service/test-utils";
import { ToastProvider } from "../../ui";
import { ContactsList } from "../contacts";
import { __setDemoModeForTest } from "../../demo";

function makeService(route: (req: { action_id: string; params: unknown }) => unknown): {
  svc: DesktopAppService;
  fake: FakeCore;
} {
  const fake = createFakeCore((req) => route(req) as never);
  const client = createCoreClient({ core: fake.handle });
  const svc = createAppService({ client });
  return { svc, fake };
}

function renderContacts(svc: DesktopAppService) {
  return render(
    <ToastProvider>
      <DesktopAppServiceProvider service={svc}>
        <ContactsList />
      </DesktopAppServiceProvider>
    </ToastProvider>,
  );
}

beforeEach(() => {
  __setDemoModeForTest(false);
});

afterEach(() => {
  __setDemoModeForTest(false);
});

describe("通讯录 · 真实态好友请求", () => {
  it("③ acceptRequest 失败回滚列表并提示，且带幂等键", async () => {
    const { svc, fake } = makeService((req) => {
      switch (req.action_id) {
        case "relations.list":
          return ok({ items: [], tags: [] });
        case "relations.requests.incoming":
          return ok([
            {
              request_id: "r1",
              from: { user_id: "u1", name: "小明" },
              message: "你好",
              status: "PENDING",
              created_at_ms: "",
            },
          ]);
        case "relations.request.accept":
          return fail(domainError("CONFLICT", "请求已处理"));
        default:
          return ok({});
      }
    });
    renderContacts(svc);

    // 进入「新的朋友」面板。
    const newFriends = await screen.findByRole("button", { name: /新的朋友/ });
    fireEvent.click(newFriends);

    const name = await screen.findByText("小明");
    expect(name).toBeInTheDocument();

    const acceptBtn = screen.getByRole("button", { name: "接受" });
    fireEvent.click(acceptBtn);

    // 失败后请求仍在列表中（service 未移除快照 → 回滚）。
    await waitFor(() => expect(screen.getByText("小明")).toBeInTheDocument());
    await screen.findByText(/接受失败，列表未变更/);

    const acceptCall = fake.calls.find((c) => c.action_id === "relations.request.accept");
    expect(acceptCall).toBeDefined();
    expect(acceptCall?.params).toMatchObject({ request_id: "r1" });
    expect(String(acceptCall?.idempotency_key ?? "")).toContain("r1");
  });

  it("④ 未实现入口点击给出明确提示且不调 action", async () => {
    const { svc, fake } = makeService((req) => {
      if (req.action_id === "relations.list") return ok({ items: [], tags: [] });
      if (req.action_id === "relations.requests.incoming") return ok([]);
      return ok({});
    });
    renderContacts(svc);

    const groups = await screen.findByRole("button", { name: /群聊/ });
    fireEvent.click(groups);

    await screen.findByText(/当前版本未实现：群聊/);
    const groupCalls = fake.calls.filter((c) => /relations\.group/.test(c.action_id));
    expect(groupCalls).toHaveLength(0);
  });
});

describe("通讯录 · 演示态", () => {
  it("⑤ 挂载与点击都不调 action，写操作提示演示态不可保存", async () => {
    __setDemoModeForTest(true);
    const { svc, fake } = makeService(() => ok({}));
    renderContacts(svc);

    // 演示 fixture 渲染（Helen 来自 contacts-data），且不发任何 service 请求。
    await screen.findByText("Helen");
    await waitFor(() => expect(fake.calls.length).toBe(0));

    const newFriends = screen.getByRole("button", { name: /新的朋友/ });
    fireEvent.click(newFriends);
    await screen.findByText(/演示态不可保存/);

    expect(fake.calls.some((c) => c.action_id === "relations.requests.incoming")).toBe(false);
    expect(fake.calls.length).toBe(0);
  });
});
