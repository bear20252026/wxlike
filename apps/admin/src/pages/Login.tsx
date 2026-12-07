import { useState, type FormEvent } from "react";
import { useNavigate } from "react-router-dom";
import { useAuth } from "../auth/session";
import { ApiError } from "../api/client";
import { Button, ErrorBox, Field, Notice, TextInput } from "../components/ui";

export function LoginPage() {
  const { login } = useAuth();
  const navigate = useNavigate();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [totp, setTotp] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);

  async function onSubmit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const session = await login(username.trim(), password, totp.trim() || undefined);
      navigate("/audit", { replace: true });
      // 未验码会话仍可登录查看，但写操作会被后端 MFA 闸门拒绝，页面会如实显示 403。
      if (!session.mfa) {
        // 不阻断跳转；布局上的 MFA 徽标会提示「未验码」。
      }
    } catch (err) {
      setError(err instanceof ApiError ? err : new ApiError(0, String(err)));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="login-page">
      <form className="login-card" onSubmit={onSubmit}>
        <div className="login-brand">
          <div className="brand-title">wxlike 运营管理台</div>
          <div className="brand-sub">G14 · 管理身份 / RBAC / 审计 / 治理 / 审核 / 对账 / 运营</div>
        </div>

        <Notice tone="info">
          本管理台<strong>不提供 SSO / OIDC / SAML 单点登录</strong>：外部身份供应商适配器为
          <code> NOT_IMPLEMENTED</code>（无供应商配置，也不接受万能令牌登录）。管理员账号由
          <code> wxlike-admin account add</code> 在服务端创建，登录仅支持本地账号密码；
          已绑定 TOTP 的账号需额外填写 6 位动态码。
        </Notice>

        <Field label="管理员账号">
          <TextInput
            autoComplete="username"
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            placeholder="如 admin"
            required
          />
        </Field>
        <Field label="口令">
          <TextInput
            type="password"
            autoComplete="current-password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            required
          />
        </Field>
        <Field label="TOTP 动态码（已绑定则必填，未绑定留空）">
          <TextInput
            inputMode="numeric"
            maxLength={6}
            value={totp}
            onChange={(e) => setTotp(e.target.value.replace(/\D/g, ""))}
            placeholder="6 位数字"
          />
        </Field>

        {error && <ErrorBox error={error} />}

        <Button variant="primary" type="submit" disabled={busy || !username || !password}>
          {busy ? "登录中…" : "登录"}
        </Button>

        <p className="login-foot">
          登录态为服务端会话（HttpOnly 由 adminx 下发 token，前端存 localStorage 仅用于 Bearer 头）；
          静态只读 <code>WXLIKE_ADMIN_TOKEN</code> 不能用于本表单登录。
        </p>
      </form>
    </div>
  );
}
