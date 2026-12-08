/**
 * 登录/会话域页面内的小工具（仅本目录使用）。
 * 页面只允许从 `../../service` barrel 取服务；这里只做错误归一与展示文案，
 * 不直接 invoke、不自建 store。
 */
import { ServiceError } from "../../service";

/** 把任意 catch 到的异常归一为 ServiceError；已是 ServiceError 则原样返回。 */
export function toServiceError(error: unknown, actionId: string): ServiceError {
  if (error instanceof ServiceError) return error;
  return new ServiceError({
    code: "UNKNOWN",
    message: error instanceof Error ? error.message : String(error),
    actionId,
    requestId: "local",
  });
}

/** 扫码轮询/登录等动作的失败文案：优先服务端 message，兜底通用提示。 */
export function errorText(error: ServiceError | null | undefined, fallback: string): string {
  if (!error) return fallback;
  return error.message || fallback;
}

/** 可重试类错误（TIMEOUT/OFFLINE/RATE_LIMITED/INTERNAL 视标记）展示"重试"。 */
export function isRetryable(error: ServiceError | null | undefined): boolean {
  if (!error) return false;
  return error.retryable || error.code === "TIMEOUT" || error.code === "OFFLINE" || error.code === "RATE_LIMITED";
}
