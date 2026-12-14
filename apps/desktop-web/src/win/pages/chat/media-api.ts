/**
 * 聊天附件最小闭环（仅经 win/service barrel 的 typed CoreClient）。
 *
 * 桥真实形状（ui/src-tauri/src/core_bridge/media.inc，开工前已 Read 核实）：
 * - media.upload.begin  参数 {name, mime?, size, purpose?}            → {upload_id, chunk_size, ...}
 * - media.upload.part   参数 {upload_id, offset, data_base64, length?} → {received, offset, size, ...}
 * - media.upload.complete 参数 {upload_id}                            → {object_id, media_id(别名), size, mime, ...}
 * - media.blob.get      参数 {media_id, offset?, length?}            → {media_id, mime, size, base64, eof}
 *
 * 本文件只做“单文件 / 图片+文件”的可跑通闭环：浏览器 File → ArrayBuffer →
 * 512KiB 分片 base64 → begin/part/complete → 拿 media_id 后由 composer 调
 * message.send 带附件。上传失败时调用方不得把消息落 PENDING（先上传成功再 send）。
 *
 * 未实现（见报告）：断点续传、秒传 digest、>8MiB blob 分页下载、语音/视频分片。
 */
import { getWinBridgeApi, ServiceError } from "../../service";

export interface UploadedMedia {
  media_id: string;
  mime: string;
  size: number;
  name: string;
}

export interface UploadProgress {
  loaded: number;
  total: number;
}

const CHUNK_SIZE = 512 * 1024;

function bytesToBase64(bytes: Uint8Array): string {
  // 分块拼接，避免 String.fromCharCode(...大数组) 触发参数上限。
  let binary = "";
  const block = 0x8000;
  for (let i = 0; i < bytes.length; i += block) {
    binary += String.fromCharCode(...bytes.subarray(i, i + block));
  }
  return btoa(binary);
}

/** 上传单个 File，返回可用于 message.send 的 media_id。失败抛 ServiceError/Error。 */
export async function uploadAttachment(
  file: File,
  onProgress?: (progress: UploadProgress) => void,
): Promise<UploadedMedia> {
  const client = getWinBridgeApi();

  const begin = await client.callAction<{ upload_id?: string; chunk_size?: number }>(
    "media.upload.begin",
    {
      name: file.name,
      mime: file.type || "application/octet-stream",
      size: file.size,
      purpose: "attachment",
    },
  );
  const uploadId = begin.upload_id;
  if (!uploadId) {
    throw new Error("上传初始化失败：桥未返回 upload_id");
  }

  const chunkSize = begin.chunk_size && begin.chunk_size > 0 ? begin.chunk_size : CHUNK_SIZE;
  const buffer = new Uint8Array(await file.arrayBuffer());

  let offset = 0;
  while (offset < buffer.length) {
    const end = Math.min(offset + chunkSize, buffer.length);
    const part = buffer.subarray(offset, end);
    await client.callAction("media.upload.part", {
      upload_id: uploadId,
      offset,
      data_base64: bytesToBase64(part),
      length: part.length,
    });
    offset = end;
    onProgress?.({ loaded: offset, total: file.size });
  }

  const done = await client.callAction<{ media_id?: string; object_id?: string }>(
    "media.upload.complete",
    { upload_id: uploadId },
  );
  const mediaId = done.media_id || done.object_id;
  if (!mediaId) {
    throw new Error("上传完成但桥未返回 media_id");
  }

  return {
    media_id: mediaId,
    mime: file.type || "application/octet-stream",
    size: file.size,
    name: file.name,
  };
}

export interface MediaBlob {
  url: string;
  mime: string;
  size: number;
}

/** 读取媒体字节并生成可用于 <img>/下载的 ObjectURL（单次 ≤8MiB，桥上限）。 */
export async function fetchMediaBlob(mediaId: string): Promise<MediaBlob> {
  const client = getWinBridgeApi();
  const res = await client.callAction<{ base64?: string; mime?: string; size?: number }>(
    "media.blob.get",
    { media_id: mediaId },
  );
  if (!res.base64) {
    throw new Error("媒体读取失败：桥未返回 base64");
  }
  const binary = atob(res.base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  const mime = res.mime || "application/octet-stream";
  const blob = new Blob([bytes], { type: mime });
  return { url: URL.createObjectURL(blob), mime, size: res.size ?? bytes.length };
}

/** 统一错误文案：ServiceError 取 message，其余取 Error.message。 */
export function describeError(e: unknown): string {
  if (e instanceof ServiceError) return e.message || e.code;
  if (e instanceof Error) return e.message;
  return String(e);
}
