import { useCallback, useEffect, useState } from "react";
import { api, ApiError } from "../api/client";
import type { StepUpState } from "../api/types";
import { useAuth } from "../auth/session";
import { Button, TextInput } from "./ui";

// 全局步进验证条：Destructive / ExportPii / SignPackage / ApproveMoney 四类动作
// 除角色外还要 15 分钟内的 TOTP 验码窗口（后端 auth::StepUp 强制）。
// 这里只做真实状态展示与验码提交，不绕过任何后端校验。

export function StepUpBar() {
  const { session } = useAuth();
  const [state, setState] = useState<StepUpState | null>(null);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);

  const refresh = useCallback(() => setTick((x) => x + 1), []);

  useEffect(() => {
    if (!session) return;
    let alive = true;
    api
      .get<{ stepup: StepUpState | null }>("/api/g14/session/stepup")
      .then((d) => alive && setState(d.stepup))
      .catch(() => alive && setState(null));
    return () => {
      alive = false;
    };
  }, [session, tick]);

  if (!session) return null;

  const now = Date.now();
  const active = state !== null && state.valid_until_ms > now;

  async function verify() {
    setBusy(true);
    setError(null);
    try {
      const d = await api.post<{ stepup: StepUpState }>("/api/g14/session/stepup", { code });
      setState(d.stepup);
      setCode("");
      refresh();
    } catch (e) {
      setError(e instanceof ApiError ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className={`stepup-bar ${active ? "is-active" : ""}`} title="敏感动作（破坏性/导出/签包/批款）需先完成步进验证">
      <span className="stepup-label">步进验证</span>
      {active && state ? (
        <span className="stepup-ok">
          已验证 · 有效至 {new Date(state.valid_until_ms).toLocaleTimeString("zh-CN", { hour12: false })}
        </span>
      ) : (
        <span className="stepup-off">未开启（敏感写操作会被拒）</span>
      )}
      <TextInput
        inputMode="numeric"
        maxLength={6}
        placeholder="6 位动态码"
        value={code}
        onChange={(e) => setCode(e.target.value.replace(/\D/g, ""))}
        style={{ width: 110 }}
      />
      <Button variant="primary" disabled={busy || code.length !== 6} onClick={verify}>
        {busy ? "验证中" : "验证"}
      </Button>
      {error && <span className="stepup-error">{error}</span>}
    </div>
  );
}
