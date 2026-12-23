/**
 * win commerce 服务单测：用 fake CoreHandle 断言 actionId / 参数形状 / 字符串分 /
 * 幂等键透传 / 错误归一。不依赖真实宿主与网络。
 */
import { describe, it, expect } from "vitest";
import { createCoreClient } from "./core-client";
import { ServiceError } from "./errors";
import { createFakeCore, ok, fail, domainError } from "./test-utils";
import {
  createCommerceClient,
  COMMERCE_ACTION,
  yuanToMinor,
  minorToYuan,
  isPositiveMinor,
  peerUserIdFromConv,
  newCommerceIdempotencyKey,
  commerceErrorText,
} from "@service/commerce";

function makeClient(route: (req: { action_id: string; params: unknown }) => unknown) {
  const fake = createFakeCore((req) => route(req) as never);
  const core = createCoreClient({ core: fake.handle });
  const client = createCommerceClient(core);
  return { client, fake };
}

describe("commerce 金额纯函数（禁止浮点）", () => {
  it("yuanToMinor 纯字符串换算，0.1+0.2 类问题不存在", () => {
    expect(yuanToMinor("12.34")).toBe("1234");
    expect(yuanToMinor("0.1")).toBe("10");
    expect(yuanToMinor("1")).toBe("100");
    expect(yuanToMinor("0.01")).toBe("1");
    expect(yuanToMinor("100.999")).toBe("10100"); // 第三位四舍五入
  });

  it("yuanToMinor 拒绝非法/非正金额", () => {
    expect(() => yuanToMinor("")).toThrow();
    expect(() => yuanToMinor("abc")).toThrow();
    expect(() => yuanToMinor("0")).toThrow();
  });

  it("minorToYuan 整数分转元字符串", () => {
    expect(minorToYuan("1234")).toBe("12.34");
    expect(minorToYuan("1")).toBe("0.01");
    expect(minorToYuan("100")).toBe("1.00");
    expect(minorToYuan("0")).toBe("0.00");
  });

  it("isPositiveMinor", () => {
    expect(isPositiveMinor("1")).toBe(true);
    expect(isPositiveMinor("0")).toBe(false);
    expect(isPositiveMinor("")).toBe(false);
    expect(isPositiveMinor(null)).toBe(false);
  });

  it("peerUserIdFromConv 解析 d-a~b 直聊会话", () => {
    expect(peerUserIdFromConv("d-alice~bob", "bob")).toBe("alice");
    expect(peerUserIdFromConv("d-alice~bob", "alice")).toBe("bob");
    expect(peerUserIdFromConv("g-123", "alice")).toBeNull();
    expect(peerUserIdFromConv(undefined, "alice")).toBeNull();
  });

  it("newCommerceIdempotencyKey 每次唯一", () => {
    expect(newCommerceIdempotencyKey()).not.toBe(newCommerceIdempotencyKey());
  });
});

describe("commerce 客户端调用契约", () => {
  it("walletBalance 调 balance.get，金额对象为字符串分并映射 camelCase", async () => {
    const { client, fake } = makeClient(() =>
      ok({
        currency: "CNY",
        total: { minor: "10000", currency: "CNY" },
        available: { minor: "8000", currency: "CNY" },
        locked: { minor: "2000", currency: "CNY" },
      }),
    );
    const b = await client.walletBalance();
    expect(fake.calls[0].action_id).toBe(COMMERCE_ACTION.balanceGet);
    expect(fake.calls[0].params).toEqual({ currency: "CNY" });
    expect(b.available.minor).toBe("8000");
    expect(b.total.currency).toBe("CNY");
  });

  it("walletStatement 游标转 number，next_cursor 映射为 string|null", async () => {
    const { client, fake } = makeClient(() =>
      ok({
        items: [
          {
            entry_id: "e1",
            journal_id: "j1",
            amount: { minor: "300", currency: "CNY" },
            memo: "转账",
            created_at: "2026-12-12T00:00:00Z",
          },
        ],
        next_cursor: "42",
        has_more: true,
      }),
    );
    const page = await client.walletStatement("42", 20);
    expect(fake.calls[0].action_id).toBe(COMMERCE_ACTION.statementPage);
    expect(fake.calls[0].params).toMatchObject({ cursor: 42, limit: 20, currency: "CNY" });
    expect(page.items[0].entryId).toBe("e1");
    expect(page.items[0].amount.minor).toBe("300");
    expect(page.nextCursor).toBe("42");
    expect(page.hasMore).toBe(true);

    const { client: c2 } = makeClient(() => ok({ items: [], next_cursor: null, has_more: false }));
    const p2 = await c2.walletStatement(null);
    expect(p2.nextCursor).toBeNull();
  });

  it("transferPrepare 发 money 对象（字符串分），返回 draft", async () => {
    const { client, fake } = makeClient(() =>
      ok({
        draft: {
          sender_id: "me",
          payee_id: "bob",
          amount: { minor: "3000", currency: "CNY" },
          memo: "还你",
          nonce: "n1",
          expires_at: "t",
          confirmation_token: "tok",
        },
      }),
    );
    const draft = await client.transferPrepare("bob", "3000", "还你");
    expect(fake.calls[0].action_id).toBe(COMMERCE_ACTION.transferPrepare);
    expect(fake.calls[0].params).toEqual({
      payee_id: "bob",
      amount: { minor: "3000", currency: "CNY" },
      memo: "还你",
    });
    expect(draft.confirmationToken).toBe("tok");
    expect(draft.amount.minor).toBe("3000");
  });

  it("transferCreate 原样回传 draft，幂等键同时进 params 与 opts，且可复用同一键", async () => {
    const { client, fake } = makeClient(() =>
      ok({
        transfer: {
          transfer_id: "t1",
          sender_id: "me",
          payee_id: "bob",
          amount: { minor: "3000", currency: "CNY" },
          memo: "",
          status: "pending",
          expires_at: "t",
        },
      }),
    );
    const draft = {
      senderId: "me",
      payeeId: "bob",
      amount: { minor: "3000", currency: "CNY" },
      memo: "",
      nonce: "n1",
      expiresAt: "t",
      confirmationToken: "tok",
    };
    const key = "idem-fixed-key";
    const t1 = await client.transferCreate(draft, "tok", key);
    const t2 = await client.transferCreate(draft, "tok", key); // 重试复用同一键
    expect(t1.transferId).toBe("t1");
    expect(t2.transferId).toBe("t1");
    for (const call of fake.calls) {
      expect(call.action_id).toBe(COMMERCE_ACTION.transferCreate);
      expect(call.idempotency_key).toBe(key);
      expect(call.params).toMatchObject({
        confirmation_token: "tok",
        idempotency_key: key,
        draft: { payee_id: "bob", confirmation_token: "tok", amount: { minor: "3000", currency: "CNY" } },
      });
    }
    const firstParams = fake.calls[0].params as Record<string, unknown>;
    expect(firstParams.draft).not.toHaveProperty("senderId"); // 已转 snake_case
  });

  it("transferAccept/Reject/Get 动作与 transfer_id 参数", async () => {
    const { client, fake } = makeClient(() =>
      ok({
        transfer: {
          transfer_id: "t9",
          sender_id: "a",
          payee_id: "b",
          amount: { minor: "1", currency: "CNY" },
          memo: "",
          status: "accepted",
          expires_at: "",
        },
      }),
    );
    await client.transferAccept("t9");
    await client.transferReject("t9");
    await client.transferGet("t9");
    expect(fake.calls.map((c) => c.action_id)).toEqual([
      COMMERCE_ACTION.transferAccept,
      COMMERCE_ACTION.transferReject,
      COMMERCE_ACTION.transferGet,
    ]);
    expect(fake.calls[0].params).toEqual({ transfer_id: "t9" });
  });

  it("redPacketCreate 扁平响应 + count/cover_id/幂等键", async () => {
    const { client, fake } = makeClient(() =>
      ok({
        packet_id: "p1",
        total: { minor: "10000", currency: "CNY" },
        count: 5,
        status: "pending",
        cover_id: "default",
        expires_at: "t",
      }),
    );
    const p = await client.redPacketCreate("g-1", "10000", 5, "恭喜", "default", "k1");
    expect(fake.calls[0].action_id).toBe(COMMERCE_ACTION.redpacketCreate);
    expect(fake.calls[0].params).toMatchObject({
      conversation_id: "g-1",
      amount: { minor: "10000", currency: "CNY" },
      count: 5,
      memo: "恭喜",
      cover_id: "default",
      idempotency_key: "k1",
    });
    expect(p.packetId).toBe("p1");
    expect(p.total.minor).toBe("10000");
    expect(p.count).toBe(5);
  });

  it("redPacketGet 映射 claims；redPacketClaim 映射领取金额", async () => {
    const { client, fake } = makeClient((req) => {
      if (req.action_id === COMMERCE_ACTION.redpacketGet) {
        return ok({
          packet_id: "p1",
          total: { minor: "10000", currency: "CNY" },
          count: 3,
          status: "pending",
          cover_id: "",
          claims: [
            { user_id: "u1", amount: { minor: "3000", currency: "CNY" }, claimed_at: "t1" },
          ],
        });
      }
      return ok({ packet_id: "p1", amount: { minor: "2500", currency: "CNY" }, claimed_at: "t2" });
    });
    const d = await client.redPacketGet("p1");
    expect(d.claims[0].userId).toBe("u1");
    expect(d.claims[0].amount.minor).toBe("3000");
    const c = await client.redPacketClaim("p1");
    expect(fake.calls[1].action_id).toBe(COMMERCE_ACTION.redpacketClaim);
    expect(c.amount.minor).toBe("2500");
  });
});

describe("commerceErrorText 错误归一", () => {
  it("把桥 rawCode 映射为中文", async () => {
    const { client } = makeClient(() => fail(domainError("FORBIDDEN", "FORBIDDEN (403)")));
    await expect(client.transferAccept("t")).rejects.toMatchObject({ code: "FORBIDDEN" });
    try {
      await client.transferAccept("t");
    } catch (e) {
      // 桥 rawCode=FORBIDDEN 归一为通用无权提示；转账非收款人场景由后端 403 标签驱动。
      expect(commerceErrorText(e)).toContain("无权");
    }
  });

  it("INSUFFICIENT_FUNDS 与 NOT_IMPLEMENTED 有明确文案", () => {
    const e1 = new ServiceError({ code: "CONFLICT", message: "INSUFFICIENT_FUNDS (409)", actionId: "x", requestId: "r" });
    expect(commerceErrorText(e1)).toContain("余额不足");
    const e2 = new ServiceError({ code: "NOT_IMPLEMENTED", message: "unknown action", actionId: "x", requestId: "r" });
    expect(commerceErrorText(e2)).toContain("BLOCKED");
  });
});
