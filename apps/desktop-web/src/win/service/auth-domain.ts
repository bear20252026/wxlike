/**
 * auth 域：恢复投影、账号密码登录/注册、扫码登录、锁定/解锁、登出。
 * 从旧 app-service.ts 拆出；所有 core 调用经 ctx.client，错误归一为 ServiceError。
 */
import { ACTIONS } from "../../shell/core-contract";
import type { ServiceContext } from "./context";
import { ServiceError, stableIdempotencyKey } from "./errors";
import { asNumber, asRecord, asString, normalizeAccount } from "./normalize";
import type { AuthActions, AuthState, QrChallenge } from "./domain-types";
import type { DomainStore } from "./domain-store";

/**
 * `identity.qr_login.poll` 桥已实现（identity.inc 委托 G02），但 shell/core-contract.ts
 * 的 ACTIONS 常量暂未收录该 id（shell 只读，本轮不改），这里用字面量并在契约文档登记。
 */
const QR_LOGIN_POLL_ACTION = "identity.qr_login.poll" as const;

export interface AuthDomain {
  store: DomainStore<AuthState>;
  actions: AuthActions;
  /** 把桥 session 投影写入 auth store（事件域 session.state 复用）。 */
  applyProjection: (raw: unknown) => void;
}

export function createAuthDomain(ctx: ServiceContext): AuthDomain {
  const store = ctx.authStore;

  function applyProjection(raw: unknown): void {
    const r = asRecord(raw);
    const phase = asString(r.phase, "");
    const account = normalizeAccount(r.account);
    store.set((prev) => {
      const next: AuthState = { ...prev, account, error: null, busy: false };
      if (phase === "authenticated") next.phase = "authenticated";
      else if (phase === "locked") next.phase = "locked";
      else if (phase === "signed_out") next.phase = "signed_out";
      else if (phase === "loading") next.phase = "loading";
      else if (phase) next.phase = "authenticated"; // 桥只回 authenticated/locked/signed_out
      next.locked = phase === "locked";
      next.lockReason = phase === "locked" ? asString(r.lock_reason, "manual") : null;
      if (phase === "authenticated") next.qr = null;
      return next;
    });
  }

  function toServiceError(error: unknown, actionId: string): ServiceError {
    if (error instanceof ServiceError) return error;
    return new ServiceError({ code: "UNKNOWN", message: String(error), actionId, requestId: "local" });
  }

  async function restore(): Promise<void> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, busy: true, error: null }));
    try {
      const data = await ctx.client.call<unknown>(ACTIONS.restore, {});
      if (ctx.isStale(gen)) return;
      applyProjection(data);
    } catch (error) {
      if (ctx.isStale(gen)) return;
      const se = toServiceError(error, ACTIONS.restore);
      store.set((p) => ({
        ...p,
        busy: false,
        phase: se.code === "UNAUTHENTICATED" ? "signed_out" : "error",
        error: se,
      }));
      throw se;
    }
  }

  async function refreshProjection(): Promise<void> {
    const gen = ctx.generation;
    const data = await ctx.client.call<unknown>(ACTIONS.sessionProjection, {});
    if (ctx.isStale(gen)) return;
    applyProjection(data);
  }

  async function login(username: string, password: string): Promise<void> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, busy: true, error: null }));
    const key = stableIdempotencyKey(ACTIONS.login, username);
    try {
      const data = await ctx.client.call<unknown>(
        ACTIONS.login,
        { username, password },
        { idempotencyKey: key },
      );
      if (ctx.isStale(gen)) return;
      applyProjection(data);
    } catch (error) {
      if (ctx.isStale(gen)) return;
      const se = toServiceError(error, ACTIONS.login);
      store.set((p) => ({ ...p, busy: false, phase: "error", error: se }));
      throw se;
    }
  }

  async function register(username: string, password: string): Promise<void> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, busy: true, error: null }));
    const key = stableIdempotencyKey(ACTIONS.register, username);
    try {
      const data = await ctx.client.call<unknown>(
        ACTIONS.register,
        { username, password },
        { idempotencyKey: key },
      );
      if (ctx.isStale(gen)) return;
      applyProjection(data);
    } catch (error) {
      if (ctx.isStale(gen)) return;
      const se = toServiceError(error, ACTIONS.register);
      store.set((p) => ({ ...p, busy: false, phase: "error", error: se }));
      throw se;
    }
  }

  async function startQrLogin(): Promise<QrChallenge> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, busy: true, phase: "waiting", error: null }));
    const key = stableIdempotencyKey(ACTIONS.qrCreate, "start");
    const data = await ctx.client.call<unknown>(ACTIONS.qrCreate, {}, { idempotencyKey: key });
    if (ctx.isStale(gen)) return { challenge_id: "", state: "STALE" };
    const qr = readQrChallenge(data, "WAITING");
    store.set((p) => ({ ...p, busy: false, phase: "waiting", qr }));
    return qr;
  }

  function readQrChallenge(data: unknown, fallbackState: string): QrChallenge {
    const r = asRecord(data);
    return {
      challenge_id: asString(r.challenge_id, asString(r.ticket_id)),
      state: asString(r.state, fallbackState),
      qr_content: asString(r.qr_content, asString(r.qr)),
      expires_at_ms: asNumber(r.expires_at_ms, 0) || undefined,
      raw: data,
    };
  }

  async function pollQr(challengeId?: string): Promise<QrChallenge | null> {
    const gen = ctx.generation;
    const current = store.getSnapshot().qr;
    const id = challengeId ?? current?.challenge_id ?? "";
    if (!id) return null;
    const data = await ctx.client.call<unknown>(QR_LOGIN_POLL_ACTION, { challenge_id: id });
    if (ctx.isStale(gen)) return null;
    const r = asRecord(data);
    const state = asString(r.state, "WAITING");
    const qr: QrChallenge = {
      challenge_id: asString(r.challenge_id, id),
      state,
      qr_content: asString(r.qr_content),
      expires_at_ms: asNumber(r.expires_at_ms, 0) || undefined,
      raw: data,
    };
    store.set((p) => ({
      ...p,
      qr,
      phase: state === "CONFIRMED" || state === "SUCCESS" ? "confirm" : state === "EXPIRED" ? "error" : "waiting",
    }));
    if (r.account) applyProjection({ phase: "authenticated", account: r.account });
    return qr;
  }

  async function cancelQrLogin(challengeId?: string): Promise<void> {
    const gen = ctx.generation;
    const id = challengeId ?? store.getSnapshot().qr?.challenge_id ?? "";
    const key = stableIdempotencyKey(ACTIONS.qrCancel, id || "active");
    try {
      await ctx.client.call<unknown>(
        ACTIONS.qrCancel,
        id ? { challenge_id: id } : {},
        { idempotencyKey: key },
      );
    } finally {
      if (!ctx.isStale(gen)) {
        store.set((p) => ({ ...p, qr: null, phase: "signed_out", busy: false }));
      }
    }
  }

  async function lock(): Promise<void> {
    const gen = ctx.generation;
    const data = await ctx.client.call<unknown>(ACTIONS.lock, {});
    if (ctx.isStale(gen)) return;
    applyProjection(data);
  }

  async function unlock(password: string): Promise<void> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, busy: true, error: null }));
    try {
      const data = await ctx.client.call<unknown>(ACTIONS.unlock, { password });
      if (ctx.isStale(gen)) return;
      applyProjection(data);
    } catch (error) {
      if (ctx.isStale(gen)) return;
      const se = toServiceError(error, ACTIONS.unlock);
      store.set((p) => ({ ...p, busy: false, error: se }));
      throw se;
    }
  }

  async function logout(): Promise<void> {
    // 先尽力通知桥撤销服务端会话；网络失败也必须完成本地会话边界（不把用户卡在旧账号）。
    try {
      await ctx.client.call<unknown>(ACTIONS.logout, {});
    } catch {
      /* 登出的本地清理不依赖服务端撤销成功；错误已在桥侧记录，这里不阻断。 */
    }
    ctx.sessionBoundary("logout");
  }

  const actions: AuthActions = {
    restore,
    refreshProjection,
    login,
    register,
    startQrLogin,
    pollQr,
    cancelQrLogin,
    lock,
    unlock,
    logout,
  };

  return { store, actions, applyProjection };
}
