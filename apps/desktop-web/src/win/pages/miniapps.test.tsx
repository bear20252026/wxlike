/**
 * 小程序域组件测试（R42-A4）：
 * - 已安装应用：卡片「卸载」→ 详情弹窗二次确认 → mini.uninstall({app_id}) 真实调用 + 列表重拉；
 * - 卸载失败：弹窗内明确报错，不做本地假移除、不重拉；
 * - 未安装应用：详情弹窗明确「当前版本不支持安装」+ 原因，绝不发起 mini.install。
 * 安装能力核实结论见 discover-api.ts 顶部注释（桥无 mini.install；服务端 POST 诚实 501）。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { __setDemoModeForTest } from "../demo";

const h = vi.hoisted(() => ({
  calls: [] as Array<{ id: string; params: Record<string, unknown> }>,
  route: null as null | ((id: string, params: Record<string, unknown>) => unknown),
}));

vi.mock("../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../service")>();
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

import { ServiceError } from "../service";
import { MiniAppsContent } from "./miniapps";

beforeEach(() => {
  h.calls.length = 0;
  h.route = null;
  __setDemoModeForTest(null);
});

afterEach(() => {
  __setDemoModeForTest(null);
  vi.restoreAllMocks();
});

describe("小程序卸载（mini.uninstall 真实链路）", () => {
  it("已安装应用：确认后调 mini.uninstall 并重新拉取 mini.list，成功提示", async () => {
    h.route = (id) => {
      if (id === "mini.list") {
        return { items: [{ app_id: "m1", name: "已装小程序", installed_version: "1.2.0", description: "测试描述" }] };
      }
      if (id === "mini.uninstall") return { ok: true };
      return {};
    };

    render(<MiniAppsContent />);
    expect(await screen.findByText("已装小程序")).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("mini-uninstall"));
    expect(await screen.findByRole("button", { name: "确认卸载" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "确认卸载" }));

    await waitFor(() => expect(h.calls.some((c) => c.id === "mini.uninstall")).toBe(true));
    const uninstall = h.calls.find((c) => c.id === "mini.uninstall");
    expect(uninstall?.params).toEqual({ app_id: "m1" });

    // 成功后以服务端列表为准重拉
    await waitFor(() => expect(h.calls.filter((c) => c.id === "mini.list")).toHaveLength(2));
    expect(await screen.findByText(/已卸载「已装小程序」/)).toBeInTheDocument();
    // 弹窗关闭
    expect(screen.queryByRole("button", { name: "确认卸载" })).toBeNull();
  });

  it("卸载失败：弹窗内展示错误，不重拉列表、不本地假移除", async () => {
    h.route = (id) => {
      if (id === "mini.list") {
        return { items: [{ app_id: "m1", name: "已装小程序", installed_version: "1.2.0" }] };
      }
      if (id === "mini.uninstall") {
        throw new ServiceError({ code: "OFFLINE", message: "卸载失败：服务暂不可用", actionId: "mini.uninstall", requestId: "t" });
      }
      return {};
    };

    render(<MiniAppsContent />);
    await screen.findByText("已装小程序");

    fireEvent.click(screen.getByTestId("mini-uninstall"));
    await screen.findByRole("button", { name: "确认卸载" });
    fireEvent.click(screen.getByRole("button", { name: "确认卸载" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("卸载失败：服务暂不可用");
    expect(h.calls.filter((c) => c.id === "mini.list")).toHaveLength(1);
    // 弹窗仍在，允许重试
    expect(screen.getByRole("button", { name: "确认卸载" })).toBeInTheDocument();
  });
});

describe("小程序安装（桥/服务端缺失，诚实禁用）", () => {
  it("未安装应用详情弹窗明确不支持安装及原因，且不发起 mini.install", async () => {
    h.route = (id) => (id === "mini.list" ? { items: [{ app_id: "m2", name: "未装小程序" }] } : {});

    render(<MiniAppsContent />);
    await screen.findByText("未装小程序");

    fireEvent.click(screen.getByTestId("mini-detail"));

    const installBtn = await screen.findByRole("button", { name: "安装（当前版本不支持）" });
    expect(installBtn).toBeDisabled();
    // 弹窗内原因说明（桥层 + 服务端 501 缺层）
    expect(document.querySelector(".wx-modal")?.textContent).toMatch(/mini\.install/);
    expect(document.querySelector(".wx-modal")?.textContent).toMatch(/501/);
    expect(h.calls.some((c) => c.id === "mini.install")).toBe(false);
  });
});
