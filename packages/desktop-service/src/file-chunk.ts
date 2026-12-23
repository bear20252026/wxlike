/**
 * 本地文件分块读取（P0 安全修复后的唯一前端入口）。
 *
 * 背景：`platform.file.read_chunk` 旧契约接受任意 `path` 字符串，Rust 侧直接
 * `File::open(path)`，等于 IPC 任意路径读（/etc/passwd、../ 逃逸、符号链接越界）。
 * 修复后改为**句柄令牌**：
 *   1. `platform.file.open {path}` —— Rust 侧规范化 + 允许根（app data/cache/temp）
 *      或用户对话框授权集合校验，通过后返回不透明 `handle`；
 *   2. `platform.file.read_chunk {handle,offset,length}` —— 只认句柄，不再接受 path；
 *   3. `platform.file.close {handle}` —— 释放句柄。
 *
 * 前端**不许**自己拼 `read_chunk(path)`：统一走 {@link readFileChunked}，
 * 它封装 open → 循环 read_chunk → close（close 在 finally，失败也释放）。
 * 安全边界在 Rust 侧；前端封装只是避免每个调用点重复 open/close 与漏 close。
 */
import { ACTIONS } from "../../../apps/desktop-web/src/shell/core-contract";
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";

/** `platform.file.open` 成功回执。 */
export interface WinOpenFileResult {
  /** 不透明句柄（u64），后续 read_chunk/close 必传。 */
  handle: number;
  /** Rust 侧 canonicalize 后的真实路径（仅展示/诊断用，不要再回传给 read_chunk）。 */
  path: string;
  /** 文件大小（字节）。 */
  size: number;
}

/** `platform.file.read_chunk` 成功回执。 */
export interface WinFileChunk {
  /** 本块 base64 编码字节。 */
  base64: string;
  /** 是否读到文件尾。 */
  eof: boolean;
}

export interface ReadFileChunkedOptions {
  /** 单次 read_chunk 的字节数（默认 256KiB，桥侧硬上限 8MiB）。 */
  chunkSize?: number;
  /** 整文件读取安全上限（默认 64MiB），超过即中止，避免超大文件撑爆内存。 */
  maxBytes?: number;
}

/** 打开文件并取得句柄；路径不在允许根/未授权时桥抛 FORBIDDEN（ServiceError）。 */
export async function openFile(client: CoreClient, path: string): Promise<WinOpenFileResult> {
  return client.call<WinOpenFileResult>(ACTIONS.platformFileOpen, { path });
}

/** 按偏移/长度读一块；句柄不存在/过期抛 NOT_FOUND，offset 越界抛 VALIDATION。 */
export async function readFileChunk(
  client: CoreClient,
  handle: number,
  offset: number,
  length: number,
): Promise<WinFileChunk> {
  return client.call<WinFileChunk>(ACTIONS.platformFileReadChunk, { handle, offset, length });
}

/** 关闭句柄；未知句柄桥幂等返回 `{closed:false}`，不抛错。 */
export async function closeFile(
  client: CoreClient,
  handle: number,
): Promise<{ handle: number; closed: boolean }> {
  return client.call<{ handle: number; closed: boolean }>(ACTIONS.platformFileClose, { handle });
}

function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

function concatBytes(chunks: Uint8Array[]): Uint8Array {
  const total = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.length;
  }
  return out;
}

/**
 * 分块读完整个本地文件：open → 循环 read_chunk → close（finally 保证释放）。
 *
 * @param client 已注入的 CoreClient（生产用 `getWinCoreClient()`，测试可注入 fake）。
 * @param path   目标文件路径；必须位于 Rust 允许根内或经系统对话框授权，否则抛错。
 * @returns 完整文件字节（Uint8Array）。
 * @throws 桥侧 ServiceError（FORBIDDEN/NOT_FOUND/VALIDATION/IO_ERROR）或超 maxBytes。
 */
export async function readFileChunked(
  client: CoreClient,
  path: string,
  options: ReadFileChunkedOptions = {},
): Promise<Uint8Array> {
  const chunkSize = options.chunkSize ?? 256 * 1024;
  const maxBytes = options.maxBytes ?? 64 * 1024 * 1024;

  const opened = await openFile(client, path);
  try {
    const parts: Uint8Array[] = [];
    let offset = 0;
    for (;;) {
      const chunk = await readFileChunk(client, opened.handle, offset, chunkSize);
      const bytes = base64ToBytes(chunk.base64);
      if (bytes.length > 0) {
        parts.push(bytes);
        offset += bytes.length;
      }
      if (chunk.eof) {
        break;
      }
      if (offset >= maxBytes) {
        throw new Error(`文件超过读取上限 ${maxBytes} 字节，已中止`);
      }
      // 防御：非 eof 但本块为空时避免死循环（正常桥不会出现）。
      if (bytes.length === 0) {
        break;
      }
    }
    return concatBytes(parts);
  } finally {
    // close 失败不掩盖读取结果/原始错误；句柄有 TTL/LRU 兜底，不会永久泄漏。
    await closeFile(client, opened.handle).catch(() => {
      /* best-effort close */
    });
  }
}
