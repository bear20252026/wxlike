import { describe, expect, it } from "vitest";
import { ACTIONS, type ActionRequest } from "../../shell/core-contract";
import { createCoreClient } from "./core-client";
import { closeFile, openFile, readFileChunk, readFileChunked } from "@service/file-chunk";
import { createFakeCore, domainError, fail, ok, type FakeCore } from "./test-utils";

const CONTENT = "hello world"; // 11 字节，ASCII 便于 btoa 切片

function makeClient(route?: (req: ActionRequest) => unknown) {
  const fake: FakeCore = createFakeCore(
    route as Parameters<typeof createFakeCore>[0],
  );
  const client = createCoreClient({ core: fake.handle });
  return { fake, client };
}

/** 模拟 Rust 句柄桥：open 发句柄 7，read_chunk 按 offset 切 5 字节，close 幂等。 */
function chunkRoute(req: ActionRequest) {
  const params = (req.params ?? {}) as Record<string, unknown>;
  if (req.action_id === ACTIONS.platformFileOpen) {
    return ok({ handle: 7, path: "/tmp/allowed/x.txt", size: CONTENT.length });
  }
  if (req.action_id === ACTIONS.platformFileReadChunk) {
    const offset = Number(params.offset ?? 0);
    const length = Number(params.length ?? 5);
    const slice = CONTENT.slice(offset, offset + length);
    return ok({ base64: btoa(slice), eof: offset + slice.length >= CONTENT.length });
  }
  if (req.action_id === ACTIONS.platformFileClose) {
    return ok({ handle: 7, closed: true });
  }
  return fail(domainError("INTERNAL", `unexpected action ${req.action_id}`));
}

describe("readFileChunked 句柄令牌迁移", () => {
  it("open → 循环 read_chunk(handle) → close，且 read_chunk 不带 path", async () => {
    const { fake, client } = makeClient(chunkRoute);

    // chunkSize=6：11 字节 → 6 + 5 两次 read_chunk 后 eof。
    const bytes = await readFileChunked(client, "/tmp/allowed/x.txt", { chunkSize: 6 });
    expect(new TextDecoder().decode(bytes)).toBe(CONTENT);

    const actions = fake.calls.map((c) => c.action_id);
    expect(actions).toEqual([
      ACTIONS.platformFileOpen,
      ACTIONS.platformFileReadChunk,
      ACTIONS.platformFileReadChunk,
      ACTIONS.platformFileClose,
    ]);

    const reads = fake.calls.filter((c) => c.action_id === ACTIONS.platformFileReadChunk);
    expect(reads.length).toBeGreaterThan(1);
    for (const read of reads) {
      const params = read.params as Record<string, unknown>;
      expect(params.handle).toBe(7);
      // 旧 path 语义已废除：read_chunk 只认句柄。
      expect("path" in params).toBe(false);
    }
    expect(fake.calls.at(-1)?.action_id).toBe(ACTIONS.platformFileClose);
    expect(fake.calls.at(-1)?.params).toMatchObject({ handle: 7 });
  });

  it("chunkSize 透传给 read_chunk", async () => {
    const { fake, client } = makeClient(chunkRoute);
    await readFileChunked(client, "/tmp/allowed/x.txt", { chunkSize: 3 });
    const firstRead = fake.calls.find((c) => c.action_id === ACTIONS.platformFileReadChunk);
    expect((firstRead?.params as Record<string, unknown>).length).toBe(3);
  });

  it("read_chunk 失败时 finally 仍 close，且错误向上抛", async () => {
    const { fake, client } = makeClient((req) => {
      if (req.action_id === ACTIONS.platformFileOpen) {
        return ok({ handle: 9, path: "/tmp/x", size: 1 });
      }
      if (req.action_id === ACTIONS.platformFileReadChunk) {
        return fail(domainError("NOT_FOUND", "句柄已过期"));
      }
      if (req.action_id === ACTIONS.platformFileClose) {
        return ok({ handle: 9, closed: true });
      }
      return fail(domainError("INTERNAL", "unexpected"));
    });

    await expect(readFileChunked(client, "/tmp/x")).rejects.toMatchObject({
      code: "NOT_FOUND",
    });

    const actions = fake.calls.map((c) => c.action_id);
    expect(actions).toContain(ACTIONS.platformFileClose);
    expect(actions.indexOf(ACTIONS.platformFileClose)).toBeGreaterThan(
      actions.indexOf(ACTIONS.platformFileReadChunk),
    );
  });

  it("open 被拒（FORBIDDEN）时不发 close", async () => {
    const { fake, client } = makeClient(() =>
      fail(domainError("FORBIDDEN", "路径不在允许根内")),
    );

    await expect(readFileChunked(client, "/etc/passwd")).rejects.toMatchObject({
      code: "FORBIDDEN",
    });
    expect(fake.calls.map((c) => c.action_id)).toEqual([ACTIONS.platformFileOpen]);
  });

  it("openFile/readFileChunk/closeFile 三个原语按句柄串联", async () => {
    const { fake, client } = makeClient(chunkRoute);
    const opened = await openFile(client, "/tmp/allowed/x.txt");
    expect(opened.handle).toBe(7);

    const chunk = await readFileChunk(client, opened.handle, 0, 5);
    expect(chunk.eof).toBe(false);
    expect(atob(chunk.base64)).toBe("hello");

    const closed = await closeFile(client, opened.handle);
    expect(closed.closed).toBe(true);
    expect(fake.calls.map((c) => c.action_id)).toEqual([
      ACTIONS.platformFileOpen,
      ACTIONS.platformFileReadChunk,
      ACTIONS.platformFileClose,
    ]);
  });
});
