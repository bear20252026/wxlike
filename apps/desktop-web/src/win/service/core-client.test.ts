import { describe, expect, it, vi } from "vitest";
import { createCoreClient } from "./core-client";
import { ServiceError, stableIdempotencyKey } from "./errors";
import { createFakeCore, domainError, fail, ok } from "./test-utils";
import type { ActionId, DomainError, EventEnvelope } from "../../shell/core-contract";

describe("CoreClient.call 协议形状", () => {
  it("用 newRequest 生成 {action_id,request_id,schema_version,idempotency_key,params} 并解包 data", async () => {
    const fake = createFakeCore((req) => ok({ echoed: req.action_id }));
    const client = createCoreClient({ core: fake.handle });

    const data = await client.call<{ echoed: string }>("messaging.conversations.list", { limit: 10 });

    expect(data.echoed).toBe("messaging.conversations.list");
    const sent = fake.calls[0];
    expect(sent.action_id).toBe("messaging.conversations.list");
    expect(typeof sent.request_id).toBe("string");
    expect(sent.request_id.length).toBeGreaterThan(0);
    expect(sent.schema_version).toBe(1);
    expect(sent.params).toEqual({ limit: 10 });
    expect(sent.idempotency_key).toBeUndefined(); // 读操作不带幂等键
  });

  it("透传 opts.idempotencyKey 到请求体", async () => {
    const fake = createFakeCore(() => ok({}));
    const client = createCoreClient({ core: fake.handle });

    await client.call("messaging.send", { conv_id: "c1" }, { idempotencyKey: "messaging.send:c1:m1" });

    expect(fake.calls[0].idempotency_key).toBe("messaging.send:c1:m1");
  });
});

describe("CoreClient 错误归一（不吞错、不返回 null）", () => {
  const cases: Array<{ code: Parameters<typeof domainError>[0]; expect: ServiceError["code"] }> = [
    { code: "NOT_IMPLEMENTED", expect: "NOT_IMPLEMENTED" },
    { code: "UNAUTHENTICATED", expect: "UNAUTHENTICATED" },
    { code: "FORBIDDEN", expect: "FORBIDDEN" },
    { code: "CONFLICT", expect: "CONFLICT" },
    { code: "OFFLINE", expect: "OFFLINE" },
    { code: "DEPENDENCY_UNAVAILABLE", expect: "TIMEOUT" },
    { code: "VALIDATION", expect: "VALIDATION" },
    { code: "RATE_LIMITED", expect: "RATE_LIMITED" },
    { code: "INTERNAL", expect: "INTERNAL" },
  ];

  it.each(cases)("桥错误码 $code → ServiceError.$expect", async ({ code, expect: expected }) => {
    const fake = createFakeCore(() => fail(domainError(code, `boom-${code}`, { request_id: "req-1" })));
    const client = createCoreClient({ core: fake.handle });

    await expect(client.call("identity.session.projection")).rejects.toMatchObject({
      name: "ServiceError",
      code: expected,
      actionId: "identity.session.projection",
      requestId: "req-1",
      message: `boom-${code}`,
    });
  });

  it("未知桥错误码归 UNKNOWN 且保留 rawCode", async () => {
    const fake = createFakeCore(() =>
      fail({
        code: "SOME_NEW_CODE" as DomainError["code"],
        message: "future",
        request_id: "req-9",
        retryable: false,
      }),
    );
    const client = createCoreClient({ core: fake.handle });

    // 故意用不在契约内的 action 串验证未知错误码透传；测试边界显式断言为 ActionId。
    await expect(client.call("x.y.z" as ActionId)).rejects.toMatchObject({ code: "UNKNOWN", rawCode: "SOME_NEW_CODE" });
  });

  it("invoke 直接 reject（超时/网络）→ TIMEOUT，可重试", async () => {
    const fake = createFakeCore();
    fake.handle.dispatch = vi.fn(async () => {
      throw new Error("invoke timeout after 30000ms");
    });
    const client = createCoreClient({ core: fake.handle });

    const err = (await client.call("messaging.send").catch((e) => e)) as ServiceError;
    expect(err).toBeInstanceOf(ServiceError);
    expect(err.code).toBe("TIMEOUT");
    expect(err.retryable).toBe(true);
    expect(err.requestId).toBeTruthy();
  });

  it("invoke reject 非网络错误 → UNKNOWN", async () => {
    const fake = createFakeCore();
    fake.handle.dispatch = vi.fn(async () => {
      throw new Error("unexpected host failure");
    });
    const client = createCoreClient({ core: fake.handle });

    const err = (await client.call("a.b" as ActionId).catch((e) => e)) as ServiceError;
    expect(err.code).toBe("UNKNOWN");
  });
});

describe("CoreClient.subscribe", () => {
  it("委托 CoreHandle.subscribe 并支持解绑", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const handler = vi.fn();

    const unsub = client.subscribe({ stream_id: "s", cursor: "c1" }, handler, { onResume: vi.fn() });
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));
    expect(fake.subscriptions[0].cursor).toEqual({ stream_id: "s", cursor: "c1" });

    fake.emit({ event_id: "e1", event_type: "message.created", payload: {} } as EventEnvelope);
    expect(handler).toHaveBeenCalledTimes(1);

    unsub();
    expect(fake.subscriptions).toHaveLength(0);
  });
});

describe("stableIdempotencyKey", () => {
  it("同一逻辑操作生成确定性 key，重试复用", () => {
    const a = stableIdempotencyKey("messaging.send", "c1", "m-1");
    const b = stableIdempotencyKey("messaging.send", "c1", "m-1");
    expect(a).toBe(b);
    expect(a).toBe("14:messaging.send:2:c1:3:m-1");
  });

  it("不同参数产生不同 key；中文/空格被清洗为下划线", () => {
    expect(stableIdempotencyKey("messaging.send", "c1", "m-1")).not.toBe(
      stableIdempotencyKey("messaging.send", "c2", "m-1"),
    );
    const key = stableIdempotencyKey("preferences.set", "主题=深色 模式");
    expect(key).not.toMatch(/[\s\u4e00-\u9fff]/);
    expect(key).toContain("preferences.set:");
  });

  it("null/undefined 段归一为空串（长度前缀 0: 保留段位置），不产生歧义", () => {
    // 每段 `<长度>:<值>`：a / null / undefined / b → 1:a / 0: / 0: / 1:b。
    expect(stableIdempotencyKey("x.y", "a", null, undefined, "b")).toBe("3:x.y:1:a:0::0::1:b");
    expect(stableIdempotencyKey("x.y", "a", "", "b")).toBe("3:x.y:1:a:0::1:b");
  });

  it("含分隔符的段不会跨段碰撞", () => {
    expect(stableIdempotencyKey("a", "b:c", "d")).not.toBe(
      stableIdempotencyKey("a", "b", "c:d"),
    );
  });
});
