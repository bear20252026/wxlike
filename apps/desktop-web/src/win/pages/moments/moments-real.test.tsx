/**
 * 朋友圈真实链路组件测试（R42-A4）：
 * - 图片动态：选图 → media.upload.begin/part/complete 参数截获 → moment.publish 带 media_ids；
 *   上传失败不发 moment.publish 且有明确错误；
 * - cursor 分页：首屏 moment.feed 无 since，滚动加载带 since=next_cursor，末页「没有更多了」；
 * - 通知中心：notification.list 渲染 + 全部已读 notification.read(up_to_seq)；
 *   NOT_IMPLEMENTED 时显示未接入占位且不造假通知；
 * - 空态/错误态。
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
    // moments-api 统一经 getWinBridgeApi().callAction；测试接到同一个 fake client。
    getWinBridgeApi: () => actual.createWinBridgeApi(fakeClient as never),
  };
});

import { createAppService, DesktopAppServiceProvider, getWinCoreClient, ServiceError } from "../../service";
import { MomentsReal } from "./moments-real";

const svc = createAppService({ client: getWinCoreClient() });

function renderMoments() {
  return render(
    <DesktopAppServiceProvider service={svc}>
      <MomentsReal />
    </DesktopAppServiceProvider>,
  );
}

function feedPage(overrides: Record<string, unknown> = {}) {
  return {
    moments: [
      { moment_id: "m1", author_name: "张三", text: "第一条", created_at: Date.now(), media_ids: [] },
      { moment_id: "m2", author_name: "李四", text: "第二条", created_at: Date.now(), media_ids: [] },
    ],
    next_cursor: 100,
    has_more: true,
    ...overrides,
  };
}

beforeEach(() => {
  h.calls.length = 0;
  h.route = null;
  __setDemoModeForTest(null);
  // jsdom 未实现 Blob.arrayBuffer，测试里注入固定字节，驱动真实分片上传循环。
  Object.defineProperty(Blob.prototype, "arrayBuffer", {
    value: vi.fn(async () => new Uint8Array([1, 2, 3]).buffer),
    configurable: true,
    writable: true,
  });
});

afterEach(() => {
  __setDemoModeForTest(null);
  vi.restoreAllMocks();
  Reflect.deleteProperty(Blob.prototype, "arrayBuffer");
});

describe("朋友圈时间线 cursor 分页", () => {
  it("首屏不带 since；滚动加载带 since=100 并追加；末页显示没有更多了", async () => {
    let feedCalls = 0;
    h.route = (id) => {
      if (id === "moment.feed") {
        feedCalls += 1;
        if (feedCalls === 1) return feedPage();
        return {
          moments: [{ moment_id: "m3", author_name: "王五", text: "第三条", created_at: Date.now() }],
          next_cursor: null,
          has_more: false,
        };
      }
      return {};
    };

    renderMoments();

    expect(await screen.findByText("第一条")).toBeInTheDocument();
    expect(h.calls.find((c) => c.id === "moment.feed")?.params).toEqual({ limit: 20 });

    const scroll = document.querySelector(".moments__scroll") as HTMLElement;
    fireEvent.scroll(scroll);

    await waitFor(() => expect(h.calls.filter((c) => c.id === "moment.feed")).toHaveLength(2));
    const secondFeed = h.calls.filter((c) => c.id === "moment.feed")[1];
    expect(secondFeed.params.since).toBe(100);
    expect(await screen.findByText("第三条")).toBeInTheDocument();
    expect(await screen.findByText("没有更多了")).toBeInTheDocument();
  });

  it("has_more=false 时不触发更多加载，且不出现永远 loading", async () => {
    h.route = (id) => (id === "moment.feed" ? feedPage({ moments: [], has_more: false, next_cursor: null }) : {});
    renderMoments();
    expect(await screen.findByText("暂无动态")).toBeInTheDocument();
    const scroll = document.querySelector(".moments__scroll") as HTMLElement;
    fireEvent.scroll(scroll);
    await new Promise((r) => setTimeout(r, 50));
    expect(h.calls.filter((c) => c.id === "moment.feed")).toHaveLength(1);
    expect(screen.queryByText("正在加载更多…")).not.toBeInTheDocument();
  });

  it("首屏失败展示错误态与重试", async () => {
    h.route = (id) => {
      if (id === "moment.feed") throw new ServiceError({ code: "OFFLINE", message: "网络已断开", actionId: "moment.feed", requestId: "t" });
      return {};
    };
    renderMoments();
    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.getByText("网络已断开")).toBeInTheDocument();
  });
});

describe("朋友圈图片动态发布", () => {
  it("选图后走 media.upload 三步并以 media_ids 调 moment.publish；成功后重拉 feed", async () => {
    const feedCalls: Array<Record<string, unknown>> = [];
    h.route = (id, params) => {
      if (id === "moment.feed") {
        feedCalls.push(params);
        return feedPage({ has_more: false, next_cursor: null });
      }
      if (id === "media.upload.begin") return { upload_id: "up1", chunk_size: 512 * 1024 };
      if (id === "media.upload.part") return { received: Number(params.offset) + Number(params.length) };
      if (id === "media.upload.complete") return { media_id: "media-1", object_id: "media-1" };
      if (id === "moment.publish") return { moment_id: "mom-new" };
      return {};
    };

    renderMoments();
    await screen.findByText("第一条");

    fireEvent.click(screen.getByRole("button", { name: "发布动态" }));
    fireEvent.click(screen.getByRole("button", { name: /选图/ }));

    const input = document.querySelector('[data-testid="moment-image-input"]') as HTMLInputElement;
    const file = new File([new Uint8Array([1, 2, 3])], "a.jpg", { type: "image/jpeg" });
    fireEvent.change(input, { target: { files: [file] } });

    expect(await screen.findByAltText("a.jpg")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "发布" }));

    await waitFor(() => expect(h.calls.some((c) => c.id === "moment.publish")).toBe(true));

    const begin = h.calls.find((c) => c.id === "media.upload.begin");
    expect(begin?.params).toMatchObject({ name: "a.jpg", mime: "image/jpeg", size: 3, purpose: "attachment" });
    const part = h.calls.find((c) => c.id === "media.upload.part");
    expect(part?.params).toMatchObject({ upload_id: "up1", offset: 0, length: 3 });
    expect(typeof part?.params.data_base64).toBe("string");
    const complete = h.calls.find((c) => c.id === "media.upload.complete");
    expect(complete?.params).toEqual({ upload_id: "up1" });
    const publish = h.calls.find((c) => c.id === "moment.publish");
    expect(publish?.params).toEqual({ text: "", media_ids: ["media-1"], visibility: "public" });
    // 发布成功后重新拉首屏（真实 refetch，不乐观插帖）
    expect(feedCalls.length).toBeGreaterThanOrEqual(2);
  });

  it("上传失败时不调用 moment.publish，并展示明确错误", async () => {
    h.route = (id) => {
      if (id === "moment.feed") return feedPage({ has_more: false, next_cursor: null });
      if (id === "media.upload.begin")
        throw new ServiceError({ code: "OFFLINE", message: "上传通道不可用", actionId: "media.upload.begin", requestId: "t" });
      return {};
    };

    renderMoments();
    await screen.findByText("第一条");

    fireEvent.click(screen.getByRole("button", { name: "发布动态" }));
    fireEvent.click(screen.getByRole("button", { name: /选图/ }));
    const input = document.querySelector('[data-testid="moment-image-input"]') as HTMLInputElement;
    fireEvent.change(input, { target: { files: [new File([new Uint8Array([1])], "b.png", { type: "image/png" })] } });
    await screen.findByAltText("b.png");

    fireEvent.click(screen.getByRole("button", { name: "发布" }));

    expect(await screen.findByTestId("inline-error")).toBeInTheDocument();
    expect(screen.getByText("上传通道不可用")).toBeInTheDocument();
    expect(h.calls.some((c) => c.id === "moment.publish")).toBe(false);
  });
});

describe("朋友圈通知中心", () => {
  it("notification.list 渲染通知；全部已读带 up_to_seq；铃铛角标同步未读数", async () => {
    h.route = (id) => {
      if (id === "moment.feed") return feedPage({ has_more: false, next_cursor: null });
      if (id === "notification.list")
        return {
          items: [
            { id: "n1", seq: 12, kind: "like", actor_id: "u1", text: "张三赞了你的动态", read_at: null, created_at: Date.now() },
          ],
          unread_count: 1,
          has_more: false,
          next_cursor: null,
        };
      if (id === "notification.read") return { updated: 1, unread_count: 0 };
      return {};
    };

    renderMoments();
    await screen.findByText("第一条");

    fireEvent.click(screen.getByRole("button", { name: "通知" }));
    expect(await screen.findByText("张三赞了你的动态")).toBeInTheDocument();
    expect(await screen.findByTestId("moments-unread-badge")).toHaveTextContent("1");

    fireEvent.click(screen.getByRole("button", { name: "全部已读" }));
    await waitFor(() => expect(h.calls.some((c) => c.id === "notification.read")).toBe(true));
    const readCall = h.calls.find((c) => c.id === "notification.read");
    expect(readCall?.params).toEqual({ up_to_seq: 12 });
  });

  it("notification.list 返回 NOT_IMPLEMENTED 时显示未接入占位且不造假通知", async () => {
    h.route = (id) => {
      if (id === "moment.feed") return feedPage({ has_more: false, next_cursor: null });
      if (id === "notification.list")
        throw new ServiceError({ code: "NOT_IMPLEMENTED", message: "notification 动作未登记", actionId: "notification.list", requestId: "t" });
      return {};
    };

    renderMoments();
    await screen.findByText("第一条");

    fireEvent.click(screen.getByRole("button", { name: "通知" }));
    expect(await screen.findByText("当前版本未实现")).toBeInTheDocument();
    expect(screen.queryAllByTestId("moment-notification")).toHaveLength(0);
  });
});
