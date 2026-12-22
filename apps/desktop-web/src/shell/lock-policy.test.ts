import { afterEach, describe, expect, it } from "vitest";
import {
  LOCK_ALLOW,
  LOCK_DENY,
  LOCK_DENY_PREFIXES,
  LOCK_POLICY_VERSION,
} from "../generated/lock-policy";
import { isSessionLocked, lockDecision, lockDenyReason, setLockStateSource } from "./lock-policy";

/**
 * 锁策略消费构建期生成物 src/generated/lock-policy.ts（由 scripts/gen-lock-policy-ts.mjs
 * 从 contracts/lock-policy.json 生成）。测试断言生成物常量与条数，不再直接读 JSON。
 */
describe("lock-policy 消费 generated/lock-policy 生成物", () => {
  afterEach(() => {
    setLockStateSource(null);
  });

  it("生成物版本为 1，且 allow=23 / deny=9 / deny_prefixes=2（冻结条数）", () => {
    expect(LOCK_POLICY_VERSION).toBe(1);
    expect(LOCK_ALLOW).toHaveLength(23);
    expect(LOCK_DENY).toHaveLength(9);
    expect(LOCK_DENY_PREFIXES).toHaveLength(2);
    for (const actionId of LOCK_ALLOW) expect(typeof actionId).toBe("string");
    for (const entry of LOCK_DENY) {
      expect(typeof entry.action).toBe("string");
      expect(typeof entry.reason).toBe("string");
    }
    for (const entry of LOCK_DENY_PREFIXES) {
      expect(typeof entry.prefix).toBe("string");
      expect(typeof entry.reason).toBe("string");
    }
  });

  it("LOCK_ALLOW 全部判 allow 且无 deny 原因（含第六轮 watermark.clear）", () => {
    for (const actionId of LOCK_ALLOW) {
      expect(lockDecision(actionId), actionId).toBe("allow");
      expect(lockDenyReason(actionId), `${actionId} 不应有 deny 原因`).toBeNull();
    }
    expect(LOCK_ALLOW).toContain("app.connection.watermark.clear");
    // 窗口 4 个 + 托盘角标等基础豁免仍在。
    for (const actionId of [
      "platform.window.minimize",
      "platform.window.toggle_maximize",
      "platform.window.close",
      "platform.window.fullscreen",
      "platform.tray.set_badge",
      "security.unlock",
      "app.connection.status",
      "app.connection.reconnect",
    ]) {
      expect(lockDecision(actionId), actionId).toBe("allow");
    }
  });

  it("LOCK_DENY 精确动作全部判 deny，且原因与生成物逐字一致（前后端同一句话）", () => {
    for (const entry of LOCK_DENY) {
      expect(lockDecision(entry.action), entry.action).toBe("deny");
      expect(lockDenyReason(entry.action), entry.action).toBe(entry.reason);
      expect(entry.reason).toContain("锁定");
    }
    // 代表性文案：剪贴板 / 切服务器 / 凭据 / 文件 / 通知。
    expect(lockDenyReason("platform.clipboard.write")).toBe("锁定状态下不可写剪贴板");
    expect(lockDenyReason("app.server.config.set")).toBe(
      "锁定状态下不可切换服务器（会作废当前解锁会话）",
    );
    expect(lockDenyReason("platform.secrets.get")).toBe("锁定状态下不可读写凭据");
    expect(lockDenyReason("platform.file.save")).toBe("锁定状态下不可访问本地文件");
    expect(lockDenyReason("platform.notification.show")).toBe(
      "锁定状态下不弹通知（可能泄露消息内容），解锁后可用",
    );
  });

  it("LOCK_DENY_PREFIXES 前缀族也判 deny，原因取生成物前缀文案（含契约外同前缀 action）", () => {
    for (const entry of LOCK_DENY_PREFIXES) {
      const probe = `${entry.prefix}rotate`;
      expect(lockDecision(probe), probe).toBe("deny");
      expect(lockDenyReason(probe), probe).toBe(entry.reason);
    }
    expect(lockDecision("platform.secrets.rotate")).toBe("deny");
    expect(lockDecision("platform.file.upload")).toBe("deny");
    expect(lockDenyReason("platform.file.upload")).toBe("锁定状态下不可访问本地文件");
    // 核心 secrets.status 是 allow，不能被 platform.secrets. 前缀误伤。
    expect(lockDecision("secrets.status")).toBe("allow");
  });

  it("其余业务 action 为 protected（锁定时不渲染业务 UI）", () => {
    for (const actionId of [
      "messaging.send",
      "conversations.list",
      "commerce.balance.get",
      "video.feed",
      "file.list",
      "mini.list",
    ]) {
      expect(lockDecision(actionId), actionId).toBe("protected");
      expect(lockDenyReason(actionId)).toBeNull();
    }
  });

  it("isSessionLocked 由 AppProvider 注册的来源驱动；未注册/异常时按未锁定处理", () => {
    expect(isSessionLocked()).toBe(false);
    setLockStateSource(() => true);
    expect(isSessionLocked()).toBe(true);
    setLockStateSource(() => false);
    expect(isSessionLocked()).toBe(false);
    setLockStateSource(() => {
      throw new Error("boom");
    });
    expect(isSessionLocked()).toBe(false);
    setLockStateSource(null);
  });
});
