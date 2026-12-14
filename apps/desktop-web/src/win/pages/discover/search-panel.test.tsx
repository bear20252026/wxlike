/**
 * 发现搜索面板组件测试（R42-A4）：
 * - 输入防抖后才调 search.query，参数含 query/category；
 * - 结果按 联系人/群聊/聊天记录 分组渲染，tab 切换透传 category；
 * - 空态 / 错误态 + 重试；
 * - 竞态：后发先至的旧响应不得覆盖新结果（seq 守卫）。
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

import { DiscoverSearchPanel } from "./search-panel";

beforeEach(() => {
  h.calls.length = 0;
  h.route = null;
  __setDemoModeForTest(null);
});

afterEach(() => {
  __setDemoModeForTest(null);
  vi.restoreAllMocks();
});

function typeQuery(value: string) {
  const input = screen.getByLabelText("搜索") as HTMLInputElement;
  fireEvent.change(input, { target: { value } });
}

describe("发现搜索 search.query", () => {
  it("初始空闲态不发请求；防抖后按 all 调桥并分组渲染", async () => {
    h.route = (id) =>
      id === "search.query"
        ? {
            category: "all",
            hits: [
              { id: "c1", kind: "contact", title: "张三", subtitle: "朋友" },
              { id: "g1", kind: "group", title: "技术群", subtitle: "12 人" },
              { id: "m1", kind: "content", title: "你好呀", snippet: "消息摘要", conv_id: "conv-1" },
            ],
          }
        : {};

    render(<DiscoverSearchPanel />);

    expect(screen.getByText(/输入关键词/)).toBeInTheDocument();
    expect(h.calls.some((c) => c.id === "search.query")).toBe(false);

    typeQuery("张");

    await waitFor(() => expect(h.calls.some((c) => c.id === "search.query")).toBe(true));
    const call = h.calls.find((c) => c.id === "search.query");
    expect(call?.params).toEqual({ query: "张", category: "all" });

    expect(await screen.findByText("张三")).toBeInTheDocument();
    expect(screen.getByText("技术群")).toBeInTheDocument();
    expect(screen.getByText("你好呀")).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "联系人" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "群聊" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "聊天记录" })).toBeInTheDocument();
    // 消息结果可点击跳转会话
    expect(screen.getByTestId("search-result-message")).toBeInTheDocument();
  });

  it("切换 tab 透传 category（联系人/群聊/聊天记录）", async () => {
    h.route = (id) => (id === "search.query" ? { hits: [] } : {});
    render(<DiscoverSearchPanel />);

    typeQuery("x");
    await waitFor(() => expect(h.calls[0]?.params.category).toBe("all"));

    fireEvent.click(screen.getByRole("tab", { name: "联系人" }));
    await waitFor(() => expect(h.calls.at(-1)?.params.category).toBe("contacts"));

    fireEvent.click(screen.getByRole("tab", { name: "群聊" }));
    await waitFor(() => expect(h.calls.at(-1)?.params.category).toBe("groups"));

    fireEvent.click(screen.getByRole("tab", { name: "聊天记录" }));
    await waitFor(() => expect(h.calls.at(-1)?.params.category).toBe("content"));
  });

  it("成功但无结果显示空态", async () => {
    h.route = (id) => (id === "search.query" ? { hits: [] } : {});
    render(<DiscoverSearchPanel />);
    typeQuery("不存在的词");
    expect(await screen.findByText("未找到相关结果")).toBeInTheDocument();
  });

  it("失败显示错误态并可重试", async () => {
    let fail = true;
    h.route = (id) => {
      if (id !== "search.query") return {};
      if (fail) {
        throw new Error("搜索服务暂不可用");
      }
      return { hits: [{ id: "c1", kind: "contact", title: "恢复结果" }] };
    };
    render(<DiscoverSearchPanel />);
    typeQuery("err");

    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.getByText("搜索服务暂不可用")).toBeInTheDocument();

    fail = false;
    fireEvent.click(screen.getByRole("button", { name: "重试" }));
    expect(await screen.findByText("恢复结果")).toBeInTheDocument();
  });

  it("竞态：旧查询后返回不得覆盖新查询结果", async () => {
    const pending = new Map<string, { resolve: (v: unknown) => void }>();
    h.route = (id, params) => {
      if (id !== "search.query") return {};
      const q = String(params.query);
      return new Promise((resolve) => {
        pending.set(q, { resolve });
      });
    };

    render(<DiscoverSearchPanel />);

    typeQuery("q1");
    await waitFor(() => expect(h.calls.some((c) => c.params.query === "q1")).toBe(true));

    typeQuery("q2");
    await waitFor(() => expect(h.calls.some((c) => c.params.query === "q2")).toBe(true));

    // 新查询先返回
    pending.get("q2")!.resolve({ hits: [{ id: "c2", kind: "contact", title: "Q2 新结果" }] });
    expect(await screen.findByText("Q2 新结果")).toBeInTheDocument();

    // 旧查询后返回：必须被 seq 守卫丢弃
    pending.get("q1")!.resolve({ hits: [{ id: "c1", kind: "contact", title: "Q1 过期结果" }] });
    await new Promise((r) => setTimeout(r, 60));

    expect(screen.queryByText("Q1 过期结果")).toBeNull();
    expect(screen.getByText("Q2 新结果")).toBeInTheDocument();
  });
});
