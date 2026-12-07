// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import {
  __resetResumeRegistryForTests,
  __setResumeToastSink,
  notifyResume,
  registerResumeSubscriber,
  useResumeOnReconnect,
  type ResumeContext,
} from "./resume-registry";

const CTX: ResumeContext = { reason: "stream_reset", refetch: ["wallet.balance.get"] };

describe("resume-registry", () => {
  afterEach(() => {
    __resetResumeRegistryForTests();
    vi.restoreAllMocks();
  });

  it("register 后 notifyResume 透传 ctx；注销后不再调用", async () => {
    const handler = vi.fn();
    const unsub = registerResumeSubscriber("wallet", handler);
    await notifyResume(CTX);
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith(CTX);
    unsub();
    await notifyResume(CTX);
    expect(handler).toHaveBeenCalledTimes(1);
  });

  it("同一 id 重复注册替换旧 handler 并 console.warn；旧注销函数不删新 handler", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const first = vi.fn();
    const second = vi.fn();
    const unsubFirst = registerResumeSubscriber("page", first);
    registerResumeSubscriber("page", second);
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("重复注册"));

    await notifyResume(CTX);
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledTimes(1);

    // 旧注销函数只注销自己那次（first 已不在 map），不能误删替换后的 second。
    unsubFirst();
    await notifyResume(CTX);
    expect(second).toHaveBeenCalledTimes(2);
  });

  it("单条 handler 抛错不中断其它订阅者；逐条 console.error + 汇总 toast", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const toast = vi.fn();
    __setResumeToastSink(toast);
    const bad = vi.fn(() => {
      throw new Error("page boom");
    });
    const good = vi.fn();
    registerResumeSubscriber("bad", bad);
    registerResumeSubscriber("good", good);

    await notifyResume(CTX);
    expect(good).toHaveBeenCalledTimes(1);
    expect(errorSpy).toHaveBeenCalled();
    expect(toast).toHaveBeenCalledTimes(1);
    expect(toast.mock.calls[0]?.[0]).toContain("1 个页面刷新失败");
  });

  it("notifyResume 用 allSettled 语义等待异步 handler 结束", async () => {
    let resolved = false;
    registerResumeSubscriber("async", async () => {
      await new Promise((resolve) => setTimeout(resolve, 5));
      resolved = true;
    });
    await notifyResume(CTX);
    expect(resolved).toBe(true);
  });

  it("无订阅者时直接 resolve，不弹汇总 toast", async () => {
    const toast = vi.fn();
    __setResumeToastSink(toast);
    await expect(notifyResume(CTX)).resolves.toBeUndefined();
    expect(toast).not.toHaveBeenCalled();
  });

  it("useResumeOnReconnect 挂载注册、handler 经 ref 更新不重注册、卸载注销", async () => {
    const handlerA = vi.fn();
    const handlerB = vi.fn();
    const { rerender, unmount } = renderHook(
      ({ handler }) => useResumeOnReconnect("calls", handler),
      { initialProps: { handler: handlerA } },
    );

    await notifyResume(CTX);
    expect(handlerA).toHaveBeenCalledTimes(1);

    rerender({ handler: handlerB });
    await notifyResume(CTX);
    expect(handlerB).toHaveBeenCalledTimes(1);
    expect(handlerA).toHaveBeenCalledTimes(1); // ref 已切到 B，不再调 A

    unmount();
    await notifyResume(CTX);
    expect(handlerB).toHaveBeenCalledTimes(1); // 卸载后不再调用
  });
});
