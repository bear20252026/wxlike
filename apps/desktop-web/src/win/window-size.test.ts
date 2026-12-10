/**
 * 登录态窗口尺寸编排单测（r43/win）。
 *
 * 覆盖任务要求：
 * 1. 登录态 → compact / 已认证 → main 的档位选择（含 locked/loading 边界）；
 * 2. 启动先 resize/restore 再 show（不允许先闪大窗）；
 * 3. 登录成功 / 锁屏 / 登出的跨档迁移顺序；同档不重复 IPC；
 * 4. resize 被 pin 拒绝时编排不抛错（不伪造成功，由回包 reason 记录）。
 */
import { describe, expect, it, vi } from "vitest";
import {
  COMPACT_WINDOW,
  MAIN_WINDOW,
  sizeForTier,
  syncWindowToAuth,
  tierForAuthPhase,
  type WindowHost,
  type WindowResizeOutcome,
} from "./window-size";

function fakeHost() {
  const calls: string[] = [];
  const resize = vi.fn<WindowHost["resize"]>(async (w: number, h: number) => {
    calls.push(`resize:${w}x${h}`);
    return { ok: true, changed: true, logical: { width: w, height: h } };
  });
  const show = vi.fn<WindowHost["show"]>(async () => {
    calls.push("show");
  });
  const restoreStartup = vi.fn<WindowHost["restoreStartup"]>(async () => {
    calls.push("restoreStartup");
    return { ok: true } satisfies WindowResizeOutcome;
  });
  const host: WindowHost = { resize, show, restoreStartup };
  return { host, calls, resize, show, restoreStartup };
}

describe("tierForAuthPhase 档位选择", () => {
  it("已认证且未锁定 → main；锁定 → compact", () => {
    expect(tierForAuthPhase("authenticated", false)).toBe("main");
    expect(tierForAuthPhase("authenticated", true)).toBe("compact");
    expect(tierForAuthPhase("locked", false)).toBe("compact");
  });

  it("未认证各相位 → compact", () => {
    for (const phase of ["signed_out", "waiting", "confirm", "error"]) {
      expect(tierForAuthPhase(phase, false)).toBe("compact");
    }
  });

  it("loading（restore 未判定）→ null，窗口保持隐藏", () => {
    expect(tierForAuthPhase("loading", false)).toBeNull();
  });

  it("sizeForTier 取两档常量", () => {
    expect(sizeForTier("compact")).toEqual(COMPACT_WINDOW);
    expect(sizeForTier("main")).toEqual(MAIN_WINDOW);
    expect(COMPACT_WINDOW).toEqual({ width: 440, height: 620 });
    expect(MAIN_WINDOW).toEqual({ width: 1180, height: 760 });
  });
});

describe("syncWindowToAuth 启动顺序（先 resize/restore 再 show）", () => {
  it("冷启动已登录：restoreStartup 先于 show", async () => {
    const { host, calls, restoreStartup, show } = fakeHost();
    const r = await syncWindowToAuth("authenticated", false, host, {
      startup: true,
      lastTier: null,
    });
    expect(r.tier).toBe("main");
    expect(calls).toEqual(["restoreStartup", "show"]);
    expect(calls.indexOf("restoreStartup")).toBeLessThan(calls.indexOf("show"));
    expect(restoreStartup).toHaveBeenCalledTimes(1);
    expect(show).toHaveBeenCalledTimes(1);
  });

  it("冷启动未登录：先 resize 440×620 再 show", async () => {
    const { host, calls } = fakeHost();
    const r = await syncWindowToAuth("signed_out", false, host, {
      startup: true,
      lastTier: null,
    });
    expect(r.tier).toBe("compact");
    expect(calls).toEqual(["resize:440x620", "show"]);
    expect(calls.indexOf("resize:440x620")).toBeLessThan(calls.indexOf("show"));
  });

  it("冷启动锁屏 / 错误态同样走紧凑档", async () => {
    for (const phase of ["locked", "error"]) {
      const { host, calls } = fakeHost();
      const r = await syncWindowToAuth(phase, phase === "locked", host, {
        startup: true,
        lastTier: null,
      });
      expect(r.tier).toBe("compact");
      expect(calls[0]).toBe("resize:440x620");
      expect(calls[1]).toBe("show");
    }
  });

  it("loading 启动不发任何动作（窗口保持 visible:false）", async () => {
    const { host, calls } = fakeHost();
    const r = await syncWindowToAuth("loading", false, host, {
      startup: true,
      lastTier: null,
    });
    expect(r.tier).toBeNull();
    expect(calls).toEqual([]);
  });

  it("forceTier（演示态）覆盖相位：main 走 restoreStartup", async () => {
    const { host, calls } = fakeHost();
    const r = await syncWindowToAuth("loading", false, host, {
      startup: true,
      lastTier: null,
      forceTier: "main",
    });
    expect(r.tier).toBe("main");
    expect(calls).toEqual(["restoreStartup", "show"]);
  });
});

describe("syncWindowToAuth 状态迁移", () => {
  it("登录成功：compact → main，先 resize 1180×760 再 show", async () => {
    const { host, calls } = fakeHost();
    const r = await syncWindowToAuth("authenticated", false, host, {
      startup: false,
      lastTier: "compact",
    });
    expect(r.tier).toBe("main");
    expect(calls).toEqual(["resize:1180x760", "show"]);
  });

  it("锁屏 / 登出：main → compact，缩回 440×620", async () => {
    const { host, calls } = fakeHost();
    const r = await syncWindowToAuth("locked", true, host, {
      startup: false,
      lastTier: "main",
    });
    expect(r.tier).toBe("compact");
    expect(calls).toEqual(["resize:440x620", "show"]);
  });

  it("同档重复相位不重复发 IPC", async () => {
    const { host, calls, resize, show } = fakeHost();
    const r = await syncWindowToAuth("authenticated", false, host, {
      startup: false,
      lastTier: "main",
    });
    expect(r.tier).toBe("main");
    expect(calls).toEqual([]);
    expect(resize).not.toHaveBeenCalled();
    expect(show).not.toHaveBeenCalled();
  });

  it("resize 被 pin 拒绝：编排不抛错，仍完成 show（回包原因留给上层）", async () => {
    const { host, resize, show } = fakeHost();
    resize.mockResolvedValueOnce({
      ok: false,
      rejected: true,
      reason: "pinned",
      pinned: true,
    });
    await expect(
      syncWindowToAuth("authenticated", false, host, { startup: false, lastTier: "compact" }),
    ).resolves.toBeTruthy();
    expect(resize).toHaveBeenCalledWith(1180, 760);
    expect(show).toHaveBeenCalledTimes(1);
  });
});
