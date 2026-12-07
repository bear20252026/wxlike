import { useState } from "react";
import { useApp, useAppState } from "./store";
import { Button, TextField } from "./ui";

/**
 * 首启服务器地址引导（shell 自有页面，不依赖 features/settings 并行 agent 的组件）。
 *
 * 触发条件：bootstrap 先读 app.server.config.get，source=="default" 且会话投影
 * 连不上（OFFLINE/DEPENDENCY_UNAVAILABLE/retryable）。保存走 app.server.config.set，
 * 成功后 store.saveServerConfig 内部做 sessionBoundary("server-switch") 并重新
 * bootstrap（重拉身份与会话列表/未读），引导随之消失。
 */
export function ServerSetupGuide() {
  const { core, store } = useApp();
  const state = useAppState();
  const config = state.serverConfig;
  const [url, setUrl] = useState(config?.default_base_url ?? config?.base_url ?? "");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const submit = async () => {
    const normalized = url.trim().replace(/\/+$/, "");
    if (!/^https?:\/\/.+/.test(normalized)) {
      setError("请输入合法的服务器地址，例如 https://chat.example.com");
      return;
    }
    setSaving(true);
    setError(null);
    const response = await store.saveServerConfig(core, normalized);
    setSaving(false);
    if (!response.ok) {
      // 桥返回 NOT_IMPLEMENTED/校验失败等：原样展示 message，不伪报成功。
      setError(response.error.message);
    }
    // 成功时 bootstrap 会把 serverSetupRequired 置 false，本组件卸载。
  };

  const retry = async () => {
    setError(null);
    await store.bootstrap(core);
  };

  return (
    <div
      className="flex h-full items-center justify-center bg-[var(--app-bg)] px-6"
      data-testid="server-setup-guide"
    >
      <div className="w-full max-w-md rounded-2xl border border-[var(--line)] bg-[var(--surface)] p-6 shadow-lg">
        <div className="mb-1 flex items-center gap-2">
          <span className="grid h-8 w-8 place-items-center rounded-lg bg-[var(--accent)] text-sm font-bold text-white">
            W
          </span>
          <h1 className="text-base font-semibold text-[var(--ink)]">填写服务器地址</h1>
        </div>
        <p className="mb-4 text-[11px] leading-5 text-[var(--muted)]">
          首次启动未检测到已保存的服务器地址，且默认地址无法连接。请填写你的 wxlike
          服务器地址（http/https）。地址由桌面核心持久化在本地，不写入浏览器 localStorage。
        </p>
        <TextField
          label="服务器地址"
          value={url}
          onChange={(event) => setUrl(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") void submit();
          }}
          placeholder="https://chat.example.com"
          hint={config?.default_base_url ? `默认地址：${config.default_base_url}` : undefined}
          error={error ?? undefined}
          data-testid="server-setup-input"
          autoFocus
        />
        <div className="mt-4 flex items-center gap-2">
          <Button
            variant="primary"
            size="md"
            pending={saving}
            onClick={() => void submit()}
            data-testid="server-setup-save"
          >
            保存并连接
          </Button>
          <Button variant="ghost" size="md" onClick={() => void retry()} data-testid="server-setup-retry">
            重新检测
          </Button>
        </div>
        {state.connection.phase !== "unknown" ? (
          <p className="mt-3 text-[10.5px] text-[var(--muted)]" data-testid="server-setup-connection">
            当前连接状态：{state.connection.phase}
            {state.connection.lastError ? `（${state.connection.lastError}）` : ""}
          </p>
        ) : null}
      </div>
    </div>
  );
}
