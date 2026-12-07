// 管理台唯一 HTTP 出口。所有页面只允许经此模块调用 crates/admin 暴露的真实路由。
// 后端错误信封：HTTP 非 2xx 时 body 为 { "error": "可读中文消息" }（见 crates/admin/src/error.rs）。
// 网络层失败（adminx 未起 / 代理未通）统一转成 status=0 的 ApiError，页面如实展示，不伪造数据。

import {
  clearSessionTokens,
  getToken,
  refreshAccessToken,
  redirectToLogin,
  setToken,
  TOKEN_KEY,
} from "../auth/tokens";

// 兼容既有引用：TOKEN_KEY / getToken / setToken 统一从 auth/tokens 出。
export { TOKEN_KEY, getToken, setToken };

export class ApiError extends Error {
  status: number;
  code?: string;
  constructor(status: number, message: string, code?: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
  }
}

export interface RequestOptions {
  body?: unknown;
  signal?: AbortSignal;
  /** 下载类请求：不解析 JSON，返回原始 Response。 */
  raw?: boolean;
  /** 内部：401 续期后已重试一次，避免无限循环。 */
  _retried?: boolean;
}

/** 这些端点自身的 401 不触发自动续期（登录/续期/登出/自省）。 */
function isAuthEndpoint(path: string): boolean {
  return (
    path === "/api/login" ||
    path === "/api/logout" ||
    path === "/api/admin/auth/refresh" ||
    path === "/api/admin/auth/revoke" ||
    path === "/api/admin/registration"
  );
}

async function request<T>(method: string, path: string, opts: RequestOptions = {}): Promise<T> {
  const headers: Record<string, string> = {};
  const token = getToken();
  if (token) headers["Authorization"] = `Bearer ${token}`;
  if (opts.body !== undefined) headers["Content-Type"] = "application/json";

  let res: Response;
  try {
    res = await fetch(path, {
      method,
      headers,
      body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined,
      signal: opts.signal,
    });
  } catch (cause) {
    throw new ApiError(
      0,
      `网络错误或 adminx 不可达（确认 Vite 代理 /api → http://127.0.0.1:8090，且 wxlike-admin 已启动）：${
        cause instanceof Error ? cause.message : String(cause)
      }`,
    );
  }

  // access 过期：非认证端点且有 refresh 时，单飞续期一次并重试原请求；
  // 续期失败（401 无效/重放/audience 不符，或 503 平台不可用）清会话回登录页，绝不循环重试。
  if (res.status === 401 && !opts._retried && !isAuthEndpoint(path) && getToken()) {
    const newToken = await refreshAccessToken();
    if (newToken) {
      return request<T>(method, path, { ...opts, _retried: true });
    }
    clearSessionTokens();
    redirectToLogin();
    throw new ApiError(401, "登录已过期，请重新登录");
  }

  if (res.status === 204) return undefined as T;

  const text = await res.text();
  let data: unknown = null;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = text;
    }
  }

  if (!res.ok) {
    const record = data && typeof data === "object" ? (data as Record<string, unknown>) : null;
    const message =
      record && typeof record.error === "string"
        ? (record.error as string)
        : `HTTP ${res.status}`;
    const code = record && typeof record.code === "string" ? (record.code as string) : undefined;
    throw new ApiError(res.status, message, code);
  }

  if (opts.raw) return res as unknown as T;
  return data as T;
}

export const api = {
  get: <T>(path: string, signal?: AbortSignal) => request<T>("GET", path, { signal }),
  post: <T>(path: string, body?: unknown) => request<T>("POST", path, { body }),
  put: <T>(path: string, body?: unknown) => request<T>("PUT", path, { body }),
};

/** 带会话令牌下载 CSV（<a href> 无法带 Authorization 头，故走 fetch→blob）。 */
export async function downloadWithAuth(path: string, filename: string): Promise<void> {
  const res = await fetch(path, {
    headers: { Authorization: `Bearer ${getToken() ?? ""}` },
  });
  if (!res.ok) {
    const text = await res.text();
    let message = `HTTP ${res.status}`;
    try {
      const parsed = JSON.parse(text) as { error?: string };
      if (typeof parsed.error === "string") message = parsed.error;
    } catch {
      /* 非 JSON 错误体保留状态码 */
    }
    throw new ApiError(res.status, message);
  }
  const blob = await res.blob();
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}

/** 隐私取件：申请者手里只有一次性 download_token，该路由公开（gate 精确放行），直接用浏览器打开。 */
export function privacyDownloadUrl(requestId: string, token: string): string {
  return `/api/g14/privacy/requests/${encodeURIComponent(requestId)}/download?token=${encodeURIComponent(token)}`;
}
