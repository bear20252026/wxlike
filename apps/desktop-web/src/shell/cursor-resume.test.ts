import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ACTIONS,
  newRequest,
  type CoreHandle,
  type ResumeAck,
  type SubscribeOptions,
} from "./core-contract";
import { AppStore, gapReasonText, planRefetch, subscribeCoreEvents } from "./store";
import { createFixtureCore } from "./adapters/fixture/fixture-core";
import { __resetCoreSessionForTests, coreSessionSnapshot } from "../lib/core-transport";
import { __resetResumeRegistryForTests, registerResumeSubscriber } from "./resume-registry";

function makeAck(over: Partial<ResumeAck> = {}): ResumeAck {
  return {
    subscribed: true,
    stream_id: "core",
    cursor: { stream_id: "core", cursor: "1:9" },
    // head/replayed_from/replayed_to 是 Rust u64 序号（JSON number），只有 cursor 是对象。
    head: 9,
    replayed: 0,
    replayed_from: 0,
    replayed_to: 9,
    gap: false,
    reason: null,
    refetch: [],
    ...over,
  };
}

describe("cursor 续订 — store 订阅链路", () => {
  beforeEach(() => {
    __resetCoreSessionForTests();
    sessionStorage.clear();
    localStorage.clear();
  });
  afterEach(() => {
    __resetCoreSessionForTests();
    __resetResumeRegistryForTests();
    sessionStorage.clear();
    localStorage.clear();
  });

  async function loggedInStore() {
    const fixture = createFixtureCore({ latencyMs: 0 });
    const store = new AppStore();
    const unsub = fixture.subscribe(null, (event) => store.applyEvent(event));
    await store.bootstrap(fixture);
    await fixture.dispatch(
      newRequest(ACTIONS.login, { username: "user-alpha", password: "demo1234" }),
    );
    return { fixture, store, unsub };
  }

  it("事件 cursor 记入内存并持久化；重订阅经 subscribeCoreEvents 带 lastCursor", async () => {
    const { fixture, store, unsub } = await loggedInStore();
    const cursor = store.getLastCursor();
    expect(cursor, "登录事件应带 fixture 生成的 cursor").not.toBeNull();
    expect(cursor!.stream_id).toBe("core");
    const stored = sessionStorage.getItem("wxlike-core-cursor:default::user-alpha");
    expect(stored, "cursor 应按 default 服务器 + user-alpha 账号持久化").toContain(cursor!.cursor);

    // 模拟断线恢复后重订阅：subscribeCoreEvents 必须带最近游标，不许固定 null。
    const recorded: { cursor: unknown; options?: SubscribeOptions } = {
      cursor: undefined,
    };
    const recording: CoreHandle = {
      dispatch: (req) => fixture.dispatch(req),
      capabilities: () => fixture.capabilities(),
      subscribe: (c, h, o) => {
        recorded.cursor = c;
        recorded.options = o;
        return fixture.subscribe(c, h, o);
      },
    };
    const generation = coreSessionSnapshot().generation;
    const resub = subscribeCoreEvents(recording, store, generation);
    expect(recorded.cursor).toEqual(cursor);

    // onResume 接线：gap 回执能进入 store.handleResume（同步段先落 resumeStatus）。
    recorded.options?.onResume?.(
      makeAck({ gap: true, reason: "stream_reset", refetch: [ACTIONS.conversationsList] }),
    );
    expect(store.getSnapshot().resumeStatus?.kind).toBe("gap");

    resub();
    unsub();
  });

  it("gap=true：重置到 ack.cursor、toast 带 reason 中文、loadWorkspace 全量补拉", async () => {
    const { fixture, store, unsub } = await loggedInStore();
    const oldCursor = store.getLastCursor()!;
    const ack = makeAck({
      gap: true,
      reason: "journal_truncated",
      refetch: [ACTIONS.conversationsList, "unknown.action"],
    });
    const dispatchSpy = vi.spyOn(fixture, "dispatch");
    const resumeHandler = vi.fn();
    const unreg = registerResumeSubscriber("gap-test", resumeHandler);
    await store.handleResume(fixture, ack);

    expect(store.getLastCursor()).toEqual(ack.cursor);
    expect(store.getLastCursor()).not.toEqual(oldCursor);
    expect(store.getSnapshot().resumeStatus).toMatchObject({
      kind: "gap",
      reason: "journal_truncated",
      refetchCount: 2,
    });
    const toast = store.getSnapshot().toasts.at(-1)?.text ?? "";
    expect(toast).toContain("缺口");
    expect(toast).toContain("补发窗口");
    // loadWorkspace 至少发了 conversationsList（全量补拉）。
    const actions = dispatchSpy.mock.calls.map((call) => call[0].action_id);
    expect(actions).toContain(ACTIONS.conversationsList);
    // 先 loadWorkspace 后 notifyResume：订阅者拿到的是 gap 上下文（reason/refetch 原样）。
    expect(resumeHandler).toHaveBeenCalledTimes(1);
    expect(resumeHandler.mock.calls[0]?.[0]).toMatchObject({
      reason: "journal_truncated",
      refetch: [ACTIONS.conversationsList, "unknown.action"],
    });
    unreg();
    dispatchSpy.mockRestore();
    unsub();
  });

  it("unavailable（老桥 NOT_IMPLEMENTED）：不伪造 gap，toast 提示并全量刷新", async () => {
    const { fixture, store, unsub } = await loggedInStore();
    await store.handleResume(fixture, { unavailable: true, code: "NOT_IMPLEMENTED" });
    expect(store.getSnapshot().resumeStatus).toMatchObject({
      kind: "unavailable",
      gap: false,
      reason: "NOT_IMPLEMENTED",
    });
    expect(store.getSnapshot().toasts.at(-1)?.text).toContain("续订能力不可用");
    unsub();
  });

  it("gap=false：记住回执 cursor 并留 resumed 痕迹，不弹缺口 toast", async () => {
    const { fixture, store, unsub } = await loggedInStore();
    const ack = makeAck({ gap: false, replayed: 2 });
    await store.handleResume(fixture, ack);
    expect(store.getLastCursor()).toEqual(ack.cursor);
    expect(store.getSnapshot().resumeStatus?.kind).toBe("resumed");
    expect(store.getSnapshot().toasts.some((t) => t.text.includes("缺口"))).toBe(false);
    unsub();
  });

  it("会话边界清空内存与 sessionStorage 游标，不跨服务器/账号复用", async () => {
    const { store, unsub } = await loggedInStore();
    expect(store.getLastCursor()).not.toBeNull();
    expect(sessionStorage.length).toBeGreaterThan(0);
    store.sessionBoundary("logout");
    expect(store.getLastCursor()).toBeNull();
    const keys = Array.from({ length: sessionStorage.length }, (_, i) => sessionStorage.key(i));
    expect(keys.some((key) => key?.startsWith("wxlike-core-cursor:"))).toBe(false);
    unsub();
  });

  it("planRefetch 映射已知/未知/工作区 action；gapReasonText 给中文解释", () => {
    const plan = planRefetch([
      ACTIONS.conversationsList,
      ACTIONS.walletBalanceGet,
      "mystery.action",
    ]);
    expect(plan.known).toEqual([ACTIONS.conversationsList, ACTIONS.walletBalanceGet]);
    expect(plan.unknown).toEqual(["mystery.action"]);
    expect(plan.workspace).toEqual([ACTIONS.conversationsList]);
    expect(plan.otherDomains).toEqual([ACTIONS.walletBalanceGet]);

    expect(gapReasonText("stream_reset")).toContain("重启");
    expect(gapReasonText("journal_truncated")).toContain("滚过");
    expect(gapReasonText("journal_lost")).toContain("持久层");
    expect(gapReasonText("retention_expired")).toContain("保留窗口");
    expect(gapReasonText("invalid_cursor")).toContain("不可信");
    expect(gapReasonText("cursor_ahead")).toContain("超前");
    expect(gapReasonText(null)).toContain("缺口");
  });

  it("journal_lost（持久层缺失/损坏）即使本地有 cursor 也全量刷新并重置到 ack.cursor", async () => {
    const { fixture, store, unsub } = await loggedInStore();
    const oldCursor = store.getLastCursor()!;
    const ack = makeAck({ gap: true, reason: "journal_lost", refetch: [ACTIONS.conversationsList] });
    const dispatchSpy = vi.spyOn(fixture, "dispatch");
    await store.handleResume(fixture, ack);

    expect(store.getLastCursor()).toEqual(ack.cursor);
    expect(store.getLastCursor()).not.toEqual(oldCursor);
    const actions = dispatchSpy.mock.calls.map((call) => call[0].action_id);
    expect(actions).toContain(ACTIONS.conversationsList);
    expect(store.getSnapshot().toasts.at(-1)?.text).toContain("持久层");
    dispatchSpy.mockRestore();
    unsub();
  });

  it("换服务器边界后首次订阅冷订阅发 null（forceColdSubscribe 一次性），不沿用旧服务器游标", async () => {
    const { fixture, store, unsub } = await loggedInStore();
    expect(store.getLastCursor()).not.toBeNull();
    store.sessionBoundary("server-switch");

    const recorded: { cursor: unknown } = { cursor: undefined };
    const recording: CoreHandle = {
      dispatch: (req) => fixture.dispatch(req),
      capabilities: () => fixture.capabilities(),
      subscribe: (c, h, o) => {
        recorded.cursor = c;
        return fixture.subscribe(c, h, o);
      },
    };
    const generation = coreSessionSnapshot().generation;
    const sub = subscribeCoreEvents(recording, store, generation);
    expect(recorded.cursor, "换服务器后首次订阅必须冷订阅发 null").toBeNull();
    sub();
    unsub();
  });
});
