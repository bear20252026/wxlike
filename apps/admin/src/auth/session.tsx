import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { api } from "../api/client";
import type { LoginReply, MeReply, SessionInfo } from "../api/types";
import {
  clearSessionTokens,
  getAudience,
  getExpiresAt,
  getRefreshToken,
  getSid,
  getToken,
  setAudience,
  setExpiresAt,
  setRefreshToken,
  setSid,
  setToken,
} from "./tokens";

interface AuthContextValue {
  token: string | null;
  session: SessionInfo | null;
  ready: boolean;
  login: (username: string, password: string, totp?: string) => Promise<SessionInfo>;
  logout: () => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [token, setTokenState] = useState<string | null>(() => getToken());
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [ready, setReady] = useState(false);

  // 启动时用已存令牌换 /api/me 校验；失效则清掉全部会话字段，回到登录页。
  useEffect(() => {
    const existing = getToken();
    if (!existing) {
      setReady(true);
      return;
    }
    api
      .get<MeReply>("/api/me")
      .then((me) => setSession(me.session))
      .catch(() => {
        clearSessionTokens();
        setTokenState(null);
        setSession(null);
      })
      .finally(() => setReady(true));
  }, []);

  const login = useCallback(async (username: string, password: string, totp?: string) => {
    const reply = await api.post<LoginReply>("/api/login", {
      username,
      password,
      ...(totp ? { totp } : {}),
    });
    // 平台签发时 access_token 即 Bearer；本地回退时用兼容字段 token。
    const access = reply.access_token ?? reply.token;
    setToken(access);
    setTokenState(access);
    if (reply.refresh_token) setRefreshToken(reply.refresh_token);
    if (reply.sid) setSid(reply.sid);
    if (typeof reply.expires_at === "number") setExpiresAt(reply.expires_at);
    if (reply.audience) setAudience(reply.audience);
    setSession(reply.session);
    return reply.session;
  }, []);

  const logout = useCallback(async () => {
    // 优先走新的 revoke：吊销当前 sid 及其 refresh 链（幂等）。
    try {
      await api.post("/api/admin/auth/revoke", {});
    } catch {
      // 会话已过期 / 未接线也允许本地退出；再兜底调旧 logout 删本地行。
      try {
        await api.post("/api/logout");
      } catch {
        /* 忽略：本地清理仍执行 */
      }
    }
    clearSessionTokens();
    setTokenState(null);
    setSession(null);
  }, []);

  const value = useMemo(
    () => ({ token, session, ready, login, logout }),
    [token, session, ready, login, logout],
  );
  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error("useAuth 必须在 AuthProvider 内使用");
  return ctx;
}

// 供非 React 模块读取当前会话元信息（如调试/过期提示）。
export const sessionMeta = {
  getRefreshToken,
  getSid,
  getExpiresAt,
  getAudience,
};
