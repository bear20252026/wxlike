import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import {
  ACTIONS,
  domainError,
  fail,
  type ActionRequest,
  type ActionResponse,
} from "../../shell/core-contract";
import type { FixtureCore } from "../../shell/adapters/fixture/fixture-core";
import { createFixtureCore } from "../../shell/adapters/fixture/fixture-core";
import { createTestPlatform, loginAs, openConversation, renderApp } from "../../test/helpers";

const pngBytes = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 1, 2, 3]);

function imagePlatform() {
  return createTestPlatform({
    overrides: {
      files: {
        open: async () => ({
          ok: true,
          value: [
            {
              name: "shot.png",
              size: pngBytes.byteLength,
              type: "image/png",
              lastModified: 1,
              bytes: async () => pngBytes,
              read: async (offset: number, length: number) => pngBytes.slice(offset, offset + length),
            },
          ],
        }),
        save: async () => ({ ok: true, value: { via: "dialog" as const } }),
      },
    },
  });
}

describe("Composer 选图预览 → 发送", () => {
  it("选图后先进入预览（文件名/大小/取消/发送），确认前不发起上传；取消后状态干净", async () => {
    const { requests } = renderApp({ platform: imagePlatform(), record: true });
    await loginAs();
    await openConversation();
    const user = userEvent.setup();

    await user.click(screen.getByTestId("composer-image"));
    const preview = await screen.findByTestId("image-preview");
    expect(within(preview).getByText("shot.png")).toBeInTheDocument();
    expect(within(preview).getByText(/11 B/)).toBeInTheDocument();
    expect(within(preview).getByTestId("image-preview-cancel")).toBeInTheDocument();
    expect(within(preview).getByTestId("image-preview-send")).toBeInTheDocument();
    expect(requests.some((item) => item.action_id === ACTIONS.mediaUploadBegin)).toBe(false);

    await user.click(screen.getByTestId("image-preview-cancel"));
    await waitFor(() => expect(screen.queryByTestId("image-preview")).not.toBeInTheDocument());
    expect(requests.some((item) => item.action_id === ACTIONS.mediaUploadBegin)).toBe(false);
  });

  it("确认发送后才走 upload 并以 kind:image 消息体发送，成功后预览关闭", async () => {
    const { requests } = renderApp({ platform: imagePlatform(), record: true });
    await loginAs();
    await openConversation();
    const user = userEvent.setup();

    await user.click(screen.getByTestId("composer-image"));
    await screen.findByTestId("image-preview");
    await user.click(screen.getByTestId("image-preview-send"));

    await waitFor(() => expect(requests.some((item) => item.action_id === ACTIONS.mediaUploadBegin)).toBe(true));
    const send = await waitFor(() => {
      const found = requests.filter((item) => item.action_id === ACTIONS.messageSend).at(-1);
      // waitFor 只在回调抛错时重试；空数组的 .at(-1) 为 undefined 会被立即 resolve，
      // 故用断言驱动轮询，直到 messageSend 落账，避免高负载下首帧竞态导致偶发失败。
      expect(found).toBeTruthy();
      return found;
    });
    expect(send).toBeTruthy();
    expect(send!.params).toMatchObject({
      conv_id: "conv-lin",
      body: { kind: "image", name: "shot.png", size: pngBytes.byteLength, mime: "image/png" },
    });
    expect((send!.params as { body: { media_id?: string } }).body.media_id).toBeTruthy();
    await waitFor(() => expect(screen.queryByTestId("image-preview")).not.toBeInTheDocument());
  });

  it("上传 begin 返回 NOT_IMPLEMENTED 时如实提示、不发送消息，预览保留可重试", async () => {
    const fixture = createFixtureCore({ latencyMs: 0 });
    const core = {
      dispatch: async (request: ActionRequest): Promise<ActionResponse<unknown>> => {
        if (request.action_id === ACTIONS.mediaUploadBegin) {
          return fail(domainError("NOT_IMPLEMENTED", "媒体上传尚未接入", "test"));
        }
        return fixture.dispatch(request);
      },
      subscribe: (cursor: Parameters<FixtureCore["subscribe"]>[0], handler: Parameters<FixtureCore["subscribe"]>[1]) =>
        fixture.subscribe(cursor, handler),
      capabilities: () => fixture.capabilities(),
    };
    const { requests } = renderApp({
      fixture: core as unknown as FixtureCore,
      platform: imagePlatform(),
      record: true,
    });
    await loginAs();
    await openConversation();
    const user = userEvent.setup();

    await user.click(screen.getByTestId("composer-image"));
    await screen.findByTestId("image-preview");
    await user.click(screen.getByTestId("image-preview-send"));

    await waitFor(() => expect(screen.getAllByText(/媒体上传尚未接入/).length).toBeGreaterThan(0));
    expect(requests.some((item) => item.action_id === ACTIONS.messageSend)).toBe(false);
    expect(screen.getByTestId("image-preview")).toBeInTheDocument();
  });
});
