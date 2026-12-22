/**
 * 核心会话 transport（#686 旧 HTTP 传输层清理后）。
 *
 * 旧实现：core-only 路径经 routes-* 表映射到 core.dispatch，其余路径回落
 * `lib/http.ts` 的 fetchTransport。#686 已删除 http.ts 与全部 routes-* 表：
 * 通用 HTTP 形状出口不再存在，这里对任何请求都显式 blocked/unsupported（501），
 * 绝不回落旧 fetch；需要核心能力的调用方走 `win/service` 的 typed core client。
 */
import { blockedError } from "./errors";
import { isBlockedPath } from "./routing";
import { session } from "./state";
import type { Transport } from "./types";

/**
 * 显式阻塞出口：保留 Transport 形状仅为内部类型兼容与测试守卫。
 * - 未装核心会话：组合根尚未接入，blocked；
 * - 命中显式阻塞清单：该能力无核心 provider，blocked；
 * - 其余路径：通用 HTTP 路由表已删除，unsupported（同一 blocked 错误体系，501）。
 */
export function coreRoutingTransport(): Transport {
  return async (method: string, path: string) => {
    if (!session.core) {
      throw blockedError(path, "组合根尚未装上 Rust 核心会话");
    }
    if (isBlockedPath(path)) {
      throw blockedError(path, `${method} ${path} 属于显式阻塞面（无流式/动作提供者），不回落旧 HTTP`);
    }
    throw blockedError(
      path,
      `${method} ${path} 已无通用 HTTP 路由（#686 旧传输层已删除）；请改用 win/service 的 typed core client`,
    );
  };
}
