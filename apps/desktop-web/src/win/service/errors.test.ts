import { describe, expect, it } from "vitest";
import { stableIdempotencyKey } from "./errors";

describe("stableIdempotencyKey 超长截断不碰撞", () => {
  it("短输入保持长度前缀编码且确定性", () => {
    expect(stableIdempotencyKey("messaging.send", "c1", "m-1")).toBe(
      "14:messaging.send:2:c1:3:m-1",
    );
  });

  it("超长段先截断原文再编码，尾部不同的输入不碰撞且长度受限", () => {
    const a = "x".repeat(200) + "A";
    const b = "x".repeat(200) + "B";
    const k1 = stableIdempotencyKey("send", a);
    const k2 = stableIdempotencyKey("send", b);
    expect(k1).not.toBe(k2);
    expect(k1.length).toBeLessThanOrEqual(180);
    expect(k2.length).toBeLessThanOrEqual(180);
    // 同一输入重试必须复用同一 key。
    expect(stableIdempotencyKey("send", a)).toBe(k1);
  });

  it("多段拼接超 180 时仍有界且不同输入不碰撞", () => {
    const base = Array.from({ length: 20 }, (_, i) => `seg${i}-${"y".repeat(20)}`);
    const k1 = stableIdempotencyKey("act", ...base);
    const k2 = stableIdempotencyKey(
      "act",
      ...base.slice(0, 19).concat(["different-tail"]),
    );
    expect(k1.length).toBeLessThanOrEqual(180);
    expect(k2.length).toBeLessThanOrEqual(180);
    expect(k1).not.toBe(k2);
  });

  it("null/undefined 段保留位置且不产生歧义", () => {
    expect(stableIdempotencyKey("x.y", "a", null, undefined, "b")).toBe(
      "3:x.y:1:a:0::0::1:b",
    );
  });
});
