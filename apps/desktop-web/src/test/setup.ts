import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, vi } from "vitest";

afterEach(() => {
  cleanup();
  window.location.hash = "";
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-compact");
});

if (!window.matchMedia) {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: (query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    }),
  });
}

if (!globalThis.ResizeObserver) {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
}

// jsdom 31 未实现 window.URL.createObjectURL；vitest 5.1.2 的 jsdom 兼容层
// （makeCompatBlob）又无法读取 jsdom 31 的 Blob 内部字节，调用会抛
// “Vitest cannot read the bytes of a jsdom Blob”。业务代码仅用它生成 <img src>
// 预览占位地址，测试不读取 blob 字节，这里提供稳定的测试桩（revoke 为 no-op）。
let mockBlobSeq = 0;
URL.createObjectURL = vi.fn((_blob: Blob) => `blob:mock-${++mockBlobSeq}`);
URL.revokeObjectURL = vi.fn((_url: string) => {});
