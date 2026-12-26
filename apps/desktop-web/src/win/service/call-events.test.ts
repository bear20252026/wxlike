import { afterEach, describe, expect, it, vi } from "vitest";
import { emitCallSignal, subscribeCallSignal, type CallSignalEvent } from "./call-events";

describe("call-events", () => {
  const offs: Array<() => void> = [];
  afterEach(() => {
    offs.splice(0).forEach((off) => off());
  });

  it("forwards call.signal events to subscribers and stops after unsubscribe", () => {
    const seen: CallSignalEvent[] = [];
    const off = subscribeCallSignal((e) => seen.push(e));
    offs.push(off);
    emitCallSignal({ convId: "d-a~b", sender: "b", kind: "call.signal", call: { state: "ringing" } });
    expect(seen).toHaveLength(1);
    expect(seen[0].call).toEqual({ state: "ringing" });
    off();
    emitCallSignal({ convId: "d-a~b", sender: "b", kind: "call.signal", call: { state: "ended" } });
    expect(seen).toHaveLength(1);
  });

  it("isolates a throwing subscriber from the rest", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const ok = vi.fn();
    offs.push(subscribeCallSignal(() => { throw new Error("boom"); }));
    offs.push(subscribeCallSignal(ok));
    emitCallSignal({ convId: "c1", sender: "a", kind: "call.signal", call: null });
    expect(ok).toHaveBeenCalledTimes(1);
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });
});
