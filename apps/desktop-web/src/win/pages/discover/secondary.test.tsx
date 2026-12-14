/**
 * 发现域二级页单测（Wave 1 D 路）：
 * ③ 小程序安装：桥无 mini.install → 点击给出「当前版本未实现」且不调任何 action
 * ④ 公众号文章：桥无 articles/publishers → 整页未实现占位，不白屏
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { __setDemoModeForTest } from "../../demo";

const h = vi.hoisted(() => ({
  calls: [] as Array<{ id: string; params: Record<string, unknown> }>,
  route: null as null | ((id: string, params: Record<string, unknown>) => unknown),
}));

vi.mock("../../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../service")>();
  const fakeClient = {
    call: vi.fn(async (actionId: string, params?: Record<string, unknown>) => {
      h.calls.push({ id: actionId, params: params ?? {} });
      if (h.route) return h.route(actionId, params ?? {});
      return {};
    }),
    subscribe: vi.fn(() => () => {}),
    capabilities: vi.fn(async () => ({})),
  };
  return {
    ...actual,
    getWinCoreClient: () => fakeClient,
    // 页面统一经 getWinBridgeApi() 取桥；测试把它接到同一个 fake core，保持调用断言不变。
    getWinBridgeApi: () => actual.createWinBridgeApi(fakeClient as never),
  };
});

import { MiniAppsContent } from "../miniapps";
import { ArticlesContent } from "../articles";

beforeEach(() => {
  h.calls.length = 0;
  h.route = null;
});

afterEach(() => {
  __setDemoModeForTest(null);
});

describe("小程序页", () => {
  it("③ mini.list 真实列表；安装按钮禁用，点击给出未实现且不调 mini.install", async () => {
    h.route = (id) =>
      id === "mini.list"
        ? { items: [{ app_id: "m1", name: "测试小程序" }] }
        : {};

    render(<MiniAppsContent />);

    expect(await screen.findByText("测试小程序")).toBeInTheDocument();

    const install = screen.getByTestId("mini-install");
    // 视觉/语义上禁用，但保留点击以给出明确反馈（不静默、不假成功）
    expect(install).toHaveAttribute("aria-disabled", "true");

    fireEvent.click(install);

    // 点击后出现明确的未实现说明
    expect(await screen.findByText(/点击不会发起任何安装请求/)).toBeInTheDocument();
    // 桥不存在 mini.install：绝不发起该 action
    expect(h.calls.some((c) => c.id === "mini.install")).toBe(false);
    // 仅发生过 mini.list
    expect(h.calls.map((c) => c.id)).toEqual(["mini.list"]);
  });
});

describe("公众号文章页", () => {
  it("④ 桥无 articles/publishers：整页未实现占位且保留版式骨架，不白屏", () => {
    render(<ArticlesContent />);

    expect(screen.getAllByText("当前版本未实现").length).toBeGreaterThan(0);
    // 保留右侧内容区骨架
    expect(document.querySelector(".wx-ar-content")).not.toBeNull();
    // 统一占位组件标记
    expect(document.querySelector("[data-not-implemented='true']")).not.toBeNull();
  });
});
