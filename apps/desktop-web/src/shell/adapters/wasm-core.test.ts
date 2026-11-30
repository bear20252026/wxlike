import { afterEach, describe, expect, it, vi } from "vitest";

import { createWasmCore } from "./wasm-core";

/** 最小 wasm 模块壳：`default` 是 init，`WxlikeCore.new` 返回给定实例。 */
function loaderFor(instance: Record<string, unknown>) {
  return async () => ({
    default: async () => undefined,
    WxlikeCore: { new: async () => instance },
  });
}

function baseInstance(extra: Record<string, unknown> = {}) {
  return {
    dispatch: async () => `{"ok":true,"data":{}}`,
    capabilities: () => "{}",
    pump_once: async () => "{}",
    subscribe: async () => ({ unsubscribe: () => undefined }),
    shutdown: () => undefined,
    ...extra,
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("M-17 租约心跳", () => {
  it("按 LEASE_RENEW_MS 续约，续约失败后停止心跳", async () => {
    vi.useFakeTimers();
    const renew = vi.fn().mockReturnValue(true);
    await createWasmCore({ loader: loaderFor(baseInstance({ renew_lease: renew })) });

    expect(renew).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(renew).toHaveBeenCalledTimes(1);

    renew.mockReturnValue(false);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(renew).toHaveBeenCalledTimes(2);

    // 已经失去租约：不再续，也不无限重试。
    await vi.advanceTimersByTimeAsync(30_000);
    expect(renew).toHaveBeenCalledTimes(2);
  });

  it("旧产物没有 renew_lease 时不装心跳", async () => {
    vi.useFakeTimers();
    await createWasmCore({ loader: loaderFor(baseInstance()) });
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(30_000);
  });
});
