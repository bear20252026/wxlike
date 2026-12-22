import { beforeEach, describe, expect, it, vi } from "vitest";
import { ACTIONS } from "../../shell/core-contract";
import { createCoreClient } from "./core-client";
import { ResumeCoordinator } from "@service/cursor";
import { createAppService } from "./app-service";
import { createFakeCore, ok } from "./test-utils";
import type { EventEnvelope, ResumeAck } from "../../shell/core-contract";

function envelope(partial: Partial<EventEnvelope> = {}): EventEnvelope {
  return {
    event_id: "e1",
    aggregate_id: "c1",
    aggregate_version: "1",
    event_type: "message.created",
    server_time_ms: "1700000000000",
    payload: {},
    cursor: { stream_id: "s", cursor: "c1" },
    ...partial,
  };
}

function ack(partial: Partial<ResumeAck> = {}): ResumeAck {
  return {
    subscribed: true,
    stream_id: "s",
    cursor: { stream_id: "s", cursor: "c9" },
    head: 42,
    replayed: 0,
    replayed_from: 0,
    replayed_to: 0,
    gap: false,
    reason: null,
    refetch: [],
    ...partial,
  };
}

describe("ResumeCoordinator 去重 / 游标 / gap / 重连", () => {
  beforeEach(() => {
    window.sessionStorage.clear();
  });

  it("同一 event_id 重复投递只处理一次", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const onEvent = vi.fn();
    const coord = new ResumeCoordinator(client, { serverBaseUrl: null, accountId: "u1" }, { onEvent });
    coord.start();
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));

    const env = envelope();
    fake.emit(env);
    fake.emit(env); // 补发与实时重叠
    expect(onEvent).toHaveBeenCalledTimes(1);
    expect(coord.snapshot().seenEventCount).toBe(1);
    expect(coord.snapshot().lastEventId).toBe("e1");
  });

  it("gap=true 时回调 onGap 并把桥确认 cursor 落盘，不静默丢事件", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const onGap = vi.fn();
    const coord = new ResumeCoordinator(client, { serverBaseUrl: null, accountId: "u1" }, { onGap });
    coord.start();
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));

    fake.resume(
      ack({
        gap: true,
        reason: "journal_truncated",
        refetch: [ACTIONS.conversationsList],
        cursor: { stream_id: "s", cursor: "c9" },
        head: 42,
        replayed_from: 1,
        replayed_to: 3,
      }),
    );

    expect(onGap).toHaveBeenCalledTimes(1);
    expect(onGap.mock.calls[0][0]).toMatchObject({
      reason: "journal_truncated",
      refetch: [ACTIONS.conversationsList],
    });
    expect(coord.snapshot().gap).toBe(true);
    expect(coord.snapshot().cursor?.cursor).toBe("c9");
    expect(coord.snapshot().replayedFrom).toBe(1);
    expect(coord.snapshot().replayedTo).toBe(3);
  });

  it("unavailable 回执走 onUnavailable，不伪造 gap:false", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const onUnavailable = vi.fn();
    const coord = new ResumeCoordinator(client, { serverBaseUrl: null, accountId: "u1" }, { onUnavailable });
    coord.start();
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));

    fake.resume({ unavailable: true, code: "NOT_IMPLEMENTED", message: "no subscribe" });
    expect(onUnavailable).toHaveBeenCalledTimes(1);
    expect(coord.snapshot().gap).toBe(true);
  });

  it("正常续订（无 gap）清 gap 状态并回调 onResume", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const onResume = vi.fn();
    const coord = new ResumeCoordinator(client, { serverBaseUrl: null, accountId: "u1" }, { onResume });
    coord.start();
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));

    fake.resume(ack({ gap: false, cursor: { stream_id: "s", cursor: "c10" } }));
    expect(onResume).toHaveBeenCalledTimes(1);
    expect(coord.snapshot().gap).toBe(false);
    expect(coord.snapshot().cursor?.cursor).toBe("c10");
  });

  it("stop 后 start 重新订阅（断线重连）", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const coord = new ResumeCoordinator(client, { serverBaseUrl: null, accountId: "u1" }, {});
    coord.start();
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));
    coord.stop();
    expect(fake.subscriptions).toHaveLength(0);
    coord.start();
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));
  });
});

describe("DesktopAppService 事件驱动重拉", () => {
  beforeEach(() => {
    window.sessionStorage.clear();
  });

  it("gap 时按 refetch 清单重拉 conversations 投影", async () => {
    const fake = createFakeCore((req) =>
      req.action_id === ACTIONS.conversationsList
        ? ok({ items: [{ conv_id: "c1", title: "群", unread: 2 }] })
        : ok({}),
    );
    const client = createCoreClient({ core: fake.handle });
    const service = createAppService({ client });
    service.startEvents({ accountId: "u1" });
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));

    fake.resume(
      ack({ gap: true, reason: "cursor_ahead", refetch: [ACTIONS.conversationsList] }),
    );

    await vi.waitFor(() =>
      expect(fake.calls.some((c) => c.action_id === ACTIONS.conversationsList)).toBe(true),
    );
    expect(service.conversation.snapshot().loaded).toBe(true);
    expect(service.conversation.snapshot().items[0].conv_id).toBe("c1");
    expect(service.resume.snapshot().status).toBe("gap");
  });

  it("unavailable 时保守全量重拉四格投影", async () => {
    const fake = createFakeCore(() => ok({}));
    const client = createCoreClient({ core: fake.handle });
    const service = createAppService({ client });
    service.startEvents({ accountId: "u1" });
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));

    fake.resume({ unavailable: true, code: "OFFLINE", message: "down" });

    await vi.waitFor(() => {
      const ids = fake.calls.map((c) => c.action_id);
      expect(ids).toContain(ACTIONS.conversationsList);
      expect(ids).toContain(ACTIONS.relationsList);
      expect(ids).toContain(ACTIONS.requestsIncoming);
      expect(ids).toContain(ACTIONS.preferencesGet);
    });
    expect(service.resume.snapshot().status).toBe("unavailable");
  });

  it("会话边界 resetForBoundary 清空游标与去重台账", async () => {
    const fake = createFakeCore();
    const client = createCoreClient({ core: fake.handle });
    const coord = new ResumeCoordinator(client, { serverBaseUrl: null, accountId: "u1" }, {});
    coord.start();
    await vi.waitFor(() => expect(fake.subscriptions).toHaveLength(1));
    fake.emit(envelope());
    expect(coord.snapshot().seenEventCount).toBe(1);

    coord.resetForBoundary();
    expect(coord.snapshot().cursor).toBeNull();
    expect(coord.snapshot().seenEventCount).toBe(0);
  });
});
