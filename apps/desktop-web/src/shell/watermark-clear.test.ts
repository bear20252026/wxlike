import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ACTIONS,
  domainError,
  ok,
  type ActionRequest,
  type ActionResponse,
  type ConnectionWatermarkClearData,
  type CoreCapabilities,
  type CoreHandle,
  type EventEnvelope,
} from "./core-contract";
import type { SessionProjection } from "./models";
import { AppStore } from "./store";
import { __resetCoreSessionForTests } from "../lib/core-transport";

/**
 * 第六轮第 2 项：换服务器后显式调 app.connection.watermark.clear（scope:"current"，
 * server+账号级），回执 account/scopes 写入 sessionBoundary 报告；失败不静默、按冷订阅降级。
 */
function makeCore(watermark: ActionResponse<ConnectionWatermarkClearData>) {
  const calls: ActionRequest[] = [];
  const core = {
    dispatch: vi.fn(async (req: ActionRequest) => {
      calls.push(req);
      if (req.action_id === ACTIONS.serverConfigSet) {
        const params = req.params as { base_url?: string };
        return ok({ base_url: params.base_url, applied: true });
      }
      if (req.action_id === ACTIONS.connectionWatermarkClear) {
        return watermark;
      }
      if (req.action_id === ACTIONS.serverConfigGet) {
        return ok({
          base_url: "http://new.example",
          default_base_url: "http://default.example",
          source: "saved",
          configurable: true,
        });
      }
      if (req.action_id === ACTIONS.sessionProjection) {
        return ok({ phase: "signed_out" });
      }
      return ok({});
    }),
    capabilities: vi.fn(async () => ({}) as CoreCapabilities),
    subscribe: vi.fn(() => () => undefined),
  } as unknown as CoreHandle;
  return { core, calls };
}

describe("换服务器显式清水位 app.connection.watermark.clear（账号级 scope）", () => {
  beforeEach(() => {
    __resetCoreSessionForTests();
    sessionStorage.clear();
    localStorage.clear();
  });
  afterEach(() => {
    __resetCoreSessionForTests();
    sessionStorage.clear();
    localStorage.clear();
  });

  it("config.set 成功后、bootstrap 前以 scope=current 调一次，account/scopes 透传并清游标冷订阅", async () => {
    const store = new AppStore();
    const { core, calls } = makeCore(
      ok({
        cleared: true,
        scope: "current",
        watermarks: 3,
        events: 7,
        server: "http://new.example",
        account: "user-alpha",
        scopes: 1,
      }),
    );

    const response = await store.saveServerConfig(core, "http://new.example");

    expect(response.ok).toBe(true);
    const wmCall = calls.find((c) => c.action_id === ACTIONS.connectionWatermarkClear);
    expect(wmCall, "必须显式调用 watermark.clear").toBeDefined();
    expect(wmCall?.params).toEqual({ scope: "current" });

    const report = store.getSnapshot().sessionBoundary;
    expect(report?.reason).toBe("server-switch");
    expect(report?.watermarkClear).toMatchObject({
      attempted: true,
      ok: true,
      scope: "current",
      cleared: true,
      watermarks: 3,
      events: 7,
      server: "http://new.example",
      account: "user-alpha",
      scopes: 1,
    });

    // 本窗口清内存游标 + 强制下一次冷订阅（发 null）；其它窗口靠桥清水位后下一轮冷订阅。
    expect(store.getLastCursor()).toBeNull();
    expect(store.consumeColdSubscribe()).toBe(true);

    const toastText = store.getSnapshot().toasts.map((t) => t.text).join("\n");
    expect(toastText).toContain("已清理当前账号持久水位");
    expect(toastText).toContain("3 条游标");
    expect(toastText).toContain("7 条事件");
    expect(toastText).toContain("1 个 scope");
    expect(toastText).toContain("user-alpha");
  });

  it("回执 account/scopes 类型异常时归一化为 null/0，不编造", async () => {
    const store = new AppStore();
    const { core } = makeCore(
      ok({
        cleared: true,
        scope: "current",
        server: null,
        // 故意给错类型：归一化必须兜底，不能把数字/字符串当真实值。
        account: 123 as unknown as string,
        scopes: "x" as unknown as number,
        watermarks: "n" as unknown as number,
        events: null as unknown as number,
      }),
    );

    const response = await store.saveServerConfig(core, "http://new.example");

    expect(response.ok).toBe(true);
    const report = store.getSnapshot().sessionBoundary?.watermarkClear;
    expect(report).toMatchObject({
      ok: true,
      scope: "current",
      server: null,
      account: null,
      scopes: 0,
      watermarks: 0,
      events: 0,
    });
  });

  it("清水位失败（如老桥 NOT_IMPLEMENTED）：报告 ok:false + 警告“水位未清理，已按冷订阅处理”，不推翻 config.set 且仍冷订阅", async () => {
    const store = new AppStore();
    const { core, calls } = makeCore(
      { ok: false, error: domainError("NOT_IMPLEMENTED", "桥未实现 app.connection.watermark.clear") },
    );

    const response = await store.saveServerConfig(core, "http://new.example");

    // config.set 本身已成功并由桥持久化/切基址，故返回体仍 ok；但清水位这一步必须如实记失败。
    expect(response.ok).toBe(true);
    const wmCall = calls.find((c) => c.action_id === ACTIONS.connectionWatermarkClear);
    expect(wmCall?.params).toEqual({ scope: "current" });

    const report = store.getSnapshot().sessionBoundary;
    expect(report?.watermarkClear).toMatchObject({
      attempted: true,
      ok: false,
      scope: "current",
      code: "NOT_IMPLEMENTED",
      account: null,
      scopes: 0,
    });

    const toastText = store.getSnapshot().toasts.map((t) => t.text).join("\n");
    expect(toastText).toContain("水位未显式清理");
    expect(toastText).toContain("已按冷订阅处理");
    // 失败也不静默：强制冷订阅兜底，绝不复用旧游标。
    expect(store.getLastCursor()).toBeNull();
    expect(store.consumeColdSubscribe()).toBe(true);
  });
});

/** 构造一条 session.state 事件；authenticated 时带账号，signed_out 时不带。 */
function sessionStateEvent(phase: SessionProjection["phase"], accountId?: string): EventEnvelope {
  return {
    event_id: `evt-session-${phase}-${accountId ?? "anon"}`,
    aggregate_id: "session",
    aggregate_version: "1",
    event_type: "session.state",
    server_time_ms: new Date().toISOString(),
    payload: {
      phase,
      ...(accountId
        ? { account: { user_id: accountId, name: accountId, device_id: "dev", session_id: "sess" } }
        : {}),
    } as SessionProjection,
  };
}

describe("登出/换号账号级清水位（第七轮 A2，scope=account）", () => {
  beforeEach(() => {
    __resetCoreSessionForTests();
    sessionStorage.clear();
    localStorage.clear();
  });
  afterEach(() => {
    __resetCoreSessionForTests();
    sessionStorage.clear();
    localStorage.clear();
  });

  it("logout：用切换前账号发 scope=account，报告透传真实 scopes/account，且不阻断登出", async () => {
    const store = new AppStore();
    store.applyEvent(sessionStateEvent("authenticated", "user-old"));
    const { core, calls } = makeCore(
      ok({
        cleared: true,
        scope: "account",
        watermarks: 2,
        events: 4,
        server: null,
        account: "user-old",
        scopes: 3,
      }),
    );

    // 真实登出事件路径：session.state signed_out（core 由订阅回调传入）。
    store.applyEvent(sessionStateEvent("signed_out"), core);

    await vi.waitFor(() => {
      expect(store.getSnapshot().sessionBoundary?.watermarkClear).toBeTruthy();
    });

    const wmCall = calls.find((c) => c.action_id === ACTIONS.connectionWatermarkClear);
    expect(wmCall, "登出必须显式调用 watermark.clear").toBeDefined();
    expect(wmCall?.params).toEqual({ scope: "account", account: "user-old" });

    const report = store.getSnapshot().sessionBoundary;
    expect(report?.reason).toBe("logout");
    expect(report?.watermarkClear).toMatchObject({
      attempted: true,
      ok: true,
      scope: "account",
      cleared: true,
      watermarks: 2,
      events: 4,
      server: null,
      account: "user-old",
      scopes: 3,
    });
    // 登出不被清水位阻塞：投影已落到 signed_out。
    expect(store.getSnapshot().session.phase).toBe("signed_out");
    // 冷订阅标记复用 sessionBoundary 既有置位，未新造状态机。
    expect(store.consumeColdSubscribe()).toBe(true);
  });

  it("account-switch：用旧账号（而非新账号）发 scope=account，报告 reason=account-switch 并完成切换", async () => {
    const store = new AppStore();
    store.applyEvent(sessionStateEvent("authenticated", "user-old"));
    const { core, calls } = makeCore(
      ok({
        cleared: true,
        scope: "account",
        watermarks: 1,
        events: 2,
        server: null,
        account: "user-old",
        scopes: 2,
      }),
    );

    store.applyEvent(sessionStateEvent("authenticated", "user-new"), core);

    await vi.waitFor(() => {
      expect(store.getSnapshot().sessionBoundary?.watermarkClear).toBeTruthy();
    });

    const wmCall = calls.find((c) => c.action_id === ACTIONS.connectionWatermarkClear);
    // 关键：参数必须是切换前旧账号，不能用新账号。
    expect(wmCall?.params).toEqual({ scope: "account", account: "user-old" });

    const report = store.getSnapshot().sessionBoundary;
    expect(report?.reason).toBe("account-switch");
    expect(report?.watermarkClear).toMatchObject({
      ok: true,
      scope: "account",
      account: "user-old",
      scopes: 2,
      watermarks: 1,
      events: 2,
      server: null,
    });
    expect(store.getSnapshot().session.phase).toBe("authenticated");
    expect(store.getSnapshot().session.account?.user_id).toBe("user-new");
    expect(store.consumeColdSubscribe()).toBe(true);
  });

  it("logout 清水位失败：不阻断登出，报告 ok:false+code，一次 warning toast，仍强制冷订阅", async () => {
    const store = new AppStore();
    store.applyEvent(sessionStateEvent("authenticated", "user-old"));
    const { core, calls } = makeCore(
      { ok: false, error: domainError("NOT_IMPLEMENTED", "桥未实现 app.connection.watermark.clear") },
    );

    store.applyEvent(sessionStateEvent("signed_out"), core);

    await vi.waitFor(() => {
      expect(store.getSnapshot().sessionBoundary?.watermarkClear).toBeTruthy();
    });

    // 失败也确实发了 account 清理请求（不是没发）。
    const wmCall = calls.find((c) => c.action_id === ACTIONS.connectionWatermarkClear);
    expect(wmCall?.params).toEqual({ scope: "account", account: "user-old" });

    // 登出照常完成，不被失败阻断。
    expect(store.getSnapshot().session.phase).toBe("signed_out");
    const report = store.getSnapshot().sessionBoundary;
    expect(report?.reason).toBe("logout");
    expect(report?.watermarkClear).toMatchObject({
      attempted: true,
      ok: false,
      scope: "account",
      code: "NOT_IMPLEMENTED",
      account: "user-old",
      scopes: 0,
    });

    const toastText = store.getSnapshot().toasts.map((t) => t.text).join("\n");
    expect(toastText).toContain("登出时账号水位未显式清理");
    expect(toastText).toContain("已按强制冷订阅处理");
    expect(store.consumeColdSubscribe()).toBe(true);
  });

  it("切换前取不到账号时不发空 account（watermarkClear=null），边界与登出照常", () => {
    const store = new AppStore();
    const { core, calls } = makeCore(
      ok({ cleared: true, scope: "account", account: null, scopes: 0, watermarks: 0, events: 0, server: null }),
    );

    // 全新 store（无 authenticated 旧账号）直接收到 signed_out：previous=null。
    store.applyEvent(sessionStateEvent("signed_out"), core);

    expect(calls.some((c) => c.action_id === ACTIONS.connectionWatermarkClear)).toBe(false);
    expect(store.getSnapshot().sessionBoundary?.watermarkClear).toBeNull();
    expect(store.getSnapshot().session.phase).toBe("signed_out");
    expect(store.consumeColdSubscribe()).toBe(true);
  });
});
