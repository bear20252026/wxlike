// 管理台会话令牌存储与续期。
//
// 为什么单独成模块：api/client.ts 遇到 401 要触发一次 refresh，而 refresh 又走
// fetch；若把存储放在 client.ts 里、refresh 再 import client 就成循环依赖。
// 这里只用原生 fetch，不依赖 api/client，打破环。
//
// 第 4 轮起登录响应同时带平台会话对（access_token / refresh_token / expires_at /
// audience / sid）。access 仍存 localStorage 供 Bearer 头；refresh 单独存，仅用于
// POST /api/admin/auth/refresh。后端真实旋转成功后返回同形状新对（同 sid、新 refresh），
// 这里整体覆盖落盘；失败（401 无效/重放/audience 不符，或 503 平台不可用）清会话回登录页，
// **不静默重试成无限循环**。

export const TOKEN_KEY = "wxlike_admin_session_token";
export const REFRESH_TOKEN_KEY = "wxlike_admin_refresh_token";
export const SID_KEY = "wxlike_admin_sid";
export const EXPIRES_AT_KEY = "wxlike_admin_expires_at";
export const AUDIENCE_KEY = "wxlike_admin_audience";

export function getToken(): string | null {
  return window.localStorage.getItem(TOKEN_KEY);
}

export function setToken(token: string | null): void {
  if (token) window.localStorage.setItem(TOKEN_KEY, token);
  else window.localStorage.removeItem(TOKEN_KEY);
}

export function getRefreshToken(): string | null {
  return window.localStorage.getItem(REFRESH_TOKEN_KEY);
}

export function setRefreshToken(token: string | null): void {
  if (token) window.localStorage.setItem(REFRESH_TOKEN_KEY, token);
  else window.localStorage.removeItem(REFRESH_TOKEN_KEY);
}

export function getSid(): string | null {
  return window.localStorage.getItem(SID_KEY);
}

export function setSid(sid: string | null): void {
  if (sid) window.localStorage.setItem(SID_KEY, sid);
  else window.localStorage.removeItem(SID_KEY);
}

export function getExpiresAt(): number | null {
  const raw = window.localStorage.getItem(EXPIRES_AT_KEY);
  const n = raw ? Number(raw) : NaN;
  return Number.isFinite(n) ? n : null;
}

export function setExpiresAt(ms: number | null): void {
  if (ms && Number.isFinite(ms)) window.localStorage.setItem(EXPIRES_AT_KEY, String(ms));
  else window.localStorage.removeItem(EXPIRES_AT_KEY);
}

export function getAudience(): string | null {
  return window.localStorage.getItem(AUDIENCE_KEY);
}

export function setAudience(audience: string | null): void {
  if (audience) window.localStorage.setItem(AUDIENCE_KEY, audience);
  else window.localStorage.removeItem(AUDIENCE_KEY);
}

/** 清空全部会话字段（401 续期失败 / 登出时调用）。 */
export function clearSessionTokens(): void {
  setToken(null);
  setRefreshToken(null);
  setSid(null);
  setExpiresAt(null);
  setAudience(null);
}

export interface RefreshReply {
  access_token: string;
  refresh_token: string;
  expires_at: number;
  audience: string;
  sid: string;
}

// 单飞：并发多个请求同时 401 时只发一次 refresh，其余等同一 Promise。
let inflight: Promise<string | null> | null = null;

/**
 * 用 refresh_token 换发新 access+refresh（平台侧一次性旋转、同 sid）。
 * 成功返回新 access_token 并覆盖落盘 access/refresh/expires_at/audience/sid；
 * 失败（401 无效/重放/audience 不符，或 503 平台不可用）清空会话并返回 null。
 * 调用方拿到 null 应跳登录页，不要再重试。
 */
export function refreshAccessToken(): Promise<string | null> {
  if (inflight) return inflight;
  const refreshToken = getRefreshToken();
  if (!refreshToken) return Promise.resolve(null);

  inflight = (async () => {
    try {
      const res = await fetch("/api/admin/auth/refresh", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ refresh_token: refreshToken }),
      });
      if (!res.ok) {
        // 401（无效/重放/audience）或 501（admin 旋转未接线）都视为不可续期。
        clearSessionTokens();
        return null;
      }
      const data = (await res.json()) as Partial<RefreshReply>;
      if (!data.access_token || !data.refresh_token) {
        clearSessionTokens();
        return null;
      }
      setToken(data.access_token);
      setRefreshToken(data.refresh_token);
      setExpiresAt(typeof data.expires_at === "number" ? data.expires_at : null);
      setAudience(data.audience ?? "admin");
      setSid(data.sid ?? null);
      return data.access_token;
    } catch {
      // 网络错误不在此清会话（可能是 adminx 临时不可达），但也不返回假 token；
      // 调用方 client.ts 拿到 null 后会统一清会话并跳登录，绝不重试成循环。
      return null;
    } finally {
      inflight = null;
    }
  })();
  return inflight;
}

/** 续期失败后回到登录页（HashRouter）；已在登录页则不重复跳转。 */
export function redirectToLogin(): void {
  const hash = window.location.hash || "";
  if (!hash.startsWith("#/login")) {
    window.location.hash = "#/login";
  }
}
