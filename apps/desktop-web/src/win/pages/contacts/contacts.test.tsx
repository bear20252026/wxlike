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
import { ContactsContent, ContactsList } from "../contacts";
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
  window.location.hash = "";
});

afterEach(() => {
  __setDemoModeForTest(false);
});

function renderContactsDetail(svc: DesktopAppService, id: string) {
  return render(
    <ToastProvider>
      <DesktopAppServiceProvider service={svc}>
        <ContactsContent id={id} />
      </DesktopAppServiceProvider>
    </ToastProvider>,
  );
}

function contactRow(over: Record<string, unknown> = {}) {
  return {
    user_id: "u1",
    name: "小明",
    tags: [],
    star: false,
    online: false,
    blocked: false,
    ...over,
  };
}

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

  it("④ 未实现入口（群聊列表）禁用并带一句原因，且不调 action", async () => {
    const { svc, fake } = makeService((req) => {
      if (req.action_id === "relations.list") return ok({ items: [], tags: [] });
      if (req.action_id === "relations.requests.incoming") return ok([]);
      return ok({});
    });
    renderContacts(svc);

    const groups = await screen.findByRole("button", { name: /群聊/ });
    expect(groups).toBeDisabled();
    expect(groups).toHaveAttribute("title", expect.stringContaining("暂未接入群聊列表"));
    fireEvent.click(groups);

    const groupCalls = fake.calls.filter((c) => /relations\.group/.test(c.action_id));
    expect(groupCalls).toHaveLength(0);
  });
});

describe("通讯录 · 联系人详情真实链路（星标/资料/备注/共同群）", () => {
  function detailRoute(overrides: Record<string, (req: { action_id: string; params: unknown }) => unknown> = {}) {
    return (req: { action_id: string; params: unknown }) => {
      if (overrides[req.action_id]) return overrides[req.action_id](req);
      if (req.action_id === "relations.list") return ok({ items: [contactRow()], tags: [] });
      if (req.action_id === "relations.profile") {
        return ok({ user_id: "u1", name: "小明", avatar: "", signature: "个性签名", note: "备注甲" });
      }
      if (req.action_id === "relations.common_groups") {
        return ok([{ group_id: "g1", name: "家人群" }]);
      }
      return ok({});
    };
  }

  it("⑥ 详情拉取 relations.profile 与 relations.common_groups，渲染真实资料", async () => {
    const { svc, fake } = makeService(detailRoute());
    renderContactsDetail(svc, "u1");

    expect(await screen.findByText("个性签名")).toBeInTheDocument();
    expect(screen.getByText("备注甲")).toBeInTheDocument();
    expect(screen.getByText("家人群")).toBeInTheDocument();

    const profileCall = fake.calls.find((c) => c.action_id === "relations.profile");
    expect(profileCall?.params).toMatchObject({ user_id: "u1" });
    const groupsCall = fake.calls.find((c) => c.action_id === "relations.common_groups");
    expect(groupsCall?.params).toMatchObject({ user_id: "u1" });
  });

  it("⑦ 详情星标成功：调用 relations.star.set（参数/幂等键），按钮即时变为取消星标", async () => {
    const { svc, fake } = makeService(
      detailRoute({
        "relations.star.set": () => ok({ user_id: "u1", name: "小明", tags: [], star: true, online: false, blocked: false }),
      }),
    );
    renderContactsDetail(svc, "u1");
    await screen.findByText("个性签名");

    const starBtn = await screen.findByTestId("contact-detail-star");
    expect(starBtn).toHaveTextContent("设为星标");
    fireEvent.click(starBtn);

    await waitFor(() => expect(fake.calls.some((c) => c.action_id === "relations.star.set")).toBe(true));
    const call = fake.calls.find((c) => c.action_id === "relations.star.set");
    expect(call?.params).toMatchObject({ user_id: "u1", star: true });
    expect(String(call?.idempotency_key ?? "")).toContain("u1");

    expect(await screen.findByRole("button", { name: /取消星标/ })).toBeInTheDocument();
  });

  it("⑧ 详情星标失败：toast 如实反馈且快照回滚（按钮仍为设为星标）", async () => {
    const { svc } = makeService(
      detailRoute({
        "relations.star.set": () => fail(domainError("CONFLICT", "星标服务不可用")),
      }),
    );
    renderContactsDetail(svc, "u1");
    await screen.findByText("个性签名");

    fireEvent.click(await screen.findByTestId("contact-detail-star"));

    expect(await screen.findByText(/星标操作失败/)).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: /设为星标/ })).toBeInTheDocument();
  });

  it("⑨ 备注编辑保存：调用 relations.note.set（参数正确），成功后即时更新", async () => {
    const { svc, fake } = makeService(
      detailRoute({
        "relations.note.set": () => ok({ user_id: "u1", note: "新备注" }),
      }),
    );
    renderContactsDetail(svc, "u1");
    await screen.findByText("备注甲");

    fireEvent.click(screen.getByTestId("contact-note-edit"));
    const textarea = await screen.findByLabelText("联系人备注");
    fireEvent.change(textarea, { target: { value: "新备注" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => expect(fake.calls.some((c) => c.action_id === "relations.note.set")).toBe(true));
    const call = fake.calls.find((c) => c.action_id === "relations.note.set");
    expect(call?.params).toMatchObject({ user_id: "u1", note: "新备注" });
    expect(String(call?.idempotency_key ?? "")).toContain("u1");

    // 成功后备注行与头部名（service 乐观同步列表投影）都即时更新。
    expect((await screen.findAllByText("新备注")).length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByLabelText("联系人备注")).not.toBeInTheDocument();
  });

  it("⑩ 备注保存失败：Modal 内错误反馈且不关闭，不假装成功", async () => {
    const { svc } = makeService(
      detailRoute({
        "relations.note.set": () => fail(domainError("VALIDATION", "备注过长")),
      }),
    );
    renderContactsDetail(svc, "u1");
    await screen.findByText("备注甲");

    fireEvent.click(screen.getByTestId("contact-note-edit"));
    const textarea = await screen.findByLabelText("联系人备注");
    fireEvent.change(textarea, { target: { value: "x" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    // Modal 内联错误（role=alert）与 toast 都如实反馈；Modal 不关闭。
    expect(await screen.findByRole("alert")).toHaveTextContent(/备注保存失败/);
    expect(screen.getByLabelText("联系人备注")).toBeInTheDocument();
  });

  it("⑪ 共同群点击跳转 /chats/{group_id}（group_id 即群会话 id）", async () => {
    const { svc } = makeService(
      detailRoute({
        "relations.common_groups": () => ok([{ group_id: "g1", name: "家人群" }]),
      }),
    );
    renderContactsDetail(svc, "u1");
    await screen.findByText("家人群");

    const groupBtn = screen.getByTestId("contact-common-group");
    expect(groupBtn).not.toBeDisabled();
    fireEvent.click(groupBtn);
    expect(window.location.hash).toContain("/chats/g1");
  });

  it("⑫ 共同群读取失败：展示错误反馈且不伪造群列表", async () => {
    const { svc } = makeService(
      detailRoute({
        "relations.common_groups": () => fail(domainError("OFFLINE", "网络中断")),
      }),
    );
    renderContactsDetail(svc, "u1");

    expect(await screen.findByText(/共同群读取失败/)).toBeInTheDocument();
    expect(screen.queryByText("家人群")).not.toBeInTheDocument();
  });

  it("⑬ 资料读取失败：签名行如实展示错误，不使用本地假资料", async () => {
    const { svc } = makeService(
      detailRoute({
        "relations.profile": () => fail(domainError("INTERNAL", "无此用户")),
      }),
    );
    renderContactsDetail(svc, "u1");

    expect(await screen.findByText(/读取失败：无此用户/)).toBeInTheDocument();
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
