import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppProvider } from "../../shell/store";
import { createFixtureCore } from "../../shell/adapters/fixture/fixture-core";
import {
  ACTIONS,
  domainError,
  fail,
  ok,
  type ActionRequest,
  type ActionResponse,
  type CoreHandle,
} from "../../shell/core-contract";
import { createTestPlatform } from "../../test/helpers";
import { MediaImage } from "./media-image";
import { clearMediaBlobCache } from "./media-blob";

function stubCore(
  handlers: Record<string, (params: Record<string, unknown>) => Promise<ActionResponse<unknown>>>,
): { core: CoreHandle; blobCalls: number } {
  const fixture = createFixtureCore({ latencyMs: 0 });
  let blobCalls = 0;
  const core: CoreHandle = {
    dispatch: <T,>(request: ActionRequest): Promise<ActionResponse<T>> => {
      if (request.action_id === ACTIONS.mediaBlobGet) blobCalls += 1;
      const handler = handlers[request.action_id];
      if (handler) return handler(request.params as Record<string, unknown>) as Promise<ActionResponse<T>>;
      return fixture.dispatch<T>(request);
    },
    subscribe: (cursor, handler) => fixture.subscribe(cursor, handler),
    capabilities: () => fixture.capabilities(),
  };
  return { core, get blobCalls() { return blobCalls; } };
}

function renderImage(core: CoreHandle, mediaId = "m1", testId = "msg-image-m1") {
  const platform = createTestPlatform();
  return render(
    <AppProvider core={core} platform={platform} fixture={null} source="fixture">
      <MediaImage mediaId={mediaId} name="shot.png" size={12} testId={testId} />
    </AppProvider>,
  );
}

describe("MediaImage 图片消息渲染", () => {
  let createObjectURL: ReturnType<typeof vi.fn>;
  let revokeObjectURL: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    clearMediaBlobCache();
    createObjectURL = vi.fn(() => "blob:mock-url");
    revokeObjectURL = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { value: createObjectURL, writable: true, configurable: true });
    Object.defineProperty(URL, "revokeObjectURL", { value: revokeObjectURL, writable: true, configurable: true });
  });

  afterEach(() => {
    clearMediaBlobCache();
  });

  it("拉取成功后显示缩略图，点击打开大图，关闭后回到缩略图", async () => {
    const { core } = stubCore({
      [ACTIONS.mediaBlobGet]: async () =>
        ok({ media_id: "m1", mime: "image/png", size: 3, base64: btoa("abc"), eof: true }),
    });
    renderImage(core);

    const thumb = await screen.findByTestId("msg-image-m1");
    expect(thumb).toBeInTheDocument();
    expect(createObjectURL).toHaveBeenCalledTimes(1);
    expect(screen.getByAltText("shot.png")).toHaveAttribute("src", "blob:mock-url");

    const user = userEvent.setup();
    await user.click(thumb);
    expect(await screen.findByTestId("image-lightbox")).toBeInTheDocument();
    await user.click(screen.getByTestId("image-lightbox-close"));
    await waitFor(() => expect(screen.queryByTestId("image-lightbox")).not.toBeInTheDocument());
  });

  it("NOT_IMPLEMENTED 显式显示“图片不可用”与原因，不伪装成功", async () => {
    const { core } = stubCore({
      [ACTIONS.mediaBlobGet]: async () =>
        fail(domainError("NOT_IMPLEMENTED", "宿主未挂载 media.blob.get", "test")),
    });
    renderImage(core);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("图片不可用");
    expect(alert).toHaveTextContent(/NOT_IMPLEMENTED/);
    expect(screen.queryByTestId("msg-image-m1")).not.toBeInTheDocument();
  });

  it.each([
    ["UNAUTHENTICATED", /登录已失效/],
    ["VALIDATION", /不存在或已被服务端删除/],
    ["OFFLINE", /网络已断开/],
  ])("错误码 %s 翻译成可读失败文案", async (code, matcher) => {
    const { core } = stubCore({
      [ACTIONS.mediaBlobGet]: async () => fail(domainError(code as never, code, "test")),
    });
    renderImage(core, `m-${code}`, `msg-image-${code}`);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("图片不可用");
    expect(alert).toHaveTextContent(matcher);
  });

  it("同一 media_id 的多个实例只拉取一次（按 media_id 缓存）", async () => {
    const stub = stubCore({
      [ACTIONS.mediaBlobGet]: async () =>
        ok({ media_id: "m1", mime: "image/png", size: 3, base64: btoa("abc"), eof: true }),
    });
    const platform = createTestPlatform();
    render(
      <AppProvider core={stub.core} platform={platform} fixture={null} source="fixture">
        <MediaImage mediaId="m1" testId="msg-image-a" />
        <MediaImage mediaId="m1" testId="msg-image-b" />
      </AppProvider>,
    );

    await screen.findByTestId("msg-image-a");
    await screen.findByTestId("msg-image-b");
    await waitFor(() => expect(stub.blobCalls).toBe(1));
  });

  it("卸载时 revokeObjectURL，避免泄漏", async () => {
    const { core } = stubCore({
      [ACTIONS.mediaBlobGet]: async () =>
        ok({ media_id: "m1", mime: "image/png", size: 3, base64: btoa("abc"), eof: true }),
    });
    const view = renderImage(core);
    await screen.findByTestId("msg-image-m1");
    view.unmount();
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:mock-url");
  });
});
