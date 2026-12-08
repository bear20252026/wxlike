import { describe, expect, it, vi } from "vitest";
import { ACTIONS, type ActionResponse } from "../../shell/core-contract";
import { createCoreClient } from "./core-client";
import { createAppService, type DesktopAppService } from "./app-service";
import { ServiceError, stableIdempotencyKey } from "./errors";
import { createFakeCore, deferred, domainError, fail, ok, type FakeCore } from "./test-utils";

function makeService(route?: Parameters<typeof createFakeCore>[0]) {
  const fake: FakeCore = createFakeCore(route);
  const client = createCoreClient({ core: fake.handle });
  const service: DesktopAppService = createAppService({
    client,
    now: () => 1_700_000_000_000,
    uuid: () => "fixed-uuid-1",
  });
  return { fake, service };
}

describe("auth 域", () => {
  it("restore 成功写入 authenticated 投影", async () => {
    const { service } = makeService(() =>
      ok({ phase: "authenticated", account: { user_id: "u1", name: "张三" } }),
    );
    await service.auth.restore();
    const snap = service.auth.snapshot();
    expect(snap.phase).toBe("authenticated");
    expect(snap.account?.user_id).toBe("u1");
  });

  it("restore 遇 UNAUTHENTICATED 落 signed_out 并抛 ServiceError（不吞错）", async () => {
    const { service } = makeService(() => fail(domainError("UNAUTHENTICATED", "no session")));
    await expect(service.auth.restore()).rejects.toMatchObject({ code: "UNAUTHENTICATED" });
    expect(service.auth.snapshot().phase).toBe("signed_out");
  });

  it("login 写操作带确定性幂等键", async () => {
    const { fake, service } = makeService(() =>
      ok({ phase: "authenticated", account: { user_id: "u1", name: "张三" } }),
    );
    await service.auth.login("alice", "pw");
    const call = fake.calls.find((c) => c.action_id === ACTIONS.login);
    expect(call).toBeDefined();
    expect(call?.params).toEqual({ username: "alice", password: "pw" });
    expect(call?.idempotency_key).toBe(stableIdempotencyKey(ACTIONS.login, "alice"));
  });

  it("lock/unlock 走 security 动作并更新锁定态", async () => {
    const { fake, service } = makeService((req) =>
      req.action_id === ACTIONS.lock
        ? ok({ phase: "locked", lock_reason: "manual" })
        : ok({ phase: "authenticated", account: { user_id: "u1" } }),
    );
    await service.auth.lock();
    expect(service.auth.snapshot().locked).toBe(true);
    await service.auth.unlock("pw");
    expect(fake.calls.some((c) => c.action_id === ACTIONS.unlock)).toBe(true);
    expect(service.auth.snapshot().locked).toBe(false);
  });
});

describe("conversation 域", () => {
  it("list 归一化并汇总未读、置顶优先", async () => {
    const { service } = makeService(() =>
      ok({
        items: [
          { conv_id: "c2", title: "普通", unread: 2, pinned: false },
          { conv_id: "c1", title: "置顶群", unread: 3, pinned: true },
        ],
      }),
    );
    const items = await service.conversation.list();
    expect(items.map((c) => c.conv_id)).toEqual(["c1", "c2"]);
    expect(service.conversation.snapshot().unreadTotal).toBe(5);
  });

  it("setPinned 乐观更新，成功后用服务端回显覆盖", async () => {
    const { fake, service } = makeService((req) =>
      req.action_id === ACTIONS.conversationPin
        ? ok({ conv_id: "c1", pinned: true, title: "置顶群" })
        : ok({ items: [{ conv_id: "c1", title: "群", unread: 0, pinned: false }] }),
    );
    await service.conversation.list();
    await service.conversation.setPinned("c1", true);
    expect(service.conversation.snapshot().items[0].pinned).toBe(true);
    const pinCall = fake.calls.find((c) => c.action_id === ACTIONS.conversationPin);
    expect(pinCall?.params).toEqual({ conv_id: "c1", value: true });
    expect(pinCall?.idempotency_key).toBe(stableIdempotencyKey(ACTIONS.conversationPin, "c1", true));
  });

  it("setPinned 失败回滚到旧值（不假装成功）", async () => {
    const { service } = makeService((req) =>
      req.action_id === ACTIONS.conversationPin
        ? fail(domainError("CONFLICT", "pin conflict"))
        : ok({ items: [{ conv_id: "c1", title: "群", unread: 0, pinned: false }] }),
    );
    await service.conversation.list();
    await expect(service.conversation.setPinned("c1", true)).rejects.toMatchObject({ code: "CONFLICT" });
    expect(service.conversation.snapshot().items[0].pinned).toBe(false);
  });

  it("readAll 乐观清零，失败回滚未读总数", async () => {
    const fake = createFakeCore(() => ok({ items: [{ conv_id: "c1", unread: 5, pinned: false }] }));
    const client = createCoreClient({ core: fake.handle });
    const service = createAppService({ client });
    await service.conversation.list();
    expect(service.conversation.snapshot().unreadTotal).toBe(5);

    // 切到 read_all 失败：乐观清零后必须回滚到 5
    fake.setRoute(() => fail(domainError("OFFLINE", "offline")));
    await expect(service.conversation.readAll()).rejects.toBeInstanceOf(ServiceError);
    expect(service.conversation.snapshot().unreadTotal).toBe(5);
    expect(service.conversation.snapshot().items[0].unread).toBe(5);
  });
});

describe("message 域：乐观发送 / 失败 / 重试幂等", () => {
  it("send 先 PENDING，服务端接受后落 SENT（绝不提前显示已发送）", async () => {
    const { service } = makeService(() => ok({ msg_id: "srv-1", state: "SERVER_ACCEPTED" }));
    const sent = await service.message.send("c1", { kind: "text", text: "你好" });
    expect(sent.state).toBe("SENT");
    expect(sent.msg_id).toBe("srv-1");
    const list = service.message.snapshot().byConv.c1;
    expect(list).toHaveLength(1);
    expect(list[0].state).toBe("SENT");
    expect(list[0].client_msg_id).toBe("fixed-uuid-1");
  });

  it("send 失败落 FAILED 并保留幂等键，重试复用同一 key/client_msg_id", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const service = createAppService({ client, now: () => 1, uuid: () => "m-1" });

    // 第一次发送失败
    fake.setRoute(() => fail(domainError("CONFLICT", "duplicate")));
    await expect(service.message.send("c1", { kind: "text", text: "x" })).rejects.toMatchObject({
      code: "CONFLICT",
    });
    let list = service.message.snapshot().byConv.c1;
    expect(list[0].state).toBe("FAILED");
    expect(list[0].error?.code).toBe("CONFLICT");
    const firstKey = list[0].idempotency_key;
    expect(firstKey).toBe(stableIdempotencyKey(ACTIONS.messageSend, "c1", "m-1"));

    // 重试成功：必须复用同一幂等键与 client_msg_id，且不产生重复乐观项
    fake.setRoute(() => ok({ msg_id: "srv-2", state: "SERVER_ACCEPTED" }));
    const retried = await service.message.retrySend("c1", "m-1");
    expect(retried.state).toBe("SENT");
    const sendCalls = fake.calls.filter((c) => c.action_id === ACTIONS.messageSend);
    expect(sendCalls).toHaveLength(2);
    expect(sendCalls[1].idempotency_key).toBe(firstKey);
    expect(sendCalls[1].params).toMatchObject({ conv_id: "c1", client_msg_id: "m-1" });
    list = service.message.snapshot().byConv.c1;
    expect(list).toHaveLength(1); // 没有重复 append
    expect(list[0].state).toBe("SENT");
  });

  it("LOCAL_QUEUED 仍显示 PENDING，不冒充 SENT", async () => {
    const { service } = makeService(() => ok({ msg_id: "q-1", state: "LOCAL_QUEUED" }));
    const sent = await service.message.send("c1", { kind: "text", text: "q" });
    expect(sent.state).toBe("PENDING");
  });

  it("generation 切换后旧代次在途响应被丢弃", async () => {
    const d = deferred<ActionResponse<{ msg_id: string; state: string }>>();
    const { service } = makeService(() => d.promise);
    const sendPromise = service.message.send("c1", { kind: "text", text: "in-flight" });
    expect(service.message.snapshot().byConv.c1).toHaveLength(1); // 乐观项已追加

    service.beginSessionBoundary("logout"); // 登出/切号：generation++ 并清空
    expect(service.getGeneration()).toBe(1);
    expect(service.message.snapshot().byConv).toEqual({});

    d.resolve(ok({ msg_id: "late", state: "SERVER_ACCEPTED" }));
    await sendPromise;
    // 旧响应落地时 gen 不符，不得写回新会话
    expect(service.message.snapshot().byConv).toEqual({});
  });
});

describe("contact / settings 域", () => {
  it("listContacts 与 incomingRequests 归一化", async () => {
    const { service } = makeService((req) =>
      req.action_id === ACTIONS.relationsList
        ? ok({ items: [{ user_id: "u1", name: "甲", tags: ["同事"] }], tags: ["同事"] })
        : ok([{ request_id: "r1", from: { user_id: "u2", name: "乙" }, message: "hi", status: "PENDING" }]),
    );
    const contacts = await service.contact.list();
    expect(contacts[0].tags).toEqual(["同事"]);
    const requests = await service.contact.incomingRequests();
    expect(requests[0].request_id).toBe("r1");
  });

  it("setPreferences 乐观合并，失败回滚到旧偏好", async () => {
    const fake = createFakeCore((req) =>
      req.action_id === ACTIONS.preferencesGet
        ? ok({ theme: "light" })
        : fail(domainError("VALIDATION", "bad patch")),
    );
    const client = createCoreClient({ core: fake.handle });
    const service = createAppService({ client });
    await service.settings.getPreferences();
    expect(service.settings.snapshot().preferences?.theme).toBe("light");

    await expect(service.settings.setPreferences({ theme: "dark" })).rejects.toBeInstanceOf(ServiceError);
    // 乐观写入 dark 后失败，必须回滚为旧值 light
    expect(service.settings.snapshot().preferences?.theme).toBe("light");
  });

  it("block 必须显式传 blocked:true（否则桥按 false 走取消拉黑）", async () => {
    const fake = createFakeCore((req) =>
      req.action_id === ACTIONS.relationsList
        ? ok({ items: [{ user_id: "u1", name: "甲", blocked: false }], tags: [] })
        : ok({}),
    );
    const client = createCoreClient({ core: fake.handle });
    const service = createAppService({ client });
    await service.contact.list();
    await service.contact.block("u1");

    const call = fake.calls.find((c) => c.action_id === ACTIONS.relationBlock);
    expect(call).toBeTruthy();
    expect(call?.params).toMatchObject({ user_id: "u1", blocked: true });
    expect(service.contact.snapshot().items[0].blocked).toBe(true);
  });
});

describe("订阅与不可变快照", () => {
  it("subscribe 收到通知，snapshot 引用在未变更时稳定", async () => {
    const { service } = makeService(() => ok({ phase: "authenticated", account: { user_id: "u1" } }));
    const listener = vi.fn();
    const unsub = service.auth.subscribe(listener);
    const before = service.auth.snapshot();
    await service.auth.restore();
    expect(listener).toHaveBeenCalled();
    expect(service.auth.snapshot()).not.toBe(before);
    unsub();
    listener.mockClear();
    await service.auth.refreshProjection().catch(() => undefined);
    expect(listener).not.toHaveBeenCalled();
  });

  it("logout 触发 generation++ 并清空五域", async () => {
    const { service } = makeService(() => ok({}));
    await service.conversation.list();
    await service.contact.list();
    expect(service.conversation.snapshot().loaded).toBe(true);
    await service.logout();
    expect(service.getGeneration()).toBe(1);
    expect(service.conversation.snapshot().items).toEqual([]);
    expect(service.contact.snapshot().items).toEqual([]);
    expect(service.auth.snapshot().phase).toBe("loading");
  });
});
