import { describe, expect, it, vi } from "vitest";
import { newRequest, ACTIONS, type ResumeAck } from "../core-contract";
import { createTauriCore } from "./tauri-core";

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

function request() {
  return newRequest(ACTIONS.sessionProjection, {});
}

describe("createTauriCore — invoke 异常映射", () => {
  it("宿主未挂载命令 → NOT_IMPLEMENTED", async () => {
    const invoke: Invoke = async () => {
      throw new Error("command core_dispatch not found");
    };
    const response = await createTauriCore(invoke).dispatch(request());
    expect(response.ok).toBe(false);
    if (!response.ok) {
      expect(response.error.code).toBe("NOT_IMPLEMENTED");
      expect(response.error.message).toContain("宿主未挂载");
    }
  });

  it("网络类异常 → OFFLINE 且可重试", async () => {
    const invoke: Invoke = async () => {
      throw new Error("network unreachable: connection refused");
    };
    const response = await createTauriCore(invoke).dispatch(request());
    expect(response.ok).toBe(false);
    if (!response.ok) {
      expect(response.error.code).toBe("OFFLINE");
      expect(response.error.retryable).toBe(true);
    }
  });

  it("其余异常 → INTERNAL（不吞错也不误报成功）", async () => {
    const invoke: Invoke = async () => {
      throw new Error("serde deserialize blew up");
    };
    const response = await createTauriCore(invoke).dispatch(request());
    expect(response.ok).toBe(false);
    if (!response.ok) expect(response.error.code).toBe("INTERNAL");
  });
});

describe("createTauriCore — 错误信封 code 归一 (normaliseCode)", () => {
  const cases: Array<[string | undefined, string]> = [
    ["UNAUTHENTICATED", "UNAUTHENTICATED"],
    ["VALIDATION", "VALIDATION"],
    ["REQUIRES_CONFIRMATION", "REQUIRES_CONFIRMATION"],
    ["OFFLINE", "OFFLINE"],
    ["weird-unknown-code", "INTERNAL"],
    [undefined, "INTERNAL"],
  ];

  it.each(cases)("code %s → %s", async (code, expected) => {
    const invoke: Invoke = async () =>
      ({
        ok: false,
        error: { code, message: "boom" },
      }) as unknown as Awaited<ReturnType<Invoke>>;
    const response = await createTauriCore(invoke).dispatch(request());
    expect(response.ok).toBe(false);
    if (!response.ok) expect(response.error.code).toBe(expected);
  });

  it("成功信封透传 data；缺失 ok 视为失败", async () => {
    const okInvoke: Invoke = async () => ({ ok: true, data: { phase: "authenticated" } });
    const good = await createTauriCore(okInvoke).dispatch<{ phase: string }>(request());
    expect(good.ok && good.data.phase).toBe("authenticated");

    const badShapeInvoke: Invoke = async () => ({}) as unknown as Awaited<ReturnType<Invoke>>;
    const bad = await createTauriCore(badShapeInvoke).dispatch(request());
    expect(bad.ok).toBe(false);
    if (!bad.ok) expect(bad.error.message).toContain("未知错误");
  });

  it("field_errors 与 retry 元数据保留", async () => {
    const invoke: Invoke = async () =>
      ({
        ok: false,
        error: { code: "VALIDATION", message: "参数不合法", field_errors: { days: "只能是 7/30/90" }, retry_after_ms: 500 },
      }) as unknown as Awaited<ReturnType<Invoke>>;
    const response = await createTauriCore(invoke).dispatch(request());
    expect(response.ok).toBe(false);
    if (!response.ok) {
      expect(response.error.field_errors?.days).toBe("只能是 7/30/90");
      expect(response.error.retry_after_ms).toBe(500);
    }
  });
});

describe("createTauriCore — capabilities 降级", () => {
  it("invoke 失败时按全部能力未知返回", async () => {
    const invoke = vi.fn(async () => {
      throw new Error("nope");
    });
    const caps = await createTauriCore(invoke).capabilities();
    expect(caps.transport).toBe("tauri");
    expect(caps.actions).toEqual([]);
    expect(caps.notes?.[0]).toContain("core_capabilities");
  });
});

describe("createTauriCore — core_subscribe 回执与续订", () => {
  const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

  function ack(over: Partial<ResumeAck> = {}): ResumeAck {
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

  it("订阅把 cursor 透传给 core_subscribe，并把回执交给 onResume", async () => {
    const invoke = vi.fn(async (cmd: string) => (cmd === "core_subscribe" ? ack() : {}));
    const onResume = vi.fn();
    const unsub = createTauriCore(invoke).subscribe(
      { stream_id: "core", cursor: "1:5" },
      () => undefined,
      { onResume },
    );
    await tick();
    expect(invoke).toHaveBeenCalledWith("core_subscribe", {
      cursor: { stream_id: "core", cursor: "1:5" },
    });
    expect(onResume).toHaveBeenCalledTimes(1);
    expect(onResume.mock.calls[0]![0]).toMatchObject({
      gap: false,
      cursor: { stream_id: "core", cursor: "1:9" },
      // 三个序号字段按 number 原样归一，不能被当成游标对象。
      head: 9,
      replayed_from: 0,
      replayed_to: 9,
    });
    unsub();
  });

  it("gap=true 回执（reason/refetch/replayed）原样上交，不伪造续上", async () => {
    const invoke = vi.fn(async () =>
      ack({ gap: true, reason: "journal_truncated", replayed: 3, refetch: [ACTIONS.conversationsList] }),
    );
    const onResume = vi.fn();
    const unsub = createTauriCore(invoke).subscribe(null, () => undefined, { onResume });
    await tick();
    expect(onResume.mock.calls[0]![0]).toMatchObject({
      gap: true,
      reason: "journal_truncated",
      replayed: 3,
      refetch: [ACTIONS.conversationsList],
    });
    unsub();
  });

  it("老桥 NOT_IMPLEMENTED → unavailable 信号，绝不伪造 gap:false", async () => {
    const invoke = vi.fn(async () => {
      throw new Error("command core_subscribe not found");
    });
    const onResume = vi.fn();
    const unsub = createTauriCore(invoke).subscribe(null, () => undefined, { onResume });
    await tick();
    expect(onResume).toHaveBeenCalledTimes(1);
    expect(onResume.mock.calls[0]![0]).toMatchObject({ unavailable: true, code: "NOT_IMPLEMENTED" });
    unsub();
  });

  it("回执缺 cursor → BAD_ACK unavailable", async () => {
    const invoke = vi.fn(async () => ({ subscribed: true }));
    const onResume = vi.fn();
    const unsub = createTauriCore(invoke).subscribe(null, () => undefined, { onResume });
    await tick();
    expect(onResume.mock.calls[0]![0]).toMatchObject({ unavailable: true, code: "BAD_ACK" });
    unsub();
  });

  it("head/replayed_from/replayed_to 为对象/字符串/null → BAD_ACK，不默认 0 冒充", async () => {
    // Rust 实际回执里这三个是 u64 JSON number；若桥误发对象/字符串，前端必须判坏回执而非静默归零。
    const invoke = vi.fn(async () =>
      ack({
        head: { stream_id: "core", cursor: "1:9" } as unknown as number,
        replayed_from: "0" as unknown as number,
        replayed_to: null as unknown as number,
      }),
    );
    const onResume = vi.fn();
    const unsub = createTauriCore(invoke).subscribe(null, () => undefined, { onResume });
    await tick();
    expect(onResume).toHaveBeenCalledTimes(1);
    expect(onResume.mock.calls[0]![0]).toMatchObject({ unavailable: true, code: "BAD_ACK" });
    unsub();
  });

  it("invoke 抛网络错误 → SUBSCRIBE_FAILED unavailable（不吞错）", async () => {
    const invoke = vi.fn(async () => {
      throw new Error("network timeout");
    });
    const onResume = vi.fn();
    const unsub = createTauriCore(invoke).subscribe(null, () => undefined, { onResume });
    await tick();
    expect(onResume.mock.calls[0]![0]).toMatchObject({ unavailable: true, code: "SUBSCRIBE_FAILED" });
    unsub();
  });
});
