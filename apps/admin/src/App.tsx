import type { ReactNode } from "react";
import { HashRouter, Navigate, Route, Routes } from "react-router-dom";
import { AuthProvider, useAuth } from "./auth/session";
import { Layout } from "./components/Layout";
import { Spinner } from "./components/ui";
import { LoginPage } from "./pages/Login";
import { IdentityAuditPage } from "./pages/IdentityAuditPage";
import { GovernancePage } from "./pages/GovernancePage";
import { PublishingPage } from "./pages/PublishingPage";
import { CommercePage } from "./pages/CommercePage";
import { OperationsPage } from "./pages/OperationsPage";

function RequireAuth({ children }: { children: ReactNode }) {
  const { token, ready } = useAuth();
  if (!ready) return <Spinner label="恢复会话…" />;
  if (!token) return <Navigate to="/login" replace />;
  return children;
}

export default function App() {
  return (
    <AuthProvider>
      <HashRouter>
        <Routes>
          <Route path="/login" element={<LoginPage />} />
          <Route
            path="/"
            element={
              <RequireAuth>
                <Layout />
              </RequireAuth>
            }
          >
            <Route index element={<Navigate to="/audit" replace />} />
            <Route path="audit" element={<IdentityAuditPage />} />
            <Route path="governance" element={<GovernancePage />} />
            <Route path="publishing" element={<PublishingPage />} />
            <Route path="commerce" element={<CommercePage />} />
            <Route path="operations" element={<OperationsPage />} />
          </Route>
          <Route path="*" element={<Navigate to="/audit" replace />} />
        </Routes>
      </HashRouter>
    </AuthProvider>
  );
}
