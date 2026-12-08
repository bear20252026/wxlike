/**
 * 扫码登录控制器（真实态专用）。
 *
 * 只经 `win/service` barrel 调 `auth.startQrLogin / pollQr / cancelQrLogin / restore`，
 * 不直接 invoke、不自建核心数据 store。本地 state 仅承载扫码交互态（轮询/倒计时/错误）。
 *
 * 语义（对照 docs/win-action-matrix.md 第 1 节 login 行）：
 * - waiting：startQrLogin 成功后按退避轮询 pollQr；页面隐藏时暂停，卸载时停止。
 * - confirm：poll 到 CONFIRMED/SUCCESS，先落本地 success 视觉，**再** restore()，
 *   只有 restore 投影 authenticated 才由组件跳 #/chats（不直接相信本地 phase）。
 * - cancel：用户显式取消；cancelQrLogin 失败时保留 cancel 态并如实报错，不静默回 waiting。
 * - error：创建/轮询失败（TIMEOUT/INTERNAL/EXPIRED），可重试。
 * - UNAUTHENTICATED：restore() 起重认证一次；仍失败则回扫码页并保留失败原因文案。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { ServiceError, useDesktopAppService } from "../../service";
import { toServiceError } from "./utils";

export type QrUiState = "idle" | "starting" | "waiting" | "confirm" | "success" | "cancel" | "error";

export interface QrController {
  ui: QrUiState;
  challengeId: string | null;
  qrContent: string | null;
  expiresAtMs: number | null;
  error: ServiceError | null;
  cancelError: ServiceError | null;
  /** 会话过期/恢复失败等需要保留给用户看的原因文案。 */
  notice: string | null;
  start: (opts?: { keepNotice?: boolean }) => void;
  cancel: () => Promise<void>;
  retryCancel: () => void;
  clearNotice: () => void;
}

const POLL_BASE_MS = 2000;
const POLL_MAX_MS = 15000;
const DEFAULT_TTL_MS = 120_000;

export function useQrLogin(): QrController {
  const svc = useDesktopAppService();
  const svcRef = useRef(svc);
  svcRef.current = svc;

  const [ui, setUi] = useState<QrUiState>("idle");
  const [challengeId, setChallengeId] = useState<string | null>(null);
  const [qrContent, setQrContent] = useState<string | null>(null);
  const [expiresAtMs, setExpiresAtMs] = useState<number | null>(null);
  const [error, setError] = useState<ServiceError | null>(null);
  const [cancelError, setCancelError] = useState<ServiceError | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const tokenRef = useRef(0);
  const timerRef = useRef<number | null>(null);
  const challengeRef = useRef<string | null>(null);
  const backoffRef = useRef(0);
  const uiRef = useRef<QrUiState>("idle");

  const updateUi = useCallback((next: QrUiState) => {
    uiRef.current = next;
    setUi(next);
  }, []);

  const clearTimer = useCallback(() => {
    if (timerRef.current != null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  /** 使在途轮询/创建回调失效并清定时器（不调服务端 cancel）。 */
  const stopPolling = useCallback(() => {
    tokenRef.current += 1;
    clearTimer();
  }, [clearTimer]);

  const startRef = useRef<(opts?: { keepNotice?: boolean }) => void>(() => {});

  /** UNAUTHENTICATED 接管：restore() 一次；仍失败则回扫码页，保留原因文案。 */
  const handleUnauthenticated = useCallback(async (se: ServiceError) => {
    setNotice(se.message || "登录状态已失效，请重新扫码");
    try {
      await svcRef.current.auth.restore();
    } catch {
      // 起重认证仍失败：回到扫码页（keepNotice 保留失败原因）。
      startRef.current({ keepNotice: true });
      return;
    }
    const phase = svcRef.current.auth.snapshot().phase;
    if (phase === "authenticated") return; // 组件订阅 auth.phase 后跳 #/chats
    startRef.current({ keepNotice: true });
  }, []);
  const handleUnauthRef = useRef(handleUnauthenticated);
  handleUnauthRef.current = handleUnauthenticated;

  const schedule = useCallback(
    (delay: number) => {
      clearTimer();
      timerRef.current = window.setTimeout(() => {
        void pollOnceRef.current();
      }, delay);
    },
    [clearTimer],
  );

  const pollOnce = useCallback(async () => {
    const token = tokenRef.current;
    const id = challengeRef.current;
    if (!id) return;
    // 页面隐藏时暂停轮询：由 visibilitychange 恢复时 schedule(0)。
    if (document.visibilityState === "hidden") {
      schedule(1000);
      return;
    }
    try {
      const qr = await svcRef.current.auth.pollQr(id);
      if (token !== tokenRef.current) return;
      if (!qr) {
        schedule(POLL_BASE_MS);
        return;
      }
      const state = String(qr.state || "WAITING").toUpperCase();

      if (state === "CONFIRMED" || state === "SUCCESS") {
        // 手机已确认：先停轮询、落 success 视觉，再 restore() 以服务端投影为准。
        stopPolling();
        updateUi("success");
        try {
          await svcRef.current.auth.restore();
        } catch (e) {
          const se = toServiceError(e, "identity.session.restore");
          if (se.code === "UNAUTHENTICATED") {
            void handleUnauthRef.current(se);
            return;
          }
          setError(se);
          updateUi("error");
          return;
        }
        const phase = svcRef.current.auth.snapshot().phase;
        if (phase === "authenticated") return; // 组件 effect 负责跳转
        setNotice("登录确认后会话恢复失败，请重新扫码");
        startRef.current({ keepNotice: true });
        return;
      }

      if (state === "EXPIRED" || state === "EXPIRED_TIMEOUT") {
        stopPolling();
        setError(
          new ServiceError({
            code: "TIMEOUT",
            message: "二维码已过期，请刷新后重新扫码",
            actionId: "identity.qr_login.poll",
            requestId: "local",
          }),
        );
        updateUi("error");
        return;
      }

      if (state === "CANCELLED" || state === "CANCELED") {
        stopPolling();
        updateUi("cancel");
        return;
      }

      // WAITING / PENDING 等：正常退避复位，按固定间隔继续。
      backoffRef.current = 0;
      updateUi("waiting");
      schedule(POLL_BASE_MS);
    } catch (e) {
      if (token !== tokenRef.current) return;
      const se = toServiceError(e, "identity.qr_login.poll");
      if (se.code === "UNAUTHENTICATED") {
        stopPolling();
        void handleUnauthRef.current(se);
        return;
      }
      // 网络/超时类错误指数退避，上限 15s；不吞错，错误态可见。
      backoffRef.current += 1;
      setError(se);
      const delay = Math.min(POLL_MAX_MS, POLL_BASE_MS * 2 ** (backoffRef.current - 1));
      schedule(delay);
    }
  }, [schedule, stopPolling, updateUi]);
  const pollOnceRef = useRef(pollOnce);
  pollOnceRef.current = pollOnce;

  const start = useCallback(
    (opts?: { keepNotice?: boolean }) => {
      stopPolling();
      setError(null);
      setCancelError(null);
      if (!opts?.keepNotice) setNotice(null);
      setQrContent(null);
      setExpiresAtMs(null);
      setChallengeId(null);
      challengeRef.current = null;
      backoffRef.current = 0;
      updateUi("starting");
      const token = tokenRef.current;
      void (async () => {
        try {
          const qr = await svcRef.current.auth.startQrLogin();
          if (token !== tokenRef.current) return;
          if (!qr.challenge_id) {
            throw new ServiceError({
              code: "INTERNAL",
              message: "未获取到二维码挑战，请重试",
              actionId: "identity.qr_login.create",
              requestId: "local",
            });
          }
          challengeRef.current = qr.challenge_id;
          setChallengeId(qr.challenge_id);
          setQrContent(qr.qr_content || null);
          setExpiresAtMs(qr.expires_at_ms ? qr.expires_at_ms : Date.now() + DEFAULT_TTL_MS);
          updateUi("waiting");
          schedule(0); // 立即首次轮询
        } catch (e) {
          if (token !== tokenRef.current) return;
          const se = toServiceError(e, "identity.qr_login.create");
          if (se.code === "UNAUTHENTICATED") {
            void handleUnauthRef.current(se);
            return;
          }
          setError(se);
          updateUi("error");
        }
      })();
    },
    [stopPolling, updateUi, schedule],
  );
  startRef.current = start;

  const cancel = useCallback(async () => {
    const id = challengeRef.current;
    setCancelError(null);
    stopPolling();
    try {
      await svcRef.current.auth.cancelQrLogin(id ?? undefined);
      updateUi("cancel");
    } catch (e) {
      // 取消失败：如实报错并保留 cancel 态，绝不静默回 waiting。
      const se = toServiceError(e, "identity.qr_login.cancel");
      setCancelError(se);
      updateUi("cancel");
    }
  }, [stopPolling, updateUi]);

  const retryCancel = useCallback(() => {
    void cancel();
  }, [cancel]);

  const clearNotice = useCallback(() => setNotice(null), []);

  // 页面隐藏暂停、可见恢复（仅在扫码进行中）。
  useEffect(() => {
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        clearTimer();
        return;
      }
      if (uiRef.current === "waiting" || uiRef.current === "confirm") {
        clearTimer();
        schedule(0);
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, [clearTimer, schedule]);

  // 卸载：停止轮询与定时器（不额外调服务端 cancel，避免误取消用户挑战）。
  useEffect(
    () => () => {
      tokenRef.current += 1;
      clearTimer();
    },
    [clearTimer],
  );

  return {
    ui,
    challengeId,
    qrContent,
    expiresAtMs,
    error,
    cancelError,
    notice,
    start,
    cancel,
    retryCancel,
    clearNotice,
  };
}
