/**
 * 登录/会话域真实态入口（非演示态）。
 *
 * 只经 `win/service` barrel 取数与动作（useAuth / useDesktopAppService），
 * 不直接 invoke、不读 win/data.ts 当数据源。覆盖：
 * 1. 启动恢复 restore()：UNAUTHENTICATED→登录页；authenticated→#/chats；TIMEOUT→可重试错误态。
 * 2. 扫码五态 waiting/confirm/success/cancel/error（控制器见 use-qr-login.ts）。
 * 3. 密码登录（password-form.tsx）。
 * 4. UNAUTHENTICATED 接管：扫码轮询/恢复失败时 restore() 一次，仍失败回扫码页并保留原因。
 * 5. 锁屏 locked → LockScreen（只显示遮罩 + 账号名）；?state=lock 兜底触发 security.lock。
 * 6. 键盘：Enter 提交表单；Esc 取消扫码，macOS 下 ⌘. 同样取消（文案取 MENU_LABELS）。
 */
import { useEffect, useRef, useState } from "react";
import QRCode from "qrcode";
import { Icon } from "../../icons";
import { go } from "../../router";
import { isMac, MENU_LABELS } from "../../platform";
import { useAuth, useDesktopAppService, type ServiceError } from "../../service";
import { REAL_LOGIN_CSS } from "./real-styles";
import { useQrLogin, type QrController } from "./use-qr-login";
import { LockScreen } from "./lock-screen";
import { PasswordForm } from "./password-form";
import { toServiceError } from "./utils";

/* ---------------- 二维码图片（真实 qr_content，非装饰矩阵） ---------------- */
function QrImage({ content }: { content: string | null }) {
  const [dataUrl, setDataUrl] = useState("");
  useEffect(() => {
    let alive = true;
    setDataUrl("");
    if (!content) return;
    QRCode.toDataURL(content, { width: 200, margin: 1 })
      .then((url) => {
        if (alive) setDataUrl(url);
      })
      .catch(() => {
        if (alive) setDataUrl("");
      });
    return () => {
      alive = false;
    };
  }, [content]);

  if (!content || !dataUrl) {
    return <div className="wx-lgr-qr__loading">二维码加载中…</div>;
  }
  return <img src={dataUrl} alt="登录二维码" />;
}

function formatCountdown(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

/* ---------------- 扫码卡（waiting/confirm/success/cancel/error） ---------------- */
function QrCard({ qr }: { qr: QrController }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (qr.ui !== "waiting" || !qr.expiresAtMs) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [qr.ui, qr.expiresAtMs]);

  const remaining = qr.expiresAtMs
    ? Math.max(0, Math.ceil((qr.expiresAtMs - now) / 1000))
    : null;

  if (qr.ui === "starting" || qr.ui === "idle") {
    return (
      <>
        <div className="wx-lgr-qr">
          <div className="wx-lgr-spinner" aria-label="正在生成二维码" />
        </div>
        <div className="wx-lgr-title wx-lgr-title--brand">扫码登录</div>
        <div className="wx-lgr-sub">正在生成二维码…</div>
      </>
    );
  }

  if (qr.ui === "success") {
    return (
      <>
        <div className="wx-lgr-qr">
          <div className="wx-lgr-qr-dim">
            <Icon name="checkCircle" size={44} strokeWidth={1.6} />
            <span>登录成功，正在进入…</span>
          </div>
        </div>
        <div className="wx-lgr-title">登录成功</div>
        <div className="wx-lgr-sub">正在恢复会话并进入主界面</div>
      </>
    );
  }

  if (qr.ui === "cancel") {
    return (
      <div className="wx-lgr-cancelview">
        <div className="wx-lgr-cancelview__icon">
          <Icon name="close" size={26} strokeWidth={1.8} />
        </div>
        <div className="wx-lgr-title" style={{ margin: "4px 0 0" }}>
          已取消扫码
        </div>
        {qr.cancelError && (
          <div className="wx-lgr-alert wx-lgr-alert--error" role="alert" data-testid="wx-qr-cancel-error">
            <span>取消失败：{qr.cancelError.message || "请稍后重试"}</span>
            <div className="wx-lgr-alert__actions">
              <button type="button" className="wx-lgr-btn wx-lgr-btn--soft" onClick={qr.retryCancel}>
                重试取消
              </button>
            </div>
          </div>
        )}
        <button
          type="button"
          className="wx-lgr-btn wx-lgr-btn--primary"
          data-testid="wx-qr-restart"
          onClick={() => qr.start()}
        >
          重新扫码
        </button>
      </div>
    );
  }

  if (qr.ui === "error") {
    return (
      <div className="wx-lgr-cancelview">
        <div className="wx-lgr-cancelview__icon">
          <Icon name="info" size={26} strokeWidth={1.8} />
        </div>
        <div className="wx-lgr-title" style={{ margin: "4px 0 0" }}>
          二维码不可用
        </div>
        <div className="wx-lgr-alert wx-lgr-alert--error" role="alert" data-testid="wx-qr-error">
          <span>{qr.error?.message || "扫码登录失败，请刷新后重试"}</span>
        </div>
        <button
          type="button"
          className="wx-lgr-btn wx-lgr-btn--primary"
          data-testid="wx-qr-retry"
          onClick={() => qr.start()}
        >
          刷新二维码
        </button>
      </div>
    );
  }

  // waiting / confirm
  const confirming = qr.ui === "confirm";
  return (
    <>
      <div className="wx-lgr-qr">
        <QrImage content={qr.qrContent} />
        {confirming && (
          <div className="wx-lgr-qr-dim">
            <Icon name="phone" size={40} strokeWidth={1.4} />
            <span>请在手机上确认登录</span>
          </div>
        )}
      </div>
      <div className="wx-lgr-title wx-lgr-title--brand">{confirming ? "需在手机上完成登录" : "扫码登录"}</div>
      <div className="wx-lgr-sub">
        {confirming ? "请在手机上确认本次登录请求，确认后即可在桌面端登录" : "请使用 WxLike 手机端扫描二维码登录"}
      </div>
      {!confirming && remaining != null && (
        <div className={"wx-lgr-countdown" + (remaining === 0 ? " is-expired" : "")}>
          {remaining === 0 ? "二维码已过期，请刷新" : `二维码 ${formatCountdown(remaining)} 内有效`}
        </div>
      )}
      {qr.notice && (
        <div className="wx-lgr-alert wx-lgr-alert--notice" role="status" data-testid="wx-login-notice">
          <span>{qr.notice}</span>
        </div>
      )}
      {!confirming && (
        <div className="wx-lgr-agree">
          登录即代表同意
          <span className="wx-lgr-link">《用户协议》</span>与
          <span className="wx-lgr-link">《隐私政策》</span>
        </div>
      )}
      <button
        type="button"
        className="wx-lgr-btn wx-lgr-btn--ghost"
        data-testid="wx-qr-cancel"
        onClick={() => void qr.cancel()}
        title={`取消（${MENU_LABELS.cancel}${isMac ? ` / ${MENU_LABELS.dismiss}` : ""}）`}
      >
        取消（{MENU_LABELS.cancel}）
      </button>
    </>
  );
}

/* ---------------- 启动恢复 / 错误态 ---------------- */
function BootSplash() {
  return (
    <div className="wx-lgr-boot" role="status" aria-live="polite">
      <div className="wx-lgr-spinner" />
      <div>正在恢复登录状态…</div>
    </div>
  );
}

function RestoreError({ error, onRetry }: { error: ServiceError | null; onRetry: () => void }) {
  return (
    <div className="wx-lgr-root">
      <div className="wx-lgr-drag" data-tauri-drag-region aria-hidden="true" />
      <div className="wx-lgr-card" data-tauri-drag-region="false">
        <div className="wx-lgr-title">无法恢复登录状态</div>
        <div className="wx-lgr-sub" style={{ marginBottom: 14 }}>
          {error?.message || "网络或服务暂时不可用，请重试"}
        </div>
        <button type="button" className="wx-lgr-btn wx-lgr-btn--primary" data-testid="wx-restore-retry" onClick={onRetry}>
          重试
        </button>
      </div>
    </div>
  );
}

/* ---------------- 真实态入口 ---------------- */
export function RealLoginContent({ state }: { state?: string }) {
  const auth = useAuth();
  const svc = useDesktopAppService();
  const qr = useQrLogin();

  const [tab, setTab] = useState<"qr" | "password">(state === "password" ? "password" : "qr");
  const [bootState, setBootState] = useState<"loading" | "ready" | "error">("loading");
  const [bootError, setBootError] = useState<ServiceError | null>(null);
  const [bootAttempt, setBootAttempt] = useState(0);
  const tabRef = useRef(tab);
  tabRef.current = tab;
  // useQrLogin 每次渲染返回新的控制器对象字面量（其方法本身经 useCallback 稳定）；
  // 用 ref 持有最新控制器，全局键盘监听只需挂载时注册一次，事件触发时读最新 ui/cancel，
  // 既避免把不稳定的 qr 整体放进依赖导致每次渲染重订阅，也杜绝闭包读到旧 qr。
  const qrRef = useRef(qr);
  qrRef.current = qr;

  // 认证成功 → 进入主界面（唯一跳转依据是 restore/投影后的 auth.phase）。
  useEffect(() => {
    if (auth.phase === "authenticated") go("/chats");
  }, [auth.phase]);

  // ?state=lock：路由兜底触发 security.lock（TitleBar 锁按钮在禁改的 shell.tsx）。
  useEffect(() => {
    if (state !== "lock" || auth.phase === "locked") return;
    if (auth.phase !== "authenticated") return;
    void svc.auth
      .lock()
      .catch((e) => {
        setBootError(toServiceError(e, "security.lock"));
        setBootState("error");
      });
  }, [state, auth.phase, svc]);

  // 启动恢复：UNAUTHENTICATED→登录页；authenticated→主界面；TIMEOUT→可重试错误态。
  useEffect(() => {
    let alive = true;
    setBootState("loading");
    setBootError(null);
    void (async () => {
      try {
        await svc.auth.restore();
      } catch (e) {
        if (!alive) return;
        setBootError(toServiceError(e, "identity.session.restore"));
      }
      if (!alive) return;
      const phase = svc.auth.snapshot().phase;
      if (phase === "authenticated") {
        setBootState("ready");
        go("/chats");
        return;
      }
      if (phase === "locked") {
        setBootState("ready"); // 由 auth.phase 优先渲染 LockScreen
        return;
      }
      if (phase === "error") {
        setBootState("error");
        return;
      }
      // signed_out / loading 兜底：进入登录卡，默认扫码 tab 自动发起。
      setBootState("ready");
      if (tabRef.current === "qr") qr.start();
    })();
    return () => {
      alive = false;
    };
    // qr.start 为稳定回调；tab 用 ref 读取，避免切 tab 重跑恢复。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [svc, bootAttempt, qr.start]);

  // Esc 取消扫码；macOS 下 ⌘. 同样取消（键名语义取自 platform.ts，不手写展示键名）。
  // 监听只在挂载时注册：处理函数经 qrRef 读最新控制器，qr.ui 变化无需重订阅。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const current = qrRef.current;
      const cancelable = current.ui === "waiting" || current.ui === "confirm";
      if (!cancelable) return;
      if (e.key === "Escape") {
        e.preventDefault();
        void current.cancel();
      } else if (isMac && (e.metaKey || e.ctrlKey) && e.key === ".") {
        e.preventDefault();
        void current.cancel();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // 锁屏优先：只显示遮罩 + 账号名，不渲染任何上个账号的列表数据。
  if (auth.phase === "locked") {
    return (
      <>
        <style>{REAL_LOGIN_CSS}</style>
        <LockScreen account={auth.account} />
      </>
    );
  }

  if (bootState === "loading") {
    return (
      <>
        <style>{REAL_LOGIN_CSS}</style>
        <BootSplash />
      </>
    );
  }

  if (bootState === "error") {
    return (
      <>
        <style>{REAL_LOGIN_CSS}</style>
        <RestoreError error={bootError} onRetry={() => setBootAttempt((n) => n + 1)} />
      </>
    );
  }

  return (
    <>
      <style>{REAL_LOGIN_CSS}</style>
      <div className="wx-lgr-root">
        <div className="wx-lgr-drag" data-tauri-drag-region aria-hidden="true" />
        <div className="wx-lgr-card" data-tauri-drag-region="false">
          <div className="wx-lgr-tabs" role="tablist" aria-label="登录方式">
            <button
              type="button"
              role="tab"
              aria-selected={tab === "qr"}
              className="wx-lgr-tab"
              data-testid="wx-tab-qr"
              onClick={() => setTab("qr")}
            >
              扫码登录
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={tab === "password"}
              className="wx-lgr-tab"
              data-testid="wx-tab-password"
              onClick={() => setTab("password")}
            >
              密码登录
            </button>
          </div>
          {tab === "qr" ? (
            <QrCard qr={qr} />
          ) : (
            <>
              <div className="wx-lgr-title wx-lgr-title--brand">密码登录</div>
              <div className="wx-lgr-sub" style={{ marginBottom: 14 }}>
                使用账号密码登录 WxLike
              </div>
              <PasswordForm />
            </>
          )}
        </div>
      </div>
    </>
  );
}
