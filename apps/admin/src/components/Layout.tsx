import { NavLink, Outlet, useNavigate } from "react-router-dom";
import { useAuth } from "../auth/session";
import { StepUpBar } from "./StepUpBar";
import { Badge, Button } from "./ui";

const NAV = [
  { to: "/audit", label: "身份 · RBAC · 审计" },
  { to: "/governance", label: "用户 · 设备 · 群 · 申诉" },
  { to: "/publishing", label: "内容 · 小程序 · 服务" },
  { to: "/commerce", label: "商户 · 卡券 · 资金对账" },
  { to: "/operations", label: "作业 · 隐私 · 可观测" },
];

export function Layout() {
  const { session, logout } = useAuth();
  const navigate = useNavigate();

  async function onLogout() {
    await logout();
    navigate("/login", { replace: true });
  }

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-title">wxlike 运营台</div>
          <div className="brand-sub">G14 · adminx /api/g14</div>
        </div>
        <nav className="nav">
          {NAV.map((n) => (
            <NavLink
              key={n.to}
              to={n.to}
              className={({ isActive }) => `nav-item ${isActive ? "active" : ""}`}
            >
              {n.label}
            </NavLink>
          ))}
        </nav>
        <div className="sidebar-foot">
          <div className="session-line">
            <span className="session-actor">{session?.actor ?? "未登录"}</span>
            {session && <Badge tone="info">{session.role}</Badge>}
            {session && (
              <Badge tone={session.mfa ? "ok" : "warn"}>{session.mfa ? "MFA 会话" : "未验码"}</Badge>
            )}
          </div>
          <Button variant="ghost" onClick={onLogout}>退出登录</Button>
        </div>
      </aside>
      <div className="main">
        <header className="topbar">
          <StepUpBar />
        </header>
        <main className="content">
          <Outlet />
        </main>
      </div>
    </div>
  );
}
