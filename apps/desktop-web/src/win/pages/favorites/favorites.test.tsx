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
  calls: [] as Array<{
    id: string;
    params: Record<string, unknown>;
    options?: { idempotencyKey?: string };
  }>,
  route: null as null | ((id: string, params: Record<string, unknown>) => unknown),
}));

vi.mock("../../service", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../service")>();
  const fakeClient = {
    call: vi.fn(
      async (actionId: string, params?: Record<string, unknown>, options?: { idempotencyKey?: string }) => {
        h.calls.push({ id: actionId, params: params ?? {}, options });
        if (h.route) return h.route(actionId, params ?? {});
        return {};
      },
    ),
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

import { createAppService, DesktopAppServiceProvider, getWinCoreClient } from "../../service";
import { FavoritesCategory } from "./favorites-view";

const svc = createAppService({ client: getWinCoreClient() });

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

    // 删除调用参数与幂等键正确
    const removeCall = h.calls.find((c) => c.id === "favorite.remove");
    expect(removeCall?.params).toMatchObject({ id: "f1" });
    expect(String(removeCall?.options?.idempotencyKey ?? "")).toContain("f1");
  });

  it("③ 点击收藏项打开 favorite.one 真实详情（服务端正文，非列表快照拼接）", async () => {
    h.route = (id) => {
      if (id === "favorite.list") {
        return { favorites: [{ id: "f1", title: "收藏一", kind: "message" }] };
      }
      if (id === "favorite.one") {
        return {
          id: "f1",
          title: "收藏一",
          kind: "message",
          text: "服务端正文快照",
          sender: "小明",
          source_kind: "message",
          source_conv: "d-alice~bob",
          created_at: 1700000000,
        };
      }
      return {};
    };

    renderFavorites("all");
    await screen.findByText("收藏一");
    fireEvent.click(screen.getByText("收藏一"));

    expect(await screen.findByText("服务端正文快照")).toBeInTheDocument();
    expect(screen.getByText(/来自：小明/)).toBeInTheDocument();
    const oneCall = h.calls.find((c) => c.id === "favorite.one");
    expect(oneCall?.params).toMatchObject({ id: "f1" });
  });

  it("④ 编辑收藏名称调用 favorite.update（参数/幂等键），成功后列表与详情即时更新", async () => {
    h.route = (id) => {
      if (id === "favorite.list") {
        return { favorites: [{ id: "f1", title: "旧名称", kind: "note" }] };
      }
      if (id === "favorite.one") {
        return { id: "f1", title: "旧名称", kind: "note", text: "笔记正文" };
      }
      if (id === "favorite.update") {
        return { id: "f1", title: "新名称", kind: "note", text: "笔记正文" };
      }
      return {};
    };

    renderFavorites("all");
    await screen.findByText("旧名称");
    fireEvent.click(screen.getByText("旧名称"));
    await screen.findByText("笔记正文");

    fireEvent.click(screen.getByRole("button", { name: /编辑名称/ }));
    const input = await screen.findByLabelText("收藏名称 / 备注");
    fireEvent.change(input, { target: { value: "新名称" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => expect(h.calls.some((c) => c.id === "favorite.update")).toBe(true));
    const updateCall = h.calls.find((c) => c.id === "favorite.update");
    expect(updateCall?.params).toMatchObject({ id: "f1", snapshot_label: "新名称" });
    expect(String(updateCall?.options?.idempotencyKey ?? "")).toContain("f1");

    // 列表卡片与详情标题都更新为新名称
    expect((await screen.findAllByText("新名称")).length).toBeGreaterThanOrEqual(2);
  });

  it("⑤ favorite.update 失败：Modal 内联错误反馈且不关闭，不假装保存成功", async () => {
    h.route = (id) => {
      if (id === "favorite.list") {
        return { favorites: [{ id: "f1", title: "旧名称", kind: "note" }] };
      }
      if (id === "favorite.one") {
        return { id: "f1", title: "旧名称", kind: "note" };
      }
      if (id === "favorite.update") {
        throw new Error("保存失败：服务端拒绝");
      }
      return {};
    };

    renderFavorites("all");
    await screen.findByText("旧名称");
    fireEvent.click(screen.getByText("旧名称"));
    await screen.findByRole("button", { name: /编辑名称/ });

    fireEvent.click(screen.getByRole("button", { name: /编辑名称/ }));
    const input = await screen.findByLabelText("收藏名称 / 备注");
    fireEvent.change(input, { target: { value: "新名称" } });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(/保存失败/);
    // Modal 仍打开、输入框仍在，未假成功关闭
    expect(screen.getByLabelText("收藏名称 / 备注")).toBeInTheDocument();
  });

  it("⑥ favorite.one 失败：详情弹窗展示错误与重试，不拿列表快照拼假详情", async () => {
    h.route = (id) => {
      if (id === "favorite.list") {
        return { favorites: [{ id: "f1", title: "收藏一", kind: "link" }] };
      }
      if (id === "favorite.one") {
        throw new Error("网络中断");
      }
      return {};
    };

    renderFavorites("all");
    await screen.findByText("收藏一");
    fireEvent.click(screen.getByText("收藏一"));

    expect(await screen.findByText(/网络中断/)).toBeInTheDocument();
    expect(screen.queryByText("服务端正文快照")).not.toBeInTheDocument();
  });

  it("⑤ 演示态：渲染原 fixture 且不调用任何 action", () => {
    __setDemoModeForTest(true);
    renderFavorites("all");

    // 演示 fixture 首条标题（标题与来源同名，可能多处命中）
    expect(screen.getAllByText("e路畅通").length).toBeGreaterThan(0);
    expect(h.calls.length).toBe(0);
  });
});
