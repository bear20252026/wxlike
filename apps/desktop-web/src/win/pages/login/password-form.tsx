/**
 * 账号密码登录表单（真实态）。
 *
 * 对照矩阵 login 行 `identity.session.login`：
 * - VALIDATION：内联到表单字段；
 * - UNAUTHENTICATED：显示凭据错误（账号或密码错误）；
 * - TIMEOUT/OFFLINE：可重试错误条，重试仍走同一 submit；幂等键由 service 按
 *   `identity.session.login:${username}` 生成并复用，页面不自行拼 key。
 * - 成功后 auth.phase=authenticated，外层 effect 跳 #/chats。
 */
import { useState, type FormEvent } from "react";
import { useDesktopAppService, type ServiceError } from "../../service";
import { toServiceError, isRetryable } from "./utils";

interface FieldErrors {
  username?: string;
  password?: string;
}

export function PasswordForm() {
  const svc = useDesktopAppService();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [fieldErrors, setFieldErrors] = useState<FieldErrors>({});
  const [formError, setFormError] = useState<ServiceError | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const submit = async (e?: FormEvent) => {
    e?.preventDefault();
    if (submitting) return;
    const next: FieldErrors = {};
    if (!username.trim()) next.username = "请输入账号";
    if (!password) next.password = "请输入密码";
    setFieldErrors(next);
    if (Object.keys(next).length > 0) return;

    setSubmitting(true);
    setFormError(null);
    try {
      await svc.auth.login(username.trim(), password);
      // 成功投影由 service 写入；外层订阅 auth.phase 跳转。
    } catch (err) {
      const se = toServiceError(err, "identity.session.login");
      if (se.code === "VALIDATION") {
        // 服务端校验错误优先落到密码字段（密码类校验最常见），其余进错误条。
        setFieldErrors({ password: se.message || "输入校验未通过，请检查后重试" });
      } else if (se.code === "UNAUTHENTICATED") {
        setFormError(se); // 凭据错误：固定文案，不暴露内部码
      } else {
        setFormError(se); // TIMEOUT/OFFLINE/INTERNAL/...：错误条 + 重试
      }
    } finally {
      setSubmitting(false);
    }
  };

  const credentialError = formError?.code === "UNAUTHENTICATED";

  return (
    <form onSubmit={submit} noValidate data-testid="wx-password-form">
      <div className="wx-lgr-field">
        <label htmlFor="wx-login-username">账号</label>
        <input
          id="wx-login-username"
          className="wx-lgr-input"
          type="text"
          autoComplete="username"
          value={username}
          aria-invalid={Boolean(fieldErrors.username)}
          data-testid="wx-login-username"
          placeholder="手机号 / 微信号 / 邮箱"
          onChange={(e) => {
            setUsername(e.target.value);
            if (fieldErrors.username) setFieldErrors((p) => ({ ...p, username: undefined }));
          }}
        />
        {fieldErrors.username && (
          <div className="wx-lgr-field__error" role="alert">
            {fieldErrors.username}
          </div>
        )}
      </div>

      <div className="wx-lgr-field">
        <label htmlFor="wx-login-password">密码</label>
        <input
          id="wx-login-password"
          className="wx-lgr-input"
          type="password"
          autoComplete="current-password"
          value={password}
          aria-invalid={Boolean(fieldErrors.password)}
          data-testid="wx-login-password"
          placeholder="密码"
          onChange={(e) => {
            setPassword(e.target.value);
            if (fieldErrors.password) setFieldErrors((p) => ({ ...p, password: undefined }));
          }}
        />
        {fieldErrors.password && (
          <div className="wx-lgr-field__error" role="alert">
            {fieldErrors.password}
          </div>
        )}
      </div>

      {formError && (
        <div
          className="wx-lgr-alert wx-lgr-alert--error"
          role="alert"
          data-testid={credentialError ? "wx-login-credential-error" : "wx-login-form-error"}
        >
          <span>
            {credentialError
              ? "账号或密码错误，请重新输入"
              : formError.message || "登录失败，请稍后重试"}
          </span>
          {isRetryable(formError) && (
            <div className="wx-lgr-alert__actions">
              <button type="button" className="wx-lgr-btn wx-lgr-btn--soft" onClick={() => void submit()}>
                重试
              </button>
            </div>
          )}
        </div>
      )}

      <button
        type="submit"
        className="wx-lgr-btn wx-lgr-btn--primary"
        disabled={submitting}
        data-testid="wx-login-submit"
      >
        {submitting ? "登录中…" : "登录"}
      </button>
    </form>
  );
}
