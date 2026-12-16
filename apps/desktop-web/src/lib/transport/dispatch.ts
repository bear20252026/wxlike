/** 装上核心会话后的默认 transport：按域路由到 CoreHandle，含 signal 取消竞态（B3 拆出，issue #527）。 */
import {
  ApiError,
  blockedError,
  fetchTransport,
  isCoreOnlyPath,
  type Json,
  type Transport,
} from "../http";
import { newRequest, type ActionId } from "../../shell/core-contract";
import { session } from "./state";
import { staleError, toApiError } from "./errors";
import { CORE_ROUTES, matchRoute } from "./routing";

/**
 * 装上后的默认出口。未迁移的域原样转给遗留 `fetchTransport`（它们的阻塞状态由
 * `app.tsx` 的组合根横幅表达，迁移由各自 provider 卡负责），已迁移域只有核心一条路。
 */
export function coreRoutingTransport(): Transport {
  return async (method, path, opts = {}) => {
    if (!isCoreOnlyPath(path)) return fetchTransport(method, path, opts);

    const core = session.core;
    if (!core) {
      throw blockedError(path, "组合根尚未装上 Rust 核心会话");
    }
    const hit = matchRoute(CORE_ROUTES, method, path);
    if (!hit) {
      throw blockedError(
        path,
        `${method} ${path} 在核心桥里没有对应 action（该能力没有 provider，不允许回落到遗留 HTTP）`,
      );
    }
    const { route, match } = hit;
    const body = (opts.body ?? {}) as Json;
    // 遗留 HTTP 路由表的 action 字段是 string；进入核心边界时收窄为契约 ActionId。
    const request = newRequest(route.action as ActionId, route.toParams(match, body), opts.idempotencyKey);
    const generation = session.generation;
    session.pending.add(request.request_id);

    if (opts.signal?.aborted) {
      session.pending.delete(request.request_id);
      throw new ApiError(0, "已取消", path, "cancelled");
    }

    try {
      // 调用方给了 signal 就一定要尊重：桥/IPC 这层没有撤销语义（ActionRequest 不带
      // signal），所以取消表现成"结果被丢弃"，而不是"服务端那笔没发生"。绝不把取消
      // 折成一次成功，也不把半截数据交回去。
      const dispatch = core.dispatch<unknown>(request);
      const response = opts.signal ? await raceAbort(dispatch, opts.signal, path) : await dispatch;
      if (generation !== session.generation) throw staleError(path, generation);
      if (!response.ok) throw toApiError(response.error, path);
      return route.project ? route.project(response.data) : response.data;
    } catch (err) {
      if (err instanceof ApiError) throw err;
      throw new ApiError(0, `核心不可达: ${err instanceof Error ? err.message : String(err)}`, path, "network");
    } finally {
      session.pending.delete(request.request_id);
    }
  };
}

/** signal 触发时让调用方的 Promise 先失败；核心那条 dispatch 继续跑完但不落地。 */
function raceAbort<T>(promise: Promise<T>, signal: AbortSignal, path: string): Promise<T> {
  if (signal.aborted) return Promise.reject(new ApiError(0, "已取消", path, "cancelled"));
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(new ApiError(0, "已取消（核心结果稍后到达，按旧请求丢弃）", path, "cancelled"));
    signal.addEventListener("abort", onAbort, { once: true });
    promise
      .then((value) => {
        signal.removeEventListener("abort", onAbort);
        resolve(value);
      })
      .catch((err) => {
        signal.removeEventListener("abort", onAbort);
        reject(err instanceof Error ? err : new Error(String(err)));
      });
  });
}
