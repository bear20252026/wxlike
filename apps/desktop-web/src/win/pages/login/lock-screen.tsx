/**
 * 锁屏恢复（真实态）。
 *
 * 对照矩阵 login 行「锁定 security.lock / 解锁 security.unlock」：
 * - 锁屏态只渲染全屏遮罩 + 账号名 + 密码框，**不**把上个账号的会话/联系人等数据留在屏上；
 * - 解锁走 `svc.auth.unlock(password)`，密码错误（UNAUTHENTICATED/VALIDATION）内联报错；
 * - 成功后 auth.phase=authenticated，由外层订阅跳转 #/chats。
 *
 * 注：security.lock 的触发入口在 TitleBar（win/shell.tsx，本代理禁改）；
 * 本组件消费 locked 投影并完成解锁，另由 RealLoginContent 的 `?state=lock` 兜底触发 lock()。
 */
import { useState, type FormEvent } from "react";
import { Avatar } from "../../ui";
import { useDesktopAppService, type AuthState, type ServiceError } from "../../service";
import { toServiceError } from "./utils";

export function LockScreen({ account }: { account: AuthState["account"] }) {
  const svc = useDesktopAppService();
  const [password, setPassword] = useState("");
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [error, setError] = useState<ServiceError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (submitting) return;
    if (!password) {
      setFieldError("请输入解锁密码");
      return;
    }
    setFieldError(null);
    setError(null);
    setSubmitting(true);
    try {
      await svc.auth.unlock(password);
      // 成功：auth 投影变为 authenticated，外层 effect 跳 #/chats。
    } catch (err) {
      const se = toServiceError(err, "security.unlock");
      if (se.code === "UNAUTHENTICATED" || se.code === "VALIDATION") {
        setFieldError("密码错误，请重新输入");
      } else {
        setError(se);
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="wx-lgr-lock" role="dialog" aria-modal="true" aria-label="会话已锁定">
      <div className="wx-lgr-drag" data-tauri-drag-region aria-hidden="true" />
      <div className="wx-lgr-lock__card" data-tauri-drag-region="false">
        <Avatar name={account?.name ?? "用户"} size={56} round />
        <div className="wx-lgr-lock__name" title={account?.name}>
          {account?.name ?? "已锁定"}
        </div>
        <div className="wx-lgr-lock__hint">会话已锁定，请输入密码解锁</div>
        <form onSubmit={submit} noValidate>
          <input
            className="wx-lgr-input"
            type="password"
            value={password}
            autoFocus
            autoComplete="current-password"
            aria-label="解锁密码"
            aria-invalid={Boolean(fieldError)}
            data-testid="wx-lock-password"
            placeholder="密码"
            onChange={(e) => {
              setPassword(e.target.value);
              if (fieldError) setFieldError(null);
            }}
          />
          {fieldError && (
            <div className="wx-lgr-lock__error" role="alert" data-testid="wx-lock-error">
              {fieldError}
            </div>
          )}
          {error && (
            <div className="wx-lgr-alert wx-lgr-alert--error" role="alert" data-testid="wx-lock-fatal">
              <span>{error.message || "解锁失败，请重试"}</span>
              <div className="wx-lgr-alert__actions">
                <button type="button" className="wx-lgr-btn wx-lgr-btn--soft" onClick={() => void submit()}>
                  重试
                </button>
              </div>
            </div>
          )}
          <button
            type="submit"
            className="wx-lgr-btn wx-lgr-btn--primary"
            disabled={submitting}
            data-testid="wx-lock-submit"
          >
            {submitting ? "解锁中…" : "解锁"}
          </button>
        </form>
      </div>
    </div>
  );
}
