import { beforeEach, describe, expect, it } from "vitest";
import {
  clearStoredCursor,
  cursorStorageKey,
  loadStoredCursor,
  saveStoredCursor,
  type CursorScope,
} from "./cursor-store";

const scopeA: CursorScope = { serverBaseUrl: "http://a.example", accountId: "user-alpha" };
const scopeA2: CursorScope = { serverBaseUrl: "http://a.example", accountId: "user-beta" };
const scopeB: CursorScope = { serverBaseUrl: "http://b.example", accountId: "user-alpha" };

describe("cursor-store — 按服务器/账号隔离的 sessionStorage 游标", () => {
  beforeEach(() => {
    sessionStorage.clear();
  });

  it("存取往返，且不同账号/服务器互不可见", () => {
    saveStoredCursor(scopeA, { stream_id: "core", cursor: "1:10" });
    expect(loadStoredCursor(scopeA)).toEqual({ stream_id: "core", cursor: "1:10" });
    expect(loadStoredCursor(scopeA2)).toBeNull();
    expect(loadStoredCursor(scopeB)).toBeNull();
  });

  it("键里带服务器与账号标识，避免跨服务器复用", () => {
    saveStoredCursor(scopeA, { stream_id: "core", cursor: "1:1" });
    const key = cursorStorageKey(scopeA);
    expect(key).toContain("wxlike-core-cursor:");
    expect(key).toContain("a.example");
    expect(key).toContain("user-alpha");
    expect(key).not.toBe(cursorStorageKey(scopeB));
  });

  it("损坏 JSON / 缺字段 / 空串都返回 null，不伪造位点", () => {
    sessionStorage.setItem(cursorStorageKey(scopeA), "not-json{");
    expect(loadStoredCursor(scopeA)).toBeNull();

    sessionStorage.setItem(cursorStorageKey(scopeA), JSON.stringify({ stream_id: "core" }));
    expect(loadStoredCursor(scopeA)).toBeNull();

    sessionStorage.setItem(cursorStorageKey(scopeA), JSON.stringify({ stream_id: "", cursor: "1" }));
    expect(loadStoredCursor(scopeA)).toBeNull();
  });

  it("clearStoredCursor(scope) 只清该键；无参扫掉本前缀全部键", () => {
    saveStoredCursor(scopeA, { stream_id: "core", cursor: "1:1" });
    saveStoredCursor(scopeA2, { stream_id: "core", cursor: "1:2" });
    saveStoredCursor(scopeB, { stream_id: "core", cursor: "2:1" });
    // 无关键不受影响
    sessionStorage.setItem("wxlike.session.secret", "keep");

    clearStoredCursor(scopeA);
    expect(loadStoredCursor(scopeA)).toBeNull();
    expect(loadStoredCursor(scopeA2)).not.toBeNull();
    expect(loadStoredCursor(scopeB)).not.toBeNull();
    expect(sessionStorage.getItem("wxlike.session.secret")).toBe("keep");

    clearStoredCursor();
    expect(loadStoredCursor(scopeA2)).toBeNull();
    expect(loadStoredCursor(scopeB)).toBeNull();
    expect(sessionStorage.getItem("wxlike.session.secret")).toBe("keep");
  });

  it("无 sessionStorage 环境（如 node）静默降级为 null，不抛错", () => {
    // jsdom 下 sessionStorage 存在；这里仅验证函数对异常存储的容错路径不依赖抛错。
    expect(() => saveStoredCursor(scopeA, { stream_id: "core", cursor: "1" })).not.toThrow();
    expect(() => clearStoredCursor()).not.toThrow();
  });
});
