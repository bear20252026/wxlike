/**
 * 收藏二级页单测（Wave 1 D 路）：
 * ① favorite.list 真实投影（fake core 返回 2 条 → 渲染 2 条）
 * ② favorite.remove 失败：乐观删除回滚 + 暴露 ServiceError 文案
 * ⑤ 演示态：渲染原 fixture 且不调用任何 action
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { __setDemoModeForTest } from "../../demo";

const h = vi.hoisted(() => ({
  calls: [] as Array<{ id: string; params: Record<string, unknown> }>,
  route: null as null | ((id: string, params: Record<string, unknown>) => unknown),
}));

vi.mock("../../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../service")>();
  const fakeClient: any = {
    call: vi.fn(async (actionId: string, params?: Record<string, unknown>) => {
      h.calls.push({ id: actionId, params: params ?? {} });
      if (h.route) return h.route(actionId, params ?? {});
      return {};
    }),
    subscribe: vi.fn(() => () => {}),
    capabilities: vi.fn(async () => ({})),
  };
  return { ...actual, getWinCoreClient: () => fakeClient };
});

import { createAppService, DesktopAppServiceProvider, getWinCoreClient } from "../../service";
import { FavoritesCategory } from "./favorites-view";

const svc = createAppService({ client: getWinCoreClient() as any });

function renderFavorites(id = "all") {
  return render(
    <DesktopAppServiceProvider service={svc}>
      <FavoritesCategory id={id} />
    </DesktopAppServiceProvider>,
  );
}

beforeEach(() => {
  h.calls.length = 0;
  h.route = null;
});

afterEach(() => {
  __setDemoModeForTest(null);
});

describe("收藏页真实链路", () => {
  it("① favorite.list 返回 2 条 → 渲染 2 张收藏卡", async () => {
    h.route = (id) =>
      id === "favorite.list"
        ? {
            favorites: [
              { id: "f1", title: "收藏一", kind: "link", source: "微信" },
              { id: "f2", title: "收藏二", kind: "image" },
            ],
          }
        : {};

    renderFavorites("all");

    expect(await screen.findByText("收藏一")).toBeInTheDocument();
    expect(screen.getByText("收藏二")).toBeInTheDocument();
    expect(h.calls.some((c) => c.id === "favorite.list")).toBe(true);
  });

  it("② 删除失败：乐观移除后回滚，并暴露错误信息", async () => {
    h.route = (id) => {
      if (id === "favorite.list") {
        return {
          favorites: [
            { id: "f1", title: "收藏一", kind: "link" },
            { id: "f2", title: "收藏二", kind: "link" },
          ],
        };
      }
      if (id === "favorite.remove") {
        throw new Error("网络中断");
      }
      return {};
    };

    renderFavorites("all");
    await screen.findByText("收藏一");

    const deleteBtn = screen.getByRole("button", { name: /删除收藏 收藏一/ });
    fireEvent.click(deleteBtn);

    await waitFor(() => expect(h.calls.some((c) => c.id === "favorite.remove")).toBe(true));

    // 回滚：被乐观移除的卡片重新出现
    expect(await screen.findByText("收藏一")).toBeInTheDocument();
    expect(screen.getByText("收藏二")).toBeInTheDocument();
    // 错误如实暴露（不吞成成功）
    const alert = screen.getByTestId("inline-error");
    expect(alert).toBeInTheDocument();
    expect(alert).toHaveTextContent("网络中断");
  });

  it("⑤ 演示态：渲染原 fixture 且不调用任何 action", () => {
    __setDemoModeForTest(true);
    renderFavorites("all");

    // 演示 fixture 首条标题（标题与来源同名，可能多处命中）
    expect(screen.getAllByText("e路畅通").length).toBeGreaterThan(0);
    expect(h.calls.length).toBe(0);
  });
});
