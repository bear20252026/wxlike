import { ACTIONS, domainError, type ActionResponse, type DomainError } from "../../shell/core-contract";

/**
 * media.blob.get 客户端侧分片拼装与按 media_id 缓存。
 *
 * 契约（docs/plan/desktop-bridge-contract.md 第二节）：
 * - 单次返回上限 8 MiB，超出按 offset/length 分片，eof 表示读完；
 * - 未登录 UNAUTHENTICATED；media 不存在 VALIDATION；宿主未挂载 NOT_IMPLEMENTED。
 * 失败必须原样抛出，绝不把失败的分片当成图片字节。
 */

export const MEDIA_BLOB_MAX_CHUNK = 8 * 1024 * 1024;

export interface MediaBlob {
  media_id: string;
  mime: string;
  size: number;
  bytes: Uint8Array;
}

export class MediaBlobError extends Error {
  readonly error: DomainError;
  constructor(error: DomainError) {
    super(error.message);
    this.name = "MediaBlobError";
    this.error = error;
  }
}

type Dispatch = <T>(
  actionId: string,
  params: unknown,
  options?: { idempotencyKey?: string; silent?: boolean },
) => Promise<ActionResponse<T>>;

interface BlobChunkData {
  media_id: string;
  mime: string;
  size: number;
  base64: string;
  eof: boolean;
}

export function base64ToBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

/**
 * 按 offset/length 循环拉取直到 eof，拼接成完整字节。
 * 服务端单包上限 8MiB；客户端主动按该上限请求，服务端也可能回更小的包，
 * 因此推进偏移以实际解码出的字节数为准。
 */
export async function fetchMediaBlob(dispatch: Dispatch, mediaId: string): Promise<MediaBlob> {
  const chunks: Uint8Array[] = [];
  let offset = 0;
  let mime = "";
  let declaredSize = 0;

  // 防御性上限：正常图片远到不了 10000 片；防止服务端异常时死循环。
  for (let guard = 0; guard < 10_000; guard += 1) {
    const response = await dispatch<BlobChunkData>(
      ACTIONS.mediaBlobGet,
      { media_id: mediaId, offset, length: MEDIA_BLOB_MAX_CHUNK },
      { silent: true },
    );
    if (!response.ok) throw new MediaBlobError(response.error);

    const data = response.data;
    if (data.mime) mime = data.mime;
    if (typeof data.size === "number" && data.size > 0) declaredSize = data.size;

    const part = base64ToBytes(data.base64 ?? "");
    if (part.length > 0) {
      chunks.push(part);
      offset += part.length;
    }

    if (data.eof) break;

    if (part.length === 0) {
      // 非 eof 却没有字节：继续请求只会重复空包，按内部错误如实失败。
      throw new MediaBlobError(
        domainError("INTERNAL", "媒体分片返回空字节且未标记 eof，已中止拼接", "ui"),
      );
    }
  }

  const total = chunks.reduce((sum, chunk) => sum + chunk.byteLength, 0);
  const bytes = new Uint8Array(total);
  let position = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, position);
    position += chunk.byteLength;
  }

  return {
    media_id: mediaId,
    mime: mime || "image/*",
    size: declaredSize || total,
    bytes,
  };
}

/**
 * 同一 media_id 全局只拉一次：并发调用复用同一个 Promise；
 * 失败时移除缓存，允许用户重试（NOT_IMPLEMENTED 恢复后也能重新拉）。
 */
const blobCache = new Map<string, Promise<MediaBlob>>();

export function getMediaBlob(dispatch: Dispatch, mediaId: string): Promise<MediaBlob> {
  const existing = blobCache.get(mediaId);
  if (existing) return existing;
  const promise = fetchMediaBlob(dispatch, mediaId).catch((error: unknown) => {
    blobCache.delete(mediaId);
    throw error;
  });
  blobCache.set(mediaId, promise);
  return promise;
}

/** 测试或会话边界清理用；不传 mediaId 清空全部缓存。 */
export function clearMediaBlobCache(mediaId?: string): void {
  if (mediaId === undefined) blobCache.clear();
  else blobCache.delete(mediaId);
}

/** 把媒体读取错误翻译成界面文案；NOT_IMPLEMENTED / 未登录 / 不存在都要显式说明。 */
export function mediaUnavailableReason(error: unknown): string {
  if (error instanceof MediaBlobError) {
    const code = error.error.code;
    const serverMessage = error.error.message;
    switch (code) {
      case "NOT_IMPLEMENTED":
        return "媒体读取接口尚未接入（NOT_IMPLEMENTED），当前宿主无法读取图片字节";
      case "UNAUTHENTICATED":
        return "登录已失效，请重新登录后查看图片";
      case "VALIDATION":
        return "图片不存在或已被服务端删除";
      case "OFFLINE":
        return "网络已断开，图片暂时无法加载";
      case "FORBIDDEN":
        return "没有权限读取该图片";
      default:
        return serverMessage || "图片加载失败";
    }
  }
  return error instanceof Error ? error.message : "图片加载失败";
}
