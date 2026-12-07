import { describe, expect, it, vi } from "vitest";
import {
  ACTIONS,
  domainError,
  fail,
  ok,
  type ActionResponse,
} from "../../shell/core-contract";
import {
  MEDIA_BLOB_MAX_CHUNK,
  MediaBlobError,
  base64ToBytes,
  clearMediaBlobCache,
  fetchMediaBlob,
  getMediaBlob,
} from "./media-blob";

type Dispatch = Parameters<typeof fetchMediaBlob>[0];

function chunkDispatch(
  chunks: { base64: string; eof: boolean }[],
  options: { failCode?: string; failMessage?: string } = {},
) {
  const calls: { offset: number; length: number }[] = [];
  const dispatch = vi.fn(async (action: string, params: unknown): Promise<ActionResponse<unknown>> => {
    if (action !== ACTIONS.mediaBlobGet) return ok({});
    const p = params as { media_id: string; offset: number; length: number };
    calls.push({ offset: p.offset, length: p.length });
    if (options.failCode) {
      return fail(domainError(options.failCode as never, options.failMessage ?? "失败", "test"));
    }
    const chunk = chunks[Math.min(calls.length - 1, chunks.length - 1)];
    return ok({
      media_id: "m1",
      mime: "image/png",
      size: 9,
      base64: chunk.base64,
      eof: chunk.eof,
    });
  });
  return { dispatch: dispatch as unknown as Dispatch, calls };
}

describe("media.blob.get 分片拼装", () => {
  it("按 offset/length 循环拉取直到 eof，偏移按实际字节推进并拼接", async () => {
    const parts = [new Uint8Array([1, 2, 3]), new Uint8Array([4, 5]), new Uint8Array([6, 7, 8, 9])];
    const { dispatch, calls } = chunkDispatch(
      parts.map((bytes, index) => ({
        base64: btoa(String.fromCharCode(...bytes)),
        eof: index === parts.length - 1,
      })),
    );

    const blob = await fetchMediaBlob(dispatch, "m1");

    expect(blob.media_id).toBe("m1");
    expect(blob.mime).toBe("image/png");
    expect(Array.from(blob.bytes)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9]);
    expect(calls).toHaveLength(3);
    expect(calls.map((call) => call.offset)).toEqual([0, 3, 5]);
    expect(calls.every((call) => call.length === MEDIA_BLOB_MAX_CHUNK)).toBe(true);
  });

  it("单包 eof 时只请求一次", async () => {
    const { dispatch, calls } = chunkDispatch([{ base64: btoa("abc"), eof: true }]);
    const blob = await fetchMediaBlob(dispatch, "m1");
    expect(Array.from(blob.bytes)).toEqual([97, 98, 99]);
    expect(calls).toHaveLength(1);
  });

  it("非 eof 且空字节时按内部错误失败，不返回假图片", async () => {
    const { dispatch } = chunkDispatch([{ base64: "", eof: false }]);
    await expect(fetchMediaBlob(dispatch, "m1")).rejects.toBeInstanceOf(MediaBlobError);
  });

  it("NOT_IMPLEMENTED / UNAUTHENTICATED / VALIDATION 原样抛 MediaBlobError", async () => {
    for (const code of ["NOT_IMPLEMENTED", "UNAUTHENTICATED", "VALIDATION"] as const) {
      const { dispatch } = chunkDispatch([], { failCode: code, failMessage: code });
      await expect(fetchMediaBlob(dispatch, "m1")).rejects.toMatchObject({
        name: "MediaBlobError",
        error: { code },
      });
    }
  });

  it("同一 media_id 并发复用缓存 Promise，失败后清除缓存允许重试", async () => {
    clearMediaBlobCache();
    const { dispatch, calls } = chunkDispatch([{ base64: btoa("x"), eof: true }]);

    const [a, b] = await Promise.all([getMediaBlob(dispatch, "m-cache"), getMediaBlob(dispatch, "m-cache")]);
    expect(a).toBe(b);
    expect(calls).toHaveLength(1);

    const failing = chunkDispatch([], { failCode: "NOT_IMPLEMENTED" });
    await expect(getMediaBlob(failing.dispatch, "m-fail")).rejects.toBeInstanceOf(MediaBlobError);
    // 失败后缓存已删除：再次调用会重新发起请求。
    const recovering = chunkDispatch([{ base64: btoa("ok"), eof: true }]);
    const recovered = await getMediaBlob(recovering.dispatch, "m-fail");
    expect(Array.from(recovered.bytes)).toEqual([111, 107]);
    expect(recovering.calls).toHaveLength(1);
  });

  it("不同 media_id 分别拉取", async () => {
    clearMediaBlobCache();
    const { dispatch, calls } = chunkDispatch([{ base64: btoa("x"), eof: true }]);
    await getMediaBlob(dispatch, "m-a");
    await getMediaBlob(dispatch, "m-b");
    expect(calls).toHaveLength(2);
  });

  it("base64ToBytes 正确解码含填充的分片", () => {
    expect(Array.from(base64ToBytes(btoa("hello")))).toEqual([104, 101, 108, 108, 111]);
  });
});
