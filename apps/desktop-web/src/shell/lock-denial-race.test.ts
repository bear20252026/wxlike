import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { domainError, type CoreHandle, type EventEnvelope } from "./core-contract";
import { AppStore } from "./store";
import { __resetCoreSessionForTests } from "../lib/core-transport";

/**
 * 第五轮第 3 项：锁定提示早到竞态（pendingLockDenial）。
 * FORBIDDEN 可能早于 session.phase==="locked" 投影到达：
 * 非 locked 先入队去重 → locked 投影合并一次提示；解锁丢弃；15s 未 locked 普通错误兜底。
 */
function setPhase(store: AppStore, phase: string): void {
  store.applyEvent({
    event_type: "session.state",
    payload: { phase, account: { user_id: "u1" } },
  } as unknown as EventEnvelope);
}

const stubCore = {} as CoreHandle;

describe("pendingLockDenial 锁定提示早到竞态", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    __resetCoreSessionForTests();
    sessionStorage.clear();
    localStorage.clear();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    __resetCoreSessionForTests();
    sessionStorage.clear();
    localStorage.clear();
  });

  it("非 locked 时 FORBIDDEN 只入队（去重），不弹 banner、不落普通 toast；locked 投影后合并一次提示", async () => {
    const store = new AppStore();
    setPhase(store, "authenticated");

    await store.handleError(
      stubCore,
      domainError("FORBIDDEN", "锁定状态下不可写剪贴板"),
      { actionId: "platform.clipboard.write" },
    );
    await store.handleError(
      stubCore,
      domainError("FORBIDDEN", "锁定状态下不可访问本地文件"),
      { actionId: "platform.file.save" },
    );
    // 同 action+文案重复到达：去重，不重复入队。
    await store.handleError(
      stubCore,
      domainError("FORBIDDEN", "锁定状态下不可写剪贴板"),
      { actionId: "platform.clipboard.write" },
    );

    expect(store.getSnapshot().lockPrompt).toBeNull();
    expect(store.getSnapshot().pendingLockDenials).toHaveLength(2);
    expect(store.getSnapshot().toasts).toHaveLength(0);

    // locked 投影到达：合并成一次锁定提示（N 个 + 首条原因 + 解锁入口由 LockPromptHost 渲染）。
    setPhase(store, "locked");

    const prompt = store.getSnapshot().lockPrompt;
    expect(prompt).not.toBeNull();
    expect(prompt?.actionId).toBe("platform.clipboard.write");
    expect(prompt?.message).toContain("2 个操作被拒绝");
    expect(prompt?.message).toContain("锁定状态下不可写剪贴板");
    expect(store.getSnapshot().pendingLockDenials).toHaveLength(0);
    // 锁定错误绝不走通用 toast。
    expect(store.getSnapshot().toasts).toHaveLength(0);
  });

  it("解锁/回到 authenticated 时丢弃 pending，不重复弹、不补弹", async () => {
    const store = new AppStore();
    // 初始 loading（非 locked）下先到一条 FORBIDDEN。
    await store.handleError(
      stubCore,
      domainError("FORBIDDEN", "锁定状态下不可写剪贴板"),
      { actionId: "platform.clipboard.write" },
    );
    expect(store.getSnapshot().pendingLockDenials).toHaveLength(1);

    // 投影回到 authenticated（如会话恢复）：丢弃队列，不弹提示。
    setPhase(store, "authenticated");
    expect(store.getSnapshot().pendingLockDenials).toHaveLength(0);
    expect(store.getSnapshot().lockPrompt).toBeNull();
    expect(store.getSnapshot().toasts).toHaveLength(0);

    // locked → authenticated（解锁）后也不会补弹。
    setPhase(store, "locked");
    expect(store.getSnapshot().lockPrompt).toBeNull();
    setPhase(store, "authenticated");
    expect(store.getSnapshot().lockPrompt).toBeNull();
    expect(store.getSnapshot().pendingLockDenials).toHaveLength(0);
  });

  it("15s 内投影始终未进入 locked：按普通错误兜底一次并 console.warn，不永久憋着", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const store = new AppStore();
    // spy 包一层：既保留真实 toast 落 state，又能在自动 dismiss 后核对“只弹一次”。
    const toastSpy = vi.spyOn(store, "toast");
    setPhase(store, "authenticated");

    await store.handleError(
      stubCore,
      domainError("FORBIDDEN", "疑似别的权限原因"),
      { actionId: "messaging.send" },
    );
    expect(store.getSnapshot().pendingLockDenials).toHaveLength(1);
    expect(store.getSnapshot().toasts).toHaveLength(0);

    vi.advanceTimersByTime(15_000);

    expect(store.getSnapshot().pendingLockDenials).toHaveLength(0);
    expect(store.getSnapshot().toasts).toHaveLength(1);
    expect(store.getSnapshot().toasts[0]?.tone).toBe("error");
    expect(store.getSnapshot().toasts[0]?.text).toContain("疑似别的权限原因");
    expect(toastSpy).toHaveBeenCalledTimes(1);
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining("FORBIDDEN 但会话未进入锁定态"),
      expect.anything(),
    );

    // 定时器只兜底一次：再推进时间（含 toast 自动消失）也不重复弹。
    vi.advanceTimersByTime(20_000);
    expect(toastSpy).toHaveBeenCalledTimes(1);
  });

  it("已锁定时 FORBIDDEN 立即出锁定提示，不走通用网络/参数错误 toast", async () => {
    const store = new AppStore();
    setPhase(store, "authenticated");
    setPhase(store, "locked");

    await store.handleError(
      stubCore,
      domainError("FORBIDDEN", "锁定状态下不可写剪贴板"),
      { actionId: "platform.clipboard.write" },
    );

    const prompt = store.getSnapshot().lockPrompt;
    expect(prompt).not.toBeNull();
    expect(prompt?.message).toBe("锁定状态下不可写剪贴板");
    expect(store.getSnapshot().toasts).toHaveLength(0);
  });
});
