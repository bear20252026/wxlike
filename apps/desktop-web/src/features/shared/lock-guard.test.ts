/**
 * 第四轮第 3 项：features 侧平台操作锁定前置守卫。
 * 锁定态来源由 shell lock-policy 的 setLockStateSource 注入（AppProvider 注册）。
 */
import { afterEach, describe, expect, it } from "vitest";
import { setLockStateSource } from "../../shell/lock-policy";
import { lockedPlatformDeny } from "./lock-guard";

afterEach(() => {
  setLockStateSource(null);
});

describe("lockedPlatformDeny", () => {
  it("未锁定时任何 action 都不拦截（fail-open，交给桥裁决）", () => {
    expect(lockedPlatformDeny("platform.file.pick")).toBeNull();
    expect(lockedPlatformDeny("platform.clipboard.write")).toBeNull();
  });

  it("锁定 + deny：返回含原因与“请先解锁”的中文提示", () => {
    setLockStateSource(() => true);
    const file = lockedPlatformDeny("platform.file.pick");
    expect(file).toMatch(/锁定状态下不可用/);
    expect(file).toMatch(/本地文件/);
    expect(file).toMatch(/请先解锁/);

    expect(lockedPlatformDeny("platform.clipboard.write")).toMatch(/剪贴板/);
    expect(lockedPlatformDeny("platform.notification.show")).toMatch(/通知/);
    expect(lockedPlatformDeny("platform.file.save")).toMatch(/本地文件/);
  });

  it("锁定 + allow：不拦截（重连、配置读取、通知权限等）", () => {
    setLockStateSource(() => true);
    expect(lockedPlatformDeny("app.connection.reconnect")).toBeNull();
    expect(lockedPlatformDeny("app.server.config.get")).toBeNull();
    expect(lockedPlatformDeny("platform.notification.permission")).toBeNull();
    expect(lockedPlatformDeny("platform.autostart.get")).toBeNull();
  });

  it("锁定 + protected 业务 action 不在平台守卫拦截（由 shell 切锁屏）", () => {
    setLockStateSource(() => true);
    expect(lockedPlatformDeny("wallet.balance.get")).toBeNull();
    expect(lockedPlatformDeny("video.feed")).toBeNull();
  });
});
