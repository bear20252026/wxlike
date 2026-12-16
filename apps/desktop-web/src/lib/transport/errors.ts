/** 桥 ErrorCode → 遗留 ApiError 归一化，以及会话切换的旧代次丢弃错误（B3 拆出，issue #527）。 */
import { ApiError, type ApiErrorCode } from "../http";
import type { DomainError } from "../../shell/core-contract";
import { session } from "./state";

/** 桥的 ErrorCode → 遗留 ApiError：一一对应，绝不把失败折成"空但成功"。 */
export function toApiError(error: DomainError, path: string): ApiError {
  const table: Record<DomainError["code"], { status: number; code: ApiErrorCode }> = {
    UNAUTHENTICATED: { status: 401, code: "unauthorized" },
    FORBIDDEN: { status: 403, code: "forbidden" },
    VALIDATION: { status: 400, code: "bad_request" },
    CONFLICT: { status: 409, code: "conflict" },
    RATE_LIMITED: { status: 429, code: "rate_limited" },
    REQUIRES_CONFIRMATION: { status: 409, code: "conflict" },
    DEPENDENCY_UNAVAILABLE: { status: 503, code: "server" },
    // NOT_IMPLEMENTED = 服务端/桥确实没有这条能力：501 且 code=blocked，
    // 业务侧 isUpstreamMissing() 认 501，于是显示"上游未开通"而不是假数据。
    NOT_IMPLEMENTED: { status: 501, code: "blocked" },
    OFFLINE: { status: 0, code: "network" },
    CANCELLED: { status: 0, code: "cancelled" },
    // 本地文件句柄/资源不存在（过期、伪造、文件缺失）→ 404。
    NOT_FOUND: { status: 404, code: "not_found" },
    // 本地文件系统 IO 失败（打开/读/写）→ 500 类，绝不折成 NOT_IMPLEMENTED。
    IO_ERROR: { status: 500, code: "server" },
    INTERNAL: { status: 0, code: "server" },
    // 核心/桥尚未就绪（Rust NOT_READY，非可重试）：按 503 服务暂不可用映射。
    NOT_READY: { status: 503, code: "server" },
    // 桌面本地直连翻译域码（BridgeError::Domain 原样透传）。新翻译流程走 core.call
    // + ServiceError.rawCode，不经过本遗留 HTTP 映射；这里仅为 Record 穷尽性补全，
    // 按语义归到既有 ApiErrorCode，绝不折成空成功。
    TRANSLATION_CONSENT_REQUIRED: { status: 409, code: "conflict" },
    TRANSLATION_RATE_LIMITED: { status: 429, code: "rate_limited" },
    TRANSLATION_INVALID_ARGUMENT: { status: 400, code: "bad_request" },
    TRANSLATION_TIMEOUT: { status: 0, code: "timeout" },
    TRANSLATION_CANCELLED: { status: 0, code: "cancelled" },
    TRANSLATION_NO_NETWORK: { status: 0, code: "network" },
    TRANSLATION_UPSTREAM_RATE_LIMITED: { status: 429, code: "rate_limited" },
    TRANSLATION_UPSTREAM_UNAVAILABLE: { status: 503, code: "server" },
    TRANSLATION_UNAUTHORIZED: { status: 401, code: "unauthorized" },
    TRANSLATION_BAD_RESPONSE: { status: 502, code: "server" },
    TRANSLATION_DISABLED: { status: 501, code: "blocked" },
    TRANSLATION_SERVER_PROXY_UNCONFIGURED: { status: 501, code: "blocked" },
    TRANSLATION_INTERNAL: { status: 500, code: "server" },
  };
  const mapped = table[error.code] ?? { status: 0, code: "server" as ApiErrorCode };
  return new ApiError(mapped.status, error.message || `核心返回 ${error.code}`, path, mapped.code);
}

export function staleError(path: string, generation: number): ApiError {
  return new ApiError(
    0,
    `会话已切换（请求属于第 ${generation} 代，当前第 ${session.generation} 代）：结果按旧用户任务丢弃，不写入新会话`,
    path,
    "cancelled",
  );
}
